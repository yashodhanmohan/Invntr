//! `clone.overlaps`: designing the homology a Gibson needs, and the whole path from a real corpus
//! plasmid to one circular construct (the UC-LIFE-01 gap). Everything at the command boundary is
//! 1-based.
//!
//! The end-to-end test checks the construct with plain Rust — string search and arithmetic in the
//! test — never with the code that built it.

use std::path::Path;

use bench_life_engine::bio::revcomp;
use bench_life_engine::core::{Record, Topology};
use bench_life_engine::{DocId, Session, execute};
use serde_json::{Value, json};

fn corpus(name: &str) -> Vec<u8> {
    std::fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/corpus").join(name)).unwrap()
}

fn session(files: &[&str]) -> Session {
    let mut s = Session::new();
    for f in files {
        s.open_bytes(f, &corpus(f)).unwrap();
    }
    s
}

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    execute(s, id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"))
}

fn err(s: &mut Session, id: &str, p: Value) -> String {
    match execute(s, id, &p) {
        Ok(v) => panic!("{id} {p} succeeded: {v}"),
        Err(e) => e.to_string(),
    }
}

fn record_of(s: &Session, v: &Value) -> Record {
    s.get(DocId(u32::try_from(v.as_u64().unwrap()).unwrap())).unwrap().record.clone()
}

fn array(v: &Value, key: &str) -> Vec<Value> {
    v[key].as_array().cloned().unwrap_or_else(|| panic!("{key} is not a list in {v}"))
}

/// Deterministic pseudo-random bases: the cassette stand-in is the same in every run
fn bases_of(seed: u64, n: usize) -> String {
    let mut x = seed;
    (0..n)
        .map(|_| {
            x = x.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            b"ACGT"[((x >> 33) % 4) as usize] as char
        })
        .collect()
}

fn new_doc(s: &mut Session, name: &str, bases: &str) -> Value {
    run(s, "file.new", json!({"name": name, "seq": bases, "topology": "linear"}))["doc"].clone()
}

fn text(v: &Value) -> String {
    v.as_str().unwrap_or_default().to_string()
}

/// How many times `pat` occurs in a **circular** sequence of `seq`, worked out here: every start in
/// `seq`, wrapping round the origin
fn circular_count(seq: &[u8], pat: &[u8]) -> usize {
    if pat.is_empty() || pat.len() > seq.len() {
        return 0;
    }
    let doubled = [seq, seq].concat();
    (0..seq.len()).filter(|&i| doubled[i..i + pat.len()] == *pat).count()
}

/// pUC19 cut with EcoRI and HindIII, the larger fragment opened as a document: a real backbone
fn backbone(s: &mut Session) -> Value {
    let enzymes = json!(["EcoRI", "HindIII"]);
    let out = run(s, "digest.fragments", json!({"doc": 1, "enzymes": enzymes.clone()}));
    let fragments = array(&out, "fragments");
    assert_eq!(fragments.len(), 2, "EcoRI and HindIII cut pUC19 twice: {out}");
    let biggest = fragments.iter().max_by_key(|f| f["length"].as_u64().unwrap_or(0)).unwrap();
    let which = biggest["fragment"].clone();
    run(s, "digest.run", json!({"doc": 1, "enzymes": enzymes, "fragment": which}))["doc"].clone()
}

// ---------- the whole path ----------

#[test]
fn a_corpus_backbone_and_a_cassette_with_designed_overlaps_make_one_circle() {
    let mut s = session(&["L09137.gb"]);
    let plasmid = record_of(&s, &json!(1));
    assert_eq!(plasmid.topology, Topology::Circular, "pUC19 is a circle");

    let back = backbone(&mut s);
    let back_seq = record_of(&s, &back).seq;
    // a cassette with NO overlaps of its own, fixed seed
    let cassette_bases = bases_of(4242, 600);
    let cassette = new_doc(&mut s, "cassette", &cassette_bases);
    let cassette_seq = cassette_bases.as_bytes().to_vec();

    let designed = run(&mut s, "clone.overlaps", json!({"docs": [back.clone(), cassette.clone()], "overlap": 30, "apply": true}));
    assert_eq!(designed["overlap"], json!(30));
    assert_eq!(designed["split"], json!("half"));
    let junctions = array(&designed, "junctions");
    assert_eq!(junctions.len(), 2, "a circular design of two fragments has two junctions: {designed}");
    for j in &junctions {
        assert_eq!(j["length"], json!(30), "{j}");
        assert_eq!(j["existing"], json!(false), "neither end overlapped before: {j}");
        assert_eq!((j["from_up"].as_u64(), j["from_down"].as_u64()), (Some(15), Some(15)), "{j}");
        assert!(j["tm"].as_f64().unwrap_or(0.0) > 20.0, "every overlap reports a Tm: {j}");
        assert!(j["source"].as_str().unwrap_or_default().contains("fragment"), "{j}");
    }
    // the conditions travel with the numbers
    let conditions = &designed["conditions"];
    assert_eq!(conditions["na_mm"], json!(50.0));
    assert!(text(&conditions["said"]).contains("mM Mg2+"), "{conditions}");
    assert!(text(&conditions["model"]).contains("SantaLucia"), "{conditions}");

    // the two new documents, with the arms
    let docs = array(&designed, "docs");
    assert_eq!(docs.len(), 2, "{designed}");
    let armed_back = record_of(&s, &docs[0]);
    let armed_cassette = record_of(&s, &docs[1]);
    assert_eq!(armed_back.seq.len(), back_seq.len() + 30);
    assert_eq!(armed_cassette.seq.len(), cassette_seq.len() + 30);
    // the arms, worked out here: 15 bases of the other fragment's end on each side
    let last15 = |v: &[u8]| v[v.len() - 15..].to_vec();
    let first15 = |v: &[u8]| v[..15].to_vec();
    assert_eq!(armed_back.seq, [last15(&cassette_seq), back_seq.clone(), first15(&cassette_seq)].concat());
    assert_eq!(armed_cassette.seq, [last15(&back_seq), cassette_seq.clone(), first15(&back_seq)].concat());
    // the originals are untouched
    assert_eq!(record_of(&s, &back).seq, back_seq);
    assert_eq!(record_of(&s, &cassette).seq, cassette_seq);
    // each arm is marked
    for rec in [&armed_back, &armed_cassette] {
        let arms = rec.features.iter().filter(|f| f.kind == "misc_feature" && format!("{:?}", f.qualifiers).contains("overlap")).count();
        assert_eq!(arms, 2, "both arms are marked on {}", rec.name);
    }
    // the history names the step and the document it came from
    let steps = array(&run(&mut s, "history.list", json!({"doc": docs[0].clone()})), "steps");
    let last = steps.last().unwrap();
    assert_eq!(last["kind"], json!("overlaps"), "{last}");
    assert!(text(&last["text"]).contains("split=half"), "{last}");
    assert!(text(&last["text"]).contains("parent="), "{last}");

    // and now a plain Gibson joins them with no glue of anybody's own
    let plan = run(&mut s, "clone.plan", json!({"method": "gibson", "docs": docs.clone()}));
    let found = array(&plan, "assemblies");
    assert_eq!(found.len(), 1, "{plan}");
    assert_eq!(found[0]["circular"], json!(true), "{plan}");
    let made = run(&mut s, "clone.run", json!({"method": "gibson", "docs": docs, "name": "construct"}));
    let construct = record_of(&s, &made["doc"]);

    // ---- the independent check, in plain Rust ----
    assert_eq!(construct.topology, Topology::Circular);
    assert_eq!(
        construct.seq.len(),
        back_seq.len() + cassette_seq.len(),
        "the overlap is counted once, so the circle is the backbone plus the cassette and nothing is doubled"
    );
    assert_eq!(circular_count(&construct.seq, &back_seq), 1, "the retained backbone is there, intact, exactly once");
    assert_eq!(circular_count(&construct.seq, &cassette_seq), 1, "the cassette is there exactly once");
    assert_eq!(circular_count(&construct.seq, &revcomp(&back_seq)), 0, "and not turned round as well");
    // the junction bases are in the molecule once each, not twice
    for j in &junctions {
        let bases = text(&j["bases"]).into_bytes();
        assert_eq!(circular_count(&construct.seq, &bases), 1, "the overlap {} is in the product once", text(&j["bases"]));
    }
}

#[test]
fn an_armed_fragment_does_not_inherit_the_sticky_ends_the_arms_moved() {
    let mut s = session(&["L09137.gb"]);
    let back = backbone(&mut s);
    let cassette = new_doc(&mut s, "cassette", &bases_of(7, 400));
    let designed = run(&mut s, "clone.overlaps", json!({"docs": [back, cassette], "apply": true}));
    let armed = array(&designed, "docs")[0].clone();
    // its ends are now the designed arms, so the EcoRI overhang the parent recorded must not be
    // taken as this document's own (the S3-R37 failure, the other way round)
    let plan = run(&mut s, "clone.plan", json!({"method": "restriction", "docs": [armed]}));
    let notices = array(&plan, "notices").iter().map(text).collect::<Vec<_>>().join("; ");
    assert!(notices.contains("taken as blunt"), "{notices}");
}

// ---------- the shapes of a design ----------

#[test]
fn a_junction_that_already_overlaps_is_reported_and_nothing_is_added() {
    let mut s = Session::new();
    let a = bases_of(11, 300);
    let b = format!("{}{}", &a[a.len() - 25..], bases_of(12, 300));
    let (x, y) = (new_doc(&mut s, "a", &a), new_doc(&mut s, "b", &b));
    let out = run(&mut s, "clone.overlaps", json!({"docs": [x, y], "circular": false}));
    let j = &array(&out, "junctions")[0];
    assert_eq!(j["existing"], json!(true), "{j}");
    assert_eq!(j["length"], json!(25), "the bases that are already shared, not the asked-for 30: {j}");
    assert!(text(&j["source"]).starts_with("already shared"), "{j}");
    for f in array(&out, "fragments") {
        assert_eq!(f["left_arm"], json!(""), "{f}");
        assert_eq!(f["right_arm"], json!(""), "{f}");
        assert_eq!(f["new_length"], f["length"], "{f}");
    }
    assert!(array(&out, "notices").iter().map(text).any(|n| n.contains("already share 25 bases")), "{out}");
}

#[test]
fn a_reversed_fragment_is_designed_on_its_reverse_complement() {
    let mut s = Session::new();
    let (a, b) = (bases_of(13, 300), bases_of(14, 300));
    let (x, y) = (new_doc(&mut s, "a", &a), new_doc(&mut s, "b", &b));
    let out = run(&mut s, "clone.overlaps", json!({"docs": [{"doc": x}, {"doc": y, "reverse": true}], "circular": false, "apply": true}));

    let rc = revcomp(b.as_bytes());
    let want = [a.as_bytes()[a.len() - 15..].to_vec(), rc[..15].to_vec()].concat();
    assert_eq!(text(&array(&out, "junctions")[0]["bases"]).as_bytes(), want.as_slice());
    let fragments = array(&out, "fragments");
    assert_eq!(fragments[1]["reverse"], json!(true), "{:?}", fragments[1]);
    let armed = record_of(&s, &array(&out, "docs")[1]);
    assert_eq!(armed.seq, [a.as_bytes()[a.len() - 15..].to_vec(), rc.clone()].concat(), "the new document holds the turned-round fragment");
    let steps = array(&run(&mut s, "history.list", json!({"doc": array(&out, "docs")[1].clone()})), "steps");
    assert!(text(&steps.last().unwrap()["text"]).contains("reversed=yes"), "{:?}", steps.last());
}

#[test]
fn three_fragments_make_three_junctions_and_one_circle() {
    let mut s = Session::new();
    let parts = [bases_of(21, 400), bases_of(22, 500), bases_of(23, 600)];
    let docs: Vec<Value> = parts.iter().enumerate().map(|(i, p)| new_doc(&mut s, &format!("p{i}"), p)).collect();
    let out = run(&mut s, "clone.overlaps", json!({"docs": docs, "overlap": 40, "apply": true}));
    let junctions = array(&out, "junctions");
    assert_eq!(junctions.len(), 3, "{out}");
    assert_eq!(
        junctions.iter().map(|j| (j["up"].clone(), j["down"].clone())).collect::<Vec<_>>(),
        vec![(json!(1), json!(2)), (json!(2), json!(3)), (json!(3), json!(1))]
    );
    let armed = array(&out, "docs");
    let plan = run(&mut s, "clone.plan", json!({"method": "gibson", "docs": armed.clone(), "min_overlap": 30}));
    assert_eq!(array(&plan, "assemblies").len(), 1, "{plan}");
    let made = run(&mut s, "clone.run", json!({"method": "gibson", "docs": armed, "min_overlap": 30}));
    let rec = record_of(&s, &made["doc"]);
    assert_eq!(rec.topology, Topology::Circular);
    assert_eq!(rec.seq.len(), parts.iter().map(String::len).sum::<usize>());
    for p in &parts {
        assert_eq!(circular_count(&rec.seq, p.as_bytes()), 1, "each part is in the circle once");
    }
}

/// A designed overlap is tens of bases, so three of them listed in full do not fit a history line.
/// `clone.run` must then count the junctions, not refuse to make the construct.
#[test]
fn a_three_part_gibson_with_long_overlaps_is_still_recorded() {
    let mut s = Session::new();
    let parts = [bases_of(101, 400), bases_of(102, 400), bases_of(103, 400)];
    let docs: Vec<Value> = parts.iter().enumerate().map(|(i, p)| new_doc(&mut s, &format!("part{i} of a construct with a long name"), p)).collect();
    let out = run(&mut s, "clone.overlaps", json!({"docs": docs, "overlap": 80, "apply": true}));
    let armed = array(&out, "docs");
    let made = run(&mut s, "clone.run", json!({"method": "gibson", "docs": armed, "min_overlap": 60, "name": "three"}));
    let rec = record_of(&s, &made["doc"]);
    assert_eq!(rec.seq.len(), parts.iter().map(String::len).sum::<usize>());
    let steps = array(&run(&mut s, "history.list", json!({"doc": made["doc"].clone()})), "steps");
    let last = text(&steps.last().unwrap()["text"]);
    assert!(last.contains("overlaps=3 junctions"), "the junctions are counted, not listed: {last}");
    // and every written line still fits what a GenBank header holds
    let (bytes, _) = bench_life_engine::render(&rec, bench_life_engine::formats::Format::GenBank).unwrap();
    let written = String::from_utf8_lossy(&bytes).into_owned();
    assert!(written.lines().all(|l| l.chars().count() <= 200), "a line is never wrapped");
}

#[test]
fn a_linear_design_leaves_the_two_outer_ends_alone() {
    let mut s = Session::new();
    let parts = [bases_of(31, 300), bases_of(32, 300), bases_of(33, 300)];
    let docs: Vec<Value> = parts.iter().enumerate().map(|(i, p)| new_doc(&mut s, &format!("p{i}"), p)).collect();
    let out = run(&mut s, "clone.overlaps", json!({"docs": docs, "circular": false, "split": "left"}));
    assert_eq!(out["circular"], json!(false));
    assert_eq!(out["split"], json!("left"));
    let junctions = array(&out, "junctions");
    assert_eq!(junctions.len(), 2, "{out}");
    for j in &junctions {
        assert_eq!((j["from_up"].as_u64(), j["from_down"].as_u64()), (Some(30), Some(0)), "left carries it all: {j}");
    }
    let fragments = array(&out, "fragments");
    assert_eq!(fragments[0]["left_arm"], json!(""), "the first fragment's outer end: {:?}", fragments[0]);
    assert_eq!(fragments[0]["right_arm"], json!(""), "left split: the upstream fragment is not changed");
    assert_eq!(text(&fragments[1]["left_arm"]).len(), 30);
    assert_eq!(fragments[2]["right_arm"], json!(""), "the last fragment's outer end stays as it is");
}

#[test]
fn the_tailed_primers_are_the_arm_and_the_fragments_own_ends() {
    let mut s = Session::new();
    let (a, b) = (bases_of(41, 400), bases_of(42, 400));
    let (x, y) = (new_doc(&mut s, "a", &a), new_doc(&mut s, "b", &b));
    let out = run(&mut s, "clone.overlaps", json!({"docs": [x, y]}));
    let f = &array(&out, "fragments")[0];
    let primers = &f["primers"];
    for who in ["forward", "reverse"] {
        let p = &primers[who];
        assert_eq!(text(&p["oligo"]), format!("{}{}", text(&p["tail"]), text(&p["bind"])), "{p}");
        let bind = text(&p["bind"]);
        assert!((18..=30).contains(&bind.len()), "{p}");
        assert!(p["tm_bind"].as_f64().unwrap() > 40.0, "{p}");
        assert!(p["tm_full"].as_f64().unwrap() > p["tm_bind"].as_f64().unwrap(), "the tail adds bases, so the whole oligo melts higher: {p}");
    }
    // the forward primer binds the start of the fragment, the reverse one the end
    assert_eq!(text(&primers["forward"]["bind"]), a[..text(&primers["forward"]["bind"]).len()]);
    let rev_bind = text(&primers["reverse"]["bind"]);
    assert_eq!(rev_bind.as_bytes(), revcomp(&a.as_bytes()[a.len() - rev_bind.len()..]).as_slice());
    // `bind` fixes the binding length
    let out = run(&mut s, "clone.overlaps", json!({"docs": [x, y], "bind": 25}));
    assert_eq!(text(&array(&out, "fragments")[0]["primers"]["forward"]["bind"]).len(), 25);
}

// ---------- refusals ----------

#[test]
fn an_overlap_that_would_appear_more_than_twice_is_refused() {
    let mut s = Session::new();
    let a = bases_of(51, 300);
    let planted = &a[a.len() - 30..];
    let b = format!("{}{planted}{}", bases_of(52, 100), bases_of(53, 100));
    let (x, y) = (new_doc(&mut s, "a", &a), new_doc(&mut s, "b", &b));
    let why = err(&mut s, "clone.overlaps", json!({"docs": [x, y], "circular": false, "split": "left"}));
    assert!(why.contains("more than twice") && why.contains(planted), "{why}");
}

#[test]
fn an_overlap_longer_than_a_fragment_is_refused_with_its_numbers() {
    let mut s = Session::new();
    let small = new_doc(&mut s, "small", &bases_of(61, 20));
    let big = new_doc(&mut s, "big", &bases_of(62, 300));
    let why = err(&mut s, "clone.overlaps", json!({"docs": [small, big], "circular": false, "split": "left"}));
    assert!(why.contains("fragment 1 (small)") && why.contains("20 bp"), "{why}");
}

#[test]
fn the_params_the_doc_promises_are_the_params_it_takes() {
    let mut s = Session::new();
    let x = new_doc(&mut s, "a", &bases_of(71, 300));
    let y = new_doc(&mut s, "b", &bases_of(72, 300));
    let two = json!([x, y]);
    for (p, word) in [
        (json!({"docs": two, "overlap": 14}), "15 to 80"),
        (json!({"docs": two, "overlap": 81}), "15 to 80"),
        (json!({"docs": two, "overlap": 0}), "15 to 80"),
        (json!({"docs": two, "bind": 5}), "18 to 30"),
        (json!({"docs": two, "split": "middle"}), "\"half\" or \"left\""),
        (json!({"docs": two, "circular": "yes"}), "true or false"),
        (json!({"docs": []}), "at least one document"),
        (json!({"docs": [x]}), "at least two fragments"),
        (json!({"docs": [x, 9999]}), "9999"),
        (json!({"doc": 9999}), "9999"),
        (json!({"docs": [{"reverse": true}]}), "names no document"),
    ] {
        let why = err(&mut s, "clone.overlaps", p.clone());
        assert!(why.contains(word), "{p}: {why}");
    }
}

#[test]
fn a_circular_document_is_refused_because_it_has_no_ends() {
    let mut s = session(&["L09137.gb"]);
    let cassette = new_doc(&mut s, "cassette", &bases_of(81, 300));
    let why = err(&mut s, "clone.overlaps", json!({"docs": [1, cassette]}));
    assert!(why.contains("circular") && why.contains("digest.run"), "{why}");
}

#[test]
fn hostile_params_never_panic_and_never_change_a_document() {
    let mut s = session(&["L09137.gb"]);
    let a = new_doc(&mut s, "a", &bases_of(91, 300));
    let b = new_doc(&mut s, "b", &bases_of(92, 40));
    let before: Vec<Vec<u8>> = s.docs.iter().map(|d| d.record.seq.clone()).collect();
    let docs = vec![
        json!([a, b]),
        json!([a, a]),
        json!([{"doc": a, "reverse": true}, {"doc": b, "reverse": true}]),
        json!([a, b, 1]),
        json!([a, null]),
        json!(["a"]),
        json!({"doc": a}),
        json!(vec![a.clone(); 40]),
        Value::Null,
    ];
    for d in &docs {
        for overlap in [json!(null), json!(0), json!(15), json!(80), json!(u64::MAX), json!(-1), json!(1.5), json!("30")] {
            for apply in [json!(false), json!(true), json!("yes")] {
                for split in [json!(null), json!("half"), json!("left"), json!(7)] {
                    let p = json!({"docs": d, "overlap": overlap, "apply": apply, "split": split, "bind": overlap, "circular": null});
                    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| execute(&mut s, "clone.overlaps", &p).map(|_| ())));
                    assert!(r.is_ok(), "panicked on {p}");
                }
            }
        }
    }
    let after: Vec<Vec<u8>> = s.docs.iter().take(before.len()).map(|d| d.record.seq.clone()).collect();
    assert_eq!(after, before, "no run changed a document that was already open");
}
