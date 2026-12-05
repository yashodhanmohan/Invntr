#!/bin/sh
# Checks that no pack instrument (a program built by packs/install.sh, bin/bench-*) still asks the
# operating system for a maths function.
#   sh tools/check_maths.sh [instruments folder]
# It does not look at instruments built from their own source package (steam_if97, heat_exchanger):
# those do not link crates/portable-math and use the system's maths library.
# Every pack instrument links crates/portable-math, which answers sin, exp, pow and the rest with the
# same code on every machine. A program that still has one of those names undefined would take it
# from this machine's own maths library, and its readings would differ from another machine's in
# the last digit. Exit 1 names each such program.
set -eu
DIR=${1:-$(cd "$(dirname "$0")/.." && pwd)/instruments}
command -v nm >/dev/null 2>&1 || { echo "check_maths: nm not found, nothing checked" >&2; exit 0; }
NAMES='sin|cos|tan|asin|acos|atan|atan2|sinh|cosh|tanh|asinh|acosh|atanh|exp|exp2|exp10|expm1|log|log2|log10|log1p|pow|hypot|cbrt|fmod|erf|erfc|tgamma|lgamma|sincos|__sincos_stret|__exp10'
case "$(uname -s)" in Darwin) LIST="nm -u" ;; *) LIST="nm -D -u" ;; esac
bad=0; n=0
for b in "$DIR"/*/bin/bench-*; do
  [ -f "$b" ] || continue
  n=$((n + 1))
  # macOS puts an underscore before each name; Linux adds @GLIBC_… after it; f = the float form.
  u=$($LIST "$b" 2>/dev/null | awk '{print $NF}' | sed -e 's/@.*//' -e 's/^_//' | grep -E "^($NAMES)f?$" | tr '\n' ' ' || true)
  if [ -n "$u" ]; then echo "$b still takes from the system maths library: $u"; bad=1; fi
done
[ "$bad" = 0 ] && echo "check_maths: $n pack programs, none takes maths from the operating system"
exit $bad
