#!/bin/sh
# Builds the draft/FEA pack binaries in release mode and installs them into
# instruments/{draft,drawing,fea2d}/bin/ (git-ignored).
set -eu

PACK=$(cd "$(dirname "$0")" && pwd)
BENCH=$(cd "$PACK/../.." && pwd)
TARGET=$(cd "$PACK" && cargo metadata --no-deps --format-version 1 | python3 -c 'import json,sys; print(json.load(sys.stdin)["target_directory"])')

(cd "$PACK" && cargo build --release --bin bench-draft --bin bench-draft-cli --bin bench-fea2d)

install_bin() {
  bin_name=$1
  inst_name=$2
  dst_dir="$BENCH/instruments/$inst_name/bin"
  mkdir -p "$dst_dir"
  cp "$TARGET/release/$bin_name" "$dst_dir/$bin_name.tmp"
  chmod +x "$dst_dir/$bin_name.tmp"
  mv "$dst_dir/$bin_name.tmp" "$dst_dir/$bin_name"
  echo "installed $bin_name -> instruments/$inst_name/bin/$bin_name"
}

install_bin bench-draft draft
install_bin bench-draft-cli drawing
install_bin bench-fea2d fea2d
