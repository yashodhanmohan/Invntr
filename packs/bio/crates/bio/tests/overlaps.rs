//! Designing Gibson overlaps (`design_overlaps`). Every expected value here is worked out by plain
//! string arithmetic in the test — slicing, reverse-complementing and searching — never by the code
//! under test. The melting temperatures the design reports are the `tm` module's, which has its own
//! Biopython oracle (`tests/oracle/dump_tm.py`); these tests check that the number reported belongs
//! to the bases reported.

use bench_bio::{
    BIND_RANGE, BIND_TM, BioError, DEFAULT_OVERLAP, Fragment, GibsonParams, MIN_EXISTING_OVERLAP, OverlapInput, OverlapParams, Split, TmConditions,
    design_overlaps, fragment_of_record, gibson, revcomp, tm,
};
use bench_core::{Record, Topology};

/// Deterministic pseudo-random bases: the same seed always gives the same sequence
fn bases_of(seed: u64, n: usize) -> Vec<u8> {
    let mut x = seed;
    (0..n)
        .map(|_| {
            x = x.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            b"ACGT"[((x >> 33) % 4) as usize]
        })
        .collect()
}

fn input(name: &str, seq: &[u8]) -> OverlapInput {
    OverlapInput { name: name.to_string(), seq: seq.to_vec(), reverse: false }
}

fn turned(name: &str, seq: &[u8]) -> OverlapInput {
    OverlapInput { name: name.to_string(), seq: seq.to_vec(), reverse: true }
}

fn linear(seq: &[u8]) -> Record {
    Record { name: "x".into(), seq: seq.to_vec(), topology: Topology::Linear, ..Record::default() }
}

fn piece(seq: &[u8]) -> Fragment {
    fragment_of_record(&linear(seq)).unwrap()
}

/// The last `k` bases, worked out here and not by the code under test
fn tail(seq: &[u8], k: usize) -> Vec<u8> {
    seq[seq.len() - k..].to_vec()
}

fn head(seq: &[u8], k: usize) -> Vec<u8> {
    seq[..k].to_vec()
}

#[test]
fn half_gives_each_fragment_half_of_the_overlap_and_both_ends_then_hold_it() {
    let (a, b) = (bases_of(1, 300), bases_of(2, 400));
    let plan = design_overlaps(&[input("a", &a), input("b", &b)], &OverlapParams::default()).unwrap();

    // circular: two junctions, a → b and b → a
    assert_eq!(plan.junctions.len(), 2);
    assert_eq!((plan.junctions[0].up, plan.junctions[0].down), (0, 1));
    assert_eq!((plan.junctions[1].up, plan.junctions[1].down), (1, 0));
    for j in &plan.junctions {
        assert_eq!(j.bases.len(), DEFAULT_OVERLAP);
        assert_eq!((j.from_up, j.from_down), (15, 15), "half each");
        assert!(!j.existing);
    }
    // the bases of each junction, worked out here
    assert_eq!(plan.junctions[0].bases, [tail(&a, 15), head(&b, 15)].concat());
    assert_eq!(plan.junctions[1].bases, [tail(&b, 15), head(&a, 15)].concat());

    // what each fragment gains, and the sequence it becomes
    let (fa, fb) = (&plan.fragments[0], &plan.fragments[1]);
    assert_eq!(fa.left, tail(&b, 15));
    assert_eq!(fa.right, head(&b, 15));
    assert_eq!(fb.left, tail(&a, 15));
    assert_eq!(fb.right, head(&a, 15));
    assert_eq!(fa.seq, [tail(&b, 15), a.clone(), head(&b, 15)].concat());
    assert_eq!(fb.seq, [tail(&a, 15), b.clone(), head(&a, 15)].concat());

    // every junction's bases really are at the two ends they say
    for j in &plan.junctions {
        assert!(plan.fragments[j.up].seq.ends_with(&j.bases), "the upstream fragment ends with the overlap");
        assert!(plan.fragments[j.down].seq.starts_with(&j.bases), "the downstream fragment starts with it");
    }

    // and the fragments now assemble: this is the whole point of the command
    let pieces = [piece(&fa.seq), piece(&fb.seq)];
    let out = gibson(&pieces, &GibsonParams::default()).unwrap();
    assert_eq!(out.assemblies.len(), 1, "{:?}", out.notices);
    assert!(out.assemblies[0].circular);
    assert_eq!(out.assemblies[0].seq.len(), a.len() + b.len(), "each overlap is in the product once");
}

#[test]
fn left_puts_the_whole_overlap_on_the_downstream_fragment() {
    let (a, b) = (bases_of(3, 200), bases_of(4, 200));
    let p = OverlapParams { split: Split::Left, circular: false, ..OverlapParams::default() };
    let plan = design_overlaps(&[input("a", &a), input("b", &b)], &p).unwrap();

    assert_eq!(plan.junctions.len(), 1, "a linear design of two fragments has one junction");
    let j = &plan.junctions[0];
    assert_eq!((j.from_up, j.from_down), (30, 0));
    assert_eq!(j.bases, tail(&a, 30));
    assert!(plan.fragments[0].left.is_empty() && plan.fragments[0].right.is_empty(), "the upstream fragment is not changed");
    assert_eq!(plan.fragments[1].left, tail(&a, 30));
    assert!(plan.fragments[1].right.is_empty(), "the outer end of a linear design is left alone");
    assert_eq!(plan.fragments[1].seq, [tail(&a, 30), b.clone()].concat());
}

#[test]
fn ends_that_already_overlap_are_reported_and_nothing_is_added() {
    let a = bases_of(5, 250);
    // b starts with a's last 25 bases: a real tailed PCR product
    let b = [tail(&a, 25), bases_of(6, 200)].concat();
    let p = OverlapParams { circular: false, ..OverlapParams::default() };
    let plan = design_overlaps(&[input("a", &a), input("b", &b)], &p).unwrap();

    let j = &plan.junctions[0];
    assert!(j.existing);
    assert_eq!(j.bases, tail(&a, 25), "the longest match, not the asked-for length");
    assert_eq!(j.from_up, 25);
    assert!(plan.fragments.iter().all(|f| f.left.is_empty() && f.right.is_empty()), "nothing was added");
    assert_eq!(plan.fragments[0].seq, a, "the fragment is unchanged");
    assert!(plan.notices.iter().any(|n| n.contains("already share 25 bases")), "{:?}", plan.notices);

    // one base under the minimum is not an overlap, so it is designed
    let short = [tail(&a, MIN_EXISTING_OVERLAP - 1), bases_of(7, 200)].concat();
    let plan = design_overlaps(&[input("a", &a), input("b", &short)], &p).unwrap();
    assert!(!plan.junctions[0].existing);
}

#[test]
fn a_reversed_fragment_is_designed_on_its_reverse_complement() {
    let (a, b) = (bases_of(8, 300), bases_of(9, 300));
    let rc = revcomp(&b);
    let p = OverlapParams { circular: false, ..OverlapParams::default() };
    let plan = design_overlaps(&[input("a", &a), turned("b", &b)], &p).unwrap();

    assert_eq!(plan.junctions[0].bases, [tail(&a, 15), head(&rc, 15)].concat(), "the overlap uses the turned-round reading");
    assert_eq!(plan.fragments[1].seq, [tail(&a, 15), rc.clone()].concat());
    assert_eq!(plan.fragments[0].right, head(&rc, 15));
}

#[test]
fn three_fragments_make_three_junctions_and_one_circle() {
    let parts = [bases_of(10, 300), bases_of(11, 400), bases_of(12, 500)];
    let inputs: Vec<OverlapInput> = parts.iter().enumerate().map(|(i, s)| input(&format!("p{i}"), s)).collect();
    let plan = design_overlaps(&inputs, &OverlapParams::default()).unwrap();
    assert_eq!(plan.junctions.iter().map(|j| (j.up, j.down)).collect::<Vec<_>>(), vec![(0, 1), (1, 2), (2, 0)]);

    let pieces: Vec<Fragment> = plan.fragments.iter().map(|f| piece(&f.seq)).collect();
    let out = gibson(&pieces, &GibsonParams::default()).unwrap();
    assert_eq!(out.assemblies.len(), 1, "{:?}", out.notices);
    assert_eq!(out.assemblies[0].seq.len(), parts.iter().map(Vec::len).sum::<usize>());
}

#[test]
fn an_overlap_that_would_appear_three_times_is_refused() {
    let a = bases_of(13, 300);
    // the overlap `left` would design, planted inside the other fragment as well
    let planted = tail(&a, 30);
    let b = [bases_of(14, 100), planted.clone(), bases_of(15, 100)].concat();
    let p = OverlapParams { split: Split::Left, circular: false, ..OverlapParams::default() };
    match design_overlaps(&[input("a", &a), input("b", &b)], &p) {
        Err(BioError::OverlapNotUnique { bases }) => assert_eq!(bases.as_bytes(), planted.as_slice()),
        other => panic!("{other:?}"),
    }
}

#[test]
fn an_overlap_longer_than_a_fragment_is_refused_with_its_numbers() {
    let a = bases_of(16, 300);
    let b = bases_of(17, 20);
    let p = OverlapParams { split: Split::Left, circular: false, ..OverlapParams::default() };
    // `left` takes all 30 bases from the upstream fragment, so a 20 bp downstream one is fine
    assert!(design_overlaps(&[input("a", &a), input("b", &b)], &p).is_ok());
    // the other way round it cannot give them
    let why = match design_overlaps(&[input("b", &b), input("a", &a)], &p) {
        Err(BioError::BadDesign(why)) => why,
        other => panic!("{other:?}"),
    };
    assert!(why.contains("fragment 1 (b)") && why.contains("20 bp") && why.contains("30"), "{why}");
}

#[test]
fn two_overlaps_of_one_fragment_that_would_share_its_bases_are_refused() {
    // 25 bp between two 30-base overlaps: 15 of its head and 15 of its tail are 30 bases of a
    // 25 bp fragment, so the two junctions would claim the same bases
    let a = bases_of(18, 400);
    let small = bases_of(19, 25);
    let why = match design_overlaps(&[input("a", &a), input("small", &small)], &OverlapParams::default()) {
        Err(BioError::BadDesign(why)) => why,
        other => panic!("{other:?}"),
    };
    assert!(why.contains("fragment 2 (small)") && why.contains("share bases"), "{why}");
}

#[test]
fn the_tailed_primers_are_the_arm_and_the_fragments_own_bases() {
    let (a, b) = (bases_of(20, 400), bases_of(21, 400));
    let c = TmConditions::default();
    let plan = design_overlaps(&[input("a", &a), input("b", &b)], &OverlapParams::default()).unwrap();
    let f = &plan.fragments[0];

    // forward: the left arm, then the first bases of the fragment itself
    assert_eq!(f.forward.tail, f.left);
    assert_eq!(f.forward.bind, head(&a, f.forward.bind.len()));
    assert_eq!(f.forward.oligo, [f.forward.tail.clone(), f.forward.bind.clone()].concat());
    // reverse: the right arm turned round, then the fragment's last bases turned round
    assert_eq!(f.reverse.tail, revcomp(&f.right));
    assert_eq!(f.reverse.bind, revcomp(&tail(&a, f.reverse.bind.len())));
    assert_eq!(f.reverse.oligo, [f.reverse.tail.clone(), f.reverse.bind.clone()].concat());
    // the primer really is the end of the fragment the design makes
    assert!(f.seq.starts_with(&f.forward.oligo));
    assert_eq!(revcomp(&f.reverse.oligo), tail(&f.seq, f.reverse.oligo.len()));

    for primer in [&f.forward, &f.reverse] {
        assert!(BIND_RANGE.contains(&primer.bind.len()), "{} nt", primer.bind.len());
        let melts = tm(&primer.bind, &c).unwrap();
        assert_eq!(primer.tm_bind.map(|t| (t * 1e9).round()), Some((melts * 1e9).round()), "the Tm belongs to the bases reported");
        assert!(melts >= BIND_TM || primer.bind.len() == *BIND_RANGE.end(), "the shortest length that reaches {BIND_TM} °C, or the longest: {melts}");
        assert!(primer.tm_full.unwrap() > 0.0);
    }

    // a caller that fixes the binding length gets it
    let p = OverlapParams { bind: Some(22), ..OverlapParams::default() };
    let plan = design_overlaps(&[input("a", &a), input("b", &b)], &p).unwrap();
    assert_eq!(plan.fragments[0].forward.bind.len(), 22);
}

#[test]
fn the_reported_tm_and_gc_belong_to_the_reported_bases() {
    let (a, b) = (bases_of(22, 300), bases_of(23, 300));
    let c = TmConditions { na_mm: 50.0, mg_mm: 2.0, ..TmConditions::default() };
    let p = OverlapParams { conditions: c.clone(), ..OverlapParams::default() };
    let plan = design_overlaps(&[input("a", &a), input("b", &b)], &p).unwrap();
    for j in &plan.junctions {
        let melts = tm(&j.bases, &c).unwrap();
        assert_eq!(j.tm.map(|t| (t * 1e9).round()), Some((melts * 1e9).round()));
        let gc = 100.0 * j.bases.iter().filter(|b| matches!(b, b'G' | b'C')).count() as f64 / j.bases.len() as f64;
        assert!((j.gc - gc).abs() < 1e-9, "{} against {gc}", j.gc);
    }
}

#[test]
fn an_overlap_outside_the_usual_numbers_is_warned_about_and_not_refused() {
    // the two ends that meet hold nothing but A and T: low GC and a long run
    let a = [bases_of(28, 200), vec![b'A'; 15]].concat();
    let b = [vec![b'T'; 15], bases_of(29, 200)].concat();
    let p = OverlapParams { circular: false, ..OverlapParams::default() };
    let plan = design_overlaps(&[input("a", &a), input("b", &b)], &p).unwrap();
    let said = plan.junctions[0].warnings.join("; ");
    assert!(said.contains("GC"), "{said}");
    assert!(said.contains("a run of"), "{said}");
}

#[test]
fn a_letter_that_is_not_a_base_leaves_the_tm_out_and_says_so() {
    let a = [bases_of(24, 200), vec![b'N'; 20]].concat();
    let b = bases_of(25, 200);
    let p = OverlapParams { circular: false, ..OverlapParams::default() };
    let plan = design_overlaps(&[input("a", &a), input("b", &b)], &p).unwrap();
    assert_eq!(plan.junctions[0].tm, None);
    assert!(plan.junctions[0].warnings.iter().any(|w| w.contains("Tm cannot be computed")), "{:?}", plan.junctions[0].warnings);
}

#[test]
fn hostile_sizes_and_shapes_never_panic() {
    let seqs: Vec<Vec<u8>> = vec![
        Vec::new(),
        b"A".to_vec(),
        vec![b'A'; 15],
        vec![b'A'; 16],
        vec![b'G'; 80],
        bases_of(26, 81),
        bases_of(27, 300),
        b"ACGTNNNNRYKM".to_vec(),
        "acgtacgtacgtacgtacgtacgtacgtacgtacgt".as_bytes().to_vec(),
    ];
    let params: Vec<OverlapParams> = [0usize, 1, 14, 15, 16, 79, 80, 81, usize::MAX]
        .into_iter()
        .flat_map(|overlap| {
            [(true, Split::Half, None), (false, Split::Left, Some(0)), (true, Split::Left, Some(18)), (false, Split::Half, Some(usize::MAX))]
                .into_iter()
                .map(move |(circular, split, bind)| OverlapParams { overlap, circular, split, bind, conditions: TmConditions::default() })
        })
        .collect();
    for p in &params {
        for a in &seqs {
            for b in &seqs {
                let inputs = [input("a", a), input("b", b), turned("c", a)];
                // no fragment, one, two and three, the last one turned round
                for n in [0usize, 1, 2, 3] {
                    let _ = design_overlaps(&inputs[..n], p);
                }
            }
        }
    }
}
