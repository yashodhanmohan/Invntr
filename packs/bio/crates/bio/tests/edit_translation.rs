//! Edits from `lifecraft-core` checked as proteins: an edit that moves a CDS must keep it coding
//! for the same peptide. Lives here because core may not depend on bio (ruling R6).

use bench_bio::translate_feature;
use bench_core::edit::{self, Range};
use bench_core::{Feature, Location, Qualifier, Record, Strand, Topology};

/// `tests/corpus/wrap_origin.gb` built by hand (bio may not read files through formats)
fn wrap_record() -> Record {
    let seq = b"agggtgaactgctccgtttaccggtaagcgcgatcctgaatcggacttcaatggctagca".to_vec();
    let location = Location::parse("join(51..60,1..8)", seq.len()).unwrap_or_else(|e| panic!("{e}"));
    let cds = Feature {
        kind: "CDS".into(),
        location,
        qualifiers: vec![Qualifier { key: "codon_start".into(), value: Some("1".into()) }, Qualifier { key: "transl_table".into(), value: Some("11".into()) }],
    };
    Record { name: "WRAPORIGIN".into(), topology: Topology::Circular, seq, features: vec![cds], header: Default::default() }
}

fn protein(rec: &Record) -> Vec<u8> {
    let cds = rec.features.first().unwrap_or_else(|| panic!("no CDS"));
    translate_feature(rec, cds).unwrap_or_else(|e| panic!("{e}"))
}

#[test]
fn the_wrap_cds_reads_maskge() {
    assert_eq!(protein(&wrap_record()), b"MASKGE");
}

#[test]
fn reverse_complement_keeps_the_wrap_cds_protein() {
    let mut rec = wrap_record();
    edit::reverse_complement(&mut rec, None).unwrap_or_else(|e| panic!("{e}"));
    let spans = &rec.features[0].location.spans;
    assert!(spans.iter().all(|s| s.strand == Strand::Reverse));
    assert_eq!(spans.iter().map(|s| (s.start, s.end)).collect::<Vec<_>>(), vec![(0, 10), (52, 60)]);
    assert_eq!(protein(&rec), b"MASKGE");
}

#[test]
fn other_edits_keep_the_wrap_cds_protein() {
    type EditFn = Box<dyn Fn(&mut Record)>;
    let edits: Vec<(&str, EditFn)> = vec![
        ("set_origin(30)", Box::new(|r| drop(edit::set_origin(r, 30).unwrap_or_else(|e| panic!("{e}"))))),
        ("set_origin(7)", Box::new(|r| drop(edit::set_origin(r, 7).unwrap_or_else(|e| panic!("{e}"))))),
        ("revcomp across the origin", Box::new(|r| drop(edit::reverse_complement(r, Some(Range { start: 50, end: 8 })).unwrap_or_else(|e| panic!("{e}"))))),
        ("revcomp of a range around it", Box::new(|r| drop(edit::reverse_complement(r, Some(Range { start: 45, end: 12 })).unwrap_or_else(|e| panic!("{e}"))))),
        ("insert outside", Box::new(|r| drop(edit::insert(r, 30, b"ACGT").unwrap_or_else(|e| panic!("{e}"))))),
        ("delete outside", Box::new(|r| drop(edit::delete(r, Range { start: 20, end: 40 }).unwrap_or_else(|e| panic!("{e}"))))),
        ("to linear", Box::new(|r| drop(edit::set_topology(r, Topology::Linear)))),
    ];
    for (what, e) in edits {
        let mut rec = wrap_record();
        e(&mut rec);
        assert_eq!(protein(&rec), b"MASKGE", "{what}: {:?}", rec.features[0].location);
    }
}

#[test]
fn a_whole_circle_cds_reads_the_same_after_the_origin_moves() {
    // ATG, 18 sense codons, TAA: a CDS around the whole 60 bp circle
    let mut seq = b"ATG".to_vec();
    for _ in 0..18 {
        seq.extend_from_slice(b"GCT");
    }
    seq.extend_from_slice(b"TAA");
    let location = Location::parse("1..60", seq.len()).unwrap_or_else(|e| panic!("{e}"));
    let source = Feature { kind: "source".into(), location: location.clone(), qualifiers: vec![] };
    let cds = Feature { kind: "CDS".into(), location, qualifiers: vec![] };
    let mut rec = Record { name: "ring".into(), topology: Topology::Circular, seq, features: vec![cds, source], header: Default::default() };
    let before = protein(&rec);
    assert_eq!(before.first(), Some(&b'M'));
    edit::set_origin(&mut rec, 7).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(protein(&rec), before);
    assert_eq!(rec.features[1].location.to_genbank(), "1..60", "the source still covers the molecule");
}
