//! What opens as FASTA: plain sequence text, protein refused, `;` comment lines reported.

use bench_core::Topology;
use bench_formats::{Format, read};

/// Human haemoglobin subunit beta (UniProt P68871), a protein, as a FASTA file
const HBB: &str = ">sp|P68871|HBB_HUMAN Hemoglobin subunit beta\n\
MVHLTPEEKSAVTALWGKVNVDEVGGEALGRLLVVYPWTQRFFESFGDLSTPDAVMGNPKVKAHGKKVLGAFSDGLAHLDNLKGTFATL\n\
SELHCDKLHVDPENFRLLGNVLVCVLAHHFGKEFTPPVQAAYQKVVAGVANALAHKYH\n";

#[test]
fn a_protein_fasta_is_refused() {
    for name in ["hbb.faa", "hbb.fasta", "hbb.fa", "hbb.txt", "hbb"] {
        let e = read(HBB.as_bytes(), name).unwrap_err().to_string();
        assert!(e.contains("protein sequences are not supported yet"), "{name}: {e}");
    }
    // the second record is the protein: the error says which line it starts on
    let two = format!(">dna\nACGTACGTACGT\n{HBB}");
    let e = read(two.as_bytes(), "two.fa").unwrap_err().to_string();
    assert!(e.starts_with("line 3:") && e.contains("protein"), "{e}");
}

#[test]
fn dna_with_a_rare_odd_letter_still_opens() {
    let text = format!(">x\n{}X\nNNNNRYKMSWBDHVU\n", "ACGT".repeat(10));
    let loaded = read(text.as_bytes(), "x.fa").unwrap();
    assert_eq!(loaded.records[0].seq.len(), 56);
    // gaps and stops are not letters
    assert!(read(b">x aligned\nACGT-ACGT*\n", "x.fasta").is_ok());
}

#[test]
fn plain_sequence_text_opens_as_one_linear_record_named_after_the_file() {
    let text = b"ACGTACGTAC GTACGTACGT\nacgtnnnn\n\n";
    for (name, stem) in [
        ("insert.txt", "insert"),
        ("insert.seq", "insert"),
        ("insert", "insert"),
        ("my insert.fa", "my insert"),
        ("x.fasta", "x"),
        ("a.b.gb", "a.b"),
        ("", "Untitled"),
    ] {
        let loaded = read(text, name).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(loaded.format, Format::Fasta, "{name}");
        assert_eq!(loaded.records.len(), 1, "{name}");
        let rec = &loaded.records[0];
        assert_eq!(rec.name, stem, "{name}");
        assert_eq!(rec.header.locus_name, stem.replace(' ', "_"), "{name}");
        assert_eq!(rec.topology, Topology::Linear);
        assert_eq!(rec.seq, b"ACGTACGTACGTACGTACGTacgtnnnn", "{name}");
        assert!(rec.features.is_empty() && rec.header.blocks.is_empty());
    }
    // numbered lines, as copied from a GenBank ORIGIN block or a sequence viewer, with CRLF
    let numbered = b"        1 acgtacgtac gtacgtacgt\r\n       21 acgt\r\n";
    assert_eq!(read(numbered, "copied.txt").unwrap().records[0].seq, b"acgtacgtacgtacgtacgtacgt");
    // a byte-order mark is not text
    assert_eq!(read(b"\xEF\xBB\xBFACGT\n", "bom.txt").unwrap().records[0].seq, b"ACGT");
}

#[test]
fn text_that_is_not_a_sequence_is_still_unknown() {
    for (bytes, name) in
        [(&b"hello world\n"[..], "notes.txt"), (b"", "empty.txt"), (b"  \n\n", "blank.seq"), (b"12345\n", "numbers.txt"), (b"ACGT-ACGT\n", "gapped.txt")]
    {
        assert!(read(bytes, name).is_err(), "{name}");
    }
    // a .fa without a header that is not plain sequence keeps the FASTA error
    let e = read(b"ACGT\n>x\nACGT\n", "x.fa").unwrap_err().to_string();
    assert!(e.contains("before the first '>'"), "{e}");
}

#[test]
fn comment_lines_are_counted_and_reported() {
    let loaded = read(b";made from the lab book, p.12\n>x\n;clone 7\nACGT\n", "x.fa").unwrap();
    assert_eq!(loaded.records[0].seq, b"ACGT");
    assert_eq!(loaded.comment_lines, 2);
    assert!(loaded.notices.iter().any(|n| n.contains("2 comment lines") && n.contains("not kept")), "{:?}", loaded.notices);
    let one = read(b">x\n;one\nACGT\n", "x.fa").unwrap();
    assert!(one.notices.iter().any(|n| n.starts_with("1 comment line (;) is not kept")), "{:?}", one.notices);
    let none = read(b">x\nACGT\n", "x.fa").unwrap();
    assert_eq!((none.comment_lines, none.notices.len()), (0, 0));
}

#[test]
fn every_extension_the_open_dialog_offers_opens() {
    let all = bench_formats::OPEN_EXTENSIONS;
    for ext in ["gb", "gbk", "genbank", "fa", "fasta", "fna", "dna", "txt", "seq"] {
        assert!(all.contains(&ext), "{ext}");
    }
    assert!(!all.contains(&"faa"), "protein FASTA is refused, so it is not offered");
    for ext in all {
        let file = format!("x.{ext}");
        let bytes: &[u8] = b"ACGT\n";
        assert!(read(bytes, &file).is_ok(), "{file}");
    }
}
