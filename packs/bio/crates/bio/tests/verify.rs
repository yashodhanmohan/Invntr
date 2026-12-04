//! `verify` (design §3.5, §3.6, §4.6) on synthetic reads whose answer is known by construction:
//! the three checks in their order (no match, then several placements, then both strands), the
//! trim bounding the diff list, the reverse-strand mirroring of `read_base` and `qual`, and
//! `identity` against a hand count. The same checks on real reads live in
//! `lifecraft-formats/tests/verify_oracle.rs` (bio cannot read the corpus, R14).

use bench_bio::{AlignParams, BioError, Diff, MAX_READ_LEN, Trace, Verdict, Verification, align_scored, revcomp, verify, verify_strand};
use bench_core::{Strand, Topology};

const CUTOFF: f64 = 0.05;
const HI: u8 = 40;
const LO: u8 = 2;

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

fn complement(b: u8) -> u8 {
    revcomp(&[b])[0]
}

/// A base that is not `b`
fn other(b: u8) -> u8 {
    if b == b'A' { b'C' } else { b'A' }
}

fn trace(bases: &[u8], quality: &[u8]) -> Trace {
    Trace {
        name: "synthetic.ab1".into(),
        bases: bases.to_vec(),
        quality: quality.to_vec(),
        peaks: (0..bases.len() as u32).map(|i| i * 10).collect(),
        channels: [vec![0; 10], vec![0; 10], vec![0; 10], vec![0; 10]],
        order: *b"GATC",
        notices: Vec::new(),
    }
}

fn run(t: &Trace, reference: &[u8], topology: Topology) -> Result<Verdict, BioError> {
    verify(t, reference, topology, 7, CUTOFF, &AlignParams::default())
}

fn one(v: Verdict) -> Verification {
    match v {
        Verdict::One(x) => x,
        other => panic!("expected One, got {other:?}"),
    }
}

// ---- the three checks, in order -------------------------------------------------------------

#[test]
fn a_read_matching_nothing_is_no_match_not_both_strands() {
    // two empty strands are "within 5 % of each other" if the margin is checked first
    let reference = random_seq(1, 3000);
    let read = random_seq(999, 300);
    let t = trace(&read, &vec![HI; read.len()]);
    assert_eq!(run(&t, &reference, Topology::Linear).unwrap(), Verdict::NoMatch);
    assert_eq!(run(&t, &reference, Topology::Circular).unwrap(), Verdict::NoMatch);
}

#[test]
fn a_read_in_a_300_base_exact_repeat_lists_both_placements() {
    let r = random_seq(2, 300);
    let mut reference = random_seq(3, 500);
    let first = reference.len();
    reference.extend_from_slice(&r);
    reference.extend(random_seq(4, 400));
    let second = reference.len();
    reference.extend_from_slice(&r);
    reference.extend(random_seq(5, 500));

    // the read is the repeat itself; uniform quality trims to 1..n-1
    let t = trace(&r, &vec![HI; r.len()]);
    let Verdict::Several { members: list, cut: false } = run(&t, &reference, Topology::Linear).unwrap() else { panic!("expected Several, not cut") };
    assert_eq!(list.len(), 2, "{list:?}");
    let mut starts: Vec<usize> = list.iter().map(|v| v.ref_start).collect();
    starts.sort();
    assert_eq!(starts, vec![first + 1, second + 1]);
    for v in &list {
        assert_eq!(v.strand, Strand::Forward);
        assert_eq!(v.ref_end - v.ref_start, 298);
        assert!(v.diffs.is_empty());
        assert_eq!(v.identity, 1.0);
        assert_eq!(v.trim, 1..299);
        assert_eq!(v.revision, 7);
    }
}

#[test]
fn a_palindromic_read_that_fits_both_ways_is_both_strands() {
    let x = random_seq(6, 120);
    let mut read = x.clone();
    read.extend(revcomp(&x));
    assert_eq!(revcomp(&read), read);
    let mut reference = random_seq(7, 400);
    reference.extend_from_slice(&read);
    reference.extend(random_seq(8, 400));

    // uniform quality trims to 1..239, which is itself a palindrome, so both strands score 238
    let t = trace(&read, &vec![HI; read.len()]);
    assert_eq!(
        run(&t, &reference, Topology::Linear).unwrap(),
        Verdict::BothStrands { fwd: 238, rev: 238, fwd_below_floor: false, rev_below_floor: false, cut: false }
    );
}

// ---- trim-bounded diffs ---------------------------------------------------------------------

#[test]
fn only_a_mismatch_inside_the_trim_is_a_diff() {
    let reference = random_seq(9, 1200);
    // the read is reference 400..700; 25 poor bases at the head, 30 at the tail
    let (s, len, head, tail) = (400usize, 300usize, 25usize, 30usize);
    let mut read = reference[s..s + len].to_vec();
    let mut qual = vec![HI; len];
    qual[..head].fill(LO);
    qual[len - tail..].fill(LO);
    // one mismatch in the poor head (outside the trim), one in the middle (inside)
    let (out_at, in_at) = (10usize, 150usize);
    read[out_at] = other(read[out_at]);
    read[in_at] = other(read[in_at]);
    qual[in_at] = 33;
    let t = trace(&read, &qual);
    // hand-derived: the first good base starts the trim, the last good base is the (exclusive) max
    assert_eq!(t.trim(CUTOFF), head..len - tail - 1);

    let v = one(run(&t, &reference, Topology::Linear).unwrap());
    assert_eq!(v.strand, Strand::Forward);
    assert_eq!(v.trim, head..len - tail - 1);
    assert_eq!(v.trim_cutoff, CUTOFF);
    assert_eq!(v.diffs, vec![Diff::Sub { at: s + in_at, ref_base: reference[s + in_at], read_base: read[in_at], qual: 33 }]);
    assert_eq!((v.ref_start, v.ref_end), (s + head, s + len - tail - 1));
    assert_eq!((v.overhang_start, v.overhang_end), (0, 0));
    assert_eq!(v.name, "synthetic.ab1");
}

#[test]
fn the_cutoff_is_carried_through() {
    let reference = random_seq(10, 1000);
    let read = reference[200..500].to_vec();
    let t = trace(&read, &vec![HI; read.len()]);
    let v = one(verify(&t, &reference, Topology::Linear, 1, 0.01, &AlignParams::default()).unwrap());
    assert_eq!(v.trim_cutoff, 0.01);
}

// ---- reverse-strand mirroring ---------------------------------------------------------------

#[test]
fn a_reverse_read_mirrors_read_base_and_qual_and_keeps_its_trim_in_file_order() {
    let reference = random_seq(11, 1500);
    let (s, len) = (500usize, 320usize);
    // the construct as it sits on the reference, with a substitution at offset `o`
    let mut construct = reference[s..s + len].to_vec();
    let o = 100usize;
    construct[o] = other(construct[o]);
    // the file holds the other strand
    let bases = revcomp(&construct);
    // asymmetric poor ends, and a quality that differs base to base (not a palindrome)
    let (head, tail) = (15usize, 40usize);
    let mut qual: Vec<u8> = (0..len).map(|i| 20 + (i % 17) as u8).collect();
    qual[..head].fill(LO);
    qual[len - tail..].fill(LO);
    let t = trace(&bases, &qual);
    let trim = head..len - tail - 1;
    assert_eq!(t.trim(CUTOFF), trim);

    // the file index holding the planted base: construct offset o is file index len-1-o
    let file_idx = len - 1 - o;
    assert!(trim.contains(&file_idx));
    // precondition: the unmirrored index (the same offset into the trimmed read, unreversed) has
    // a different quality, so passing the quality forwards would be caught
    let tl = trim.len();
    let i_in_trim_reversed = (trim.end - 1) - file_idx; // index into revcomp(trimmed)
    let unmirrored = trim.start + i_in_trim_reversed;
    assert_ne!(qual[file_idx], qual[unmirrored], "the test needs distinct qualities");
    assert!(i_in_trim_reversed < tl);

    let v = one(run(&t, &reference, Topology::Linear).unwrap());
    assert_eq!(v.strand, Strand::Reverse);
    assert_eq!(v.trim, trim, "trim is reported in the file's own order");
    assert_eq!(v.diffs, vec![Diff::Sub { at: s + o, ref_base: reference[s + o], read_base: complement(bases[file_idx]), qual: qual[file_idx] }]);
    // the read_base pairs on the reference strand: it is the planted base, not the file's call
    assert_eq!(complement(bases[file_idx]), construct[o]);
    // reference coordinates: the file's tail (poor, 40 bases) sits at the reference start
    assert_eq!((v.ref_start, v.ref_end), (s + tail + 1, s + len - head));
}

// ---- identity -------------------------------------------------------------------------------

#[test]
fn identity_is_matches_over_aligned_bases_inside_the_trim() {
    let reference = random_seq(12, 1000);
    // 202 uniform-quality bases trim to 1..201: 200 bases
    let mut read = reference[300..502].to_vec();
    for at in [20, 60, 100, 140] {
        read[at] = other(read[at]);
    }
    read[180] = b'N';
    let t = trace(&read, &vec![HI; read.len()]);
    let v = one(run(&t, &reference, Topology::Linear).unwrap());
    assert_eq!(v.trim, 1..201);
    assert_eq!(v.diffs.len(), 4);
    // hand count: 200 bases, 1 N not aligned -> 199 aligned; 4 mismatches -> 195 matches
    assert_eq!(v.identity, 195.0 / 199.0);
}

// ---- odd inputs, never a panic --------------------------------------------------------------

#[test]
fn an_empty_trim_is_read_too_short() {
    let reference = random_seq(13, 1000);
    let read = reference[100..400].to_vec();
    let t = trace(&read, &vec![0; read.len()]);
    assert!(t.trim(CUTOFF).is_empty());
    assert_eq!(run(&t, &reference, Topology::Linear), Err(BioError::ReadTooShort));
}

#[test]
fn a_trim_shorter_than_a_seed_is_read_too_short() {
    let reference = random_seq(14, 1000);
    let read = reference[100..400].to_vec();
    let mut qual = vec![0; read.len()];
    qual[150..160].fill(HI); // trims to 150..159: 9 bases, under k = 12
    let t = trace(&read, &qual);
    assert_eq!(t.trim(CUTOFF).len(), 9);
    assert_eq!(run(&t, &reference, Topology::Linear), Err(BioError::ReadTooShort));
}

#[test]
fn a_cutoff_that_is_not_a_number_is_refused() {
    let reference = random_seq(15, 1000);
    let read = reference[100..400].to_vec();
    let t = trace(&read, &vec![HI; read.len()]);
    for c in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, -1.0, -1e300, -f64::MIN_POSITIVE] {
        let got = verify(&t, &reference, Topology::Linear, 1, c, &AlignParams::default());
        assert!(matches!(got, Err(BioError::BadTrimCutoff(_))), "{c}: {got:?}");
    }
}

#[test]
fn bases_and_quality_of_different_lengths_do_not_panic() {
    let reference = random_seq(16, 1000);
    let read = reference[100..400].to_vec();
    // quality longer than the bases: the trim is of the read cut to the shorter field, as the
    // reader cuts it (§3.2), not a range past the last base
    let t = trace(&read[..150], &vec![HI; read.len()]);
    let v = one(run(&t, &reference, Topology::Linear).unwrap());
    assert_eq!(v.trim, 1..149);
    // bases longer than the quality
    let t = trace(&read, &[HI; 150]);
    let v = one(run(&t, &reference, Topology::Linear).unwrap());
    assert_eq!(v.trim, 1..149);
}

#[test]
fn an_empty_or_all_n_reference_is_refused_by_name_not_no_match() {
    let read = random_seq(17, 200);
    let t = trace(&read, &vec![HI; read.len()]);
    for topology in [Topology::Linear, Topology::Circular] {
        assert_eq!(run(&t, &[], topology), Err(BioError::NoReferenceBases));
        assert_eq!(run(&t, &[b'N'; 5000], topology), Err(BioError::NoReferenceBases));
        assert_eq!(run(&t, b"nnNN-", topology), Err(BioError::NoReferenceBases));
    }
}

#[test]
fn a_circle_shorter_than_the_read_is_refused_by_name() {
    // final review: n = 300 under a 700-base read gave One at a meaningless range, n = 50 no match
    for n in [50usize, 300, 600] {
        let circle = random_seq(41, n);
        let read: Vec<u8> = (0..700).map(|i| circle[(i + 7) % n]).collect();
        let t = trace(&read, &vec![HI; read.len()]);
        let got = run(&t, &circle, Topology::Circular);
        assert!(matches!(got, Err(BioError::CircleShorterThanRead { len, read }) if len == n && read > n), "n = {n}: {got:?}");
    }
    // a circle as long as the read, or longer, is fine; a linear reference shorter than the read is
    // overhang, not an error
    let circle = random_seq(42, 700);
    let read: Vec<u8> = (0..700).map(|i| circle[(i + 7) % 700]).collect();
    let t = trace(&read, &vec![HI; read.len()]);
    assert!(matches!(run(&t, &circle, Topology::Circular), Ok(Verdict::One(_))));
    assert!(run(&t, &circle[..300], Topology::Linear).is_ok());
}

#[test]
fn a_reverse_read_across_the_origin_of_a_circle_is_one_placement() {
    let reference = random_seq(18, 1000);
    // the construct runs 900..1000 then 0..200 on the circle
    let mut construct = reference[900..].to_vec();
    construct.extend_from_slice(&reference[..200]);
    let o = 150usize; // reference base 50
    construct[o] = other(construct[o]);
    let bases = revcomp(&construct);
    let t = trace(&bases, &vec![HI; bases.len()]);
    let v = one(run(&t, &reference, Topology::Circular).unwrap());
    assert_eq!(v.strand, Strand::Reverse);
    assert_eq!((v.ref_start, v.ref_end), (901, 199));
    let file_idx = construct.len() - 1 - o;
    assert_eq!(v.diffs, vec![Diff::Sub { at: 50, ref_base: reference[50], read_base: construct[o], qual: HI }]);
    assert_eq!(complement(bases[file_idx]), construct[o]);
}

// ---- fix round 1 ----------------------------------------------------------------------------

/// The reviewer's generator, kept so the I1 construct is exactly the one reported
fn rnd(seed: u64, n: usize) -> Vec<u8> {
    let mut x = seed.wrapping_add(0x1234_5678_9ABC_DEF1);
    (0..n)
        .map(|_| {
            x = x.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            b"ACGT"[(x >> 62) as usize]
        })
        .collect()
}

/// A fixed different base, so a block of these never matches the read on its own diagonal
fn shift(b: u8) -> u8 {
    match b {
        b'A' => b'C',
        b'C' => b'G',
        b'G' => b'T',
        _ => b'A',
    }
}

#[test]
fn a_strand_under_the_floor_but_within_the_margin_is_both_strands_overhang() {
    // review I1 (S4-R31): forward fits 100 bases at the very end of a linear reference and the
    // rest hangs off (score 99, only 99 bases count for the floor); reverse aligns every base with
    // a 51-base mismatch block (score 96, under the floor because all 198 bases count)
    let mut rcr = rnd(10, 200);
    rcr[60..111].fill(b'A');
    let read = revcomp(&rcr);
    let mut z = rcr.clone();
    z[60..111].fill(b'C');
    let mut reference = rnd(11, 500);
    reference.extend_from_slice(&z);
    reference.extend(rnd(12, 500));
    reference.extend_from_slice(&read[..100]);

    let p = AlignParams::default();
    let (t, q) = (&read[1..199], [HI; 198]);
    let fwd = align_scored(t, &q, &reference, Topology::Linear, Strand::Forward, &p).unwrap();
    let rev = align_scored(&revcomp(t), &q, &reference, Topology::Linear, Strand::Reverse, &p).unwrap();
    assert_eq!(fwd.placements.iter().map(|x| (x.score, x.overhang_end)).collect::<Vec<_>>(), vec![(99, 99)]);
    assert!(rev.placements.is_empty(), "the reverse strand must be under the floor for this test");
    assert_eq!(rev.best_below_floor.as_ref().map(|x| x.score), Some(96));

    let tr = trace(&read, &vec![HI; read.len()]);
    assert_eq!(
        run(&tr, &reference, Topology::Linear).unwrap(),
        Verdict::BothStrands { fwd: 99, rev: 96, fwd_below_floor: false, rev_below_floor: true, cut: false }
    );
}

/// 200 random bases with A runs at trimmed indices 20..68 and 120..170 (read indices one more)
fn block_read() -> Vec<u8> {
    let mut read = random_seq(40, 200);
    read[21..69].fill(b'A');
    read[121..171].fill(b'A');
    read
}

#[test]
fn a_strand_one_point_under_the_floor_is_both_strands_cut() {
    // S4-R54: the read's two poly-A blocks against the copy's 48-base poly-T run are a
    // low-complexity flood of real chains on different diagonals (76 × 37 seed hits), more than
    // the 64-chain cap, so the answer is cut (S4-R53); the floor arithmetic below is unchanged
    // L = 198, no overhang: forward 99 (passes the floor, 198 >= 198), reverse 98 (fails it,
    // 196 < 198). Forward: 48 mismatches and one inserted read base, 197 pairs, 149 - 48 - 2 = 99.
    // Reverse: 50 mismatches, 198 pairs, 148 - 50 = 98.
    // mismatch blocks are a run of A in the read against a run of C in the copy, so no shifted
    // diagonal inside a block matches anything and the block is exactly its count of mismatches
    let read = block_read();
    let t = read[1..199].to_vec(); // the trim of 200 uniform-quality bases
    let mut f = t.clone();
    f[20..68].fill(b'C');
    let ins = (90..).find(|&i| t[i] != t[i - 1] && t[i] != t[i + 1]).unwrap();
    f.remove(ins); // the read has a base the copy lacks: an insertion
    let mut r = t.clone();
    r[120..170].fill(b'C');
    let mut reference = random_seq(41, 400);
    reference.extend_from_slice(&f);
    reference.extend(random_seq(42, 400));
    reference.extend(revcomp(&r));
    reference.extend(random_seq(43, 400));

    let p = AlignParams::default();
    let q = [HI; 198];
    let fwd = align_scored(&t, &q, &reference, Topology::Linear, Strand::Forward, &p).unwrap();
    let rev = align_scored(&revcomp(&t), &q, &reference, Topology::Linear, Strand::Reverse, &p).unwrap();
    assert_eq!(fwd.placements.iter().map(|x| (x.score, x.overhang_start, x.overhang_end)).collect::<Vec<_>>(), vec![(99, 0, 0)]);
    assert!(rev.placements.is_empty());
    assert_eq!(rev.best_below_floor.as_ref().map(|x| x.score), Some(98));

    let tr = trace(&read, &vec![HI; read.len()]);
    assert_eq!(
        run(&tr, &reference, Topology::Linear).unwrap(),
        Verdict::BothStrands { fwd: 99, rev: 98, fwd_below_floor: false, rev_below_floor: true, cut: true }
    );
}

#[test]
fn both_strands_under_the_floor_with_a_flood_of_chains_is_too_repetitive() {
    // the reverse construct of the test above, alone: one strand under the floor, the other
    // with nothing at all. S4-R54: the input is a low-complexity flood (poly-A blocks against a
    // poly-T run) that exceeds the chain cap, so nothing placed with the search cut is
    // too_repetitive (S4-R52, S4-R53), not no_match
    let read = block_read();
    let t = read[1..199].to_vec();
    let mut r = t.clone();
    r[120..170].fill(b'C');
    let mut reference = random_seq(41, 400);
    reference.extend(revcomp(&r));
    reference.extend(random_seq(43, 400));
    let tr = trace(&read, &vec![HI; read.len()]);
    assert_eq!(run(&tr, &reference, Topology::Linear).unwrap(), Verdict::TooRepetitive { limit: 64 });
}

/// A read whose trim (198 bases) sits exactly on the forward strand and, with `subs` mismatches,
/// on the reverse strand elsewhere
fn two_strand_reference(subs: usize) -> (Vec<u8>, Vec<u8>) {
    let read = random_seq(50, 200);
    let mut r = read[1..199].to_vec();
    for at in [30, 70, 110, 150, 180].into_iter().take(subs) {
        r[at] = shift(r[at]);
    }
    let mut reference = random_seq(51, 400);
    reference.extend_from_slice(&read[1..199]);
    reference.extend(random_seq(52, 400));
    reference.extend(revcomp(&r));
    reference.extend(random_seq(53, 400));
    (read, reference)
}

#[test]
fn the_strand_margin_is_five_percent_not_a_tie() {
    // forward 198; reverse 198 - 2 x subs. 95 % of 198 is 188.1
    let (read, reference) = two_strand_reference(4); // reverse 190: inside the margin
    let t = trace(&read, &vec![HI; read.len()]);
    assert_eq!(
        run(&t, &reference, Topology::Linear).unwrap(),
        Verdict::BothStrands { fwd: 198, rev: 190, fwd_below_floor: false, rev_below_floor: false, cut: false }
    );

    let (read, reference) = two_strand_reference(5); // reverse 188: just outside
    let t = trace(&read, &vec![HI; read.len()]);
    let v = one(run(&t, &reference, Topology::Linear).unwrap());
    assert_eq!(v.strand, Strand::Forward);
    assert!(v.diffs.is_empty());
}

#[test]
fn identity_counts_every_inserted_and_deleted_base_as_a_column() {
    let reference = random_seq(60, 1000);
    // a 30-base deletion: the trim (1..199) is ref 301..400 then ref 430..529, 198 pairs
    let mut read = reference[300..400].to_vec();
    read.extend_from_slice(&reference[430..530]);
    let v = one(run(&trace(&read, &vec![HI; read.len()]), &reference, Topology::Linear).unwrap());
    assert_eq!(v.diffs, vec![Diff::Del { start: 400, end: 430 }]);
    assert_eq!(v.identity, 198.0 / 228.0);

    // a 30-base insertion: the trim (1..229) is 99 + 30 + 99 read bases, 198 pairs
    let mut read = reference[300..400].to_vec();
    read.extend(random_seq(61, 30));
    read.extend_from_slice(&reference[400..500]);
    let v = one(run(&trace(&read, &vec![HI; read.len()]), &reference, Topology::Linear).unwrap());
    assert_eq!(v.diffs.len(), 1, "{:?}", v.diffs);
    assert!(matches!(&v.diffs[0], Diff::Ins { bases, .. } if bases.len() == 30), "{:?}", v.diffs);
    assert_eq!(v.identity, 198.0 / 228.0);
}

#[test]
fn a_zero_cutoff_trims_to_nothing_and_says_the_read_is_too_short() {
    // 0 is a legal cutoff (Biopython gives an empty trim); only a negative one is refused
    let reference = random_seq(70, 1000);
    let read = reference[100..400].to_vec();
    let t = trace(&read, &vec![HI; read.len()]);
    assert_eq!(verify(&t, &reference, Topology::Linear, 1, 0.0, &AlignParams::default()), Err(BioError::ReadTooShort));
}

#[test]
fn a_read_too_long_reports_the_files_base_count() {
    let read = random_seq(80, 4100);
    let t = trace(&read, &vec![HI; read.len()]);
    assert_eq!(t.trim(CUTOFF).len(), 4098);
    let reference = random_seq(81, 1000);
    assert_eq!(run(&t, &reference, Topology::Linear), Err(BioError::ReadTooLong { len: 4100, max: MAX_READ_LEN }));
}

// ---- fix round 2: the floor never hides a better alignment on the same strand (S4-R32) ---------

/// The reviewer's N1 construct: a 200-base read whose first 61 bases sit at the very end of a
/// linear reference (the trim's first 60 match, 138 hang off), and a full-length copy elsewhere
/// with a `block`-base run of A in the read against C in the copy
fn end_hit_and_lookalike(block: usize) -> (Vec<u8>, Vec<u8>) {
    let mut read = rnd(70, 200);
    read[80..80 + block].fill(b'A');
    let mut z = read.clone();
    z[80..80 + block].fill(b'C');
    let mut reference = rnd(71, 500);
    reference.extend_from_slice(&z);
    reference.extend(rnd(72, 500));
    reference.extend_from_slice(&read[..61]);
    (read, reference)
}

#[test]
fn a_better_alignment_under_the_floor_is_listed_beside_the_placement() {
    // the full-length copy: 198 pairs, 51 mismatches, score 96, under the floor (192 < 198);
    // the end hit: 60 exact pairs, score 60, 138 bases of overhang, over the floor (120 >= 60)
    let (read, reference) = end_hit_and_lookalike(51);
    let p = AlignParams::default();
    let a = align_scored(&read[1..199], &[HI; 198], &reference, Topology::Linear, Strand::Forward, &p).unwrap();
    assert_eq!(a.placements.iter().map(|x| (x.score, x.overhang_end)).collect::<Vec<_>>(), vec![(60, 138)]);
    assert_eq!(a.best_below_floor.as_ref().map(|x| (x.score, x.ref_start)), Some((96, 501)));

    let t = trace(&read, &vec![HI; read.len()]);
    let Verdict::Several { members: list, cut: false } = run(&t, &reference, Topology::Linear).unwrap() else { panic!("expected Several, not cut") };
    assert_eq!(list.len(), 2, "{list:?}");
    // the under-floor lookalike first: it scores highest
    let (full, end) = (&list[0], &list[1]);
    assert_eq!((full.strand, full.ref_start, full.ref_end, full.overhang_start, full.overhang_end), (Strand::Forward, 501, 699, 0, 0));
    assert_eq!(full.diffs.len(), 51);
    assert_eq!(full.identity, 147.0 / 198.0);
    assert_eq!((end.strand, end.ref_start, end.ref_end, end.overhang_start, end.overhang_end), (Strand::Forward, 1201, 1261, 0, 138));
    assert!(end.diffs.is_empty());
    assert_eq!(end.identity, 1.0);
    // S4-R34: the lookalike is labelled as under the floor, the placement is not
    assert_eq!((full.below_floor, end.below_floor), (true, false));
}

#[test]
fn an_under_floor_alignment_that_wins_by_less_than_the_margin_is_still_listed() {
    // 68 mismatches: the lookalike scores 62 against the end hit's 60 (3 % better). S4-R32 asks
    // for > 5 %; this lists it too, because the floor must never hide a better-scoring answer
    let (read, reference) = end_hit_and_lookalike(68);
    let t = trace(&read, &vec![HI; read.len()]);
    let Verdict::Several { members: list, cut: false } = run(&t, &reference, Topology::Linear).unwrap() else { panic!("expected Several, not cut") };
    assert_eq!(list.iter().map(|v| (v.ref_start, v.diffs.len())).collect::<Vec<_>>(), vec![(501, 68), (1201, 0)]);
}

#[test]
fn an_under_floor_lookalike_nearly_as_good_as_the_placement_is_listed() {
    // 70 mismatches: the lookalike scores 58 against the end hit's 60, within 5 % of the best
    // placement, so it is a near-tie and is shown (S4-R37; before it, this was One)
    let (read, reference) = end_hit_and_lookalike(70);
    let p = AlignParams::default();
    let a = align_scored(&read[1..199], &[HI; 198], &reference, Topology::Linear, Strand::Forward, &p).unwrap();
    assert_eq!(a.placements.iter().map(|x| x.score).collect::<Vec<_>>(), vec![60]);
    assert_eq!(a.best_below_floor.as_ref().map(|x| (x.score, x.ref_start)), Some((58, 501)));
    let t = trace(&read, &vec![HI; read.len()]);
    let Verdict::Several { members: list, cut: false } = run(&t, &reference, Topology::Linear).unwrap() else { panic!("expected Several, not cut") };
    assert_eq!(list.iter().map(|v| (v.ref_start, v.diffs.len())).collect::<Vec<_>>(), vec![(1201, 0), (501, 70)]);
}

#[test]
fn an_under_floor_lookalike_outside_the_margin_is_not_listed() {
    // 72 mismatches: 54 against 60 is outside 5 % (5400 < 5700), so the placement stands alone
    let (read, reference) = end_hit_and_lookalike(72);
    let p = AlignParams::default();
    let a = align_scored(&read[1..199], &[HI; 198], &reference, Topology::Linear, Strand::Forward, &p).unwrap();
    assert_eq!(a.best_below_floor.as_ref().map(|x| x.score), Some(54));
    let t = trace(&read, &vec![HI; read.len()]);
    let v = one(run(&t, &reference, Topology::Linear).unwrap());
    assert_eq!((v.ref_start, v.overhang_end), (1201, 138));
}

#[test]
fn a_placement_that_is_the_best_alignment_is_not_listed_twice() {
    let reference = random_seq(90, 1000);
    let read = reference[200..500].to_vec();
    let p = AlignParams::default();
    let a = align_scored(&read[1..299], &[HI; 298], &reference, Topology::Linear, Strand::Forward, &p).unwrap();
    assert_eq!(a.placements.len(), 1);
    assert!(a.best_below_floor.as_ref().is_none_or(|u| !a.placements.contains(u)), "never one of the placements");
    let v = one(run(&trace(&read, &vec![HI; read.len()]), &reference, Topology::Linear).unwrap());
    assert_eq!(v.ref_start, 201);
}

#[test]
fn a_chosen_strand_runs_the_same_rule_on_that_strand_only() {
    // the palindrome reference: BothStrands with no strand, One with either strand chosen
    let x = random_seq(6, 120);
    let mut read = x.clone();
    read.extend(revcomp(&x));
    let mut reference = random_seq(7, 400);
    reference.extend_from_slice(&read);
    reference.extend(random_seq(8, 400));
    let t = trace(&read, &vec![HI; read.len()]);
    let p = AlignParams::default();
    assert!(matches!(verify_strand(&t, &reference, Topology::Linear, 0, 0.05, &p, None).unwrap(), Verdict::BothStrands { .. }));
    for s in [Strand::Forward, Strand::Reverse] {
        let v = one(verify_strand(&t, &reference, Topology::Linear, 0, 0.05, &p, Some(s)).unwrap());
        assert_eq!(v.strand, s);
        assert!(!v.below_floor);
    }
    // a strand the read is not on is no match, not the other strand
    let fwd_only: Vec<u8> = random_seq(9, 300);
    let mut reference = random_seq(10, 400);
    reference.extend_from_slice(&fwd_only);
    let t = trace(&fwd_only, &vec![HI; fwd_only.len()]);
    assert_eq!(verify_strand(&t, &reference, Topology::Linear, 0, 0.05, &p, Some(Strand::Reverse)).unwrap(), Verdict::NoMatch);
    assert_eq!(one(verify_strand(&t, &reference, Topology::Linear, 0, 0.05, &p, Some(Strand::Forward)).unwrap()).strand, Strand::Forward);
}
