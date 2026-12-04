#!/bin/sh
# Builds and installs one or all compiled Rust science packs into instruments/<name>/bin/.
# Usage: sh packs/install.sh [draft|chem|bio|core|science|science2 ...]
set -eu

HERE=$(cd "$(dirname "$0")" && pwd)
if [ $# -eq 0 ]; then
  set -- draft chem bio core science science2
fi

for pack in "$@"; do
  script="$HERE/$pack/install.sh"
  [ -f "$script" ] || { echo "unknown pack: $pack (expected draft, chem, bio, core, science or science2)" >&2; exit 1; }
  sh "$script"
done
