#!/usr/bin/env python
"""Freeze Biopython's answers about the test corpus as JSON.

Run (from the repo root), always in isolated mode, from the venv outside the repo:

    ~/.venvs/lifecraft-oracle/bin/python -I tests/oracle/dump.py tests/corpus tests/oracle/expected

With --snapgene it reads real SnapGene files from a local folder instead (see README.md):

    ~/.venvs/lifecraft-oracle/bin/python -I tests/oracle/dump.py --snapgene tests/corpus-local/snapgene tests/corpus-local/expected

Biopython is only an oracle we run; no Biopython code is copied into Rust.
See tests/oracle/README.md for the exact meaning of every field.
All coordinates are 0-based half-open.
"""
import hashlib
import io
import json
import sys
from collections import defaultdict
from pathlib import Path

import Bio
from Bio import SeqIO
from Bio.Restriction import RestrictionBatch
from Bio.Restriction import Restriction as _R
from Bio.SeqFeature import AfterPosition, BeforePosition, CompoundLocation
from Bio.Seq import Seq

# The enzyme set is crates/bio/data/enzymes.tsv (written by make_enzymes.py); only the first column
# (the name) is read here.
ENZYME_TSV = Path(__file__).resolve().parents[2] / "crates" / "bio" / "data" / "enzymes.tsv"

# Biopython cannot read these files as they are (tabs inside the sequence block, no final //).
# For them the oracle parses an in-memory cleaned copy (CRLF -> LF, tabs -> spaces, trailing
# whitespace stripped, trailing blank lines dropped, "//" appended), and dump.py asserts that the
# result equals the answers for the named clean source record. So the messy file's expected JSON
# is, by construction, pUC19's: the Rust reader must reach the same model from the messy bytes.
MESSY_OF = {"messy.gb": "L09137.gb"}

MIN_AA = 75
STOPS = ("TAA", "TAG", "TGA")


def load_enzyme_names():
    names = []
    for line in ENZYME_TSV.read_text(encoding="ascii").splitlines():
        if line and not line.startswith("#"):
            names.append(line.split("\t")[0])
    assert names and len(set(names)) == len(names), f"{ENZYME_TSV}: empty or duplicate names"
    return names


# ---------------------------------------------------------------------------
# ORF rule (Task 5 implements the same rule; the text is copied into README.md)
#
# Start codon ATG only. A stop (TAA, TAG, TGA) is required; an open end at the end of a
# linear sequence is not an ORF. For each stop codon only the longest ORF is reported: from
# the most upstream in-frame ATG with no stop between it and that stop (nested ATGs are not
# reported separately). `end` includes the stop codon. Length in aa excludes the stop and
# must be >= 75. Both strands. On circular records an ORF may wrap the origin but may not be
# longer than the sequence. Output is sorted by (start, strand).
# ---------------------------------------------------------------------------
def _codon(s, p, n, circular):
    """Codon starting at p; wraps the origin when circular, else '' if it runs off the end."""
    if p + 3 <= n:
        return s[p : p + 3]
    if circular and n >= 3:
        return (s + s)[p : p + 3]
    return ""


def _orfs_one_strand(s, circular):
    """ORFs on one strand string s (upper case). Returns [(start, length_nt_with_stop)] in the
    coordinates of s; the ORF occupies s[start .. start+length), mod n when circular."""
    n = len(s)
    longest = {}  # stop codon start position -> (length, start)
    for i in range(n):
        if _codon(s, i, n, circular) != "ATG":
            continue
        k = 0
        while 3 * (k + 1) <= n:
            p = i + 3 * k
            c = _codon(s, p, n, circular)
            if c == "":
                break  # open end of a linear sequence: not an ORF
            if c in STOPS:
                length = 3 * (k + 1)
                if length // 3 - 1 >= MIN_AA:
                    stop_pos = p % n
                    if stop_pos not in longest or longest[stop_pos][0] < length:
                        longest[stop_pos] = (length, i)
                break
            k += 1
    return [(start, length) for (length, start) in longest.values()]


def find_orfs(seq_upper, circular):
    n = len(seq_upper)
    out = []
    if n < 3:
        return out
    rc = str(Seq(seq_upper).reverse_complement())
    for strand, s in ((1, seq_upper), (-1, rc)):
        for start_s, length in _orfs_one_strand(s, circular):
            if strand == 1:
                start = start_s
            else:
                start = (n - start_s - length) % n
            end = start + length
            if end > n:
                end -= n
            out.append([start, end, strand])
    out.sort(key=lambda o: (o[0], o[2]))
    return out


def _linear_orfs_crosscheck(seq_upper):
    """A second, frame-by-frame implementation of the rule for linear sequences, used only
    to check find_orfs() on every linear record."""
    n = len(seq_upper)
    rc = str(Seq(seq_upper).reverse_complement())
    out = []
    for strand, s in ((1, seq_upper), (-1, rc)):
        for frame in range(3):
            first_atg = None
            for p in range(frame, n - 2, 3):
                c = s[p : p + 3]
                if c == "ATG" and first_atg is None:
                    first_atg = p
                elif c in STOPS:
                    if first_atg is not None and (p - first_atg) // 3 >= MIN_AA:
                        a, b = first_atg, p + 3
                        out.append([a, b, 1] if strand == 1 else [n - b, n - a, -1])
                    first_atg = None
    out.sort(key=lambda o: (o[0], o[2]))
    return out


def _canonical_circular(orfs, n, shift=0):
    """ORFs as a set of (start, length, strand) in the coordinates of the unrotated sequence."""
    out = set()
    for start, end, strand in orfs:
        length = (end - start) % n or n
        out.add(((start + shift) % n, length, strand))
    return out


def _check_rotation_invariance(seq_upper, orfs, rec_id):
    """A circular molecule has the same ORFs wherever its origin is: rotate the sequence and
    the set of ORFs, mapped back, must not change."""
    n = len(seq_upper)
    if n < 3:
        return
    base = _canonical_circular(orfs, n)
    for k in sorted({1, 7, n // 2, n - 1}):
        rotated = seq_upper[k:] + seq_upper[:k]  # base k of the original is now base 0
        got = _canonical_circular(find_orfs(rotated, True), n, shift=k)
        assert got == base, f"circular ORFs of {rec_id} change when the origin moves by {k}"


# ---------------------------------------------------------------------------
def location_parts(loc):
    parts = loc.parts if isinstance(loc, CompoundLocation) else [loc]
    return [[int(p.start), int(p.end), int(p.strand) if p.strand is not None else 0] for p in parts]


def feature_json(f):
    loc = f.location
    operator = loc.operator if isinstance(loc, CompoundLocation) else None
    quals = []
    for key, values in f.qualifiers.items():
        if isinstance(values, (list, tuple)):
            for v in values:
                quals.append([key, v])
        else:
            quals.append([key, values])
    return {
        "type": f.type,
        "location": location_parts(loc),
        "operator": operator,
        "partial_start": isinstance(loc.start, BeforePosition),
        "partial_end": isinstance(loc.end, AfterPosition),
        "qualifiers": quals,
    }


def translate_trim(dna, table):
    dna = dna[: len(dna) - len(dna) % 3]
    return str(Seq(dna).translate(table=table, cds=False))


def cds_translation(rec, f):
    ex = str(f.extract(rec.seq)).upper()
    cs = int(f.qualifiers.get("codon_start", ["1"])[0])
    table = int(f.qualifiers.get("transl_table", ["1"])[0])
    return translate_trim(ex[cs - 1 :], table)


def six_frame(seq_upper):
    n = len(seq_upper)
    rc = str(Seq(seq_upper).reverse_complement())
    out = []
    for s in (seq_upper, rc):
        for frame in range(3):
            out.append(translate_trim(s[frame:], 1))
    return out


def sites(seq_upper, circular, names):
    present, unverified = [], []
    for name in names:
        (present if hasattr(_R, name) else unverified).append(name)
    batch = RestrictionBatch(present)
    result = batch.search(Seq(seq_upper), linear=not circular)
    n = len(seq_upper)
    out = {}
    for name in present:
        enzyme = getattr(_R, name)
        cuts = [p - 1 for p in result[enzyme]]
        if circular:
            cuts = [c % n for c in cuts]
        out[name] = sorted(cuts)
    return out, unverified


def record_json(rec, topology):
    seq_upper = str(rec.seq).upper()
    circular = topology == "circular"
    feats = [feature_json(f) for f in rec.features]
    translations = {}
    for i, f in enumerate(rec.features):
        if f.type == "CDS":
            try:
                translations[str(i)] = cds_translation(rec, f)
            except Exception as e:  # noqa: BLE001 - report loudly, do not hide
                print(f"  warning: no translation for feature {i} of {rec.id}: {e}", file=sys.stderr)
    orfs = find_orfs(seq_upper, circular)
    if not circular:
        assert orfs == _linear_orfs_crosscheck(seq_upper), f"ORF cross-check failed for {rec.id}"
    else:
        _check_rotation_invariance(seq_upper, orfs, rec.id)
    site_map, unverified = sites(seq_upper, circular, load_enzyme_names())
    return {
        "name": rec.name,
        "topology": topology,
        "length": len(seq_upper),
        "seq_sha256": hashlib.sha256(seq_upper.encode("ascii")).hexdigest(),
        "features": feats,
        "translations": translations,
        "six_frame": six_frame(seq_upper),
        "orfs_75": orfs,
        "sites": site_map,
        "unverified": unverified,
    }


def genetic_codes_json():
    """Every NCBI genetic code Biopython knows: per table, the amino acid of each of the 64 codons
    in T, C, A, G order (a stop codon with no amino acid is '*'), and the stop and start codons."""
    from Bio.Data import CodonTable

    order = [a + b + c for a in "TCAG" for b in "TCAG" for c in "TCAG"]
    out = {}
    for tid in sorted(CodonTable.unambiguous_dna_by_id):
        t = CodonTable.unambiguous_dna_by_id[tid]
        out[str(tid)] = {
            "name": t.names[0],
            "amino_acids": "".join(t.forward_table.get(c, "*") for c in order),
            "stops": sorted(t.stop_codons, key=order.index),
            "starts": sorted(t.start_codons, key=order.index),
        }
    return json.dumps(out, indent=1, sort_keys=False) + "\n"


def dumps(obj):
    """Stable, diff-friendly layout: one line per top-level field, one line per feature."""
    lines = ["{"]
    keys = list(obj.keys())
    for ki, key in enumerate(keys):
        val = obj[key]
        comma = "," if ki < len(keys) - 1 else ""
        if key == "features":
            lines.append('"features":[')
            for fi, f in enumerate(val):
                fc = "," if fi < len(val) - 1 else ""
                lines.append(json.dumps(f, separators=(",", ":"), ensure_ascii=True) + fc)
            lines.append("]" + comma)
        else:
            lines.append(f'{json.dumps(key)}:{json.dumps(val, separators=(",", ":"), ensure_ascii=True)}{comma}')
    lines.append("}")
    return "\n".join(lines) + "\n"


# ---------------------------------------------------------------------------
# enzymes.json: what Biopython says about each enzyme in enzymes.tsv, and probes.
#
# enzyme_defs: {"name": {"site", "top", "bottom", "elucidate"}}. `top` and `bottom` are the cut
# positions on the two strands counted from the 5' end of the site: Biopython's fst5 and
# size + fst3. They are checked here against Biopython's elucidate() text (the position of ^ and _
# once the padding letters in front of the site are taken off). elucidate() draws two enzymes
# wrongly (blunt cuts 5 bases past the site); they are listed in ELUCIDATE_QUIRKS.
#
# probes: one tiny sequence per enzyme and orientation, with random flanks of 0-25 bases, and
# Biopython's answer (0-based cut-gap indices, as in `sites`) for it read as linear. `circ_seq` is
# the same sequence padded with random bases to at least 60 and rotated by a random amount (so the
# site often runs across the origin), with Biopython's answer read as circular. They pin cuts
# outside the site, the reverse strand, cuts that fall off the end of a linear sequence and the
# wrap round the origin.
# ---------------------------------------------------------------------------
ELUCIDATE_QUIRKS = {"SchI", "MlyI"}
IUPAC_OPTIONS = {
    "A": "A", "C": "C", "G": "G", "T": "T", "R": "AG", "Y": "CT", "S": "CG", "W": "AT",
    "K": "GT", "M": "AC", "B": "CGT", "D": "AGT", "H": "ACT", "V": "ACG", "N": "ACGT",
}
COMPLEMENT = str.maketrans("ACGT", "TGCA")


def elucidate_cuts(enzyme):
    text = enzyme.elucidate()
    letters = text.replace("^", "").replace("_", "")
    lead = letters.find(enzyme.site)
    assert lead >= 0, f"{enzyme}: site not in {text}"

    def pos(ch):
        i = text.find(ch)
        return None if i < 0 else len(text[:i].replace("^", "").replace("_", "")) - lead

    return pos("^"), pos("_")


def enzyme_defs(names):
    import Bio.Restriction.Restriction as R

    defs = {}
    for name in names:
        e = getattr(R, name)
        top, bottom = e.fst5, e.size + e.fst3
        if name not in ELUCIDATE_QUIRKS:
            assert elucidate_cuts(e) == (top, bottom), f"{name}: elucidate() disagrees with fst5/fst3"
        defs[name] = {"site": e.site, "top": top, "bottom": bottom, "elucidate": e.elucidate()}
    return defs


def probe_sites(enzyme, seq, linear):
    cuts = [p - 1 for p in RestrictionBatch([enzyme]).search(Seq(seq), linear=linear)[enzyme]]
    if not linear:
        cuts = [c % len(seq) for c in cuts]
    return sorted(cuts)


def enzyme_probes(names):
    import random
    import Bio.Restriction.Restriction as R

    rng = random.Random(20261108)
    probes = []
    for name in names:
        e = getattr(R, name)
        site = "".join(rng.choice(IUPAC_OPTIONS[c]) for c in e.site)
        for reverse in (False, True):
            core = site.translate(COMPLEMENT)[::-1] if reverse else site
            left = "".join(rng.choice("ACGT") for _ in range(rng.randint(0, 25)))
            right = "".join(rng.choice("ACGT") for _ in range(rng.randint(0, 25)))
            seq = left + core + right
            circ = seq
            while len(circ) < 60:
                circ += rng.choice("ACGT")
            k = rng.randrange(len(circ))
            circ = circ[k:] + circ[:k]
            probes.append({
                "enzyme": name,
                "seq": seq,
                "linear": probe_sites(e, seq, True),
                "circ_seq": circ,
                "circular": probe_sites(e, circ, False),
            })
    return probes


def enzymes_json(names):
    defs = enzyme_defs(names)
    probes = enzyme_probes(names)
    lines = ["{", '"enzyme_defs":{']
    items = list(defs.items())
    for i, (k, v) in enumerate(items):
        lines.append(f'{json.dumps(k)}:{json.dumps(v, separators=(",", ":"))}{"," if i < len(items) - 1 else ""}')
    lines.append("},")
    lines.append('"probes":[')
    for i, p in enumerate(probes):
        lines.append(json.dumps(p, separators=(",", ":")) + ("," if i < len(probes) - 1 else ""))
    lines.append("]")
    lines.append("}")
    return "\n".join(lines) + "\n"


def clean_messy(text):
    lines = [ln.replace("\t", " ").rstrip() for ln in text.replace("\r\n", "\n").split("\n")]
    while lines and lines[-1] == "":
        lines.pop()
    assert lines and lines[-1] != "//", "messy file already ends with //"
    return "\n".join(lines) + "\n//\n"


def count_wrapped_qualifiers(corpus):
    """Count qualifiers in the raw .gb text whose value continues onto a following line."""
    counts = {"note": 0, "translation": 0}
    for path in sorted(corpus.glob("*.gb")):
        text = path.read_text(encoding="utf-8", errors="replace")
        for line in text.splitlines():
            t = line.strip()
            for q in counts:
                if t.startswith(f'/{q}="') and t.count('"') % 2 == 1:
                    counts[q] += 1
    return counts


def snapgene_json(path):
    """What Biopython reads from one SnapGene .dna file (--snapgene mode). `name` is the file
    name without its extension, which is how the Rust reader names the record; `bio_name` is
    what Biopython calls it. Features are the same shape as in the GenBank answers."""
    rec = SeqIO.read(str(path), "snapgene")
    seq_upper = str(rec.seq).upper()
    feats = [feature_json(f) for f in rec.features]
    return {
        "name": path.stem,
        "bio_name": rec.name,
        "topology": rec.annotations["topology"],
        "length": len(seq_upper),
        "seq_sha256": hashlib.sha256(seq_upper.encode("ascii")).hexdigest(),
        "primer_count": sum(1 for f in feats if f["type"] == "primer_bind"),
        "features": feats,
    }


def main_snapgene(argv):
    """dump.py --snapgene <dir of .dna files> <output dir>: one <stem>.json per file."""
    if len(argv) != 4:
        print("usage: dump.py --snapgene <dir with .dna files> <output dir>", file=sys.stderr)
        return 2
    src, outdir = Path(argv[2]), Path(argv[3])
    files = sorted(src.glob("*.dna"))
    if not files:
        print(f"{src}: no .dna files (run tests/oracle/fetch_local_dna.sh)", file=sys.stderr)
        return 1
    outdir.mkdir(parents=True, exist_ok=True)
    print(f"Biopython {Bio.__version__}")
    keep = set()
    for path in files:
        data = snapgene_json(path)
        (outdir / f"{path.stem}.json").write_text(dumps(data), encoding="utf-8")
        keep.add(f"{path.stem}.json")
        print(f"{path.stem}.json: {data['topology']} {data['length']} bp, "
              f"{len(data['features'])} features, {data['primer_count']} primers")
    for stale in sorted(p.name for p in outdir.glob("*.json") if p.name not in keep):
        (outdir / stale).unlink()
        print(f"removed stale {stale}")
    return 0


# ---------------------------------------------------------------------------
# PCR (pcr.json). Cases are hand-written in tests/oracle/pcr_cases.json.
#
# Binding: a primer binds where its 3'-most k bases (k = min3 clamped to 10..30, then to the
# primer's length) match the template exactly (A/C/G/T only, case ignored): on the top strand for
# the forward primer, on the bottom strand (the reverse complement found on the top strand) for the
# reverse primer, and across the origin of a circular template. The annealing part then grows
# toward the primer's 5' end while the bases keep matching, never longer than the template; the
# rest of the primer, 5' of it, is the tail.
#
# Pair rule: s = the forward site's annealing start, e = the reverse site's annealing end (top
# strand, unwrapped). L = e - s on a linear template; on a circle L = ((e - s - 1) mod n) + 1, the
# distance going downstream (1..n). The pair gives a product when L >= both annealing lengths, so
# the amplified part holds both sites. On a circle every (+, -) pair is downstream one way round,
# so primers that face apart amplify the rest of the circle (inverse PCR); on a line they give
# nothing. Product = forward tail + template[s : s+L] (wrapping by concatenation) + reverse
# complement of the reverse tail. Products are sorted by (s, L).
# ---------------------------------------------------------------------------
PCR_CASES = Path(__file__).resolve().parent / "pcr_cases.json"
ACGT = "ACGT"


def _pcr_sites(t, circular, primer, min3, strand):
    n = len(t)
    k = min(max(min3, 10), 30, len(primer))
    head = len(primer) - k
    seed = primer[head:]
    assert all(c in ACGT for c in seed), f"seed {seed} is not A/C/G/T"
    look = seed if strand == 1 else str(Seq(seed).reverse_complement())
    s = t + (t[: k - 1] if circular else "")
    out = []
    for p in range(len(s) - k + 1):
        if s[p : p + k] != look:
            continue
        ext = 0
        while ext < head and k + ext < n:
            pb = primer[head - 1 - ext]
            if strand == 1:
                q = p - 1 - ext
                tb = t[q % n] if circular else (t[q] if q >= 0 else None)
            else:
                q = p + k + ext
                tb = t[q % n] if circular else (t[q] if q < n else None)
                tb = str(Seq(tb).complement()) if tb is not None and tb in ACGT else None
            if pb not in ACGT or tb != pb:
                break
            ext += 1
        start = (p - ext) % n if strand == 1 else p
        out.append({"start": start, "len": k + ext, "tail": primer[: head - ext]})
    return out


def pcr_products(template, circular, fwd, rev, min3):
    t, fwd, rev = template.upper(), fwd.upper(), rev.upper()
    n = len(t)
    seq = Seq(t)
    out = []
    for f in _pcr_sites(t, circular, fwd, min3, 1):
        for r in _pcr_sites(t, circular, rev, min3, -1):
            s, e = f["start"], r["start"] + r["len"]
            length = ((e - s - 1) % n) + 1 if circular else e - s
            if length < f["len"] or length < r["len"]:
                continue
            middle = (seq + seq)[s : s + length] if circular else seq[s : s + length]
            product = Seq(f["tail"]) + middle + Seq(r["tail"]).reverse_complement()
            p = str(product)
            # independent of the annealing extension: the oligos sit at the ends, whole
            assert p.startswith(fwd) and p.endswith(str(Seq(rev).reverse_complement())), "product ends"
            end = s + length
            out.append({
                "seq": p,
                "template_start": s,
                "template_end": end - n if end > n else end,
                "wraps": end > n,
                "fwd_tail": f["tail"],
                "rev_tail": r["tail"],
            })
    out.sort(key=lambda d: (d["template_start"], len(d["seq"]) - len(d["fwd_tail"]) - len(d["rev_tail"])))
    return out


def pcr_json(corpus):
    cases = json.loads(PCR_CASES.read_text(encoding="utf-8"))["cases"]
    out = []
    for case in cases:
        rec = SeqIO.read(str(corpus / case["file"]), "genbank")
        circular = rec.annotations.get("topology", "linear") == "circular"
        products = pcr_products(str(rec.seq), circular, case["fwd"], case["rev"], case["min3"])
        entry = {k: case[k] for k in ("name", "file", "fwd_name", "rev_name", "fwd", "rev", "min3")}
        entry["products"] = products
        out.append(entry)
        print(f"pcr {case['name']}: {[len(p['seq']) for p in products]} bp")
    return json.dumps({"cases": out}, indent=1) + "\n"


# ---------------------------------------------------------------------------
# Cloning (clone.json). Cases are hand-written in tests/oracle/clone_cases.json.
#
# A part is a window of its input's top strand: `start` (0-based) and `len`, the footprint length,
# which holds the single-stranded bases of both ends and may run across the origin of a circle.
# A join keeps the upstream footprint whole and drops `overhang` bases from the front of the
# downstream one; the join that closes a circle drops `close` bases from the back of the last part
# instead. So the product is
#
#     parts[0] + parts[1][o1:] + ... + parts[k][ok:],  minus the last `close` bases.
#
# Two independent checks run while the products are built:
#
# - For a case that names enzymes, every part boundary must be a cut Biopython finds. Biopython
#   reports the 1-based base after the top-strand cut, so `cut = position - 1`, and the other
#   strand is cut at `cut - ovhg` (its `ovhg` has the opposite sign to LifeCraft's bottom - top).
#   A footprint runs from the lower of the two to the higher of the two at the next break.
# - For a Golden Gate case, no kept part may hold the enzyme's recognition sequence on either
#   strand, and every piece the digest leaves over must hold one: that is what makes the case a
#   test of dropping a fragment the enzyme could no longer cut.
#
# For a Gibson case there are no enzymes: the overlap of each ordered pair is computed here as the
# longest exact match between the end of one piece and the start of the next, checked against the
# case's declared `overhang`, and checked to occur exactly twice across the whole input (on either
# strand), which is what makes the arrangement the only one.
# ---------------------------------------------------------------------------
CLONE_CASES = Path(__file__).resolve().parent / "clone_cases.json"
MAX_OVERLAP = 60


def _wrap(seq, start, length):
    n = len(seq)
    return "".join(seq[(start + k) % n] for k in range(length))


def _rc(seq):
    return str(Seq(seq).reverse_complement())


def _clone_inputs(case, corpus):
    """Every input of a case as (name, upper-case sequence, circular)."""
    out = []
    for spec in case["inputs"]:
        if "file" in spec:
            rec = SeqIO.read(str(corpus / spec["file"]), "genbank")
            out.append((spec["file"], str(rec.seq).upper(),
                        rec.annotations.get("topology", "linear") == "circular"))
        else:
            out.append((spec["name"], spec["seq"].upper(), spec["topology"] == "circular"))
    return out


def _breaks(seq, circular, names):
    """Every double-strand break the named enzymes make, as (lower cut, higher cut)."""
    out = set()
    n = len(seq)
    for name in names:
        enzyme = getattr(_R, name)
        for position in enzyme.search(Seq(seq), linear=not circular):
            top = (position - 1) % n
            bottom = (top - enzyme.ovhg) % n
            out.add((min(top, bottom), max(top, bottom)))
    assert out, f"{names} do not cut this input"
    return out


def _check_part_is_a_fragment(seq, circular, names, part):
    """Both ends of a part must be cuts Biopython found."""
    n = len(seq)
    breaks = _breaks(seq, circular, names)
    start, end = part["start"] % n, (part["start"] + part["len"]) % n
    assert any(lo == start for lo, _ in breaks), f"{start} is not a cut of {names}"
    assert any(hi == end for _, hi in breaks), f"{end} is not a cut of {names}"


def _check_sites_are_gone(seq, circular, names, kept):
    """No kept part holds the enzyme's site, and every piece left over does."""
    for name in names:
        site = str(getattr(_R, name).site).upper()
        for footprint in kept:
            assert site not in footprint and _rc(site) not in footprint, f"{name} site in a kept part"
        left = seq
        for footprint in kept:
            left = left.replace(footprint, "|")
        over = [piece for piece in left.split("|") if piece]
        assert over, "nothing is left over, so nothing is dropped"
        for piece in over:
            assert site in piece or _rc(site) in piece, f"a left-over piece holds no {name} site"


def _longest_overlap(before, after):
    for k in range(min(MAX_OVERLAP, len(before), len(after)), 0, -1):
        if before[-k:] == after[:k]:
            return k
    return 0


def _clone_product(case, inputs):
    """Every part's footprint as it is used, and the product the joins give."""
    pieces = []
    for part in case["parts"]:
        name, seq, _ = inputs[part["input"]]
        footprint = _wrap(seq, part["start"], part["len"])
        pieces.append(_rc(footprint) if part["reversed"] else footprint)
    product = pieces[0]
    for part, piece in zip(case["parts"][1:], pieces[1:]):
        product += piece[part["overhang"]:]
    close = case["close"]
    if close:
        assert product[-close:] == pieces[0][:close], "the closing join does not hold the same bases"
        product = product[:len(product) - close]
    return pieces, product


def _check_gibson_overlaps(case, pieces):
    footprints = [p.upper() for p in pieces]
    order = list(range(len(footprints)))
    for at, part in enumerate(case["parts"]):
        before = footprints[order[at - 1]]
        got = _longest_overlap(before, footprints[at])
        assert got == part["overhang"] or (at == 0 and got == case["close"]), \
            f"{case['name']}: overlap into part {at} is {got}, the case says {part['overhang']}"
        bases = footprints[at][:got]
        seen = sum(f.count(bases) + f.count(_rc(bases)) for f in footprints)
        assert seen == 2, f"{case['name']}: the overlap {bases} occurs {seen} times, not twice"


def clone_json(corpus):
    cases = json.loads(CLONE_CASES.read_text(encoding="utf-8"))["cases"]
    out = []
    for case in cases:
        inputs = _clone_inputs(case, corpus)
        entry = {"name": case["name"], "kind": case["kind"], "comment": case["comment"]}
        if case["kind"] == "error":
            entry["method"] = case["method"]
            entry["expect"] = case["expect"]
            entry["bases"] = case["bases"]
            out.append(entry)
            print(f"clone {case['name']}: {case['expect']} on {case['bases']}")
            continue
        pieces, product = _clone_product(case, inputs)
        if case["kind"] == "gibson":
            _check_gibson_overlaps(case, pieces)
        else:
            for part in case["parts"]:
                name, seq, circular = inputs[part["input"]]
                _check_part_is_a_fragment(seq, circular, case["enzymes"], part)
        if case["kind"] == "goldengate":
            for which, (name, seq, circular) in enumerate(inputs):
                kept = [p for part, p in zip(case["parts"], pieces) if part["input"] == which]
                _check_sites_are_gone(seq, circular, case["enzymes"], kept)
        if "rotation_of" in case:
            whole = SeqIO.read(str(corpus / case["rotation_of"]), "genbank")
            whole = str(whole.seq).upper()
            assert len(product) == len(whole), f"{case['name']}: {len(product)} bp, not {len(whole)}"
            assert product in whole + whole, f"{case['name']}: not a rotation of {case['rotation_of']}"
        entry["pieces"] = pieces
        entry["product"] = product
        entry["circular"] = case["circular"]
        if "flip_pieces" in case:
            entry["flip_pieces"] = case["flip_pieces"]
        out.append(entry)
        print(f"clone {case['name']}: {len(pieces)} parts, {len(product)} bp")
    return json.dumps({"cases": out}, indent=1) + "\n"


def main(argv):
    if len(argv) > 1 and argv[1] == "--snapgene":
        return main_snapgene(argv)
    if len(argv) != 3:
        print("usage: dump.py <corpus dir> <output dir>", file=sys.stderr)
        return 2
    corpus, outdir = Path(argv[1]), Path(argv[2])
    outdir.mkdir(parents=True, exist_ok=True)
    wrapped = count_wrapped_qualifiers(corpus)
    assert wrapped["note"] >= 1, "corpus has no wrapped /note qualifier"
    assert wrapped["translation"] >= 1, "corpus has no wrapped /translation qualifier"
    print(f"Biopython {Bio.__version__}; wrapped qualifiers in corpus: {wrapped}")

    files = sorted(p for p in corpus.iterdir() if p.suffix in (".gb", ".gbk", ".fasta", ".fa"))
    stems = [p.stem for p in files]
    assert len(set(stems)) == len(stems), "two corpus files share a stem"
    expected_names = set()
    written = {}
    unverified_all = set()
    for path in files:
        fmt = "genbank" if path.suffix in (".gb", ".gbk") else "fasta"
        if path.name in MESSY_OF:
            handle = io.StringIO(clean_messy(path.read_bytes().decode("ascii")))
            records = list(SeqIO.parse(handle, fmt))
        else:
            records = list(SeqIO.parse(str(path), fmt))
        assert records, f"{path.name}: no records"
        for idx, rec in enumerate(records):
            if fmt == "genbank":
                topology = rec.annotations.get("topology", "linear")
            else:
                topology = "linear"
            assert topology in ("linear", "circular"), f"{path.name}: topology {topology!r}"
            data = record_json(rec, topology)
            unverified_all.update(data["unverified"])
            name = f"{path.stem}.json" if len(records) == 1 else f"{path.stem}.{idx}.json"
            (outdir / name).write_text(dumps(data), encoding="utf-8")
            written[path.name] = dumps(data)
            expected_names.add(name)
            print(f"{name}: {data['name']} {data['topology']} {data['length']} bp, "
                  f"{len(data['features'])} features, {len(data['orfs_75'])} ORFs")
    names = load_enzyme_names()
    (outdir / "enzymes.json").write_text(enzymes_json(names), encoding="utf-8")
    expected_names.add("enzymes.json")
    print(f"enzymes.json: {len(names)} enzyme definitions and {2 * len(names)} probes")
    (outdir / "genetic_codes.json").write_text(genetic_codes_json(), encoding="utf-8")
    expected_names.add("genetic_codes.json")
    print("genetic_codes.json: the NCBI genetic codes")
    (outdir / "pcr.json").write_text(pcr_json(corpus), encoding="utf-8")
    expected_names.add("pcr.json")
    (outdir / "clone.json").write_text(clone_json(corpus), encoding="utf-8")
    expected_names.add("clone.json")
    expected_names.add("tm.json")  # written by dump_tm.py, not here; not stale
    expected_names.add("digest.json")  # written by dump_digest.py, not here; not stale
    for messy, clean in MESSY_OF.items():
        assert written[messy] == written[clean], f"{messy} does not reduce to {clean}"
    stale = sorted(p.name for p in outdir.glob("*.json") if p.name not in expected_names)
    for s in stale:
        (outdir / s).unlink()
        print(f"removed stale {s}")
    if unverified_all:
        print(f"unverified enzymes (missing from Biopython): {sorted(unverified_all)}")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
