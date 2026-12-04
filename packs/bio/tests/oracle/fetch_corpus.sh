#!/usr/bin/env bash
# Download the public NCBI GenBank records used as the test corpus.
#   tests/oracle/fetch_corpus.sh            -> tests/corpus/*.gb
#   tests/oracle/fetch_corpus.sh --local    -> tests/corpus-local/*.gb (perf-only records, gitignored)
# One efetch request every 0.5 s or slower (NCBI asks for politeness).
# Downloaded data is untrusted: it is only written to disk, never executed.
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"

if [[ "${1:-}" == "--local" ]]; then
  out="$root/tests/corpus-local"
  accessions=(NC_000913)
else
  out="$root/tests/corpus"
  accessions=(L09137 J01749 NC_001416 J00265 NC_001669 AF398636)
fi
mkdir -p "$out"

for acc in "${accessions[@]}"; do
  dest="$out/$acc.gb"
  if [[ -s "$dest" ]]; then
    echo "have $acc"
    continue
  fi
  url="https://eutils.ncbi.nlm.nih.gov/entrez/eutils/efetch.fcgi?db=nuccore&id=${acc}&rettype=gbwithparts&retmode=text"
  echo "fetch $acc"
  curl -fsS --retry 3 -o "$dest.tmp" "$url"
  if ! head -c 5 "$dest.tmp" | grep -q '^LOCUS'; then
    echo "unexpected response for $acc" >&2
    rm -f "$dest.tmp"
    exit 1
  fi
  mv "$dest.tmp" "$dest"
  sleep 0.6
done
