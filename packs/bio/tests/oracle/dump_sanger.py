#!/usr/bin/env python
"""Freeze Biopython's answers about the committed Sanger .ab1 files as JSON.

Run (from the repo root), always in isolated mode, from the venv outside the repo:

    ~/.venvs/lifecraft-oracle/bin/python -I tests/oracle/dump_sanger.py tests/corpus/sanger tests/oracle/expected/sanger.json

For each .ab1 file it writes Biopython's PBAS2 (the edited calls, r.seq), PCON2 (per-base
quality), PLOC2 (per-base peak location, signed), FWO_1 (channel order), the four DATA9..12
channels (signed int16), and the abi-trim range recovered by finding the trimmed sequence in the
full sequence. The Rust reader must match these byte for byte (bases, quality, peaks, order and
each channel with sign) and exactly on the trim range.

Biopython is only an oracle we run; no Biopython code is copied into Rust.
"""
import json
import sys
from pathlib import Path

import Bio
from Bio import SeqIO


def dump_one(path):
    raw = SeqIO.read(str(path), "abi")
    annot = raw.annotations["abif_raw"]

    bases = str(raw.seq)  # PBAS2, the edited calls (r.seq); PBAS1 is the original
    quality = list(annot["PCON2"])  # bytes -> per-base Phred ints
    peaks = list(annot["PLOC2"])  # signed shorts, one per base
    order = annot["FWO_1"].decode("ascii")  # e.g. "GATC"
    channels = {f"DATA{c}": list(annot[f"DATA{c}"]) for c in (9, 10, 11, 12)}

    # abi-trim range: Biopython returns the trimmed record; recover the slice bounds by locating
    # the trimmed string in the full string. Assert it is unique so the range is not a guess.
    trimmed = str(SeqIO.read(str(path), "abi-trim").seq)
    if trimmed == "":
        start = finish = 0
    else:
        assert bases.count(trimmed) == 1, f"{path.name}: trimmed sequence is not unique in the read"
        start = bases.find(trimmed)
        finish = start + len(trimmed)

    assert len(quality) == len(bases), f"{path.name}: PCON2 length != base count"
    assert len(peaks) == len(bases), f"{path.name}: PLOC2 length != base count"
    return {
        "bases": bases,
        "quality": quality,
        "peaks": peaks,
        "order": order,
        "channels": channels,
        "trim": [start, finish],
    }


def main():
    if len(sys.argv) != 3:
        sys.exit("usage: dump_sanger.py <corpus/sanger dir> <out sanger.json>")
    corpus = Path(sys.argv[1])
    out = Path(sys.argv[2])
    files = sorted(corpus.glob("*.ab1"))
    if not files:
        sys.exit(f"no .ab1 files in {corpus}")
    print(f"Biopython {Bio.__version__}; {len(files)} Sanger files")
    answers = {path.name: dump_one(path) for path in files}
    for name, a in answers.items():
        print(f"  {name}: {len(a['bases'])} bases, order {a['order']}, trim {a['trim']}")
    out.parent.mkdir(parents=True, exist_ok=True)
    out.write_text(json.dumps(answers, separators=(",", ":")) + "\n", encoding="ascii")
    print(f"wrote {out} ({out.stat().st_size} bytes)")


if __name__ == "__main__":
    main()
