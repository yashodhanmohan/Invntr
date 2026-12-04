#!/usr/bin/env bash
# Fetch real SnapGene .dna files into tests/corpus-local/snapgene/ (gitignored, never committed).
#
# The files are Biopython's test data (Tests/SnapGene/*.dna). Only those files are copied; the
# clone is made in a temporary directory outside the repo and deleted again, so no Biopython
# source stays on disk here. Downloaded files are untrusted data: they are only read as bytes by
# the Rust tests and by Biopython (as an oracle), never executed.
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
out="$root/tests/corpus-local/snapgene"
mkdir -p "$out"

tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
git clone --quiet --depth 1 --filter=blob:none --sparse https://github.com/biopython/biopython.git "$tmp/bp"
git -C "$tmp/bp" sparse-checkout set Tests/SnapGene
count=0
for f in "$tmp"/bp/Tests/SnapGene/*.dna; do
  [[ -f "$f" ]] || continue
  cp "$f" "$out/"
  count=$((count + 1))
done
echo "copied $count .dna files into $out"
[[ "$count" -gt 0 ]]
