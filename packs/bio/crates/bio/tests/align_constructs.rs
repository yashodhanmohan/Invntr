//! Regression tests for the three review rounds that broke the old banded aligner (Task 2,
//! `.superpowers/sdd/2026-11-11-lifecraft-s4-sanger/task-2-constructs.md`, groups A to E).
//!
//! Every construct is checked against an independent, unbanded fitting DP over the WHOLE
//! reference (`full_dp`, below): `align_one`'s best score must equal its optimum, `score_of` must
//! re-score the diff list to it, and where `full_dp` counts exactly one optimal alignment the
//! diff list must be that alignment's. Any `Err` and any silently worse `Ok` is a failure. Every
//! case runs and every failure is named, so one cannot hide another.
//!
//! Linear: free reference flanks and free overhang past either physical end. Circular: the
//! reference repeated, free starts only in its first copy (so each alignment is counted once),
//! the read's end gaps free, no overhang. Scores +1 / −1 / open −2 / extend −1.

use bench_bio::{AlignParams, BioError, Diff, MAX_READ_LEN, Scores, align_one, aligned_len, revcomp, score_of};
use bench_core::{Strand, Topology};

/// A deterministic pseudo-random sequence (no rand dependency)
fn random_seq(seed: u64, n: usize) -> Vec<u8> {
    let mut x = seed.wrapping_mul(0x2545_F491_4F6C_DD1D).wrapping_add(0x9E37_79B9_7F4A_7C15);
    (0..n)
        .map(|_| {
            x = x.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            b"ACGT"[(x >> 62) as usize]
        })
        .collect()
}

fn other(b: u8) -> u8 {
    if b == b'A' { b'C' } else { b'A' }
}

fn acgt(b: u8) -> bool {
    matches!(b, b'A' | b'C' | b'G' | b'T')
}

fn qual_of(read: &[u8]) -> Vec<u8> {
    (0..read.len()).map(|i| 10 + (i % 41) as u8).collect()
}

/// Rotate left by `rot`: base `rot` becomes base 0
fn rotate(s: &[u8], rot: usize) -> Vec<u8> {
    let mut v = s[rot..].to_vec();
    v.extend_from_slice(&s[..rot]);
    v
}

const NEG: i32 = i32::MIN / 4;

/// The unbanded optimum: (score, number of optimal alignments (saturating), the unique optimal
/// alignment's diff list when there is exactly one). Scores and counts are kept a row at a time;
/// the traceback is one byte a cell.
fn full_dp(read: &[u8], reference: &[u8], circular: bool) -> (i32, u64, Option<Vec<Diff>>) {
    let s = Scores::default();
    let n = reference.len();
    let l = read.len();
    // circular: the reference repeated past the longest span a positive alignment can have
    let ext: Vec<u8> = if circular { (0..n + 2 * l + 2).map(|x| reference[x % n]).collect() } else { reference.to_vec() };
    let w = ext.len();
    let pair = |a: u8, b: u8| {
        if !acgt(a) || !acgt(b) {
            0
        } else if a == b {
            s.m
        } else {
            s.mm
        }
    };
    // (score, count) per state; the first argmax is the traceback's source
    let pick = |c: &[(i32, u64)]| -> (i32, u64, u8) {
        let best = c.iter().map(|p| p.0).max().unwrap_or(NEG);
        if best <= NEG / 2 {
            return (NEG, 0, 0);
        }
        let src = c.iter().position(|p| p.0 == best).unwrap() as u8;
        (best, c.iter().filter(|p| p.0 == best).fold(0u64, |a, p| a.saturating_add(p.1)), src)
    };
    let row0 = |j: usize| if !circular || j < n { (0, 1u64) } else { (NEG, 0) };
    let mut pm: Vec<(i32, u64)> = (0..=w).map(row0).collect();
    let mut px: Vec<(i32, u64)> = vec![(NEG, 0); w + 1];
    let mut py: Vec<(i32, u64)> = vec![(NEG, 0); w + 1];
    // traceback: bits 0-1 the M source (0 M, 1 X, 2 Y, 3 start), bit 2 X from X, bit 3 Y from Y
    let mut tb = vec![3u8; (l + 1) * (w + 1)];
    let mut ends: Vec<(i32, u64, usize, usize, u8)> = Vec::new();
    for i in 1..=l {
        let mut cm = vec![(NEG, 0u64); w + 1];
        let mut cx = vec![(NEG, 0u64); w + 1];
        let mut cy = vec![(NEG, 0u64); w + 1];
        if !circular {
            // read bases before the reference's physical start overhang for free
            cm[0] = (0, 1);
        }
        for j in 1..=w {
            let mut t = 0u8;
            let (v, c, src) = pick(&[pm[j - 1], px[j - 1], py[j - 1]]);
            if c > 0 {
                cm[j] = (v + pair(read[i - 1], ext[j - 1]), c);
                t |= src;
            }
            let (v, c, src) = pick(&[(pm[j].0.saturating_add(s.open), pm[j].1), (px[j].0.saturating_add(s.extend), px[j].1)]);
            cx[j] = (v, c);
            t |= src << 2;
            let (v, c, src) = pick(&[(cm[j - 1].0.saturating_add(s.open), cm[j - 1].1), (cy[j - 1].0.saturating_add(s.extend), cy[j - 1].1)]);
            cy[j] = (v, c);
            t |= src << 3;
            tb[i * (w + 1) + j] = t;
        }
        let last = i == l;
        for j in 0..=w {
            // end cells: the last row; on a linear reference also the physical end column
            if last || (!circular && j == w) {
                for (st, v) in [cm[j], cx[j], cy[j]].into_iter().enumerate() {
                    if v.1 > 0 {
                        ends.push((v.0, v.1, i, j, st as u8));
                    }
                }
            }
        }
        (pm, px, py) = (cm, cx, cy);
    }
    let best = ends.iter().map(|e| e.0).max().unwrap_or(NEG);
    let at_best: Vec<_> = ends.iter().filter(|e| e.0 == best).collect();
    let count = at_best.iter().fold(0u64, |a, e| a.saturating_add(e.1));
    if count != 1 {
        return (best, count, None);
    }
    // the unique optimum: trace it back
    let (_, _, mut i, mut j, mut st) = *at_best[0];
    let mut ops: Vec<u8> = Vec::new(); // b'P', b'I', b'D'
    loop {
        let t = tb[i * (w + 1) + j];
        match st {
            0 => {
                if i == 0 || (j == 0 && !circular) {
                    break;
                }
                ops.push(b'P');
                st = t & 3;
                i -= 1;
                j -= 1;
            }
            1 => {
                ops.push(b'I');
                st = if t & 4 != 0 { 1 } else { 0 };
                i -= 1;
            }
            _ => {
                ops.push(b'D');
                st = if t & 8 != 0 { 2 } else { 0 };
                j -= 1;
            }
        }
    }
    ops.reverse();
    let qual = qual_of(read);
    let pos = |j: usize| if circular { j % n } else { j };
    let mut diffs = Vec::new();
    let mut k = 0;
    while k < ops.len() {
        let op = ops[k];
        let mut e = k;
        while e < ops.len() && ops[e] == op && op != b'P' {
            e += 1;
        }
        match op {
            b'P' => {
                let (rb, eb) = (read[i], ext[j]);
                if acgt(rb) && acgt(eb) && rb != eb {
                    diffs.push(Diff::Sub { at: pos(j), ref_base: eb, read_base: rb, qual: qual[i] });
                }
                i += 1;
                j += 1;
                k += 1;
            }
            b'I' => {
                let g = e - k;
                diffs.push(Diff::Ins { at: pos(j), bases: read[i..i + g].to_vec(), qual: *qual[i..i + g].iter().min().unwrap() });
                i += g;
                k = e;
            }
            _ => {
                let g = e - k;
                let end = if circular { (j + g - 1) % n + 1 } else { j + g };
                diffs.push(Diff::Del { start: pos(j), end });
                j += g;
                k = e;
            }
        }
    }
    (best, count, Some(diffs))
}

/// One case: `align_one`'s best equals the unbanded optimum (and its diffs, when unique)
fn check(name: &str, read: &[u8], reference: &[u8], circular: bool) -> Option<String> {
    let (want, count, diffs) = full_dp(read, reference, circular);
    let topo = if circular { Topology::Circular } else { Topology::Linear };
    let qual = qual_of(read);
    match align_one(read, &qual, reference, topo, Strand::Forward, &AlignParams::default()) {
        Ok(all) => {
            let Some(top) = all.first() else { return Some(format!("{name}: Ok with no placement, but the optimum is {want}")) };
            if top.score != want {
                return Some(format!("{name}: Ok {} ({} diffs) but the unbanded optimum is {want}", top.score, top.diffs.len()));
            }
            let rescored = score_of(&top.diffs, aligned_len(read, reference, top), reference.len(), &Scores::default());
            if rescored != top.score {
                return Some(format!("{name}: score_of re-scores the diffs to {rescored}, not {}", top.score));
            }
            if let Some(d) = diffs
                && top.diffs != d
            {
                return Some(format!("{name}: the optimum is unique (count {count}) but the diff list differs: {} vs {} diffs", top.diffs.len(), d.len()));
            }
            // a unique optimum is one placement: nothing may turn an ordinary read into a repeat
            if count == 1 && all.len() != 1 {
                return Some(format!(
                    "{name}: the optimum is unique but {} placements came back: {:?}",
                    all.len(),
                    all.iter().map(|p| (p.ref_start, p.score)).collect::<Vec<_>>()
                ));
            }
            None
        }
        Err(e) => Some(format!("{name}: Err({e:?}) but the unbanded optimum is {want}")),
    }
}

fn assert_all(failures: Vec<Option<String>>, cases: usize) {
    let failed: Vec<String> = failures.into_iter().flatten().collect();
    println!("{} of {cases} cases at the unbanded optimum", cases - failed.len());
    assert!(failed.is_empty(), "{} of {cases} cases failed:\n{}", failed.len(), failed.join("\n"));
}

// ---- A. an unseeded end behind a 50-base insertion (round 1) ----

/// Head: read = ref[300..344] with substitutions at 11, 22 and 33 (no exact 12-mer), then 50
/// inserted bases, then ref[344..844]. Tail: the mirror image at the read's other end.
fn construct_a(seed: u64, tail: bool) -> (Vec<u8>, Vec<u8>) {
    let reference = random_seq(seed, 1200);
    let flank = |a: usize| {
        let mut v = reference[a..a + 44].to_vec();
        for i in [11, 22, 33] {
            v[i] = other(v[i]);
        }
        v
    };
    let ins = random_seq(seed.wrapping_add(1000), 50);
    let mut read = Vec::new();
    if tail {
        read.extend_from_slice(&reference[300..800]);
        read.extend_from_slice(&ins);
        read.extend_from_slice(&flank(800));
    } else {
        read.extend_from_slice(&flank(300));
        read.extend_from_slice(&ins);
        read.extend_from_slice(&reference[344..844]);
    }
    (read, reference)
}

#[test]
fn a_an_unseeded_end_behind_a_large_insertion_is_aligned_at_the_optimum() {
    let mut failures = Vec::new();
    for tail in [false, true] {
        // redraw until the optimum is unique, so the diff list is asserted too (a tie let the
        // old code pass on score with junk diffs); two unique draws per end
        let mut found = 0;
        for seed in 1..200u64 {
            let (read, reference) = construct_a(seed, tail);
            if full_dp(&read, &reference, false).1 != 1 {
                continue;
            }
            failures.push(check(&format!("A {} seed {seed}", if tail { "tail" } else { "head" }), &read, &reference, false));
            found += 1;
            if found == 2 {
                break;
            }
        }
        assert_eq!(found, 2, "two unique draws");
    }
    assert_all(failures, 4);
}

// ---- B. several unseeded stretches on one off-diagonal (round 2) ----

/// Six 40-base stretches (a substitution every 10 bases) on diagonal d0 − 150, separated by
/// exact 12-base separators on d0, then a 150-base deletion, then a 500-base body on d0
fn construct_b(seed: u64) -> (Vec<u8>, Vec<u8>) {
    let reference = random_seq(seed, 2000);
    let (d0, off) = (700usize, 150usize);
    let mut read = Vec::new();
    for s in 0..6 {
        for i in 0..40 {
            let q = read.len();
            let b = reference[q + d0 - off];
            read.push(if i % 10 == 5 { other(b) } else { b });
        }
        if s < 5 {
            for _ in 0..12 {
                let q = read.len();
                read.push(reference[q + d0]);
            }
        }
    }
    read.extend_from_slice(&reference[300 + d0..800 + d0]);
    (read, reference)
}

#[test]
fn b_several_unseeded_stretches_on_one_off_diagonal_are_aligned_at_the_optimum() {
    let mut failures = Vec::new();
    let mut cases = 0;
    for seed in 1..=6u64 {
        let (read, reference) = construct_b(seed);
        failures.push(check(&format!("B seed {seed} forward"), &read, &reference, false));
        failures.push(check(&format!("B seed {seed} mirror"), &revcomp(&read), &revcomp(&reference), false));
        cases += 2;
    }
    assert_all(failures, cases);
}

// ---- C. a chain on two diagonals and a seedless near-copy (round 3) ----

/// Read = X (150 bases on d0) then Y (300 bases on d0 + s: a deletion of s). The reference then
/// gets a copy of Y's tail, read[150 + dd..450], on d0 − dd right after X, with a substitution
/// every 12 bases so it never seeds (it overwrites the head of Y's reference copy when
/// s + dd < 300; with s + dd >= 300 it fits in the s deleted bases and every read base seeds).
/// The better path runs X on d0, takes an insertion of dd, and then the copy,
/// skipping the chain's own deletion of s.
fn construct_c(seed: u64, s: usize, dd: usize) -> (Vec<u8>, Vec<u8>) {
    let mut reference = random_seq(seed, 2000);
    let a = 600;
    let mut read = reference[a..a + 150].to_vec();
    read.extend_from_slice(&reference[a + 150 + s..a + 450 + s]);
    for t in 0..300 - dd {
        let b = read[150 + dd + t];
        reference[a + 150 + t] = if t % 12 == 0 { other(b) } else { b };
    }
    (read, reference)
}

#[test]
fn c_a_chain_on_two_diagonals_with_a_seedless_near_copy_is_aligned_at_the_optimum() {
    let mut failures = Vec::new();
    let mut cases = 0;
    // the reviewer's three (s, dd) pairs, where the copy overwrites the head of Y's reference
    // copy (s + dd < 300), and the same three dd with s + dd > 300 but s < 298 (so X and Y still chain), where it
    // does not: every read base seeds, and the old band had no unseeded bases to widen by
    for (s, dd) in [(200, 50), (250, 40), (230, 35), (260, 50), (270, 40), (280, 35)] {
        for seed in 1..=3u64 {
            let (read, reference) = construct_c(seed, s, dd);
            let name = format!("C s{s} dd{dd} seed {seed}");
            failures.push(check(&format!("{name} linear"), &read, &reference, false));
            failures.push(check(&format!("{name} mirror"), &revcomp(&read), &revcomp(&reference), false));
            // circular, with the origin inside the construct (between X's end and Y's start)
            failures.push(check(&format!("{name} circular"), &read, &rotate(&reference, 600 + 300), true));
            cases += 3;
        }
    }
    assert_all(failures, cases);
}

// ---- D. unseeded stretches at both flanks plus internal gaps (round 3, held) ----

/// `heads` 40-base stretches on d0 − oh and `tails` on d0 + ot (a substitution every 10 bases),
/// 12-base separators on d0 between stretches, and a 1500-base body on d0
fn construct_d(seed: u64, heads: usize, tails: usize, oh: usize, ot: usize) -> (Vec<u8>, Vec<u8>, usize) {
    let d0 = 600usize;
    let len = heads * 52 - 12 + 1500 + tails * 52 - 12;
    let reference = random_seq(seed, d0 + len + ot + 600);
    let mut read = Vec::new();
    let stretches = |read: &mut Vec<u8>, count: usize, diag: usize| {
        for s in 0..count {
            for i in 0..40 {
                let q = read.len();
                let b = reference[q + diag];
                read.push(if i % 10 == 5 { other(b) } else { b });
            }
            if s + 1 < count {
                for _ in 0..12 {
                    let q = read.len();
                    read.push(reference[q + d0]);
                }
            }
        }
    };
    stretches(&mut read, heads, d0 - oh);
    let body = read.len();
    for _ in 0..1500 {
        let q = read.len();
        read.push(reference[q + d0]);
    }
    stretches(&mut read, tails, d0 + ot);
    assert_eq!(read.len(), len);
    // a rotation that puts the origin in the middle of the body
    (read, reference, d0 + body + 750)
}

#[test]
fn d_unseeded_stretches_at_both_flanks_are_aligned_at_the_optimum() {
    let mut failures = Vec::new();
    let mut cases = 0;
    for (heads, tails, oh, ot) in [(4, 4, 100, 100), (6, 5, 300, 200), (8, 8, 500, 500), (5, 7, 60, 450)] {
        for seed in 2..=4u64 {
            let (read, reference, rot) = construct_d(seed, heads, tails, oh, ot);
            let name = format!("D h{heads} t{tails} oh{oh} ot{ot} seed {seed}");
            failures.push(check(&format!("{name} linear"), &read, &reference, false));
            failures.push(check(&format!("{name} mirror"), &revcomp(&read), &revcomp(&reference), false));
            failures.push(check(&format!("{name} circular"), &read, &rotate(&reference, rot), true));
            cases += 3;
        }
    }
    assert_all(failures, cases);
}

// ---- E. the length guard (round 3, held) ----

#[test]
fn e_a_read_at_the_length_cap_is_aligned_at_the_optimum_and_one_past_it_is_refused_by_name() {
    // one diagonal: 120 seeded bases, then noisy bases (a substitution every 10, so none
    // seeds) up to exactly MAX_READ_LEN
    let reference = random_seq(30, MAX_READ_LEN + 2000);
    let d0 = 1000;
    let read: Vec<u8> = (0..MAX_READ_LEN).map(|q| if q >= 120 && q % 10 == 5 { other(reference[q + d0]) } else { reference[q + d0] }).collect();
    let mut failures = vec![check("E linear at the cap", &read, &reference, false)];
    failures.push(check("E circular at the cap", &read, &rotate(&reference, d0 + 2000), true));
    assert_all(failures, 2);

    let mut long = read.clone();
    long.push(b'A');
    let got = align_one(&long, &qual_of(&long), &reference, Topology::Linear, Strand::Forward, &AlignParams::default());
    assert_eq!(got, Err(BioError::ReadTooLong { len: MAX_READ_LEN + 1, max: MAX_READ_LEN }));
}

#[test]
fn the_reference_dp_counts_ties_and_traces_a_unique_optimum() {
    // the yardstick itself: a clean read is unique with no diffs; a homopolymer insertion has as
    // many co-optimal places as the run is long
    let reference = random_seq(40, 400);
    let read = reference[100..300].to_vec();
    assert_eq!(full_dp(&read, &reference, false), (200, 1, Some(vec![])));
    let mut r = b"GATTACAGATCCAGT".to_vec();
    r.extend_from_slice(b"AAAA");
    r.extend_from_slice(b"CGTCAGGATCTTAG");
    let mut q = r[..15].to_vec();
    q.extend_from_slice(b"AAAAA");
    q.extend_from_slice(&r[19..]);
    let (score, count, _) = full_dp(&q, &r, false);
    assert_eq!((score, count), (33 - 2, 5));
}

// ---- F. overlapping co-optimal placements in a tandem array (round 3 re-review) ----

#[test]
fn f_a_read_inside_a_tandem_array_comes_back_at_every_co_optimal_offset() {
    // a 300-base unit six times (reference 1000..2800) and a 700-base read wholly inside it:
    // it fits at 1150, 1450, 1750 and 2050, four overlapping placements at 700. Merging them
    // because they overlap would report "unique, no differences" when the read fits four times.
    let unit = random_seq(50, 300);
    let mut reference = random_seq(51, 1000);
    for _ in 0..6 {
        reference.extend_from_slice(&unit);
    }
    reference.extend_from_slice(&random_seq(52, 1000));
    let read = reference[1150..1850].to_vec();
    let mut failures = Vec::new();
    for (what, r, circular) in [("linear", reference.clone(), false), ("circular", rotate(&reference, 1500), true)] {
        let (want, count, _) = full_dp(&read, &r, circular);
        let topo = if circular { Topology::Circular } else { Topology::Linear };
        let all = align_one(&read, &qual_of(&read), &r, topo, Strand::Forward, &AlignParams::default()).unwrap();
        let got: Vec<(usize, i32, usize)> = all.iter().map(|p| (p.ref_start, p.score, p.diffs.len())).collect();
        let rot = if circular { 1500 } else { 0 };
        let n = r.len();
        let starts: Vec<(usize, i32, usize)> = [1150usize, 1450, 1750, 2050].iter().map(|&s| ((s + n - rot) % n, 700, 0)).collect();
        let mut sorted_starts = starts.clone();
        sorted_starts.sort();
        if (want, count) != (700, 4) || got != sorted_starts {
            failures.push(Some(format!("F {what}: full DP {want} x{count}; align_one {got:?}, want {sorted_starts:?}")));
        }
    }
    assert_all(failures, 2);
}
