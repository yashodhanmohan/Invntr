//! Seeded, windowed fitting alignment of a read into a reference, against Biopython's frozen optimal
//! scores (`tests/oracle/expected/align.json`, from `dump_align.py`). The hard invariant is the
//! score: `align_one`'s best placement scores what `PairwiseAligner` found optimal, and `score_of`
//! re-scoring its own diff list gives the same number. On the cases where Biopython's optimum is
//! unique the diff list and the placement must match exactly too. The by-construction law over the
//! real `.ab1` reads lives in `lifecraft-formats` (it can read the corpus; `bio` cannot — R14).

use bench_bio::{AlignParams, BioError, Diff, Placement, Scores, align_one, aligned_len, revcomp, score_of};
use bench_core::{Strand, Topology};
use serde_json::Value;

fn oracle() -> Vec<Value> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/oracle/expected/align.json");
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    serde_json::from_str::<Value>(&text).unwrap().as_array().unwrap().clone()
}

fn params(k: usize) -> AlignParams {
    AlignParams { k, ..AlignParams::default() }
}

fn topology(s: &str) -> Topology {
    if s == "circular" { Topology::Circular } else { Topology::Linear }
}

fn diff_of(v: &Value) -> Diff {
    let u = |x: &Value| x.as_u64().unwrap() as usize;
    let b = |x: &Value| x.as_str().unwrap().as_bytes()[0];
    if let Some(s) = v.get("sub") {
        Diff::Sub { at: u(&s[0]), ref_base: b(&s[1]), read_base: b(&s[2]), qual: s[3].as_u64().unwrap() as u8 }
    } else if let Some(s) = v.get("ins") {
        Diff::Ins { at: u(&s[0]), bases: s[1].as_str().unwrap().as_bytes().to_vec(), qual: s[2].as_u64().unwrap() as u8 }
    } else {
        let s = &v["del"];
        Diff::Del { start: u(&s[0]), end: u(&s[1]) }
    }
}

/// The best placement, checked against the score invariant
fn best(read: &[u8], qual: &[u8], reference: &[u8], topo: Topology, strand: Strand, p: &AlignParams) -> Placement {
    let all = align_one(read, qual, reference, topo, strand, p).unwrap_or_else(|e| panic!("{e}"));
    assert!(!all.is_empty(), "no placement");
    let top = all[0].clone();
    assert_eq!(
        score_of(&top.diffs, aligned_len(read, reference, &top), reference.len(), &p.scores),
        top.score,
        "score_of re-scores the diff list to the placement's score: {top:?}"
    );
    top
}

#[test]
fn defaults_are_the_frozen_constants() {
    let p = AlignParams::default();
    assert_eq!(p.k, 12);
    assert_eq!(p.scores, Scores { m: 1, mm: -1, open: -2, extend: -1 });
}

#[test]
fn the_three_known_answers() {
    let p = params(3);
    // ACGT into TTTTACGTTTTT: +4, the reference runs past both ends of the read for free
    let a = best(b"ACGT", &[30; 4], b"TTTTACGTTTTT", Topology::Linear, Strand::Forward, &p);
    assert_eq!((a.score, a.ref_start, a.ref_end, a.diffs.len()), (4, 4, 8, 0));
    // ACGA: +2, the mismatch at the read's last base is counted, not dangled into a free end gap
    let a = best(b"ACGA", &[30, 30, 30, 17], b"TTTTACGTTTTT", Topology::Linear, Strand::Forward, &p);
    assert_eq!(a.score, 2);
    assert_eq!(a.diffs, vec![Diff::Sub { at: 7, ref_base: b'T', read_base: b'A', qual: 17 }]);
    // a read tail past a linear reference's end is overhang, scored free, not insertions
    let a = best(b"ACGTGGGG", &[30; 8], b"TTTTACGT", Topology::Linear, Strand::Forward, &p);
    assert_eq!((a.score, a.overhang_start, a.overhang_end, a.diffs.len()), (4, 0, 4, 0));
    // a circular reference has no end, so it never overhangs: that tail is charged
    let all = align_one(b"ACGTGGGG", &[30; 8], b"TTTTACGT", Topology::Circular, Strand::Forward, &p).unwrap();
    assert!(all.iter().all(|a| a.overhang_start == 0 && a.overhang_end == 0), "{all:?}");
}

#[test]
fn every_oracle_case_scores_the_biopython_optimum() {
    let cases = oracle();
    assert!(cases.len() >= 10);
    // every case runs, and every failing case is named, so one failure cannot hide another
    let failed: Vec<String> = cases
        .iter()
        .filter_map(|c| {
            let name = c["name"].as_str().unwrap().to_string();
            std::panic::catch_unwind(|| oracle_case(c)).err().map(|_| name)
        })
        .collect();
    assert!(failed.is_empty(), "failing oracle cases: {failed:?}");
}

fn oracle_case(c: &Value) {
    let name = c["name"].as_str().unwrap();
    let read = c["read"].as_str().unwrap().as_bytes();
    let qual: Vec<u8> = c["quality"].as_array().unwrap().iter().map(|q| q.as_u64().unwrap() as u8).collect();
    let reference = c["reference"].as_str().unwrap().as_bytes();
    let topo = topology(c["topology"].as_str().unwrap());
    let strand = if c["strand"] == "reverse" { Strand::Reverse } else { Strand::Forward };
    let p = params(c["k"].as_u64().unwrap() as usize);
    let all = align_one(read, &qual, reference, topo, strand, &p).unwrap_or_else(|e| panic!("{name}: {e}"));
    assert!(!all.is_empty(), "{name}: no placement");
    let top = &all[0];
    assert_eq!(top.strand, strand, "{name}");
    assert_eq!(top.score as i64, c["score"].as_i64().unwrap(), "{name}: the optimal score");
    assert_eq!(
        score_of(&top.diffs, aligned_len(read, reference, top), reference.len(), &p.scores) as i64,
        c["score"].as_i64().unwrap(),
        "{name}: score_of on the diff list"
    );
    if let Some(diffs) = c.get("diffs") {
        let want: Vec<Diff> = diffs.as_array().unwrap().iter().map(diff_of).collect();
        assert_eq!(top.diffs, want, "{name}: the unique optimum's diffs");
        let pl: Vec<usize> = c["placement"].as_array().unwrap().iter().map(|x| x.as_u64().unwrap() as usize).collect();
        assert_eq!(vec![top.ref_start, top.ref_end, top.overhang_start, top.overhang_end], pl, "{name}: placement");
    }
    // every case is a single placement; none of these references repeats the read
    assert_eq!(all.len(), 1, "{name}: {all:?}");
}

#[test]
fn a_fifty_base_insertion_behind_an_unseeded_end_is_found() {
    // review case B and its mirror: the end before (or after) the insertion has no 12-mer seed,
    // so the chain sees one diagonal only; the optimum (Biopython 487) lies on the other
    for name in ["unseeded_head_ins_50", "unseeded_tail_ins_50"] {
        let c = oracle().into_iter().find(|c| c["name"] == name).unwrap();
        oracle_case(&c);
        assert_eq!(c["score"], 487, "{name}");
    }
}

/// A deterministic pseudo-random sequence (no rand dependency)
fn random_seq(seed: u64, n: usize) -> Vec<u8> {
    let mut x = seed;
    (0..n)
        .map(|_| {
            x = x.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            b"ACGT"[(x >> 62) as usize]
        })
        .collect()
}

#[test]
fn a_fifty_base_insertion_is_one_insertion() {
    let reference = random_seq(1, 1200);
    let mut read = reference[300..500].to_vec();
    let ins = random_seq(2, 50);
    read.extend_from_slice(&ins);
    read.extend_from_slice(&reference[500..700]);
    let qual = vec![40u8; read.len()];
    let all = align_one(&read, &qual, &reference, Topology::Linear, Strand::Forward, &AlignParams::default()).unwrap();
    assert_eq!(all.len(), 1, "{all:?}");
    let top = &all[0];
    assert_eq!((top.ref_start, top.ref_end), (300, 700));
    assert_eq!(top.score, 400 - 2 - 49, "400 matches and one 50-base gap");
    assert_eq!(top.score, full_dp_score(&read, &reference));
    match top.diffs.as_slice() {
        [Diff::Ins { at, bases, .. }] => {
            // co-optimal shifts of the gap are left-normalised; with random flanks the
            // insertion lands at gap 500 unless its bases rotate against the flank
            assert_eq!(bases.len(), 50);
            assert!((450..=500).contains(at), "{at}");
        }
        other => panic!("one 50-base insertion, not {other:?}"),
    }
}

/// The optimal linear fitting score by full, unbanded DP (free reference flanks, free overhang,
/// `N` on either side 0, a gap of g costs open + (g − 1) × extend): the yardstick
fn full_dp_score(read: &[u8], reference: &[u8]) -> i32 {
    let s = Scores::default();
    const NEG: i32 = i32::MIN / 4;
    let n = reference.len();
    let base = |b: u8| matches!(b, b'A' | b'C' | b'G' | b'T');
    let score = |a: u8, b: u8| {
        if !base(a) || !base(b) {
            0
        } else if a == b {
            s.m
        } else {
            s.mm
        }
    };
    let (mut pm, mut px, mut py) = (vec![0i32; n + 1], vec![NEG; n + 1], vec![NEG; n + 1]);
    let mut best = NEG;
    for i in 1..=read.len() {
        let (mut cm, mut cx, mut cy) = (vec![NEG; n + 1], vec![NEG; n + 1], vec![NEG; n + 1]);
        cm[0] = 0;
        for j in 1..=n {
            cm[j] = pm[j - 1].max(px[j - 1]).max(py[j - 1]) + score(read[i - 1], reference[j - 1]);
            cx[j] = (pm[j] + s.open).max(px[j] + s.extend);
            cy[j] = (cm[j - 1] + s.open).max(cy[j - 1] + s.extend);
        }
        best = best.max(cm[n]).max(cx[n]).max(cy[n]);
        (pm, px, py) = (cm, cx, cy);
    }
    for j in 0..=n {
        best = best.max(pm[j]).max(px[j]).max(py[j]);
    }
    best
}

#[test]
fn an_insertion_within_a_seed_of_the_read_start_is_aligned_at_the_optimum() {
    // 11 bases (shorter than a 12-base seed) before a 20-base insertion, so no seed sees that
    // diagonal; the window still holds it. The planted insertion (279) is only a lower bound:
    // mismatching the 11-base head on the other diagonal can beat the gap.
    let reference = random_seq(3, 800);
    let mut read = reference[200..211].to_vec();
    read.extend_from_slice(&random_seq(4, 20));
    read.extend_from_slice(&reference[211..500]);
    let top = best(&read, &vec![40u8; read.len()], &reference, Topology::Linear, Strand::Forward, &AlignParams::default());
    assert!(top.score >= 300 - 2 - 19, "{top:?}");
    assert_eq!(top.score, full_dp_score(&read, &reference), "the unbanded optimum: {top:?}");
}

#[test]
fn a_homopolymer_insertion_is_left_normalised() {
    // reference ...C AAAAA G...; the read has six A: the insertion is reported at the run's start
    let mut reference = random_seq(5, 300);
    reference.extend_from_slice(b"CAAAAAG");
    reference.extend_from_slice(&random_seq(6, 300));
    let run = 301; // reference index of the first A
    let mut read = reference[100..run].to_vec();
    read.push(b'A');
    read.extend_from_slice(&reference[run..500]);
    let a = best(&read, &vec![30; read.len()], &reference, Topology::Linear, Strand::Forward, &AlignParams::default());
    assert_eq!(a.diffs, vec![Diff::Ins { at: run, bases: b"A".to_vec(), qual: 30 }]);
    // and a deletion in the run: the read has four A, the leftmost reference A is the one missing
    let mut read = reference[100..run].to_vec();
    read.extend_from_slice(&reference[run + 1..500]);
    let a = best(&read, &vec![30; read.len()], &reference, Topology::Linear, Strand::Forward, &AlignParams::default());
    assert_eq!(a.diffs, vec![Diff::Del { start: run, end: run + 1 }]);
}

#[test]
fn a_read_n_scores_zero_and_is_not_a_diff() {
    let reference = random_seq(7, 600);
    let mut read = reference[100..400].to_vec();
    read[150] = b'N';
    read[160] = b'R';
    let a = best(&read, &vec![30; read.len()], &reference, Topology::Linear, Strand::Forward, &AlignParams::default());
    assert!(a.diffs.is_empty(), "{:?}", a.diffs);
    assert_eq!(a.score, 298, "298 matches, two ambiguous bases at 0");
    assert_eq!(aligned_len(&read, &reference, &a), 298);
}

#[test]
fn a_reverse_read_carries_its_strand_and_the_quality_it_was_given() {
    // Task 3 reverse-complements the read and mirrors its quality before the call; align_one
    // reports the quality at the index it was given and the strand it was told.
    let reference = random_seq(8, 700);
    let mut fwd = reference[200..500].to_vec();
    fwd[100] = if fwd[100] == b'A' { b'C' } else { b'A' };
    let qual: Vec<u8> = (0..fwd.len()).map(|i| (i % 50) as u8).collect();
    let read = revcomp(&fwd);
    let rqual: Vec<u8> = qual.iter().rev().copied().collect();
    let rref = revcomp(&reference);
    let a = best(&read, &rqual, &rref, Topology::Linear, Strand::Reverse, &AlignParams::default());
    assert_eq!(a.strand, Strand::Reverse);
    match a.diffs.as_slice() {
        [Diff::Sub { at, qual: q, .. }] => {
            assert_eq!(*at, 700 - 1 - 300);
            assert_eq!(*q, qual[100], "the mirrored quality index");
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_read_over_the_origin_reports_positions_modulo_the_length() {
    let reference = random_seq(9, 1000);
    let mut read = reference[900..].to_vec();
    read.extend_from_slice(&reference[..150]);
    read[20] = if read[20] == b'G' { b'T' } else { b'G' }; // reference 920
    read[130] = if read[130] == b'G' { b'T' } else { b'G' }; // reference 30
    let a = best(&read, &vec![30; read.len()], &reference, Topology::Circular, Strand::Forward, &AlignParams::default());
    assert_eq!((a.ref_start, a.ref_end), (900, 150), "start > end: the placement runs across the origin");
    let ats: Vec<usize> = a.diffs.iter().map(|d| if let Diff::Sub { at, .. } = d { *at } else { usize::MAX }).collect();
    assert_eq!(ats, vec![920, 30]);
    // the same read on a linear reference cannot wrap: it is no longer one good placement
    let lin = align_one(&read, &vec![30; read.len()], &reference, Topology::Linear, Strand::Forward, &AlignParams::default()).unwrap();
    assert!(lin.iter().all(|p| p.overhang_start + p.overhang_end > 0 || p.score < a.score), "{lin:?}");
}

#[test]
fn a_read_that_fits_anywhere_on_a_small_circle_ends_exactly_at_the_origin() {
    // a placement ending on the last base reports end == len, not 0 (the Hit convention)
    let reference = random_seq(10, 400);
    let read = reference[200..].to_vec();
    let a = best(&read, &vec![30; read.len()], &reference, Topology::Circular, Strand::Forward, &AlignParams::default());
    assert_eq!((a.ref_start, a.ref_end), (200, 400));
}

#[test]
fn a_repeated_region_gives_two_placements_and_an_unrelated_read_none() {
    let unit = random_seq(11, 300);
    let mut reference = random_seq(12, 400);
    reference.extend_from_slice(&unit);
    reference.extend_from_slice(&random_seq(13, 500));
    reference.extend_from_slice(&unit);
    reference.extend_from_slice(&random_seq(14, 400));
    let read = unit[20..280].to_vec();
    let all = align_one(&read, &vec![30; read.len()], &reference, Topology::Linear, Strand::Forward, &AlignParams::default()).unwrap();
    let starts: Vec<usize> = all.iter().map(|p| p.ref_start).collect();
    assert_eq!(starts, vec![420, 1220], "both copies, best first then by position");
    assert!(all.iter().all(|p| p.score == 260));

    let other = random_seq(99, 400);
    let none = align_one(&other, &[30; 400], &reference, Topology::Linear, Strand::Forward, &AlignParams::default()).unwrap();
    assert!(none.is_empty(), "{none:?}");
}

#[test]
fn a_near_copy_close_by_is_a_second_placement_with_its_own_diffs() {
    // the second copy carries 3 substitutions; the copies sit close enough that their windows
    // merge, so the second is found by the per-chain pass, restricted to its own region
    let unit = random_seq(11, 300);
    let mut near = unit.clone();
    for i in [60, 140, 220] {
        near[i] = if near[i] == b'A' { b'C' } else { b'A' };
    }
    let mut reference = random_seq(12, 400);
    reference.extend_from_slice(&unit);
    reference.extend_from_slice(&random_seq(13, 500));
    reference.extend_from_slice(&near);
    reference.extend_from_slice(&random_seq(14, 400));
    let read = unit[20..280].to_vec();
    let qual = vec![30; read.len()];
    let all = align_one(&read, &qual, &reference, Topology::Linear, Strand::Forward, &AlignParams::default()).unwrap();
    let got: Vec<(usize, i32)> = all.iter().map(|p| (p.ref_start, p.score)).collect();
    assert_eq!(got, vec![(420, 260), (1220, 254)]);
    let want: Vec<Diff> = [60usize, 140, 220].iter().map(|&i| Diff::Sub { at: 1200 + i, ref_base: near[i], read_base: unit[i], qual: 30 }).collect();
    assert_eq!(all[1].diffs, want);
    assert_eq!(score_of(&all[1].diffs, aligned_len(&read, &reference, &all[1]), reference.len(), &Scores::default()), 254);
}

#[test]
fn a_read_shorter_than_a_seed_is_too_short() {
    let p = AlignParams::default();
    assert_eq!(align_one(b"", &[], b"ACGTACGT", Topology::Linear, Strand::Forward, &p), Err(BioError::ReadTooShort));
    assert_eq!(align_one(b"ACGTACG", &[30; 7], b"ACGTACGTACGTACGT", Topology::Linear, Strand::Forward, &p), Err(BioError::ReadTooShort));
}

#[test]
fn hostile_inputs_never_panic() {
    let reference = random_seq(15, 500);
    let read = reference[100..300].to_vec();
    // quality shorter than the read, empty reference, zero k, huge k, odd scores
    for k in [0, 1, 64, 12, usize::MAX] {
        let p = AlignParams { k, ..AlignParams::default() };
        let _ = align_one(&read, &[1, 2], &reference, Topology::Circular, Strand::Forward, &p);
        let _ = align_one(&read, &[], b"", Topology::Linear, Strand::Forward, &p);
        let _ = align_one(&read, &[], &reference[..20], Topology::Circular, Strand::Forward, &p);
    }
    let p = AlignParams { scores: Scores { m: i32::MAX, mm: i32::MIN, open: i32::MIN, extend: i32::MAX }, ..AlignParams::default() };
    assert!(matches!(align_one(&read, &[], &reference, Topology::Linear, Strand::Forward, &p), Err(BioError::BadAlignScores(_))));
    let _ = score_of(&[Diff::Del { start: 5, end: 2 }, Diff::Ins { at: 0, bases: vec![], qual: 0 }], usize::MAX, 0, &p.scores);
}

#[test]
fn a_read_longer_than_a_linear_insert_overhangs_both_ends_and_is_not_insertions() {
    // design §3.3: a read past both physical ends of a linear reference reports overhang, not
    // hundreds of insertions; the DP starts at the reference's column 0
    let reference = random_seq(16, 300);
    let mut read = random_seq(17, 100);
    read.extend_from_slice(&reference);
    read.extend_from_slice(&random_seq(18, 100));
    let a = best(&read, &vec![30; read.len()], &reference, Topology::Linear, Strand::Forward, &AlignParams::default());
    assert_eq!((a.ref_start, a.ref_end, a.overhang_start, a.overhang_end), (0, 300, 100, 100));
    assert_eq!(a.score, 300);
    assert!(a.diffs.is_empty(), "{:?}", a.diffs);
    assert_eq!(aligned_len(&read, &reference, &a), 300);
}

#[test]
fn a_reference_n_run_scores_zero_and_is_not_a_diff() {
    // an assembly gap: ten reference N inside the read's span are unknown, not ten substitutions
    let mut reference = random_seq(19, 700);
    for b in &mut reference[300..310] {
        *b = b'N';
    }
    let clean = random_seq(19, 700);
    let read = clean[200..500].to_vec();
    let a = best(&read, &vec![30; read.len()], &reference, Topology::Linear, Strand::Forward, &AlignParams::default());
    assert!(a.diffs.is_empty(), "{:?}", a.diffs);
    assert_eq!((a.ref_start, a.ref_end, a.score), (200, 500, 290));
    assert_eq!(aligned_len(&read, &reference, &a), 290);
}

#[test]
fn a_long_read_seeded_by_one_short_stretch_is_aligned_not_refused() {
    // a 3500-base read seeded only by one 40-base exact stretch: once BandAtLimit, now the whole
    // window is aligned. Random flanks put the optimum under the floor, so this is "no match";
    // anything reported must be the unbanded optimum.
    let reference = random_seq(20, 5000);
    let mut read = random_seq(21, 1730);
    read.extend_from_slice(&reference[2000..2040]);
    read.extend_from_slice(&random_seq(22, 1730));
    let got = align_one(&read, &vec![30; read.len()], &reference, Topology::Linear, Strand::Forward, &AlignParams::default()).unwrap();
    if let Some(top) = got.first() {
        assert_eq!(top.score, full_dp_score(&read, &reference));
    }
    assert!(got.is_empty(), "{got:?}");
}
