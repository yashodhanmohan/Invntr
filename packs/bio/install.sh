#!/bin/sh
# Builds the biology pack binary in release mode and installs it into
# instruments/life/bin/ (git-ignored).
set -eu

PACK=$(cd "$(dirname "$0")" && pwd)
BENCH=$(cd "$PACK/../.." && pwd)
TARGET=$(cd "$PACK" && cargo metadata --no-deps --format-version 1 | python3 -c 'import json,sys; print(json.load(sys.stdin)["target_directory"])')

(cd "$PACK" && cargo build --release --bin bench-life)

dst_dir="$BENCH/instruments/life/bin"
mkdir -p "$dst_dir"
cp "$TARGET/release/bench-life" "$dst_dir/bench-life.tmp"
chmod +x "$dst_dir/bench-life.tmp"
mv "$dst_dir/bench-life.tmp" "$dst_dir/bench-life"
echo "installed bench-life -> instruments/life/bin/bench-life"
