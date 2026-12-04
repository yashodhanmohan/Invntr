//! A construct history written as GenBank, read back and parsed again is the same history.
//!
//! This is the test the one-line-per-step format depends on: the GenBank writer must keep a
//! header line as it is and never re-wrap it, however long it is.

use bench_bio::{HISTORY_HEADER, History, MAX_LINE, MAX_STEPS, Step, StepKind};
use bench_core::{Header, Record, Topology};
use bench_formats::{Format, genbank, read};

fn step(kind: StepKind, keys: &[(&str, &str)], refs: &[usize]) -> Step {
    Step { kind, keys: keys.iter().map(|(k, v)| ((*k).to_string(), (*v).to_string())).collect(), refs: refs.to_vec() }
}

#[test]
fn a_history_survives_genbank_write_and_read() {
    let mut h = History::default();
    h.push(step(StepKind::Pcr, &[("parent", "pBR322"), ("fp", "9f86d081"), ("region", "86..1276")], &[]));
    // a line well past GenBank's conventional 80-column wrap: a re-wrapper would break it in two
    h.push(step(StepKind::Digest, &[("parent", &"pLongNameOfAPlasmid".repeat(5)), ("fragment", "2")], &[0]));
    h.push(step(StepKind::Ligate, &[("result", "circular"), ("len", "3878")], &[1, 0]));

    let mut rec = Record {
        name: "construct".into(),
        topology: Topology::Circular,
        seq: b"ACGTACGTACGTACGTACGTAA".to_vec(),
        features: Vec::new(),
        header: Header { locus_name: "construct".into(), locus_rest: "DNA SYN 10-NOV-2026".into(), blocks: vec![("DEFINITION".into(), "a construct".into())] },
    };
    h.write_to(&mut rec).unwrap();

    let text = genbank::write(&rec);
    let start = text.lines().position(|l| l.starts_with("COMMENT")).unwrap_or_else(|| panic!("no COMMENT block:\n{text}"));
    let block: Vec<&str> = text.lines().skip(start).take_while(|l| l.starts_with("COMMENT") || l.starts_with("    ")).collect();
    assert_eq!(block.len(), 4, "the block is not one header line and three step lines:\n{text}");
    assert!(block[0].ends_with(HISTORY_HEADER), "{}", block[0]);
    assert!(block[2].chars().count() > 80, "the long step line cannot catch a re-wrapper: {}", block[2]);
    for line in text.lines().take_while(|l| !l.starts_with("FEATURES")) {
        assert!(line.chars().count() <= MAX_LINE, "a header line is over MAX_LINE: {line}");
    }

    let again = read(text.as_bytes(), "construct.gb").unwrap();
    assert_eq!(again.format, Format::GenBank);
    assert_eq!(again.records.len(), 1);
    let read_back = &again.records[0];
    assert_eq!(read_back.seq, rec.seq);
    let parsed = History::of_record(read_back);
    assert_eq!(parsed.steps, h.steps, "the history changed on the way through a file");
    assert_eq!(parsed.steps[2].refs, vec![1, 0], "a step reference changed");
    assert!(parsed.steps.iter().all(|s| s.kind != StepKind::Unknown), "a step came back unreadable");

    // and writing the reopened record gives the same text again
    assert_eq!(genbank::write(read_back), text);
}

/// The `…` of the dropped-count line is the only character of the format that is not ASCII, so it
/// is the one that a reader or writer could change on the way through a file. If it did, the count
/// would read back as an unreadable line and the next cap would write over it.
#[test]
fn a_capped_history_survives_genbank_write_and_read() {
    let mut h = History::default();
    for i in 0..600 {
        h.push(step(StepKind::Edit, &[("at", &i.to_string()), ("kind", "insert")], &[]));
    }
    assert_eq!(h.steps[0].dropped_count(), Some(101));

    let mut rec = Record {
        name: "construct".into(),
        topology: Topology::Circular,
        seq: b"ACGTACGTACGTACGTACGTAA".to_vec(),
        features: Vec::new(),
        header: Header::default(),
    };
    h.write_to(&mut rec).unwrap();
    let text = genbank::write(&rec);
    assert!(text.contains("… 101 earlier steps dropped"), "the dropped-count line is not in the file");

    let again = read(text.as_bytes(), "construct.gb").unwrap();
    let read_back = again.records.first().unwrap();
    let parsed = History::of_record(read_back);
    assert_eq!(parsed.steps.len(), MAX_STEPS);
    assert_eq!(parsed.steps[0].dropped_count(), Some(101), "the dropped count did not survive the file");
    assert_eq!(parsed.steps, h.steps);
    assert_eq!(genbank::write(read_back), text);
}
