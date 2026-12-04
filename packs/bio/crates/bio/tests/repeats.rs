//! Repeats deeper than the caps (ruling S4-R50): truncation is never silent. A read inside more
//! than [`MAX_OCCURRENCES`] copies of a unit is "too repetitive", never "no match"; a `several`
//! list cut at the chain cap says it is a lower bound. The inputs are the final review's (F1, F2).

use bench_bio::{AlignParams, MAX_OCCURRENCES, Trace, Verdict, align_scored, revcomp, verify};
use bench_core::{Strand, Topology};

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

fn next(seed: &mut u64) -> u64 {
    *seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
    *seed >> 33
}

fn trace(bases: &[u8]) -> Trace {
    Trace {
        name: "repeat.ab1".into(),
        bases: bases.to_vec(),
        quality: vec![40; bases.len()],
        peaks: (0..bases.len() as u32).map(|i| i * 10).collect(),
        channels: [vec![0; 10], vec![0; 10], vec![0; 10], vec![0; 10]],
        order: *b"GATC",
        notices: Vec::new(),
    }
}

/// A 600-base unit as `copies` dispersed copies with 300-base unique spacers; each copy carries
/// `subs` substitutions at its own positions inside the read region. The read is bases 50..550 of
/// the unit.
fn dispersed(copies: usize, subs: usize) -> (Vec<u8>, Vec<u8>) {
    let unit = random_seq(11, 600);
    let read = unit[50..550].to_vec();
    let mut reference = random_seq(12, 400);
    let mut s = 99u64;
    for c in 0..copies {
        let mut u = unit.clone();
        let mut done = std::collections::HashSet::new();
        while done.len() < subs {
            let p = 50 + (next(&mut s) as usize % 500);
            if done.insert(p) {
                u[p] = if u[p] == b'A' { b'C' } else { b'A' };
            }
        }
        reference.extend_from_slice(&u);
        reference.extend(random_seq(1000 + c as u64, 300));
    }
    (read, reference)
}

/// A tandem array of `copies` copies of a 100-base unit between unique flanks; the read is 500
/// bases from inside it
fn tandem(copies: usize) -> (Vec<u8>, Vec<u8>) {
    let unit = random_seq(21, 100);
    let mut reference = random_seq(22, 500);
    for _ in 0..copies {
        reference.extend_from_slice(&unit);
    }
    reference.extend(random_seq(23, 500));
    let read = reference[1500..2000].to_vec();
    (read, reference)
}

fn run(read: &[u8], reference: &[u8]) -> Verdict {
    verify(&trace(read), reference, Topology::Linear, 1, 0.05, &AlignParams::default()).unwrap()
}

fn circular(read: &[u8], reference: &[u8]) -> Verdict {
    verify(&trace(read), reference, Topology::Circular, 1, 0.05, &AlignParams::default()).unwrap()
}

/// The members of a `Several`, and its `cut`
fn several(v: Verdict) -> (usize, bool) {
    match v {
        Verdict::Several { members, cut } => (members.len(), cut),
        other => panic!("expected Several, got {other:?}"),
    }
}

#[test]
fn sixty_four_exact_copies_are_several_and_not_cut() {
    let (read, reference) = dispersed(64, 0);
    assert_eq!(several(run(&read, &reference)), (64, false));
    assert_eq!(several(circular(&read, &reference)), (64, false));
    let a = align_scored(&read, &[40; 500], &reference, Topology::Linear, Strand::Forward, &AlignParams::default()).unwrap();
    assert_eq!((a.masked, a.hidden_bound, a.cut), (0, None, false), "64 copies: nothing dropped, nothing cut");
}

#[test]
fn sixty_five_exact_copies_are_too_repetitive_not_no_match() {
    for copies in [65, 100] {
        let (read, reference) = dispersed(copies, 0);
        assert_eq!(run(&read, &reference), Verdict::TooRepetitive { limit: MAX_OCCURRENCES }, "{copies} copies");
        assert_eq!(circular(&read, &reference), Verdict::TooRepetitive { limit: MAX_OCCURRENCES }, "{copies} copies, circular");
        // the reverse read is the same answer on the other strand
        assert_eq!(run(&revcomp(&read), &reference), Verdict::TooRepetitive { limit: MAX_OCCURRENCES }, "{copies} copies, reverse");
    }
}

#[test]
fn a_seventy_copy_tandem_array_is_too_repetitive() {
    let (read, reference) = tandem(70);
    assert_eq!(run(&read, &reference), Verdict::TooRepetitive { limit: MAX_OCCURRENCES });
    // 40 copies stay under the limit: every offset is listed, and nothing is cut
    let (read, reference) = tandem(40);
    let (n, cut) = several(run(&read, &reference));
    assert!(n > 1 && !cut, "{n} members, cut {cut}");
}

#[test]
fn a_hundred_diverged_copies_are_a_cut_list() {
    // every copy scores about the same: more than the 64-chain cap fit, so the list is a lower bound
    for copies in [70, 100] {
        let (read, reference) = dispersed(copies, 30);
        let (n, cut) = several(run(&read, &reference));
        assert!(cut, "{copies} copies: {n} members and not cut");
        assert!(n >= MAX_OCCURRENCES && n < copies, "{copies} copies: {n} members");
    }
}

#[test]
fn a_read_whose_only_unique_pieces_name_one_copy_says_others_may_fit() {
    // 65 exact copies of the unit, but the read carries three private substitutions that copy 1
    // shares: copy 1 is placed through the k-mers around them, and the other 64 copies score
    // within the margin (three mismatches in 500) yet hold no seed. The answer must not be a
    // silent One.
    let (read, mut reference) = dispersed(65, 0);
    let mut read = read;
    for at in [150, 250, 350] {
        read[at] = if read[at] == b'A' { b'C' } else { b'A' };
        // copy 1 starts after the 400-base lead; the read is unit bases 50..
        let r = 400 + 50 + at;
        reference[r] = read[at];
    }
    let (n, cut) = several(run(&read, &reference));
    assert!(cut, "{n} members and not cut");
}

/// The re-review's F3 shape: a tandem array of `copies` copies of a `unit`-base unit, each copy
/// with `subs` substitutions of its own, between unique flanks; the read is `len` consensus bases
/// (plus one base each end that the trim drops)
fn diverged_tandem(unit_len: usize, copies: usize, subs: usize, len: usize, seed: u64) -> (Vec<u8>, Vec<u8>) {
    let unit = random_seq(seed, unit_len);
    let mut reference = random_seq(seed + 1, 800);
    let mut s = seed * 7 + 3;
    for _ in 0..copies {
        let mut u = unit.clone();
        let mut done = std::collections::HashSet::new();
        while done.len() < subs {
            let q = next(&mut s) as usize % unit_len;
            if done.insert(q) {
                u[q] = match u[q] {
                    b'A' => b'C',
                    b'C' => b'G',
                    b'G' => b'T',
                    _ => b'A',
                };
            }
        }
        reference.extend(u);
    }
    reference.extend(random_seq(seed + 2, 800));
    let read: Vec<u8> = (0..len + 2).map(|i| unit[(i + 13) % unit_len]).collect();
    (read, reference)
}

/// F3 (S4-R53): past the 64-chain cap every further offset of a diverged tandem array overlaps a
/// taken one; they were dropped as "the same place" with no flag. Reaching the cap is the signal.
#[test]
fn a_diverged_tandem_array_past_the_chain_cap_is_cut() {
    for (copies, len, near) in [(80, 500, 76), (70, 500, 66), (100, 900, 92)] {
        let (read, reference) = diverged_tandem(100, copies, 4, len, 131);
        let v = run(&read, &reference);
        let (n, cut) = several(v);
        assert!(cut, "{copies} copies, {len}-base read: {n} listed of the {near} offsets within the margin, and not cut");
    }
}
