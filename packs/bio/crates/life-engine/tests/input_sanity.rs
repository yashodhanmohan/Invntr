//! Input sanity: a cap, a clamp or a likely slip never passes
//! silently. Each test reproduces a silent behaviour of main before the fix: a `warnings` entry or
//! a `cut` flag must now say it, or the command refuses with a reason.

use std::path::Path;

use base64::Engine as _;
use bench_life_engine::{Session, execute};
use serde_json::{Value, json};

fn corpus(name: &str) -> Vec<u8> {
    std::fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/corpus").join(name)).unwrap()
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

/// The messages of a result's `warnings` (a missing list is none)
fn warnings(v: &Value) -> Vec<String> {
    v["warnings"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|w| w.as_str().map(str::to_string).or_else(|| w["message"].as_str().map(str::to_string)).unwrap_or_else(|| w.to_string()))
        .collect()
}

fn pbr322() -> Session {
    let mut s = Session::new();
    s.open_bytes("J01749.gb", &corpus("J01749.gb")).unwrap();
    s
}

// ---------- primer.conditions ----------

#[test]
fn primer_conditions_refuses_a_min3_outside_its_range_instead_of_clamping_it() {
    let mut s = pbr322();
    for (min3, _) in [(99, 30), (2, 10), (0, 10)] {
        let e = err(&mut s, "primer.conditions", json!({"min3": min3}));
        assert!(e.contains("10") && e.contains("30"), "{e}");
    }
    assert_eq!(run(&mut s, "primer.conditions", json!({}))["min3"], 15, "a refused min3 changes nothing");
    assert_eq!(run(&mut s, "primer.conditions", json!({"min3": 30}))["min3"], 30);
}

#[test]
fn primer_conditions_warns_on_a_likely_unit_slip_and_keeps_the_value() {
    let mut s = pbr322();
    // 0.25 nM primer: µM typed as nM
    let c = run(&mut s, "primer.conditions", json!({"primer_nm": 0.25}));
    assert_eq!(c["primer_nm"], 0.25, "an unusual value is kept");
    let w = warnings(&c);
    assert!(w.iter().any(|m| m.contains("primer_nm") && m.contains("µM")), "{w:?}");
    // 150 mM Mg²⁺ and 0.05 mM Na⁺ (M typed as mM)
    let c = run(&mut s, "primer.conditions", json!({"primer_nm": 250, "mg_mm": 150, "na_mm": 0.05}));
    let w = warnings(&c);
    assert!(w.iter().any(|m| m.contains("mg_mm")), "{w:?}");
    assert!(w.iter().any(|m| m.contains("na_mm")), "{w:?}");
    // ordinary conditions warn about nothing
    let c = run(&mut s, "primer.conditions", json!({"primer_nm": 200, "mg_mm": 2.0, "na_mm": 50}));
    assert_eq!(warnings(&c), Vec::<String>::new(), "{c}");
}

#[test]
fn primer_conditions_refuses_the_impossible() {
    let mut s = pbr322();
    for bad in [json!({"na_mm": -1}), json!({"primer_nm": 0}), json!({"primer_nm": -250}), json!({"mg_mm": "NaN"}), json!({"dntps_mm": -0.2})] {
        err(&mut s, "primer.conditions", bad);
    }
    assert_eq!(run(&mut s, "primer.conditions", json!({}))["na_mm"], 50.0);
}

// ---------- primer.design ----------

#[test]
fn primer_design_says_when_its_candidate_pool_was_cut() {
    let mut s = pbr322();
    let wide = run(&mut s, "primer.design", json!({"start": 1001, "end": 1200, "flank": 500, "tm_min": 20, "tm_max": 90}));
    assert_eq!(wide["cut"], true, "{wide}");
    let w = warnings(&wide);
    assert!(w.iter().any(|m| m.contains("300")), "the warning names the cap: {w:?}");
    let plain = run(&mut s, "primer.design", json!({"start": 86, "end": 1276}));
    assert_eq!(plain["cut"], false, "{plain}");
}

#[test]
fn primer_design_warns_on_an_unusual_tm_range() {
    let mut s = pbr322();
    let out = run(&mut s, "primer.design", json!({"start": 86, "end": 1276, "tm_min": 20, "tm_max": 30}));
    let w = warnings(&out);
    assert!(w.iter().any(|m| m.contains("Tm")), "{w:?}");
    let ok = run(&mut s, "primer.design", json!({"start": 86, "end": 1276, "tm_min": 55, "tm_max": 65}));
    assert!(warnings(&ok).iter().all(|m| !m.contains("Tm range")), "{ok}");
}

// ---------- gel.lanes ----------

#[test]
fn gel_lanes_warns_when_a_size_looks_like_kb_or_a_slip() {
    let mut s = Session::new();
    let out = run(&mut s, "gel.lanes", json!({"samples": [{"name": "kb by mistake", "lengths": [3, 5]}, {"lengths": [2_000_000]}]}));
    let w = warnings(&out);
    assert!(w.iter().any(|m| m.contains("kb by mistake") && m.contains("3 bp")), "{w:?}");
    assert!(w.iter().any(|m| m.contains("2000000 bp")), "{w:?}");
    // a real double digest: one short piece among normal ones is not a slip
    let ok = run(&mut s, "gel.lanes", json!({"samples": [{"lengths": [500, 3000]}, {"lengths": [4355, 6]}]}));
    assert_eq!(warnings(&ok), Vec::<String>::new(), "{ok}");
}

// ---------- letters ----------

#[test]
fn file_open_counts_and_warns_about_ambiguous_and_unknown_letters() {
    let mut s = Session::new();
    // one X and one gap mark: few enough that the reader still takes it for DNA
    let fasta = format!(">odd\nACGTACGTNNNNRYACGTX-{}\n", "ACGT".repeat(10));
    let b64 = base64::engine::general_purpose::STANDARD.encode(fasta);
    let out = run(&mut s, "file.open_bytes", json!({"name": "odd.fa", "base64": b64}));
    let w = warnings(&out);
    assert!(w.iter().any(|m| m.contains("6 ambiguous") && m.contains("2 other")), "{w:?}");
    // a clean file warns about nothing
    let clean = base64::engine::general_purpose::STANDARD.encode(">clean\nACGTACGTACGT\n");
    let out = run(&mut s, "file.open_bytes", json!({"name": "clean.fa", "base64": clean}));
    assert_eq!(warnings(&out), Vec::<String>::new(), "{out}");
}

#[test]
fn file_open_notices_reach_the_warnings() {
    let mut s = Session::new();
    let b64 = base64::engine::general_purpose::STANDARD.encode(">c\n; a comment\nACGTACGT\n");
    let out = run(&mut s, "file.open_bytes", json!({"name": "c.fa", "base64": b64}));
    assert!(warnings(&out).iter().any(|m| m.contains("comment")), "{out}");
}

#[test]
fn file_new_and_seq_insert_warn_about_ambiguous_bases() {
    let mut s = Session::new();
    let made = run(&mut s, "file.new", json!({"name": "n", "seq": "ACGTNNNACGT"}));
    assert!(warnings(&made).iter().any(|m| m.contains("3 ambiguous")), "{made}");
    let ins = run(&mut s, "seq.insert", json!({"at": 1, "bases": "NNRYA"}));
    assert!(warnings(&ins).iter().any(|m| m.contains("4 ambiguous")), "{ins}");
    let rep = run(&mut s, "seq.replace", json!({"start": 1, "end": 2, "bases": "WS"}));
    assert!(warnings(&rep).iter().any(|m| m.contains("2 ambiguous")), "{rep}");
    let clean = run(&mut s, "seq.insert", json!({"at": 1, "bases": "ACGT"}));
    assert_eq!(warnings(&clean), Vec::<String>::new(), "{clean}");
}

#[test]
fn seq_insert_refuses_more_bases_than_a_file_can_hold() {
    let mut s = Session::new();
    run(&mut s, "file.new", json!({"name": "big", "seq": "ACGT"}));
    let huge = "A".repeat(bench_life_engine::formats::MAX_INPUT_BYTES + 1);
    let e = err(&mut s, "seq.insert", json!({"at": 1, "bases": huge}));
    assert!(e.contains(&bench_life_engine::formats::MAX_INPUT_BYTES.to_string()), "{e}");
    assert_eq!(run(&mut s, "seq.info", json!({}))["length"], 4);
}

// ---------- clone.plan ----------

#[test]
fn clone_plan_flags_and_warns_when_the_list_of_constructs_is_cut() {
    let mut s = Session::new();
    // four different blunt parts close into 48 circles, more than the 20 a plan lists
    let docs: Vec<Value> = ["ACGTACGTAACCGGTTACGT", "TTGACCATGGCATCGATCGA", "GGCCTTAAGGCTAGCTAGGA", "CATGCATGCCGGAATTTCCA"]
        .iter()
        .enumerate()
        .map(|(i, b)| run(&mut s, "file.new", json!({"name": format!("p{i}"), "seq": b}))["doc"].clone())
        .collect();
    let plan = run(&mut s, "clone.plan", json!({"method": "restriction", "docs": docs, "circular": true}));
    assert_eq!(plan["more"], true, "{plan}");
    assert_eq!(plan["cut"], true, "{plan}");
    let w = warnings(&plan);
    assert!(w.iter().any(|m| m.contains(&bench_life_engine::MAX_ASSEMBLIES.to_string())), "{w:?}");
    let made = run(&mut s, "clone.run", json!({"method": "restriction", "docs": docs, "circular": true, "assembly": 1}));
    assert!(warnings(&made).iter().any(|m| m.contains(&bench_life_engine::MAX_ASSEMBLIES.to_string())), "{made}");
}
