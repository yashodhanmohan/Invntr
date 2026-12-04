#!/usr/bin/env python
"""Writes the hand-made corpus files into tests/corpus.

Original work (MIT OR Apache-2.0). Run from the repo root with the oracle venv:

    ~/.venvs/lifecraft-oracle/bin/python -I tests/oracle/make_handmade.py tests/corpus

multi.gb and messy.gb are built from the downloaded NCBI records L09137 and J01749.
The output is committed, so this only needs re-running if the recipe changes.
"""
import random
import sys
from pathlib import Path


def wrap(seq, width):
    return [seq[i : i + width] for i in range(0, len(seq), width)]


def origin_block(seq):
    out = ["ORIGIN"]
    for i in range(0, len(seq), 60):
        chunk = seq[i : i + 60]
        groups = " ".join(chunk[j : j + 10] for j in range(0, len(chunk), 10))
        out.append(f"{i + 1:>9} {groups}")
    return out


def make_multi(corpus):
    a = (corpus / "L09137.gb").read_text().rstrip("\n") + "\n"
    b = (corpus / "J01749.gb").read_text().rstrip("\n") + "\n"
    (corpus / "multi.gb").write_text(a + b)


def make_messy(corpus):
    text = (corpus / "L09137.gb").read_text()
    lines = text.rstrip("\n").split("\n")
    assert lines[-1] == "//"
    lines = lines[:-1]  # no final //
    out = []
    in_origin = False
    for n, line in enumerate(lines):
        if line.startswith("ORIGIN"):
            in_origin = True
        elif in_origin:
            # tabs instead of the spaces between the 10-base groups on every 3rd line
            if n % 3 == 0:
                head, rest = line[:10], line[10:]
                line = head + rest.replace(" ", "\t")
        else:
            if n % 7 == 0:
                line += "   "  # trailing spaces
            elif n % 11 == 0:
                line += "\t"  # trailing tab
            elif line.startswith("            ") and n % 5 == 0:
                # tab inside a continuation line's text (after the indent)
                words = line.strip().split(" ", 1)
                if len(words) == 2:
                    line = " " * 12 + words[0] + "\t" + words[1]
        out.append(line)
    # a trailing-space-only line and one blank line before the end of the file
    (corpus / "messy.gb").write_bytes(("\r\n".join(out) + "\r\n   \r\n").encode("ascii"))


def make_wrap_origin(corpus):
    # 60 bp circular record. CDS join(51..60,1..8) = ATGGCTAGCA + AGGGTGAA -> M A S K G E.
    head = "AGGGTGAA"  # bases 1..8, the end of the CDS
    tail = "ATGGCTAGCA"  # bases 51..60, the start of the CDS
    middle = "CTGCTCCGTTTACCGGTAAGCGCGATCCTGAATCGGACTTCAGTCCATGG"[:42]
    seq = head + middle + tail
    assert len(seq) == 60, len(seq)
    lines = [
        "LOCUS       WRAPORIGIN                60 bp    DNA     circular SYN 08-NOV-2026",
        "DEFINITION  Hand-made 60 bp circular record with a CDS across the origin.",
        "ACCESSION   WRAPORIGIN",
        "VERSION     WRAPORIGIN.1",
        "KEYWORDS    .",
        "SOURCE      synthetic construct",
        "  ORGANISM  synthetic construct",
        "            other sequences; artificial sequences.",
        "FEATURES             Location/Qualifiers",
        "     source          1..60",
        '                     /organism="synthetic construct"',
        '                     /mol_type="other DNA"',
        "     gene            join(51..60,1..8)",
        '                     /gene="wrapA"',
        "     CDS             join(51..60,1..8)",
        '                     /gene="wrapA"',
        "                     /codon_start=1",
        "                     /transl_table=11",
        '                     /product="origin-spanning test peptide"',
        '                     /translation="MASKGE"',
    ] + origin_block(seq.lower()) + ["//"]
    (corpus / "wrap_origin.gb").write_text("\n".join(lines) + "\n")


def make_fasta(corpus):
    rng = random.Random(20261108)
    bases = "ACGT"
    plain = "".join(rng.choice(bases) for _ in range(300))
    plain = plain[:100] + "GAATTC" + plain[106:]  # one EcoRI site
    (corpus / "plain.fasta").write_text(">plain_demo hand-made 300 bp random sequence\n" + "\n".join(wrap(plain, 70)) + "\n")

    a = "".join(rng.choice(bases) for _ in range(95))
    b = "".join(rng.choice(bases) for _ in range(150))
    b = b[:40] + "ggatcc" + b[46:]  # mixed case, one BamHI site
    b = b[:80].lower() + b[80:].upper()
    text = ">two_a first record, upper case\n" + "\n".join(wrap(a, 60)) + "\n"
    text += ">two_b second record, mixed case\n" + "\n".join(wrap(b, 60)) + "\n"
    (corpus / "two.fasta").write_text(text)


def make_order(corpus):
    # 120 bp linear record with an order() feature (NCBI has no small record that uses order()).
    rng = random.Random(7)
    seq = "".join(rng.choice("ACGT") for _ in range(120))
    lines = [
        "LOCUS       ORDERDEMO                120 bp    DNA     linear   SYN 08-NOV-2026",
        "DEFINITION  Hand-made 120 bp linear record with an order() location.",
        "ACCESSION   ORDERDEMO",
        "VERSION     ORDERDEMO.1",
        "KEYWORDS    .",
        "SOURCE      synthetic construct",
        "  ORGANISM  synthetic construct",
        "            other sequences; artificial sequences.",
        "FEATURES             Location/Qualifiers",
        "     source          1..120",
        '                     /organism="synthetic construct"',
        "     misc_feature    order(10..20,40..50,complement(70..80))",
        '                     /note="three separate pieces, no stated linkage"',
        "     misc_feature    complement(order(5..9,30..35))",
        '                     /note="order under complement"',
    ] + origin_block(seq.lower()) + ["//"]
    (corpus / "order.gb").write_text("\n".join(lines) + "\n")


def make_alt_codes(corpus):
    # 90 bp linear record with two CDSs read with other genetic codes. CDS 1..27 uses table 2
    # (vertebrate mitochondria): TGA is W, ATA is M, AGA is a stop. CDS 31..57 uses table 6
    # (ciliate nuclear): TAA and TAG are Q, TGA is the only stop.
    mito = "ATG" + "TGA" + "ATA" + "TGG" + "AAA" + "CTT" + "TGA" + "GCC" + "AGA"
    cil = "ATG" + "TAA" + "CCC" + "TAG" + "GGG" + "AAA" + "TTT" + "CAG" + "TGA"
    rng = random.Random(90)
    gap = "".join(rng.choice("CG") for _ in range(3))
    tail = "".join(rng.choice("ACGT") for _ in range(90 - 27 - 3 - 27))
    seq = mito + gap + cil + tail
    assert len(seq) == 90 and seq[30:57] == cil
    lines = [
        "LOCUS       ALTCODES                  90 bp    DNA     linear   SYN 08-NOV-2026",
        "DEFINITION  Hand-made 90 bp linear record with CDSs read with genetic codes 2 and 6.",
        "ACCESSION   ALTCODES",
        "VERSION     ALTCODES.1",
        "KEYWORDS    .",
        "SOURCE      synthetic construct",
        "  ORGANISM  synthetic construct",
        "            other sequences; artificial sequences.",
        "FEATURES             Location/Qualifiers",
        "     source          1..90",
        '                     /organism="synthetic construct"',
        "     CDS             1..27",
        "                     /codon_start=1",
        "                     /transl_table=2",
        '                     /product="vertebrate mitochondrial code test peptide"',
        "     CDS             31..57",
        "                     /codon_start=1",
        "                     /transl_table=6",
        '                     /product="ciliate nuclear code test peptide"',
    ] + origin_block(seq.lower()) + ["//"]
    (corpus / "alt_codes.gb").write_text("\n".join(lines) + "\n")


def revcomp(seq):
    return seq[::-1].translate(str.maketrans("ACGTacgt", "TGCAtgca"))


def make_wrap_orf(corpus):
    # Two 1001 bp circular records (1001 is not a multiple of 3 on purpose). Record 1 holds an
    # 81 aa ORF (ATG + 80 codons + TAA) that starts at base 901 and wraps the origin; record 2 is
    # the reverse complement of record 1, so the same ORF sits on the minus strand.
    rng = random.Random(1001)
    n = 1001
    codons = [a + b + c for a in "ACGT" for b in "ACGT" for c in "ACGT"]
    sense = [c for c in codons if c not in ("TAA", "TAG", "TGA")]
    orf = "ATG" + "".join(rng.choice(sense) for _ in range(80)) + "TAA"
    assert len(orf) == 246
    start = 900  # 0-based
    filler = "".join(rng.choice("ACGT") for _ in range(n - len(orf)))
    # linear layout: [orf tail (after the origin)] [filler] [orf head (before the origin)]
    head_len = n - start  # bases of the ORF before the origin (101)
    seq = orf[head_len:] + filler + orf[:head_len]
    assert len(seq) == n and seq[start:] + seq[: len(orf) - head_len] == orf
    cmap = {}
    # translate with the standard code without Biopython (this file only needs the stdlib)
    bases = "TCAG"
    aas = "FFLLSSSSYY**CC*WLLLLPPPPHHQQRRRRIIIMTTTTNNKKSSRRVVVVAAAADDEEGGGG"
    k = 0
    for a in bases:
        for b in bases:
            for c in bases:
                cmap[a + b + c] = aas[k]
                k += 1
    prot = "".join(cmap[orf[i : i + 3]] for i in range(0, len(orf) - 3, 3))
    assert "*" not in prot and len(prot) == 81 and prot[0] == "M"

    def record(name, seq, loc, tr):
        lines = [
            f"LOCUS       {name:<16}{n:>12} bp    DNA     circular SYN 08-NOV-2026",
            f"DEFINITION  Hand-made {n} bp circular record with an ORF across the origin.",
            f"ACCESSION   {name}",
            f"VERSION     {name}.1",
            "KEYWORDS    .",
            "SOURCE      synthetic construct",
            "  ORGANISM  synthetic construct",
            "            other sequences; artificial sequences.",
            "FEATURES             Location/Qualifiers",
            f"     source          1..{n}",
            '                     /organism="synthetic construct"',
            f"     CDS             {loc}",
            "                     /codon_start=1",
            "                     /transl_table=11",
            f'                     /translation="{tr}"',
        ] + origin_block(seq.lower()) + ["//"]
        return "\n".join(lines) + "\n"

    tail_len = len(orf) - head_len  # bases of the ORF after the origin (145)
    rc = revcomp(seq)
    out = record("WRAPORF1", seq, f"join({start + 1}..{n},1..{tail_len})", prot)
    out += record("WRAPORF2", rc, f"complement(join({n - tail_len + 1}..{n},1..{head_len}))", prot)
    (corpus / "wrap_orf.gb").write_text(out)


# ---------------------------------------------------------------------------
# Synthetic SnapGene .dna files (crash and semantics tests for crates/formats/src/snapgene.rs).
# Packet layout as observed in real files: 1-byte type, 4-byte big-endian length, payload.
# These files are built here from nothing; no real SnapGene file is copied or edited.
# ---------------------------------------------------------------------------
import struct


def snap_packet(kind, payload):
    return bytes([kind]) + struct.pack(">I", len(payload)) + payload


def snap_xml(kind, body):
    return snap_packet(kind, ('<?xml version="1.0"?>' + body).encode("utf-8"))


SNAP_COOKIE = snap_packet(9, b"SnapGene" + bytes([0, 1, 0, 14, 0, 16]))


def snap_html(text):
    return "&lt;html&gt;&lt;body&gt;" + text + "&lt;/body&gt;&lt;/html&gt;"


def make_snapgene_valid():
    rng = random.Random(7)
    seq = "".join(rng.choice("ACGT") for _ in range(240))
    seg = lambda r, t="standard", n="": f'<Segment {n}range="{r}" color="#ffffff" type="{t}"/>'
    feats = (
        '<Features nextValidID="5">'
        '<Feature recentID="0" name="Prom" directionality="1" type="promoter">' + seg("11-40")
        + '<Q name="note"><V text="' + snap_html("a &lt;b&gt;bold&lt;/b&gt; and  more\n") + '"/></Q></Feature>'
        '<Feature recentID="1" name="Gene2" directionality="2" type="CDS">'
        + seg("101-130", n='name="sp" ') + seg("131-139", "gap") + seg("140-160")
        + '<Q name="codon_start"><V int="1"/></Q><Q name="pseudo"/></Feature>'
        '<Feature recentID="2" name="Wrapper" type="misc_feature">' + seg("231-10") + '</Feature>'
        '<Feature recentID="3" name="WrapRev" directionality="2" type="misc_feature">' + seg("236-4") + '</Feature>'
        '<Feature recentID="4" name="ignored" type="misc_feature">' + seg("50-60")
        + '<Q name="label"><V text="Custom"/></Q></Feature>'
        "</Features>"
    )
    site = lambda loc, strand, tm, simp="": (
        f'<BindingSite {simp}location="{loc}" boundStrand="{strand}" annealedBases="" meltingTemperature="{tm}"/>'
    )
    prim = lambda i, name, *sites: (
        f'<Primer recentID="{i}" name="{name}" sequence="ACGT">' + "".join(sites) + "</Primer>"
    )
    primers = (
        '<Primers nextValidID="4"><HybridizationParams minContinuousMatchLen="10" minMeltingTemperature="40"/>'
        + prim(0, "Fwd1", site("20-39", 0, 55), site("20-39", 0, 55, 'simplified="1" '))
        + prim(1, "Rev1", site("60-79", 1, 58))
        + prim(2, "Weak", site("150-160", 0, 18))
        + prim(3, "Nowhere")
        + "</Primers>"
    )
    return (
        SNAP_COOKIE
        + snap_packet(0, bytes([3]) + seq.encode())
        + snap_xml(0x0A, feats)
        + snap_xml(0x05, primers)
        + snap_xml(0x06, "<Notes><Type>Synthetic</Type></Notes>")
        + snap_packet(0x07, b"not really a history tree")
        + snap_packet(0x23, b"[]")
    )


def make_snapgene(corpus):
    good = make_snapgene_valid()
    (corpus / "synthetic_valid.dna").write_bytes(good)
    # cut in the middle of the sequence packet
    (corpus / "synthetic_truncated.dna").write_bytes(good[: len(SNAP_COOKIE) + 5 + 100])
    # a packet that says it is longer than the file
    (corpus / "synthetic_length_past_end.dna").write_bytes(SNAP_COOKIE + bytes([0]) + struct.pack(">I", 5000) + b"\x02ACGT")
    # 2 GiB declared, 10 bytes present
    (corpus / "synthetic_2gib.dna").write_bytes(SNAP_COOKIE + bytes([0]) + struct.pack(">I", 0x80000000) + b"\x02ACGTACGTA")
    # a packet type nobody knows, between the sequence and the features
    head = SNAP_COOKIE + snap_packet(0, b"\x02ACGTACGTACGTACGTACGT")
    (corpus / "synthetic_unknown_packet.dna").write_bytes(
        head + snap_packet(0x7F, b"mystery payload") + snap_xml(0x0A, '<Features><Feature name="x" type="gene"><Segment range="2-9" type="standard"/></Feature></Features>')
    )
    # features XML with bytes that are not UTF-8 inside an attribute
    bad = ('<Features><Feature name="caf' ).encode() + b"\xe9\xff\xfe" + ('" type="gene"><Segment range="2-9" type="standard"/></Feature></Features>').encode()
    (corpus / "synthetic_bad_utf8.dna").write_bytes(head + snap_packet(0x0A, b'<?xml version="1.0"?>' + bad))


def make_snapgene_dropped(corpus):
    """A file in which every kind of detail the reader does not import occurs, so that the
    reader's notices can be checked one by one."""
    seq = "".join(random.Random(11).choice("ACGT") for _ in range(100))
    seg = lambda r, t="standard", extra="": f'<Segment range="{r}" color="#ffffff" type="{t}"{extra}/>'
    feat = lambda attrs, body: f'<Feature recentID="0" {attrs}>{body}</Feature>'
    feats = (
        '<Features nextValidID="9">'
        + feat('name="gapped" type="misc_feature"', seg("1-10") + seg("11-14", "gap") + seg("15-20"))
        + feat('name="gapped2" type="misc_feature"', seg("21-30") + seg("31-34", "gap") + seg("35-40"))
        + feat('name="both" type="misc_feature" directionality="3" readingFrame="1"', seg("41-50"))
        + feat('name="odd" type="my feature!"', seg("51-60", "weird", ' translated="1"'))
        + feat('name="quals" type="misc_feature"', seg("61-70")
               + '<Q><V text="no name"/></Q><Q name="empty"><V/></Q><Q name="bad key!"><V text="x"/></Q>')
        + "</Features>"
    )
    site = lambda loc, strand, tm: (
        f'<BindingSite location="{loc}" boundStrand="{strand}" annealedBases="" meltingTemperature="{tm}">'
        '<Component bases="AC"/></BindingSite>'
    )
    primers = (
        '<Primers nextValidID="9"><HybridizationParams minMeltingTemperature="40" minContinuousMatchLen="10"/>'
        '<Primer recentID="0" name="Tailed" sequence="AAAAAAACGTACGTACGTAC" dateAdded="2025-01-01">' + site("10-19", 0, 55) + "</Primer>"
        '<Primer recentID="1" name="Tailed2" sequence="GGGGGGGACGTACGTACGTAC">' + site("30-39", 1, 55) + "</Primer>"
        '<Primer recentID="2" name="Weak" sequence="ACGT">' + site("50-59", 0, 10) + "</Primer>"
        '<Primer recentID="3" name="Nowhere" sequence="ACGT"/>'
        '<Primer recentID="4" name="Lost" sequence="ACGT">' + site("90-300", 0, 55) + "</Primer>"
        "</Primers>"
    )
    data = SNAP_COOKIE + snap_packet(0, bytes([2]) + seq.encode()) + snap_xml(0x0A, feats) + snap_xml(0x05, primers)
    (corpus / "synthetic_dropped.dna").write_bytes(data)


def make_snapgene_tail(corpus):
    """A 150 bp linear file with two primers whose 3' ends anneal to the sequence and whose 5'
    ends carry tails (BamHI on the forward primer, HindIII on the reverse one), and one feature
    between them: the reader imports each tail into /lifecraft_tail, and the PCR tests amplify it."""
    rng = random.Random(13)
    seq = "".join(rng.choice("ACGT") for _ in range(150))
    fwd = "GGATCC" + seq[20:40]
    rev = "AAGCTT" + revcomp(seq[110:130])
    feats = (
        '<Features nextValidID="1"><Feature recentID="0" name="insert" type="misc_feature" directionality="1">'
        '<Segment range="51-100" color="#ffffff" type="standard"/></Feature></Features>'
    )
    site = lambda loc, strand, annealed: (
        f'<BindingSite location="{loc}" boundStrand="{strand}" annealedBases="{annealed}" meltingTemperature="60"/>'
    )
    primers = (
        '<Primers nextValidID="2"><HybridizationParams minMeltingTemperature="40" minContinuousMatchLen="10"/>'
        f'<Primer recentID="0" name="tailF" sequence="{fwd}">' + site("20-39", 0, fwd[6:]) + "</Primer>"
        f'<Primer recentID="1" name="tailR" sequence="{rev}">' + site("110-129", 1, rev[6:]) + "</Primer>"
        "</Primers>"
    )
    data = SNAP_COOKIE + snap_packet(0, bytes([2]) + seq.encode()) + snap_xml(0x0A, feats) + snap_xml(0x05, primers)
    (corpus / "synthetic_tail.dna").write_bytes(data)


def make_snapgene_mismatch(corpus):
    """A 150 bp linear file with three primers on their sites: okF (tailed, matches), mutF (its
    oligo has one mismatch 3 nt from its 3' end, a mutagenic primer) and mutR (its sequence matches
    but its annealedBases record one mismatch). The reader keeps all three at the file's sites and
    names mutF and mutR in a notice, since it shows the template's bases there (Ruling S2-R11)."""
    rng = random.Random(17)
    seq = "".join(rng.choice("ACGT") for _ in range(150))
    swap = {"A": "C", "C": "G", "G": "T", "T": "A"}
    ok = "GGATCC" + seq[20:40]
    mut = seq[60:77] + swap[seq[77]] + seq[78:80]
    rev = revcomp(seq[110:130])
    rev_annealed = rev[:5] + swap[rev[5]] + rev[6:]
    site = lambda loc, strand, annealed: (
        f'<BindingSite location="{loc}" boundStrand="{strand}" annealedBases="{annealed}" meltingTemperature="60"/>'
    )
    primers = (
        '<Primers nextValidID="3"><HybridizationParams minMeltingTemperature="40" minContinuousMatchLen="10"/>'
        f'<Primer recentID="0" name="okF" sequence="{ok}">' + site("20-39", 0, ok[6:]) + "</Primer>"
        f'<Primer recentID="1" name="mutF" sequence="{mut}">' + site("60-79", 0, mut) + "</Primer>"
        f'<Primer recentID="2" name="mutR" sequence="{rev}">' + site("110-129", 1, rev_annealed) + "</Primer>"
        "</Primers>"
    )
    data = SNAP_COOKIE + snap_packet(0, bytes([2]) + seq.encode()) + snap_xml(0x05, primers)
    (corpus / "synthetic_mismatch.dna").write_bytes(data)


def main(argv):
    corpus = Path(argv[1])
    make_multi(corpus)
    make_messy(corpus)
    make_wrap_origin(corpus)
    make_fasta(corpus)
    make_order(corpus)
    make_wrap_orf(corpus)
    make_alt_codes(corpus)
    make_snapgene(corpus)
    make_snapgene_dropped(corpus)
    make_snapgene_tail(corpus)
    make_snapgene_mismatch(corpus)


if __name__ == "__main__":
    main(sys.argv)
