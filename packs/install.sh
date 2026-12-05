#!/bin/sh
# Builds and installs one or all compiled Rust science packs into instruments/<name>/bin/.
# Usage: sh packs/install.sh [draft|chem|bio|core|science|science2 ...]
set -eu

HERE=$(cd "$(dirname "$0")" && pwd)
if [ $# -eq 0 ]; then
  set -- draft chem bio core science science2
fi

# The same arithmetic on every machine: packs/.cargo/config.toml switches off the compiler's folding
# of maths calls. An exported RUSTFLAGS replaces that file's flags, so the flag is added to it here.
case "${RUSTFLAGS:-}" in
  "" | *disable-fp-call-folding*) ;;
  *) export RUSTFLAGS="$RUSTFLAGS -C llvm-args=-disable-fp-call-folding" ;;
esac

for pack in "$@"; do
  script="$HERE/$pack/install.sh"
  [ -f "$script" ] || { echo "unknown pack: $pack (expected draft, chem, bio, core, science or science2)" >&2; exit 1; }
  sh "$script"
done

# No program may still take sin, exp, pow, ... from this machine's own maths library.
sh "$HERE/../tools/check_maths.sh" "$HERE/../instruments"
