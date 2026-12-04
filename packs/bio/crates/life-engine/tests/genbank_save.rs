//! What `file.save_as` writes as GenBank for records with no LOCUS line of their own (UC-LIFE-01
//! replay). The shapes Biopython reads are in `tests/oracle/expected/locus.json`; the formats
//! crate's `locus_oracle` test checks the writer against it. Here: the commands reach that writer,
//! and what it cannot write the way readers expect is said in `notices`.

use bench_life_engine::{Session, execute};
use serde_json::{Value, json};

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    execute(s, id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"))
}

fn scratch(test: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("lc-genbank-save-{test}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn open_fasta(s: &mut Session, dir: &std::path::Path, name: &str, len: usize) -> u64 {
    let path = dir.join("in.fa");
    std::fs::write(&path, format!(">{name} from FASTA\n{}\n", &"ACGT".repeat(len.div_ceil(4))[..len])).unwrap();
    run(s, "file.open", json!({"path": path.display().to_string()}))["docs"][0].as_u64().unwrap()
}

#[test]
fn save_as_genbank_of_a_circular_fasta_record_writes_the_padded_locus_line() {
    let dir = scratch("circular");
    let mut s = Session::new();
    let doc = open_fasta(&mut s, &dir, "AF234296.1", 8958);
    run(&mut s, "seq.topology", json!({"doc": doc, "circular": true}));
    let out = dir.join("x.gb").display().to_string();
    let r = run(&mut s, "file.save_as", json!({"doc": doc, "path": out}));
    assert_eq!(r["notices"], json!([]), "{r}");
    let text = std::fs::read_to_string(&out).unwrap();
    assert_eq!(text.lines().next().unwrap(), format!("{:<79}", "LOCUS       AF234296.1              8958 bp    DNA     circular"));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn save_as_genbank_shortens_a_long_name_in_the_locus_line_says_so_and_keeps_it() {
    let dir = scratch("long");
    let mut s = Session::new();
    let doc = open_fasta(&mut s, &dir, "a_thirty_character_record_name", 8958);
    run(&mut s, "seq.topology", json!({"doc": doc, "circular": true}));
    let out = dir.join("x.gb").display().to_string();
    let r = run(&mut s, "file.save_as", json!({"doc": doc, "path": out}));
    let notices = r["notices"].to_string();
    assert!(notices.contains("shortened to a_thirty_character_reco") && notices.contains("LifeCraft name"), "{r}");
    assert_eq!(r["copy"], false, "{r}");
    let text = std::fs::read_to_string(&out).unwrap();
    assert_eq!(text.lines().next().unwrap(), format!("{:<79}", "LOCUS       a_thirty_character_reco 8958 bp    DNA     circular"));
    let back = bench_formats::read(text.as_bytes(), "x.gb").unwrap();
    assert_eq!(back.records[0].name, "a_thirty_character_record_name");
    assert_eq!(back.records[0].topology, bench_core::Topology::Circular);
    let _ = std::fs::remove_dir_all(dir);
}

/// Save `doc` as GenBank, open the file, and return the name it opens with and the notices
fn save_and_reopen(s: &mut Session, doc: &Value, dir: &std::path::Path, file: &str) -> (String, String) {
    let out = dir.join(file).display().to_string();
    let r = run(s, "file.save_as", json!({"doc": doc, "path": out}));
    let opened = run(s, "file.open", json!({"path": out}))["docs"][0].as_u64().unwrap();
    let d = s.docs.iter().find(|d| u64::from(d.id.0) == opened).unwrap();
    (d.record.name.clone(), r["notices"].to_string())
}

#[test]
fn product_names_lifecraft_makes_come_back_whole_from_a_genbank_file() {
    let dir = scratch("products");
    let mut s = Session::new();
    let puc =
        bench_formats::read(&std::fs::read(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/corpus/L09137.gb")).unwrap(), "L09137.gb")
            .unwrap();
    let bases = String::from_utf8(puc.records[0].seq.clone()).unwrap();
    let parent = run(&mut s, "file.new", json!({"name": "pUC19_backbone_vector", "topology": "circular", "seq": bases}))["doc"].clone();
    // PCR: "<template> PCR <fwd>-<rev>"
    let pcr = run(
        &mut s,
        "pcr.run",
        json!({"doc": parent, "forward": {"sequence": "GTAAAACGACGGCCAGT", "name": "M13-fwd"}, "reverse": {"sequence": "CAGGAAACAGCTATGAC", "name": "M13-rev"}}),
    );
    // digest: "<parent> fragment <n>"
    let frag = run(&mut s, "digest.run", json!({"doc": parent, "enzymes": ["EcoRI", "HindIII"], "fragment": 1}));
    // clone: a name of more than 40 characters, as clone.run makes and takes them
    let long = "pUC19_backbone_vector+insert_from_pBR322_with_a_long_tail_\u{394}";
    let construct = run(
        &mut s,
        "clone.run",
        json!({"method": "restriction", "docs": [parent, frag["doc"]], "enzymes": ["EcoRI", "HindIII"], "circular": true, "assembly": 1, "name": long}),
    );
    for (i, made) in [pcr, frag, construct].iter().enumerate() {
        let doc = &made["doc"];
        let want = s.docs.iter().find(|d| Some(u64::from(d.id.0)) == doc.as_u64()).unwrap().record.name.clone();
        assert!(want.chars().count() > 23, "the case is a name too long for the LOCUS line: {want}");
        let (got, notices) = save_and_reopen(&mut s, doc, &dir, &format!("p{i}.gb"));
        assert_eq!(got, want);
        assert!(notices.contains("shortened"), "{notices}");
    }
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_pcr_product_with_spaces_in_its_name_keeps_it_and_history_check_finds_it_after_reopening() {
    // UC replay review R1-I1: "SYNPUC19CV PCR F1-R1" fits the LOCUS columns, but its spaces became
    // `_`, so the reopened product had another name and history.check lost the parent
    let dir = scratch("pcr-spaces");
    let corpus = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/corpus/L09137.gb");
    let mut s = Session::new();
    let parent = run(&mut s, "file.open", json!({"path": corpus.display().to_string()}))["docs"][0].clone();
    let pcr = run(
        &mut s,
        "pcr.run",
        json!({"doc": parent, "forward": {"sequence": "GTAAAACGACGGCCAGT", "name": "F1"}, "reverse": {"sequence": "CAGGAAACAGCTATGAC", "name": "R1"}}),
    );
    let frag = run(&mut s, "digest.run", json!({"doc": pcr["doc"], "enzymes": ["EcoRI"], "fragment": 1}));
    let name = |s: &Session, doc: &Value| s.docs.iter().find(|d| Some(u64::from(d.id.0)) == doc.as_u64()).unwrap().record.name.clone();
    assert_eq!(name(&s, &pcr["doc"]), "SYNPUC19CV PCR F1-R1");
    let before = run(&mut s, "history.check", json!({"doc": frag["doc"]}));
    let (p, f) = (dir.join("pcr.gb").display().to_string(), dir.join("frag.gb").display().to_string());
    // the name fits: its spaces are `_` in the LOCUS line and the name is kept, with nothing to say
    let saved = run(&mut s, "file.save_as", json!({"doc": pcr["doc"], "path": p}));
    assert_eq!(saved["notices"], json!([]), "{saved}");
    run(&mut s, "file.save_as", json!({"doc": frag["doc"], "path": f}));
    let mut fresh = Session::new();
    let p2 = run(&mut fresh, "file.open", json!({"path": p}))["docs"][0].clone();
    let f2 = run(&mut fresh, "file.open", json!({"path": f}))["docs"][0].clone();
    assert_eq!(name(&fresh, &p2), "SYNPUC19CV PCR F1-R1");
    let after = run(&mut fresh, "history.check", json!({"doc": f2}));
    let product = |v: &Value| v["parents"].as_array().unwrap().iter().find(|x| x["record"] == "SYNPUC19CV PCR F1-R1").cloned().unwrap_or_else(|| panic!("{v}"));
    assert_eq!((product(&before)["open"].clone(), product(&before)["matches"].clone()), (json!(true), json!(true)), "{before}");
    assert_eq!((product(&after)["open"].clone(), product(&after)["matches"].clone()), (json!(true), json!(true)), "{after}");
    let _ = std::fs::remove_dir_all(dir);
}
