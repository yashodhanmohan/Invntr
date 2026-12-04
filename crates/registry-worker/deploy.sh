#!/usr/bin/env bash
# Deploy the Invntr registry Worker (D1 + R2) and the invntr.dev site (Pages) to Cloudflare.
#
#   CLOUDFLARE_API_TOKEN=... bash crates/registry-worker/deploy.sh
#
# Safe to run again: the database, bucket and Pages project are created only when missing, and the
# registry's signing key is made once and then kept (agents pin it; changing it breaks every install).
# The signing key is backed up to ~/.invntr-registry/registry.key (mode 600): keep a copy somewhere safe.
set -euo pipefail
: "${CLOUDFLARE_API_TOKEN:?set CLOUDFLARE_API_TOKEN}"
export CLOUDFLARE_API_TOKEN
HERE="$(cd "$(dirname "$0")" && pwd)"
REPO="$(cd "$HERE/../.." && pwd)"
cd "$HERE"
W="npx --no-install wrangler"

echo "== account"
$W whoami 2>&1 | grep -iE "logged in|account (name|id)|│" | head -8 || true

echo "== D1 database invntr-registry"
DB_ID="$($W d1 list --json 2>/dev/null | python3 -c 'import sys,json; print(next((d["uuid"] for d in json.load(sys.stdin) if d["name"]=="invntr-registry"), ""))')"
if [ -z "$DB_ID" ]; then
  $W d1 create invntr-registry >/dev/null
  DB_ID="$($W d1 list --json | python3 -c 'import sys,json; print(next(d["uuid"] for d in json.load(sys.stdin) if d["name"]=="invntr-registry"))')"
fi
python3 - "$DB_ID" <<'EOF'
import re, sys
p = "wrangler.jsonc"; s = open(p).read()
s = re.sub(r'"database_id": "[^"]*"', f'"database_id": "{sys.argv[1]}"', s, count=1)
open(p, "w").write(s)
EOF
echo "database $DB_ID"
$W d1 migrations apply invntr-registry --remote

echo "== R2 bucket invntr-packages"
$W r2 bucket list 2>/dev/null | grep -q "invntr-packages" || $W r2 bucket create invntr-packages

echo "== the registry's signing key"
KEYDIR="$HOME/.invntr-registry"; mkdir -p "$KEYDIR"; chmod 700 "$KEYDIR"
if ! $W secret list 2>/dev/null | grep -q '"REGISTRY_KEY"'; then
  if [ ! -f "$KEYDIR/registry.key" ]; then
    python3 -c 'import secrets; print(secrets.token_hex(32))' > "$KEYDIR/registry.key"; chmod 600 "$KEYDIR/registry.key"
  fi
  # The Worker must exist before a secret can be set on it.
  $W deploy >/dev/null
  $W secret put REGISTRY_KEY < "$KEYDIR/registry.key"
  echo "new signing key set; backup: $KEYDIR/registry.key"
else
  echo "already set (kept)"
fi

echo "== deploy the Worker"
$W deploy 2>&1 | grep -E "https://|Uploaded|Deployed|Current Version" || true

echo "== the site (Pages project invntr)"
python3 "$REPO/site/build.py" | tail -1
python3 "$REPO/site/check.py" | tail -1
$W pages project list 2>/dev/null | grep -q " invntr " || $W pages project create invntr --production-branch main
$W pages deploy "$REPO/site/dist" --project-name invntr --branch main --commit-dirty=true 2>&1 | grep -E "https://|Success|Deployment" || true
echo "== done"
