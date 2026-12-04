//! The alignment law (design §4.3), by construction. Nothing in the corpus is the reference these
//! reads came from, so the test builds one: a real read's trimmed bases, copied, with K known
//! differences planted at unambiguous places and random flanks either side. Aligning the read to
//! the copy must give exactly those K differences at those positions, no more and no fewer —
//! forwards, reverse-complemented (with `read_base` complemented and `qual` read from the mirrored
//! index), and with the copy made circular and the read spanning the origin.
//!
//! Planting into the copy mirrors the difference: bases removed from the copy are an insertion in
//! the read (`Ins`), bases added to the copy are a deletion from the read (`Del`).

mod common;

use bench_bio::{AlignParams, BioError, Diff, Placement, Trace, Verdict, align_one, aligned_len, revcomp, score_of, verify};
use bench_core::{Strand, Topology};
use bench_formats::read_trace;
use std::path::{Path, PathBuf};

/// A deterministic pseudo-random base sequence
fn random_seq(seed: u64, n: usize) -> Vec<u8> {
    let mut x = seed.wrapping_add(0x9E37_79B9_7F4A_7C15);
    (0..n)
        .map(|_| {
            x = x.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            b"ACGT"[(x >> 62) as usize]
        })
        .collect()
}

fn acgt(b: u8) -> bool {
    matches!(b, b'A' | b'C' | b'G' | b'T')
}

fn complement(b: u8) -> u8 {
    revcomp(&[b])[0]
}

/// The copy with its plants, and the diffs the read must show against it
struct Built {
    reference: Vec<u8>,
    diffs: Vec<Diff>,
    /// Reference positions where the read's first and last aligned bases sit
    span: (usize, usize),
}

/// Plant one difference every `spacing` read bases, cycling substitution, read insertion (bases
/// taken out of the copy), read deletion (bases added to the copy). Every plant is unshiftable in
/// both directions and stays clear of read `N`s, so its place is the only optimal one.
fn plant(read: &[u8], qual: &[u8], seed: u64) -> Built {
    const FLANK: usize = 150;
    const SPACING: usize = 110; // far enough apart that no two plants interact
    let mut reference = random_seq(seed, FLANK);
    let mut diffs = Vec::new();
    let mut kind = 0usize;
    let mut next = SPACING;
    let mut i = 0usize;
    let clean = |a: usize, b: usize| read.get(a.saturating_sub(3)..(b + 3).min(read.len())).is_some_and(|w| w.iter().all(|&x| acgt(x)));
    while i < read.len() {
        let room = i >= next && i + SPACING < read.len();
        if room && clean(i, i + 4) {
            let at = reference.len();
            match kind % 3 {
                0 => {
                    // substitution: the copy holds a different base than the read
                    let b = read[i];
                    let r = if b == b'A' { b'C' } else { b'A' };
                    reference.push(r);
                    diffs.push(Diff::Sub { at, ref_base: r, read_base: b, qual: qual[i] });
                    i += 1;
                    next = i + SPACING;
                    kind += 1;
                    continue;
                }
                1 => {
                    // read insertion of g bases: drop read[i..i+g] from the copy
                    let g = 1 + (kind / 3) % 3;
                    if read[i - 1] != read[i + g - 1] && read[i] != read[i + g] {
                        let q = *qual[i..i + g].iter().min().unwrap();
                        diffs.push(Diff::Ins { at, bases: read[i..i + g].to_vec(), qual: q });
                        i += g;
                        next = i + SPACING;
                        kind += 1;
                        continue;
                    }
                }
                _ => {
                    // read deletion of g bases: add bases to the copy before read[i]
                    let g = 1 + (kind / 3) % 3;
                    let extra: Vec<u8> = (0..g).map(|j| b"ACGT"[(i + j * 3 + kind) % 4]).collect();
                    let unshiftable = read[i - 1] != extra[g - 1] && extra[0] != read[i];
                    // and the added bases do not happen to equal the read's next bases (which
                    // would make a mismatch or a different gap co-optimal)
                    let distinct = extra.as_slice() != &read[i..i + g] && extra.as_slice() != &read[i - g..i];
                    if unshiftable && distinct {
                        reference.extend_from_slice(&extra);
                        diffs.push(Diff::Del { start: at, end: at + g });
                        next = i + SPACING;
                        kind += 1;
                        // read[i] itself is copied below
                    }
                }
            }
        }
        reference.push(read[i]);
        i += 1;
    }
    let span = (FLANK, reference.len());
    reference.extend_from_slice(&random_seq(seed.wrapping_add(1), FLANK));
    assert!(diffs.len() >= 3, "a read long enough to plant in: {} diffs", diffs.len());
    Built { reference, diffs, span }
}

/// The same differences seen from the other strand of a reference of length `n`
fn mirror(d: &Diff, n: usize) -> Diff {
    match d {
        Diff::Sub { at, ref_base, read_base, qual } => {
            Diff::Sub { at: n - 1 - at, ref_base: complement(*ref_base), read_base: complement(*read_base), qual: *qual }
        }
        Diff::Ins { at, bases, qual } => Diff::Ins { at: n - at, bases: revcomp(bases), qual: *qual },
        Diff::Del { start, end } => Diff::Del { start: n - end, end: n - start },
    }
}

/// The same differences after the reference is rotated left by `rot` (position `rot` becomes 0)
fn rotate(d: &Diff, rot: usize, n: usize) -> Diff {
    let p = |x: usize| (x + n - rot) % n;
    match d {
        Diff::Sub { at, ref_base, read_base, qual } => Diff::Sub { at: p(*at), ref_base: *ref_base, read_base: *read_base, qual: *qual },
        Diff::Ins { at, bases, qual } => Diff::Ins { at: p(*at), bases: bases.clone(), qual: *qual },
        Diff::Del { start, end } => Diff::Del { start: p(*start), end: (end + n - rot - 1) % n + 1 },
    }
}

fn only(read: &[u8], qual: &[u8], reference: &[u8], topo: Topology, strand: Strand, what: &str) -> Placement {
    let p = AlignParams::default();
    let all = align_one(read, qual, reference, topo, strand, &p).unwrap_or_else(|e| panic!("{what}: {e}"));
    assert_eq!(all.len(), 1, "{what}: exactly one placement, got {}", all.len());
    let top = all.into_iter().next().unwrap();
    assert_eq!(score_of(&top.diffs, aligned_len(read, reference, &top), reference.len(), &p.scores), top.score, "{what}: score_of re-scores the diffs");
    assert_eq!(top.strand, strand, "{what}");
    assert_eq!((top.overhang_start, top.overhang_end), (0, 0), "{what}: no overhang");
    top
}

fn law(trace: &Trace, seed: u64) -> usize {
    let name = &trace.name;
    let trim = trace.trim(0.05);
    let read = &trace.bases[trim.clone()];
    let qual = &trace.quality[trim];
    assert!(read.len() > 400, "{name}: a trimmed read of {} bases", read.len());
    let built = plant(read, qual, seed);
    let n = built.reference.len();

    // forwards, linear
    let fwd = only(read, qual, &built.reference, Topology::Linear, Strand::Forward, &format!("{name} forward"));
    assert_eq!((fwd.ref_start, fwd.ref_end), built.span, "{name} forward: placement");
    assert_eq!(fwd.diffs, built.diffs, "{name} forward: exactly the planted diffs");
    assert_eq!(fwd.score, full_dp_score(read, &built.reference), "{name} forward: the unbanded optimum");

    // reverse: the read is reverse-complemented (quality mirrored) against the reverse-complemented
    // copy, as Task 3 tests the reverse strand. read_base is complemented; qual is the same value,
    // now read from the mirrored index.
    let rread = revcomp(read);
    let rqual: Vec<u8> = qual.iter().rev().copied().collect();
    let rref = revcomp(&built.reference);
    let rev = only(&rread, &rqual, &rref, Topology::Linear, Strand::Reverse, &format!("{name} reverse"));
    let want: Vec<Diff> = built.diffs.iter().rev().map(|d| mirror(d, n)).collect();
    assert_eq!((rev.ref_start, rev.ref_end), (n - built.span.1, n - built.span.0), "{name} reverse: placement");
    assert_eq!(rev.diffs, want, "{name} reverse: the planted diffs, mirrored");
    assert_eq!(rev.score, full_dp_score(&rread, &rref), "{name} reverse: the unbanded optimum");

    // circular, the read spanning the origin: rotate so the origin falls mid-read, between plants
    let mid = built.span.0 + read.len() / 2;
    let rot = (mid..).find(|&r| built.diffs.iter().all(|d| far(d, r))).unwrap();
    let mut circ = built.reference[rot..].to_vec();
    circ.extend_from_slice(&built.reference[..rot]);
    let c = only(read, qual, &circ, Topology::Circular, Strand::Forward, &format!("{name} circular"));
    let want: Vec<Diff> = built.diffs.iter().map(|d| rotate(d, rot, n)).collect();
    assert_eq!((c.ref_start, c.ref_end), ((built.span.0 + n - rot) % n, (built.span.1 + n - rot - 1) % n + 1), "{name} circular: placement");
    assert!(c.ref_start > c.ref_end, "{name} circular: the placement runs across the origin");
    assert_eq!(c.diffs, want, "{name} circular: the planted diffs, modulo the length");
    assert_eq!(c.score, full_dp_circular_score(read, &circ), "{name} circular: the unbanded optimum");

    // circular and reverse together
    let rcirc = revcomp(&circ);
    let rc = only(&rread, &rqual, &rcirc, Topology::Circular, Strand::Reverse, &format!("{name} circular reverse"));
    let want: Vec<Diff> = built.diffs.iter().rev().map(|d| mirror(&rotate(d, rot, n), n)).collect();
    assert_eq!(rc.diffs, want, "{name} circular reverse");
    assert_eq!(rc.score, full_dp_circular_score(&rread, &rcirc), "{name} circular reverse: the unbanded optimum");

    flank_law(read, qual, seed, name);
    built.diffs.len()
}

/// The optimal fitting score by full, unbanded dynamic programming over the whole reference. Same
/// rules as `align_one` on a linear reference (free reference flanks, free overhang past either
/// physical end, an `N` on either side scores 0, a gap of g costs open + (g − 1) × extend), but
/// every cell of the whole reference is computed, so no window can hide the optimum from it.
fn full_dp_score(read: &[u8], reference: &[u8]) -> i32 {
    let s = AlignParams::default().scores;
    const NEG: i32 = i32::MIN / 4;
    let n = reference.len();
    let score = |a: u8, b: u8| {
        if !acgt(a) || !acgt(b) {
            0
        } else if a == b {
            s.m
        } else {
            s.mm
        }
    };
    // row i-1 and row i of the three states
    let (mut pm, mut px, mut py) = (vec![0i32; n + 1], vec![NEG; n + 1], vec![NEG; n + 1]);
    let mut best = NEG;
    for i in 1..=read.len() {
        let (mut cm, mut cx, mut cy) = (vec![NEG; n + 1], vec![NEG; n + 1], vec![NEG; n + 1]);
        cm[0] = 0; // read bases before the reference's start overhang for free
        for j in 1..=n {
            cm[j] = pm[j - 1].max(px[j - 1]).max(py[j - 1]) + score(read[i - 1], reference[j - 1]);
            cx[j] = (pm[j] + s.open).max(px[j] + s.extend);
            cy[j] = (cm[j - 1] + s.open).max(cy[j - 1] + s.extend);
        }
        // read bases past the reference's end overhang for free
        best = best.max(cm[n]).max(cx[n]).max(cy[n]);
        (pm, px, py) = (cm, cx, cy);
    }
    // the reference past the read's end is free
    for j in 0..=n {
        best = best.max(pm[j]).max(px[j]).max(py[j]);
    }
    best
}

/// The circular counterpart of [`full_dp_score`]: the reference repeated past the longest span a
/// positive alignment can have, free starts only in its first copy, the read's end gaps free and
/// no overhang (a circle has no end)
fn full_dp_circular_score(read: &[u8], reference: &[u8]) -> i32 {
    let s = AlignParams::default().scores;
    const NEG: i32 = i32::MIN / 4;
    let n = reference.len();
    let ext: Vec<u8> = (0..n + 2 * read.len() + 2).map(|x| reference[x % n]).collect();
    let w = ext.len();
    let score = |a: u8, b: u8| {
        if !acgt(a) || !acgt(b) {
            0
        } else if a == b {
            s.m
        } else {
            s.mm
        }
    };
    let mut pm: Vec<i32> = (0..=w).map(|j| if j < n { 0 } else { NEG }).collect();
    let (mut px, mut py) = (vec![NEG; w + 1], vec![NEG; w + 1]);
    for i in 1..=read.len() {
        let (mut cm, mut cx, mut cy) = (vec![NEG; w + 1], vec![NEG; w + 1], vec![NEG; w + 1]);
        for j in 1..=w {
            cm[j] = pm[j - 1].max(px[j - 1]).max(py[j - 1]) + score(read[i - 1], ext[j - 1]);
            cx[j] = (pm[j] + s.open).max(px[j] + s.extend);
            cy[j] = (cm[j - 1] + s.open).max(cy[j - 1] + s.extend);
        }
        (pm, px, py) = (cm, cx, cy);
    }
    (0..=w).map(|j| pm[j].max(px[j]).max(py[j])).max().unwrap_or(NEG)
}

/// The flank law (review fix 1): a large indel close to a read end, where the bases between it
/// and the end are too few to seed. align_one must reach the unbanded optimum, forwards and
/// reversed. The planted indel itself is not asserted: so close to the end, mismatching the
/// flank on the other diagonal can outscore the gap, and then the plant is not the optimum.
fn flank_law(read: &[u8], qual: &[u8], seed: u64, name: &str) {
    let l = read.len();
    // Review case B's shape at both ends: a 44-base end flank whose copy carries substitutions
    // at 11, 22 and 33 (so no 12-mer seed sees the flank's diagonal, yet the flank is worth the
    // gap), then the indel. The read has 50 extra bases after its head (taken out of the copy)
    // and lacks 45 bases before its tail (added to the copy).
    let subbed = |seg: &[u8]| -> Vec<u8> {
        let mut v = seg.to_vec();
        for i in [11, 22, 33] {
            v[i] = if v[i] == b'A' { b'C' } else { b'A' };
        }
        v
    };
    let mut copy = random_seq(seed.wrapping_add(100), 150);
    copy.extend_from_slice(&subbed(&read[..44]));
    copy.extend_from_slice(&read[94..l - 44]);
    copy.extend_from_slice(&random_seq(seed.wrapping_add(101), 45));
    copy.extend_from_slice(&subbed(&read[l - 44..]));
    copy.extend_from_slice(&random_seq(seed.wrapping_add(102), 150));
    let rqual: Vec<u8> = qual.iter().rev().copied().collect();
    let p = AlignParams::default();
    for (what, r, q, c, strand) in
        [("forward", read.to_vec(), qual.to_vec(), copy.clone(), Strand::Forward), ("reverse", revcomp(read), rqual, revcomp(&copy), Strand::Reverse)]
    {
        let want = full_dp_score(&r, &c);
        let all = align_one(&r, &q, &c, Topology::Linear, strand, &p).unwrap_or_else(|e| panic!("{name} flank {what}: {e}"));
        let top = all.first().unwrap_or_else(|| panic!("{name} flank {what}: no placement"));
        assert_eq!(top.score, want, "{name} flank {what}: the unbanded optimum");
        assert_eq!(score_of(&top.diffs, aligned_len(&r, &c, top), c.len(), &p.scores), want, "{name} flank {what}: score_of");
    }
}

/// Is reference position `r` clear of a plant (so rotating there does not cut it)?
fn far(d: &Diff, r: usize) -> bool {
    let (a, b) = match d {
        Diff::Sub { at, .. } | Diff::Ins { at, .. } => (*at, *at + 1),
        Diff::Del { start, end } => (*start, *end),
    };
    r + 20 < a || r > b + 20
}

fn ab1_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for e in entries.flatten() {
        let p = e.path();
        if p.is_dir() {
            ab1_files(&p, out);
        } else if p.extension().is_some_and(|x| x == "ab1") {
            out.push(p);
        }
    }
}

fn run_law(files: &[PathBuf]) {
    for (i, path) in files.iter().enumerate() {
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        let trace = read_trace(&std::fs::read(path).unwrap(), &name).unwrap_or_else(|e| panic!("{name}: {e}"));
        let k = law(&trace, i as u64 + 1);
        println!("{name}: {k} planted diffs found exactly, forward, reverse and over the origin");
    }
}

#[test]
fn the_planted_diffs_come_back_exactly_on_every_committed_read() {
    let mut files = Vec::new();
    for e in std::fs::read_dir(common::repo().join("tests/corpus/sanger")).unwrap().flatten() {
        if e.path().extension().is_some_and(|x| x == "ab1") {
            files.push(e.path());
        }
    }
    files.sort();
    assert_eq!(files.len(), 3, "{files:?}");
    run_law(&files);
}

#[test]
fn the_planted_diffs_come_back_exactly_on_every_local_read() {
    let dir = common::repo().join("tests/corpus-local/sanger");
    let mut files = Vec::new();
    ab1_files(&dir, &mut files);
    if files.is_empty() {
        println!("skipped: no .ab1 files under {}", dir.display());
        return;
    }
    files.sort();
    run_law(&files);
}

#[test]
fn a_read_that_trims_to_empty_is_too_short_to_align() {
    // every base at quality 0: Biopython's trim never rises above 0, so the trim is empty
    let n = 200;
    let trace = Trace {
        name: "poor".into(),
        bases: random_seq(5, n),
        quality: vec![0; n],
        peaks: vec![0; n],
        channels: Default::default(),
        order: *b"GATC",
        notices: Vec::new(),
    };
    let trim = trace.trim(0.05);
    assert!(trim.is_empty(), "{trim:?}");
    let reference = random_seq(6, 1000);
    let got = align_one(&trace.bases[trim.clone()], &trace.quality[trim], &reference, Topology::Linear, Strand::Forward, &AlignParams::default());
    assert_eq!(got, Err(BioError::ReadTooShort));
}

/// Design §4.8's size budget. Release only:
/// `cargo test --release -p lifecraft-formats --test align_law -- --ignored --nocapture`
#[test]
#[ignore = "release-only size budget; needs tests/corpus-local/NC_000913.gb"]
fn a_read_is_verified_against_the_e_coli_genome_in_under_two_seconds() {
    let path = common::repo().join("tests/corpus-local/NC_000913.gb");
    let Ok(bytes) = std::fs::read(&path) else {
        println!("skipped: {} is not readable", path.display());
        return;
    };
    let rec = bench_formats::read(&bytes, "NC_000913.gb").unwrap().records.remove(0);
    assert!(rec.seq.len() > 4_000_000, "{} bases", rec.seq.len());
    let file = common::repo().join("tests/corpus/sanger/Sample_3_27F.ab1");
    let trace = read_trace(&std::fs::read(&file).unwrap(), "Sample_3_27F.ab1").unwrap();
    let trim = trace.trim(0.05);
    let read = &trace.bases[trim.clone()];
    let qual = &trace.quality[trim];
    let built = plant(read, qual, 7);
    // the planted copy goes into the genome at 2.3 Mb
    let at = 2_300_000;
    let mut genome = rec.seq[..at].to_vec();
    genome.extend_from_slice(&built.reference);
    genome.extend_from_slice(&rec.seq[at..]);
    let all = align_one(read, qual, &genome, Topology::Circular, Strand::Forward, &AlignParams::default()).unwrap();
    // the read is 16S rRNA, which E. coli carries in seven copies: the planted copy is the best
    let top = &all[0];
    let shifted: Vec<Diff> = built.diffs.iter().map(|d| rotate(d, genome.len() - at, genome.len())).collect();
    assert_eq!(top.diffs, shifted, "the planted diffs, in genome coordinates");
    assert_eq!(top.score, full_dp_score(read, &built.reference), "the unbanded optimum over the planted copy");

    // the budget is for what a person runs: `verify`, the trim and both strands (S4-R51 M3)
    let p = AlignParams::default();
    let start = std::time::Instant::now();
    let v = verify(&trace, &genome, Topology::Circular, 1, 0.05, &p).unwrap();
    let took = start.elapsed();
    println!("verify, {} bases against {}, both strands, in {took:?}: {}", read.len(), genome.len(), verdict_name(&v));
    assert!(!matches!(v, Verdict::NoMatch | Verdict::TooRepetitive { .. }), "{v:?}");
    assert!(took < std::time::Duration::from_secs(2), "{took:?} is over the 2 s budget");

    // a read with no similarity to the genome is "no match", not an error, and is as fast
    let unrelated = Trace { name: "unrelated".into(), bases: random_seq(4242, trace.bases.len()), ..trace.clone() };
    let start = std::time::Instant::now();
    let none = verify(&unrelated, &genome, Topology::Circular, 1, 0.05, &p);
    let took = start.elapsed();
    println!("verify, an unrelated read against the genome, both strands, in {took:?}");
    assert_eq!(none, Ok(Verdict::NoMatch));
    assert!(took < std::time::Duration::from_secs(2), "{took:?} is over the 2 s budget");
}

fn verdict_name(v: &Verdict) -> String {
    match v {
        Verdict::One(_) => "one".into(),
        Verdict::Several { members, cut } => format!("several ({}, cut {cut})", members.len()),
        Verdict::BothStrands { fwd, rev, .. } => format!("both strands ({fwd}, {rev})"),
        Verdict::NoMatch => "no match".into(),
        Verdict::TooRepetitive { limit } => format!("too repetitive ({limit})"),
    }
}

// ---- the tandem-array law (ruling S4-R53) -------------------------------------------------------

/// [`full_dp_score`] restricted to one window and without overhang: the read is aligned end to
/// end, it may start and end anywhere in `window`, and no read base is free. So the score is that of
/// the best alignment lying inside the window, and a window's edge never gives bases away.
fn full_dp_window_score(read: &[u8], window: &[u8]) -> i32 {
    let s = AlignParams::default().scores;
    const NEG: i32 = i32::MIN / 4;
    let w = window.len();
    let score = |a: u8, b: u8| {
        if !acgt(a) || !acgt(b) {
            0
        } else if a == b {
            s.m
        } else {
            s.mm
        }
    };
    let (mut pm, mut px, mut py) = (vec![0i32; w + 1], vec![NEG; w + 1], vec![NEG; w + 1]);
    for i in 1..=read.len() {
        let (mut cm, mut cx, mut cy) = (vec![NEG; w + 1], vec![NEG; w + 1], vec![NEG; w + 1]);
        for j in 1..=w {
            cm[j] = pm[j - 1].max(px[j - 1]).max(py[j - 1]) + score(read[i - 1], window[j - 1]);
            cx[j] = (pm[j] + s.open).max(px[j] + s.extend);
            cy[j] = (cm[j - 1] + s.open).max(cy[j - 1] + s.extend);
        }
        (pm, px, py) = (cm, cx, cy);
    }
    (0..=w).map(|j| pm[j].max(px[j]).max(py[j])).max().unwrap_or(NEG)
}

/// One tandem-array input: `copies` copies of a `unit`-base unit, each copy with `pct` % of its
/// bases substituted at positions of its own, between 800-base unique flanks; the read is `units`
/// units of the consensus, starting 13 bases into the unit
struct Tandem {
    unit: usize,
    copies: usize,
    pct: usize,
    units: usize,
    circular: bool,
    seed: u64,
}

const FLANK: usize = 800;

/// The law for one input: the members listed are exactly the offsets the exhaustive DP scores
/// within the margin of the best, or the answer says it was cut (a `too_repetitive` answer, which
/// lists nothing, says so too). Returns (offsets within the margin, members listed, cut).
fn tandem_law(c: &Tandem) -> (usize, usize, bool) {
    let unit = random_seq(c.seed, c.unit);
    let mut reference = random_seq(c.seed + 1, FLANK);
    let mut x = c.seed * 7 + 3;
    let subs = c.unit * c.pct / 100;
    for _ in 0..c.copies {
        let mut u = unit.clone();
        let mut done = std::collections::HashSet::new();
        while done.len() < subs {
            x = x.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            let q = (x >> 33) as usize % c.unit;
            if done.insert(q) {
                u[q] = if u[q] == b'A' { b'C' } else { b'A' };
            }
        }
        reference.extend(u);
    }
    reference.extend(random_seq(c.seed + 2, FLANK));
    let len = c.units * c.unit;
    let bases: Vec<u8> = (0..len + 2).map(|i| unit[(i + 13) % c.unit]).collect();
    let trace = Trace {
        name: "tandem.ab1".into(),
        quality: vec![40; bases.len()],
        peaks: (0..bases.len() as u32).map(|i| i * 10).collect(),
        bases,
        channels: Default::default(),
        order: *b"GATC",
        notices: Vec::new(),
    };
    let trim = trace.trim(0.05);
    let read = &trace.bases[trim.clone()];
    let l = read.len();
    let phase = (13 + trim.start) % c.unit;
    let topology = if c.circular { Topology::Circular } else { Topology::Linear };
    let what = format!("unit {} × {} copies, {} % subs, read {} units, {:?}", c.unit, c.copies, c.pct, c.units, topology);

    // the oracle: every offset of the read on the array (partly in a flank included), each scored
    // by the exhaustive DP over its own window; together they must reach the whole-reference optimum
    let slack = (c.unit / 4).max(4);
    let mut offsets: Vec<(usize, i32)> = Vec::new();
    for j in 0..c.copies + c.units + 2 {
        let Some(start) = (FLANK + j * c.unit + phase).checked_sub(c.units * c.unit) else { continue };
        let lo = start.saturating_sub(slack);
        let hi = (start + l + slack).min(reference.len());
        if hi <= lo + l / 2 {
            continue;
        }
        offsets.push((start, full_dp_window_score(read, &reference[lo..hi])));
    }
    let best = offsets.iter().map(|o| o.1).max().unwrap_or(0);
    let whole = if c.circular { full_dp_circular_score(read, &reference) } else { full_dp_score(read, &reference) };
    assert_eq!(best, whole, "{what}: the offsets reach the whole-reference optimum");
    let near: Vec<usize> = offsets.iter().filter(|o| i64::from(o.1) * 100 >= i64::from(best) * 95).map(|o| o.0).collect();

    let v = verify(&trace, &reference, topology, 1, 0.05, &AlignParams::default()).unwrap();
    let (starts, cut): (Vec<usize>, bool) = match &v {
        Verdict::One(m) => (vec![m.ref_start], false),
        Verdict::Several { members, cut } => (members.iter().map(|m| m.ref_start).collect(), *cut),
        Verdict::TooRepetitive { .. } => (Vec::new(), true),
        other => panic!("{what}: {other:?}"),
    };
    if !cut {
        // each member is one near offset (its start within the window slack), and each near
        // offset is one member
        let mut unmatched: Vec<usize> = near.clone();
        for s in &starts {
            let k = unmatched.iter().position(|o| o.abs_diff(*s) <= slack);
            assert!(k.is_some(), "{what}: member at {s} is not an offset within the margin {near:?}");
            if let Some(k) = k {
                unmatched.remove(k);
            }
        }
        assert!(unmatched.is_empty(), "{what}: {} offsets within the margin are not listed and the list is not cut: {unmatched:?}", unmatched.len());
    }
    (near.len(), starts.len(), cut)
}

/// The sweep's inputs, sampled deterministically: copies 60-120, unit 50-300 bases, 0-5 %
/// substitutions per copy, reads of 1-6 units, linear and circular
fn tandem_sweep(n: usize) -> Vec<Tandem> {
    let mut x = 0x5EED_u64;
    let mut pick = |lo: usize, hi: usize| {
        x = x.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        lo + (x >> 33) as usize % (hi - lo + 1)
    };
    (0..n)
        .map(|i| Tandem { copies: pick(60, 120), unit: pick(50, 300), pct: pick(0, 5), units: pick(1, 6), circular: i % 2 == 1, seed: 7000 + i as u64 })
        .collect()
}

fn run_sweep(cases: &[Tandem]) {
    let (mut cut, mut complete) = (0, 0);
    for c in cases {
        let (near, listed, was_cut) = tandem_law(c);
        println!(
            "unit {:3} × {:3}, {} % subs, {} units, {}: {near} within the margin, {listed} listed, cut {was_cut}",
            c.unit,
            c.copies,
            c.pct,
            c.units,
            if c.circular { "circular" } else { "linear" }
        );
        if was_cut { cut += 1 } else { complete += 1 }
    }
    println!("{} inputs: {complete} listed in full, {cut} said cut", cases.len());
}

/// S4-R53, a few inputs on every test run (the reviewer's three among them)
#[test]
fn a_tandem_array_lists_every_near_offset_or_says_cut() {
    let mut cases = vec![
        Tandem { unit: 100, copies: 80, pct: 4, units: 5, circular: false, seed: 131 },
        Tandem { unit: 100, copies: 70, pct: 4, units: 5, circular: true, seed: 131 },
        Tandem { unit: 60, copies: 62, pct: 2, units: 2, circular: false, seed: 132 },
    ];
    cases.extend(tandem_sweep(3));
    run_sweep(&cases);
}

/// S4-R53, the full deterministic sample of the sweep. Release only:
/// `cargo test --release -p lifecraft-formats --test align_law -- --ignored tandem --nocapture`
#[test]
#[ignore = "release only: the tandem-array sweep against the exhaustive DP"]
fn the_tandem_sweep_lists_every_near_offset_or_says_cut() {
    run_sweep(&tandem_sweep(60));
}
