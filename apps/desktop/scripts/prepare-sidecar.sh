#!/usr/bin/env sh
set -eu
ROOT="$(cd "$(dirname "$0")/../../.." && pwd)"
TRIPLE="$(rustc -vV | awk '/^host:/ { print $2 }')"
SRC="$ROOT/target/release/invntr"
DST_DIR="$ROOT/apps/desktop/src-tauri/binaries"
if [ ! -f "$SRC" ]; then
  echo "Building invntr release binary..."
  (cd "$ROOT" && cargo build --release --bin invntr)
fi
mkdir -p "$DST_DIR"
cp "$SRC" "$DST_DIR/invntr-$TRIPLE"
chmod +x "$DST_DIR/invntr-$TRIPLE"
echo "Staged sidecar: $DST_DIR/invntr-$TRIPLE"
