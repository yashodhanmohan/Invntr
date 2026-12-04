//! Gibson, Golden Gate and the construct record, on sequences written out here (S3 spec §3.4,
//! §3.5). The corpus cases and the Biopython oracle are in
//! `crates/formats/tests/clone_oracle.rs`, because bio may not depend on formats (Ruling R14).

use bench_bio::{
    BioError, GibsonParams, Junction, OVERLAP_RANGE, Placed, Step, StepKind, assembly_record, enzymes, fragment_of_record, gibson, golden_gate, index_of, join,
    revcomp,
};
use bench_core::{Record, Topology};

/// An AT-only 20-mer: it anneals, but below the temperature a notice is worth
const COLD: &[u8] = b"ATATTAAATTATAAATTAAT";
/// A 20-mer of the same length that melts well above it
const WARM: &[u8] = b"GCCGTCAGGTCCAGCTGACG";
const BODY_A: &[u8] = b"CCGGGTAACACTCTGTCCGGTTGCTTGTACACTGACGTAC";
const BODY_B: &[u8] = b"GTCCAGGGTTTCCAGGACAAAACGATTGCCGCTAATCCGA";
/// A second pair of overlaps and bodies, for a second circle that shares nothing with the first
const OV3: &[u8] = b"CTCGGCCTCGCTTCAGAGTC";
const OV4: &[u8] = b"GCTCATGTATAGCCGGATTC";
const BODY_C: &[u8] = b"CTGGCGAATTCTACGTCTTGACCGTTAGTGGTTTTTTTCA";
const BODY_D: &[u8] = b"TCGAAAGTGCCACTAGCGTCGGAGGAGCCACGGTCCTCCT";
/// Shorter than the default `min_overlap`, so it has no overlap with anything at all
const LINKER: &[u8] = b"CGGTATCAACGATAC";
/// Matches itself along all but one base, so its two overlaps would have to share bases
const HOMOPOLYMER: &[u8] = b"AAAAAAAAAAAAAAAAAAAAAAAAA";

fn record(name: &str, parts: &[&[u8]]) -> Record {
    Record { name: name.into(), topology: Topology::Linear, seq: parts.concat(), ..Record::default() }
}

/// Two pieces that close into a circle through a warm overlap and a cold one
fn two_pieces() -> Vec<bench_bio::Fragment> {
    let a = record("pieceA", &[WARM, BODY_A, COLD]);
    let b = record("pieceB", &[COLD, BODY_B, WARM]);
    vec![fragment_of_record(&a).unwrap(), fragment_of_record(&b).unwrap()]
}

#[test]
fn a_gibson_circle_keeps_every_base_once() {
    let outcome = gibson(&two_pieces(), &GibsonParams::default()).unwrap();
    assert_eq!(outcome.assemblies.len(), 1, "{outcome:#?}");
    let a = &outcome.assemblies[0];
    assert!(a.circular);
    // each overlap is in the construct once, so the circle is the two pieces minus one copy of each
    assert_eq!(a.seq.len(), WARM.len() + BODY_A.len() + COLD.len() + BODY_B.len());
    let want = [WARM, BODY_A, COLD, BODY_B].concat();
    let twice = [want.clone(), want].concat();
    assert!(
        twice.windows(a.seq.len()).any(|w| w == a.seq.as_slice()) || twice.windows(a.seq.len()).any(|w| w == revcomp(&a.seq).as_slice()),
        "the circle is not the two pieces joined at their overlaps"
    );
}

#[test]
fn an_overlap_below_fifty_degrees_is_a_notice_not_a_refusal() {
    let outcome = gibson(&two_pieces(), &GibsonParams::default()).unwrap();
    assert_eq!(outcome.assemblies.len(), 1, "a cold overlap must not stop the assembly");
    assert_eq!(outcome.notices.len(), 1, "{:#?}", outcome.notices);
    let notice = &outcome.notices[0];
    assert!(notice.contains(&String::from_utf8_lossy(COLD).to_string()), "{notice}");
    assert!(!notice.contains(&String::from_utf8_lossy(WARM).to_string()), "the warm overlap is not news: {notice}");
    // a temperature nobody can reproduce is not a number: the conditions come with it
    for part in ["nM", "mM Na+", "mM Mg2+", "mM dNTPs"] {
        assert!(notice.contains(part), "{notice}");
    }
}

#[test]
fn an_overlap_shorter_than_the_minimum_joins_nothing() {
    let pieces = two_pieces();
    let params = GibsonParams { min_overlap: 21, ..GibsonParams::default() };
    match gibson(&pieces, &params) {
        Err(BioError::NoCircle { fragment }) => assert_eq!(fragment, "fragment 1 (pieceA) has no overlap of 21 bases or more at one of its ends"),
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_minimum_overlap_outside_the_range_is_clamped_not_obeyed() {
    // 0 would make every pair of ends fit; the floor of the range is what runs
    let wild = GibsonParams { min_overlap: 0, ..GibsonParams::default() };
    let floor = GibsonParams { min_overlap: *OVERLAP_RANGE.start(), ..GibsonParams::default() };
    let pieces = two_pieces();
    assert_eq!(gibson(&pieces, &wild).unwrap(), gibson(&pieces, &floor).unwrap());
    let huge = GibsonParams { min_overlap: usize::MAX, ..GibsonParams::default() };
    let ceiling = GibsonParams { min_overlap: *OVERLAP_RANGE.end(), ..GibsonParams::default() };
    assert_eq!(gibson(&pieces, &huge).unwrap_err(), gibson(&pieces, &ceiling).unwrap_err());
}

#[test]
fn a_fragment_shorter_than_the_minimum_overlap_circularises_nothing() {
    let short = fragment_of_record(&record("linker", &[LINKER])).unwrap();
    // on its own: its whole footprint is both its own suffix and its own prefix, and a circle of
    // no bases reported as a product would be the worst answer of the lot
    match gibson(std::slice::from_ref(&short), &GibsonParams::default()) {
        Err(BioError::NoCircle { fragment }) => assert_eq!(fragment, "fragment 1 (linker) has no overlap of 20 bases or more at one of its ends"),
        other => panic!("{other:?}"),
    }
}

/// Which fragments of the list the caller gave the one circle is made of, lowest first
fn used(pieces: &[bench_bio::Fragment]) -> Vec<usize> {
    let outcome = gibson(pieces, &GibsonParams::default()).unwrap();
    assert_eq!(outcome.assemblies.len(), 1, "{outcome:#?}");
    let a = &outcome.assemblies[0];
    assert_eq!(a.seq.len(), WARM.len() + BODY_A.len() + COLD.len() + BODY_B.len(), "the circle is not the two real pieces");
    let mut out: Vec<usize> = a.parts.iter().map(|p| p.fragment).collect();
    out.sort_unstable();
    out
}

#[test]
fn a_part_names_the_fragment_the_caller_gave_however_many_were_left_out() {
    // the fragments the search leaves out shorten the list it works on, so a part's number has to
    // be mapped back. Getting that wrong does not crash: it says a part came from another
    // researcher's plasmid, which is the worst kind of wrong answer.
    let short = || fragment_of_record(&record("linker", &[LINKER])).unwrap();
    let (a, b) = (two_pieces().remove(0), two_pieces().remove(1));

    assert_eq!(used(&[a.clone(), b.clone()]), vec![0, 1], "nothing left out");
    assert_eq!(used(&[short(), a.clone(), b.clone()]), vec![1, 2], "left out first");
    assert_eq!(used(&[a.clone(), short(), b.clone()]), vec![0, 2], "left out in the middle");
    assert_eq!(used(&[a.clone(), b.clone(), short()]), vec![0, 1], "left out last");
    assert_eq!(used(&[short(), a.clone(), short(), b.clone(), short()]), vec![1, 3], "left out all round");

    // and the construct names the right parents, which is what the mapping is for
    let pieces = [short(), a, b];
    let assembly = gibson(&pieces, &GibsonParams::default()).unwrap().assemblies.remove(0);
    let how = Step { kind: StepKind::Gibson, keys: Vec::new(), refs: Vec::new() };
    let (rec, _) = assembly_record(&assembly, &pieces, "two pieces", &how).unwrap();
    let notes: Vec<String> = rec.features.iter().filter_map(|f| f.qualifier("note").map(str::to_string)).collect();
    assert_eq!(notes.len(), 2, "{notes:#?}");
    for note in &notes {
        assert!(note.contains("pieceA") && note.contains("pieceB"), "{note}");
        assert!(!note.contains("linker"), "{note}");
    }
}

#[test]
fn a_splint_that_is_nothing_but_its_two_overlaps_still_assembles() {
    // a bridging oligo: `join` keeps the upstream footprint whole and drops the shared bases from
    // the front of the downstream part, so the splint's bases arrive in its neighbour and each
    // overlap is in the product once
    let splint = fragment_of_record(&record("splint", &[OV3, OV4])).unwrap();
    let around = fragment_of_record(&record("around", &[OV4, BODY_C, OV3])).unwrap();
    let outcome = gibson(&[splint, around], &GibsonParams::default()).unwrap();
    assert_eq!(outcome.assemblies.len(), 1, "{outcome:#?}");
    let a = &outcome.assemblies[0];
    assert_eq!(a.parts.len(), 2, "the splint is a part of the circle");
    // every base of the two parts, each overlap once
    assert_eq!(a.seq.len(), OV3.len() + OV4.len() + BODY_C.len());
    let want = [OV3, OV4, BODY_C].concat();
    let twice = [want.clone(), want].concat();
    assert!(twice.windows(a.seq.len()).any(|w| w == a.seq.as_slice()), "the circle is not the splint bridging the other part");
    assert!(outcome.notices.is_empty(), "{:#?}", outcome.notices);
}

#[test]
fn a_fragment_whose_overlaps_would_share_bases_is_left_out_with_the_reason() {
    // both its overlaps are its own length minus one, so its circle would be one base long
    let itself = fragment_of_record(&record("homopolymer", &[HOMOPOLYMER])).unwrap();
    match gibson(std::slice::from_ref(&itself), &GibsonParams::default()) {
        // the error carries the reason, because notices do not come back with an error
        Err(BioError::NoCircle { fragment }) => {
            assert!(fragment.starts_with("fragment 1 (homopolymer) is 25 bp"), "{fragment}");
            assert!(fragment.contains("share bases"), "{fragment}");
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn more_circles_than_the_cap_is_a_flag_not_an_error() {
    // two circles that share no overlap: the second is what the cap leaves behind
    let pieces = [
        fragment_of_record(&record("one", &[WARM, BODY_A, COLD])).unwrap(),
        fragment_of_record(&record("two", &[COLD, BODY_B, WARM])).unwrap(),
        fragment_of_record(&record("three", &[OV3, BODY_C, OV4])).unwrap(),
        fragment_of_record(&record("four", &[OV4, BODY_D, OV3])).unwrap(),
    ];
    let all = gibson(&pieces, &GibsonParams::default()).unwrap();
    assert_eq!(all.assemblies.len(), 2, "{all:#?}");
    assert!(!all.more);

    let capped = gibson(&pieces, &GibsonParams { max_assemblies: 1, ..GibsonParams::default() }).unwrap();
    assert_eq!(capped.assemblies.len(), 1, "the cap returns what it found");
    assert!(capped.more, "over the cap is a flag, never an error");
}

#[test]
fn golden_gate_refuses_an_enzyme_that_cuts_inside_its_own_site() {
    // EcoRI would drop every fragment holding GAATTC and then report that nothing is left: a
    // confusing answer to the wrong question, and the UI offers the whole table
    let part = record("part", &[BODY_A, b"GAATTC", BODY_B]);
    match golden_gate(std::slice::from_ref(&part), index_of("EcoRI").unwrap(), 20) {
        Err(BioError::NotTypeIis { enzyme, .. }) => assert_eq!(enzyme, "EcoRI"),
        other => panic!("{other:?}"),
    }
    // and the Type IIS enzymes the spec names are accepted (here: no site, so no fragment is dropped)
    for name in ["BsaI", "BsmBI", "BbsI", "SapI", "PaqCI", "Esp3I"] {
        let got = golden_gate(std::slice::from_ref(&part), index_of(name).unwrap(), 20);
        assert!(!matches!(got, Err(BioError::NotTypeIis { .. })), "{name}: {got:?}");
    }
}

#[test]
fn golden_gate_refuses_an_enzyme_that_leaves_no_overhang() {
    // MlyI and SchI are GAGTC(5/5): they cut outside their own site, so the Type IIS guard lets
    // them through, but they cut both strands in the same place. Every fragment would then be
    // blunt at both ends, blunt fits blunt, every piece would close into a circle on its own, and
    // §3.4's "every overhang used once" would have nothing to check.
    let part = record("part", &[BODY_A, b"GAGTC", BODY_B]);
    for name in ["MlyI", "SchI"] {
        let got = golden_gate(std::slice::from_ref(&part), index_of(name).unwrap(), 20);
        let Err(e) = got else { panic!("{name}: {got:?}") };
        assert!(matches!(e, BioError::NotTypeIis { .. }), "{name}: {e:?}");
        let said = e.to_string();
        assert!(said.contains(name), "the enzyme is named: {said}");
        assert!(said.contains("sticky end"), "the method needs an enzyme leaving a sticky end: {said}");
    }
}

#[test]
fn golden_gate_leaves_out_a_blunt_ended_fragment_instead_of_closing_it_into_a_circle() {
    // a document with no site for the enzyme digests to one whole fragment whose two ends are the
    // record's own, so both are blunt. Blunt fits blunt, so that single fragment used to close
    // into a circle on its own — a molecule the bench cannot make, and the only assembly, so
    // `clone.run` needed no choice and made it silently. §3.4 makes every Golden Gate junction an
    // overhang used once, so a blunt end has no business in the list.
    let no_site = record("pcr product", &[BODY_A, BODY_B]);
    let outcome = golden_gate(std::slice::from_ref(&no_site), index_of("BsaI").unwrap(), 20).unwrap();
    assert!(outcome.assemblies.is_empty(), "a blunt-ended part must not self-circularise: {outcome:#?}");
    assert!(outcome.notices.iter().any(|n| n.contains("pcr product") && n.contains("blunt")), "the notice names it: {:#?}", outcome.notices);
}

#[test]
fn golden_gate_with_no_such_enzyme_says_so_about_the_enzyme() {
    let part = record("part", &[BODY_A]);
    let count = enzymes().len();
    match golden_gate(std::slice::from_ref(&part), count, 20) {
        Err(BioError::NoSuchEnzyme { number, count: held }) => assert_eq!((number, held), (count + 1, count)),
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_linear_construct_has_a_junction_at_every_join_and_none_at_its_origin() {
    let a = fragment_of_record(&record("left", &[BODY_A])).unwrap();
    let b = fragment_of_record(&record("right", &[BODY_B])).unwrap();
    let parts = [Placed { fragment: 0, reversed: false }, Placed { fragment: 1, reversed: false }];
    let fragments = [a, b];
    let assembly = join(&fragments, &parts, false).unwrap();
    assert_eq!(assembly.junctions, vec![Junction { at: BODY_A.len(), bases: Vec::new(), up: 0, down: 1 }]);
    let how = Step { kind: StepKind::Ligate, keys: Vec::new(), refs: Vec::new() };
    let (rec, warnings) = assembly_record(&assembly, &fragments, "blunt pair", &how).unwrap();
    assert_eq!(rec.topology, Topology::Linear);
    assert!(warnings.is_empty(), "{warnings:#?}");
    let junctions: Vec<&bench_core::Feature> = rec.features.iter().filter(|f| f.kind == "misc_feature").collect();
    assert_eq!(junctions.len(), 1);
    let span = junctions[0].location.spans.first().copied().unwrap();
    assert_eq!((span.start, span.end), (BODY_A.len() - 1, BODY_A.len() + 1));
    assert_eq!(junctions[0].qualifier("note"), Some("junction of left and right, blunt"));
    assert_eq!(junctions[0].qualifier("label"), Some("left-right junction"));
}

#[test]
fn a_construct_whose_parts_name_no_fragment_is_an_error_not_a_panic() {
    let a = fragment_of_record(&record("one", &[BODY_A])).unwrap();
    let fragments = [a];
    let assembly = join(&fragments, &[Placed { fragment: 0, reversed: false }], false).unwrap();
    let how = Step { kind: StepKind::Ligate, keys: Vec::new(), refs: Vec::new() };
    match assembly_record(&assembly, &[], "nothing", &how) {
        Err(BioError::NoSuchFragment { number, count }) => assert_eq!((number, count), (1, 0)),
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_fragment_carries_its_parents_fingerprint() {
    let rec = record("parent", &[BODY_A, BODY_B]);
    let f = fragment_of_record(&rec).unwrap();
    assert_eq!(f.source.fingerprint, bench_bio::fingerprint(&rec.seq, Topology::Linear));
    assert_eq!(f.source.fingerprint.len(), 8, "{}", f.source.fingerprint);
    // a circular parent fingerprints the same however it is rotated, so every fragment of one
    // digest names the same parent
    let plasmid = Record { topology: Topology::Circular, ..record("plasmid", &[b"GAATTC", BODY_A, b"GAATTC", BODY_B]) };
    let (fragments, _) = bench_bio::digest(&plasmid, &[bench_bio::index_of("EcoRI").unwrap()]).unwrap();
    assert_eq!(fragments.len(), 2);
    let want = bench_bio::fingerprint(&plasmid.seq, Topology::Circular);
    assert!(fragments.iter().all(|f| f.source.fingerprint == want), "{:?}", fragments.iter().map(|f| &f.source.fingerprint).collect::<Vec<_>>());
}
