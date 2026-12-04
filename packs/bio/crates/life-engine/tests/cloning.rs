//! Digest, clone and history commands (S3 spec §3.8) on the corpus and on synthetic parts.
//! Everything at the command boundary is 1-based.

use std::path::Path;

use bench_life_engine::bio::{self, GibsonParams, LigateParams, StepKind};
use bench_life_engine::core::{Record, Topology};
use bench_life_engine::{DocId, Session, execute};
use serde_json::{Value, json};

fn corpus(name: &str) -> Vec<u8> {
    std::fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/corpus").join(name)).unwrap()
}

/// A session holding the named corpus files, in order; the first document id is 1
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

fn doc_of(v: &Value) -> DocId {
    DocId(u32::try_from(v.as_u64().unwrap()).unwrap())
}

fn record_of(s: &Session, v: &Value) -> Record {
    s.get(doc_of(v)).unwrap().record.clone()
}

fn array(v: &Value, key: &str) -> Vec<Value> {
    v[key].as_array().cloned().unwrap_or_else(|| panic!("{key} is not a list in {v}"))
}

/// A new linear document holding `bases`, with no history block
fn new_doc(s: &mut Session, name: &str, bases: &str) -> Value {
    run(s, "file.new", json!({"name": name, "seq": bases, "topology": "linear"}))["doc"].clone()
}

// ---------- digest.fragments ----------

#[test]
fn digest_fragments_reports_the_two_lengths_and_the_spoken_ends() {
    let mut s = session(&["J01749.gb"]);
    let out = run(&mut s, "digest.fragments", json!({"enzymes": ["EcoRI", "HindIII"]}));
    let fragments = array(&out, "fragments");

    let rec = record_of(&s, &json!(1));
    let want = bio::digest(&rec, &[bio::index_of("EcoRI").unwrap(), bio::index_of("HindIII").unwrap()]).unwrap().0;
    assert_eq!(fragments.len(), want.len(), "{out}");

    for (i, (got, f)) in fragments.iter().zip(&want).enumerate() {
        assert_eq!(got["fragment"], json!(i + 1), "fragment numbers are 1-based: {got}");
        assert_eq!(got["length"], json!(f.top_strand().len()), "{got}");
        assert_eq!(got["footprint_length"], json!(f.footprint.len()), "{got}");
        // every end here is a 4-base 5' overhang, so the two lengths are never the same number
        assert_ne!(got["length"], got["footprint_length"], "a sticky fragment's two lengths differ: {got}");
        assert_eq!(got["left"]["spoken"], json!(f.left.spoken(true)), "{got}");
        assert_eq!(got["right"]["spoken"], json!(f.right.spoken(false)), "{got}");
        assert_eq!(got["left"]["kind"], json!("five_prime"), "{got}");
        assert_eq!(got["start"], json!(f.source.start + 1), "start is 1-based: {got}");
    }
    assert!(out["notices"].is_array(), "{out}");
}

#[test]
fn digest_fragments_names_an_enzyme_it_does_not_know() {
    let mut s = session(&["L09137.gb"]);
    let e = err(&mut s, "digest.fragments", json!({"enzymes": ["EcoRI", "NotAnEnzyme"]}));
    assert!(e.contains("NotAnEnzyme"), "{e}");
    // lower case is the same enzyme, not a different one
    let out = run(&mut s, "digest.fragments", json!({"enzymes": ["ecori", "hindiii"]}));
    assert_eq!(array(&out, "fragments").len(), 2, "{out}");
}

#[test]
fn digest_fragments_refuses_a_circular_record_no_enzyme_cuts() {
    let mut s = session(&["L09137.gb"]);
    let e = err(&mut s, "digest.fragments", json!({"enzymes": ["NotI"]}));
    assert!(e.contains("NotI"), "{e}");
}

// ---------- clone.plan and clone.run, restriction ----------

/// pBR322 and pUC19 cut with EcoRI and HindIII: the circle of the two big pieces
fn two_plasmids() -> Session {
    session(&["J01749.gb", "L09137.gb"])
}

fn restriction(docs: Vec<u32>) -> Value {
    json!({"method": "restriction", "docs": docs, "enzymes": ["EcoRI", "HindIII"], "circular": true})
}

#[test]
fn clone_plan_lists_the_circles_and_clone_run_opens_the_one_it_is_told_to() {
    let mut s = two_plasmids();
    let plan = run(&mut s, "clone.plan", restriction(vec![1, 2]));
    let assemblies = array(&plan, "assemblies");
    assert!(!assemblies.is_empty(), "{plan}");
    for (i, a) in assemblies.iter().enumerate() {
        assert_eq!(a["assembly"], json!(i + 1), "assembly numbers are 1-based: {a}");
        assert_eq!(a["circular"], json!(true), "{a}");
        for part in array(a, "parts") {
            assert!(part["doc"].as_u64().is_some_and(|d| d == 1 || d == 2), "a part names its document: {part}");
            assert!(part["fragment"].as_u64().is_some_and(|f| f >= 1), "fragment numbers are 1-based: {part}");
            assert!(part["length"].as_u64().is_some(), "{part}");
            assert!(part["reversed"].is_boolean(), "{part}");
        }
    }

    // the same question put to the science directly: the first assembly must be the first circle
    let (pieces, _) = fragments_of(&s, &[1, 2]);
    let want = bio::ligate(&pieces, &LigateParams { want_circular: Some(true), max_assemblies: 20 }).unwrap();
    assert_eq!(assemblies.len(), want.assemblies.len(), "{plan}");

    let before = (revision(&s, 1), revision(&s, 2));
    let made = run(&mut s, "clone.run", {
        let mut p = restriction(vec![1, 2]);
        p["assembly"] = json!(1);
        p
    });
    let rec = record_of(&s, &made["doc"]);
    assert_eq!(rec.seq, want.assemblies[0].seq, "the document is the assembly the science found");
    assert_eq!(rec.topology, Topology::Circular);
    assert_eq!(made["length"], json!(rec.seq.len()), "{made}");
    assert!(made["warnings"].is_array(), "{made}");

    // one user action: the parents are untouched and the new document has nothing to undo
    assert_eq!((revision(&s, 1), revision(&s, 2)), before, "a clone must not edit its parents");
    let doc = s.get(doc_of(&made["doc"])).unwrap();
    assert!(!doc.can_undo(), "a new document has nothing to undo");
    assert!(doc.path.is_none() && doc.dirty, "a construct is unsaved, like a PCR product");
}

#[test]
fn clone_run_with_several_assemblies_and_no_number_lists_them() {
    let mut s = two_plasmids();
    let plan = run(&mut s, "clone.plan", restriction(vec![1, 2]));
    let count = array(&plan, "assemblies").len();
    assert!(count > 1, "this case needs more than one circle: {plan}");

    let e = err(&mut s, "clone.run", restriction(vec![1, 2]));
    for n in 1..=count {
        assert!(e.contains(&format!("\"assembly\":{n}")), "the error lists assembly {n}: {e}");
    }
    assert!(e.contains("length") && e.contains("parts"), "each one with its length and parts: {e}");
    // and an assembly number nobody offered says how many there are
    let e = err(&mut s, "clone.run", {
        let mut p = restriction(vec![1, 2]);
        p["assembly"] = json!(count + 1);
        p
    });
    assert!(e.contains(&count.to_string()), "{e}");
    assert!(err(&mut s, "clone.run", json!({"method": "restriction", "docs": [1], "enzymes": ["EcoRI"], "assembly": 0}).clone()).contains("1-based"));
}

#[test]
fn clone_plan_is_an_answer_and_never_an_error_when_nothing_assembles() {
    let mut s = session(&["J01749.gb"]);
    // one fragment of a plasmid cut twice: its EcoRI end and its HindIII end cannot close on each
    // other, whichever way round it is used, so there is no circle and no chain to extend
    let cut = run(&mut s, "digest.run", json!({"enzymes": ["EcoRI", "HindIII"], "fragment": 1}));
    let plan = run(&mut s, "clone.plan", json!({"method": "restriction", "docs": [cut["doc"]], "circular": true}));
    assert_eq!(array(&plan, "assemblies").len(), 0, "{plan}");
    let reason = plan["reason"].as_str().unwrap_or_default();
    assert!(!reason.is_empty(), "an empty list comes with a reason: {plan}");
}

#[test]
fn a_gibson_that_makes_no_circle_is_a_reason_in_words_not_an_error() {
    let mut s = Session::new();
    let a = new_doc(&mut s, "pieceA", "GCCGTCAGGTCCAGCTGACGCCGGGTAACACTCTGTCCGGTTGCTTGTACACTGACGTAC");
    let b = new_doc(&mut s, "pieceB", "TTAACCGGATTAGCGGCAATCGTTTTGTCCTGGAAACCCTGGACAAAATTTTCCGGAATT");
    let plan = run(&mut s, "clone.plan", json!({"method": "gibson", "docs": [a, b]}));
    assert_eq!(array(&plan, "assemblies").len(), 0, "{plan}");
    let reason = plan["reason"].as_str().unwrap_or_default();
    // the sentence the science wrote, word for word (Ruling S3-R36)
    assert!(reason.contains("has no overlap of 20 bases or more at one of its ends"), "{reason}");
}

/// A pseudo-random run of bases, so no end or overlap repeats by accident
fn bases_of(seed: u64, n: usize) -> String {
    let mut x = seed;
    (0..n)
        .map(|_| {
            x = x.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            b"ACGT"[(x >> 33) as usize % 4] as char
        })
        .collect()
}

/// The workflow the design describes: a tailed PCR gives an insert whose ends match a vector's,
/// and Gibson closes the two into one circle (S3 spec §2 goal 3)
#[test]
fn a_tailed_pcr_product_and_a_vector_make_a_gibson_circle() {
    let mut s = Session::new();
    let vector = bases_of(1, 300);
    let template = bases_of(2, 400);
    let (x, y) = (&vector[..20], &vector[vector.len() - 20..]);
    let v = new_doc(&mut s, "vector", &vector);
    let t = new_doc(&mut s, "template", &template);
    // the insert's ends are the vector's ends: its start is the vector's end, its end the
    // reverse complement of the vector's start; the template binds at 20 bases in and 20 out
    let amplified = &template[100..300];
    let forward = format!("{y}{}", &amplified[..20]);
    let reverse = format!(
        "{}{}",
        String::from_utf8(bio::revcomp(x.as_bytes())).unwrap(),
        String::from_utf8(bio::revcomp(&amplified.as_bytes()[amplified.len() - 20..])).unwrap()
    );
    let product = run(&mut s, "pcr.run", json!({"doc": t, "forward": {"sequence": forward, "name": "gibF"}, "reverse": {"sequence": reverse, "name": "gibR"}}));
    let insert = record_of(&s, &product["doc"]);
    assert_eq!(insert.seq.len(), amplified.len() + 40, "the product is the amplified part and both tails");

    let plan = run(&mut s, "clone.plan", json!({"method": "gibson", "docs": [v, product["doc"].clone()]}));
    let found = array(&plan, "assemblies");
    assert_eq!(found.len(), 1, "{plan}");
    assert_eq!(found[0]["circular"], true, "{plan}");
    // the two 20-base overlaps are shared: the circle is the vector plus the amplified part
    assert_eq!(found[0]["length"].as_u64(), Some((vector.len() + amplified.len()) as u64), "{plan}");

    let made = run(&mut s, "clone.run", json!({"method": "gibson", "docs": [v, product["doc"].clone()]}));
    let rec = record_of(&s, &made["doc"]);
    assert_eq!(rec.topology, Topology::Circular);
    assert_eq!(rec.seq.len(), vector.len() + amplified.len());
}

#[test]
fn a_gibson_circle_opens_as_a_document() {
    let mut s = Session::new();
    let (first, second) = gibson_pieces();
    let a = new_doc(&mut s, "pieceA", &first);
    let b = new_doc(&mut s, "pieceB", &second);
    let plan = run(&mut s, "clone.plan", json!({"method": "gibson", "docs": [a, b]}));
    assert_eq!(array(&plan, "assemblies").len(), 1, "{plan}");

    let made = run(&mut s, "clone.run", json!({"method": "gibson", "docs": [a, b], "name": "gib"}));
    let rec = record_of(&s, &made["doc"]);
    let pieces: Vec<bio::Fragment> = [&first, &second].iter().map(|b| bio::fragment_of_record(&linear("x", b)).unwrap()).collect();
    let want = bio::gibson(&pieces, &GibsonParams::default()).unwrap();
    assert_eq!(rec.seq, want.assemblies[0].seq);
    assert_eq!(rec.topology, Topology::Circular);
    assert_eq!(rec.name, "gib");
    assert_eq!(bio::History::of_record(&rec).steps.last().map(|s| s.kind), Some(StepKind::Gibson), "{:?}", rec.header.blocks);
}

#[test]
fn a_golden_gate_circle_leaves_the_backbones_out_and_opens_as_a_document() {
    let mut s = Session::new();
    let (a, b) = golden_gate_parts();
    let one = new_doc(&mut s, "partA", &a);
    let two = new_doc(&mut s, "partB", &b);
    let plan = run(&mut s, "clone.plan", json!({"method": "golden_gate", "docs": [one, two], "enzymes": ["BsaI"]}));
    let assemblies = array(&plan, "assemblies");
    assert_eq!(assemblies.len(), 1, "{plan}");
    assert_eq!(array(&assemblies[0], "parts").len(), 2, "the two backbones were left out: {plan}");
    assert!(array(&plan, "notices").iter().any(|n| n.as_str().unwrap_or_default().contains("BsaI site")), "{plan}");

    let made = run(&mut s, "clone.run", json!({"method": "golden_gate", "docs": [one, two], "enzymes": ["BsaI"]}));
    let rec = record_of(&s, &made["doc"]);
    let want = bio::golden_gate(&[linear("partA", &a), linear("partB", &b)], bio::index_of("BsaI").unwrap(), 20).unwrap();
    assert_eq!(rec.seq, want.assemblies[0].seq);
    assert_eq!(rec.topology, Topology::Circular);
    assert_eq!(bio::History::of_record(&rec).steps.last().map(|s| s.kind), Some(StepKind::GoldenGate));
}

#[test]
fn golden_gate_refuses_an_enzyme_that_cuts_inside_its_own_site() {
    let mut s = Session::new();
    let (a, b) = golden_gate_parts();
    let one = new_doc(&mut s, "partA", &a);
    let two = new_doc(&mut s, "partB", &b);
    let e = err(&mut s, "clone.plan", json!({"method": "golden_gate", "docs": [one, two], "enzymes": ["EcoRI"]}));
    assert!(e.contains("EcoRI") && e.contains("outside"), "{e}");
    let e = err(&mut s, "clone.plan", json!({"method": "golden_gate", "docs": [one, two], "enzymes": ["BsaI", "BsmBI"]}));
    assert!(e.contains("one"), "Golden Gate takes one enzyme: {e}");
}

// ---------- digest.run and the ends it records ----------

#[test]
fn digest_run_opens_a_fragment_and_records_its_ends() {
    let mut s = session(&["J01749.gb"]);
    let several = err(&mut s, "digest.run", json!({"enzymes": ["EcoRI", "HindIII"]}));
    assert!(several.contains("fragment"), "several fragments and no choice: {several}");

    let made = run(&mut s, "digest.run", json!({"enzymes": ["EcoRI", "HindIII"], "fragment": 1}));
    let rec = record_of(&s, &made["doc"]);
    let rec0 = record_of(&s, &json!(1));
    let want = bio::digest(&rec0, &[bio::index_of("EcoRI").unwrap(), bio::index_of("HindIII").unwrap()]).unwrap().0;
    assert_eq!(rec.seq, want[0].footprint, "the document holds the footprint, overhangs and all");
    assert_eq!(made["length"], json!(rec.seq.len()), "{made}");
    assert_eq!(rec.topology, Topology::Linear);

    let steps = bio::History::of_record(&rec).steps;
    let last = steps.last().unwrap();
    assert_eq!(last.kind, StepKind::Digest);
    let key = |k: &str| last.keys.iter().find(|(a, _)| a == k).map(|(_, v)| v.clone());
    assert_eq!(key("enzymes").as_deref(), Some("EcoRI,HindIII"));
    assert_eq!(key("fragment").as_deref(), Some("1"));
    assert_eq!(key("of").as_deref(), Some(want.len().to_string().as_str()));
    assert_eq!(key("parent").as_deref(), Some(rec0.name.as_str()));
    assert_eq!(key("fp"), Some(bio::fingerprint(&rec0.seq, rec0.topology)));
    // the two overhangs, each as "<5 or 3>:<the bases as the fragment holds them>", so clone.plan
    // can read them back (spec §3.8's example is `ends="5:AATT,5:AGCT"`)
    let ends = key("ends").unwrap_or_default();
    let written = |e: &bio::End| format!("5:{}", String::from_utf8_lossy(&e.bases));
    assert_eq!(ends, format!("{},{}", written(&want[0].left), written(&want[0].right)), "{ends}");
    // the bases keep the parent file's case, which is lower case in this record
    assert!(["5:AATT,5:AGCT", "5:AGCT,5:AATT"].contains(&ends.to_ascii_uppercase().as_str()), "an EcoRI end and a HindIII end: {ends}");
}

#[test]
fn a_fragment_opened_as_a_document_keeps_its_sticky_ends_as_clone_input() {
    // pUC19 cut with EcoRI and HindIII and put back together, both ways round
    let mut s = session(&["L09137.gb"]);
    let in_place = run(&mut s, "clone.run", json!({"method": "restriction", "docs": [1], "enzymes": ["EcoRI", "HindIII"], "circular": true, "assembly": 1}));
    let wanted = record_of(&s, &in_place["doc"]).seq;
    assert_eq!(wanted.len(), 2686, "the plasmid comes back whole");

    // the two fragments opened as documents first, then joined with no enzymes at all: only the
    // ends their histories record can tell the science where they fit
    let mut docs = Vec::new();
    for fragment in 1..=2 {
        docs.push(run(&mut s, "digest.run", json!({"doc": 1, "enzymes": ["EcoRI", "HindIII"], "fragment": fragment}))["doc"].clone());
    }
    let plan = run(&mut s, "clone.plan", json!({"method": "restriction", "docs": docs, "circular": true}));
    let assemblies = array(&plan, "assemblies");
    assert_eq!(assemblies.len(), 1, "an EcoRI end fits an EcoRI end and nothing else: {plan}");
    assert!(array(&plan, "notices").is_empty(), "nothing here is blunt: {plan}");

    let made = run(&mut s, "clone.run", json!({"method": "restriction", "docs": docs, "circular": true, "assembly": 1}));
    let got = record_of(&s, &made["doc"]).seq;
    assert_eq!(got.len(), wanted.len());
    let twice = [got.clone(), got].concat();
    assert!(twice.windows(wanted.len()).any(|w| w == wanted.as_slice()), "the same circle as cutting in place");
}

#[test]
fn every_command_that_cuts_a_fragment_document_sees_the_ends_it_recorded() {
    // pUC19's big EcoRI-HindIII piece, opened as a document
    let mut s = session(&["L09137.gb"]);
    let big = run(&mut s, "digest.run", json!({"enzymes": ["EcoRI", "HindIII"], "fragment": 2}))["doc"].clone();

    // reading it again with the same enzymes finds no site left, and must still not call it blunt
    let out = run(&mut s, "digest.fragments", json!({"doc": big, "enzymes": ["EcoRI", "HindIII"]}));
    let fragments = array(&out, "fragments");
    assert_eq!(fragments.len(), 1, "{out}");
    assert_eq!(fragments[0]["left"]["kind"], json!("five_prime"), "{out}");
    assert_eq!(fragments[0]["right"]["kind"], json!("five_prime"), "{out}");

    // and cutting it with a third enzyme keeps those ends on the outer pieces, which is what the
    // history of each piece must then say
    let out = run(&mut s, "digest.fragments", json!({"doc": big, "enzymes": ["AatII"]}));
    let fragments = array(&out, "fragments");
    assert_eq!(fragments.len(), 2, "AatII cuts pUC19's big piece once: {out}");
    // the outer pieces keep the ends the first digest made, not blunt ones
    assert_eq!(fragments[0]["left"]["kind"], json!("five_prime"), "{out}");
    assert_eq!(fragments[1]["right"]["kind"], json!("five_prime"), "{out}");
    let bases = |f: &Value, side: &str| f[side]["bases"].as_str().unwrap_or_default().to_ascii_uppercase();
    assert_eq!([bases(&fragments[0], "left"), bases(&fragments[1], "right")], ["AGCT", "AATT"], "{out}");
    let piece = run(&mut s, "digest.run", json!({"doc": big, "enzymes": ["AatII"], "fragment": 1}));
    let steps = bio::History::of_record(&record_of(&s, &piece["doc"])).steps;
    let ends = steps.last().and_then(|st| st.keys.iter().find(|(k, _)| k == "ends")).map(|(_, v)| v.to_ascii_uppercase()).unwrap_or_default();
    assert!(ends.starts_with("5:AATT") || ends.starts_with("5:AGCT"), "the inherited end, not blunt: {ends}");
}

#[test]
fn a_document_with_no_recorded_ends_is_blunt_and_says_so() {
    let mut s = session(&["L09137.gb"]);
    let in_place = run(&mut s, "clone.run", json!({"method": "restriction", "docs": [1], "enzymes": ["EcoRI", "HindIII"], "circular": true, "assembly": 1}));
    let sticky = record_of(&s, &in_place["doc"]).seq.len();

    // the same two fragments, opened as plain documents: nothing says where they were cut
    let mut docs = Vec::new();
    for fragment in 1..=2 {
        let made = run(&mut s, "digest.run", json!({"doc": 1, "enzymes": ["EcoRI", "HindIII"], "fragment": fragment}));
        let bases = String::from_utf8(record_of(&s, &made["doc"]).seq).unwrap();
        docs.push(new_doc(&mut s, "bare", &bases));
    }
    let plan = run(&mut s, "clone.plan", json!({"method": "restriction", "docs": docs, "circular": true}));
    let notices = array(&plan, "notices");
    assert_eq!(notices.len(), 2, "one per document with no ends: {plan}");
    assert!(notices[0].as_str().unwrap_or_default().contains("blunt"), "{notices:?}");
    // blunt ends still join, but they keep both copies of what the overhangs shared: 4 bases at
    // each of the two junctions. A circle 8 bp too long is the wrong construct the ends prevent.
    let both = array(&plan, "assemblies").into_iter().find(|a| array(a, "parts").len() == 2).unwrap_or_else(|| panic!("{plan}"));
    assert_eq!(both["length"], json!(sticky + 8), "{both}");
}

#[test]
fn a_recorded_end_that_is_not_the_bases_at_the_edge_is_refused_with_a_notice() {
    // the `ends` key comes out of a GenBank comment anyone may have edited, and `join` trims a
    // junction by its length without ever looking at the bases, so a recorded end nobody checked
    // would give a wrongly trimmed sequence and a junction annotated with bases that are not there
    let truthful = format!("5:{},5:{}", &FRAGMENT_BASES[..4], &FRAGMENT_BASES[FRAGMENT_BASES.len() - 4..]);
    for (ends, kept) in [(truthful.as_str(), true), ("5:tttt,5:aaaa", false), ("5:cgaa,5:cgaa", false)] {
        let mut s = Session::new();
        s.open_bytes("frag.gb", recorded_fragment(ends).as_bytes()).unwrap();
        let out = run(&mut s, "digest.fragments", json!({"enzymes": ["NotI"]}));
        let fragments = array(&out, "fragments");
        assert_eq!(fragments.len(), 1, "{ends}: {out}");
        let end = &fragments[0]["left"];
        if kept {
            assert_eq!(end["kind"], json!("five_prime"), "{ends}: {out}");
            assert!(array(&out, "notices").is_empty(), "{ends}: {out}");
        } else {
            assert_eq!(end["kind"], json!("blunt"), "{ends}: {out}");
            assert_eq!(end["cut"], json!(false), "{ends}: {out}");
            let notices = array(&out, "notices");
            assert!(notices.iter().any(|n| n.as_str().unwrap_or_default().contains("not the bases at the edge")), "{ends}: {out}");
        }
    }
    // an end longer than the piece it is on: the one `top_strand()` would swallow without a word
    let mut s = Session::new();
    let long = format!("5:{FRAGMENT_BASES},5:cgaa");
    s.open_bytes("frag.gb", recorded_fragment(&long).as_bytes()).unwrap();
    let out = run(&mut s, "digest.fragments", json!({"enzymes": ["NotI"]}));
    assert_eq!(array(&out, "fragments")[0]["length"], json!(FRAGMENT_BASES.len()), "{out}");
    assert!(!array(&out, "notices").is_empty(), "{out}");
}

#[test]
fn an_edit_that_changes_no_base_keeps_a_fragments_ends_and_one_that_does_loses_them() {
    let mut s = session(&["L09137.gb"]);
    let mut docs = Vec::new();
    for fragment in 1..=2 {
        docs.push(run(&mut s, "digest.run", json!({"doc": 1, "enzymes": ["EcoRI", "HindIII"], "fragment": fragment}))["doc"].clone());
    }
    // a label is not a molecule: the ends stand
    run(&mut s, "feature.add", json!({"doc": docs[0], "start": 5, "end": 20, "name": "tag"}));
    let plan = run(&mut s, "clone.plan", json!({"method": "restriction", "docs": docs, "circular": true}));
    assert_eq!(array(&plan, "assemblies").len(), 1, "an annotated part still fits: {plan}");
    assert!(array(&plan, "notices").is_empty(), "{plan}");

    // a changed base may have been the overhang, so nobody knows the ends any more. Taking them as
    // blunt would still join other blunt ends and build a plasmid the bench cannot make.
    run(&mut s, "seq.insert", json!({"doc": docs[0], "at": 5, "bases": "A"}));
    for (id, p) in [
        ("clone.plan", json!({"method": "restriction", "docs": docs, "circular": true})),
        ("digest.run", json!({"doc": docs[0], "enzymes": ["AatII"], "fragment": 1})),
    ] {
        let e = err(&mut s, id, p);
        assert!(e.contains("cut it again"), "{id}: {e}");
    }
    let out = run(&mut s, "digest.fragments", json!({"doc": docs[0], "enzymes": ["AatII"]}));
    assert!(array(&out, "notices").iter().any(|n| n.as_str().unwrap_or_default().contains("no longer known")), "{out}");

    // undo puts the bases, the history and the ends back together
    run(&mut s, "edit.undo", json!({"doc": docs[0]}));
    let plan = run(&mut s, "clone.plan", json!({"method": "restriction", "docs": docs, "circular": true}));
    assert_eq!(array(&plan, "assemblies").len(), 1, "{plan}");
}

#[test]
fn clone_run_tells_the_caller_what_it_left_out() {
    let mut s = session(&["L09137.gb"]);
    let mut docs = Vec::new();
    for fragment in 1..=2 {
        let made = run(&mut s, "digest.run", json!({"doc": 1, "enzymes": ["EcoRI", "HindIII"], "fragment": fragment}));
        let bases = String::from_utf8(record_of(&s, &made["doc"]).seq).unwrap();
        docs.push(new_doc(&mut s, &format!("bare{fragment}"), &bases));
    }
    let made = run(&mut s, "clone.run", json!({"method": "restriction", "docs": docs, "circular": true, "assembly": 1}));
    let warnings = array(&made, "warnings");
    let blunt: Vec<&str> =
        warnings.iter().filter(|w| w["kind"] == json!("notice")).filter_map(|w| w["message"].as_str()).filter(|m| m.contains("blunt")).collect();
    assert_eq!(blunt.len(), 2, "the command that makes the construct says it too, not only the plan: {made}");
    assert!(warnings.iter().all(|w| w["feature"].is_null() || w["kind"] != json!("notice")), "{made}");
    assert!(s.log.iter().any(|l| l.contains("blunt")), "and the console: {:?}", s.log);
}

#[test]
fn a_minimum_overlap_outside_the_range_is_refused_not_quietly_clamped() {
    let mut s = Session::new();
    let (first, second) = gibson_pieces();
    let a = new_doc(&mut s, "pieceA", &first);
    let b = new_doc(&mut s, "pieceB", &second);
    // the top of the range is the longest overlap `clone.overlaps` may design, so a design this
    // app makes is always one this app can join
    for n in [0, 1, 9, 81, 1000] {
        let e = err(&mut s, "clone.plan", json!({"method": "gibson", "docs": [a, b], "min_overlap": n}));
        assert!(e.contains("10 to 80"), "{n}: {e}");
    }
    for n in [10, 20, 60, 80] {
        run(&mut s, "clone.plan", json!({"method": "gibson", "docs": [a, b], "min_overlap": n}));
    }
}

#[test]
fn a_clone_names_the_document_it_cannot_find_before_the_assembly_number() {
    let mut s = session(&["L09137.gb"]);
    for p in [json!({"doc": 9999, "assembly": 0}), json!({"docs": [9999], "assembly": 0, "method": "restriction"})] {
        let e = err(&mut s, "clone.run", p.clone());
        assert!(e.contains("9999"), "{p}: {e}");
    }
}

// ---------- history.list and history.check ----------

#[test]
fn history_list_shows_pcr_then_digest_then_ligate_with_their_references() {
    let mut s = session(&["L09137.gb"]);
    let steps = pcr_digest_ligate(&mut s);
    let kinds: Vec<&str> = steps.iter().map(|s| s["kind"].as_str().unwrap_or_default()).collect();
    assert!(kinds.contains(&"pcr"), "{kinds:?}");
    assert_eq!(kinds.last(), Some(&"ligate"), "{kinds:?}");
    for (i, step) in steps.iter().enumerate() {
        assert_eq!(step["step"], json!(i + 1), "step numbers are 1-based: {step}");
        assert!(step["text"].as_str().is_some_and(|t| !t.is_empty()), "{step}");
        for r in step["refs"].as_array().cloned().unwrap_or_default() {
            let r = r.as_u64().unwrap_or_default() as usize;
            assert!(r >= 1 && r < i + 1, "a reference points at an earlier step, 1-based: {step}");
        }
    }
    let last = steps.last().unwrap();
    assert!(!array(last, "refs").is_empty(), "the join names the steps it used: {last}");
}

#[test]
fn history_check_matches_the_open_parents_until_one_of_them_changes() {
    let mut s = session(&["J01749.gb"]);
    let made = run(&mut s, "digest.run", json!({"enzymes": ["EcoRI", "HindIII"], "fragment": 1}));
    let check = run(&mut s, "history.check", json!({"doc": made["doc"]}));
    let parents = array(&check, "parents");
    assert_eq!(parents.len(), 1, "{check}");
    assert_eq!(parents[0]["record"], json!(record_of(&s, &json!(1)).name));
    assert_eq!(parents[0]["matches"], json!(true), "{check}");
    assert!(parents[0]["fingerprint"].as_str().is_some_and(|f| f.len() == 8), "{check}");

    run(&mut s, "seq.insert", json!({"doc": 1, "at": 1, "bases": "G"}));
    let check = run(&mut s, "history.check", json!({"doc": made["doc"]}));
    assert_eq!(array(&check, "parents")[0]["matches"], json!(false), "a changed parent no longer matches: {check}");
    assert_eq!(array(&check, "parents")[0]["open"], json!(true), "the parent is open under its name: {check}");
}

#[test]
fn a_construct_that_is_a_rotation_of_its_parent_still_sees_the_parent_change() {
    // cut a plasmid once and religate it: the construct is its parent with the origin moved, and
    // the fingerprint ignores where a circle's origin is, so a check that compares the recorded
    // fingerprint against *every* open document finds the construct vouching for its own parent —
    // and `matches` would stay true whatever happened to the parent. The parent is matched by
    // name, and the document being checked is never one of its own candidates.
    let mut s = Session::new();
    let bases = "GAATTCACGTACGTACGTACGTACGTACGTACGTACGTAC";
    let parent = run(&mut s, "file.new", json!({"name": "pRing", "seq": bases, "topology": "circular"}))["doc"].clone();
    let made = run(&mut s, "clone.run", json!({"method": "restriction", "docs": [parent.clone()], "enzymes": ["EcoRI"], "circular": true}));
    assert_eq!(made["length"], json!(bases.len()), "a cut-once religation is the plasmid again: {made}");
    // the construct carries no name of its own, so it is called after its only parent
    assert_eq!(record_of(&s, &made["doc"]).name, record_of(&s, &parent).name, "the default name is the parent's");

    run(&mut s, "seq.insert", json!({"doc": parent, "at": 20, "bases": "TTTT"}));
    let check = run(&mut s, "history.check", json!({"doc": made["doc"]}));
    let parents = array(&check, "parents");
    assert_eq!(parents.len(), 1, "{check}");
    assert_eq!(parents[0]["open"], json!(true), "{check}");
    assert_eq!(parents[0]["matches"], json!(false), "the parent changed, and the construct may not vouch for it: {check}");
}

#[test]
fn a_linear_construct_keeps_the_sticky_ends_it_was_made_with() {
    // an open chain is only ever returned when its two outer ends do **not** fit each other, so
    // those two ends are sticky and nothing else writes them down: `ends` on the joining step
    // holds the junction bases, and `recorded_ends` reads an `ends` key only off a digest step.
    // Unrecorded, the chain came back blunt at both ends — and blunt fits blunt, so it closed into
    // a circle the bench cannot make.
    let mut s = session(&["J01749.gb"]);
    // two neighbouring fragments of a three-enzyme digest, opened as documents: joined at the
    // HindIII end they share, the chain's outer ends are an EcoRI one and a BamHI one, which do
    // not fit each other, so the chain stays open
    let cut = json!({"doc": 1, "enzymes": ["EcoRI", "HindIII", "BamHI"]});
    assert_eq!(array(&run(&mut s, "digest.fragments", cut.clone()), "fragments").len(), 3, "pBR322 has one site for each of the three");
    let mut opened = Vec::new();
    for number in [1, 2] {
        let mut one = cut.clone();
        one["fragment"] = json!(number);
        opened.push(run(&mut s, "digest.run", one)["doc"].clone());
    }
    let params = json!({"method": "restriction", "docs": opened, "circular": false});
    let plan = run(&mut s, "clone.plan", params.clone());
    assert!(!array(&plan, "assemblies").is_empty(), "the two pieces make an open chain: {plan}");
    let mut with_pick = params.clone();
    with_pick["assembly"] = json!(1);
    let made = run(&mut s, "clone.run", with_pick);
    assert_eq!(record_of(&s, &made["doc"]).topology, Topology::Linear, "an open chain");

    let steps = array(&run(&mut s, "history.list", json!({"doc": made["doc"]})), "steps");
    let last = steps.last().cloned().unwrap_or_default();
    let text = last["text"].as_str().unwrap_or_default();
    assert!(text.contains("outer=5:"), "the joining step writes the construct's own two ends down: {last}");

    let again = run(&mut s, "clone.plan", json!({"method": "restriction", "docs": [made["doc"]], "circular": true}));
    let notices: Vec<String> = array(&again, "notices").iter().map(std::string::ToString::to_string).collect();
    assert!(!notices.iter().any(|n| n.contains("blunt")), "its ends were written down, so nothing is taken as blunt: {notices:?}");
    assert!(array(&again, "assemblies").is_empty(), "the two sticky ends do not fit each other, so there is no circle: {again}");
    assert!(again["reason"].is_string(), "and no construct is an answer in words: {again}");

    // and an edit to the bases loses them again, which is the safe direction
    run(&mut s, "seq.insert", json!({"doc": made["doc"], "at": 1, "bases": "GGG"}));
    let e = err(&mut s, "clone.plan", json!({"method": "restriction", "docs": [made["doc"]], "circular": true}));
    assert!(e.contains("no longer known"), "{e}");
}

#[test]
fn history_list_on_a_file_lifecraft_did_not_make_is_empty() {
    let mut s = session(&["J01749.gb"]);
    let out = run(&mut s, "history.list", json!({}));
    assert_eq!(array(&out, "steps").len(), 0, "{out}");
    assert_eq!(array(&run(&mut s, "history.check", json!({})), "parents").len(), 0);
}

#[test]
fn an_edit_writes_no_history_block_into_a_file_lifecraft_did_not_make() {
    let mut s = session(&["J01749.gb"]);
    run(&mut s, "seq.insert", json!({"at": 1, "bases": "GGG"}));
    run(&mut s, "seq.topology", json!({"circular": false}));
    assert!(!bio::History::has_block(&record_of(&s, &json!(1))), "no COMMENT was injected into someone else's file");
}

#[test]
fn an_edit_to_a_construct_is_recorded_in_its_history() {
    let mut s = session(&["J01749.gb"]);
    let made = run(&mut s, "digest.run", json!({"enzymes": ["EcoRI", "HindIII"], "fragment": 1}));
    let before = bio::History::of_record(&record_of(&s, &made["doc"])).steps.len();
    run(&mut s, "seq.insert", json!({"doc": made["doc"], "at": 5, "bases": "ACGTAC"}));
    let steps = bio::History::of_record(&record_of(&s, &made["doc"])).steps;
    assert_eq!(steps.len(), before + 1, "{steps:#?}");
    let last = steps.last().unwrap();
    assert_eq!(last.kind, StepKind::Edit);
    let key = |k: &str| last.keys.iter().find(|(a, _)| a == k).map(|(_, v)| v.clone());
    assert_eq!(key("kind").as_deref(), Some("insert"));
    assert_eq!(key("at").as_deref(), Some("5"), "the position a researcher reads, 1-based: {last:?}");
    assert_eq!(key("len").as_deref(), Some("6"));

    // and undo puts the history back with the bases
    run(&mut s, "edit.undo", json!({"doc": made["doc"]}));
    assert_eq!(bio::History::of_record(&record_of(&s, &made["doc"])).steps.len(), before, "one undo step covers both");
}

// ---------- Review Focus 2: a junction across the origin survives a save ----------

#[test]
fn a_construct_whose_junction_sits_across_the_origin_survives_a_save_and_reopen() {
    let mut s = two_plasmids();
    let made = run(&mut s, "clone.run", {
        let mut p = restriction(vec![1, 2]);
        p["assembly"] = json!(1);
        p
    });
    let rec = record_of(&s, &made["doc"]);
    // the join that closes a circle sits at the origin
    assert!(rec.features.iter().any(|f| f.label().contains("junction") && f.location.spans.len() == 2), "{:#?}", rec.features);

    let (bytes, _) = bench_life_engine::render(&rec, bench_life_engine::formats::Format::GenBank).unwrap();
    let back = bench_life_engine::formats::read(&bytes, "construct.gb").unwrap();
    let reopened = &back.records[0];
    assert_eq!(reopened.seq, rec.seq);
    assert_eq!(reopened.topology, Topology::Circular);
    assert_eq!(bio::History::of_record(reopened), bio::History::of_record(&rec), "the history reads back the same");
    let wrapping = |r: &Record| r.features.iter().filter(|f| f.label().contains("junction")).map(|f| f.location.spans.clone()).collect::<Vec<_>>();
    assert_eq!(wrapping(reopened), wrapping(&rec), "the wrapping junction reads back the same");
}

// ---------- caps and hostile parameters ----------

#[test]
fn twenty_fragments_that_all_fit_each_other_answer_without_hanging() {
    let mut s = Session::new();
    let docs: Vec<Value> = (0..bio::MAX_LIGATE_INPUT).map(|i| new_doc(&mut s, &format!("blunt{i}"), "ACGTACGTACGTACGTACGT")).collect();
    let start = std::time::Instant::now();
    let plan = run(&mut s, "clone.plan", json!({"method": "restriction", "docs": docs, "circular": true}));
    assert!(start.elapsed() < std::time::Duration::from_secs(30), "{:?}", start.elapsed());
    assert!(plan["more"].as_bool().unwrap_or(false) || !array(&plan, "assemblies").is_empty(), "{plan}");

    let one_more: Vec<Value> = docs.iter().cloned().chain([new_doc(&mut s, "blunt20", "ACGTACGTACGTACGTACGT")]).collect();
    let e = err(&mut s, "clone.plan", json!({"method": "restriction", "docs": one_more, "circular": true}));
    assert!(e.contains(&bio::MAX_LIGATE_INPUT.to_string()), "{e}");
}

#[test]
fn a_construct_of_many_parts_does_not_outgrow_a_history_line() {
    // a step line is never wrapped and a GenBank header line holds 200 characters, so past a dozen
    // parts the joining step says how many steps it used instead of naming each one
    let mut s = Session::new();
    let mut docs = Vec::new();
    for i in 0..14u32 {
        // each piece different, so each brings its own history in rather than its neighbour's
        let tail: String = (0..4).map(|k| ['A', 'C', 'G', 'T'][(i as usize >> (2 * k)) & 3]).collect();
        let blunt = new_doc(&mut s, &format!("piece{i}"), &format!("ACGTACGTACGTACGT{tail}"));
        // no NotI site in it, so the whole piece comes back as one blunt fragment with a history
        docs.push(run(&mut s, "digest.run", json!({"doc": blunt, "enzymes": ["NotI"], "fragment": 1}))["doc"].clone());
    }
    let made = run(&mut s, "clone.run", json!({"method": "restriction", "docs": docs, "circular": true, "assembly": 1}));
    let steps = array(&run(&mut s, "history.list", json!({"doc": made["doc"]})), "steps");
    let last = steps.last().unwrap();
    assert_eq!(last["kind"], json!("ligate"), "{last}");
    assert!(last["text"].as_str().unwrap_or_default().contains("earlier steps"), "{last}");
    assert!(array(last, "refs").is_empty(), "{last}");
}

#[test]
fn every_new_command_answers_hostile_parameters_without_a_panic() {
    let ids = ["digest.fragments", "digest.run", "clone.plan", "clone.run", "history.list", "history.check"];
    let values = [
        json!(null),
        json!(""),
        json!("ecori"),
        json!("ACGTNRYKM"),
        json!(-1),
        json!(0),
        json!(u64::MAX),
        json!(1e300),
        json!("x".repeat(5000)),
        json!([]),
        json!(["", null, 7]),
        json!({}),
        json!(true),
    ];
    let keys = ["doc", "docs", "enzymes", "fragment", "method", "assembly", "min_overlap", "circular", "name"];
    for id in ids {
        for key in keys {
            for v in &values {
                let mut s = session(&["L09137.gb"]);
                let p = json!({ key: v.clone() });
                let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| execute(&mut s, id, &p).map(|_| ())));
                assert!(r.is_ok(), "{id} panicked on {p}");
                if let Ok(Err(e)) = r {
                    let text = e.to_string();
                    assert!(text.contains(id) || text.contains("document"), "{id} on {p}: {text}");
                }
            }
        }
    }
}

// ---------- helpers ----------

fn revision(s: &Session, doc: u32) -> u64 {
    s.get(DocId(doc)).unwrap().revision
}

/// The bases of the hand-written fragment document [`recorded_fragment`] makes
const FRAGMENT_BASES: &str = "aattcgatcgatcgatcgatcgatcgatcgatcgatcgaa";

/// A GenBank fragment document whose history records `ends`, written by hand: the `ends` key lives
/// in a COMMENT anyone may have edited, so it is input like any other
fn recorded_fragment(ends: &str) -> String {
    format!(
        "LOCUS       frag                      {len} bp    DNA     linear   UNA 01-JAN-2026\n\
         COMMENT     LifeCraft construct history 1\n\
         {indent}1 digest parent=\"parent\" fp=\"00000000\" enzymes=\"EcoRI\" fragment=1 of=2 ends=\"{ends}\"\n\
         FEATURES             Location/Qualifiers\n\
         ORIGIN\n\
         {spaces}1 {bases}\n\
         //\n",
        len = FRAGMENT_BASES.len(),
        indent = " ".repeat(12),
        spaces = " ".repeat(8),
        bases = FRAGMENT_BASES,
    )
}

fn linear(name: &str, bases: &str) -> Record {
    Record { name: name.to_string(), seq: bases.as_bytes().to_vec(), topology: Topology::Linear, ..Record::default() }
}

/// Every fragment of the named documents, cut with EcoRI and HindIII, in document order
fn fragments_of(s: &Session, docs: &[u32]) -> (Vec<bio::Fragment>, Vec<u32>) {
    let which = [bio::index_of("EcoRI").unwrap(), bio::index_of("HindIII").unwrap()];
    let mut out = Vec::new();
    let mut from = Vec::new();
    for &d in docs {
        for f in bio::digest(&s.get(DocId(d)).unwrap().record, &which).unwrap().0 {
            out.push(f);
            from.push(d);
        }
    }
    (out, from)
}

/// Two pieces that share a 20-base overlap at each junction, so they make one circle
fn gibson_pieces() -> (String, String) {
    const WARM: &str = "GCCGTCAGGTCCAGCTGACG";
    const COLD: &str = "CATGGTAATTCCAGTTAGCC";
    const BODY_A: &str = "CCGGGTAACACTCTGTCCGGTTGCTTGTACACTGACGTAC";
    const BODY_B: &str = "GTCCAGGGTTTCCAGGACAAAACGATTGCCGCTAATCCGA";
    (format!("{WARM}{BODY_A}{COLD}"), format!("{COLD}{BODY_B}{WARM}"))
}

/// Two BsaI part plasmids whose inserts carry the overhangs `ACGA` and `GTCC`, so the two inserts
/// make one circle and the two backbone pieces still hold a BsaI site and are left out
fn golden_gate_parts() -> (String, String) {
    // GGTCTC N ^NNNN : the four bases after the spacer are the 5' overhang
    let part = |left: &str, body: &str, right: &str| format!("TTATTATTAT GGTCTC A {left}{body}{right} T GAGACC TTATTATTAT").replace(' ', "");
    const BODY_A: &str = "CCGGGTAACACTCTGTCCGGTTGCTTGTACACTGACGTAC";
    const BODY_B: &str = "TTCCAGGGTTTCCAGGACAAAACGATTGCCGCTAATCCGA";
    (part("ACGA", BODY_A, "GTCC"), part("GTCC", BODY_B, "ACGA"))
}

/// Amplify pUC19's polylinker, cut the EcoRI–HindIII piece out of the product, and ligate it back
/// into pUC19 cut with the same two enzymes; the construct's history, as `history.list` gives it
fn pcr_digest_ligate(s: &mut Session) -> Vec<Value> {
    let rec = s.get(DocId(1)).unwrap().record.clone();
    let site = |q: &str| bio::find_dna(&rec.seq, rec.topology, q).unwrap()[0].start;
    let (lo, hi) = (site("GAATTC").min(site("AAGCTT")), site("GAATTC").max(site("AAGCTT")) + 6);
    let bases = |from: usize, to: usize| String::from_utf8(rec.seq[from..to].to_vec()).unwrap();
    let forward = bases(lo - 60, lo - 40);
    let reverse = String::from_utf8(bio::revcomp(&rec.seq[hi + 40..hi + 60])).unwrap();

    let product = run(s, "pcr.run", json!({"doc": 1, "forward": {"sequence": forward, "name": "polyF"}, "reverse": {"sequence": reverse, "name": "polyR"}}));
    let cut = run(s, "digest.run", json!({"doc": product["doc"], "enzymes": ["EcoRI", "HindIII"], "fragment": 2}));
    let docs = json!([cut["doc"].clone(), json!(1)]);
    let made = run(s, "clone.run", json!({"method": "restriction", "docs": docs, "enzymes": ["EcoRI", "HindIII"], "circular": true, "assembly": 1}));
    array(&run(s, "history.list", json!({"doc": made["doc"]})), "steps")
}

// ---------- gel.lanes ----------

#[test]
fn gel_lanes_draws_a_digest_from_its_lengths() {
    let mut s = session(&["J01749.gb"]);
    let cut = run(&mut s, "digest.fragments", json!({"enzymes": ["EcoRI", "HindIII"]}));
    let lengths: Vec<u64> = cut["fragments"].as_array().unwrap().iter().map(|f| f["length"].as_u64().unwrap()).collect();
    assert_eq!(lengths.len(), 2, "{cut}");
    let g = run(&mut s, "gel.lanes", json!({"samples": [{"name": "pBR322 EcoRI+HindIII", "lengths": lengths}], "percent": 1.0}));
    let lanes = g["lanes"].as_array().unwrap();
    assert_eq!(lanes.len(), 2, "the ladder, then the sample: {g}");
    assert_eq!(lanes[0]["name"], "Ladder");
    let bands = lanes[1]["bands"].as_array().unwrap();
    assert_eq!(bands.len(), 2);
    assert!(bands[0]["length"].as_u64() > bands[1]["length"].as_u64() && bands[0]["y"].as_f64() < bands[1]["y"].as_f64(), "{g}");
}

#[test]
fn gel_lanes_refuses_what_it_cannot_draw_in_words() {
    let mut s = Session::new();
    assert!(err(&mut s, "gel.lanes", json!({"samples": [{"lengths": [100]}], "percent": 0})).contains("percentages"));
    assert!(err(&mut s, "gel.lanes", json!({"samples": [{"lengths": [0]}]})).contains("0 bp"));
    assert!(err(&mut s, "gel.lanes", json!({"samples": []})).contains("nothing to run"));
    assert!(err(&mut s, "gel.lanes", json!({"samples": [{"lengths": [5]}], "ladder": "big"})).contains("ladder"));
}
