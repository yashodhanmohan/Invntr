//! The LOCUS line LifeCraft writes, against the shapes Biopython reads
//! (`tests/oracle/expected/locus.json`, built by `dump_locus.py`).
//!
//! A record opened from FASTA or SnapGene `.dna` has no molecule type. Saved circular, the old
//! writer ended the line right after `circular`, and Biopython 1.88 refused the whole file
//! ("LOCUS line does not contain space at position 64"). Here every record the writer can reach
//! must give a line the oracle accepted: read without an error or a warning, with the name,
//! length and topology that were written.

mod common;

use bench_core::{Record, Topology};
use bench_formats::genbank;
use serde_json::Value;

fn oracle_root() -> Value {
    let text = std::fs::read_to_string(common::repo().join("tests/oracle/expected/locus.json")).unwrap();
    serde_json::from_str(&text).unwrap()
}

fn oracle() -> Vec<Value> {
    v_array(&oracle_root()["entries"])
}

fn v_array(v: &Value) -> Vec<Value> {
    v.as_array().unwrap().clone()
}

fn locus_line(rec: &Record) -> String {
    genbank::write(rec).lines().next().unwrap().to_string()
}

/// The oracle's entry for exactly this line, or a failure that shows the line
fn entry<'a>(oracle: &'a [Value], line: &str) -> &'a Value {
    oracle.iter().find(|e| e["line"] == line).unwrap_or_else(|| panic!("the oracle has no entry for the line {line:?}"))
}

fn fasta(name: &str, len: usize) -> Record {
    let seq = "ACGT".repeat(len.div_ceil(4));
    let text = format!(">{name} a record from FASTA\n{}\n", &seq[..len]);
    bench_formats::read(text.as_bytes(), "x.fasta").unwrap().records.remove(0)
}

fn dna_file() -> Record {
    common::read_file(&common::repo().join("tests/corpus/synthetic_valid.dna")).records.remove(0)
}

fn with(mut rec: Record, topology: Topology) -> Record {
    rec.topology = topology;
    rec
}

fn topology_name(t: Topology) -> &'static str {
    match t {
        Topology::Linear => "linear",
        Topology::Circular => "circular",
    }
}

#[test]
fn every_record_without_a_molecule_type_writes_a_locus_line_biopython_reads() {
    let oracle = oracle();
    let cases = [
        ("FASTA AF234296.1", fasta("AF234296.1", 8958)),
        ("FASTA, 20-character name", fasta("pUC19_with_insert_v2", 8958)),
        // 13 characters in 14 bytes: the columns count characters, as Biopython does
        ("FASTA, non-ASCII name", fasta("pUC19_\u{394}ins_v2", 8958)),
        ("FASTA, 20 characters and a 7-digit length", fasta("twenty_characters_ab", 1_000_000)),
        (".dna", dna_file()),
    ];
    for (what, rec) in cases {
        assert_eq!(rec.header.locus_rest, "DNA", "{what}: LifeCraft records hold DNA only, and say so");
        for topology in [Topology::Linear, Topology::Circular] {
            let line = locus_line(&with(rec.clone(), topology));
            let e = entry(&oracle, &line);
            assert_eq!(e["topology_in"], topology_name(topology), "{what}: {line:?}");
            assert!(e["accepted"].as_bool().unwrap(), "{what} {topology:?}: Biopython does not read {line:?}: {e}");
            // LifeCraft opens DNA only, so the molecule type it writes is true
            assert_eq!(e["mol_in"], "DNA", "{what}: {line:?}");
            assert_eq!(e["molecule_type"], "DNA", "{what}: {line:?}");
        }
    }
}

#[test]
fn the_oracle_refuses_the_lines_the_old_writer_wrote() {
    // the regression pinned: a line that ends right after `circular` is refused
    let oracle = oracle();
    let old = oracle.iter().find(|e| e["name_in"] == "AF234296.1" && e["mol_in"] == "" && e["topology_in"] == "circular" && e["end"] == "trimmed").unwrap();
    assert_eq!(old["line"], "LOCUS       AF234296.1              8958 bp            circular");
    assert!(old["error"].as_str().unwrap().contains("position 64"), "{old}");
    assert_ne!(locus_line(&with(fasta("AF234296.1", 8958), Topology::Circular)), old["line"].as_str().unwrap());
}

/// A record named `name` as LifeCraft names its products: the name as given, the LOCUS name its
/// words joined with `_`
fn named(name: &str, len: usize, topology: Topology) -> Record {
    let mut rec = with(fasta("x", len), topology);
    rec.name = name.to_string();
    rec.header.locus_name = name.split_whitespace().collect::<Vec<_>>().join("_");
    rec
}

fn read_back(rec: &Record) -> (String, Record) {
    let text = genbank::write(rec);
    let again = bench_formats::read(text.as_bytes(), "again.gb").unwrap_or_else(|e| panic!("{e}\n{text}"));
    (text, again.records.into_iter().next().unwrap())
}

/// The lines of the `LifeCraft name` COMMENT block in written text
fn name_block(text: &str) -> Vec<String> {
    let mut lines = text.lines().skip_while(|l| !l.starts_with("COMMENT     LifeCraft name \""));
    let Some(first) = lines.next() else { return Vec::new() };
    let mut out = vec![first["COMMENT     ".len()..].to_string()];
    out.extend(lines.take_while(|l| l.starts_with("            ")).map(|l| l.trim_start().to_string()));
    out
}

#[test]
fn a_name_too_long_for_the_locus_columns_is_shortened_there_and_kept_whole_in_a_comment() {
    // columns 13-40 hold the name and the length; past that Biopython reads the name and length
    // only and loses the topology. The LOCUS line gets a name that fits, and the full name goes in
    // a COMMENT line LifeCraft reads back
    let oracle = oracle();
    let comments = v_array(&oracle_root()["comments"]);
    let long_construct = "pUC19_backbone_fragment_1+insert_fragment_2_from_pBR322_with_a_long_tail_".repeat(2);
    let cases: [(&str, &str); 8] = [
        // names that fit but are not a printable-ASCII word: what the LOCUS line holds is not the
        // name, so the name is kept too (a PCR product's spaces; UTF-8 a cp1252 reader would
        // read as other characters, moving the columns)
        ("SYNPUC19CV PCR F1-R1", "SYNPUC19CV_PCR_F1-R1"),
        ("pUC19_\u{394}ins_v2", "pUC19__ins_v2"),
        ("pUC\u{1f9ec}", "pUC_"),
        ("pUC19 PCR M13-fwd-M13-rev", "pUC19_PCR_M13-fwd-M13-r"),
        ("pUC19_backbone_fragment_1", "pUC19_backbone_fragment"),
        ("pUC19_backbone_fragment_1+insert_fragment_2", "pUC19_backbone_fragment"),
        (&long_construct, "pUC19_backbone_fragment"),
        ("pUC19_\u{394}ins_v2_with_a_long_tail", "pUC19__ins_v2_with_a_lo"),
    ];
    for (name, short) in cases {
        for topology in [Topology::Linear, Topology::Circular] {
            let rec = named(name, 8958, topology);
            let line = locus_line(&rec);
            let e = entry(&oracle, &line);
            assert_eq!(e["name_in"], short, "{name}: {line:?}");
            assert!(e["accepted"].as_bool().unwrap(), "{name}: Biopython does not read {line:?}: {e}");
            assert!(line.bytes().all(|b| b == b' ' || b.is_ascii_graphic()), "{name}: the LOCUS line is printable ASCII: {line:?}");
            let (text, again) = read_back(&rec);
            assert_eq!(again, rec, "{name}: the full name comes back, and nothing else changes");
            assert!(text.is_ascii(), "{name}: the whole file is ASCII");
            let block = name_block(&text);
            assert!(!block.is_empty(), "{name}: no name comment in\n{text}");
            if let Some(c) = comments.iter().find(|c| c["full_name"] == name) {
                assert_eq!(c["locus_name"], short);
                assert_eq!(c["comment_lines"], serde_json::json!(block), "{name}: the block as the oracle wrote it");
                assert!(c["accepted"].as_bool().unwrap(), "{c}");
            }
            // a notice only when the LOCUS name was cut short, a loss for other tools; a name that
            // fits and only had spaces or non-ASCII made `_` is restored by LifeCraft, said nothing
            if name.chars().count() > short.chars().count() {
                let notice = genbank::locus_notice(&rec).unwrap_or_else(|| panic!("no notice for {name}"));
                assert!(notice.contains(&format!("shortened to {short}:")) && notice.contains("LifeCraft name"), "{notice}");
            } else {
                assert_eq!(genbank::locus_notice(&rec), None, "{name}: fits, only made one ASCII word");
            }
        }
    }
    for full in [
        "pUC19 PCR M13-fwd-M13-rev",
        long_construct.as_str(),
        "pUC19_\u{394}ins_v2_with_a_long_tail",
        "SYNPUC19CV PCR F1-R1",
        "pUC19_\u{394}ins_v2",
        "pUC\u{1f9ec}",
    ] {
        assert!(comments.iter().any(|c| c["full_name"] == full), "the oracle covers {full}");
    }
    // a 7-digit length leaves room for 20
    let rec = named("twenty_one_characters", 1_000_000, Topology::Circular);
    assert!(!entry(&oracle, &format!("{:<79}", "LOCUS       twenty_one_characters 1000000 bp    DNA     circular"))["accepted"].as_bool().unwrap());
    assert_eq!(locus_line(&rec), format!("{:<79}", "LOCUS       twenty_one_character 1000000 bp    DNA     circular"));
    assert_eq!(read_back(&rec).1, rec);
    // short names with spaces come back exactly too
    for name in ["pUC19 v2", " abc", "a\tb", "x  y"] {
        let rec = named(name, 8958, Topology::Linear);
        assert_eq!(read_back(&rec).1, rec, "{name:?}");
    }
    // a printable-ASCII word that fits is written as it always was, with no comment
    for rec in [fasta("AF234296.1", 8958), fasta("pUC19_with_insert_v2", 8958), fasta("twenty_characters_ab", 1_000_000), dna_file()] {
        assert_eq!(genbank::locus_notice(&rec), None, "{}", rec.name);
        assert!(!genbank::write(&rec).contains("LifeCraft name"), "{}", rec.name);
    }
}

#[test]
fn a_definition_is_never_touched_by_the_name_comment() {
    let mut rec = named("pUC19 PCR M13-fwd-M13-rev", 8958, Topology::Circular);
    rec.header.blocks.insert(0, ("DEFINITION".into(), "the real definition".into()));
    let (text, again) = read_back(&rec);
    assert!(text.contains("\nDEFINITION  the real definition\n"), "{text}");
    assert_eq!(again, rec);
}

#[test]
fn a_records_own_comment_that_looks_like_a_name_is_not_misread() {
    // the LOCUS name is not what LifeCraft would shorten that name to: the comment is a comment
    let text = "LOCUS       short                     10 bp    DNA     linear                   \n\
COMMENT     LifeCraft name \"a_name_long_enough_to_be_shortened_by_the_writer\"\n\
FEATURES             Location/Qualifiers\nORIGIN\n        1 acgtacgtac\n//\n";
    let rec = bench_formats::read(text.as_bytes(), "x.gb").unwrap().records.remove(0);
    assert_eq!(rec.name, "short");
    assert!(rec.header.blocks.iter().any(|(k, v)| k == "COMMENT" && v.contains("a_name_long_enough")), "{:?}", rec.header.blocks);
    assert_eq!(read_back(&rec).1, rec);
    // a name that fits never goes in a comment, so a comment naming one is a comment too
    let text = text.replace("a_name_long_enough_to_be_shortened_by_the_writer", "short");
    let rec = bench_formats::read(text.as_bytes(), "x.gb").unwrap().records.remove(0);
    assert!(rec.header.blocks.iter().any(|(k, v)| k == "COMMENT" && v.contains("short")), "{:?}", rec.header.blocks);
    // a broken escape is a comment as well
    let text = text.replace("\"short\"", "\"short_but_long_enough_to_be_shortened\\q\"");
    let rec = bench_formats::read(text.as_bytes(), "x.gb").unwrap().records.remove(0);
    assert_eq!(rec.name, "short");
    // the record already carries such a comment and its own name is long: both survive
    let mut rec = named("pUC19 PCR M13-fwd-M13-rev", 8958, Topology::Circular);
    rec.header.blocks.push(("COMMENT".into(), "LifeCraft name \"pUC19 PCR M13-fwd-M13-rev\"".into()));
    assert_eq!(read_back(&rec).1, rec);
}

#[test]
fn an_unterminated_escape_makes_the_block_an_ordinary_comment() {
    // `\u{394}x\u{41` would be "ΔxA", whose LOCUS word is `_xA`: without its `}` it is no name
    let text = "LOCUS       _xA                       10 bp    DNA     linear                   \n\
COMMENT     LifeCraft name \"\\u{394}x\\u{41\"\n\
FEATURES             Location/Qualifiers\nORIGIN\n        1 acgtacgtac\n//\n";
    let rec = bench_formats::read(text.as_bytes(), "x.gb").unwrap().records.remove(0);
    assert_eq!(rec.name, "_xA");
    assert!(rec.header.blocks.iter().any(|(k, v)| k == "COMMENT" && v.contains("u{41")), "{:?}", rec.header.blocks);
    // the same block closed is a name
    let rec = bench_formats::read(text.replace("u{41\"", "u{41}\"").as_bytes(), "x.gb").unwrap().records.remove(0);
    assert_eq!(rec.name, "\u{394}xA");
}

#[test]
fn hostile_names_are_written_so_they_read_back_whole() {
    let tab_and_bell = "a\tb\u{7}c\u{1b}[31m\u{202e}\u{a0}d\\e\"f";
    let huge = "\u{394}x \"".repeat(2_500);
    for name in [tab_and_bell, "\u{86}", huge.as_str(), "x\u{2028}y"] {
        let rec = named(name, 8958, Topology::Circular);
        let (text, again) = read_back(&rec);
        let locus = text.lines().next().unwrap();
        assert!(locus.is_ascii() && locus.chars().count() == 79, "{name:?}: {locus:?}");
        assert!(text.is_ascii() || !text.contains("LifeCraft name"), "the name comment is ASCII");
        assert!(text.lines().all(|l| l.chars().count() <= 80 || !l.starts_with(' ') || l.starts_with("        ")), "{name:?}");
        assert_eq!(again, rec, "{name:?}");
    }
}

#[test]
fn a_locus_line_from_a_real_genbank_file_is_written_back_unchanged() {
    for path in common::corpus_files(&["gb"]) {
        let text = std::fs::read_to_string(&path).unwrap();
        let loaded = common::read_file(&path);
        if path.file_name().unwrap() == "messy.gb" {
            continue; // trailing spaces on its LOCUS line are the mess
        }
        let want: Vec<&str> = text.lines().filter(|l| l.starts_with("LOCUS")).collect();
        let got: Vec<String> = loaded.records.iter().map(locus_line).collect();
        assert_eq!(got, want, "{}", path.display());
        for rec in &loaded.records {
            assert_eq!(genbank::locus_notice(rec), None, "{}", path.display());
        }
    }
}
