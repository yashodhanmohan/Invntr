//! The multi-document session and the sequence commands, end to end through `execute`.

use std::path::{Path, PathBuf};

use bench_life_engine::{Session, execute};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn corpus(name: &str) -> String {
    repo().join("tests/corpus").join(name).display().to_string()
}

fn oracle(name: &str) -> Value {
    serde_json::from_slice(&std::fs::read(repo().join("tests/oracle/expected").join(name)).unwrap()).unwrap()
}

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    execute(s, id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"))
}

fn sha_upper(seq: &[u8]) -> String {
    Sha256::digest(seq.to_ascii_uppercase()).iter().map(|b| format!("{b:02x}")).collect()
}

/// A session with one file opened from bytes (no path, so nothing can be saved over the corpus)
fn opened(name: &str) -> (Session, u32) {
    let mut s = Session::new();
    let bytes = std::fs::read(repo().join("tests/corpus").join(name)).unwrap();
    let ids = s.open_bytes(name, &bytes).unwrap();
    (s, ids[0].0)
}

#[test]
fn a_multi_record_file_opens_as_documents_without_a_save_path() {
    let mut s = Session::new();
    let r = run(&mut s, "file.open", json!({"path": corpus("multi.gb")}));
    assert_eq!(r["docs"].as_array().unwrap().len(), 2);
    assert_eq!(s.docs.len(), 2);
    assert!(s.docs.iter().all(|d| d.path.is_none()));
    let first = s.docs[0].id.0;
    let err = execute(&mut s, "file.save", &json!({"doc": first})).unwrap_err().to_string();
    assert!(err.contains("file.save_as"), "{err}");
}

#[test]
fn puc19_info_sites_edit_and_undo() {
    let mut s = Session::new();
    run(&mut s, "file.open", json!({"path": corpus("L09137.gb")}));
    let exp = oracle("L09137.json");
    let info = run(&mut s, "seq.info", json!({}));
    assert_eq!(info["length"], 2686);
    assert_eq!(info["topology"], "circular");
    assert!(info["header"].as_array().unwrap().iter().all(|b| b["keyword"] != "FEATURES" && b["keyword"] != "ORIGIN"));

    let sites = run(&mut s, "enzyme.sites", json!({}));
    let eco = sites.as_array().unwrap().iter().find(|x| x["enzyme"] == "EcoRI").expect("EcoRI is a unique cutter of pUC19");
    assert_eq!(eco["cut_after_base"], exp["sites"]["EcoRI"][0]);
    assert_eq!(eco["strand"], "+");

    let before = info["revision"].as_u64().unwrap();
    let r = run(&mut s, "seq.insert", json!({"at": 1, "bases": "A"}));
    assert!(r["revision"].as_u64().unwrap() > before);
    assert!(r["warnings"].is_array());
    assert_eq!(run(&mut s, "seq.info", json!({}))["length"], 2687);
    assert!(s.docs[0].dirty);

    let u = run(&mut s, "edit.undo", json!({}));
    assert!(u["revision"].as_u64().unwrap() > r["revision"].as_u64().unwrap(), "undo is a change too");
    assert_eq!(sha_upper(&s.docs[0].record.seq), exp["seq_sha256"].as_str().unwrap());
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(s.docs[0].record.seq.len(), 2687);
    assert!(execute(&mut s, "edit.redo", &json!({})).is_err(), "nothing left to redo");
}

#[test]
fn doc_param_targets_a_document_that_is_not_active() {
    let (mut s, first) = opened("L09137.gb");
    let bytes = std::fs::read(repo().join("tests/corpus/J01749.gb")).unwrap();
    let second = s.open_bytes("J01749.gb", &bytes).unwrap()[0];
    run(&mut s, "doc.activate", json!({"doc": second.0}));
    assert_eq!(s.active, Some(second));
    run(&mut s, "seq.insert", json!({"doc": first, "at": 1, "bases": "GG"}));
    assert_eq!(s.docs[0].record.seq.len(), 2688);
    assert_eq!(s.docs[1].record.seq.len(), 4361);
    assert_eq!(run(&mut s, "seq.info", json!({}))["length"], 4361, "the active document is untouched");
    assert_eq!(run(&mut s, "seq.info", json!({"doc": first}))["length"], 2688);
    assert!(execute(&mut s, "seq.info", &json!({"doc": 9999})).is_err());
    run(&mut s, "edit.undo", json!({"doc": first}));
    assert_eq!(s.docs[0].record.seq.len(), 2686);
}

#[test]
fn coordinates_are_one_based_inclusive() {
    let mut s = Session::new();
    run(&mut s, "file.new", json!({"name": "t", "seq": "AACCGGTT"}));
    run(&mut s, "seq.delete", json!({"start": 3, "end": 4}));
    assert_eq!(s.docs[0].record.seq, b"AAGGTT");
    run(&mut s, "seq.insert", json!({"at": 7, "bases": "C"}));
    assert_eq!(s.docs[0].record.seq, b"AAGGTTC");
    run(&mut s, "seq.replace", json!({"start": 1, "end": 2, "bases": "TTT"}));
    assert_eq!(s.docs[0].record.seq, b"TTTGGTTC");
    assert!(execute(&mut s, "seq.insert", &json!({"at": 0, "bases": "A"})).is_err());
    assert!(execute(&mut s, "seq.insert", &json!({"at": 10, "bases": "A"})).is_err());
    let hits = run(&mut s, "find.dna", json!({"query": "GGTT"}));
    assert_eq!(hits["hits"][0]["start"], 4);
    assert_eq!(hits["hits"][0]["end"], 7);
    run(&mut s, "seq.select", json!({"start": 2, "end": 3}));
    assert_eq!(bench_life_engine::inspect(&s)["docs"][0]["selection"], json!({"kind": "range", "start": 2, "end": 3}));
    assert_eq!(run(&mut s, "seq.translate", json!({"start": 1, "end": 6}))["protein"], "FG");
}

#[test]
fn seq_bases_reads_bases_one_based_inclusive() {
    let mut s = Session::new();
    run(&mut s, "file.new", json!({"name": "t", "seq": "AACCGGTT"}));
    let rev0 = run(&mut s, "seq.info", json!({}))["revision"].clone();
    let r = run(&mut s, "seq.bases", json!({"start": 3, "end": 6}));
    assert_eq!(r["bases"], "CCGG");
    assert_eq!((r["start"].clone(), r["end"].clone(), r["length"].clone(), r["strand"].clone()), (json!(3), json!(6), json!(4), json!("+")));
    assert_eq!(run(&mut s, "seq.bases", json!({"start": 1, "end": 8}))["bases"], "AACCGGTT");
    // the bottom strand is read 5' to 3': the reverse complement of the top-strand span
    assert_eq!(run(&mut s, "seq.bases", json!({"start": 1, "end": 4, "strand": "-"}))["bases"], "GGTT");
    assert_eq!(run(&mut s, "seq.bases", json!({"start": 1, "end": 4, "strand": "+"}))["bases"], "AACC");
    // a read changes nothing
    assert_eq!(run(&mut s, "seq.info", json!({}))["revision"], rev0);
    // errors say why
    for p in [
        json!({"start": 0, "end": 3}),
        json!({"start": 1, "end": 9}),
        json!({"start": 5, "end": 2}),
        json!({"start": 1, "end": 3, "strand": "x"}),
        json!({"start": 1}),
        json!({}),
    ] {
        assert!(execute(&mut s, "seq.bases", &p).is_err(), "{p}");
    }
    assert!(execute(&mut s, "seq.bases", &json!({"doc": 9999, "start": 1, "end": 2})).is_err());
    // a circle: start after end runs across the origin
    run(&mut s, "seq.topology", json!({"circular": true}));
    let wrap = run(&mut s, "seq.bases", json!({"start": 7, "end": 2}));
    assert_eq!(wrap["bases"], "TTAA");
    assert_eq!(wrap["length"], 4);
    assert_eq!(run(&mut s, "seq.bases", json!({"start": 7, "end": 2, "strand": "-"}))["bases"], "TTAA");
    assert_eq!(run(&mut s, "seq.bases", json!({"start": 6, "end": 3}))["bases"], "GTTAAC");
    // start = end + 1 is the whole circle, from the first base
    assert_eq!(run(&mut s, "seq.bases", json!({"start": 4, "end": 3}))["bases"], "AACCGGTT");
}

#[test]
fn features_list_add_edit_delete_on_pbr322() {
    let (mut s, _) = opened("J01749.gb");
    let list = run(&mut s, "feature.list", json!({}));
    let n = list.as_array().unwrap().len();
    assert_eq!(n, s.docs[0].record.features.len());
    assert!(n > 2, "pBR322 is annotated");
    assert_eq!(list[0]["index"], 1);
    assert_eq!(list[0]["start"], 1);
    assert_eq!(list[0]["end"], 4361);
    let cds = list.as_array().unwrap().iter().find(|f| f["type"] == "CDS").expect("pBR322 has a CDS");
    let protein = run(&mut s, "seq.translate", json!({"feature": cds["index"]}))["protein"].as_str().unwrap().to_string();
    assert!(protein.starts_with('M') && protein.len() > 50, "{protein}");

    let added = run(&mut s, "feature.add", json!({"start": 100, "end": 200, "strand": "-", "type": "misc_feature", "name": "test", "color": "#ff0000"}));
    let i = added["index"].clone();
    let list = run(&mut s, "feature.list", json!({}));
    let f = &list[i.as_u64().unwrap() as usize - 1];
    assert_eq!((f["name"].as_str(), f["start"].as_u64(), f["end"].as_u64(), f["strand"].as_str()), (Some("test"), Some(100), Some(200), Some("-")));
    assert_eq!(f["location"], "complement(100..200)");
    assert_eq!(f["color"], "#ff0000");

    run(&mut s, "feature.edit", json!({"index": i, "name": "renamed", "start": 101, "strand": "+"}));
    let f = run(&mut s, "feature.list", json!({}))[i.as_u64().unwrap() as usize - 1].clone();
    assert_eq!((f["name"].as_str(), f["location"].as_str()), (Some("renamed"), Some("101..200")));

    run(&mut s, "feature.delete", json!({"index": i}));
    assert_eq!(run(&mut s, "feature.list", json!({})).as_array().unwrap().len(), n);
    assert!(execute(&mut s, "feature.delete", &json!({"index": n + 1})).is_err());
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(run(&mut s, "feature.list", json!({})).as_array().unwrap().len(), n + 1);
}

/// Document ids and feature numbers are 1-based like every coordinate: the first is 1, and 0 is an
/// error, never a silent first.
#[test]
fn document_ids_start_at_one() {
    let mut s = Session::new();
    let r = run(&mut s, "file.open", json!({"path": corpus("J01749.gb")}));
    assert_eq!(r["docs"], json!([1]), "file.open names the document it opened: {r}");
    run(&mut s, "doc.activate", json!({"doc": 1}));
    assert_eq!(run(&mut s, "seq.info", json!({"doc": 1}))["doc"], 1);
    let err = execute(&mut s, "doc.activate", &json!({"doc": 0})).unwrap_err().to_string();
    assert!(err.contains("no document 0 is open"), "{err}");
    assert!(execute(&mut s, "seq.info", &json!({"doc": 0})).is_err());
    let second = run(&mut s, "file.new", json!({"name": "two"}));
    assert_eq!(second["doc"], 2, "{second}");
    assert_eq!(bench_life_engine::inspect(&s)["docs"][0]["id"], 1);
}

#[test]
fn feature_numbers_are_one_based_on_pbr322() {
    let (mut s, _) = opened("J01749.gb");
    let list = run(&mut s, "feature.list", json!({}));
    let list = list.as_array().unwrap();
    assert_eq!(list[0]["index"], 1, "feature 1 is the first");
    assert_eq!(list[1]["index"], 2);

    // select a feature by the number feature.list gave
    let cds = list.iter().find(|f| f["type"] == "CDS").expect("pBR322 has a CDS");
    let n = cds["index"].as_u64().unwrap();
    assert!(n >= 1);
    let sel = run(&mut s, "seq.select", json!({"feature": n}));
    assert_eq!(sel["selection"], json!({"kind": "feature", "index": n}));
    assert_eq!(bench_life_engine::inspect(&s)["docs"][0]["selection"], json!({"kind": "feature", "index": n}));
    // inside, the same feature: the listed one with that number has the CDS's own start and end
    assert_eq!(s.docs[0].selection, bench_life_engine::Selection::Feature(n as usize - 1));
    let chosen = &list[n as usize - 1];
    assert_eq!((chosen["start"].clone(), chosen["end"].clone()), (cds["start"].clone(), cds["end"].clone()));
    let f = s.docs[0].record.features.get(n as usize - 1).unwrap();
    assert_eq!(f.kind, "CDS");

    // translate by number
    let protein = run(&mut s, "seq.translate", json!({"feature": n}));
    assert!(protein["protein"].as_str().unwrap().starts_with('M'), "{protein}");
    assert_eq!(protein["feature"], n);

    // 0 is an error for every command that takes a feature number
    for (id, p) in [
        ("seq.select", json!({"feature": 0})),
        ("seq.translate", json!({"feature": 0})),
        ("feature.edit", json!({"index": 0, "name": "x"})),
        ("feature.delete", json!({"index": 0})),
    ] {
        let err = execute(&mut s, id, &p).unwrap_err().to_string();
        assert!(err.contains("1-based"), "{id}: {err}");
    }
    let count = list.len();
    assert_eq!(s.docs[0].record.features.len(), count, "nothing was deleted by the 0s");

    // the number after the last is out of range
    assert!(execute(&mut s, "feature.delete", &json!({"index": count + 1})).is_err());

    // delete 1 removes the first feature; the old second is now first
    let second_name = list[1]["name"].clone();
    run(&mut s, "feature.delete", json!({"index": 1}));
    let after = run(&mut s, "feature.list", json!({}));
    assert_eq!(after.as_array().unwrap().len(), count - 1);
    assert_eq!(after[0]["index"], 1);
    assert_eq!(after[0]["name"], second_name);
}

#[test]
fn edit_warnings_are_structured() {
    let (mut s, _) = opened("J01749.gb");
    let list = run(&mut s, "feature.list", json!({}));
    let cds = list.as_array().unwrap().iter().find(|f| f["type"] == "CDS" && f["strand"] == "+").unwrap().clone();
    let start = cds["start"].as_u64().unwrap();
    let r = run(&mut s, "seq.delete", json!({"start": start + 3, "end": start + 3}));
    let w = r["warnings"].as_array().unwrap();
    assert!(w.iter().any(|w| w["kind"] == "trimmed"), "{w:?}");
    assert!(w.iter().any(|w| w["kind"] == "frame_shift"), "{w:?}");
    assert!(w.iter().all(|w| w["feature"].is_string() && w["message"].is_string()));
    assert!(s.log.iter().any(|l| l.starts_with(bench_life_engine::WARNING_PREFIX)));
}

#[test]
fn origin_and_topology_return_warnings() {
    let (mut s, _) = opened("L09137.gb");
    let r = run(&mut s, "seq.origin", json!({"at": 397}));
    assert!(r["warnings"].is_array());
    assert!(s.docs[0].record.seq.to_ascii_uppercase().starts_with(b"AATTC"), "EcoRI G^AATTC at 396..401: base 397 is now first");
    let r = run(&mut s, "seq.topology", json!({"circular": false}));
    assert!(r["warnings"].is_array());
    assert_eq!(run(&mut s, "seq.info", json!({}))["topology"], "linear");
    assert!(execute(&mut s, "seq.origin", &json!({"at": 5})).is_err(), "a linear sequence has no origin to move");
}

#[test]
fn enzyme_filters_and_orfs() {
    let (mut s, _) = opened("L09137.gb");
    let exp = oracle("L09137.json");
    run(&mut s, "enzyme.choose", json!({"filter": "names", "names": ["EcoRI", "HindIII"]}));
    let sites = run(&mut s, "enzyme.sites", json!({}));
    let names: Vec<&str> = sites.as_array().unwrap().iter().map(|x| x["enzyme"].as_str().unwrap()).collect();
    assert_eq!(names, ["EcoRI", "HindIII"]);
    assert!(execute(&mut s, "enzyme.choose", &json!({"filter": "nope"})).is_err());
    run(&mut s, "enzyme.choose", json!({"filter": "two"}));
    run(&mut s, "enzyme.sites", json!({}));

    let r = run(&mut s, "orf.show", json!({"on": true, "min_aa": 75}));
    assert_eq!(r["show_orfs"], true);
    assert!(s.docs[0].show_orfs);
    let orfs = run(&mut s, "orf.list", json!({}));
    assert_eq!(orfs.as_array().unwrap().len(), exp["orfs_75"].as_array().unwrap().len());
}

#[test]
fn file_new_open_bytes_save_as_and_close() {
    let dir = std::env::temp_dir().join(format!("lc-engine-docs-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut s = Session::new();
    let r = run(&mut s, "file.new", json!({"name": "made", "topology": "circular", "seq": "ATGAAATAG"}));
    let id = r["doc"].as_u64().unwrap();
    assert_eq!(s.docs[0].record.topology, bench_life_engine::core::Topology::Circular);
    assert!(execute(&mut s, "file.new", &json!({"name": "bad", "seq": "AXZ!"})).is_err());

    use base64::Engine as _;
    let b64 = base64::engine::general_purpose::STANDARD.encode(std::fs::read(repo().join("tests/corpus/L09137.gb")).unwrap());
    let r = run(&mut s, "file.open_bytes", json!({"name": "L09137.gb", "base64": b64}));
    assert_eq!(r["docs"].as_array().unwrap().len(), 1);
    assert_eq!(s.docs.len(), 2);
    assert!(execute(&mut s, "file.open_bytes", &json!({"name": "x.gb", "base64": "!!!"})).is_err());

    let out = dir.join("made.gb").display().to_string();
    run(&mut s, "file.save_as", json!({"doc": id, "path": out, "format": "genbank"}));
    assert_eq!(s.docs[0].path.as_deref(), Some(out.as_str()));
    assert!(!s.docs[0].dirty);
    run(&mut s, "seq.insert", json!({"doc": id, "at": 1, "bases": "C"}));
    run(&mut s, "file.save", json!({"doc": id}));
    let back = bench_formats::read(&std::fs::read(&out).unwrap(), "made.gb").unwrap();
    assert_eq!(back.records[0].seq, b"CATGAAATAG");

    // FASTA can't hold a circle (that save would be a copy, tests/fasta_save.rs): go linear first
    run(&mut s, "seq.topology", json!({"doc": id, "circular": false}));
    let fa = dir.join("made.fasta").display().to_string();
    let r = run(&mut s, "file.save_as", json!({"doc": id, "path": fa, "format": "fasta"}));
    assert_eq!((r["format"].clone(), r["copy"].clone()), (json!("fasta"), json!(false)));
    assert!(std::fs::read_to_string(&fa).unwrap().starts_with(">made"));

    // a FASTA file can't hold features: plain Save refuses rather than drop them
    run(&mut s, "feature.add", json!({"doc": id, "start": 1, "end": 3}));
    let err = execute(&mut s, "file.save", &json!({"doc": id})).unwrap_err().to_string();
    assert!(err.contains("file.save_as"), "{err}");
    let r = run(&mut s, "file.save_as", json!({"doc": id, "path": fa, "format": "fasta"}));
    assert!(r["notices"][0].as_str().unwrap().contains("1 feature was not saved"), "{r}");

    run(&mut s, "file.close", json!({"doc": id}));
    assert_eq!(s.docs.len(), 1);
    assert_eq!(s.active, Some(s.docs[0].id));
    run(&mut s, "file.close", json!({}));
    assert!(s.docs.is_empty() && s.active.is_none());
    assert!(execute(&mut s, "seq.info", &json!({})).is_err());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn inspect_lists_the_documents() {
    let (mut s, _) = opened("L09137.gb");
    run(&mut s, "file.new", json!({"name": "second"}));
    let v = bench_life_engine::inspect(&s);
    assert_eq!(v["version"], bench_life_engine::VERSION);
    let docs = v["docs"].as_array().unwrap();
    assert_eq!(docs.len(), 2);
    assert_eq!(docs[0]["length"], 2686);
    assert_eq!(docs[1]["name"], "second");
    assert_eq!(v["active"], docs[1]["id"]);
    assert!(docs[0]["header"].as_array().unwrap().iter().all(|b| b["keyword"] != "FEATURES" && b["keyword"] != "ORIGIN"));
}

/// Review Focus 4: every sequence command on an empty, an emptied and a 1 bp circular document
#[test]
fn empty_and_tiny_documents_never_crash() {
    let calls: Vec<(&str, Value)> = vec![
        ("seq.info", json!({})),
        ("seq.select", json!({"caret": 1})),
        ("seq.select", json!({"start": 1, "end": 1})),
        ("seq.select", json!({"feature": 1})),
        ("seq.insert", json!({"at": 1, "bases": "A"})),
        ("edit.undo", json!({})),
        ("seq.delete", json!({"start": 1, "end": 1})),
        ("seq.replace", json!({"start": 1, "end": 1, "bases": "G"})),
        ("seq.revcomp", json!({})),
        ("seq.revcomp", json!({"start": 1, "end": 1})),
        ("seq.topology", json!({"circular": true})),
        ("seq.origin", json!({"at": 1})),
        ("seq.topology", json!({"circular": false})),
        ("seq.translate", json!({"start": 1, "end": 1})),
        ("seq.bases", json!({"start": 1, "end": 1})),
        ("enzyme.choose", json!({"filter": "unique"})),
        ("enzyme.choose", json!({"filter": "commercial"})),
        ("enzyme.sites", json!({})),
        ("find.dna", json!({"query": "GAATTC"})),
        ("find.protein", json!({"query": "M"})),
        ("orf.show", json!({"on": true, "min_aa": 1})),
        ("orf.list", json!({})),
        ("feature.list", json!({})),
    ];
    let mut setups: Vec<(&str, Session)> = Vec::new();
    let mut s = Session::new();
    run(&mut s, "file.new", json!({"name": "empty"}));
    setups.push(("empty", s));
    let mut s = Session::new();
    run(&mut s, "file.new", json!({"name": "emptied", "seq": "GAATTCATG"}));
    run(&mut s, "seq.delete", json!({"start": 1, "end": 9}));
    assert_eq!(s.docs[0].record.seq.len(), 0);
    setups.push(("emptied", s));
    let mut s = Session::new();
    run(&mut s, "file.new", json!({"name": "one", "topology": "circular", "seq": "A"}));
    setups.push(("one", s));
    for (what, s) in &mut setups {
        for (id, p) in &calls {
            if let Err(e) = execute(s, id, p) {
                assert!(!e.to_string().is_empty(), "{what} {id}");
            }
        }
    }
}

/// R5: a SnapGene file has no save path and carries the reader's notices
#[test]
fn a_dna_file_has_no_save_path_and_keeps_its_notices() {
    let dir = repo().join("tests/corpus-local/snapgene");
    let Ok(entries) = std::fs::read_dir(&dir) else {
        println!("skipped: {} is missing (local SnapGene files are not committed)", dir.display());
        return;
    };
    let mut files: Vec<PathBuf> = entries.map(|e| e.unwrap().path()).filter(|p| p.extension().is_some_and(|e| e == "dna")).collect();
    files.sort();
    let Some(file) = files.first() else {
        println!("skipped: no .dna file in {}", dir.display());
        return;
    };
    let name = file.file_name().unwrap().to_str().unwrap();
    let loaded = bench_formats::read(&std::fs::read(file).unwrap(), name).unwrap();
    let mut s = Session::new();
    let r = run(&mut s, "file.open", json!({"path": file.display().to_string()}));
    assert_eq!(r["notices"], json!(loaded.notices));
    let d = &s.docs[0];
    assert!(d.path.is_none());
    assert_eq!(d.notices, loaded.notices);
    assert!(!d.notices.is_empty(), "every real file has packets that are not imported");
    let err = execute(&mut s, "file.save", &json!({})).unwrap_err().to_string();
    assert!(err.contains("file.save_as"), "{err}");
}

/// Undo keeps whole snapshots but never more than 256 MiB of them
#[test]
fn undo_memory_is_capped_by_bytes() {
    let mut s = Session::new();
    let mut x: u64 = 0x9E37_79B9_7F4A_7C15;
    let seq: String = (0..4_600_000)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            b"ACGT"[(x & 3) as usize] as char
        })
        .collect();
    run(&mut s, "file.new", json!({"name": "genome", "seq": seq}));
    for i in 0..100 {
        run(&mut s, "seq.insert", json!({"at": 1 + i * 1000, "bases": "A"}));
    }
    let bytes = s.docs[0].undo_bytes();
    assert!(bytes <= 256 << 20, "{bytes}");
    assert!(bytes > 200 << 20, "the cap drops the oldest steps, not all of them: {bytes}");
    assert!(s.undo_bytes() <= 256 << 20);
    for _ in 0..10 {
        run(&mut s, "edit.undo", json!({}));
    }
    assert_eq!(s.docs[0].record.seq.len(), 4_600_090);
    assert!(s.undo_bytes() <= 256 << 20);
}

/// The step cap: 200 undo steps per document, oldest dropped first
#[test]
fn undo_keeps_200_steps() {
    let mut s = Session::new();
    run(&mut s, "file.new", json!({"name": "t", "seq": "A"}));
    for _ in 0..250 {
        run(&mut s, "seq.insert", json!({"at": 1, "bases": "C"}));
    }
    let mut n = 0;
    while execute(&mut s, "edit.undo", &json!({})).is_ok() {
        n += 1;
    }
    assert_eq!(n, 200);
    assert_eq!(s.docs[0].record.seq.len(), 51);
}

/// Fix round 1 (I1): `at: len + 1` appends on a circle too (core treats the end of a circle as 0)
#[test]
fn circular_insert_at_the_end_appends() {
    let mut s = Session::new();
    run(&mut s, "file.new", json!({"name": "c", "topology": "circular", "seq": "AACCGGTT"}));
    run(&mut s, "feature.add", json!({"start": 7, "end": 2, "type": "misc_feature", "name": "wrap"}));
    run(&mut s, "feature.add", json!({"start": 3, "end": 5, "type": "misc_feature", "name": "mid"}));
    let locations = |s: &mut Session| -> Vec<String> {
        run(s, "feature.list", json!({})).as_array().unwrap().iter().map(|f| f["location"].as_str().unwrap().to_string()).collect()
    };
    assert_eq!(locations(&mut s), ["join(7..8,1..2)", "3..5"]);

    let r = run(&mut s, "seq.insert", json!({"at": 9, "bases": "GG"}));
    assert_eq!(s.docs[0].record.seq, b"AACCGGTTGG", "appended, not prepended");
    assert_eq!(locations(&mut s), ["join(7..10,1..2)", "3..5"], "the origin-spanning feature grows, the others stay put");
    let kinds: Vec<&str> = r["warnings"].as_array().unwrap().iter().map(|w| w["kind"].as_str().unwrap()).collect();
    assert_eq!(kinds, ["grown"], "{r}");
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.docs[0].record.seq, b"AACCGGTT", "one undo step");

    run(&mut s, "seq.insert", json!({"at": 1, "bases": "C"}));
    assert_eq!(s.docs[0].record.seq, b"CAACCGGTT", "at 1 prepends");
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "seq.insert", json!({"at": 4, "bases": "T"}));
    assert_eq!(s.docs[0].record.seq, b"AACTCGGTT", "before base 4");
    assert_eq!(locations(&mut s), ["join(8..9,1..2)", "3..6"]);

    let len = s.docs[0].record.seq.len();
    let sel = run(&mut s, "seq.select", json!({"caret": len + 1}));
    assert_eq!(sel["selection"], json!({"kind": "caret", "at": len + 1}), "the caret after the last base stays at the end");
    assert_eq!(s.docs[0].selection, bench_life_engine::Selection::Caret(len));
}

#[test]
fn translating_a_feature_uses_its_genetic_code_and_refuses_unknown_ones() {
    let (mut s, _) = opened("alt_codes.gb");
    let want = oracle("alt_codes.json");
    let cds: Vec<u64> =
        run(&mut s, "feature.list", json!({})).as_array().unwrap().iter().filter(|f| f["type"] == "CDS").map(|f| f["index"].as_u64().unwrap()).collect();
    assert_eq!(cds, [2, 3], "feature 1 is the source");
    for i in cds {
        // the oracle numbers features from 0
        assert_eq!(run(&mut s, "seq.translate", json!({"feature": i}))["protein"], want["translations"][(i - 1).to_string()], "feature {i}");
    }
    let text = std::fs::read_to_string(repo().join("tests/corpus/alt_codes.gb")).unwrap().replace("/transl_table=6", "/transl_table=7");
    let mut s = Session::new();
    s.open_bytes("alt7.gb", text.as_bytes()).unwrap();
    let e = execute(&mut s, "seq.translate", &json!({"feature": 3})).unwrap_err().to_string();
    assert!(e.contains("translation table 7 is not supported"), "{e}");
}
