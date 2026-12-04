//! Fragments, their cut ends and `digest` on literal sequences. Anything that needs a corpus
//! record or the Biopython answers is in `crates/formats/tests/digest_oracle.rs` (bio may not
//! depend on formats).

use bench_bio::{BioError, End, EndKind, Fragment, MAX_FRAGMENTS, MAX_NOTICES, Source, digest, ends_fit, fragment_of_record, index_of, revcomp};
use bench_core::{Feature, Header, Location, LocationOp, Qualifier, Record, Span, Strand, Topology};

fn index(name: &str) -> usize {
    index_of(name).unwrap_or_else(|| panic!("no enzyme {name}"))
}

fn rec(seq: &[u8], topology: Topology) -> Record {
    Record { name: "t".into(), topology, seq: seq.to_vec(), features: Vec::new(), header: Header::default() }
}

fn with_features(seq: &[u8], topology: Topology, features: Vec<Feature>) -> Record {
    Record { features, ..rec(seq, topology) }
}

fn feature(label: &str, spans: &[(usize, usize, Strand)], op: LocationOp) -> Feature {
    Feature {
        kind: "misc_feature".into(),
        location: Location {
            spans: spans.iter().map(|&(start, end, strand)| Span { start, end, strand, partial_start: false, partial_end: false, between: false }).collect(),
            op,
            verbatim: None,
        },
        qualifiers: vec![Qualifier { key: "label".into(), value: Some(label.into()) }],
    }
}

fn five(bases: &[u8]) -> End {
    End { kind: EndKind::FivePrime, bases: bases.to_vec(), cut: true }
}

fn three(bases: &[u8]) -> End {
    End { kind: EndKind::ThreePrime, bases: bases.to_vec(), cut: true }
}

/// A fragment built by hand, with a source that names no parent
fn made(footprint: &[u8], left: End, right: End) -> Fragment {
    let source = Source { record: "t".into(), fingerprint: String::new(), start: 0, len: footprint.len(), reversed: false, features: Vec::new() };
    Fragment { footprint: footprint.to_vec(), left, right, source }
}

fn tops(fragments: &[Fragment]) -> Vec<usize> {
    fragments.iter().map(|f| f.top_strand().len()).collect()
}

#[test]
fn top_strand_drops_the_bases_the_bottom_strand_owns() {
    // EcoRI on AAAGAATTCAAA: the left piece covers AAAGAATT, of which AATT is single-stranded
    let f = made(b"AAAGAATT", End::record_end(), five(b"AATT"));
    assert_eq!(f.top_strand(), b"AAAG");
    assert_eq!(f.bottom_strand(), b"AATTCTTT");
    assert_eq!(f.bottom_strand(), revcomp(b"AAAGAATT"));
    assert_eq!(f.len(), 8);
    assert!(!f.is_empty());
    // the right piece: the same four bases, now single-stranded on its left
    let g = made(b"AATTCAAA", five(b"AATT"), End::record_end());
    assert_eq!(g.top_strand(), b"AATTCAAA");
    assert_eq!(g.bottom_strand(), revcomp(b"CAAA"));
    // the two top strands are the 12 bases we started with
    assert_eq!(f.top_strand().len() + g.top_strand().len(), 12);
}

#[test]
fn top_strand_drops_a_three_prime_overhang_on_the_left() {
    // KpnI on GGGTACCTTT: the right piece covers GTACCTTT with GTAC single-stranded on the top
    let f = made(b"GTACCTTT", three(b"GTAC"), End::record_end());
    assert_eq!(f.top_strand(), b"CTTT");
    assert_eq!(f.bottom_strand(), revcomp(b"GTACCTTT"));
}

#[test]
fn ends_fit_is_equality_on_top_strand_bases() {
    assert!(ends_fit(&five(b"GGAG"), &five(b"GGAG")));
    assert!(!ends_fit(&five(b"GGAG"), &five(b"CTCC")));
    assert!(!ends_fit(&five(b"GGAG"), &three(b"GGAG")));
    assert!(ends_fit(&End::blunt(), &End::blunt()));
    assert!(!ends_fit(&End::blunt(), &five(b"GGAG")));
    // an end nobody cut still ligates like any other blunt end
    assert!(ends_fit(&End::record_end(), &End::blunt()));
}

#[test]
fn spoken_reads_the_protruding_strand() {
    // a 5' overhang protrudes on the top strand of a left end and on the bottom strand of a right one
    assert_eq!(five(b"GGAG").spoken(true), "5′-GGAG");
    assert_eq!(five(b"GGAG").spoken(false), "5′-CTCC");
    // Ruling S3-R2: GGTT is not its own reverse complement, so a swapped convention shows here
    assert_eq!(three(b"GGTT").spoken(true), "3′-AACC");
    assert_eq!(three(b"GGTT").spoken(false), "3′-GGTT");
}

#[test]
fn flipping_twice_is_the_original() {
    let f = made(b"AATTCGGGCCCAGCT", five(b"AATT"), three(b"AGCT"));
    let once = f.flipped();
    assert_eq!(once.footprint, revcomp(b"AATTCGGGCCCAGCT"));
    assert_eq!(once.left, three(&revcomp(b"AGCT")));
    assert_eq!(once.right, five(&revcomp(b"AATT")));
    assert!(once.source.reversed);
    assert_eq!(once.flipped(), f);
}

#[test]
fn a_circle_is_not_a_fragment() {
    let got = fragment_of_record(&rec(b"ACGTACGTAC", Topology::Circular));
    assert!(matches!(got, Err(BioError::CircularHasNoEnds)), "{got:?}");
    let line = fragment_of_record(&rec(b"ACGTACGTAC", Topology::Linear)).unwrap();
    assert_eq!(line.footprint, b"ACGTACGTAC");
    assert_eq!((line.left.kind, line.right.kind), (EndKind::Blunt, EndKind::Blunt));
    assert!(!line.left.cut && !line.right.cut, "a record's own ends were not cut");
    assert_eq!((line.source.start, line.source.len, line.source.reversed), (0, 10, false));
}

/// Review Focus 1: a Type IIS overhang is not its own reverse complement, so a convention that
/// reads one end on the wrong strand shows up here (and never on EcoRI or HindIII).
#[test]
fn type_two_s_overhangs_are_not_palindromes() {
    // BsaI GGTCTC(1/5): the cuts are 7 and 11 bases after the start of the site, so the overhang
    // is the four bases one base past it. GGTT, not a palindrome.
    let seq = b"ACCAAGGCAAGGTCTCTGGTTTCGACCAAGGCAA";
    let fragments = digest(&rec(seq, Topology::Linear), &[index("BsaI")]).unwrap().0;
    assert_eq!(fragments.len(), 2);
    let (left, right) = (&fragments[0], &fragments[1]);
    assert_eq!(left.right, five(b"GGTT"));
    // the two ends at one break are equal, not reverse complements of each other
    assert_eq!(right.left, left.right);
    assert_ne!(left.right.bases, revcomp(&left.right.bases));
    assert_eq!(tops(&fragments), vec![17, seq.len() - 17]);
}

#[test]
fn an_empty_enzyme_list_leaves_one_fragment() {
    let (fragments, notices) = digest(&rec(b"ACGTACGTACGT", Topology::Linear), &[]).unwrap();
    assert_eq!(fragments.len(), 1);
    assert_eq!(fragments[0].footprint, b"ACGTACGTACGT");
    assert!(notices.is_empty(), "{notices:?}");
}

#[test]
fn an_enzyme_that_does_not_cut_a_line_leaves_one_fragment() {
    let (fragments, notices) = digest(&rec(b"ACGTACGTACGT", Topology::Linear), &[index("EcoRI")]).unwrap();
    assert_eq!(tops(&fragments), vec![12]);
    assert!(notices.is_empty(), "{notices:?}");
}

#[test]
fn a_circle_with_no_site_cannot_be_cut() {
    let got = digest(&rec(b"ACGTACGTACGT", Topology::Circular), &[index("EcoRI")]);
    match got {
        Err(BioError::NoSite { enzymes }) => assert_eq!(enzymes, "EcoRI"),
        other => panic!("{other:?}"),
    }
}

#[test]
fn tiny_and_odd_records_do_not_panic() {
    for topology in [Topology::Linear, Topology::Circular] {
        for seq in [b"".as_slice(), b"A".as_slice(), b"NNNNNNNNNNNN".as_slice(), b"GAATTCNNNNNNGAATTC".as_slice()] {
            let got = digest(&rec(seq, topology), &[index("EcoRI"), index("BsaI")]);
            // either an answer or an error, never a panic
            if let Ok((fragments, _)) = got {
                assert!(fragments.iter().all(|f| f.top_strand().len() <= f.len()));
            }
        }
    }
    // an empty record: a line is one empty fragment, a circle has nothing to cut
    let (fragments, notices) = digest(&rec(b"", Topology::Linear), &[index("EcoRI")]).unwrap();
    assert_eq!(fragments.len(), 1);
    assert!(fragments[0].is_empty() && notices.is_empty(), "{notices:?}");
    assert!(matches!(digest(&rec(b"", Topology::Circular), &[index("EcoRI")]), Err(BioError::NoSite { .. })));
    // one base, cut by nothing
    let (one, _) = digest(&rec(b"A", Topology::Linear), &[index("EcoRI")]).unwrap();
    assert_eq!(tops(&one), vec![1]);
}

#[test]
fn lower_case_cuts_in_the_same_places() {
    let seq = b"ACCAAGGCAAGAATTCGGCAAGGTTAAGCTTGGCCAA";
    let which = [index("EcoRI"), index("HindIII")];
    let upper = digest(&rec(seq, Topology::Linear), &which).unwrap().0;
    let lower = digest(&rec(&seq.to_ascii_lowercase(), Topology::Linear), &which).unwrap().0;
    assert_eq!(tops(&upper), tops(&lower));
    assert_eq!(upper.len(), 3);
    // the ends keep the record's case, so they are compared without it
    assert_eq!(lower[0].right.bases, b"aatt".to_vec());
    assert!(ends_fit(&lower[0].right, &upper[0].right));
}

#[test]
fn an_enzyme_listed_twice_is_one_enzyme() {
    let seq = b"ACCAAGGCAAGAATTCGGCAAGGTT";
    let once = digest(&rec(seq, Topology::Linear), &[index("EcoRI")]).unwrap();
    let twice = digest(&rec(seq, Topology::Linear), &[index("EcoRI"), index("EcoRI")]).unwrap();
    assert_eq!(tops(&once.0), tops(&twice.0));
    assert_eq!(once.1, twice.1);
    assert!(twice.1.is_empty(), "{:?}", twice.1);
}

/// Review Focus 2: the sign of the overhang comes from the unreduced cut pair, so a site that
/// straddles the origin keeps its kind and its length.
#[test]
fn a_site_across_the_origin_keeps_its_overhang_kind() {
    // G at the last base, AATTC at the first five: one EcoRI site across the origin
    let seq = b"AATTCTTGGCCAACCTTGGAACCTTGGCCAACCTTGGAACCTTGGCCAACCTTGGAACCG";
    let n = seq.len();
    let (fragments, notices) = digest(&rec(seq, Topology::Circular), &[index("EcoRI")]).unwrap();
    assert!(notices.is_empty(), "{notices:?}");
    assert_eq!(fragments.len(), 1);
    let f = &fragments[0];
    assert_eq!(f.left, five(b"AATT"));
    assert_eq!(f.right, five(b"AATT"));
    assert_eq!(f.top_strand().len(), n);
    assert_eq!(f.len(), n + 4);
    // the footprint runs past the end of the record and comes back round
    assert_eq!(f.source.start + f.source.len, n + 4);
}

#[test]
fn breaks_too_close_drop_the_later_one() {
    // BsaI cuts 7 bases after its site (here at 13..19, so at 20/24) and EcoRI in the middle of
    // its own site (at 20..26, so at 21/25): the two overhangs overlap, so only one break happens
    let seq = b"ACACACACACACAGGTCTCAGAATTCTTGGCCAATTGG";
    let (fragments, notices) = digest(&rec(seq, Topology::Linear), &[index("EcoRI"), index("BsaI")]).unwrap();
    assert_eq!(fragments.len(), 2);
    assert_eq!(notices.len(), 1, "{notices:?}");
    assert!(notices[0].contains("EcoRI") && notices[0].contains("BsaI"), "{notices:?}");
    // the kept break is BsaI's, 20 bases in
    assert_eq!(tops(&fragments), vec![20, seq.len() - 20]);
}

#[test]
fn more_fragments_than_the_cap_is_an_error() {
    let seq: Vec<u8> = b"GAATTC".repeat(MAX_FRAGMENTS + 1);
    let got = digest(&rec(&seq, Topology::Linear), &[index("EcoRI")]);
    match got {
        Err(BioError::TooManyFragments { max }) => assert_eq!(max, MAX_FRAGMENTS),
        other => panic!("{:?}", other.map(|(f, _)| f.len())),
    }
}

#[test]
fn features_inside_a_fragment_are_shifted_and_features_across_an_end_are_trimmed() {
    //                    0         1         2         3
    //                    0123456789012345678901234567890123456
    let seq: &[u8] = b"ACCAAGGCAAGAATTCGGCAAGGTTAAGCTTGGCCAA";
    let inside = feature("inside", &[(18, 24, Strand::Forward)], LocationOp::Single);
    let across = feature("across", &[(8, 20, Strand::Reverse)], LocationOp::Single);
    let outside = feature("outside", &[(0, 6, Strand::Forward)], LocationOp::Single);
    let record = with_features(seq, Topology::Linear, vec![inside, across, outside]);
    // EcoRI cuts at 11/15, HindIII at 26/30: the middle fragment covers 11..30
    let fragments = digest(&record, &[index("EcoRI"), index("HindIII")]).unwrap().0;
    assert_eq!(fragments.len(), 3);
    let middle = &fragments[1];
    assert_eq!(middle.source.start, 11);
    assert_eq!(middle.source.len, 19);
    let labels: Vec<String> = middle.source.features.iter().map(Feature::label).collect();
    assert_eq!(labels, ["inside", "across"]);
    let span = |label: &str| {
        let f = middle.source.features.iter().find(|f| f.label() == label).unwrap_or_else(|| panic!("no {label}"));
        let sp = f.location.spans[0];
        (sp.start, sp.end, sp.strand, sp.partial_start, sp.partial_end)
    };
    assert_eq!(span("inside"), (7, 13, Strand::Forward, false, false));
    // 8..20 keeps 11..20, which is 0..9 of the fragment, and is marked partial where it was cut
    assert_eq!(span("across"), (0, 9, Strand::Reverse, true, false));
}

/// A fragment that runs across the origin carries a feature that runs across it too, as one
/// stretch: the same shape `pcr_record` gives for a wrapping product.
#[test]
fn a_feature_across_the_origin_comes_out_in_one_span() {
    // 60 bp circle, EcoRI sites at 10 and 35
    let seq = b"ACCAAGGCAAGAATTCTTGGCCAACCTTGGTTCCAGAATTCTTGGCCAACCTTGGAACCA";
    let across = feature("across", &[(55, 60, Strand::Forward), (0, 5, Strand::Forward)], LocationOp::Join);
    let record = with_features(seq, Topology::Circular, vec![across]);
    let fragments = digest(&record, &[index("EcoRI")]).unwrap().0;
    assert_eq!(fragments.len(), 2);
    // the second fragment runs from the second break round the origin to the first
    let f = &fragments[1];
    assert_eq!((f.source.start, f.source.len), (36, 39));
    assert_eq!(f.top_strand().len(), 35);
    let feature = f.source.features.iter().find(|f| f.label() == "across").unwrap();
    assert_eq!(feature.location.spans.len(), 1, "{:?}", feature.location);
    assert_eq!(feature.location.op, LocationOp::Single);
    let sp = feature.location.spans[0];
    // 55..60 and 0..5 are next to each other in the fragment: 19..29
    assert_eq!((sp.start, sp.end, sp.partial_start, sp.partial_end), (19, 29, false, false));
    // the two top strands are still the whole circle
    assert_eq!(tops(&fragments).iter().sum::<usize>(), 60);
}

#[test]
fn a_blunt_cutter_gives_blunt_ends() {
    // SmaI CCC^GGG
    let seq = b"ACCAAGGCAACCCGGGTTGGCCAA";
    let fragments = digest(&rec(seq, Topology::Linear), &[index("SmaI")]).unwrap().0;
    assert_eq!(tops(&fragments), vec![13, 11]);
    assert_eq!(fragments[0].right, End::blunt());
    assert_eq!(fragments[1].left, End::blunt());
    assert_eq!(fragments[0].len(), 13);
    assert!(ends_fit(&fragments[0].right, &fragments[1].left));
}

#[test]
fn a_three_prime_cutter_gives_three_prime_ends() {
    // KpnI G_GTAC^C: the bottom strand is cut first, so the top strand protrudes
    let seq = b"ACCAAGGCAAGGTACCTTGGCCAA";
    let fragments = digest(&rec(seq, Topology::Linear), &[index("KpnI")]).unwrap().0;
    assert_eq!(fragments.len(), 2);
    assert_eq!(fragments[0].right, three(b"GTAC"));
    assert_eq!(fragments[1].left, three(b"GTAC"));
    // the top strands still add up to the record
    assert_eq!(tops(&fragments).iter().sum::<usize>(), seq.len());
}

/// A feature that wraps the whole molecule is cut by the digest into two pieces of one `join()`,
/// and they must come out in biological order: the window of a fragment that runs across the
/// origin holds the higher parent coordinates first, so the window's own order is not it.
#[test]
fn a_feature_that_wraps_the_molecule_keeps_its_pieces_in_biological_order() {
    let seq = b"ACCAAGGCAAGAATTCTTGGCCAACCTTGGTTCCAGAATTCTTGGCCAACCTTGGAACCA";
    let spans = |f: &Feature| f.location.spans.iter().map(|sp| (sp.start, sp.end, sp.strand, sp.partial_start, sp.partial_end)).collect::<Vec<_>>();
    for strand in [Strand::Forward, Strand::Reverse] {
        let wraps = feature("wraps", &[(5, 55, strand)], LocationOp::Single);
        let record = with_features(seq, Topology::Circular, vec![wraps]);
        let fragments = digest(&record, &[index("EcoRI")]).unwrap().0;
        // 11..40 holds one piece of it, cut at both of its own ends
        let first = &fragments[0].source.features[0];
        assert_eq!(spans(first), [(0, 29, strand, true, true)]);
        // 36..75 holds the two ends of the feature, as a join across the fragment
        let second = &fragments[1].source.features[0];
        assert_eq!(second.location.op, LocationOp::Join);
        let (right, left) = ((29, 39, strand, false, true), (0, 19, strand, true, false));
        let want = if strand == Strand::Forward { [right, left] } else { [left, right] };
        assert_eq!(spans(second), want);
    }
}

#[test]
fn a_cut_that_falls_off_the_end_of_a_line_is_named_in_a_notice() {
    // BsaI's site is at 10 of 19 bases, so its bottom-strand cut would be at 21: off the end
    let (fragments, notices) = digest(&rec(b"ACCAAGGCAAGGTCTCTGG", Topology::Linear), &[index("BsaI")]).unwrap();
    assert_eq!(tops(&fragments), vec![19]);
    assert_eq!(notices.len(), 1, "{notices:?}");
    assert!(notices[0].contains("BsaI") && notices[0].contains("11"), "{notices:?}");
}

#[test]
fn two_enzymes_that_disagree_about_the_bottom_cut_are_settled_by_name() {
    // BsaI at 10 cuts 17/21; a SapI site on the other strand at 21 cuts 17/20. The same top cut
    // with another bottom cut cannot happen on one molecule, and BsaI sorts first.
    let seq = b"ACCAAGGCAAGGTCTCTTGCCGAAGAGCTTGGCCAATTGG";
    let which = [index("SapI"), index("BsaI")];
    let (fragments, notices) = digest(&rec(seq, Topology::Linear), &which).unwrap();
    assert_eq!(notices.len(), 1, "{notices:?}");
    assert!(notices[0].contains("BsaI") && notices[0].contains("SapI"), "{notices:?}");
    assert_eq!(tops(&fragments), vec![17, 23]);
    // the kept break is BsaI's, a four-base overhang, whatever order the enzymes were listed in
    assert_eq!(fragments[0].right, five(b"TGCC"));
    let other_order = digest(&rec(seq, Topology::Linear), &[which[1], which[0]]).unwrap();
    assert_eq!(tops(&other_order.0), tops(&fragments));
    assert_eq!(other_order.1, notices);
}

#[test]
fn flipping_a_fragment_turns_its_features_round() {
    let seq: &[u8] = b"ACCAAGGCAAGAATTCGGCAAGGTTAAGCTTGGCCAA";
    let across = feature("across", &[(8, 20, Strand::Reverse)], LocationOp::Single);
    let record = with_features(seq, Topology::Linear, vec![across]);
    let fragments = digest(&record, &[index("EcoRI"), index("HindIII")]).unwrap().0;
    let middle = &fragments[1];
    let before = middle.source.features[0].location.spans[0];
    assert_eq!((before.start, before.end, before.strand, before.partial_start), (0, 9, Strand::Reverse, true));
    let flipped = middle.flipped();
    let after = flipped.source.features[0].location.spans[0];
    // 0..9 of 19 bases, turned round, is 10..19 on the other strand, and the `<` becomes a `>`
    assert_eq!((after.start, after.end, after.strand), (10, 19, Strand::Forward));
    assert_eq!((after.partial_start, after.partial_end), (false, true));
    assert_eq!(flipped.flipped(), *middle);
}

#[test]
fn an_enzyme_is_found_whatever_the_case_of_its_name() {
    assert_eq!(index_of("ecori"), index_of("EcoRI"));
    assert_eq!(index_of("BSMBI"), index_of("BsmBI"));
    assert!(index_of("NotAnEnzyme").is_none());
}

#[test]
fn the_outer_ends_of_a_linear_digest_are_marked_as_uncut() {
    // EcoRI at 10 and HindIII at 25: three fragments, four ends an enzyme made, two it did not
    let seq = b"ACCAAGGCAAGAATTCGGCAAGGTTAAGCTTGGCCAA";
    let fragments = digest(&rec(seq, Topology::Linear), &[index("EcoRI"), index("HindIII")]).unwrap().0;
    assert_eq!(fragments.len(), 3);
    let cut: Vec<(bool, bool)> = fragments.iter().map(|f| (f.left.cut, f.right.cut)).collect();
    assert_eq!(cut, [(false, true), (true, true), (true, false)]);
    // a circle has no uncut end: every one of its fragments was made by an enzyme
    let circle = b"ACCAAGGCAAGAATTCTTGGCCAACCTTGGTTCCAGAATTCTTGGCCAACCTTGGAACCA";
    let round = digest(&rec(circle, Topology::Circular), &[index("EcoRI")]).unwrap().0;
    assert!(round.iter().all(|f| f.left.cut && f.right.cut), "{round:#?}");
}

#[test]
fn the_notices_are_capped() {
    // each copy of this 38-base unit has a BsaI and an EcoRI break that overlap, so each one makes
    // its own notice, naming its own base
    let seq = b"ACACACACACACAGGTCTCAGAATTCTTGGCCAATTGG".repeat(MAX_NOTICES + 20);
    let (_, notices) = digest(&rec(&seq, Topology::Linear), &[index("EcoRI"), index("BsaI")]).unwrap();
    assert_eq!(notices.len(), MAX_NOTICES + 1);
    assert_eq!(notices.last().map(String::as_str), Some("and 20 more"));
    assert!(notices.iter().take(MAX_NOTICES).all(|n| n.contains("BsaI") && n.contains("EcoRI")), "{:?}", &notices[..3]);
}
