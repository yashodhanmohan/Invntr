#!/usr/bin/env python
"""Freeze Biopython's answers about user-defined enzymes as JSON.

Run (from the repo root), always in isolated mode, from the venv outside the repo:

    ~/.venvs/lifecraft-oracle/bin/python -I tests/oracle/dump_custom.py tests/oracle/expected/custom_enzymes.json

LifeCraft lets a session define an enzyme of its own (`enzyme.define`): a rare cutter, a homing
endonuclease such as I-SceI, or a lab's own site. Bio.Restriction has no I-SceI either, but it does
take a custom enzyme: a class built with its `RestrictionType` metaclass out of the same facts
LifeCraft's notation carries (the site, and where each strand is cut). This script builds two such
enzymes and asks Biopython where they cut and what pieces that leaves.

**What is independent here.** The cut positions *in the site* are ours either way: no database
holds them for a site a lab invented, and for I-SceI they are public biology (the site is
TAGGGATAACAGGGTAAT; the top strand is cut after base 9 and the bottom strand after base 5, counted
along the top strand, which leaves a 4-base 3' overhang). Biopython computes the rest on its own:
where the sites are on both strands of a sequence, which gap each strand is cut at, the fragment
lengths, the sign and length of the overhang, and the `elucidate()` text. `elucidate()` printing
back `TAGGG_ATAA^CAGGGTAAT` is a check of the notation itself, written by code that has never seen
LifeCraft's parser.

Biopython is only an oracle we run; no Biopython code is copied into Rust.
"""
import json
import sys
from pathlib import Path

import Bio
import Bio.Restriction.Restriction as RR
from Bio.Restriction.Restriction import AbstractCut, Defined, Meth_Undep, NonPalindromic, OneCut, Ov3, Ov5, RestrictionType
from Bio.Seq import Seq

# The enzymes LifeCraft's tests define, as (LifeCraft name, LifeCraft notation, site, top cut,
# bottom cut), both cuts counted in bases from the 5' end of the site along the top strand.
# Biopython refuses a hyphen in an enzyme name, so I-SceI is `ISceI` to it and `I-SceI` to us.
CASES = [
    ("I-SceI", "ISceI", "TAGGG_ATAA^CAGGGTAAT", "TAGGGATAACAGGGTAAT", 9, 5),
    # a lab's own site: not palindromic, and a 5' overhang of three bases
    ("Lab.ins1", "Labins1", "AT^GCA_GT", "ATGCAGT", 2, 5),
]


def build(name, site, top, bottom):
    """One custom Biopython enzyme, the way Bio.Restriction builds its own (see Restriction.py:
    a fresh `RestrictionType` per set of bases, then the enzyme class from it)."""
    size = len(site)
    rc = str(Seq(site).reverse_complement())
    overhang = top - bottom
    lo, hi = min(top, bottom), max(top, bottom)
    dct = {
        "site": site,
        "size": size,
        # Biopython counts `fst5` from the 5' end of the site and `fst3` from its 3' end
        "fst5": top,
        "fst3": bottom - size,
        "scd5": None,
        "scd3": None,
        "ovhg": overhang,
        "ovhgseq": site[lo:hi],
        "results": None,
        "dna": None,
        "substrat": "DNA",
        "suppl": (),
        "freq": 4**size,
        "compsite": f"(?=(?P<{name}>{site}))|(?=(?P<{name}_as>{rc}))",
        "charac": (top, bottom - size, None, None, site),
        "opt_temp": 37,
        "inact_temp": 65,
        "id": None,
        "uri": None,
    }
    bases = (NonPalindromic, OneCut, Ov3 if overhang > 0 else Ov5, Defined, Meth_Undep, RR.NotDefined, AbstractCut)
    kind = type.__new__(RestrictionType, "RestrictionType", bases, {})
    return kind(name, bases, dct)


def sequences(site):
    """The sequences the Rust tests use, as (label, sequence, circular). Each is built from the
    site so that the test and the oracle cannot drift apart."""
    rc = str(Seq(site).reverse_complement())
    return [
        # two sites on the forward strand, far apart
        ("two_forward", "CCCC" + site + "GGGGGGGGGG" + site + "AAAA", False),
        # the reverse-complement site: the same enzyme, found on the other strand
        ("reverse", "TTTT" + rc + "CCCCCCCC", False),
        # a circle whose site runs across the origin: the last half of the site is at the end of
        # the sequence and the first half at its start
        ("across_the_origin", site[len(site) // 2 :] + "GGGGGGGGGGGGGGGG" + site[: len(site) // 2], True),
        # no site at all
        ("none", "ACGT" * 12, False),
    ]


def entries():
    out = []
    for ours, theirs, notation, site, top, bottom in CASES:
        enzyme = build(theirs, site, top, bottom)
        assert enzyme.site == site, enzyme.site
        # the notation LifeCraft is given, written back by Biopython from the cut positions alone
        assert enzyme.elucidate() == notation, f"{ours}: Biopython elucidates {enzyme.elucidate()}, not {notation}"
        for label, seq, circular in sequences(site):
            s = Seq(seq)
            cuts = sorted(c - 1 for c in enzyme.search(s, linear=not circular))
            entry = {
                "enzyme": ours,
                "notation": notation,
                "site": site,
                "case": label,
                "seq": seq,
                "length": len(seq),
                "topology": "circular" if circular else "linear",
                "ovhg": enzyme.ovhg,
                "overhang_kind": "three_prime" if enzyme.is_3overhang() else "five_prime",
                "overhang_bases": enzyme.ovhgseq,
                "cuts": cuts,
            }
            # `catalyse` mis-orders its pieces on a circle whose site straddles the origin (see
            # dump_digest.py), so fragment lengths are frozen for the linear cases only
            if not circular:
                entry["fragments"] = [len(p) for p in enzyme.catalyse(s, linear=True)]
            out.append(entry)
    return out


def main(argv):
    if len(argv) != 2:
        print("usage: dump_custom.py <output file>", file=sys.stderr)
        return 2
    out = Path(argv[1])
    data = entries()
    out.parent.mkdir(parents=True, exist_ok=True)
    lines = ["["]
    for i, entry in enumerate(data):
        comma = "," if i < len(data) - 1 else ""
        lines.append(json.dumps(entry, separators=(",", ":"), ensure_ascii=True) + comma)
    lines.append("]")
    out.write_text("\n".join(lines) + "\n", encoding="utf-8")
    print(f"Biopython {Bio.__version__}: {len(data)} entries for {len(CASES)} user-defined enzymes")
    for ours, theirs, notation, site, top, bottom in CASES:
        e = build(theirs, site, top, bottom)
        print(f"  {ours}: {e.elucidate()}, ovhg {e.ovhg} ({e.overhang()})")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
