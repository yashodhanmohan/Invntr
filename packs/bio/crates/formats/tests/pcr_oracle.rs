//! PCR products against Biopython's frozen answers (`tests/oracle/expected/pcr.json`, built by
//! `dump.py` from the hand-written `tests/oracle/pcr_cases.json`), the product as a document, and
//! SnapGene primer tails. These live in the formats crate because they parse the corpus and bio
//! may not depend on formats.

mod common;

use bench_bio::{Product, pcr_products, pcr_record, revcomp};
use bench_core::edit::WarningKind;
use bench_core::{Feature, Record, Strand};
use serde_json::Value;

fn oracle() -> Vec<Value> {
    let text = std::fs::read_to_string(common::repo().join("tests/oracle/expected/pcr.json")).unwrap();
    let v: Value = serde_json::from_str(&text).unwrap();
    v["cases"].as_array().unwrap().clone()
}

fn template(file: &str) -> Record {
    common::read_file(&common::repo().join("tests/corpus").join(file)).records.remove(0)
}

fn s<'a>(v: &'a Value, k: &str) -> &'a str {
    v[k].as_str().unwrap()
}

fn upper(b: &[u8]) -> String {
    String::from_utf8(b.to_ascii_uppercase()).unwrap()
}

fn case(name: &str) -> Value {
    oracle().into_iter().find(|c| c["name"] == name).unwrap()
}

/// The template, the products and the case for one oracle case
fn run(name: &str) -> (Record, Vec<Product>, Value) {
    let c = case(name);
    let rec = template(s(&c, "file"));
    let products = pcr_products(&rec.seq, rec.topology, s(&c, "fwd").as_bytes(), s(&c, "rev").as_bytes(), c["min3"].as_u64().unwrap() as usize).unwrap();
    (rec, products, c)
}

fn record_of(name: &str, which: usize) -> (Record, Vec<bench_core::edit::EditWarning>, Record) {
    let (rec, products, c) = run(name);
    let (product, warnings) =
        pcr_record(&rec, &products[which], s(&c, "fwd_name"), s(&c, "rev_name"), s(&c, "fwd").as_bytes(), s(&c, "rev").as_bytes()).unwrap();
    (product, warnings, rec)
}

fn primer<'a>(rec: &'a Record, label: &str) -> &'a Feature {
    rec.features.iter().find(|f| f.kind == "primer_bind" && f.qualifier("label") == Some(label)).unwrap_or_else(|| panic!("no primer {label}"))
}

fn one_span(f: &Feature) -> (usize, usize, Strand, bool, bool) {
    assert_eq!(f.location.spans.len(), 1, "{:?}", f.location);
    let sp = f.location.spans[0];
    (sp.start, sp.end, sp.strand, sp.partial_start, sp.partial_end)
}

#[test]
fn the_oracle_cases_are_the_hand_written_ones() {
    let text = std::fs::read_to_string(common::repo().join("tests/oracle/pcr_cases.json")).unwrap();
    let cases: Value = serde_json::from_str(&text).unwrap();
    let cases = cases["cases"].as_array().unwrap();
    let got = oracle();
    assert_eq!(cases.len(), got.len(), "pcr.json is stale; rerun dump.py");
    assert!(cases.len() >= 6);
    for (c, g) in cases.iter().zip(&got) {
        for k in ["name", "file", "fwd_name", "rev_name", "fwd", "rev", "min3"] {
            assert_eq!(c[k], g[k], "{}: {k}; rerun dump.py", c["name"]);
        }
    }
}

#[test]
fn every_product_matches_the_oracle_byte_for_byte() {
    let mut products_checked = 0;
    for c in oracle() {
        let name = s(&c, "name");
        let (_, got, _) = run(name);
        let want = c["products"].as_array().unwrap();
        assert_eq!(got.len(), want.len(), "{name}: product count");
        for (g, w) in got.iter().zip(want) {
            // LifeCraft keeps the template's case; the oracle is upper case
            assert_eq!(upper(&g.seq), s(w, "seq"), "{name}: sequence");
            assert_eq!(g.template_start as u64, w["template_start"].as_u64().unwrap(), "{name}: template_start");
            assert_eq!(g.template_end as u64, w["template_end"].as_u64().unwrap(), "{name}: template_end");
            assert_eq!(g.wraps, w["wraps"].as_bool().unwrap(), "{name}: wraps");
            assert_eq!(upper(&g.fwd_tail), s(w, "fwd_tail"), "{name}: forward tail");
            assert_eq!(upper(&g.rev_tail), s(w, "rev_tail"), "{name}: reverse tail");
            products_checked += 1;
        }
    }
    assert!(products_checked >= 6, "only {products_checked} products");
}

#[test]
fn the_named_cases_give_what_they_promise() {
    assert_eq!(run("pbr322_tet").1.len(), 1);
    assert_eq!(run("pbr322_tet_tails").1[0].fwd_tail, b"GGATCC");
    assert!(run("puc19_origin").1[0].wraps);
    assert_eq!(run("lambda_linear").1.len(), 1);
    assert!(run("lambda_facing_apart").1.is_empty(), "primers facing apart on a linear template");
    let twice = run("lambda_binds_twice").1;
    assert_eq!(twice.len(), 2);
    assert!(twice[0].template_start < twice[1].template_start);
}

#[test]
fn the_tet_product_carries_tet_whole_and_trims_what_crosses_its_ends() {
    let (rec, warnings, template) = record_of("pbr322_tet", 0);
    assert_eq!(rec.name, format!("{} PCR tetF-tetR", template.name));
    assert_eq!(rec.topology, bench_core::Topology::Linear);
    assert_eq!(rec.seq.len(), 1191);
    let cds = rec.features.iter().find(|f| f.kind == "CDS" && f.qualifier("gene") == Some("tet")).expect("tet CDS carried over");
    assert_eq!(one_span(cds), (0, 1191, Strand::Forward, false, false));
    // source 1..1762 crosses both ends of the product: trimmed, with < and >
    let sources: Vec<&Feature> = rec.features.iter().filter(|f| f.kind == "source").collect();
    assert_eq!(sources.len(), 2);
    for f in &sources {
        assert_eq!(one_span(f), (0, 1191, Strand::Forward, true, true), "{f:?}");
    }
    // ... but the source is never a warning (Ruling S2-R6 round: only user-meaningful warnings)
    assert!(!warnings.iter().any(|w| sources.iter().any(|f| f.label() == w.feature)), "{warnings:#?}");
    assert!(!warnings.iter().any(|w| w.message.contains("deleting") || w.message.contains("..")), "{warnings:#?}");
    // a feature inside the product is not trimmed; nothing outside it is reported as removed
    assert!(!warnings.iter().any(|w| w.kind == WarningKind::Removed), "{warnings:#?}");
    assert!(!warnings.iter().any(|w| w.feature == "tet"), "{warnings:#?}");
    // features wholly outside are gone, the ones inside are where they were, shifted by 85
    assert!(rec.features.iter().all(|f| f.kind != "mobile_element"));
    let mb = rec.features.iter().find(|f| f.kind == "misc_binding" && f.location.spans[0].start == 410 - 85);
    assert_eq!(one_span(mb.expect("misc_binding 411..414 moved to 326..329")), (325, 329, Strand::Forward, false, false));
}

#[test]
fn the_tet_product_has_both_primers_and_its_provenance() {
    let (rec, _, template) = record_of("pbr322_tet", 0);
    assert_eq!(one_span(primer(&rec, "tetF")), (0, 20, Strand::Forward, false, false));
    assert_eq!(one_span(primer(&rec, "tetR")), (1171, 1191, Strand::Reverse, false, false));
    assert_eq!(primer(&rec, "tetF").qualifier("bench_tail"), None);
    assert_eq!(primer(&rec, "tetR").qualifier("bench_tail"), None);
    assert_eq!(rec.header.block("COMMENT"), Some(format!("PCR product of {} with tetF and tetR; LifeCraft", template.name).as_str()));
}

#[test]
fn tails_are_part_of_the_product_and_of_its_primer_features() {
    let (rec, _, _) = record_of("pbr322_tet_tails", 0);
    assert_eq!(rec.seq.len(), 1203);
    assert_eq!(upper(&rec.seq[..6]), "GGATCC");
    assert_eq!(upper(&rec.seq[1197..]), "AAGCTT");
    assert_eq!(upper(&template("J01749.gb").seq[1276..1277]), "A");
    let cds = rec.features.iter().find(|f| f.kind == "CDS" && f.qualifier("gene") == Some("tet")).unwrap();
    assert_eq!(one_span(cds), (6, 1197, Strand::Forward, false, false));
    // the primer features cover the whole oligo, tail included
    let f = primer(&rec, "tetF-BamHI");
    assert_eq!(one_span(f), (0, 26, Strand::Forward, false, false));
    assert_eq!(f.qualifier("bench_tail"), None);
    assert_eq!(f.qualifier("note"), Some("5' tail: GGATCC"));
    let r = primer(&rec, "tetR-HindIII");
    assert_eq!(one_span(r), (1177, 1203, Strand::Reverse, false, false));
    // the tail is what does not anneal: the HindIII site's last T happens to match the template
    // (pBR322 has an A at 1276, 0-based), so the reverse primer anneals by 21 nt and its tail is 5
    assert_eq!(r.qualifier("bench_tail"), None);
    assert_eq!(r.qualifier("note"), Some("5' tail: AAGCT"));
    // the sources start where the template part starts, after the tail
    let src = rec.features.iter().find(|f| f.kind == "source").unwrap();
    // (the reverse primer anneals one base further, so the template part is 85..1277)
    assert_eq!(one_span(src), (6, 1198, Strand::Forward, true, true));
}

#[test]
fn the_tail_note_survives_a_genbank_round_trip() {
    let (rec, _, _) = record_of("pbr322_tet_tails", 0);
    let text = bench_formats::genbank::write(&rec);
    assert!(text.contains("/note=\"5' tail: GGATCC\""), "{text}");
    let again = bench_formats::read(text.as_bytes(), "p.gb").unwrap().records.remove(0);
    assert_eq!(again.seq, rec.seq);
    assert_eq!(again.features, rec.features);
    assert_eq!(primer(&again, "tetR-HindIII").qualifier("note"), Some("5' tail: AAGCT"));
    assert_eq!(again.header.block("COMMENT"), rec.header.block("COMMENT"));
}

#[test]
fn a_product_across_the_origin_is_one_linear_piece() {
    let (rec, warnings, template) = record_of("puc19_origin", 0);
    let (_, products, _) = run("puc19_origin");
    assert_eq!(rec.seq, products[0].seq);
    let n = template.seq.len();
    let mut want = template.seq[2600..].to_vec();
    want.extend_from_slice(&template.seq[..80]);
    assert_eq!(rec.seq, want);
    let src = rec.features.iter().find(|f| f.kind == "source").unwrap();
    assert_eq!(one_span(src), (0, n - 2600 + 80, Strand::Forward, true, true));
    // pUC19's only feature is the source: trimmed, but never a warning
    assert!(warnings.is_empty(), "{warnings:#?}");
    assert_eq!(one_span(primer(&rec, "oriR")), (146, 166, Strand::Reverse, false, false));
}

#[test]
fn each_of_several_products_can_be_built() {
    let (_, products, _) = run("lambda_binds_twice");
    assert_eq!(products.len(), 2);
    for (i, p) in products.iter().enumerate() {
        let (rec, _, _) = record_of("lambda_binds_twice", i);
        assert_eq!(rec.seq, p.seq);
        assert_eq!(one_span(primer(&rec, "twiceF")).1, 20);
    }
    // the second forward site anneals by 15 nt only, so 5 nt are a tail there
    let (rec, _, _) = record_of("lambda_binds_twice", 1);
    assert_eq!(primer(&rec, "twiceF").qualifier("note"), Some("5' tail: GCGGA"));
    assert_eq!(primer(&rec, "twiceF").qualifier("bench_tail"), None);
    let (rec, _, _) = record_of("lambda_binds_twice", 0);
    assert_eq!(primer(&rec, "twiceF").qualifier("bench_tail"), None);
    assert_eq!(primer(&rec, "twiceF").qualifier("note"), None);
}

#[test]
fn a_product_record_refuses_a_product_from_another_template() {
    let (_, products, c) = run("pbr322_tet");
    let other = template("L09137.gb");
    let r = pcr_record(&other, &products[0], "a", "b", s(&c, "fwd").as_bytes(), s(&c, "rev").as_bytes());
    assert!(r.is_err(), "{r:?}");
    let tet = template("J01749.gb");
    let r = pcr_record(&tet, &products[0], "a", "b", b"ACGT", s(&c, "rev").as_bytes());
    assert!(r.is_err(), "a forward oligo that is not at the product's start: {r:?}");
}

/// §3.1 on the product: each primer's oligo rebuilt as `/bench_tail` + its location's bases
/// (read on its own strand) is the oligo given to `pcr_products`, and that oligo binds the
/// product exactly once, with no tail
fn assert_primers_rebuild(rec: &Record, primers: &[(&str, &[u8])]) {
    for &(name, given) in primers {
        let f = primer(rec, name);
        let rebuilt = oligo(rec, f);
        assert_eq!(upper(&rebuilt), upper(given), "{name}: rebuilt oligo");
        let sites = bench_bio::find_bindings(&rebuilt, &rec.seq, rec.topology, bench_bio::DEFAULT_MIN3).unwrap();
        // exactly one site where the whole oligo anneals; the 10 kb binds-twice product also
        // holds the forward primer's second, 15-nt site (with its 5 nt tail), so others may exist
        let whole: Vec<_> = sites.iter().filter(|b| b.tail.is_empty()).collect();
        assert_eq!(whole.len(), 1, "{name}: sites {sites:?}");
        let sp = f.location.spans[0];
        assert_eq!((whole[0].strand, whole[0].anneal_start, whole[0].anneal_end), (sp.strand, sp.start, sp.end), "{name}");
    }
}

#[test]
fn every_product_primer_rebuilds_to_its_oligo_and_binds_once_without_a_tail() {
    let mut checked = 0;
    for c in oracle() {
        let name = s(&c, "name");
        let (_, products, _) = run(name);
        for i in 0..products.len() {
            let (rec, _, _) = record_of(name, i);
            assert_primers_rebuild(&rec, &[(s(&c, "fwd_name"), s(&c, "fwd").as_bytes()), (s(&c, "rev_name"), s(&c, "rev").as_bytes())]);
            checked += 1;
        }
    }
    assert!(checked >= 6, "{checked}");
}

// ---------------------------------------------------------------------------------------------
// SnapGene primer tails
// ---------------------------------------------------------------------------------------------

/// The whole oligo, 5'->3', of an imported primer: tail, then the bases it anneals to (read on
/// the primer's own strand)
fn oligo(rec: &Record, f: &Feature) -> Vec<u8> {
    let sp = f.location.spans[0];
    let mut anneal = rec.seq[sp.start..sp.end].to_vec();
    if sp.strand == Strand::Reverse {
        anneal = revcomp(&anneal);
    }
    let mut out = f.qualifier("bench_tail").unwrap_or("").as_bytes().to_vec();
    out.extend(anneal);
    out
}

#[test]
fn a_synthetic_tailed_primer_imports_its_tail_and_amplifies() {
    let loaded = common::read_file(&common::repo().join("tests/corpus/synthetic_tail.dna"));
    assert!(!loaded.notices.iter().any(|n| n.contains("5' tail")), "{:?}", loaded.notices);
    let rec = &loaded.records[0];
    let f = primer(rec, "tailF");
    let r = primer(rec, "tailR");
    assert_eq!(f.qualifier("bench_tail"), Some("GGATCC"));
    assert_eq!(r.qualifier("bench_tail"), Some("AAGCTT"));
    assert_eq!(one_span(f), (20, 40, Strand::Forward, false, false));
    assert_eq!(one_span(r), (110, 130, Strand::Reverse, false, false));
    let (fwd, rev) = (oligo(rec, f), oligo(rec, r));
    let products = pcr_products(&rec.seq, rec.topology, &fwd, &rev, 15).unwrap();
    assert_eq!(products.len(), 1);
    assert_eq!((products[0].template_start, products[0].template_end, products[0].wraps), (20, 130, false));
    let (p, _) = pcr_record(rec, &products[0], "tailF", "tailR", &fwd, &rev).unwrap();
    assert_eq!(p.seq.len(), 6 + 110 + 6);
    assert_eq!(primer(&p, "tailF").qualifier("note"), Some("5' tail: GGATCC"));
    assert_eq!(primer(&p, "tailR").qualifier("note"), Some("5' tail: AAGCTT"));
    assert_primers_rebuild(&p, &[("tailF", &fwd), ("tailR", &rev)]);
    // the feature at 1-based 51..100 lies inside 20..130: carried whole, after the 6 nt tail
    let insert = p.features.iter().find(|f| f.label() == "insert").unwrap();
    assert_eq!(one_span(insert), (6 + 50 - 20, 6 + 100 - 20, Strand::Forward, false, false));
    // the template's own primer features ride along too, whole
    // the template's own tailF/tailR features are replaced by the product's, not duplicated
    let primers: Vec<&Feature> = p.features.iter().filter(|f| f.kind == "primer_bind").collect();
    assert_eq!(primers.len(), 2, "{primers:#?}");
    assert!(primers.iter().all(|f| f.qualifier("bench_tail").is_none()), "{primers:#?}");
}

#[test]
fn a_local_real_file_with_a_tailed_primer_imports_the_tail() {
    let path = common::repo().join("tests/corpus-local/snapgene/sample-hybridization-params.dna");
    if !path.is_file() {
        eprintln!("skipped: no local tests/corpus-local/snapgene/sample-hybridization-params.dna");
        return;
    }
    let loaded = common::read_file(&path);
    assert!(!loaded.notices.iter().any(|n| n.contains("5' tail")), "{:?}", loaded.notices);
    let rec = &loaded.records[0];
    assert_eq!(primer(rec, "XhoI-hht2(US)-Fwd").qualifier("bench_tail"), Some("AAAAAA"));
    assert_eq!(primer(rec, "XmaI-hht2(Cter)-Rev").qualifier("bench_tail"), Some("AAAAAAcccggg"));
}

/// S2-R11 on real files: primers SnapGene placed on their sites raise no mismatch notice, with
/// annealedBases read on both strands
#[test]
fn local_real_files_raise_no_false_primer_mismatch() {
    let dir = common::repo().join("tests/corpus-local/snapgene");
    let Ok(entries) = std::fs::read_dir(&dir) else {
        eprintln!("skipped: no local tests/corpus-local/snapgene");
        return;
    };
    let mut primers = 0;
    for path in entries.filter_map(Result::ok).map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "dna")) {
        let loaded = common::read_file(&path);
        primers += loaded.records.iter().flat_map(|r| &r.features).filter(|f| f.kind == "primer_bind").count();
        assert!(!loaded.notices.iter().any(|n| n.contains("mismatch")), "{}: {:?}", path.display(), loaded.notices);
    }
    eprintln!("{primers} primer sites checked");
}
