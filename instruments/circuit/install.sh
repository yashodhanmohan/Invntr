#!/bin/sh
# Builds the pinned ngspice into bin/ (git-ignored). Run once after a checkout:
#   sh instruments/circuit/install.sh
# ngspice (ngspice.sourceforge.io), release 47, source tarball ngspice-47.tar.gz. Licence: Modified
# BSD for the code this build uses (bin/COPYING lists the exceptions: KLU LGPLv2, OSDI MPLv2,
# XSPICE public domain, tclspice LGPLv2). Built with the system C compiler (Xcode clang), no X11,
# no readline, no OpenMP, no OSDI; XSPICE stays on (ngspice 47 does not build without it), its code
# models are not installed or used. About one minute on an M-series Mac.
# The source is pinned by its sha256. The built binary is not byte-reproducible (two builds on the
# same Mac, same folder and prefix, gave different hashes), so it is not pinned: BIN_SHA256 is the
# build the circuit admission was made with, used only to skip a rebuild; a new build is a new
# binary to the admission gate (hash_files) and must pass `bench admit circuit` again.
set -eu
VERSION=47
TAR_SHA256=894e649651f1838a14095e5a5439e7d3aa63e87ede14d283173fda4fcdef675f
BIN_SHA256=72160c2f887847892dc66efc6ccc0bb732dcf70d70f44c5b799c1546c65b032e
URL="https://downloads.sourceforge.net/project/ngspice/ng-spice-rework/${VERSION}/ngspice-${VERSION}.tar.gz"

here=$(cd "$(dirname "$0")" && pwd)
bin="$here/bin"
if [ -x "$bin/ngspice" ] && [ "$(shasum -a 256 "$bin/ngspice" | cut -d' ' -f1)" = "$BIN_SHA256" ]; then
  echo "ngspice $VERSION already installed"; exit 0
fi
work=/tmp/bench-circuit-ngspice-$VERSION
rm -rf "$work"; mkdir -p "$work"
trap 'rm -rf "$work"' EXIT
curl -fsSL -o "$work/src.tar.gz" "$URL"
got=$(shasum -a 256 "$work/src.tar.gz" | cut -d' ' -f1)
[ "$got" = "$TAR_SHA256" ] || { echo "source checksum mismatch: $got" >&2; exit 1; }
tar xzf "$work/src.tar.gz" -C "$work"
mkdir "$work/build"
cd "$work/build"
"../ngspice-$VERSION/configure" --prefix=/opt/bench-ngspice --without-x --with-readline=no \
  --disable-debug --disable-osdi --disable-openmp --disable-dependency-tracking CFLAGS="-O2" > configure.log 2>&1 \
  || { tail -30 configure.log >&2; exit 1; }
make -j"$(sysctl -n hw.ncpu 2>/dev/null || nproc)" > make.log 2>&1 || { grep -n "error" make.log | head -20 >&2; exit 1; }
mkdir -p "$bin"
cp src/ngspice "$bin/ngspice"
strip "$bin/ngspice" 2>/dev/null || true
cp "../ngspice-$VERSION/COPYING" "$bin/COPYING"
chmod +x "$bin/ngspice"
got=$(shasum -a 256 "$bin/ngspice" | cut -d' ' -f1)
if [ "$got" = "$BIN_SHA256" ]; then
  echo "installed ngspice $VERSION in $bin (binary matches the pinned build)"
else
  echo "installed ngspice $VERSION in $bin; binary sha256 $got differs from the pinned build $BIN_SHA256 (another compiler?): run the selftests (bench admit circuit)" >&2
fi
