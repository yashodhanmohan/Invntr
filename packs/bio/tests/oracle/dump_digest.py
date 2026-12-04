#!/usr/bin/env python
"""Freeze Biopython's answers about restriction digests as JSON.

Run (from the repo root), always in isolated mode, from the venv outside the repo:

    ~/.venvs/lifecraft-oracle/bin/python -I tests/oracle/dump_digest.py tests/corpus tests/oracle/expected/digest.json

One entry per (corpus record, enzyme): the fragment lengths Biopython's `catalyse` gives (the
**top-strand** pieces, whose lengths sum to the record's length), the number of cuts its `search`
finds, the enzyme's signed `ovhg` and its `elucidate()` text. LifeCraft's fragments are compared
with `Fragment::top_strand()`, because footprints count a sticky end's bases on both pieces and so
sum to more than the record's length.

`ovhg` is Biopython's sign convention, which is the **opposite** of LifeCraft's `bottom - top`:
EcoRI (a 4-base 5' overhang) is `-4` here and `+4` in LifeCraft.

Biopython is only an oracle we run; no Biopython code is copied into Rust.
"""
import json
import sys
from pathlib import Path

import Bio
from Bio import Restriction as R
from Bio import SeqIO

# Blunt, 5' overhang, 3' overhang and Type IIS cutters, 4 to 8 bases, as spec section 4 asks for.
ENZYMES = (
    "EcoRI HindIII BamHI SmaI KpnI SacI PstI XhoI NotI EcoRV "
    "HaeIII AluI BsaI BsmBI BbsI SapI PaqCI AarI XbaI NcoI"
).split()

# Biopython cannot read messy.gb as written (tabs in the sequence block, no final //). Its content
# is pUC19's, which L09137.gb already covers here, so the digest oracle skips it.
SKIP = {"messy.gb"}


def piece_lengths(enzyme, seq, linear):
    """Biopython's top-strand fragment lengths, and the rotation they were taken at.

    On a circular sequence `catalyse` mis-orders its cuts when a recognition site straddles the
    origin (pUC19 with BsmBI gives pieces of 2728 and 0 bases for a 2686 bp plasmid). The fragment
    lengths of a circular digest do not depend on where the origin is, so the oracle rotates the
    sequence until the cuts are all well away from the origin and `catalyse` is self-consistent:
    the pieces must sum to the length and there must be one per cut. The rotation is recorded.
    """
    cuts = sorted(c - 1 for c in enzyme.search(seq, linear=linear))
    n = len(seq)
    want = len(cuts) + 1 if linear else max(len(cuts), 1)
    for rot in rotations(cuts, n, linear):
        rotated = seq[rot:] + seq[:rot]
        pieces = [len(p) for p in enzyme.catalyse(rotated, linear=linear)]
        if sum(pieces) == n and len(pieces) == want:
            return cuts, pieces, rot
    raise AssertionError(f"{enzyme} on {n} bases: no rotation makes catalyse consistent")


def rotations(cuts, n, linear):
    """Rotations to try: none for a line; then the midpoint of each gap between cuts, widest
    gap first, so that no cut and no site lies near the origin."""
    if linear or len(cuts) < 2:
        return [0]
    gaps = sorted(((b - a, (a + b) // 2) for a, b in zip(cuts, cuts[1:])), reverse=True)
    wrap = (cuts[0] + n - cuts[-1], (cuts[-1] + (cuts[0] + n - cuts[-1]) // 2) % n)
    return [0] + [mid for _, mid in sorted([wrap, *gaps], reverse=True)]


def entries(corpus):
    out = []
    files = sorted(p for p in corpus.iterdir() if p.suffix in (".gb", ".gbk", ".fasta", ".fa"))
    assert files, f"{corpus}: no records"
    for path in files:
        if path.name in SKIP:
            continue
        fmt = "genbank" if path.suffix in (".gb", ".gbk") else "fasta"
        records = list(SeqIO.parse(str(path), fmt))
        assert records, f"{path.name}: no records"
        for idx, rec in enumerate(records):
            topology = rec.annotations.get("topology", "linear") if fmt == "genbank" else "linear"
            assert topology in ("linear", "circular"), f"{path.name}: topology {topology!r}"
            linear = topology == "linear"
            seq = rec.seq.upper()
            for name in ENZYMES:
                enzyme = getattr(R, name, None)
                assert enzyme is not None, f"Biopython has no enzyme {name}"
                cuts, pieces, rot = piece_lengths(enzyme, seq, linear)
                out.append({
                    "file": path.name,
                    "record": idx,
                    "enzyme": name,
                    "topology": topology,
                    "length": len(seq),
                    "cuts": len(cuts),
                    "rotation": rot,
                    "ovhg": enzyme.ovhg,
                    "elucidate": enzyme.elucidate(),
                    "fragments": [{"len": v} for v in pieces],
                })
    return out


def dumps(data):
    """Stable, diff-friendly layout: one line per entry."""
    lines = ["["]
    for i, entry in enumerate(data):
        comma = "," if i < len(data) - 1 else ""
        lines.append(json.dumps(entry, separators=(",", ":"), ensure_ascii=True) + comma)
    lines.append("]")
    return "\n".join(lines) + "\n"


def main(argv):
    if len(argv) != 3:
        print("usage: dump_digest.py <corpus dir> <output file>", file=sys.stderr)
        return 2
    corpus, out = Path(argv[1]), Path(argv[2])
    data = entries(corpus)
    out.parent.mkdir(parents=True, exist_ok=True)
    out.write_text(dumps(data), encoding="utf-8")
    kinds = {"blunt": 0, "five": 0, "three": 0}
    for name in ENZYMES:
        ovhg = getattr(R, name).ovhg
        kinds["blunt" if ovhg == 0 else "five" if ovhg < 0 else "three"] += 1
    cutting = sum(1 for e in data if e["cuts"] > 0)
    print(f"Biopython {Bio.__version__}: {len(data)} entries, {cutting} with at least one cut")
    print(f"{len(ENZYMES)} enzymes: {kinds['blunt']} blunt, {kinds['five']} 5' overhang, {kinds['three']} 3' overhang")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
