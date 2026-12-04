//! read -> write -> read gives an equal record, for every corpus file.

mod common;

use bench_formats::{Format, fasta, genbank, read};

#[test]
fn genbank_write_round_trips_every_corpus_file() {
    for path in common::corpus_files(&["gb", "fasta"]) {
        let file = path.file_name().unwrap().to_str().unwrap();
        for (i, rec) in common::read_file(&path).records.iter().enumerate() {
            let text = genbank::write(rec);
            let again = read(text.as_bytes(), "x.gb").unwrap_or_else(|e| panic!("{file} #{i}: {e}\n{text}"));
            assert_eq!(again.format, Format::GenBank);
            assert_eq!(again.records.len(), 1, "{file} #{i}");
            assert_eq!(&again.records[0], rec, "{file} #{i}");
            // writing is stable
            assert_eq!(genbank::write(&again.records[0]), text, "{file} #{i}");
        }
    }
}

#[test]
fn fasta_write_round_trips_fasta_files() {
    for path in common::corpus_files(&["fasta"]) {
        let file = path.file_name().unwrap().to_str().unwrap();
        for (i, rec) in common::read_file(&path).records.iter().enumerate() {
            let text = fasta::write(rec);
            assert!(text.lines().all(|l| l.len() <= 70 || l.starts_with('>')), "{file}");
            let again = read(text.as_bytes(), "x.fasta").unwrap();
            assert_eq!(again.format, Format::Fasta);
            assert_eq!(again.records, vec![rec.clone()], "{file} #{i}");
        }
    }
}

#[test]
fn fasta_write_keeps_name_sequence_and_case_of_genbank_records() {
    for path in common::corpus_files(&["gb"]) {
        for rec in common::read_file(&path).records {
            let again = read(fasta::write(&rec).as_bytes(), "x.fa").unwrap();
            assert_eq!(again.records.len(), 1);
            assert_eq!(again.records[0].name, rec.name);
            assert_eq!(again.records[0].seq, rec.seq);
        }
    }
}

#[test]
fn plain_fasta_writes_back_byte_identical() {
    let bytes = std::fs::read(common::repo().join("tests/corpus/plain.fasta")).unwrap();
    let loaded = read(&bytes, "plain.fasta").unwrap();
    assert_eq!(fasta::write(&loaded.records[0]).as_bytes(), bytes.as_slice());
}

#[test]
fn valueless_qualifiers_write_without_equals() {
    let text = std::fs::read_to_string(common::repo().join("tests/corpus/NC_001416.gb")).unwrap();
    let loaded = read(text.as_bytes(), "NC_001416.gb").unwrap();
    let rec = &loaded.records[0];
    let valueless = rec.features.iter().flat_map(|f| &f.qualifiers).filter(|q| q.value.is_none()).count();
    let out = genbank::write(rec);
    let written = out.lines().filter(|l| {
        let t = l.trim_start();
        l.starts_with("                     /") && !t.contains('=')
    });
    assert_eq!(written.count(), valueless);
}

#[test]
fn ncbi_files_write_back_byte_for_byte() {
    // LOCUS line, header blocks, feature table (wrapping included) and sequence block come out as
    // NCBI wrote them, apart from trailing whitespace (NCBI leaves spaces after ORIGIN) and the
    // blank line after the final //.
    for name in ["L09137.gb", "J01749.gb", "NC_001416.gb", "J00265.gb", "NC_001669.gb", "AF398636.gb"] {
        let original = std::fs::read_to_string(common::repo().join("tests/corpus").join(name)).unwrap();
        let loaded = read(original.as_bytes(), name).unwrap();
        assert!(loaded.notices.is_empty(), "{name}: {:?}", loaded.notices);
        let expected: String = original.trim_end().lines().map(|l| format!("{}\n", l.trim_end())).collect();
        let out = genbank::write(&loaded.records[0]);
        if out != expected {
            let first = out.lines().zip(expected.lines()).position(|(a, b)| a != b);
            panic!("{name}: first differing line {first:?}");
        }
    }
}

#[test]
fn gapped_fasta_survives_genbank() {
    let loaded = read(b">x aligned\nACGT-ACGT*\n", "x.fasta").unwrap();
    let rec = &loaded.records[0];
    assert_eq!(rec.seq, b"ACGT-ACGT*");
    let again = read(genbank::write(rec).as_bytes(), "x.gb").unwrap();
    assert_eq!(&again.records[0], rec);
}

#[test]
fn blank_lines_inside_a_header_block_survive() {
    let text = std::fs::read_to_string(common::repo().join("tests/corpus/L09137.gb")).unwrap();
    let text = text.replacen("\nCOMMENT     ", "\nCOMMENT     first paragraph\n            \n            ", 1);
    let rec = &read(text.as_bytes(), "L09137.gb").unwrap().records[0];
    let comment = rec.header.block("COMMENT").unwrap();
    assert!(comment.starts_with("first paragraph\n\n            "), "{comment:?}");
    let again = read(genbank::write(rec).as_bytes(), "x.gb").unwrap();
    assert_eq!(&again.records[0], rec);
}

fn order_gb() -> String {
    std::fs::read_to_string(common::repo().join("tests/corpus/order.gb")).unwrap()
}

#[test]
fn text_on_the_origin_line_survives() {
    let text = order_gb().replace("ORIGIN\n", "ORIGIN      52 bp upstream of HindIII site.\n");
    let rec = read(text.as_bytes(), "o.gb").unwrap().records.remove(0);
    let out = genbank::write(&rec);
    assert_eq!(out, text);
    assert_eq!(read(out.as_bytes(), "o.gb").unwrap().records, vec![rec]);
}

#[test]
fn blocks_after_the_feature_table_stay_there() {
    // the true counts of order.gb: a correct block is written back exactly as read
    let extra = "BASE COUNT       34 a     29 c     26 g     31 t\nCONTIG      join(ORDERDEMO.1:1..120)\n";
    let text = order_gb().replace("ORIGIN\n", &format!("{extra}ORIGIN\n"));
    let rec = read(text.as_bytes(), "b.gb").unwrap().records.remove(0);
    let out = genbank::write(&rec);
    assert_eq!(out, text);
    assert_eq!(read(out.as_bytes(), "b.gb").unwrap().records, vec![rec]);
}

/// R24: `BASE COUNT` is rebuilt from the sequence, so an edited record never carries a stale count
#[test]
fn base_count_follows_the_sequence() {
    let stale = "BASE COUNT  30 a 30 c 30 g 30 t\n";
    let text = order_gb().replace("ORIGIN\n", &format!("{stale}ORIGIN\n"));
    let mut rec = read(text.as_bytes(), "b.gb").unwrap().records.remove(0);
    let out = genbank::write(&rec);
    assert!(out.contains("BASE COUNT       34 a     29 c     26 g     31 t\n"), "{out}");
    rec.seq.extend_from_slice(b"aaNn");
    let out = genbank::write(&rec);
    assert!(out.contains("BASE COUNT       36 a     29 c     26 g     31 t      2 others\n"), "{out}");
    let again = read(out.as_bytes(), "b.gb").unwrap().records.remove(0);
    assert_eq!(genbank::write(&again), out, "a rebuilt block reads back and writes the same");
    // a record without the block doesn't get one
    rec.header.blocks.retain(|(k, _)| k != "BASE COUNT");
    assert!(!genbank::write(&rec).contains("BASE COUNT"));
}
