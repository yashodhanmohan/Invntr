//! Saving to FASTA never drops anything silently (R33): a plain Save refuses when FASTA can't hold
//! the document, and Save As FASTA of such a document writes a copy, says what it dropped, and
//! leaves the document bound to its own file and as dirty as it was.

use std::path::{Path, PathBuf};

use bench_life_engine::{Session, execute};
use serde_json::{Value, json};

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    execute(s, id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"))
}

/// A fresh temp folder holding a copy of corpus file `name` (or of `text`)
fn scratch(test: &str, name: &str, text: Option<&[u8]>) -> (PathBuf, String) {
    let dir = std::env::temp_dir().join(format!("lc-fasta-save-{test}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let bytes = match text {
        Some(t) => t.to_vec(),
        None => std::fs::read(repo().join("tests/corpus").join(name)).unwrap(),
    };
    let path = dir.join(name);
    std::fs::write(&path, bytes).unwrap();
    (dir, path.display().to_string())
}

fn open(s: &mut Session, path: &str) -> u64 {
    run(s, "file.open", json!({"path": path}))["docs"][0].as_u64().unwrap()
}

#[test]
fn fasta_turned_circular_then_plain_save_refuses() {
    let (dir, path) = scratch("circular", "plain.fasta", None);
    let before = std::fs::read(&path).unwrap();
    let mut s = Session::new();
    let doc = open(&mut s, &path);
    run(&mut s, "seq.topology", json!({"doc": doc, "circular": true}));
    let e = execute(&mut s, "file.save", &json!({"doc": doc})).unwrap_err().to_string();
    assert!(e.contains("circular") && e.contains("file.save_as") && e.contains("genbank"), "{e}");
    assert_eq!(std::fs::read(&path).unwrap(), before, "nothing written");
    assert!(s.docs[0].dirty, "the change is still unsaved");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn an_edited_fasta_with_a_description_saves_plainly() {
    // DEFINITION is the FASTA description: FASTA holds it, so it is no reason to refuse
    let (dir, path) = scratch("plain", "plain.fasta", None);
    let mut s = Session::new();
    let doc = open(&mut s, &path);
    run(&mut s, "seq.insert", json!({"doc": doc, "at": 1, "bases": "GG"}));
    let r = run(&mut s, "file.save", json!({"doc": doc}));
    assert_eq!(r["notices"], json!([]), "{r}");
    assert!(!s.docs[0].dirty);
    let back = bench_formats::read(&std::fs::read(&path).unwrap(), "plain.fasta").unwrap();
    assert!(back.records[0].seq.starts_with(b"GG"));
    assert_eq!(back.records[0].header.block("DEFINITION"), Some("hand-made 300 bp random sequence"));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn save_as_fasta_of_pbr322_stays_dirty() {
    let (dir, path) = scratch("pbr322", "J01749.gb", None);
    let fa = dir.join("pBR322.fa").display().to_string();
    let mut s = Session::new();
    let doc = open(&mut s, &path);
    run(&mut s, "seq.insert", json!({"doc": doc, "at": 1, "bases": "A"}));
    let r = run(&mut s, "file.save_as", json!({"doc": doc, "path": fa, "format": "fasta"}));
    let notices: Vec<&str> = r["notices"].as_array().unwrap().iter().filter_map(Value::as_str).collect();
    let all = notices.join("\n");
    assert!(all.contains("features were not saved"), "{all}");
    assert!(all.contains("circular"), "{all}");
    assert!(all.contains("ACCESSION") && all.contains("REFERENCE"), "{all}");
    assert_eq!((r["dirty"].clone(), r["copy"].clone()), (json!(true), json!(true)), "{r}");
    // the copy is written ...
    let back = bench_formats::read(&std::fs::read(&fa).unwrap(), "pBR322.fa").unwrap();
    assert_eq!(back.records[0].seq.len(), 4362);
    // ... and the document is still the GenBank file, with its changes still unsaved
    let d = &s.docs[0];
    assert_eq!((d.path.as_deref(), d.format, d.dirty), (Some(path.as_str()), bench_formats::Format::GenBank, true));
    // so a plain Save still writes everything to the GenBank file
    run(&mut s, "file.save", json!({"doc": doc}));
    let gb = bench_formats::read(&std::fs::read(&path).unwrap(), "J01749.gb").unwrap();
    assert_eq!((gb.records[0].features.len(), gb.records[0].seq.len()), (s.docs[0].record.features.len(), 4362));
    assert!(!s.docs[0].dirty);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn save_as_fasta_of_an_unchanged_plasmid_leaves_it_clean_and_bound() {
    let (dir, path) = scratch("clean", "J01749.gb", None);
    let fa = dir.join("copy.fa").display().to_string();
    let mut s = Session::new();
    let doc = open(&mut s, &path);
    let r = run(&mut s, "file.save_as", json!({"doc": doc, "path": fa, "format": "fasta"}));
    assert_eq!(r["dirty"], json!(false));
    assert_eq!(s.docs[0].path.as_deref(), Some(path.as_str()));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn save_as_fasta_with_nothing_to_lose_rebinds_and_cleans() {
    let (dir, path) = scratch("rebind", "plain.fasta", None);
    let other = dir.join("other.fa").display().to_string();
    let mut s = Session::new();
    let doc = open(&mut s, &path);
    run(&mut s, "seq.insert", json!({"doc": doc, "at": 1, "bases": "T"}));
    let r = run(&mut s, "file.save_as", json!({"doc": doc, "path": other, "format": "fasta"}));
    assert_eq!((r["notices"].clone(), r["dirty"].clone(), r["copy"].clone()), (json!([]), json!(false), json!(false)), "{r}");
    assert_eq!(s.docs[0].path.as_deref(), Some(other.as_str()));
    assert_eq!(s.docs[0].format, bench_formats::Format::Fasta);
    // a new linear document without features has nothing FASTA can't hold either
    let new = run(&mut s, "file.new", json!({"name": "made", "seq": "ACGT"}))["doc"].as_u64().unwrap();
    let made = dir.join("made.fasta").display().to_string();
    let r = run(&mut s, "file.save_as", json!({"doc": new, "path": made, "format": "fasta"}));
    assert_eq!((r["notices"].clone(), r["copy"].clone()), (json!([]), json!(false)), "{r}");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn header_blocks_are_named_when_fasta_drops_them() {
    let gb = b"LOCUS       BARE                       8 bp    DNA     linear   SYN 08-NOV-2026\nDEFINITION  Bare record.\nACCESSION   BARE1\nKEYWORDS    test.\nFEATURES             Location/Qualifiers\nORIGIN\n        1 acgtacgt\n//\n";
    let (dir, path) = scratch("blocks", "bare.gb", Some(gb));
    let fa = dir.join("bare.fa").display().to_string();
    let mut s = Session::new();
    let doc = open(&mut s, &path);
    let r = run(&mut s, "file.save_as", json!({"doc": doc, "path": fa, "format": "fasta"}));
    let all = r["notices"].as_array().unwrap().iter().filter_map(Value::as_str).collect::<Vec<_>>().join("\n");
    assert!(all.contains("ACCESSION") && all.contains("KEYWORDS"), "{all}");
    assert!(!all.contains("DEFINITION") && !all.contains("FEATURES") && !all.contains("ORIGIN"), "{all}");
    assert_eq!(r["copy"], json!(true));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn fasta_comment_lines_are_reported_on_open_and_block_a_plain_save() {
    let text = b">x lab clone\n;from the lab book, p.12\n;checked 2026-11-08\nACGTACGTAC\n";
    let (dir, path) = scratch("comments", "x.fa", Some(text));
    let mut s = Session::new();
    let r = run(&mut s, "file.open", json!({"path": path}));
    assert!(r["notices"].as_array().unwrap().iter().any(|n| n.as_str().unwrap().contains("2 comment lines (;) are not kept")), "{r}");
    let doc = r["docs"][0].as_u64().unwrap();
    run(&mut s, "seq.insert", json!({"doc": doc, "at": 1, "bases": "A"}));
    let e = execute(&mut s, "file.save", &json!({"doc": doc})).unwrap_err().to_string();
    assert!(e.contains("2 comment lines") && e.contains("file.save_as"), "{e}");
    assert_eq!(std::fs::read(&path).unwrap(), text, "the comments are still in the file");
    // Save As FASTA writes a copy without them and says so
    let copy = dir.join("copy.fa").display().to_string();
    let r = run(&mut s, "file.save_as", json!({"doc": doc, "path": copy, "format": "fasta"}));
    assert!(r["notices"].as_array().unwrap().iter().any(|n| n.as_str().unwrap().contains("comment line")), "{r}");
    assert_eq!((s.docs[0].path.as_deref(), s.docs[0].dirty), (Some(path.as_str()), true));
    // Save As GenBank puts the document elsewhere: the FASTA file keeps its comments
    let gb = dir.join("x.gb").display().to_string();
    run(&mut s, "file.save_as", json!({"doc": doc, "path": gb, "format": "genbank"}));
    assert_eq!((s.docs[0].comment_lines, s.docs[0].dirty), (0, false));
    let _ = std::fs::remove_dir_all(dir);
}
