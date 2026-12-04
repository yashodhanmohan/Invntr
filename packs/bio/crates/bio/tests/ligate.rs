//! Joining fragments back together: `join` on an arrangement someone chose, `ligate` searching for
//! every arrangement that fits, and `canonical` reducing the ones that describe one molecule.
//!
//! The law — cut a plasmid and join its fragments back into the original — needs corpus records, so
//! it lives in `crates/formats/tests/religate_law.rs` (bio may not depend on formats, Ruling R14).

use bench_bio::{
    Assembly, BioError, End, EndKind, Fragment, LigateParams, Placed, Source, Step, StepKind, assembly_record, canonical, carry_part_features, digest,
    index_of, join, ligate, revcomp,
};
use bench_core::edit::WarningKind;
use bench_core::{Feature, Header, Location, LocationOp, Qualifier, Record, Span, Strand, Topology};

fn five(bases: &[u8]) -> End {
    End { kind: EndKind::FivePrime, bases: bases.to_vec(), cut: true }
}

fn blunt() -> End {
    End::blunt()
}

/// A fragment built by hand, with a source that names no parent
fn made(footprint: &[u8], left: End, right: End) -> Fragment {
    let source = Source { record: "t".into(), fingerprint: String::new(), start: 0, len: footprint.len(), reversed: false, features: Vec::new() };
    Fragment { footprint: footprint.to_vec(), left, right, source }
}

/// A fragment whose footprint carries `left`'s bases at the front and `right`'s at the back, as a
/// real digest leaves it
fn sticky(left: &[u8], body: &[u8], right: &[u8]) -> Fragment {
    let footprint = [left, body, right].concat();
    made(&footprint, five(left), five(right))
}

fn feature(label: &str, spans: &[(usize, usize, Strand)]) -> Feature {
    Feature {
        kind: "misc_feature".into(),
        location: Location {
            spans: spans.iter().map(|&(start, end, strand)| Span { start, end, strand, partial_start: false, partial_end: false, between: false }).collect(),
            op: LocationOp::Single,
            verbatim: None,
        },
        qualifiers: vec![Qualifier { key: "label".into(), value: Some(label.into()) }],
    }
}

fn forward(n: usize) -> Vec<Placed> {
    (0..n).map(|fragment| Placed { fragment, reversed: false }).collect()
}

fn circles(outcome: &[Assembly]) -> Vec<&Assembly> {
    outcome.iter().filter(|a| a.circular).collect()
}

#[test]
fn join_loses_no_base() {
    // one EcoRI break in a linear record gives two fragments; closed into a circle they must be the
    // record again. The two outer ends were never cut, which `ends_fit` ignores.
    let seq = b"ACGTACGTGAATTCACGTACGTAC";
    let rec = Record { name: "t".into(), topology: Topology::Linear, seq: seq.to_vec(), features: Vec::new(), header: Header::default() };
    let eco = index_of("EcoRI").unwrap_or_else(|| panic!("no EcoRI"));
    let (fragments, _) = digest(&rec, &[eco]).unwrap_or_else(|e| panic!("digest: {e}"));
    assert_eq!(fragments.len(), 2);
    // the overhang is in both footprints, so they sum to four more than the record
    assert_eq!(fragments.iter().map(Fragment::len).sum::<usize>(), seq.len() + 4);
    let a = join(&fragments, &forward(2), true).unwrap_or_else(|e| panic!("join: {e}"));
    assert!(a.circular);
    assert_eq!(a.seq, seq.to_vec());
}

#[test]
fn join_refuses_ends_that_do_not_fit() {
    let a = sticky(b"AATT", b"CCCCC", b"GGCC");
    let b = sticky(b"AATT", b"GGGGG", b"AGCT");
    // the junction between part 0 and part 1: 5′-GGCC against 5′-AATT
    assert_eq!(join(&[a.clone(), b.clone()], &forward(2), false), Err(BioError::EndsDoNotFit { at: 0 }));
    // the same pair as a circle fits at that junction but not at the closing one, which is named by
    // the part it leaves
    let c = sticky(b"GGCC", b"GGGGG", b"AGCT");
    assert_eq!(join(&[a, c], &forward(2), true), Err(BioError::EndsDoNotFit { at: 1 }));
}

#[test]
fn canonical_reduces_rotations_and_direction() {
    let abc = forward(3);
    let rotated = vec![Placed { fragment: 1, reversed: false }, Placed { fragment: 2, reversed: false }, Placed { fragment: 0, reversed: false }];
    let flipped: Vec<Placed> = abc.iter().rev().map(|p| Placed { fragment: p.fragment, reversed: !p.reversed }).collect();
    let other = vec![Placed { fragment: 0, reversed: false }, Placed { fragment: 2, reversed: false }, Placed { fragment: 1, reversed: false }];
    assert_eq!(canonical(&abc, true), canonical(&rotated, true));
    assert_eq!(canonical(&abc, true), canonical(&flipped, true));
    assert_ne!(canonical(&abc, true), canonical(&other, true));
    // a linear arrangement has no rotations: only the two readings are one molecule
    assert_ne!(canonical(&abc, false), canonical(&rotated, false));
    assert_eq!(canonical(&abc, false), canonical(&flipped, false));
}

#[test]
fn ligate_keeps_two_choices_for_two_identical_fragments() {
    // a backbone and two inserts nobody can tell apart. The overhangs are neither palindromes nor
    // each other's reverse complements, so nothing else fits: exactly two circles, one per insert.
    let backbone = sticky(b"ACTG", b"AAAAA", b"GGAG");
    let insert = sticky(b"GGAG", b"CCCCC", b"ACTG");
    let fragments = [backbone, insert.clone(), insert];
    let p = LigateParams { want_circular: Some(true), ..LigateParams::default() };
    let out = ligate(&fragments, &p).unwrap_or_else(|e| panic!("ligate: {e}"));
    assert!(!out.more);
    assert_eq!(out.assemblies.len(), 2, "{:?}", out.assemblies.iter().map(|a| a.parts.clone()).collect::<Vec<_>>());
    let first = out.assemblies.first().unwrap_or_else(|| panic!("no first"));
    let second = out.assemblies.get(1).unwrap_or_else(|| panic!("no second"));
    // the same product sequence, two different choices
    assert_eq!(first.seq, second.seq);
    assert_eq!(first.seq, b"ACTGAAAAAGGAGCCCCC".to_vec());
    assert_ne!(first.parts, second.parts);
}

#[test]
fn eight_identical_ends_cap_without_an_error() {
    // eight fragments that all fit each other in both directions: more ways than anyone can use,
    // and the cap must end the search instead of the search ending the process
    let fragments: Vec<Fragment> = (0..8u8).map(|k| sticky(b"AATT", &[b'A' + k, b'C', b'G'], b"AATT")).collect();
    let p = LigateParams::default();
    let out = ligate(&fragments, &p).unwrap_or_else(|e| panic!("ligate: {e}"));
    assert_eq!(out.assemblies.len(), p.max_assemblies);
    assert!(out.more);
    assert_eq!(out.reason, None);
}

#[test]
fn over_the_input_cap_is_an_error() {
    let fragments: Vec<Fragment> = (0..21).map(|_| sticky(b"AATT", b"CCC", b"AATT")).collect();
    assert_eq!(ligate(&fragments, &LigateParams::default()), Err(BioError::TooManyFragmentsToLigate { max: 20 }));
}

#[test]
fn self_circularisation_is_an_assembly() {
    let one = sticky(b"AATT", b"GGGCCC", b"AATT");
    let out = ligate(&[one], &LigateParams { want_circular: Some(true), ..LigateParams::default() }).unwrap_or_else(|e| panic!("ligate: {e}"));
    let found = circles(&out.assemblies);
    assert_eq!(found.len(), 1);
    let only = found.first().unwrap_or_else(|| panic!("no circle"));
    assert_eq!(only.parts, forward(1));
    // the overhang is held once in the circle, not twice
    assert_eq!(only.seq, b"AATTGGGCCC".to_vec());
}

#[test]
fn a_blunt_end_never_joins_a_sticky_one() {
    let bluntish = made(b"GGGGGGGGCC", blunt(), five(b"GGCC"));
    let sticky_one = sticky(b"AATT", b"TTTTT", b"AGCT");
    let out = ligate(&[bluntish, sticky_one], &LigateParams { want_circular: Some(true), ..LigateParams::default() }).unwrap_or_else(|e| panic!("ligate: {e}"));
    assert!(out.assemblies.is_empty());
    let reason = out.reason.unwrap_or_else(|| panic!("no reason"));
    assert!(reason.contains("fragment 1") && reason.contains("blunt"), "{reason}");
}

#[test]
fn carry_features_trims_the_dropped_overhang_bases() {
    let mut part = sticky(b"AATT", b"GGGG", b"CCCC");
    part.source.features = vec![feature("x", &[(0, 6, Strand::Forward)])];
    // the first four bases are the overhang the upstream fragment already holds
    let (features, warnings) = carry_part_features(&part, 4, 0, 100);
    let span = features.first().and_then(|f| f.location.spans.first()).copied().unwrap_or_else(|| panic!("no span"));
    assert_eq!((span.start, span.end), (100, 102));
    assert!(span.partial_start, "the cut end is marked");
    assert_eq!(warnings.iter().map(|w| w.kind).collect::<Vec<_>>(), vec![WarningKind::Trimmed]);
    // a part used the other way round carries its features flipped
    let flipped = part.flipped();
    assert_eq!(flipped.footprint, revcomp(&part.footprint));
    let (features, _) = carry_part_features(&flipped, 0, 0, 0);
    let span = features.first().and_then(|f| f.location.spans.first()).copied().unwrap_or_else(|| panic!("no span"));
    assert_eq!((span.start, span.end, span.strand), (6, 12, Strand::Reverse));
}

#[test]
fn join_never_merges_a_feature_across_a_join() {
    // two halves of one gene meet at the junction. They stay two features: a `join()` location
    // would be a claim the code cannot back (§3.5), and the `<` mark says where the half starts.
    let mut left = made(b"AAAAAATT", blunt(), five(b"AATT"));
    left.source.features = vec![feature("gene", &[(0, 8, Strand::Forward)])];
    let mut right = made(b"AATTCCCC", five(b"AATT"), blunt());
    right.source.features = vec![feature("gene", &[(0, 8, Strand::Forward)])];
    let a = join(&[left, right], &forward(2), false).unwrap_or_else(|e| panic!("join: {e}"));
    assert_eq!(a.seq, b"AAAAAATTCCCC".to_vec());
    let spans: Vec<(usize, usize, bool)> = a.features.iter().flat_map(|f| f.location.spans.iter().map(|sp| (sp.start, sp.end, sp.partial_start))).collect();
    assert_eq!(spans, vec![(0, 8, false), (8, 12, true)]);
    assert!(a.features.iter().all(|f| f.location.op == LocationOp::Single), "{:?}", a.features);
    // the join took nothing away: the bases it dropped from the second half are in the first
    assert_eq!(a.warnings, Vec::new());
}

#[test]
fn join_refuses_an_empty_arrangement() {
    let one = sticky(b"AATT", b"GGG", b"AATT");
    assert_eq!(join(&[one], &[], true), Err(BioError::NothingToJoin));
}

#[test]
fn a_one_part_circle_keeps_its_features_either_way_round() {
    // a 40 bp plasmid with one EcoRI site and a feature over the whole molecule. The fragment holds
    // the overhang twice and only one copy is spare: the leading one used forwards, the trailing one
    // once the part is flipped. Trimming the wrong one takes 4 bp of the feature with it.
    let seq = b"GAATTCACGTACGTACGTACGTACGTACGTACGTACGTAC";
    let whole = feature("all of it", &[(0, 40, Strand::Forward)]);
    let rec = Record { name: "p".into(), topology: Topology::Circular, seq: seq.to_vec(), features: vec![whole], header: Header::default() };
    let eco = index_of("EcoRI").unwrap_or_else(|| panic!("no EcoRI"));
    let (fragments, _) = digest(&rec, &[eco]).unwrap_or_else(|e| panic!("digest: {e}"));
    assert_eq!(fragments.len(), 1);
    let bases = |a: &Assembly| a.features.iter().flat_map(|f| f.location.spans.iter().map(|sp| sp.end - sp.start)).sum::<usize>();
    let ahead = join(&fragments, &forward(1), true).unwrap_or_else(|e| panic!("join: {e}"));
    let behind = join(&fragments, &[Placed { fragment: 0, reversed: true }], true).unwrap_or_else(|e| panic!("join: {e}"));
    assert_eq!((ahead.seq.len(), bases(&ahead)), (40, 40));
    assert_eq!((behind.seq.len(), bases(&behind)), (40, 40));
    // the same molecule read on the other strand
    assert_eq!(behind.seq, revcomp(&ahead.seq));
    assert_eq!((ahead.warnings, behind.warnings), (Vec::new(), Vec::new()));
}

#[test]
fn a_junction_warns_only_when_the_other_side_does_not_hold_the_feature() {
    // the insert's feature runs into the overhang the join drops from its front
    let mut insert = sticky(b"AATT", b"CCCCC", b"GGGG");
    insert.source.features = vec![feature("tag", &[(0, 6, Strand::Forward)])];
    let mut vector = sticky(b"GGGG", b"TTTTT", b"AATT");
    // the vector's own copy of those bases carries nothing: the insert's four bases are gone
    let cut = join(&[vector.clone(), insert.clone()], &forward(2), false).unwrap_or_else(|e| panic!("join: {e}"));
    let told: Vec<(&str, WarningKind)> = cut.warnings.iter().map(|w| (w.feature.as_str(), w.kind)).collect();
    assert_eq!(told, vec![("tag", WarningKind::Trimmed)]);
    // the same junction, with the vector annotating the same bases: nothing is lost, nobody is told
    vector.source.features = vec![feature("tag", &[(9, 13, Strand::Forward)])];
    let held = join(&[vector, insert], &forward(2), false).unwrap_or_else(|e| panic!("join: {e}"));
    assert_eq!(held.warnings, Vec::new());
}

#[test]
fn a_rejoin_reports_the_digests_trims_and_not_its_own() {
    // `ligate.rs` and `assembly.rs` state the trim rule differently because they describe two
    // different events. Here a feature straddles one of two EcoRI sites in a circle: the digest
    // cuts it in two, and the rejoin puts exactly those bases back, so the join took nothing away
    // and says nothing — while the digest's own trim is still reported, from the partial marks
    // `carry_features` left at the fragments' ends. Each side errs toward over-reporting.
    let seq = b"ACGTACGTGAATTCACGTTTTTACGTGAATTCACGTACGT";
    let straddle = feature("over the site", &[(4, 20, Strand::Forward)]);
    let rec = Record { name: "ring".into(), topology: Topology::Circular, seq: seq.to_vec(), features: vec![straddle], header: Header::default() };
    let eco = index_of("EcoRI").unwrap_or_else(|| panic!("no EcoRI"));
    let (fragments, _) = digest(&rec, &[eco]).unwrap_or_else(|e| panic!("digest: {e}"));
    assert_eq!(fragments.len(), 2, "two sites, two fragments");
    let a = join(&fragments, &forward(2), true).unwrap_or_else(|e| panic!("join: {e}"));
    assert_eq!(a.seq.len(), seq.len(), "the rejoin is the circle again");
    assert_eq!(a.warnings, Vec::new(), "the part across each junction holds the same bases, so the join lost nothing");

    let how = Step { kind: StepKind::Ligate, keys: Vec::new(), refs: Vec::new() };
    let (_, warnings) = assembly_record(&a, &fragments, "rejoined", &how).unwrap_or_else(|e| panic!("assembly_record: {e}"));
    assert!(!warnings.is_empty(), "the digest's trim is still reported");
    for w in &warnings {
        assert_eq!((w.feature.as_str(), w.kind), ("over the site", WarningKind::Trimmed), "{w:?}");
        assert!(w.message.contains("fragment it came from"), "a digest trim names the fragment, not the junction: {w:?}");
    }
}
