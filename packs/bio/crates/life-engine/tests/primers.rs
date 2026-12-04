//! Primer and PCR commands (S2 spec §3.1–3.7) on pBR322 (J01749, tet 86..1276) and synthetic
//! templates. Everything at the command boundary is 1-based.

use std::path::Path;

use bench_life_engine::bio::{self, TmConditions};
use bench_life_engine::core::Topology;
use bench_life_engine::{DocId, Session, execute};
use serde_json::{Value, json};

fn pbr322() -> Session {
    let mut s = Session::new();
    let bytes = std::fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/corpus/J01749.gb")).unwrap();
    s.open_bytes("J01749.gb", &bytes).unwrap();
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

fn primers(s: &mut Session) -> Vec<Value> {
    run(s, "primer.list", json!({})).as_array().cloned().unwrap()
}

fn seq_of(s: &Session, doc: &Value) -> Vec<u8> {
    let id = DocId(u32::try_from(doc.as_u64().unwrap()).unwrap());
    s.get(id).unwrap().record.seq.clone()
}

/// Deterministic pseudo-random bases (no 15-mer repeats in practice at these lengths)
fn random_bases(seed: u64, n: usize) -> String {
    let mut x = seed;
    (0..n)
        .map(|_| {
            x = x.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            b"ACGT"[(x >> 33) as usize % 4] as char
        })
        .collect()
}

fn revcomp(s: &str) -> String {
    String::from_utf8(bio::revcomp(s.as_bytes())).unwrap()
}

fn best_tet_pair(s: &mut Session) -> Value {
    let d = run(s, "primer.design", json!({"start": 86, "end": 1276}));
    let pairs = d["pairs"].as_array().cloned().unwrap_or_default();
    assert!(!pairs.is_empty(), "{d}");
    pairs[0].clone()
}

#[test]
fn design_for_tet_returns_pairs_that_cover_it() {
    let mut s = pbr322();
    let d = run(&mut s, "primer.design", json!({"start": 86, "end": 1276}));
    let pairs = d["pairs"].as_array().unwrap();
    assert!(!pairs.is_empty() && pairs.len() <= 5, "{d}");
    for p in pairs {
        let (fs, re) = (p["forward"]["start"].as_u64().unwrap(), p["reverse"]["end"].as_u64().unwrap());
        assert!(fs <= 86 && fs + 50 >= 86, "{p}");
        assert!((1276..=1276 + 50).contains(&re), "{p}");
        let fo = p["forward"]["oligo"].as_str().unwrap();
        assert_eq!(p["forward"]["end"].as_u64().unwrap() - fs + 1, fo.len() as u64, "{p}");
        let tm = p["forward"]["tm"].as_f64().unwrap();
        assert!((57.0..=63.0).contains(&tm), "{p}");
        assert_eq!(p["product_len"].as_u64().unwrap(), re - fs + 1, "{p}");
        for c in p["checks"].as_array().unwrap() {
            assert!(["forward", "reverse", "pair"].contains(&c["primer"].as_str().unwrap()), "{c}");
            let m = c["message"].as_str().unwrap();
            assert!(!m.starts_with("forward: ") && !m.starts_with("reverse: ") && !m.starts_with("pair: "), "{c}");
        }
    }
}

#[test]
fn design_tails_go_on_the_oligos_only() {
    // S2-R9: the tails' 3' bases that match the template anneal, so the shown tail is the part
    // that doesn't; the oligo is still the typed tail + the designed part
    let mut s = pbr322();
    let d = run(&mut s, "primer.design", json!({"start": 86, "end": 1276, "tails": {"forward": "ggatcc", "reverse": "AAGCTT"}}));
    let p = &d["pairs"][0];
    for (side, typed) in [("forward", "GGATCC"), ("reverse", "AAGCTT")] {
        let (oligo, tail) = (p[side]["oligo"].as_str().unwrap(), p[side]["tail"].as_str().unwrap());
        assert!(oligo.starts_with(typed) && typed.starts_with(tail), "{p}");
    }
    let (fs, re) = (p["forward"]["start"].as_u64().unwrap(), p["reverse"]["end"].as_u64().unwrap());
    let tails = p["forward"]["tail"].as_str().unwrap().len() + p["reverse"]["tail"].as_str().unwrap().len();
    assert_eq!(p["product_len"].as_u64().unwrap(), re - fs + 1 + tails as u64, "{p}");
}

#[test]
fn design_refuses_a_flank_past_500_by_name() {
    let mut s = pbr322();
    let e = err(&mut s, "primer.design", json!({"start": 86, "end": 1276, "flank": 501}));
    assert!(e.contains("0 to 500"), "{e}");
    run(&mut s, "primer.design", json!({"start": 86, "end": 1276, "flank": 500}));
    let e = err(&mut s, "primer.design", json!({"start": 86, "end": 1276, "tm_min": 65, "tm_max": 60}));
    assert!(e.contains("Tm"), "{e}");
}

#[test]
fn design_with_no_pair_says_why() {
    let mut s = pbr322();
    let d = run(&mut s, "primer.design", json!({"start": 86, "end": 1276, "tm_min": 90, "tm_max": 91}));
    assert_eq!(d["pairs"], json!([]), "{d}");
    assert!(d["reason"].as_str().unwrap().contains("Tm"), "{d}");
    assert!(d.get("relax_hint").is_some(), "{d}");
}

#[test]
fn add_pair_adds_two_primers_in_one_undo_step() {
    let mut s = pbr322();
    let pair = best_tet_pair(&mut s);
    let before = run(&mut s, "feature.list", json!({})).as_array().unwrap().len();
    let r = run(
        &mut s,
        "primer.add_pair",
        json!({"pair": {"forward_oligo": pair["forward"]["oligo"], "reverse_oligo": pair["reverse"]["oligo"], "names": {"forward": "tetF", "reverse": "tetR"}}}),
    );
    assert_eq!(r["added"].as_array().unwrap().len(), 2, "{r}");
    assert_eq!(run(&mut s, "feature.list", json!({})).as_array().unwrap().len(), before + 2);
    let list = primers(&mut s);
    assert_eq!(list.len(), 2);
    assert_eq!((list[0]["name"].as_str(), list[0]["strand"].as_str()), (Some("tetF"), Some("+")));
    assert_eq!((list[1]["name"].as_str(), list[1]["strand"].as_str()), (Some("tetR"), Some("-")));
    assert_eq!(list[0]["start"], pair["forward"]["start"]);
    assert_eq!(list[1]["end"], pair["reverse"]["end"]);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(run(&mut s, "feature.list", json!({})).as_array().unwrap().len(), before);
    assert!(primers(&mut s).is_empty());
}

#[test]
fn list_shows_tm_matching_bio() {
    let mut s = pbr322();
    let pair = best_tet_pair(&mut s);
    run(&mut s, "primer.add_pair", json!({"pair": {"forward_oligo": pair["forward"]["oligo"], "reverse_oligo": pair["reverse"]["oligo"]}}));
    for p in primers(&mut s) {
        let oligo = p["oligo"].as_str().unwrap();
        let want = bio::tm(oligo.as_bytes(), &TmConditions::default()).unwrap();
        let got = p["tm"].as_f64().unwrap();
        assert!((got - want).abs() <= 0.1, "{p}: {want}");
        assert_eq!(p["length"].as_u64().unwrap(), oligo.len() as u64);
        assert_eq!(p["sites"], 1, "{p}");
        assert_eq!(p["tail"], "", "{p}");
        assert!(p["gc"].as_f64().is_some() && p["checks"].is_array(), "{p}");
    }
}

#[test]
fn pcr_opens_the_product_as_a_new_unsaved_linear_document() {
    let mut s = pbr322();
    let pair = best_tet_pair(&mut s);
    let (fo, ro) = (pair["forward"]["oligo"].as_str().unwrap().to_string(), pair["reverse"]["oligo"].as_str().unwrap().to_string());
    run(&mut s, "primer.add_pair", json!({"pair": {"forward_oligo": fo, "reverse_oligo": ro, "names": {"forward": "tetF", "reverse": "tetR"}}}));
    let list = primers(&mut s);
    let (fi, ri) = (list[0]["index"].clone(), list[1]["index"].clone());
    let r = run(&mut s, "pcr.run", json!({"forward": fi, "reverse": ri}));
    let doc = r["doc"].clone();
    assert_eq!(doc, 2, "{r}");
    assert_eq!(s.active, Some(DocId(2)));
    let info = run(&mut s, "seq.info", json!({"doc": doc}));
    assert_eq!(info["length"], pair["product_len"], "{info}");
    assert_eq!(r["length"], pair["product_len"], "{r}");
    assert_eq!((info["topology"].as_str(), info["path"].clone(), info["dirty"].clone()), (Some("linear"), Value::Null, json!(true)), "{info}");
    assert_eq!(info["name"], "SYNPBR322 PCR tetF-tetR", "{info}");
    let template = s.get(DocId(1)).unwrap().record.clone();
    let want = bio::pcr_products(&template.seq, Topology::Circular, fo.as_bytes(), ro.as_bytes(), 15).unwrap();
    assert_eq!(want.len(), 1);
    assert_eq!(seq_of(&s, &doc), want[0].seq);
    // the product's own primers: no /bench_tail, both listed
    let in_product = run(&mut s, "primer.list", json!({"doc": doc}));
    assert_eq!(in_product.as_array().unwrap().len(), 2, "{in_product}");
    // by sequence works the same
    let r2 = run(&mut s, "pcr.run", json!({"doc": 1, "forward": {"sequence": fo.to_lowercase(), "name": "a"}, "reverse": {"sequence": ro, "name": "b"}}));
    assert_eq!(seq_of(&s, &r2["doc"]), want[0].seq);
}

#[test]
fn a_tailed_oligo_keeps_its_tail_through_save_and_reopen() {
    let mut s = pbr322();
    let t = s.get(DocId(1)).unwrap().record.seq.clone();
    let anneal = std::str::from_utf8(&t[199..221]).unwrap().to_string();
    let oligo = format!("ttttgaattc{anneal}");
    let want = bio::find_bindings(oligo.as_bytes(), &t, Topology::Circular, 15).unwrap();
    assert_eq!(want.len(), 1);
    assert!(!want[0].tail.is_empty());
    let r = run(&mut s, "primer.add_sequence", json!({"sequence": oligo, "name": "ecoF"}));
    assert_eq!(r["added"].as_array().unwrap().len(), 1, "{r}");
    let f = run(&mut s, "feature.list", json!({}));
    let added = &f[r["added"][0].as_u64().unwrap() as usize - 1];
    assert_eq!(added["type"], "primer_bind");
    let tail = String::from_utf8(want[0].tail.to_ascii_uppercase()).unwrap();
    assert!(added["qualifiers"].as_array().unwrap().contains(&json!({"key": "bench_tail", "value": tail})), "{added}");
    let listed = primers(&mut s);
    assert_eq!(listed[0]["oligo"].as_str().unwrap(), oligo.to_uppercase());
    assert_eq!(listed[0]["tail"].as_str().unwrap(), tail);
    assert_eq!(listed[0]["start"], want[0].anneal_start as u64 + 1);
    // a tail long enough that the GenBank writer wraps the qualifier line, stored as given
    let long_tail = format!("N{}", random_bases(5, 119));
    run(&mut s, "primer.add", json!({"start": 2001, "end": 2020, "strand": "-", "name": "long", "tail": long_tail}));
    let listed = primers(&mut s);
    assert_eq!(listed[1]["tail"].as_str().unwrap(), long_tail);

    let dir = std::env::temp_dir().join(format!("lc-primers-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("tailed.gb").display().to_string();
    run(&mut s, "file.save_as", json!({"path": path}));
    let opened = run(&mut s, "file.open", json!({"path": path}));
    let back = run(&mut s, "primer.list", json!({"doc": opened["docs"][0]}));
    let strip = |v: &Value| {
        let mut v = v.clone();
        v.as_object_mut().unwrap().remove("index");
        v
    };
    assert_eq!(back.as_array().unwrap().iter().map(strip).collect::<Vec<_>>(), listed.iter().map(strip).collect::<Vec<_>>());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn add_by_coordinates_stores_the_tail_as_given_and_edit_changes_it() {
    let mut s = pbr322();
    let r = run(&mut s, "primer.add", json!({"start": 100, "end": 119, "strand": "-", "name": "r1", "tail": "gaattc"}));
    let i = r["index"].clone();
    let t = s.get(DocId(1)).unwrap().record.seq.clone();
    let anneal = revcomp(std::str::from_utf8(&t[99..119]).unwrap()).to_uppercase();
    let p = run(&mut s, "primer.info", json!({"index": i}));
    assert_eq!(p["oligo"].as_str().unwrap(), format!("GAATTC{anneal}"), "{p}");
    assert_eq!(p["tail"], "GAATTC");
    run(&mut s, "primer.edit", json!({"index": i, "tail": "", "name": "r2"}));
    let l = primers(&mut s);
    assert_eq!((l[0]["tail"].as_str(), l[0]["name"].as_str(), l[0]["oligo"].as_str()), (Some(""), Some("r2"), Some(anneal.as_str())));
    run(&mut s, "primer.delete", json!({"index": i}));
    assert!(primers(&mut s).is_empty());
    // across the origin of the circle
    let r = run(&mut s, "primer.add", json!({"start": 4350, "end": 10, "strand": "+", "name": "ori"}));
    let p = run(&mut s, "primer.info", json!({"index": r["index"]}));
    let mut want = t[4349..].to_vec();
    want.extend_from_slice(&t[..10]);
    assert_eq!(p["oligo"].as_str().unwrap().as_bytes(), want.to_ascii_uppercase().as_slice(), "{p}");
    assert!(err(&mut s, "primer.add", json!({"start": 1, "end": 2000, "strand": "+", "name": "huge"})).contains("500"));
    assert!(err(&mut s, "primer.add", json!({"start": 1, "end": 20, "name": "x"})).contains("strand"));
    assert!(err(&mut s, "primer.add", json!({"start": 1, "end": 20, "strand": "+"})).contains("name"));
}

#[test]
fn primer_commands_refuse_features_that_are_not_primers() {
    let mut s = pbr322();
    for id in ["primer.delete", "primer.edit", "primer.info"] {
        let e = err(&mut s, id, json!({"index": 1, "name": "x"}));
        assert!(e.contains("primer"), "{id}: {e}");
    }
    let e = err(&mut s, "pcr.run", json!({"forward": 1, "reverse": 2}));
    assert!(e.contains("primer"), "{e}");
    let e = err(&mut s, "primer.delete", json!({"index": 0}));
    assert!(e.contains("1-based"), "{e}");
}

#[test]
fn info_and_sites_by_sequence() {
    let mut s = pbr322();
    let t = s.get(DocId(1)).unwrap().record.seq.clone();
    let fwd = std::str::from_utf8(&t[1000..1020]).unwrap().to_string();
    let sites = run(&mut s, "primer.sites", json!({"sequence": fwd}));
    assert_eq!(sites, json!([{"strand": "+", "start": 1001, "end": 1020, "tail": ""}]));
    let rc = revcomp(&fwd);
    let sites = run(&mut s, "primer.sites", json!({"sequence": rc}));
    assert_eq!(sites, json!([{"strand": "-", "start": 1001, "end": 1020, "tail": ""}]));
    let info = run(&mut s, "primer.info", json!({"sequence": fwd}));
    assert_eq!(info["sites"], json!([{"strand": "+", "start": 1001, "end": 1020, "tail": ""}]));
    assert_eq!(info["length"], 20);
    // no document open: still a Tm, no sites
    let mut bare = Session::new();
    let info = run(&mut bare, "primer.info", json!({"sequence": fwd}));
    assert!(info["tm"].as_f64().is_some() && info["sites"].is_null(), "{info}");
    assert!(err(&mut bare, "primer.sites", json!({"sequence": fwd})).contains("no document"));
    assert!(err(&mut s, "primer.info", json!({"sequence": fwd, "index": 1})).contains("not both"));
    assert!(err(&mut s, "primer.info", json!({})).contains("sequence"));
}

/// Review Focus 1: lowercase, IUPAC, empty and whitespace-only oligos on every primer command
#[test]
fn hostile_oligos_on_every_primer_command() {
    let mut s = pbr322();
    let t = s.get(DocId(1)).unwrap().record.seq.clone();
    let good = std::str::from_utf8(&t[1000..1020]).unwrap().to_uppercase();
    let rev = revcomp(std::str::from_utf8(&t[1400..1420]).unwrap());
    let lower = good.to_lowercase();
    let iupac_3 = format!("{}N", &good[..19]);
    let iupac_tail = format!("NNRY{good}");
    let hostile = ["", "   ", " \n\t", "ACGT!", "é", "12345", "X"];

    // lowercase is the same as uppercase everywhere
    assert_eq!(run(&mut s, "primer.sites", json!({"sequence": lower})), run(&mut s, "primer.sites", json!({"sequence": good})));
    assert_eq!(run(&mut s, "primer.info", json!({"sequence": lower})), run(&mut s, "primer.info", json!({"sequence": good})));
    let a = run(&mut s, "primer.add_sequence", json!({"sequence": lower, "name": "lo"}));
    assert_eq!(a["added"].as_array().unwrap().len(), 1);
    assert_eq!(primers(&mut s)[0]["oligo"].as_str().unwrap(), good);
    let r = run(&mut s, "primer.add_pair", json!({"pair": {"forward_oligo": lower, "reverse_oligo": rev.to_lowercase()}}));
    assert_eq!(r["added"].as_array().unwrap().len(), 2);
    let p = run(&mut s, "pcr.run", json!({"doc": 1, "forward": {"sequence": lower}, "reverse": {"sequence": rev.to_lowercase()}}));
    assert_eq!(p["length"], 420);
    run(&mut s, "doc.activate", json!({"doc": 1}));
    run(&mut s, "primer.add", json!({"start": 1, "end": 20, "strand": "+", "name": "t", "tail": "gg cc"}));
    run(&mut s, "primer.design", json!({"start": 86, "end": 1276, "tails": {"forward": "ggatcc"}}));

    // IUPAC: in the 3' end it can't bind (clean error); in a tail it binds, and Tm full is null
    for id in ["primer.sites", "primer.add_sequence", "primer.info"] {
        let e = err(&mut s, id, json!({"sequence": iupac_3, "name": "n"}));
        assert!(e.contains("position 20") || e.contains("A, C, G or T"), "{id}: {e}");
    }
    let info = run(&mut s, "primer.info", json!({"sequence": iupac_tail}));
    assert_eq!(info["tail"], "NNRY", "{info}");
    assert!(info["tm"].as_f64().is_some() && info["tm_full"].is_null(), "{info}");
    let n = primers(&mut s).len();
    run(&mut s, "primer.add_sequence", json!({"sequence": iupac_tail, "name": "nt"}));
    assert!(primers(&mut s).iter().any(|p| p["tail"] == "NNRY" && p["tm_full"].is_null()));
    assert_eq!(primers(&mut s).len(), n + 1);
    let e = err(&mut s, "pcr.run", json!({"forward": {"sequence": iupac_3}, "reverse": {"sequence": rev}}));
    assert!(e.contains("the forward primer") && e.contains("position 20") && e.contains("A, C, G or T"), "{e}");
    let e = err(&mut s, "pcr.run", json!({"forward": {"sequence": good}, "reverse": {"sequence": iupac_3}}));
    assert!(e.contains("the reverse primer"), "{e}");
    run(&mut s, "primer.add", json!({"start": 1, "end": 20, "strand": "+", "name": "t", "tail": "NRY"}));

    // empty, whitespace-only and non-DNA: clean errors, nothing changes
    let revision = run(&mut s, "seq.info", json!({}))["revision"].clone();
    for h in hostile {
        for (id, p) in [
            ("primer.sites", json!({"sequence": h})),
            ("primer.info", json!({"sequence": h})),
            ("primer.add_sequence", json!({"sequence": h, "name": "h"})),
            ("primer.add_pair", json!({"pair": {"forward_oligo": h, "reverse_oligo": rev}})),
            ("primer.add_pair", json!({"pair": {"forward_oligo": good, "reverse_oligo": h}})),
            ("pcr.run", json!({"forward": {"sequence": h}, "reverse": {"sequence": rev}})),
            ("pcr.run", json!({"forward": {"sequence": good}, "reverse": {"sequence": h}})),
            ("primer.add", json!({"start": 1, "end": 20, "strand": "+", "name": "t", "tail": format!("A{h}!")})),
            ("primer.edit", json!({"index": 1, "tail": format!("{h}!")})),
            ("primer.design", json!({"start": 86, "end": 1276, "tails": {"forward": format!("{h}!")}})),
        ] {
            let e = err(&mut s, id, p.clone());
            assert!(!e.is_empty(), "{id} {p}");
        }
    }
    // whitespace-only tails are no tail
    run(&mut s, "primer.add", json!({"start": 1, "end": 20, "strand": "+", "name": "t", "tail": "  "}));
    assert_ne!(run(&mut s, "seq.info", json!({}))["revision"], revision);
    assert!(err(&mut s, "primer.sites", json!({"sequence": "A".repeat(100_000)})).contains("500"));
}

/// Review Focus 3: a primer that binds twice gives two products; `product` picks one
#[test]
fn ambiguous_pcr_lists_the_products_and_product_picks_one() {
    let mut s = Session::new();
    let f = "ACGTTGCAAGCTAGCTTACG";
    let r = random_bases(7, 20);
    let seq = format!("{}{f}{}{f}{}{}{}", random_bases(1, 200), random_bases(2, 200), random_bases(3, 200), revcomp(&r), random_bases(4, 100));
    run(&mut s, "file.new", json!({"name": "twice", "seq": seq}));
    run(&mut s, "primer.add_sequence", json!({"sequence": f, "name": "F"}));
    run(&mut s, "primer.add_sequence", json!({"sequence": r, "name": "R"}));
    let l = primers(&mut s);
    assert_eq!(l.len(), 3, "{l:?}");
    let e = err(&mut s, "pcr.run", json!({"forward": 1, "reverse": 3}));
    assert!(e.contains("2 products"), "{e}");
    let list: Value = serde_json::from_str(&e[e.find('[').unwrap()..]).unwrap();
    assert_eq!(
        list,
        json!([
            {"product": 1, "length": 460, "start": 201, "end": 660},
            {"product": 2, "length": 240, "start": 421, "end": 660},
        ])
    );
    let p = run(&mut s, "pcr.run", json!({"forward": 1, "reverse": 3, "product": 2}));
    assert_eq!(p["length"], 240);
    let got = seq_of(&s, &p["doc"]);
    assert_eq!(got, seq.as_bytes()[420..660].to_vec());
    run(&mut s, "doc.activate", json!({"doc": 1}));
    assert!(err(&mut s, "pcr.run", json!({"forward": 1, "reverse": 3, "product": 3})).contains("2 products"));
    assert!(err(&mut s, "pcr.run", json!({"forward": 1, "reverse": 3, "product": 0})).contains("1-based"));
}

#[test]
fn pcr_with_no_product_says_why() {
    let mut s = Session::new();
    let f = random_bases(11, 20);
    let r = random_bases(12, 20);
    let seq = format!("{}{f}{}{}{}", random_bases(1, 100), random_bases(2, 100), revcomp(&r), random_bases(3, 100));
    run(&mut s, "file.new", json!({"name": "lin", "seq": seq}));
    // facing apart on a line
    let e = err(&mut s, "pcr.run", json!({"forward": {"sequence": revcomp(&r)}, "reverse": {"sequence": revcomp(&f)}}));
    assert!(e.contains("face") || e.contains("downstream"), "{e}");
    // swapped: forward binds only the - strand
    let e = err(&mut s, "pcr.run", json!({"forward": {"sequence": r}, "reverse": {"sequence": r}}));
    assert!(e.contains("forward primer does not bind the + strand"), "{e}");
    let e = err(&mut s, "pcr.run", json!({"forward": {"sequence": f}, "reverse": {"sequence": random_bases(99, 20)}}));
    assert!(e.contains("reverse primer"), "{e}");
    let ok = run(&mut s, "pcr.run", json!({"forward": {"sequence": f, "name": "f"}, "reverse": {"sequence": r, "name": "r"}}));
    assert_eq!(ok["length"], 140);
    assert_eq!(run(&mut s, "seq.info", json!({}))["name"], "lin PCR f-r");
}

#[test]
fn conditions_get_set_and_change_the_tm() {
    let mut s = pbr322();
    let c = run(&mut s, "primer.conditions", json!({}));
    assert_eq!(
        c,
        json!({"primer_nm": 250.0, "template_nm": 0.0, "na_mm": 50.0, "k_mm": 0.0, "tris_mm": 0.0, "mg_mm": 1.5, "dntps_mm": 0.2, "min3": 15, "warnings": []})
    );
    run(&mut s, "primer.add", json!({"start": 1001, "end": 1020, "strand": "+", "name": "a"}));
    let before = primers(&mut s)[0]["tm"].as_f64().unwrap();
    // input sanity: a min3 outside 10..30 is refused, no longer clamped (99 was taken as 30)
    err(&mut s, "primer.conditions", json!({"mg_mm": 3.0, "min3": 99}));
    let c = run(&mut s, "primer.conditions", json!({"mg_mm": 3.0, "min3": 30}));
    assert_eq!((c["mg_mm"].clone(), c["min3"].clone(), c["na_mm"].clone()), (json!(3.0), json!(30), json!(50.0)));
    let after = primers(&mut s)[0]["tm"].as_f64().unwrap();
    assert!(after > before, "{before} {after}");
    let want = bio::tm(primers(&mut s)[0]["oligo"].as_str().unwrap().as_bytes(), &TmConditions { mg_mm: 3.0, ..TmConditions::default() }).unwrap();
    assert!((after - want).abs() <= 0.1);
    // a bad value changes nothing
    for bad in [json!({"na_mm": -1}), json!({"primer_nm": 0}), json!({"mg_mm": "x"}), json!({"mg_mm": 1e300}), json!({"min3": -3})] {
        err(&mut s, "primer.conditions", bad);
    }
    assert_eq!(run(&mut s, "primer.conditions", json!({}))["mg_mm"], 3.0);
    err(&mut s, "primer.conditions", json!({"min3": 2}));
    assert_eq!(run(&mut s, "primer.conditions", json!({"min3": 10}))["min3"], 10);
    let i = bench_life_engine::inspect(&s);
    assert_eq!(i["primer_conditions"]["min3"], 10, "{i}");
}

/// Ruling S2-R6: the products of a pair, without an error, for the UI
#[test]
fn pcr_products_lists_without_an_error() {
    let mut s = Session::new();
    let f = "ACGTTGCAAGCTAGCTTACG";
    let r = random_bases(7, 20);
    let seq = format!("{}{f}{}{f}{}{}{}", random_bases(1, 200), random_bases(2, 200), random_bases(3, 200), revcomp(&r), random_bases(4, 100));
    run(&mut s, "file.new", json!({"name": "twice", "seq": seq}));
    let p = json!({"forward": {"sequence": f}, "reverse": {"sequence": r}});
    let list = run(&mut s, "pcr.products", p.clone())["products"].clone();
    assert_eq!(
        list,
        json!([
            {"product": 1, "length": 460, "start": 201, "end": 660},
            {"product": 2, "length": 240, "start": 421, "end": 660},
        ])
    );
    // the same numbers pcr.run's error and `product` use
    let e = err(&mut s, "pcr.run", p.clone());
    assert_eq!(serde_json::from_str::<Value>(&e[e.find('[').unwrap()..]).unwrap(), list);
    // none is an empty list, not an error; bad oligos are still errors; nothing opens
    let swapped = json!({"forward": {"sequence": revcomp(&r)}, "reverse": {"sequence": revcomp(f)}});
    let none = run(&mut s, "pcr.products", swapped.clone());
    assert_eq!(none["products"], json!([]));
    // with none, the reason is pcr.run's refusal, word for word (S2-R7)
    let why = none["reason"].as_str().unwrap().to_string();
    assert!(why.starts_with("no PCR product"), "{why}");
    assert_eq!(err(&mut s, "pcr.run", swapped), format!("`pcr.run`: {why}"));
    assert!(list.as_array().is_some() && run(&mut s, "pcr.products", p.clone()).get("reason").is_none(), "no reason when there are products");
    assert!(err(&mut s, "pcr.products", json!({"forward": {"sequence": ""}, "reverse": {"sequence": r}})).contains("forward"));
    assert_eq!(s.docs.len(), 1);
}

/// `primer.list {sites: false}` skips the binding scan and is otherwise the same (S2-R7)
#[test]
fn primer_list_without_sites_is_the_same_but_sites() {
    let mut s = pbr322();
    run(&mut s, "primer.add", json!({"start": 86, "end": 105, "strand": "+", "name": "F86", "tail": "GGATCC"}));
    let full = run(&mut s, "primer.list", json!({}));
    let fast = run(&mut s, "primer.list", json!({"sites": false}));
    assert_eq!(full[0]["sites"], 1);
    assert!(fast[0]["sites"].is_null());
    let mut same = fast[0].clone();
    same["sites"] = full[0]["sites"].clone();
    assert_eq!(same, full[0]);
    assert!(err(&mut s, "primer.list", json!({"sites": "no"})).contains("true or false"));
}

/// Only user-meaningful warnings: features trimmed at the product's ends, named once, never the
/// source, no editing steps or template coordinates
#[test]
fn pcr_warnings_name_each_trimmed_feature_once() {
    let mut s = pbr322();
    let t = s.get(DocId(1)).unwrap().record.seq.clone();
    // forward from base 82: misc_binding 80..83 crosses the product's start
    let fwd = std::str::from_utf8(&t[81..101]).unwrap().to_uppercase();
    let rev = revcomp(std::str::from_utf8(&t[1256..1276]).unwrap());
    let r = run(&mut s, "pcr.run", json!({"forward": {"sequence": fwd, "name": "f"}, "reverse": {"sequence": rev, "name": "r"}}));
    let w = r["warnings"].as_array().unwrap();
    assert!(!w.is_empty(), "{r}");
    let names: Vec<&str> = w.iter().map(|w| w["feature"].as_str().unwrap()).collect();
    let mut unique = names.clone();
    unique.sort_unstable();
    unique.dedup();
    assert_eq!(unique.len(), names.len(), "one warning per feature: {r}");
    let features = run(&mut s, "feature.list", json!({"doc": 1}));
    let sources: Vec<String> = features.as_array().unwrap().iter().filter(|f| f["type"] == "source").map(|f| f["name"].as_str().unwrap().to_string()).collect();
    for x in w {
        let m = x["message"].as_str().unwrap();
        assert!(!m.contains("deleting") && !m.contains("making the PCR product") && !m.bytes().any(|b| b.is_ascii_digit()), "{x}");
        assert!(!sources.iter().any(|n| n == x["feature"].as_str().unwrap()), "no source: {x}");
    }
    assert!(w.iter().any(|x| x["kind"] == "trimmed" && x["message"].as_str().unwrap().contains("start")), "{r}");
    // the log has the same lines, after the product line
    assert!(s.log.iter().any(|l| l.starts_with("PCR product ")));
}

#[test]
fn a_short_primer_says_why_it_has_no_tm() {
    let mut s = pbr322();
    run(&mut s, "primer.add", json!({"start": 1, "end": 3, "strand": "+", "name": "tiny"}));
    let p = &primers(&mut s)[0];
    assert!(p["tm"].is_null(), "{p}");
    let why = p["checks"].as_array().unwrap().iter().find(|c| c["kind"] == "tm").unwrap()["message"].as_str().unwrap().to_string();
    assert!(why.contains("3 nt") && !why.contains("letters"), "{why}");
    run(&mut s, "primer.conditions", json!({"min3": 20}));
    assert!(s.log.iter().any(|l| l.contains("3' match: 20 nt")), "{:?}", s.log);
}

/// S2-R9: design splits each oligo the way find_bindings will, so what it shows is what
/// add_pair adds. GGATCCA / AAGCTTT end in the base upstream of pBR322's best tet primers, so
/// before the fix their last base was silently absorbed into the annealing part.
#[test]
fn designed_pairs_are_added_exactly_as_shown() {
    for (ft, rt) in [("GGATCC", "AAGCTT"), ("GGATCCA", "AAGCTTT")] {
        let mut s = pbr322();
        let d = run(&mut s, "primer.design", json!({"start": 86, "end": 1276, "tails": {"forward": ft, "reverse": rt}}));
        let pairs = d["pairs"].as_array().cloned().unwrap_or_default();
        assert!(!pairs.is_empty(), "{d}");
        for p in pairs {
            let (f, r) = (&p["forward"], &p["reverse"]);
            let dtm = (f["tm"].as_f64().unwrap() - r["tm"].as_f64().unwrap()).abs();
            assert!(dtm <= 2.0 + 1e-9, "ΔTm {dtm}: {p}");
            for side in [f, r] {
                let t = side["tm"].as_f64().unwrap();
                assert!((57.0..=63.0).contains(&t), "Tm {t}: {p}");
            }
            let added = run(
                &mut s,
                "primer.add_pair",
                json!({"pair": {"forward_oligo": f["oligo"], "reverse_oligo": r["oligo"], "names": {"forward": "dF", "reverse": "dR"}}}),
            );
            assert_eq!(added["added"].as_array().unwrap().len(), 2, "{added}");
            let list = primers(&mut s);
            for (name, want) in [("dF", f), ("dR", r)] {
                let got = list.iter().find(|x| x["name"] == name).unwrap();
                assert_eq!((&got["start"], &got["end"]), (&want["start"], &want["end"]), "{name} with tails {ft}/{rt}: {got} vs {want}");
                assert_eq!((&got["tail"], &got["oligo"]), (&want["tail"], &want["oligo"]), "{name}: {got} vs {want}");
                let (a, b) = (got["tm"].as_f64().unwrap(), want["tm"].as_f64().unwrap());
                assert!((a - b).abs() <= 0.1 + 1e-9, "{name} Tm {a} vs designed {b}");
            }
            run(&mut s, "edit.undo", json!({}));
        }
    }
}

fn primer_changed(r: &Value) -> Vec<Value> {
    r["warnings"].as_array().unwrap().iter().filter(|w| w["kind"] == "primer_changed").cloned().collect()
}

/// S2-R10: any edit that changes the bases under a primer says so, by name
#[test]
fn an_edit_under_a_primer_says_the_primer_changed() {
    const MSG: &str = "tetF: the primer site changed; the oligo you ordered no longer matches";
    let fresh = || {
        let mut s = pbr322();
        run(&mut s, "primer.add", json!({"start": 76, "end": 94, "strand": "+", "name": "tetF", "tail": "GGATCC"}));
        run(&mut s, "primer.add", json!({"start": 4350, "end": 10, "strand": "-", "name": "acrossR"}));
        s
    };
    let changed = [
        ("seq.insert", json!({"at": 86, "bases": "AAA"})),
        ("seq.delete", json!({"start": 90, "end": 100})),
        ("seq.delete", json!({"start": 70, "end": 80})),
        ("seq.replace", json!({"start": 80, "end": 82, "bases": "TTT"})),
        ("seq.revcomp", json!({"start": 85, "end": 120})),
    ];
    for (id, p) in changed {
        let mut s = fresh();
        let r = run(&mut s, id, p.clone());
        let w = primer_changed(&r);
        assert_eq!(w.len(), 1, "{id} {p}: {r}");
        assert_eq!((w[0]["feature"].as_str(), w[0]["message"].as_str()), (Some("tetF"), Some(MSG)), "{id} {p}");
    }
    // the bases under the primers stay the same: no warning
    let same = [
        ("seq.insert", json!({"at": 76, "bases": "AAA"})),
        ("seq.insert", json!({"at": 95, "bases": "AAA"})),
        ("seq.delete", json!({"start": 200, "end": 300})),
        ("seq.revcomp", json!({})),
        ("seq.origin", json!({"at": 2000})),
        ("seq.origin", json!({"at": 5})),
    ];
    for (id, p) in same {
        let mut s = fresh();
        let r = run(&mut s, id, p.clone());
        assert!(primer_changed(&r).is_empty(), "{id} {p}: {r}");
    }
}

/// M3: PCR by unnamed sequences replaces the template's own (tailed) primer features
#[test]
fn pcr_by_unnamed_sequences_leaves_no_duplicate_primers() {
    let mut s = pbr322();
    let d = run(&mut s, "primer.design", json!({"start": 86, "end": 1276, "tails": {"forward": "GGATCCC", "reverse": "AAGCTTT"}}));
    let (fo, ro) = (d["pairs"][0]["forward"]["oligo"].clone(), d["pairs"][0]["reverse"]["oligo"].clone());
    run(&mut s, "primer.add_pair", json!({"pair": {"forward_oligo": fo, "reverse_oligo": ro, "names": {"forward": "tetF", "reverse": "tetR"}}}));
    let r = run(&mut s, "pcr.run", json!({"doc": 1, "forward": {"sequence": fo}, "reverse": {"sequence": ro}}));
    let in_product = run(&mut s, "primer.list", json!({"doc": r["doc"]}));
    let names: Vec<&str> = in_product.as_array().unwrap().iter().filter_map(|p| p["name"].as_str()).collect();
    assert_eq!(names.len(), 2, "{in_product}");
    assert!(!names.contains(&"tetF") && !names.contains(&"tetR"), "{in_product}");
}
