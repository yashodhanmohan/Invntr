#!/bin/sh
# Builds the science2 pack (one pure-Rust instrument per src/bin/bench-<name>.rs) and installs each
# binary into instruments/<name>/bin/ (git-ignored). Uses its own target folder; zero Python.
# A file that does not compile is reported and skipped; the others are still installed.
# Usage: sh packs/science2/install.sh [name ...]      (names as folders: orbit_kepler)
set -eu

PACK=$(cd "$(dirname "$0")" && pwd)
BENCH=$(cd "$PACK/../.." && pwd)
TARGET="${CARGO_TARGET_DIR:-$PACK/target}"

if [ $# -eq 0 ]; then
  set -- $(cd "$PACK/src/bin" && ls bench-*.rs | sed -e 's/^bench-//' -e 's/\.rs$//' -e 's/-/_/g')
  (cd "$PACK" && CARGO_TARGET_DIR="$TARGET" cargo build --release --locked --keep-going --bins) || true
fi

failed=""
for name in "$@"; do
  bin="bench-$(printf '%s' "$name" | sed 's/_/-/g')"
  src="$PACK/src/bin/$bin.rs"
  [ -f "$src" ] || { echo "no source for $name ($src)" >&2; failed="$failed $name"; continue; }
  if ! (cd "$PACK" && CARGO_TARGET_DIR="$TARGET" cargo build --release --locked --bin "$bin" >/dev/null 2>&1); then
    echo "does not build: $name" >&2
    failed="$failed $name"
    continue
  fi
  dst="$BENCH/instruments/$name/bin"
  mkdir -p "$dst"
  cp "$TARGET/release/$bin" "$dst/$bin.tmp"
  chmod +x "$dst/$bin.tmp"
  mv "$dst/$bin.tmp" "$dst/$bin"
  echo "installed $bin -> instruments/$name/bin/$bin"
done

if [ -n "$failed" ]; then
  echo "not installed:$failed" >&2
  exit 1
fi
