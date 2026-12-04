#!/usr/bin/env python
"""Freeze which LOCUS line shapes Biopython reads, as JSON.

Run (from the repo root), always in isolated mode, from the venv outside the repo:

    ~/.venvs/lifecraft-oracle/bin/python -I tests/oracle/dump_locus.py tests/oracle/expected/locus.json

Biopython is only an oracle we run; no Biopython code is copied into Rust.
Every candidate is one LOCUS line in the column layout LifeCraft writes: the name from column 13,
the length right-aligned to column 40 (at least one space between them), ` bp `, the molecule type
in columns 45-54 (`   DNA     `, or 11 spaces when there is none), the topology from column 56,
then either nothing (`trimmed`: the line ends right after the topology) or spaces up to column 79
(`padded`). The names and lengths are those the Rust test writes: a FASTA record (`AF234296.1`,
8958 bp), the synthetic SnapGene file (`synthetic_valid`, 240 bp), a 20-character name and a
30-character name (too long for columns 13-40 with a 4-digit length).

Each entry: the inputs, the exact `line`, and what Biopython made of it: `error` (null when it read
the record), `name`, `length`, `topology`, `molecule_type` and `warnings`. A shape is accepted
when `error` is null, `warnings` is empty and name, length and topology are what was written.
"""
import io
import json
import sys
import warnings

import Bio
from Bio import SeqIO

NAMES = [
    ("AF234296.1", 8958),
    ("synthetic_valid", 240),
    ("pUC19_with_insert_v2", 8958),
    ("a_thirty_character_record_name", 8958),
    # 13 characters, 14 bytes: columns are counted in characters
    ("pUC19_\u0394ins_v2", 8958),
    # a 7-digit length: 20 characters fit, 21 do not
    ("twenty_characters_ab", 1000000),
    ("twenty_one_characters", 1000000),
    # the LOCUS names LifeCraft writes for names too long for the columns (23 characters at
    # 8958 bp): pUC19_PCR_M13-fwd-M13-rev, pUC19_backbone_fragment_1 (and constructs named from
    # it), pUC19_\u0394ins_v2_with_a_long_tail
    ("pUC19_PCR_M13-fwd-M13-r", 8958),
    ("pUC19_backbone_fragment", 8958),
    ("pUC19__ins_v2_with_a_lo", 8958),
    # names that fit but are not a printable-ASCII word: LifeCraft writes these LOCUS names and keeps
    # the real name in a comment (SYNPUC19CV PCR F1-R1, pUC19_\u0394ins_v2, pUC\U0001f9ec)
    ("SYNPUC19CV_PCR_F1-R1", 8958),
    ("pUC19__ins_v2", 8958),
    ("pUC_", 8958),
]

# Full names kept in a COMMENT block when the LOCUS name is shortened, as LifeCraft writes them:
# `LifeCraft name "<name>"`, `\` and `"` escaped with a backslash, any character that is not
# printable ASCII written `\u{hex}`, lines of at most 67 characters after the 12-column indent,
# never split inside an escape, and a space at the start or end of a line written `\u{20}`.
COMMENTED = [
    ("pUC19_PCR_M13-fwd-M13-r", "pUC19 PCR M13-fwd-M13-rev"),
    ("pUC19_backbone_fragment", "pUC19_backbone_fragment_1+insert_fragment_2_from_pBR322_with_a_long_tail_" * 2),
    ("pUC19__ins_v2_with_a_lo", "pUC19_\u0394ins_v2_with_a_long_tail"),
    ("SYNPUC19CV_PCR_F1-R1", "SYNPUC19CV PCR F1-R1"),
    ("pUC19__ins_v2", "pUC19_\u0394ins_v2"),
    ("pUC_", "pUC\U0001f9ec"),
]
WIDTH = 67


def name_comment(name):
    tokens = []
    for c in name:
        if c in '\\"':
            tokens.append("\\" + c)
        elif " " <= c <= "~":
            tokens.append(c)
        else:
            tokens.append("\\u{%x}" % ord(c))
    tokens = ['LifeCraft name "'] + tokens + ['"']
    lines, cur = [], []
    for t in tokens:
        if cur and sum(map(len, cur)) + len(t) > WIDTH:
            lines.append(cur)
            cur = []
        cur.append(t)
    lines.append(cur)
    for line in lines:
        for i in (0, -1):
            if line[i] == " ":
                line[i] = "\\u{20}"
    return ["".join(line) for line in lines]


def locus(name, length, mol, topology, end):
    n = str(length)
    pad = max(1, 28 - len(name) - len(n))
    line = f"LOCUS       {name}{' ' * pad}{n} bp "
    line += f"   {mol:<7} " if mol else " " * 11
    line += "linear  " if topology == "linear" else "circular"
    line = line.rstrip()
    if end == "padded":
        line = line.ljust(79)
    return line


def record(line, length, comment=()):
    seq = "a" * length
    rows = "".join(f"{i + 1:>9} " + " ".join(seq[j : j + 10] for j in range(i, min(i + 60, length), 10)) + "\n" for i in range(0, length, 60))
    block = "".join(("COMMENT     " if i == 0 else "            ") + c + "\n" for i, c in enumerate(comment))
    return f"{line}\n{block}FEATURES             Location/Qualifiers\nORIGIN\n{rows}//\n"


def read(text):
    """Biopython's reading of one record: (record or None, error or None, warnings)"""
    with warnings.catch_warnings(record=True) as w:
        warnings.simplefilter("always")
        try:
            r, err = SeqIO.read(io.StringIO(text), "genbank"), None
        except ValueError as x:
            r, err = None, str(x).split("\n")[0]
    return r, err, sorted({str(x.message).split("\n")[0] for x in w})


def main(out):
    entries = []
    for name, length in NAMES:
        for mol in ["", "DNA"]:
            for topology in ["linear", "circular"]:
                for end in ["trimmed", "padded"]:
                    line = locus(name, length, mol, topology, end)
                    e = {"name_in": name, "length_in": length, "mol_in": mol, "topology_in": topology, "end": end, "line": line}
                    r, err, warned = read(record(line, length))
                    if r is None:
                        e.update(error=err, name=None, length=None, topology=None, molecule_type=None)
                    else:
                        e.update(error=None, name=r.name, length=len(r.seq), topology=r.annotations.get("topology"), molecule_type=r.annotations.get("molecule_type"))
                    e["warnings"] = warned
                    e["accepted"] = e["error"] is None and not e["warnings"] and e["name"] == name and e["length"] == length and e["topology"] == topology
                    entries.append(e)
    comments = []
    for short, full in COMMENTED:
        line = locus(short, 8958, "DNA", "circular", "padded")
        lines = name_comment(full)
        text = record(line, 8958, lines)
        r, err, warned = read(text)
        # the file is plain ASCII, so a reader that decodes it as cp1252 (Windows) or Latin-1 reads the same columns
        c = {"locus_name": short, "full_name": full, "comment_lines": lines, "ascii": text.isascii(), "error": err, "warnings": warned}
        c["topology"] = r.annotations.get("topology") if r else None
        c["comment"] = r.annotations.get("comment") if r else None
        c["accepted"] = c["ascii"] and err is None and not warned and r.name == short and c["topology"] == "circular" and c["comment"] == "\n".join(lines)
        comments.append(c)
    with open(out, "w") as f:
        json.dump({"biopython": Bio.__version__, "entries": entries, "comments": comments}, f, indent=1)
        f.write("\n")
    for e in entries:
        print("ACCEPT" if e["accepted"] else "reject", repr(e["line"]), e["error"] or "", e["topology"], e["warnings"])
    for c in comments:
        print("ACCEPT" if c["accepted"] else "reject", c["comment_lines"], c["error"] or "", c["warnings"], repr(c["comment"])[:80])
    print(f"Biopython {Bio.__version__}: {sum(e['accepted'] for e in entries)} of {len(entries)} shapes accepted, {sum(c['accepted'] for c in comments)} of {len(comments)} name comments")


if __name__ == "__main__":
    main(sys.argv[1])
