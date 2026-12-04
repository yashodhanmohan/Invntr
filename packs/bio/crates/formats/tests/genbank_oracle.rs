//! Compare LifeCraft's reading of every corpus file with Biopython's frozen answers
//! (`tests/oracle/expected/*.json`, conventions in `tests/oracle/README.md`).

mod common;

use bench_core::{LocationOp, Record, Strand, Topology};
use serde_json::Value;
use sha2::{Digest, Sha256};

fn expected(stem: &str, index: usize, count: usize) -> Value {
    let name = if count == 1 { format!("{stem}.json") } else { format!("{stem}.{index}.json") };
    let text = std::fs::read_to_string(common::repo().join("tests/oracle/expected").join(&name)).unwrap();
    serde_json::from_str(&text).unwrap()
}

fn sha_upper(seq: &[u8]) -> String {
    let upper: Vec<u8> = seq.iter().map(u8::to_ascii_uppercase).collect();
    Sha256::digest(&upper).iter().map(|b| format!("{b:02x}")).collect()
}

/// Biopython keeps qualifiers as a dict of lists: grouped by key, keys in order of first appearance.
fn grouped(rec_q: &[bench_core::Qualifier]) -> Vec<(String, String)> {
    let mut keys: Vec<&str> = Vec::new();
    for q in rec_q {
        if !keys.contains(&q.key.as_str()) {
            keys.push(&q.key);
        }
    }
    let mut out = Vec::new();
    for k in keys {
        for q in rec_q.iter().filter(|q| q.key == k) {
            out.push((q.key.clone(), q.value.clone().unwrap_or_default()));
        }
    }
    out
}

fn check_record(file: &str, rec: &Record, exp: &Value) {
    let ctx = |what: &str| format!("{file} {}: {what}", rec.name);
    assert_eq!(rec.name, exp["name"].as_str().unwrap(), "{}", ctx("name"));
    let topo = match rec.topology {
        Topology::Linear => "linear",
        Topology::Circular => "circular",
    };
    assert_eq!(topo, exp["topology"].as_str().unwrap(), "{}", ctx("topology"));
    assert_eq!(rec.seq.len() as u64, exp["length"].as_u64().unwrap(), "{}", ctx("length"));
    assert_eq!(sha_upper(&rec.seq), exp["seq_sha256"].as_str().unwrap(), "{}", ctx("seq_sha256"));
    let feats = exp["features"].as_array().unwrap();
    assert_eq!(rec.features.len(), feats.len(), "{}", ctx("feature count"));
    for (i, (f, e)) in rec.features.iter().zip(feats).enumerate() {
        let ctx = |what: &str| format!("{file} {} feature {i} ({}): {what}", rec.name, f.kind);
        assert_eq!(f.kind, e["type"].as_str().unwrap(), "{}", ctx("type"));
        assert!(f.location.verbatim.is_none(), "{}", ctx("location kept verbatim"));
        let spans: Vec<(u64, u64, i64)> =
            f.location.spans.iter().map(|s| (s.start as u64, s.end as u64, if s.strand == Strand::Forward { 1 } else { -1 })).collect();
        let exp_spans: Vec<(u64, u64, i64)> =
            e["location"].as_array().unwrap().iter().map(|p| (p[0].as_u64().unwrap(), p[1].as_u64().unwrap(), p[2].as_i64().unwrap())).collect();
        assert_eq!(spans, exp_spans, "{}", ctx("spans"));
        let op = match f.location.op {
            LocationOp::Single => None,
            LocationOp::Join => Some("join"),
            LocationOp::Order => Some("order"),
        };
        assert_eq!(op, e["operator"].as_str(), "{}", ctx("operator"));
        let lowest = f.location.spans.iter().min_by_key(|s| s.start).unwrap();
        let highest = f.location.spans.iter().max_by_key(|s| s.end).unwrap();
        assert_eq!(lowest.partial_start, e["partial_start"].as_bool().unwrap(), "{}", ctx("partial_start"));
        assert_eq!(highest.partial_end, e["partial_end"].as_bool().unwrap(), "{}", ctx("partial_end"));
        let exp_q: Vec<(String, String)> =
            e["qualifiers"].as_array().unwrap().iter().map(|q| (q[0].as_str().unwrap().to_string(), q[1].as_str().unwrap_or_default().to_string())).collect();
        assert_eq!(grouped(&f.qualifiers), exp_q, "{}", ctx("qualifiers"));
    }
}

#[test]
fn every_genbank_file_matches_the_oracle() {
    let mut records = 0;
    for path in common::corpus_files(&["gb"]) {
        let file = path.file_name().unwrap().to_str().unwrap().to_string();
        let stem = path.file_stem().unwrap().to_str().unwrap().to_string();
        let loaded = common::read_file(&path);
        assert_eq!(loaded.format, bench_formats::Format::GenBank, "{file}");
        let n = loaded.records.len();
        for (i, rec) in loaded.records.iter().enumerate() {
            check_record(&file, rec, &expected(&stem, i, n));
            records += 1;
        }
    }
    assert_eq!(records, 14);
}

#[test]
fn every_fasta_file_matches_the_oracle() {
    for path in common::corpus_files(&["fasta"]) {
        let file = path.file_name().unwrap().to_str().unwrap().to_string();
        let stem = path.file_stem().unwrap().to_str().unwrap().to_string();
        let loaded = common::read_file(&path);
        assert_eq!(loaded.format, bench_formats::Format::Fasta, "{file}");
        let n = loaded.records.len();
        for (i, rec) in loaded.records.iter().enumerate() {
            check_record(&file, rec, &expected(&stem, i, n));
        }
    }
}

#[test]
fn record_counts() {
    let count = |f: &str| common::read_file(&common::repo().join("tests/corpus").join(f)).records.len();
    assert_eq!(count("multi.gb"), 2);
    assert_eq!(count("two.fasta"), 2);
    assert_eq!(count("wrap_orf.gb"), 2);
    assert_eq!(count("L09137.gb"), 1);
}

#[test]
fn the_corpus_has_wrapped_notes_and_translations() {
    // Both join rules are only proven if the oracle comparison above meets them.
    let text = std::fs::read_to_string(common::repo().join("tests/corpus/NC_001416.gb")).unwrap();
    let wrapped = |key: &str| {
        let lines: Vec<&str> = text.lines().collect();
        lines.windows(2).any(|w| {
            let a = w[0].trim_start();
            a.starts_with(&format!("/{key}=\"")) && a.matches('"').count() == 1 && !w[1].trim_start().starts_with('/')
        })
    };
    assert!(wrapped("translation"));
    let any_note = common::corpus_files(&["gb"]).iter().any(|p| {
        let t = std::fs::read_to_string(p).unwrap();
        let lines: Vec<&str> = t.lines().collect();
        lines.windows(2).any(|w| {
            let a = w[0].trim_start();
            a.starts_with("/note=\"") && a.matches('"').count() == 1 && !w[1].trim_start().starts_with('/')
        })
    });
    assert!(any_note);
}
