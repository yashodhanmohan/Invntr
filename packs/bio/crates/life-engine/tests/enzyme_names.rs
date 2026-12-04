//! An enzyme name LifeCraft does not know is an error that names it, in every command that takes
//! enzyme names (UC-LIFE-01 replay): `enzyme.choose` used to drop it and answer with a shorter
//! list, so a caller reported "I-SceI: 0 sites". The error says the table holds type II enzymes
//! only and that `enzyme.list` shows every name.

use bench_life_engine::{Session, execute};
use serde_json::{Value, json};

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    execute(s, id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"))
}

fn puc19() -> Session {
    let mut s = Session::new();
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/corpus/L09137.gb");
    run(&mut s, "file.open", json!({"path": path.display().to_string()}));
    s
}

fn err(s: &mut Session, id: &str, p: Value) -> String {
    match execute(s, id, &p) {
        Ok(v) => panic!("{id} {p}: expected an error, got {v}"),
        Err(e) => e.to_string(),
    }
}

fn says_how(e: &str) {
    assert!(e.contains("type II"), "{e}");
    assert!(e.contains("enzyme.list"), "{e}");
}

#[test]
fn choose_by_name_refuses_an_unknown_name_and_names_it() {
    let mut s = puc19();
    let before = s.docs[0].enzymes.clone();
    let e = err(&mut s, "enzyme.choose", json!({"filter": "names", "names": ["I-SceI", "HindIII", "BamHI", "PmeI"]}));
    assert!(e.contains("\"I-SceI\""), "{e}");
    assert!(!e.contains("HindIII") && !e.contains("PmeI"), "only the unknown name is named: {e}");
    says_how(&e);
    // the command is atomic: the document's choice is what it was
    assert_eq!(s.docs[0].enzymes, before);
}

#[test]
fn choose_by_name_names_every_unknown_name_at_once() {
    let mut s = puc19();
    let e = err(&mut s, "enzyme.choose", json!({"filter": "names", "names": ["I-SceI", "EcoRI", "PI-PspI", "ecori"]}));
    assert!(e.contains("\"I-SceI\"") && e.contains("\"PI-PspI\""), "{e}");
    says_how(&e);
}

#[test]
fn choose_by_known_names_still_answers_every_name_in_any_case() {
    let mut s = puc19();
    let r = run(&mut s, "enzyme.choose", json!({"filter": "names", "names": ["hindiii", "BamHI", "PmeI"]}));
    assert_eq!(r["enzymes"], json!(["BamHI", "HindIII", "PmeI"]), "{r}");
}

#[test]
fn digest_and_clone_name_every_unknown_enzyme_the_same_way() {
    let mut s = puc19();
    for (id, p) in [
        ("digest.fragments", json!({"enzymes": ["EcoRI", "I-SceI", "Nope1"]})),
        ("digest.run", json!({"enzymes": ["EcoRI", "I-SceI", "Nope1"]})),
        ("clone.plan", json!({"method": "restriction", "enzymes": ["EcoRI", "I-SceI", "Nope1"]})),
        ("clone.plan", json!({"method": "golden_gate", "enzymes": ["I-SceI", "Nope1"]})),
    ] {
        let e = err(&mut s, id, p.clone());
        assert!(e.contains("\"I-SceI\"") && e.contains("\"Nope1\""), "{id} {p}: {e}");
        says_how(&e);
    }
}

#[test]
fn hostile_names_are_errors_not_panics() {
    let mut s = puc19();
    // empty, control characters, a very long name: each is named, escaped, in a short error
    for name in ["", "Eco\u{0}RI", "\u{7}", "\u{1b}[31mred", &"A".repeat(100_000)] {
        let e = err(&mut s, "enzyme.choose", json!({"filter": "names", "names": [name]}));
        says_how(&e);
        assert!(!e.chars().any(|c| c.is_control()), "control characters come out escaped: {e:?}");
        assert!(e.len() < 2_000, "{} bytes", e.len());
        let e = err(&mut s, "digest.fragments", json!({"enzymes": [name]}));
        says_how(&e);
        assert!(!e.chars().any(|c| c.is_control()), "{e:?}");
        assert!(e.len() < 2_000, "{} bytes", e.len());
    }
    assert!(err(&mut s, "enzyme.choose", json!({"filter": "names", "names": [""]})).contains("\"\""));
    // 10 000 unknown names: one error, its length bounded, the count said
    let many: Vec<String> = (0..10_000).map(|i| format!("Nope{i}")).collect();
    let e = err(&mut s, "enzyme.choose", json!({"filter": "names", "names": many}));
    says_how(&e);
    assert!(e.contains("10000"), "{e}");
    assert!(e.len() < 2_000, "{} bytes", e.len());
    // one past the cap is refused for its size
    let too_many: Vec<String> = (0..10_001).map(|i| format!("Nope{i}")).collect();
    assert!(err(&mut s, "enzyme.choose", json!({"filter": "names", "names": too_many})).contains("10000"));
}

#[test]
fn enzyme_list_shows_every_name_the_table_holds_without_a_document() {
    let mut s = Session::new();
    let r = run(&mut s, "enzyme.list", json!({}));
    let list = r["enzymes"].as_array().unwrap();
    assert_eq!(r["count"], list.len());
    assert!(list.len() > 500, "{}", list.len());
    let eco = list.iter().find(|e| e["name"] == "EcoRI").unwrap();
    assert_eq!(eco["site"], "GAATTC");
    assert_eq!(eco["commercial"], true);
    assert!(!list.iter().any(|e| e["name"] == "I-SceI"), "a homing endonuclease is not type II");
    // every name it lists is one enzyme.choose takes
    let mut s = puc19();
    let names: Vec<&Value> = list.iter().map(|e| &e["name"]).collect();
    let r = run(&mut s, "enzyme.choose", json!({"filter": "names", "names": names}));
    assert_eq!(r["enzymes"].as_array().unwrap().len(), list.len());
}

#[test]
fn choose_by_name_with_no_names_is_an_error() {
    let mut s = puc19();
    let before = s.docs[0].enzymes.clone();
    let e = err(&mut s, "enzyme.choose", json!({"filter": "names", "names": []}));
    assert!(e.contains("empty") && e.contains("enzyme.list"), "{e}");
    assert_eq!(s.docs[0].enzymes, before);
}

#[test]
fn choose_by_name_stores_each_enzyme_once() {
    let mut s = puc19();
    let r = run(&mut s, "enzyme.choose", json!({"filter": "names", "names": ["HindIII", "hindiii", "HINDIII", "EcoRI", "HindIII"]}));
    assert_eq!(r["filter"], json!({"names": ["HindIII", "EcoRI"]}), "{r}");
    assert_eq!(r["enzymes"], json!(["EcoRI", "HindIII"]), "{r}");
}
