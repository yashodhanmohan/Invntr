//! Cloning against the frozen answers in `tests/oracle/expected/clone.json`, which `dump.py`
//! builds from the hand-written `tests/oracle/clone_cases.json` by explicit Biopython slicing.
//!
//! These live in the formats crate because they parse the corpus and bio may not depend on formats
//! (Ruling R14).
//!
//! A circular product has no first base of its own: `ligate` reduces every arrangement to one
//! canonical form, so which part comes first is settled but not worth predicting here. A product
//! out of a search is therefore compared as a rotation of the expected bases or of their reverse
//! complement; a product out of `join`, where this file chose the order, is compared byte for byte.

mod common;

use bench_bio::{
    Assembly, BioError, Fragment, GibsonParams, Placed, Step, StepKind, assembly_record, digest, fragment_of_record, gibson, golden_gate, index_of, join,
    pcr_products, pcr_record, revcomp,
};
use bench_core::edit::{EditWarning, WarningKind};
use bench_core::{Feature, Header, Location, LocationOp, Qualifier, Record, Span, Strand, Topology};
use serde_json::Value;

/// The default assembly cap, as the commands of Task 5 will pass it
const MAX_ASSEMBLIES: usize = 20;

fn oracle() -> Vec<Value> {
    let text = std::fs::read_to_string(common::repo().join("tests/oracle/expected/clone.json")).unwrap();
    let v: Value = serde_json::from_str(&text).unwrap();
    v["cases"].as_array().unwrap().clone()
}

fn written_cases() -> Vec<Value> {
    let text = std::fs::read_to_string(common::repo().join("tests/oracle/clone_cases.json")).unwrap();
    let v: Value = serde_json::from_str(&text).unwrap();
    v["cases"].as_array().unwrap().clone()
}

fn case(name: &str) -> Value {
    oracle().into_iter().find(|c| c["name"] == name).unwrap_or_else(|| panic!("no clone case {name}"))
}

fn written(name: &str) -> Value {
    written_cases().into_iter().find(|c| c["name"] == name).unwrap_or_else(|| panic!("no written case {name}"))
}

fn s<'a>(v: &'a Value, key: &str) -> &'a str {
    v[key].as_str().unwrap()
}

fn strings(v: &Value, key: &str) -> Vec<String> {
    v[key].as_array().map(|a| a.iter().map(|x| x.as_str().unwrap().to_string()).collect()).unwrap_or_default()
}

fn upper(b: &[u8]) -> String {
    String::from_utf8(b.to_ascii_uppercase()).unwrap()
}

/// Every input of a case as a record: a corpus file, or bases written out in the case
fn inputs(name: &str) -> Vec<Record> {
    let mut out = Vec::new();
    for spec in written(name)["inputs"].as_array().unwrap() {
        match spec["file"].as_str() {
            Some(file) => out.push(common::read_file(&common::repo().join("tests/corpus").join(file)).records.remove(0)),
            None => out.push(Record {
                name: s(spec, "name").to_string(),
                topology: if s(spec, "topology") == "circular" { Topology::Circular } else { Topology::Linear },
                seq: s(spec, "seq").as_bytes().to_vec(),
                features: Vec::new(),
                header: Header::default(),
            }),
        }
    }
    out
}

fn enzyme_list(name: &str) -> Vec<usize> {
    strings(&written(name), "enzymes").iter().map(|e| index_of(e).unwrap_or_else(|| panic!("no enzyme {e}"))).collect()
}

/// Every fragment of every input of a case, in input order, as `golden_gate` and the clone commands
/// see them
fn all_fragments(name: &str) -> Vec<Fragment> {
    let enzymes = enzyme_list(name);
    let mut out = Vec::new();
    for rec in inputs(name) {
        let (fragments, notices) = digest(&rec, &enzymes).unwrap();
        assert!(notices.is_empty(), "{name}: {notices:?}");
        out.extend(fragments);
    }
    out
}

/// The arrangement the case's expected pieces name: which fragment of the digest each piece is,
/// and whether it is used turned round. A piece that is no fragment of the digest is a failure, so
/// this checks the case's own slicing as well.
fn arrangement(pieces: &[String], fragments: &[Fragment]) -> Vec<Placed> {
    pieces
        .iter()
        .map(|piece| {
            let flipped = upper(&revcomp(piece.as_bytes()));
            fragments
                .iter()
                .enumerate()
                .find_map(|(i, f)| match upper(&f.footprint) {
                    got if got == *piece => Some(Placed { fragment: i, reversed: false }),
                    got if got == flipped => Some(Placed { fragment: i, reversed: true }),
                    _ => None,
                })
                .unwrap_or_else(|| panic!("no fragment holds a piece of {} bp", piece.len()))
        })
        .collect()
}

/// Is `got` a rotation of `want`, or of its reverse complement?
fn same_circle(got: &[u8], want: &str) -> bool {
    if got.len() != want.len() {
        return false;
    }
    let twice = format!("{want}{want}");
    twice.contains(&upper(got)) || twice.contains(&upper(&revcomp(got)))
}

/// The one circular product of a search, or a failure naming what came back instead
fn one_circle(outcome: &bench_bio::LigateOutcome, name: &str) -> Assembly {
    assert!(!outcome.more, "{name}: the search hit its cap");
    let circles: Vec<&Assembly> = outcome.assemblies.iter().filter(|a| a.circular).collect();
    assert_eq!(circles.len(), 1, "{name}: {} circles, reason {:?}", circles.len(), outcome.reason);
    circles[0].clone()
}

fn gibson_fragments(name: &str) -> Vec<Fragment> {
    let c = case(name);
    let flip = c["flip_pieces"].as_array().map(|a| a.iter().filter_map(Value::as_u64).map(|n| n as usize).collect()).unwrap_or_default();
    let flip: Vec<usize> = flip;
    strings(&c, "pieces")
        .iter()
        .enumerate()
        .map(|(i, piece)| {
            let rec = Record { name: format!("piece {}", i + 1), topology: Topology::Linear, seq: piece.as_bytes().to_vec(), ..Record::default() };
            let f = fragment_of_record(&rec).unwrap();
            if flip.contains(&i) { f.flipped() } else { f }
        })
        .collect()
}

#[test]
fn the_oracle_cases_are_the_hand_written_ones() {
    let (mine, got) = (written_cases(), oracle());
    assert_eq!(mine.len(), got.len(), "clone.json is stale; rerun dump.py");
    assert!(mine.len() >= 9, "the case list is the floor of the brief");
    for (a, b) in mine.iter().zip(&got) {
        for key in ["name", "kind", "comment"] {
            assert_eq!(a[key], b[key], "{}: {key}; rerun dump.py", a["name"]);
        }
    }
    for kind in ["ligate", "gibson", "goldengate", "error"] {
        assert!(got.iter().any(|c| c["kind"] == kind), "no {kind} case");
    }
}

#[test]
fn every_ligation_case_gives_the_expected_bases() {
    for c in oracle().into_iter().filter(|c| c["kind"] == "ligate") {
        let name = s(&c, "name").to_string();
        let fragments = all_fragments(&name);
        let parts = arrangement(&strings(&c, "pieces"), &fragments);
        let a = join(&fragments, &parts, c["circular"].as_bool().unwrap()).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(upper(&a.seq), s(&c, "product"), "{name}");
    }
}

#[test]
fn every_gibson_case_gives_the_expected_circle() {
    for c in oracle().into_iter().filter(|c| c["kind"] == "gibson") {
        let name = s(&c, "name").to_string();
        let fragments = gibson_fragments(&name);
        let outcome = gibson(&fragments, &GibsonParams::default()).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert!(outcome.assemblies.iter().all(|a| a.circular), "{name}: an open chain came back");
        let a = one_circle(&outcome, &name);
        assert!(same_circle(&a.seq, s(&c, "product")), "{name}: {} bp product is not the expected circle", a.seq.len());
    }
}

#[test]
fn every_golden_gate_case_gives_the_expected_circle() {
    for c in oracle().into_iter().filter(|c| c["kind"] == "goldengate") {
        let name = s(&c, "name").to_string();
        let records = inputs(&name);
        let enzyme = enzyme_list(&name)[0];
        let outcome = golden_gate(&records, enzyme, MAX_ASSEMBLIES).unwrap_or_else(|e| panic!("{name}: {e}"));
        let a = one_circle(&outcome, &name);
        assert!(same_circle(&a.seq, s(&c, "product")), "{name}: {} bp product is not the expected circle", a.seq.len());
        assert_eq!(a.parts.len(), 3, "{name}: the backbone pieces were not dropped");
        // a dropped fragment is never silent: each notice names its document, its size and the enzyme
        assert!(!outcome.notices.is_empty(), "{name}: nothing said about the dropped pieces");
        for notice in &outcome.notices {
            assert!(notice.contains("BsaI") && notice.contains("bp"), "{name}: {notice}");
            assert!(records.iter().any(|r| notice.contains(&r.name)), "{name}: {notice}");
        }
    }
}

#[test]
fn golden_gate_over_the_cap_is_a_flag_not_an_error() {
    let name = "goldengate_three_parts";
    let records = inputs(name);
    let enzyme = enzyme_list(name)[0];
    let found = golden_gate(&records, enzyme, 1).unwrap();
    assert_eq!(found.assemblies.len(), 1);
    assert!(!found.more, "one circle is not over a cap of one");
    let capped = golden_gate(&records, enzyme, 0).unwrap();
    assert!(capped.assemblies.is_empty());
    assert!(capped.more, "a cap is a flag, never an error");
    assert!(!capped.notices.is_empty(), "the dropped pieces are still named");
}

#[test]
fn every_error_case_returns_its_own_error() {
    for c in oracle().into_iter().filter(|c| c["kind"] == "error") {
        let name = s(&c, "name").to_string();
        let bases = s(&c, "bases").to_string();
        let got = match s(&c, "method") {
            "gibson" => {
                let fragments: Vec<Fragment> = inputs(&name).iter().map(|r| fragment_of_record(r).unwrap()).collect();
                gibson(&fragments, &GibsonParams::default()).err()
            }
            _ => golden_gate(&inputs(&name), enzyme_list(&name)[0], MAX_ASSEMBLIES).err(),
        };
        let want = match s(&c, "expect") {
            "OverlapNotUnique" => BioError::OverlapNotUnique { bases },
            "OverhangNotUnique" => BioError::OverhangNotUnique { bases },
            "PalindromicOverhang" => BioError::PalindromicOverhang { bases },
            other => panic!("{name}: no expected error {other}"),
        };
        assert_eq!(got, Some(want), "{name}");
    }
}

#[test]
fn a_gibson_with_no_circle_names_a_fragment_with_no_partner() {
    let piece = |name: &str, seq: &[u8]| Record { name: name.into(), topology: Topology::Linear, seq: seq.to_vec(), ..Record::default() };
    let a = fragment_of_record(&piece("alone", b"CCGGGTAACACTCTGTCCGGTTGCTTGTAC")).unwrap();
    let b = fragment_of_record(&piece("other", b"GTCCAGGGTTTCCAGGACAAAACGATTGCCGCTAAT")).unwrap();
    match gibson(&[a, b], &GibsonParams::default()) {
        Err(BioError::NoCircle { fragment }) => assert_eq!(fragment, "fragment 1 (alone) has no overlap of 20 bases or more at one of its ends"),
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_document_whose_every_fragment_keeps_a_site_is_named() {
    // one circular plasmid with a single BsaI site: the one fragment holds it
    let seq = [b"GGTCTCA".to_vec(), b"TTGCAACCGGTTAACGCATGCTATTAGGCCTAAGCTTGGCCAATTGGCAC".to_vec()].concat();
    let rec = Record { name: "oneSite".into(), topology: Topology::Circular, seq, ..Record::default() };
    match golden_gate(&[rec], index_of("BsaI").unwrap(), MAX_ASSEMBLIES) {
        Err(BioError::SiteInEveryFragment { record }) => assert_eq!(record, "oneSite"),
        other => panic!("{other:?}"),
    }
}

/// The classic case as a document: pBR322's HindIII–NdeI piece in pUC19 cut the same way
fn tet_construct() -> (Record, Vec<EditWarning>, Assembly) {
    let name = "pbr322_tet_into_puc19";
    let c = case(name);
    let fragments = all_fragments(name);
    let parts = arrangement(&strings(&c, "pieces"), &fragments);
    let a = join(&fragments, &parts, true).unwrap();
    let how = Step { kind: StepKind::Ligate, keys: vec![("ends".into(), "AGCT,TA".into())], refs: Vec::new() };
    let (rec, warnings) = assembly_record(&a, &fragments, "pBR322 tet in pUC19", &how).unwrap();
    (rec, warnings, a)
}

fn feature<'a>(rec: &'a Record, label: &str) -> &'a Feature {
    rec.features.iter().find(|f| f.label() == label).unwrap_or_else(|| panic!("no feature {label}"))
}

#[test]
fn the_construct_is_circular_and_carries_the_inserts_gene_whole() {
    let (rec, _, _) = tet_construct();
    assert_eq!(rec.topology, Topology::Circular);
    assert_eq!(upper(&rec.seq), s(&case("pbr322_tet_into_puc19"), "product"));
    // tet is pBR322 85..1276 and the insert starts at the HindIII cut, 29
    let tet = rec.features.iter().filter(|f| f.label() == "tet" && (f.kind == "gene" || f.kind == "CDS")).collect::<Vec<_>>();
    assert_eq!(tet.len(), 2, "the gene and its CDS must both come over");
    for f in tet {
        assert_eq!(f.location.spans.len(), 1, "{:?}", f.location);
        let sp = f.location.spans[0];
        assert_eq!((sp.start, sp.end, sp.strand), (56, 1247, Strand::Forward));
        assert!(!sp.partial_start && !sp.partial_end, "a whole gene must arrive whole");
    }
}

#[test]
fn a_feature_the_cut_crossed_arrives_trimmed_and_said_so() {
    let (rec, warnings, _) = tet_construct();
    // pBR322's promoter P1 is 26..33 on the reverse strand; the HindIII cut at 29 takes its first
    // three bases, so 4 are left at the very start of the construct
    let p1 = feature(&rec, "promoter P1 (6)");
    assert_eq!(p1.location.spans.len(), 1, "{:?}", p1.location);
    let sp = p1.location.spans[0];
    assert_eq!((sp.start, sp.end, sp.strand), (0, 4, Strand::Reverse));
    assert!(sp.partial_start, "the cut end must be marked partial");
    assert!(!sp.partial_end);
    let said: Vec<(&str, WarningKind)> = warnings.iter().map(|w| (w.feature.as_str(), w.kind)).collect();
    assert!(said.contains(&("promoter P1 (6)", WarningKind::Trimmed)), "{warnings:#?}");
    // a feature that lies wholly outside the piece is not news: it was never in the construct
    assert!(!said.iter().any(|(f, _)| *f == "bla"), "{warnings:#?}");
}

#[test]
fn every_join_gets_a_two_base_junction_feature() {
    let (rec, _, a) = tet_construct();
    let junctions: Vec<&Feature> =
        rec.features.iter().filter(|f| f.kind == "misc_feature" && f.qualifier("note").is_some_and(|n| n.contains("junction"))).collect();
    assert_eq!(junctions.len(), a.junctions.len(), "one junction feature per join");
    assert_eq!(junctions.len(), 2);
    for f in &junctions {
        assert_eq!(f.location.len(), 2, "{:?}", f.location);
        assert!(f.location.verbatim.is_none());
    }
    // the NdeI junction: the insert's last base and the vector's first, 2269 bases in
    let inner = junctions.iter().find(|f| f.location.spans.len() == 1).unwrap();
    assert_eq!((inner.location.spans[0].start, inner.location.spans[0].end), (2268, 2270));
    assert!(inner.qualifier("note").unwrap().contains("TA"), "{:?}", inner.qualifier("note"));
    for name in ["SYNPBR322", "SYNPUC19CV"] {
        assert!(inner.qualifier("note").unwrap().contains(name), "the note names both parents: {:?}", inner.qualifier("note"));
    }
}

#[test]
fn the_junction_at_the_origin_is_drawn() {
    let (rec, _, _) = tet_construct();
    let n = rec.seq.len();
    let wrapping: Vec<&Feature> = rec.features.iter().filter(|f| f.kind == "misc_feature" && f.location.spans.len() == 2).collect();
    assert_eq!(wrapping.len(), 1, "the closing join is the only wrapping junction");
    let f = wrapping[0];
    assert!(f.location.verbatim.is_none(), "a verbatim location never draws");
    assert_eq!(f.location.op, LocationOp::Join);
    let spans: Vec<(usize, usize)> = f.location.spans.iter().map(|sp| (sp.start, sp.end)).collect();
    assert_eq!(spans, vec![(n - 1, n), (0, 1)], "the last base and the first, as an ordinary wrapping location");
}

#[test]
fn the_construct_header_is_new() {
    let (rec, _, _) = tet_construct();
    let keys: Vec<&str> = rec.header.blocks.iter().map(|(k, _)| k.as_str()).collect();
    assert_eq!(keys, vec!["COMMENT"], "a construct inherits no header block");
    let (_, value) = &rec.header.blocks[0];
    assert!(value.starts_with(bench_bio::HISTORY_HEADER), "{value}");
    assert!(value.contains("ligate"), "{value}");
    assert_eq!(rec.name, "pBR322 tet in pUC19");
    assert!(!rec.header.locus_name.contains(' '), "{}", rec.header.locus_name);
}

#[test]
fn a_construct_survives_genbank_write_and_read() {
    let (rec, _, _) = tet_construct();
    let text = bench_formats::genbank::write(&rec);
    let again = bench_formats::read(text.as_bytes(), "construct.gb").unwrap().records.remove(0);
    assert_eq!(again.seq, rec.seq);
    assert_eq!(again.topology, Topology::Circular);
    assert_eq!(bench_bio::History::of_record(&again).steps, bench_bio::History::of_record(&rec).steps);
    let junctions = |r: &Record| -> Vec<(String, String)> {
        r.features
            .iter()
            .filter(|f| f.kind == "misc_feature" && f.qualifier("note").is_some_and(|n| n.starts_with("junction of")))
            .map(|f| (f.location.to_genbank(), f.qualifier("note").unwrap_or_default().to_string()))
            .collect()
    };
    assert_eq!(junctions(&again), junctions(&rec), "a junction feature changed on the way through a file");
    assert_eq!(junctions(&again).len(), 2);
}

/// One linear parent and one window, reached two ways: a blunt digest that cuts out exactly the
/// window, and a PCR of the same window. The two must say the same things about the features.
fn parity_template() -> (Record, usize, usize) {
    // 192 bases with two SmaI sites and no third one: the blunt cuts at 43 and 149 cut out the
    // 106 bp window a PCR of the same two ends amplifies
    let seq = b"TCATTGGCTATCCTAACCCGACCCTAGGAGCGGTTGGCGTCCCGGGGTATGCCGTGAATTTTCTCATTTCCGCTAGACATAATCGTTCTGCCTATATCTGG\
ACAACATCCCGGCGACTTAGGCGACCCACAGAATCGTCCCTTCTACCCGGGACGTAGTTCGCATAGTTCCCGTCCGTAGCCGGACTATTCG"
        .iter()
        .copied()
        .filter(|b| !b.is_ascii_whitespace())
        .collect::<Vec<u8>>();
    let span = |start: usize, end: usize| Span { start, end, strand: Strand::Forward, partial_start: false, partial_end: false, between: false };
    let feature = |label: &str, start: usize, end: usize| Feature {
        kind: "misc_feature".into(),
        location: Location { spans: vec![span(start, end)], op: LocationOp::Single, verbatim: None },
        qualifiers: vec![Qualifier { key: "label".into(), value: Some(label.into()) }],
    };
    // "left" crosses the cut at 43, "right" the cut at 149, "inside" neither, "outside" is not in
    // the window at all and must make neither function say anything
    let features = vec![feature("left", 20, 60), feature("inside", 70, 90), feature("right", 120, 160), feature("outside", 170, 180)];
    let rec = Record { name: "parity".into(), topology: Topology::Linear, seq, features, header: Header::default() };
    (rec, 43, 106)
}

#[test]
fn assembly_record_and_pcr_record_warn_alike() {
    let (template, start, len) = parity_template();
    let (fragments, notices) = digest(&template, &[index_of("SmaI").unwrap()]).unwrap();
    assert!(notices.is_empty(), "{notices:?}");
    assert_eq!(fragments.len(), 3);
    let middle = fragments[1].clone();
    assert_eq!(middle.source.start, start);
    assert_eq!(middle.footprint.len(), len);

    let a = join(std::slice::from_ref(&middle), &[Placed { fragment: 0, reversed: false }], false).unwrap();
    let how = Step { kind: StepKind::Digest, keys: vec![("enzymes".into(), "SmaI".into())], refs: Vec::new() };
    let (_, from_assembly) = assembly_record(&a, std::slice::from_ref(&middle), "parity window", &how).unwrap();

    let fwd = template.seq.get(start..start + 20).unwrap().to_vec();
    let rev = revcomp(template.seq.get(start + len - 20..start + len).unwrap());
    let products = pcr_products(&template.seq, template.topology, &fwd, &rev, 15).unwrap();
    assert_eq!(products.len(), 1);
    assert_eq!(upper(&products[0].seq), upper(a.seq.as_slice()));
    let (_, from_pcr) = pcr_record(&template, &products[0], "F", "R", &fwd, &rev).unwrap();

    let kinds = |ws: &[EditWarning]| -> Vec<(String, WarningKind)> { ws.iter().map(|w| (w.feature.clone(), w.kind)).collect() };
    assert_eq!(kinds(&from_assembly), kinds(&from_pcr), "assembly {from_assembly:#?}\npcr {from_pcr:#?}");
    assert_eq!(
        kinds(&from_pcr),
        vec![("left".to_string(), WarningKind::Trimmed), ("right".to_string(), WarningKind::Trimmed)],
        "the case must cover a trim at each end and nothing else"
    );
}
