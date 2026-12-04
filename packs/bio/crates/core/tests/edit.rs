//! Sequence edits: features move with edits that don't touch them, grow, shrink or go when an
//! edit cuts into them, and every such change comes back as a warning (spec §5.3).

use bench_core::edit::{self, EditWarning, Range, WarningKind};
use bench_core::{Feature, Location, LocationOp, Qualifier, Record, Span, Strand, Topology};

use WarningKind::*;

/// The 60 bases of `tests/corpus/wrap_origin.gb` (core may not read files through formats)
const WRAP_SEQ: &[u8] = b"agggtgaactgctccgtttaccggtaagcgcgatcctgaatcggacttcaatggctagca";

fn sp(start: usize, end: usize, strand: Strand) -> Span {
    Span { start, end, strand, partial_start: false, partial_end: false, between: false }
}

fn fwd(start: usize, end: usize) -> Span {
    sp(start, end, Strand::Forward)
}

fn feature(kind: &str, label: &str, spans: Vec<Span>, op: LocationOp) -> Feature {
    Feature {
        kind: kind.into(),
        location: Location { spans, op, verbatim: None },
        qualifiers: vec![Qualifier { key: "label".into(), value: Some(label.into()) }],
    }
}

/// A record of `len` bases (ACGT repeated) holding these features
fn record(len: usize, topology: Topology, features: Vec<Feature>) -> Record {
    Record { name: "test".into(), topology, seq: b"ACGT".iter().copied().cycle().take(len).collect(), features, header: Default::default() }
}

/// The usual test record: 60 bp linear, a CDS at 0..30
fn cds_record() -> Record {
    record(60, Topology::Linear, vec![feature("CDS", "cds", vec![fwd(0, 30)], LocationOp::Single)])
}

/// `wrap_origin.gb` built by hand: source 1..60, gene and CDS join(51..60,1..8)
fn wrap_record() -> Record {
    let join = || vec![fwd(50, 60), fwd(0, 8)];
    let mut cds = feature("CDS", "wrapA", join(), LocationOp::Join);
    cds.qualifiers.push(Qualifier { key: "codon_start".into(), value: Some("1".into()) });
    cds.qualifiers.push(Qualifier { key: "translation".into(), value: Some("MASKGE".into()) });
    Record {
        name: "WRAPORIGIN".into(),
        topology: Topology::Circular,
        seq: WRAP_SEQ.to_vec(),
        features: vec![feature("source", "source", vec![fwd(0, 60)], LocationOp::Single), feature("gene", "wrapA", join(), LocationOp::Join), cds],
        header: Default::default(),
    }
}

fn spans(f: &Feature) -> Vec<(usize, usize)> {
    f.location.spans.iter().map(|s| (s.start, s.end)).collect()
}

fn kinds(w: &[EditWarning]) -> Vec<WarningKind> {
    w.iter().map(|w| w.kind).collect()
}

fn cds(rec: &Record) -> &Feature {
    rec.features.iter().find(|f| f.kind == "CDS").unwrap_or_else(|| panic!("no CDS left in {:?}", rec.features))
}

/// Every location an edit leaves must write out and read back as itself against the new sequence
fn assert_round_trips(rec: &Record) {
    for f in &rec.features {
        if f.location.verbatim.is_some() {
            continue;
        }
        let text = f.location.to_genbank();
        let back = Location::parse(&text, rec.seq.len()).unwrap_or_else(|e| panic!("{} {text}: {e}", f.label()));
        assert_eq!(back, f.location, "{} {text}", f.label());
    }
}

fn ok(r: Result<Vec<EditWarning>, bench_core::CoreError>, rec: &Record) -> Vec<WarningKind> {
    let w = r.unwrap_or_else(|e| panic!("{e}"));
    assert_round_trips(rec);
    kinds(&w)
}

// ----- the brief's cases -----

#[test]
fn insert_inside_grows() {
    let mut rec = cds_record();
    assert_eq!(ok(edit::insert(&mut rec, 10, b"GGG"), &rec), vec![Grown]);
    assert_eq!(spans(cds(&rec)), vec![(0, 33)]);
    assert_eq!(rec.seq.len(), 63);
    assert_eq!(rec.seq.get(10..13), Some(&b"GGG"[..]));
}

#[test]
fn one_base_insert_inside_is_a_frame_shift() {
    let mut rec = cds_record();
    assert_eq!(ok(edit::insert(&mut rec, 10, b"G"), &rec), vec![Grown, FrameShift]);
    assert_eq!(spans(cds(&rec)), vec![(0, 31)]);
}

#[test]
fn insert_at_the_ends_shifts_or_leaves_it_quietly() {
    let mut rec = cds_record();
    assert_eq!(ok(edit::insert(&mut rec, 0, b"GGGG"), &rec), vec![]);
    assert_eq!(spans(cds(&rec)), vec![(4, 34)]);
    let mut rec = cds_record();
    assert_eq!(ok(edit::insert(&mut rec, 30, b"GGGG"), &rec), vec![]);
    assert_eq!(spans(cds(&rec)), vec![(0, 30)]);
}

#[test]
fn delete_all_of_it_removes_it() {
    let mut rec = cds_record();
    assert_eq!(ok(edit::delete(&mut rec, Range { start: 0, end: 30 }), &rec), vec![Removed]);
    assert!(rec.features.is_empty());
    assert_eq!(rec.seq.len(), 30);
}

#[test]
fn delete_part_of_it_trims_it() {
    let mut rec = cds_record();
    let w = ok(edit::delete(&mut rec, Range { start: 25, end: 40 }), &rec);
    assert!(w.contains(&Trimmed), "{w:?}");
    assert!(w.contains(&FrameShift), "5 bp off a CDS: {w:?}");
    assert_eq!(spans(cds(&rec)), vec![(0, 25)]);
}

#[test]
fn delete_a_whole_join_piece_removes_the_piece() {
    let mut rec = record(60, Topology::Linear, vec![feature("CDS", "cds", vec![fwd(0, 10), fwd(20, 32)], LocationOp::Join)]);
    let w = ok(edit::delete(&mut rec, Range { start: 18, end: 34 }), &rec);
    assert_eq!(w, vec![PartRemoved]);
    let f = cds(&rec);
    assert_eq!(spans(f), vec![(0, 10)]);
    assert_eq!(f.location.op, LocationOp::Single, "one piece left is a plain range");
}

#[test]
fn replace_with_as_many_bases_is_no_frame_shift() {
    let mut rec = cds_record();
    let w = ok(edit::replace(&mut rec, Range { start: 5, end: 8 }, b"TTT"), &rec);
    assert!(!w.contains(&FrameShift), "{w:?}");
    assert_eq!(spans(cds(&rec)), vec![(0, 30)]);
    assert_eq!(rec.seq.get(5..8), Some(&b"TTT"[..]));
    assert_eq!(rec.seq.len(), 60);
}

// ----- Review Focus 2: a feature across the origin -----

#[test]
fn wrap_insert_at_zero_grows_the_piece_after_the_origin() {
    let mut rec = wrap_record();
    let w = edit::insert(&mut rec, 0, b"TT").unwrap_or_else(|e| panic!("{e}"));
    assert_round_trips(&rec);
    assert_eq!(spans(cds(&rec)), vec![(52, 62), (0, 10)]);
    assert_eq!(rec.seq.get(0..2), Some(&b"TT"[..]));
    let of = |l: &str| w.iter().filter(|w| w.feature == l).map(|w| w.kind).collect::<Vec<_>>();
    assert_eq!(of("source"), vec![Grown], "the source covers the whole circle, so the origin is inside it too");
    assert_eq!(spans(&rec.features[0]), vec![(0, 62)]);
    assert_eq!(of("wrapA"), vec![Grown, Grown, FrameShift], "gene, then CDS");
}

#[test]
fn wrap_insert_at_the_end_is_the_same_as_at_zero() {
    let mut at0 = wrap_record();
    let w0 = edit::insert(&mut at0, 0, b"TTT").unwrap_or_else(|e| panic!("{e}"));
    let mut at60 = wrap_record();
    let w60 = edit::insert(&mut at60, 60, b"TTT").unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(at0, at60);
    assert_eq!(w0, w60);
    assert_eq!(spans(cds(&at60)), vec![(53, 63), (0, 11)]);
}

#[test]
fn wrap_set_origin_makes_one_span_and_back_restores_the_join() {
    let original = wrap_record();
    let mut rec = original.clone();
    edit::set_origin(&mut rec, 30).unwrap_or_else(|e| panic!("{e}"));
    assert_round_trips(&rec);
    let f = cds(&rec);
    assert_eq!(spans(f), vec![(20, 38)]);
    assert_eq!(f.location.op, LocationOp::Single);
    assert_eq!(spans(&rec.features[0]), vec![(0, 60)], "the source still covers the whole circle");
    assert_eq!(rec.seq.get(20..38), Some(&b"atggctagcaagggtgaa"[..]));
    // the old origin is now at 30
    edit::set_origin(&mut rec, 30).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(rec, original);
}

#[test]
fn wrap_reverse_complement_flips_the_strand() {
    let mut rec = wrap_record();
    ok(edit::reverse_complement(&mut rec, None), &rec);
    let f = cds(&rec);
    assert_eq!(spans(f), vec![(0, 10), (52, 60)]);
    assert!(f.location.spans.iter().all(|s| s.strand == Strand::Reverse));
    assert_eq!(f.location.to_genbank(), "complement(join(53..60,1..10))");
    // twice is the original
    ok(edit::reverse_complement(&mut rec, None), &rec);
    assert_eq!(rec, wrap_record());
}

#[test]
fn one_base_circle_deleted_to_nothing() {
    let mut rec = record(1, Topology::Circular, vec![feature("misc_feature", "m", vec![fwd(0, 1)], LocationOp::Single)]);
    assert_eq!(ok(edit::delete(&mut rec, Range { start: 0, end: 1 }), &rec), vec![Removed]);
    assert!(rec.seq.is_empty() && rec.features.is_empty());
    // and the empty record takes further edits without trouble
    assert_eq!(ok(edit::reverse_complement(&mut rec, None), &rec), vec![]);
    edit::set_origin(&mut rec, 0).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(ok(edit::insert(&mut rec, 0, b"A"), &rec), vec![]);
    assert_eq!(rec.seq, b"A");
}

#[test]
fn hostile_positions_are_errors() {
    let mut rec = cds_record();
    let before = rec.clone();
    assert!(edit::insert(&mut rec, 61, b"A").is_err());
    assert!(edit::insert(&mut rec, usize::MAX, b"A").is_err());
    assert!(edit::delete(&mut rec, Range { start: 40, end: 20 }).is_err(), "reversed range on a linear record");
    assert!(edit::replace(&mut rec, Range { start: 40, end: 20 }, b"A").is_err());
    assert!(edit::reverse_complement(&mut rec, Some(Range { start: 40, end: 20 })).is_err());
    assert!(edit::delete(&mut rec, Range { start: 10, end: 61 }).is_err());
    assert!(edit::delete(&mut rec, Range { start: usize::MAX, end: usize::MAX }).is_err());
    assert!(edit::set_origin(&mut rec, 10).is_err(), "a linear record has no origin to move");
    let mut circ = wrap_record();
    assert!(edit::set_origin(&mut circ, 61).is_err());
    assert!(edit::insert(&mut rec, 3, b"hello").is_err(), "not DNA");
    assert_eq!(rec, before, "a refused edit changes nothing");
}

// ----- beyond the brief -----

#[test]
fn empty_edits_change_nothing() {
    let mut rec = cds_record();
    assert_eq!(ok(edit::insert(&mut rec, 10, b""), &rec), vec![]);
    assert_eq!(ok(edit::delete(&mut rec, Range { start: 10, end: 10 }), &rec), vec![]);
    assert_eq!(ok(edit::reverse_complement(&mut rec, Some(Range { start: 7, end: 7 })), &rec), vec![]);
    assert_eq!(rec, cds_record());
}

#[test]
fn features_after_an_edit_move_with_it() {
    let mut rec = record(
        60,
        Topology::Linear,
        vec![feature("CDS", "cds", vec![fwd(0, 30)], LocationOp::Single), feature("misc_feature", "m", vec![fwd(40, 50)], LocationOp::Single)],
    );
    assert_eq!(ok(edit::delete(&mut rec, Range { start: 32, end: 36 }), &rec), vec![]);
    assert_eq!(spans(&rec.features[1]), vec![(36, 46)]);
    assert_eq!(ok(edit::insert(&mut rec, 35, b"ACGTACG"), &rec), vec![]);
    assert_eq!(spans(&rec.features[1]), vec![(43, 53)]);
}

#[test]
fn delete_inside_trims_and_counts_the_frame() {
    let mut rec = cds_record();
    assert_eq!(ok(edit::delete(&mut rec, Range { start: 10, end: 16 }), &rec), vec![Trimmed]);
    assert_eq!(spans(cds(&rec)), vec![(0, 24)]);
    let mut rec = cds_record();
    assert_eq!(ok(edit::delete(&mut rec, Range { start: 0, end: 4 }), &rec), vec![Trimmed, FrameShift]);
    assert_eq!(spans(cds(&rec)), vec![(0, 26)]);
}

#[test]
fn replacing_the_first_or_last_base_keeps_the_feature_whole() {
    for (range, at) in [(Range { start: 0, end: 1 }, 0), (Range { start: 29, end: 30 }, 29)] {
        let mut rec = cds_record();
        let w = ok(edit::replace(&mut rec, range, b"T"), &rec);
        assert!(!w.contains(&FrameShift), "{w:?}");
        assert_eq!(spans(cds(&rec)), vec![(0, 30)]);
        assert_eq!(rec.seq.get(at), Some(&b'T'));
    }
}

#[test]
fn replace_across_the_end_trims_to_the_outside_part() {
    let mut rec = cds_record();
    let w = ok(edit::replace(&mut rec, Range { start: 25, end: 40 }, b"TTTTT"), &rec);
    assert_eq!(spans(cds(&rec)), vec![(0, 25)]);
    assert!(w.contains(&Trimmed) && !w.contains(&Grown), "{w:?}");
}

#[test]
fn replacing_all_of_it_removes_it() {
    let mut rec = cds_record();
    assert_eq!(ok(edit::replace(&mut rec, Range { start: 0, end: 30 }, b"TTT"), &rec), vec![Removed]);
    assert!(rec.features.is_empty());
}

#[test]
fn net_length_decides_the_frame_shift_on_replace() {
    let mut rec = cds_record();
    let w = ok(edit::replace(&mut rec, Range { start: 5, end: 9 }, b"T"), &rec);
    assert!(!w.contains(&FrameShift), "4 out, 1 in is 3 shorter: {w:?}");
    assert_eq!(spans(cds(&rec)), vec![(0, 27)]);
    let mut rec = cds_record();
    let w = ok(edit::replace(&mut rec, Range { start: 5, end: 9 }, b"TT"), &rec);
    assert!(w.contains(&FrameShift), "{w:?}");
}

#[test]
fn frame_shift_only_for_cds() {
    let mut rec = record(60, Topology::Linear, vec![feature("gene", "g", vec![fwd(0, 30)], LocationOp::Single)]);
    assert_eq!(ok(edit::insert(&mut rec, 10, b"A"), &rec), vec![Grown]);
}

#[test]
fn stale_translation_is_named_not_rewritten() {
    let mut rec = cds_record();
    rec.features[0].qualifiers.push(Qualifier { key: "translation".into(), value: Some("MMMMMMMMMM".into()) });
    let w = edit::insert(&mut rec, 10, b"A").unwrap_or_else(|e| panic!("{e}"));
    assert!(w.iter().any(|w| w.message.contains("/translation")), "{w:?}");
    assert_eq!(rec.features[0].qualifier("translation"), Some("MMMMMMMMMM"));
    assert!(w.iter().all(|w| w.feature == "cds"));
}

#[test]
fn verbatim_locations_are_reported_on_every_edit() {
    let mut rec = cds_record();
    rec.features.push(Feature {
        kind: "misc_feature".into(),
        location: Location { spans: vec![], op: LocationOp::Single, verbatim: Some("J00194.1:100..202".into()) },
        qualifiers: vec![],
    });
    type EditFn = Box<dyn Fn(&mut Record) -> Vec<EditWarning>>;
    let edits: Vec<EditFn> = vec![
        Box::new(|r| edit::insert(r, 50, b"A").unwrap_or_default()),
        Box::new(|r| edit::delete(r, Range { start: 50, end: 51 }).unwrap_or_default()),
        Box::new(|r| edit::replace(r, Range { start: 50, end: 51 }, b"A").unwrap_or_default()),
        Box::new(|r| edit::reverse_complement(r, None).unwrap_or_default()),
        Box::new(|r| edit::reverse_complement(r, Some(Range { start: 40, end: 50 })).unwrap_or_default()),
    ];
    for e in edits {
        let mut r = rec.clone();
        let w = e(&mut r);
        assert!(w.iter().any(|w| w.kind == LocationNotUpdated && w.feature == "misc_feature"), "{w:?}");
        assert_eq!(r.features.last().and_then(|f| f.location.verbatim.as_deref()), Some("J00194.1:100..202"));
    }
    let mut circ = wrap_record();
    circ.features.push(rec.features[1].clone());
    let w = edit::set_origin(&mut circ, 5).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(kinds(&w), vec![LocationNotUpdated]);
}

#[test]
fn insert_at_a_join_boundary() {
    // pieces that touch: the insertion lands inside the feature and goes to the piece after it
    let mut rec = record(60, Topology::Linear, vec![feature("CDS", "c", vec![fwd(0, 10), fwd(10, 20)], LocationOp::Join)]);
    assert_eq!(ok(edit::insert(&mut rec, 10, b"AAA"), &rec), vec![Grown]);
    assert_eq!(spans(cds(&rec)), vec![(0, 10), (10, 23)]);
    // pieces with a gap: an insertion at a piece's edge or in the gap only moves the pieces after it
    let mut rec = record(60, Topology::Linear, vec![feature("CDS", "c", vec![fwd(0, 10), fwd(20, 30)], LocationOp::Join)]);
    assert_eq!(ok(edit::insert(&mut rec, 10, b"A"), &rec), vec![]);
    assert_eq!(ok(edit::insert(&mut rec, 15, b"A"), &rec), vec![]);
    assert_eq!(ok(edit::insert(&mut rec, 22, b"A"), &rec), vec![]);
    assert_eq!(spans(cds(&rec)), vec![(0, 10), (23, 33)]);
}

#[test]
fn delete_across_the_origin() {
    let mut rec = wrap_record();
    let w = ok(edit::delete(&mut rec, Range { start: 55, end: 3 }), &rec);
    assert!(w.contains(&Trimmed) && !w.contains(&PartRemoved), "{w:?}");
    assert_eq!(rec.seq.len(), 52);
    assert_eq!(rec.seq.first(), WRAP_SEQ.get(3));
    assert_eq!(spans(cds(&rec)), vec![(47, 52), (0, 5)]);
    assert_eq!(spans(&rec.features[0]), vec![(0, 52)]);
    // one CDS warning of each kind, not one per cut
    let w = edit::delete(&mut wrap_record(), Range { start: 55, end: 3 }).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(w.iter().filter(|w| w.kind == Trimmed && w.feature == "wrapA").count(), 2, "gene and CDS: {w:?}");
}

#[test]
fn wrap_range_on_linear_is_refused_but_allowed_on_circular() {
    let mut rec = wrap_record();
    assert!(edit::replace(&mut rec, Range { start: 58, end: 2 }, b"CCCC").is_ok());
    assert_round_trips(&rec);
    assert_eq!(rec.seq.len(), 60);
    assert_eq!(rec.seq.get(0..4), Some(&b"CCCC"[..]));
    // the replaced bases were inside the CDS, so the new ones are too
    assert_eq!(spans(cds(&rec)), vec![(52, 60), (0, 10)]);
}

#[test]
fn reverse_complement_part_of_the_sequence() {
    let feats = vec![
        feature("misc_feature", "inside", vec![Span { partial_start: true, ..fwd(12, 15) }], LocationOp::Single),
        feature("CDS", "across", vec![fwd(15, 30)], LocationOp::Single),
        feature("gene", "around", vec![fwd(5, 40)], LocationOp::Single),
        feature("misc_feature", "outside", vec![fwd(40, 50)], LocationOp::Single),
    ];
    let mut rec = record(60, Topology::Linear, feats);
    let before = rec.seq.clone();
    let w = edit::reverse_complement(&mut rec, Some(Range { start: 10, end: 20 })).unwrap_or_else(|e| panic!("{e}"));
    assert_round_trips(&rec);
    // the bases: 10..20 reverse-complemented, the rest untouched
    let mut want = before.clone();
    let rc: Vec<u8> = before
        .get(10..20)
        .unwrap_or_default()
        .iter()
        .rev()
        .map(|b| match b {
            b'A' => b'T',
            b'C' => b'G',
            b'G' => b'C',
            _ => b'A',
        })
        .collect();
    let _ = want.splice(10..20, rc);
    assert_eq!(rec.seq, want);
    let by = |l: &str| rec.features.iter().find(|f| f.label() == l).unwrap_or_else(|| panic!("{l}"));
    // fully inside: moved and flipped, the `<` now on the other end
    let inside = &by("inside").location.spans[0];
    assert_eq!((inside.start, inside.end, inside.strand), (15, 18, Strand::Reverse));
    assert!(!inside.partial_start && inside.partial_end);
    // across the range edge: trimmed to the outside part
    assert_eq!(spans(by("across")), vec![(20, 30)]);
    // around the range: kept whole
    assert_eq!(spans(by("around")), vec![(5, 40)]);
    assert_eq!(spans(by("outside")), vec![(40, 50)]);
    let of = |l: &str| w.iter().filter(|w| w.feature == l).map(|w| w.kind).collect::<Vec<_>>();
    assert_eq!(of("inside"), vec![]);
    assert_eq!(of("across"), vec![Trimmed, FrameShift]);
    assert!(!of("around").is_empty(), "its bases changed");
    assert_eq!(of("outside"), vec![]);
}

#[test]
fn reverse_complement_across_the_origin_keeps_the_wrap_cds() {
    // the range is exactly the CDS: it flips in place
    let mut rec = wrap_record();
    let w = edit::reverse_complement(&mut rec, Some(Range { start: 50, end: 8 })).unwrap_or_else(|e| panic!("{e}"));
    assert_round_trips(&rec);
    let f = cds(&rec);
    assert_eq!(f.location.to_genbank(), "complement(join(51..60,1..8))");
    assert!(!w.iter().any(|w| w.feature == "wrapA"), "{w:?}");
    // the bases outside the range are untouched
    assert_eq!(rec.seq.get(8..50), WRAP_SEQ.get(8..50));
    // twice is the original
    ok(edit::reverse_complement(&mut rec, Some(Range { start: 50, end: 8 })), &rec);
    assert_eq!(rec, wrap_record());
}

#[test]
fn whole_range_reverse_complement_is_the_same_as_none() {
    let mut a = wrap_record();
    let mut b = wrap_record();
    let wa = edit::reverse_complement(&mut a, None).unwrap_or_else(|e| panic!("{e}"));
    let wb = edit::reverse_complement(&mut b, Some(Range { start: 0, end: 60 })).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(a, b);
    assert_eq!(wa, wb);
}

#[test]
fn set_origin_rotates_the_bases() {
    let mut rec = wrap_record();
    assert_eq!(edit::set_origin(&mut rec, 0).unwrap_or_else(|e| panic!("{e}")), vec![]);
    assert_eq!(edit::set_origin(&mut rec, 60).unwrap_or_else(|e| panic!("{e}")), vec![]);
    assert_eq!(rec, wrap_record());
    edit::set_origin(&mut rec, 7).unwrap_or_else(|e| panic!("{e}"));
    assert_round_trips(&rec);
    assert_eq!(rec.seq.get(..53), WRAP_SEQ.get(7..));
    assert_eq!(spans(cds(&rec)), vec![(43, 60), (0, 1)]);
}

#[test]
fn reverse_strand_feature_across_a_new_origin() {
    let mut rec = record(
        60,
        Topology::Circular,
        vec![feature("CDS", "c", vec![Span { partial_start: true, partial_end: true, ..sp(20, 40, Strand::Reverse) }], LocationOp::Single)],
    );
    edit::set_origin(&mut rec, 30).unwrap_or_else(|e| panic!("{e}"));
    assert_round_trips(&rec);
    let f = cds(&rec);
    // 5' to 3' on the reverse strand: the higher piece first
    assert_eq!(f.location.to_genbank(), "complement(join(<51..60,1..>10))");
    edit::set_origin(&mut rec, 30).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(cds(&rec).location.to_genbank(), "complement(<21..>40)");
}

#[test]
fn to_linear_keeps_the_join_and_says_so() {
    let mut rec = wrap_record();
    let w = edit::set_topology(&mut rec, Topology::Linear);
    assert_eq!(rec.topology, Topology::Linear);
    assert_eq!(cds(&rec).location.to_genbank(), "join(51..60,1..8)");
    assert_eq!(w.iter().filter(|w| w.kind == LocationNotUpdated).count(), 2, "gene and CDS: {w:?}");
    assert_eq!(edit::set_topology(&mut rec, Topology::Linear), vec![]);
    assert_eq!(edit::set_topology(&mut rec, Topology::Circular), vec![]);
    assert_eq!(rec, wrap_record());
}

#[test]
fn between_sites() {
    let site = |s: usize| Span { between: true, ..fwd(s, s) };
    let rec = || record(60, Topology::Linear, vec![feature("misc_feature", "site", vec![site(20)], LocationOp::Single)]);
    // before it: moves; after it: stays
    let mut r = rec();
    assert_eq!(ok(edit::insert(&mut r, 5, b"AA"), &r), vec![]);
    assert_eq!(r.features[0].location.spans[0].start, 22);
    let mut r = rec();
    assert_eq!(ok(edit::delete(&mut r, Range { start: 30, end: 40 }), &r), vec![]);
    assert_eq!(r.features[0].location.spans[0].start, 20);
    // an insertion right at the site splits its two bases: it stays put, with a warning
    let mut r = rec();
    assert_eq!(ok(edit::insert(&mut r, 20, b"AA"), &r), vec![LocationNotUpdated]);
    assert_eq!(r.features[0].location.spans[0].start, 20);
    // deleting the base on one side: kept where the bases now meet
    let mut r = rec();
    assert_eq!(ok(edit::delete(&mut r, Range { start: 20, end: 25 }), &r), vec![Trimmed]);
    assert_eq!(r.features[0].location.spans[0].start, 20);
    // deleting both sides: gone
    let mut r = rec();
    assert_eq!(ok(edit::delete(&mut r, Range { start: 19, end: 21 }), &r), vec![Removed]);
    assert!(r.features.is_empty());
    // flipped with the range around it
    let mut r = rec();
    assert_eq!(ok(edit::reverse_complement(&mut r, Some(Range { start: 10, end: 40 })), &r), vec![]);
    assert_eq!(r.features[0].location.spans[0].start, 30);
    // a new origin right at the site: no `n^1` in the model, so it's kept as text
    let mut r = rec();
    r.topology = Topology::Circular;
    let w = edit::set_origin(&mut r, 20).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(kinds(&w), vec![LocationNotUpdated]);
    assert_eq!(r.features[0].location.verbatim.as_deref(), Some("60^1"));
}

#[test]
fn order_pieces_are_not_merged_or_grown_at_their_edges() {
    let mut rec = record(60, Topology::Linear, vec![feature("misc_feature", "o", vec![fwd(0, 10), fwd(10, 20)], LocationOp::Order)]);
    assert_eq!(ok(edit::insert(&mut rec, 10, b"A"), &rec), vec![]);
    assert_eq!(spans(&rec.features[0]), vec![(0, 10), (11, 21)]);
}

// ----- fix round 1 (rulings R22, R23) -----

#[test]
fn whole_circle_feature_keeps_its_first_base_when_the_origin_moves() {
    let mut rec = record(
        60,
        Topology::Circular,
        vec![feature("source", "source", vec![fwd(0, 60)], LocationOp::Single), feature("CDS", "ring", vec![fwd(0, 60)], LocationOp::Single)],
    );
    rec.seq.splice(0..3, b"ATG".iter().copied());
    let original = rec.clone();
    let before = bases(&rec, &rec.features[1]);
    let w = edit::set_origin(&mut rec, 7).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(w, vec![]);
    assert_round_trips(&rec);
    assert_eq!(spans(&rec.features[0]), vec![(0, 60)], "a source covers the whole molecule and stays 1..len");
    let ring = &rec.features[1];
    assert_eq!(ring.location.to_genbank(), "join(54..60,1..53)");
    assert_eq!(bases(&rec, ring), before);
    assert_eq!(bases(&rec, ring).get(..3), Some(&b"ATG"[..]));
    // and back: the old base 1 is now at 54
    edit::set_origin(&mut rec, 53).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(rec, original);
}

#[test]
fn reverse_complement_over_some_pieces_of_a_join_keeps_them_and_says_so() {
    let mut rec = record(60, Topology::Linear, vec![feature("CDS", "exons", vec![fwd(0, 9), fwd(30, 39)], LocationOp::Join)]);
    let before = bases(&rec, &rec.features[0]);
    let w = edit::reverse_complement(&mut rec, Some(Range { start: 20, end: 50 })).unwrap_or_else(|e| panic!("{e}"));
    assert_round_trips(&rec);
    let f = cds(&rec);
    assert_eq!(f.location.to_genbank(), "join(1..9,complement(32..40))", "the exon inside the range is kept, flipped");
    assert_eq!(bases(&rec, f), before);
    assert_eq!(kinds(&w), vec![PartReversed]);
    assert!(w[0].message.contains("exons") && w[0].message.contains("reverse-complemented"), "{}", w[0].message);
}

#[test]
fn reverse_complement_across_the_origin_over_part_of_a_join() {
    // one piece inside the range (flipped, PartReversed), one across its edge (trimmed)
    let mut rec = record(60, Topology::Circular, vec![feature("CDS", "wrap", vec![fwd(52, 60), fwd(0, 15)], LocationOp::Join)]);
    let w = edit::reverse_complement(&mut rec, Some(Range { start: 50, end: 10 })).unwrap_or_else(|e| panic!("{e}"));
    assert_round_trips(&rec);
    let f = cds(&rec);
    assert_eq!(f.location.to_genbank(), "join(complement(1..8),11..15)");
    let k = kinds(&w);
    assert!(k.contains(&Trimmed) && k.contains(&PartReversed), "{k:?}");
}

#[test]
fn a_site_at_the_edge_of_a_reverse_complemented_range_is_reported() {
    let site = Span { between: true, ..fwd(20, 20) };
    let mut rec = record(60, Topology::Linear, vec![feature("misc_feature", "site", vec![site], LocationOp::Single)]);
    assert_eq!(ok(edit::reverse_complement(&mut rec, Some(Range { start: 20, end: 30 })), &rec), vec![Trimmed]);
    assert_eq!(rec.features[0].location.spans[0].start, 20);
}

// ----- random edits: never a panic, never a silent change -----

/// Small deterministic generator (no rand dependency in core)
struct Lcg(u64);

impl Lcg {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        self.0 >> 33
    }
    fn below(&mut self, n: usize) -> usize {
        if n == 0 { 0 } else { (self.next() % n as u64) as usize }
    }
}

fn comp(b: u8) -> u8 {
    let c = match b.to_ascii_uppercase() {
        b'A' => b'T',
        b'T' => b'A',
        b'C' => b'G',
        b'G' => b'C',
        b'R' => b'Y',
        b'Y' => b'R',
        b'K' => b'M',
        b'M' => b'K',
        b'B' => b'V',
        b'V' => b'B',
        b'D' => b'H',
        b'H' => b'D',
        _ => return b,
    };
    if b.is_ascii_lowercase() { c.to_ascii_lowercase() } else { c }
}

/// A feature's bases 5' to 3'
fn bases(rec: &Record, f: &Feature) -> Vec<u8> {
    let mut out = Vec::new();
    for s in &f.location.spans {
        let part = rec.seq.get(s.start..s.end).unwrap_or_else(|| panic!("{s:?} outside {} bp", rec.seq.len()));
        match s.strand {
            Strand::Forward => out.extend_from_slice(part),
            Strand::Reverse => out.extend(part.iter().rev().map(|b| comp(*b))),
        }
    }
    out
}

/// One step of a feature read 5' to 3': a base and the strand it's read on, or a site with the
/// bases on its 5' and 3' sides
#[derive(Debug, PartialEq)]
enum Unit {
    Base(u8),
    Site(u8, u8),
}

/// Everything about a feature an unwarned edit must keep: its bases and sites 5' to 3', the
/// strand each is read on, and the `<`/`>` marks on its 5' and 3' ends
#[derive(Debug, PartialEq)]
struct Signature {
    units: Vec<Unit>,
    strands: Vec<Strand>,
    partial_5: bool,
    partial_3: bool,
}

fn signature(rec: &Record, f: &Feature) -> Signature {
    let at = |i: usize| rec.seq.get(i).copied().unwrap_or_else(|| panic!("{i} outside {} bp", rec.seq.len()));
    let (mut units, mut strands) = (Vec::new(), Vec::new());
    for s in &f.location.spans {
        if s.between {
            let (l, r) = (at(s.start - 1), at(s.start));
            units.push(match s.strand {
                Strand::Forward => Unit::Site(l, r),
                Strand::Reverse => Unit::Site(comp(r), comp(l)),
            });
            strands.push(s.strand);
            continue;
        }
        let part = rec.seq.get(s.start..s.end).unwrap_or_else(|| panic!("{s:?} outside {} bp", rec.seq.len()));
        let read: Vec<u8> = match s.strand {
            Strand::Forward => part.to_vec(),
            Strand::Reverse => part.iter().rev().map(|b| comp(*b)).collect(),
        };
        strands.extend(std::iter::repeat_n(s.strand, read.len()));
        units.extend(read.into_iter().map(Unit::Base));
    }
    let five = |s: &Span| if s.strand == Strand::Forward { s.partial_start } else { s.partial_end };
    let three = |s: &Span| if s.strand == Strand::Forward { s.partial_end } else { s.partial_start };
    Signature { units, strands, partial_5: f.location.spans.first().is_some_and(five), partial_3: f.location.spans.last().is_some_and(three) }
}

fn random_record(g: &mut Lcg) -> Record {
    let len = g.below(40);
    let topology = if g.below(2) == 0 { Topology::Linear } else { Topology::Circular };
    let mut rec = record(len, topology, Vec::new());
    for b in rec.seq.iter_mut() {
        *b = b"ACGTACGTacgtNRYKMBDHVSW"[g.below(23)];
    }
    for i in 0..g.below(5) {
        if len < 2 {
            break;
        }
        let strand = if g.below(2) == 0 { Strand::Forward } else { Strand::Reverse };
        let mut spans = Vec::new();
        let pieces = 1 + g.below(3);
        for _ in 0..pieces {
            if g.below(6) == 0 {
                let s = 1 + g.below(len - 1);
                spans.push(Span { between: true, ..sp(s, s, strand) });
            } else {
                let s = g.below(len);
                let e = s + 1 + g.below(len - s);
                spans.push(Span { partial_start: g.below(5) == 0, partial_end: g.below(5) == 0, ..sp(s, e, strand) });
            }
        }
        if circular_wrap_wanted(g, topology, len) {
            let a = 1 + g.below(len - 1);
            let b = g.below(a);
            spans = vec![sp(a, len, Strand::Forward), sp(0, b.max(1).min(a), Strand::Forward)];
            if strand == Strand::Reverse {
                spans = spans.into_iter().rev().map(|s| Span { strand: Strand::Reverse, ..s }).collect();
            }
        }
        let op = match (spans.len(), g.below(2)) {
            (1, _) => LocationOp::Single,
            (_, 0) => LocationOp::Join,
            _ => LocationOp::Order,
        };
        let kind = if g.below(2) == 0 { "CDS" } else { "misc_feature" };
        let f = feature(kind, &format!("f{i}"), spans, op);
        // only locations the GenBank grammar can hold
        if Location::parse(&f.location.to_genbank(), len).ok().as_ref() == Some(&f.location) {
            rec.features.push(f);
        }
    }
    rec
}

fn circular_wrap_wanted(g: &mut Lcg, t: Topology, len: usize) -> bool {
    t == Topology::Circular && len >= 3 && g.below(3) == 0
}

#[test]
fn random_edits_never_panic_and_never_change_a_feature_silently() {
    let mut g = Lcg(0x5eed);
    for round in 0..20_000 {
        let mut rec = random_record(&mut g);
        let len = rec.seq.len();
        let before = rec.clone();
        let pos = |g: &mut Lcg| if g.below(10) == 0 { len + 1 + g.below(3) } else { g.below(len + 1) };
        let range = |g: &mut Lcg| Range { start: pos(g), end: pos(g) };
        let some_bases = |g: &mut Lcg| (0..g.below(5)).map(|_| b"ACGT"[g.below(4)]).collect::<Vec<u8>>();
        let op = g.below(7);
        let what;
        let result = match op {
            0 => {
                let (at, b) = (pos(&mut g), some_bases(&mut g));
                what = format!("insert({at}, {:?})", String::from_utf8_lossy(&b));
                edit::insert(&mut rec, at, &b)
            }
            1 => {
                let r = range(&mut g);
                what = format!("delete({r:?})");
                edit::delete(&mut rec, r)
            }
            2 => {
                let (r, b) = (range(&mut g), some_bases(&mut g));
                what = format!("replace({r:?}, {:?})", String::from_utf8_lossy(&b));
                edit::replace(&mut rec, r, &b)
            }
            3 => {
                what = "reverse_complement(None)".into();
                edit::reverse_complement(&mut rec, None)
            }
            4 | 5 => {
                let r = range(&mut g);
                what = format!("reverse_complement({r:?})");
                edit::reverse_complement(&mut rec, Some(r))
            }
            _ => {
                let at = pos(&mut g);
                what = format!("set_origin({at})");
                edit::set_origin(&mut rec, at)
            }
        };
        let ctx = || format!("round {round}: {what} on {before:?}\n -> {rec:?}");
        let Ok(warnings) = result else {
            assert_eq!(rec, before, "a refused edit changed the record: {}", ctx());
            continue;
        };
        assert_round_trips(&rec);
        for f in &rec.features {
            for s in &f.location.spans {
                assert!(s.start <= s.end && s.end <= rec.seq.len(), "{s:?}: {}", ctx());
            }
        }
        // a feature nobody was told about still holds exactly the same bases
        let warned = |l: &str| warnings.iter().any(|w| w.feature == l);
        for old in &before.features {
            let label = old.label();
            if warned(&label) {
                continue;
            }
            let new = rec.features.iter().find(|f| f.label() == label).unwrap_or_else(|| panic!("{label} vanished without a warning: {}", ctx()));
            let (was, now) = (signature(&before, old), signature(&rec, new));
            assert_eq!(now.units, was.units, "{label} changed bases silently: {}", ctx());
            assert_eq!((now.partial_5, now.partial_3), (was.partial_5, was.partial_3), "{label} changed its partial ends silently: {}", ctx());
            // a reverse complement may move a whole feature to the other strand, never part of one
            let flipped: Vec<Strand> = was.strands.iter().map(|s| if *s == Strand::Forward { Strand::Reverse } else { Strand::Forward }).collect();
            let may_flip = (3..=5).contains(&op);
            assert!(now.strands == was.strands || (may_flip && now.strands == flipped), "{label} changed strand silently: {}", ctx());
        }
    }
}
