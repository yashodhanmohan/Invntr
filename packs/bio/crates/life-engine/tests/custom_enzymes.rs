//! `enzyme.define` and `enzyme.undefine`: the enzymes a session adds itself, and every command
//! that then has to know them (UC-LIFE-01's gap: the plant vector carries two I-SceI sites and the
//! replayer had to count them with `find.dna`).
//!
//! A custom enzyme lives for the session. Nothing writes it to a file, so a digest step records
//! the site of a custom enzyme (`sites="I-SceI=TAGGGATAACAGGGTAAT"`) and a later reader of the
//! GenBank file can still see what cut it.

use bench_life_engine::{Session, execute};
use serde_json::{Value, json};

/// I-SceI: the site, and the notation `enzyme.define` takes for it
const SITE: &str = "TAGGGATAACAGGGTAAT";
const NOTATION: &str = "TAGGG_ATAA^CAGGGTAAT";

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    execute(s, id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"))
}

fn err(s: &mut Session, id: &str, p: Value) -> String {
    match execute(s, id, &p) {
        Ok(v) => panic!("{id} {p}: expected an error, got {v}"),
        Err(e) => e.to_string(),
    }
}

/// A linear document with two I-SceI sites, 10 bases apart, and I-SceI defined
fn two_sites() -> Session {
    let mut s = Session::new();
    let seq = format!("CCCC{SITE}GGGGGGGGGG{SITE}AAAA");
    run(&mut s, "file.new", json!({"name": "cassette", "seq": seq}));
    run(&mut s, "enzyme.define", json!({"name": "I-SceI", "site": NOTATION}));
    s
}

#[test]
fn define_says_what_the_enzyme_does() {
    let mut s = Session::new();
    let r = run(&mut s, "enzyme.define", json!({"name": "I-SceI", "site": NOTATION}));
    assert_eq!(r["name"], "I-SceI");
    assert_eq!(r["site"], SITE);
    assert_eq!((r["cut_after_base_in_site"].as_i64(), r["cut_after_base_in_site_bottom"].as_i64()), (Some(9), Some(5)));
    assert_eq!(r["overhang"], json!({"kind": "three_prime", "length": 4, "bases": "ATAA"}), "{r}");
    assert_eq!((&r["custom"], &r["commercial"], &r["custom_count"]), (&json!(true), &json!(false), &json!(1)));
    // and it needs no document: a session with no file open can define one
    assert!(s.docs.is_empty());
}

#[test]
fn list_shows_the_custom_enzymes_after_the_built_in_ones() {
    let mut s = Session::new();
    let before = run(&mut s, "enzyme.list", json!({}));
    let count = before["count"].as_u64().unwrap_or_default();
    assert_eq!(before["custom_count"], 0);
    run(&mut s, "enzyme.define", json!({"name": "I-SceI", "site": NOTATION}));
    let after = run(&mut s, "enzyme.list", json!({}));
    assert_eq!(after["count"].as_u64(), Some(count + 1));
    assert_eq!(after["custom_count"], 1);
    let rows = after["enzymes"].as_array().cloned().unwrap_or_default();
    let last = rows.last().cloned().unwrap_or_default();
    assert_eq!(last, json!({"name": "I-SceI", "site": SITE, "commercial": false, "custom": true}), "{last}");
    // the built-in rows are unchanged, and none of them is custom
    assert!(rows.iter().take(rows.len() - 1).all(|r| r["custom"] == json!(false)));
}

#[test]
fn a_name_another_enzyme_holds_is_refused() {
    let mut s = Session::new();
    run(&mut s, "enzyme.define", json!({"name": "I-SceI", "site": NOTATION}));
    // the same name again, in any case
    for name in ["I-SceI", "i-scei", "I-SCEI"] {
        let e = err(&mut s, "enzyme.define", json!({"name": name, "site": "G^AATTC"}));
        assert!(e.contains("already defined") && e.contains("I-SceI"), "{name}: {e}");
        assert!(e.contains("enzyme.undefine"), "it says how to replace it: {e}");
    }
    // and a built-in name, which cannot be shadowed either
    for name in ["EcoRI", "ecori"] {
        let e = err(&mut s, "enzyme.define", json!({"name": name, "site": "G^AATTC"}));
        assert!(e.contains("built-in") && e.contains("EcoRI") && e.contains("GAATTC"), "{name}: {e}");
    }
    // nothing was added by any of the refusals
    assert_eq!(s.custom_enzymes.len(), 1);
}

#[test]
fn a_bad_name_or_site_is_an_error_that_says_the_rule() {
    let mut s = Session::new();
    for (name, site) in [
        ("", NOTATION),
        ("I SceI", NOTATION),
        ("I/SceI", NOTATION),
        ("\u{1b}[31mred", NOTATION),
        ("A".repeat(41).leak(), NOTATION),
        ("I-SceI", ""),
        ("I-SceI", "TAGGGATAACAGGGTAAT"),
        ("I-SceI", "AC^GT^AC"),
        ("I-SceI", "AC^G"),
        ("I-SceI", "ACG^TZ"),
        ("I-SceI", "ACGT(1/5"),
    ] {
        let e = err(&mut s, "enzyme.define", json!({"name": name, "site": site}));
        assert!(e.contains("cannot be defined") || e.contains("`name`") || e.contains("`site`"), "{name:?} {site:?}: {e}");
        assert!(s.custom_enzymes.is_empty(), "{name:?} {site:?} defined something: {:?}", s.custom_enzymes);
    }
    // the params are required, and said to be
    assert!(err(&mut s, "enzyme.define", json!({"site": NOTATION})).contains("`name`"));
    assert!(err(&mut s, "enzyme.define", json!({"name": "I-SceI"})).contains("`site`"));
}

#[test]
fn choose_and_sites_find_a_custom_enzyme() {
    let mut s = two_sites();
    let r = run(&mut s, "enzyme.choose", json!({"filter": "names", "names": ["i-scei"]}));
    assert_eq!(r["enzymes"], json!(["I-SceI"]), "the name comes back as it was defined: {r}");
    let sites = run(&mut s, "enzyme.sites", json!({}));
    let rows = sites.as_array().cloned().unwrap_or_default();
    assert_eq!(rows.len(), 2, "{sites}");
    // 1-based: the first site starts at base 5 and the top strand is cut after base 13
    assert_eq!(rows[0], json!({"enzyme": "I-SceI", "cut_after_base": 13, "cut_after_base_bottom": 9, "strand": "+", "site_start": 5}), "{sites}");
    assert_eq!(rows[1], json!({"enzyme": "I-SceI", "cut_after_base": 41, "cut_after_base_bottom": 37, "strand": "+", "site_start": 33}), "{sites}");
}

#[test]
fn an_unknown_name_is_still_an_error_and_a_custom_name_is_not() {
    // ruling S5-R1: `enzyme.choose` errors on an unknown name instead of answering with a shorter
    // list. A custom name now counts as known; everything else still does not.
    let mut s = two_sites();
    let e = err(&mut s, "enzyme.choose", json!({"filter": "names", "names": ["I-SceI", "PI-PspI"]}));
    assert!(e.contains("no enzyme called \"PI-PspI\""), "only the unknown name is refused: {e}");
    assert!(e.contains("enzyme.define") && e.contains(NOTATION), "the error says how to define one: {e}");
    assert!(e.contains("defined 1 enzyme of its own"), "and what this session has: {e}");
    for (id, p) in [
        ("digest.fragments", json!({"enzymes": ["I-SceI", "Nope1"]})),
        ("digest.run", json!({"enzymes": ["I-SceI", "Nope1"]})),
        ("clone.plan", json!({"method": "restriction", "enzymes": ["I-SceI", "Nope1"]})),
    ] {
        let e = err(&mut s, id, p.clone());
        assert!(e.contains("no enzyme called \"Nope1\""), "{id}: only the unknown name is refused: {e}");
    }
}

#[test]
fn digest_fragments_with_a_custom_enzyme_shows_the_three_prime_overhangs() {
    let mut s = two_sites();
    let r = run(&mut s, "digest.fragments", json!({"enzymes": ["I-SceI"]}));
    let f = r["fragments"].as_array().cloned().unwrap_or_default();
    assert_eq!(f.len(), 3, "{r}");
    // the top-strand lengths Biopython's oracle gives for this sequence (13, 28, 13)
    assert_eq!(f.iter().map(|x| x["length"].as_u64()).collect::<Vec<_>>(), vec![Some(13), Some(28), Some(13)], "{r}");
    assert_eq!(r["notices"], json!([]), "{r}");
    // the two outer ends were never cut; every cut end is a 4-base 3' overhang
    assert_eq!(f[0]["left"]["kind"], "blunt");
    assert_eq!(f[0]["left"]["cut"], json!(false));
    for (fragment, side) in [(0usize, "right"), (1, "left"), (1, "right"), (2, "left")] {
        let end = &f[fragment][side];
        assert_eq!(end["kind"], "three_prime", "fragment {fragment} {side}: {end}");
        assert_eq!(end["bases"], "ATAA", "fragment {fragment} {side}: {end}");
        assert_eq!(end["cut"], json!(true));
    }
}

#[test]
fn digest_run_opens_a_fragment_and_its_history_records_the_site() {
    let mut s = two_sites();
    let r = run(&mut s, "digest.run", json!({"enzymes": ["I-SceI"], "fragment": 2}));
    let doc = r["doc"].as_u64().unwrap_or_default();
    // the footprint is every base the piece covers on either strand: a 3' overhang's bases lie
    // left of its top cut, so the middle piece runs from the first break's bottom cut (gap 9) to
    // the second break's top cut (gap 41)
    assert_eq!(r["length"], 32, "{r}");
    let history = run(&mut s, "history.list", json!({"doc": doc}));
    let text = history.to_string();
    assert!(text.contains("I-SceI"), "the step names the enzyme: {text}");
    // the enzyme is in no table a later reader has, so the step says what its site was
    assert!(text.contains(SITE), "the step records the site of the custom enzyme: {text}");
    // the parent the step names is still the document it was cut from
    let checked = run(&mut s, "history.check", json!({"doc": doc}));
    let parents = checked["parents"].as_array().cloned().unwrap_or_default();
    assert_eq!(parents.len(), 1, "{checked}");
    assert_eq!((&parents[0]["record"], &parents[0]["matches"]), (&json!("cassette"), &json!(true)), "{checked}");
}

#[test]
fn a_built_in_digest_records_no_sites_key() {
    // only a custom enzyme needs its site written down; an ordinary digest's step is unchanged
    let mut s = Session::new();
    run(&mut s, "file.new", json!({"name": "part", "seq": "CCCCGAATTCGGGGGGGGGGGAATTCAAAA"}));
    let r = run(&mut s, "digest.run", json!({"enzymes": ["EcoRI"], "fragment": 2}));
    let history = run(&mut s, "history.list", json!({"doc": r["doc"].as_u64().unwrap_or_default()}));
    assert!(!history.to_string().contains("sites="), "{history}");
}

#[test]
fn two_i_sce_i_cut_ends_ligate_into_one_molecule() {
    // the ends a custom enzyme leaves are compatible with each other, so a plan joins them
    let mut s = two_sites();
    let first = run(&mut s, "digest.run", json!({"enzymes": ["I-SceI"], "fragment": 2}))["doc"].as_u64().unwrap_or_default();
    // a second part cut with the same enzyme, from another document
    run(&mut s, "file.new", json!({"name": "insert", "seq": format!("TTTT{SITE}CCCCCCCCCCCCCCC{SITE}TTTT")}));
    let second = run(&mut s, "digest.run", json!({"enzymes": ["I-SceI"], "fragment": 2}))["doc"].as_u64().unwrap_or_default();
    // both pieces have the same 3' overhang at both ends, so the two of them close into a circle
    let plan = run(&mut s, "clone.plan", json!({"method": "restriction", "docs": [first, second], "circular": true}));
    let assemblies = plan["assemblies"].as_array().cloned().unwrap_or_default();
    assert!(!assemblies.is_empty(), "two I-SceI ends join: {plan}");
    // every part of a plan is one of the two pieces, and a product holds both
    let parts = assemblies[0]["parts"].as_array().cloned().unwrap_or_default();
    assert_eq!(parts.len(), 2, "{plan}");
    let built = run(&mut s, "clone.run", json!({"method": "restriction", "docs": [first, second], "circular": true, "assembly": 1}));
    let made = built["doc"].as_u64().unwrap_or_default();
    assert!(made != first && made != second, "{built}");
    let history = run(&mut s, "history.list", json!({"doc": made}));
    assert!(history.to_string().contains("I-SceI"), "{history}");
}

#[test]
fn a_custom_enzyme_cuts_a_circle_across_the_origin() {
    let mut s = Session::new();
    // the last nine bases of the site end the sequence and its first nine begin it
    let seq = format!("{}GGGGGGGGGGGGGGGG{}", &SITE[9..], &SITE[..9]);
    run(&mut s, "file.new", json!({"name": "plasmid", "seq": seq, "topology": "circular"}));
    run(&mut s, "enzyme.define", json!({"name": "I-SceI", "site": NOTATION}));
    run(&mut s, "enzyme.choose", json!({"filter": "names", "names": ["I-SceI"]}));
    let sites = run(&mut s, "enzyme.sites", json!({}));
    let rows = sites.as_array().cloned().unwrap_or_default();
    assert_eq!(rows.len(), 1, "a site across the origin is found once: {sites}");
    assert_eq!(rows[0]["site_start"], 26, "1-based, in the last nine bases: {sites}");
    assert_eq!(rows[0]["cut_after_base"], 0, "the cut after base 9 of the site is the origin itself");
    // and one break turns the circle into one linear fragment
    let r = run(&mut s, "digest.fragments", json!({"enzymes": ["I-SceI"]}));
    assert_eq!(r["fragments"].as_array().map(Vec::len), Some(1), "{r}");
}

#[test]
fn undefine_removes_it_and_refuses_what_it_must() {
    let mut s = two_sites();
    // a built-in name is a different mistake from one nobody knows, and both are errors
    let built_in = err(&mut s, "enzyme.undefine", json!({"name": "EcoRI"}));
    assert!(built_in.contains("built-in") && built_in.contains("cannot be changed"), "{built_in}");
    let unknown = err(&mut s, "enzyme.undefine", json!({"name": "Nope1"}));
    assert!(unknown.contains("\"Nope1\"") && unknown.contains("I-SceI"), "it names what this session did define: {unknown}");
    assert!(err(&mut s, "enzyme.undefine", json!({})).contains("`name`"));
    // in any case, and the enzyme is then unknown again
    let r = run(&mut s, "enzyme.undefine", json!({"name": "i-scei"}));
    assert_eq!(r, json!({"name": "I-SceI", "custom_count": 0}));
    let gone = err(&mut s, "digest.fragments", json!({"enzymes": ["I-SceI"]}));
    assert!(gone.contains("no enzyme called \"I-SceI\""), "{gone}");
    assert_eq!(run(&mut s, "enzyme.list", json!({}))["custom_count"], 0);
    // and the name is free again
    run(&mut s, "enzyme.define", json!({"name": "I-SceI", "site": NOTATION}));
}

#[test]
fn undefine_refuses_an_enzyme_a_document_has_chosen() {
    // a document still showing the sites would quietly stop showing them
    let mut s = two_sites();
    run(&mut s, "enzyme.choose", json!({"filter": "names", "names": ["I-SceI"]}));
    let e = err(&mut s, "enzyme.undefine", json!({"name": "I-SceI"}));
    assert!(e.contains("document 1") && e.contains("enzyme.choose"), "{e}");
    assert_eq!(s.custom_enzymes.len(), 1, "nothing was removed");
    // changing the choice frees it
    run(&mut s, "enzyme.choose", json!({"filter": "unique"}));
    run(&mut s, "enzyme.undefine", json!({"name": "I-SceI"}));
}

#[test]
fn the_cap_on_how_many_a_session_defines_is_an_error_not_a_crash() {
    let mut s = Session::new();
    let max = bench_life_engine::MAX_CUSTOM_ENZYMES;
    for i in 0..max {
        run(&mut s, "enzyme.define", json!({"name": format!("Lab.{i}"), "site": "G^AATTC"}));
    }
    let e = err(&mut s, "enzyme.define", json!({"name": "Lab.over", "site": "G^AATTC"}));
    assert!(e.contains(&max.to_string()) && e.contains("enzyme.undefine"), "{e}");
    assert_eq!(s.custom_enzymes.len(), max);
}

#[test]
fn inspect_shows_the_sessions_own_enzymes() {
    let s = two_sites();
    let seen = bench_life_engine::inspect(&s).to_string();
    assert!(seen.contains("I-SceI") && seen.contains(SITE), "{seen}");
}
