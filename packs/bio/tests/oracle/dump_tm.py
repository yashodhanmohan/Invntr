#!/usr/bin/env python
"""Freeze Biopython's nearest-neighbour Tm for a fixed set of oligos as JSON.

Run (from the repo root), always in isolated mode, from the venv outside the repo:

    ~/.venvs/lifecraft-oracle/bin/python -I tests/oracle/dump_tm.py tests/oracle/expected/tm.json

Biopython is only an oracle we run; no Biopython code is copied into Rust.
Each entry is {"seq": ..., "tm": ...}, where tm is MeltingTemp.Tm_NN with the default
nearest-neighbour table and LifeCraft's default PCR conditions (see COND). Entries with a "cond"
object ({"Na", "Mg", "dNTPs"}, mM) override those three; they cover low Na+ and dNTPs >= Mg2+.
"""
import json
import random
import sys

import Bio
from Bio.SeqUtils import MeltingTemp as mt

COND = dict(dnac1=250, dnac2=0, Na=50, K=0, Tris=0, Mg=1.5, dNTPs=0.2, saltcorr=7)


def sequences():
    rng = random.Random(7)
    out = []
    for _ in range(200):
        n = rng.randint(15, 40)
        out.append("".join(rng.choice("ACGT") for _ in range(n)))
    out.append("AT" * 10)  # all A/T, 20 nt
    out.append("A" * 20)
    out.append("GC" * 10)  # all G/C, 20 nt
    out.append("G" * 20)
    out.append("GAATTCGGATCCGAATTC")  # palindrome (its own reverse complement)
    out.append("acgtTGCAggatccAAGCTTgc")  # mixed case
    # primer plus 5' tail: full oligos (tail + annealing part)
    out.append("GGATCC" + "ATGAAATCTAACAATGCGCTCATCG")
    out.append("GAATTC" + "TCAGGTCGAGGTGGCCCGGCTCCAT")
    out.append("GCGGCCGCTTAATTAA" + "GCTAGCGGAGTGTATACTGGC")
    out.append("CACCGGTCTCA" + "AGGTTTGGCAAAGTGAGAAGTAC")
    out.append("TAATACGACTCACTATAGGG" + "AGACCCAAGCTGGCTAGC")
    return out


def conditions():
    out = [{"Na": 5, "Mg": 1.5, "dNTPs": 2.0}, {"Na": 1, "Mg": 1.5, "dNTPs": 1.5}]
    for i in range(11):  # dNTPs 1.0 to 2.0 in steps of 0.1, at 1 mM Na+
        out.append({"Na": 1, "Mg": 1.5, "dNTPs": round(1.0 + 0.1 * i, 1)})
    return out


def main():
    if len(sys.argv) != 2:
        sys.exit("usage: dump_tm.py OUT.json")
    print(f"Biopython {Bio.__version__}", file=sys.stderr)
    seqs = sequences()
    rows = [{"seq": s, "tm": mt.Tm_NN(s, **COND)} for s in seqs]
    for over in conditions():
        for s in seqs[:3] + seqs[-5:-3]:
            rows.append({"seq": s, "cond": over, "tm": mt.Tm_NN(s, **{**COND, **over})})
    with open(sys.argv[1], "w") as f:
        json.dump(rows, f, indent=1)
        f.write("\n")
    print(f"{len(rows)} entries", file=sys.stderr)


if __name__ == "__main__":
    main()
