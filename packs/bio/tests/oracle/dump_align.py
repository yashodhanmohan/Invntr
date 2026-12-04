#!/usr/bin/env python
"""Freeze Biopython's optimal fitting-alignment scores for hand-made (read, reference) pairs.

Run (from the repo root), always in isolated mode, from the venv outside the repo:

    ~/.venvs/lifecraft-oracle/bin/python -I tests/oracle/dump_align.py tests/oracle/expected/align.json

LifeCraft aligns a Sanger read INTO a reference: the read is aligned end to end, the reference may
run past both ends of the read for free (a fitting alignment), and on a LINEAR reference a read
that runs past the reference's physical end does so for free (overhang). Scores are frozen:
match +1, mismatch -1, gap open -2 (the first gap position), gap extend -1 (each further one),
and a read `N` scores 0 against anything.

`PairwiseAligner` is configured as `align(target=reference, query=read)` and the config is pinned
by known answers, not by parameter names (Biopython renamed them between versions):

  * linear:   the read's (query's) end gaps free AND the reference's (target's) end gaps free.
              The query-only config the brief named scores a read tail past the reference end
              at -1 (charged), failing the third known answer; freeing the target end gaps too is
              what makes the tail free, and it leaves the first two answers unchanged.
  * circular: the target is the reference written twice, and only the read's end gaps are free.
              Freeing the target end gaps on a doubled reference would let a read dangle a
              mismatching last base off the copy's edge for +1, a score no circular placement
              can reach.

The script asserts the known answers on both configs before trusting either on a real case:
ACGT into TTTTACGTTTTT = +4, ACGA into the same = +2 (an interior terminal mismatch is counted),
a read tail past a linear reference's end is free (+4) and is not free on the circular config
(-1), and a 2-base interior gap costs -3 (open + extend), not -4.

For every case it writes the optimal score. When the optimal alignment is unique (asserted by
counting Biopython's co-optimal alignments) it also writes the diffs and the placement, so the
Rust side can compare the diff set exactly; ambiguous cases (a homopolymer indel) carry only the
score, the hard invariant.

Biopython is only an oracle we run; no Biopython code is copied into Rust.
"""
import json
import random
import sys
from pathlib import Path

import Bio
from Bio import Align

COMP = str.maketrans("ACGTN", "TGCAN")


def revcomp(s):
    return s.translate(COMP)[::-1]


def aligner(topology):
    a = Align.PairwiseAligner()
    a.mode = "global"
    a.match_score = 1
    a.mismatch_score = -1
    a.open_gap_score = -2
    a.extend_gap_score = -1
    a.wildcard = "N"  # an N (read or reference) scores 0 against anything
    # the read's (query's) end gaps: reference bases outside the read are free
    a.open_left_deletion_score = 0
    a.extend_left_deletion_score = 0
    a.open_right_deletion_score = 0
    a.extend_right_deletion_score = 0
    if topology == "linear":
        # the reference's (target's) end gaps: read bases past the physical end are free
        a.open_left_insertion_score = 0
        a.extend_left_insertion_score = 0
        a.open_right_insertion_score = 0
        a.extend_right_insertion_score = 0
    return a


def self_check():
    for topo in ("linear", "circular"):
        a = aligner(topo)
        got = a.score("TTTTACGTTTTT", "ACGT")
        assert got == 4, f"{topo}: ACGT into TTTTACGTTTTT scored {got}, expected +4"
        got = a.score("TTTTACGTTTTT", "ACGA")
        assert got == 2, f"{topo}: ACGA into TTTTACGTTTTT scored {got}, expected +2 (edge mismatch counted)"
        # a 2-base gap inside the read costs open + extend = -3: 8 matches - 3 = 5
        got = a.score("GGGGACGTTCAGTCGGGG", "ACGTGTCA"[:4] + "AGTC")
        assert got == 5, f"{topo}: a 2-base interior gap scored {got}, expected 8 - 3 = 5"
    got = aligner("linear").score("TTTTACGT", "ACGTGGGG")
    assert got == 4, f"linear: a read tail past the reference end scored {got}, expected +4 (free)"
    got = aligner("circular").score("TTTTACGT", "ACGTGGGG")
    assert got == -1, f"circular: a tail past the end scored {got}, expected -1 (charged)"
    print("self-check passed: +4, +2, tail free on linear (-1 on circular), 2-base gap -3")


def rand_seq(rng, n):
    return "".join(rng.choice("ACGT") for _ in range(n))


def diffs_of(alignment, target, read, quality, n, circular):
    """Diffs, overhangs and the placement from a Biopython alignment's coordinates."""
    coords = alignment.coordinates
    segs = []
    for c in range(coords.shape[1] - 1):
        t0, t1 = int(coords[0][c]), int(coords[0][c + 1])
        q0, q1 = int(coords[1][c]), int(coords[1][c + 1])
        segs.append((t0, t1, q0, q1))
    # drop the free flanks: reference outside the read (target-only at either end)
    while segs and segs[0][2] == segs[0][3]:
        segs.pop(0)
    while segs and segs[-1][2] == segs[-1][3]:
        segs.pop()
    over_start = over_end = 0
    if segs and segs[0][0] == segs[0][1]:  # read before the reference's physical start
        over_start = segs[0][3] - segs[0][2]
        segs.pop(0)
    if segs and segs[-1][0] == segs[-1][1]:  # read past the reference's physical end
        over_end = segs[-1][3] - segs[-1][2]
        segs.pop()

    def pos(x):
        return x % n if circular else x

    def end(x):
        return (x - 1) % n + 1 if circular else x

    diffs = []
    for t0, t1, q0, q1 in segs:
        if t1 > t0 and q1 > q0:
            for k in range(t1 - t0):
                r, b = target[t0 + k], read[q0 + k]
                if b in "ACGT" and r in "ACGT" and b != r:
                    diffs.append({"sub": [pos(t0 + k), r, b, quality[q0 + k]]})
        elif q1 > q0:
            diffs.append({"ins": [pos(t0), read[q0:q1], min(quality[q0:q1])]})
        else:
            diffs.append({"del": [pos(t0), end(t1)]})
    ref_start, ref_end = segs[0][0], segs[-1][1]
    return diffs, [pos(ref_start), end(ref_end), over_start, over_end]


def case(name, read, reference, topology, strand="forward", k=12, unique=True):
    quality = [20 + (i * 7) % 41 for i in range(len(read))]
    circular = topology == "circular"
    target = reference + reference if circular else reference
    a = aligner(topology)
    score = a.score(target, read)
    out = {
        "name": name,
        "read": read,
        "quality": quality,
        "reference": reference,
        "topology": topology,
        "strand": strand,
        "k": k,
        "score": int(score),
    }
    if unique:
        alignments = a.align(target, read)
        count = len(alignments)
        assert count == 1, f"{name}: {count} co-optimal alignments; not an unambiguous case"
        diffs, place = diffs_of(alignments[0], target, read, quality, len(reference), circular)
        out["diffs"] = diffs
        out["placement"] = place
    return out


def cases():
    rng = random.Random(20261111)
    out = []
    # the three known answers, at k = 3 so a 4-base read can seed at all
    out.append(case("known_exact", "ACGT", "TTTTACGTTTTT", "linear", k=3))
    out.append(case("known_edge_mismatch", "ACGA", "TTTTACGTTTTT", "linear", k=3))
    out.append(case("known_tail_free", "ACGTGGGG", "TTTTACGT", "linear", k=3))

    ref = rand_seq(rng, 900)
    # a clear single substitution, mid-read
    r = list(ref[200:600])
    r[150] = "A" if r[150] != "A" else "C"
    out.append(case("one_sub", "".join(r), ref, "linear"))
    # an indel outside any homopolymer: the read has one extra base
    seg = ref[200:600]
    p = next(i for i in range(180, 260) if seg[i - 1] != seg[i] and seg[i - 1] not in "G" and seg[i] != "G")
    out.append(case("one_ins", seg[:p] + "G" + seg[p:], ref, "linear"))
    # the read lacks three reference bases
    p = next(i for i in range(180, 260) if seg[i - 1] != seg[i + 2] and seg[i] != seg[i + 3])
    out.append(case("three_del", seg[:p] + seg[p + 3 :], ref, "linear"))
    # a reverse read: the strand Task 3 tests is reverse-complemented before the call, so the
    # read given here is already the reverse complement of the file's read
    r = list(ref[300:700])
    r[100] = "T" if r[100] != "T" else "G"
    out.append(case("reverse_one_sub", "".join(r), ref, "linear", strand="reverse"))
    # a homopolymer insertion: co-optimal at every position in the run, score only
    hp = ref[100:200] + "AAAAAA" + ref[200:300]
    href = ref[:100] + ref[100:200] + "AAAAA" + ref[200:]
    out.append(case("homopolymer_ins", hp, href, "linear", unique=False))
    # a read N base scores 0 and is no difference
    r = list(ref[400:700])
    r[120] = "N"
    out.append(case("n_base", "".join(r), ref, "linear"))
    # a read with a 50-base insertion
    ins = rand_seq(rng, 50)
    seg = ref[300:700]
    out.append(case("ins_50", seg[:200] + ins + seg[200:], ref, "linear", unique=False))
    # a 50-base insertion behind an unseeded head (review case B): the head ref[300..344] carries
    # substitutions at 11, 22 and 33, so no 12-mer seed sees its diagonal; the chain sees only the
    # diagonal after the insertion. A band sized to the chain alone misses the optimum.
    def subs_at(seg, where):
        seg = list(seg)
        for i in where:
            seg[i] = "A" if seg[i] != "A" else "C"
        return "".join(seg)

    # The inserted bases are redrawn until Biopython's optimum is unique for both reads, so the
    # diff list (one 50-base insertion and the three substitutions) is compared exactly; a draw
    # where the wrong-diagonal alignment ties it would let a band-blind aligner pass on score.
    head = subs_at(ref[300:344], (11, 22, 33))
    tail = subs_at(ref[800:844], (11, 22, 33))
    lin = aligner("linear")
    while True:
        ins_b = rand_seq(rng, 50)
        reads = (head + ins_b + ref[344:844], ref[300:800] + ins_b + tail)
        if all(len(lin.align(ref, r)) == 1 for r in reads):
            break
    out.append(case("unseeded_head_ins_50", reads[0], ref, "linear"))
    # its mirror at the read's end
    out.append(case("unseeded_tail_ins_50", reads[1], ref, "linear"))
    # a run of N in the reference is unknown sequence: it scores 0 and is no difference
    nref = ref[:500] + "N" * 10 + ref[510:]
    out.append(case("reference_n_run", ref[400:700], nref, "linear"))
    # overhangs: a read that runs past each physical end of a linear reference
    short = ref[:300]
    out.append(case("overhang_end", short[150:] + rand_seq(rng, 120), short, "linear"))
    out.append(case("overhang_start", rand_seq(rng, 120) + short[:150], short, "linear"))
    # a circular reference with the read over the origin, one substitution on each side of it
    circ = rand_seq(rng, 700)
    r = list(circ[550:] + circ[:200])
    r[40] = "C" if r[40] != "C" else "A"
    r[250] = "G" if r[250] != "G" else "T"
    out.append(case("circular_origin", "".join(r), circ, "circular"))
    # a deletion that runs across the origin (the read lacks circ[n-a..n) and circ[0..g-a)), at a
    # cut that cannot shift left or right, so the deletion's place is unique
    n = len(circ)
    g, a = next(
        (g, a)
        for g in range(2, 8)
        for a in range(1, g)
        if circ[n - a - 1] != circ[g - a - 1] and circ[n - a] != circ[g - a]
    )
    read = circ[500 : n - a] + circ[g - a : 200]
    out.append(case("circular_del_across_origin", read, circ, "circular"))
    # a noisy read: several substitutions and indels, score only
    r = list(ref[100:800])
    for i in (50, 130, 260, 400, 555):
        r[i] = "A" if r[i] != "A" else "T"
    noisy = "".join(r)
    noisy = noisy[:180] + "CT" + noisy[180:330] + noisy[334:]
    out.append(case("noisy", noisy, ref, "linear", unique=False))
    return out


def main():
    if len(sys.argv) != 2:
        sys.exit("usage: dump_align.py <out align.json>")
    print(f"Biopython {Bio.__version__}")
    self_check()
    out = Path(sys.argv[1])
    answers = cases()
    for c in answers:
        tail = f", {len(c['diffs'])} diffs" if "diffs" in c else " (score only)"
        print(f"  {c['name']}: {c['topology']}, read {len(c['read'])}, score {c['score']}{tail}")
    out.parent.mkdir(parents=True, exist_ok=True)
    out.write_text(json.dumps(answers, indent=1) + "\n", encoding="ascii")
    print(f"wrote {out} ({out.stat().st_size} bytes)")


if __name__ == "__main__":
    main()
