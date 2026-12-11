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

# A build record for every program a pack installs: compiler, target, target features, the flags
# cargo used, the libm version in the lock (docs/build-records.md). The kernel writes it, so build
# the kernel first (cargo build --release). Records are kept by the program's hash, outside
# instruments/, so they change no instrument's fingerprint. A pack built by its own install.sh
# alone gets no record, and its runs say "not recorded".
KERNEL="$HERE/../target/release/invntr"
record_builds() {
  if [ -x "$KERNEL" ] && "$KERNEL" help 2>/dev/null | grep -q build-record; then
    "$KERNEL" build-record "$HERE/$1" --instruments="$HERE/../instruments" --by="packs/install.sh $1" \
      || echo "build records for $1 were not written (see above); its runs will say not recorded" >&2
  else
    echo "build records for $1 not written: build the kernel first (cargo build --release), then run this again" >&2
  fi
}

for pack in "$@"; do
  script="$HERE/$pack/install.sh"
  [ -f "$script" ] || { echo "unknown pack: $pack (expected draft, chem, bio, core, science or science2)" >&2; exit 1; }
  sh "$script"
  record_builds "$pack"
done

# No program may still take sin, exp, pow, ... from this machine's own maths library.
sh "$HERE/../tools/check_maths.sh" "$HERE/../instruments"
