//! Algorithms on literal sequences. Anything that needs a corpus record is in
//! `crates/formats/tests/bio_oracle.rs` (bio may not depend on formats).

use bench_bio::{BioError, Hit, STANDARD, find_dna, find_orfs, find_protein, gc_percent, genetic_code, revcomp, translate};
use bench_core::{Strand, Topology};

#[test]
fn revcomp_is_the_reverse_of_the_iupac_complement() {
    assert_eq!(revcomp(b"ACGTRYKMBDHVNacgt"), b"acgtNBDHVKMRYACGT");
    assert_eq!(revcomp(b""), b"");
    assert_eq!(revcomp(b"AC-G"), b"C-GT");
}

#[test]
fn gc_percent_counts_only_acgt() {
    assert_eq!(gc_percent(b"GGCCAATT"), 50.0);
    assert_eq!(gc_percent(b"ggccaatt"), 50.0);
    assert_eq!(gc_percent(b"GCNNNN"), 100.0);
    assert_eq!(gc_percent(b""), 0.0);
    assert_eq!(gc_percent(b"NNNN"), 0.0);
}

#[test]
fn translate_literals() {
    assert_eq!(translate(b"ATGAAATAG", STANDARD), b"MK*");
    assert_eq!(translate(b"atgaaatagGG", genetic_code(11).unwrap()), b"MK*");
    // every expansion agrees -> the residue, otherwise X
    assert_eq!(translate(b"CGN", STANDARD), b"R");
    assert_eq!(translate(b"GAN", STANDARD), b"X");
    assert_eq!(translate(b"TAR", STANDARD), b"*");
    assert_eq!(translate(b"TRA", STANDARD), b"*");
    assert_eq!(translate(b"TRG", STANDARD), b"X");
    assert_eq!(translate(b"AT-", STANDARD), b"X");
    assert_eq!(translate(b"GTG", STANDARD), b"V");
    assert_eq!(translate(b"TTG", genetic_code(11).unwrap()), b"L");
    // an unknown table is an error, never table 1
    assert!(matches!(genetic_code(200), Err(BioError::UnknownTable(200))));
    assert_eq!(translate(b"TGA", genetic_code(2).unwrap()), b"W");
}

/// 80 sense codons between an ATG and a TAA, padded so that ORF is easy to place.
fn orf_seq(codons: usize) -> Vec<u8> {
    let mut s = b"ATG".to_vec();
    for _ in 0..codons {
        s.extend_from_slice(b"GCT");
    }
    s.extend_from_slice(b"TAA");
    s
}

#[test]
fn orfs_in_a_linear_sequence() {
    let mut seq = b"CC".to_vec();
    seq.extend(orf_seq(80));
    seq.extend_from_slice(b"CC");
    let orfs = find_orfs(&seq, Topology::Linear, 75, 1);
    assert_eq!(orfs.len(), 1);
    let o = orfs[0];
    assert_eq!((o.start, o.end, o.strand, o.aa_len), (2, 2 + 3 * 82, Strand::Forward, 81));
    // the same ORF on the other strand
    let rc = revcomp(&seq);
    let orfs = find_orfs(&rc, Topology::Linear, 75, 1);
    assert_eq!(orfs.len(), 1);
    assert_eq!((orfs[0].start, orfs[0].end, orfs[0].strand), (2, 2 + 3 * 82, Strand::Reverse));
    // too short for the minimum
    assert!(find_orfs(&seq, Topology::Linear, 82, 1).is_empty());
    // nested ATGs report the outermost only
    let mut nested = b"ATGATG".to_vec();
    for _ in 0..80 {
        nested.extend_from_slice(b"GCT");
    }
    nested.extend_from_slice(b"TGA");
    let orfs = find_orfs(&nested, Topology::Linear, 75, 1);
    assert_eq!(orfs.len(), 1);
    assert_eq!(orfs[0].start, 0);
    assert_eq!(orfs[0].aa_len, 82);
}

#[test]
fn an_open_end_is_not_an_orf() {
    let mut seq = b"ATG".to_vec();
    for _ in 0..90 {
        seq.extend_from_slice(b"GCT");
    }
    assert!(find_orfs(&seq, Topology::Linear, 75, 1).is_empty());
    // a circle has no end: it needs a stop and has none
    assert!(find_orfs(&seq, Topology::Circular, 75, 1).is_empty());
}

#[test]
fn a_circular_orf_wraps_the_origin() {
    let orf = orf_seq(80); // 246 nt
    let mut seq = orf.clone();
    seq.extend(std::iter::repeat_n(b'C', 20));
    // rotate so the origin falls inside the ORF
    let k = 100;
    seq.rotate_left(k);
    let n = seq.len();
    let orfs = find_orfs(&seq, Topology::Circular, 75, 1);
    assert_eq!(orfs.len(), 1, "{orfs:?}");
    let o = orfs[0];
    assert_eq!(o.strand, Strand::Forward);
    assert_eq!(o.start, n - k);
    assert_eq!(o.end, orf.len() - k);
    assert!(o.start > o.end);
    // and the same molecule read as linear has no such ORF
    assert!(find_orfs(&seq, Topology::Linear, 75, 1).is_empty());
}

#[test]
fn orfs_never_panic_on_awkward_input() {
    for n in 0..10usize {
        let s = vec![b'A'; n];
        assert!(find_orfs(&s, Topology::Circular, 0, 1).is_empty());
        assert!(find_orfs(&s, Topology::Linear, 0, 1).is_empty());
    }
    // min_aa 0: the shortest possible ORF is ATG + stop
    let o = find_orfs(b"ATGTAA", Topology::Linear, 0, 1);
    assert_eq!(o.len(), 1);
    assert_eq!(o[0].aa_len, 1);
    // lots of ATGs and no stop must stay fast
    let big = b"ATG".repeat(200_000);
    assert!(find_orfs(&big, Topology::Circular, 75, 1).is_empty());
}

#[test]
fn find_dna_both_strands_and_iupac() {
    let seq = b"CCGAATTCCAAAGGGTTTGGGAATTCC";
    let hits = find_dna(seq, Topology::Linear, "GAATTC").unwrap();
    assert_eq!(hits, vec![Hit { start: 2, end: 8, strand: Strand::Forward }, Hit { start: 20, end: 26, strand: Strand::Forward }]);
    // lower case on either side
    let hits = find_dna(b"ccgaattcc", Topology::Linear, "gaattc").unwrap();
    assert_eq!(hits.len(), 1);
    // a non-palindromic query is found on the reverse strand too
    let hits = find_dna(b"AAGGTACC", Topology::Linear, "GGTACCT").unwrap();
    assert_eq!(hits, vec![Hit { start: 1, end: 8, strand: Strand::Reverse }]);
    let hits = find_dna(b"AAGCTTT", Topology::Linear, "AAAGCT").unwrap();
    assert_eq!(hits, vec![Hit { start: 1, end: 7, strand: Strand::Reverse }]);
    // IUPAC in the query
    let hits = find_dna(seq, Topology::Linear, "GRATTC").unwrap();
    assert_eq!(hits.len(), 2);
    assert!(find_dna(seq, Topology::Linear, "GCATTC").unwrap().is_empty());
}

#[test]
fn an_ambiguous_base_in_the_sequence_matches_only_an_n_in_the_query() {
    let seq = b"AANTT";
    assert!(find_dna(seq, Topology::Linear, "AAATT").unwrap().is_empty());
    assert!(find_dna(seq, Topology::Linear, "AARTT").unwrap().is_empty());
    assert_eq!(find_dna(seq, Topology::Linear, "AANTT").unwrap().len(), 1);
    assert_eq!(find_dna(seq, Topology::Linear, "NNNNN").unwrap().len(), 1);
}

#[test]
fn circular_search_wraps_the_origin_and_linear_does_not() {
    let seq = b"TTCCCCCCCCGAA"; // GAATTC across the origin
    let hits = find_dna(seq, Topology::Circular, "GAATTC").unwrap();
    assert_eq!(hits, vec![Hit { start: 10, end: 3, strand: Strand::Forward }]);
    assert!(find_dna(seq, Topology::Linear, "GAATTC").unwrap().is_empty());
    // reverse strand across the origin
    let hits = find_dna(b"TTCAGGGGGGGCCC", Topology::Circular, "TGAAGGG").unwrap();
    assert_eq!(hits, vec![Hit { start: 11, end: 4, strand: Strand::Reverse }]);
    // a query longer than the circle cannot match
    assert!(find_dna(b"ACGT", Topology::Circular, "ACGTACGT").unwrap().is_empty());
    // one that ends exactly at the end has end == n
    let hits = find_dna(b"CCGAATTC", Topology::Circular, "GAATTC").unwrap();
    assert_eq!(hits, vec![Hit { start: 2, end: 8, strand: Strand::Forward }]);
}

#[test]
fn bad_queries_are_errors() {
    for q in ["", "GAAT TC", "GAATTCZ", "GA-TC", "12"] {
        assert!(find_dna(b"ACGT", Topology::Linear, q).is_err(), "{q:?}");
    }
    for q in ["", "MK J", "M1", "M-K"] {
        assert!(find_protein(b"ACGT", Topology::Linear, q, 1).is_err(), "{q:?}");
    }
    assert!(matches!(find_dna(b"ACGT", Topology::Linear, ""), Err(BioError::EmptyQuery)));
    let long = "A".repeat(100_000);
    assert!(find_dna(b"ACGT", Topology::Linear, &long).is_err());
}

#[test]
fn find_protein_reads_six_frames() {
    // ATG AAA GCT TGG = M K A W, offset 1 into the sequence
    let seq = b"CATGAAAGCTTGGC";
    let hits = find_protein(seq, Topology::Linear, "MKAW", 1).unwrap();
    assert_eq!(hits, vec![Hit { start: 1, end: 13, strand: Strand::Forward }]);
    let rc = revcomp(seq);
    let hits = find_protein(&rc, Topology::Linear, "mkaw", 11).unwrap();
    assert_eq!(hits, vec![Hit { start: 1, end: 13, strand: Strand::Reverse }]);
    assert!(find_protein(seq, Topology::Linear, "MKAWW", 1).unwrap().is_empty());
    // a stop can be searched for
    assert_eq!(find_protein(b"ATGTAA", Topology::Linear, "M*", 1).unwrap().len(), 1);
}

#[test]
fn find_protein_across_the_origin() {
    // M K A W = ATG AAA GCT TGG; put the first two codons at the end, the rest at the start
    let seq = b"GCTTGGCCCCCCATGAAA";
    let hits = find_protein(seq, Topology::Circular, "MKAW", 1).unwrap();
    assert_eq!(hits, vec![Hit { start: 12, end: 6, strand: Strand::Forward }]);
    assert!(find_protein(seq, Topology::Linear, "MKAW", 1).unwrap().is_empty());
    let rc = revcomp(seq);
    let hits = find_protein(&rc, Topology::Circular, "MKAW", 1).unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].strand, Strand::Reverse);
    assert_eq!((hits[0].start, hits[0].end), (12, 6));
}

fn cds(spans: &[(usize, usize, Strand)], quals: &[(&str, &str)]) -> (bench_core::Record, bench_core::Feature) {
    use bench_core::{Feature, Location, LocationOp, Qualifier, Record, Span};
    let rec = Record { seq: b"ATGAAATAGCCATGGTTTCAT".to_vec(), ..Record::default() };
    let spans = spans.iter().map(|&(start, end, strand)| Span { start, end, strand, partial_start: false, partial_end: false, between: false }).collect();
    let f = Feature {
        kind: "CDS".into(),
        location: Location { spans, op: LocationOp::Join, verbatim: None },
        qualifiers: quals.iter().map(|(k, v)| Qualifier { key: (*k).into(), value: Some((*v).into()) }).collect(),
    };
    (rec, f)
}

#[test]
fn translate_feature_on_literals() {
    use bench_bio::translate_feature;
    let (rec, f) = cds(&[(0, 9, Strand::Forward)], &[]);
    assert_eq!(translate_feature(&rec, &f).unwrap(), b"MK*");
    // codon_start 2 drops one base, and a trailing partial codon goes too
    let (rec, f) = cds(&[(0, 9, Strand::Forward)], &[("codon_start", "2")]);
    assert_eq!(translate_feature(&rec, &f).unwrap(), translate(b"TGAAATAG", STANDARD));
    // 5'-to-3' order of the parts: the second span first
    let (rec, f) = cds(&[(6, 9, Strand::Forward), (0, 6, Strand::Forward)], &[]);
    assert_eq!(translate_feature(&rec, &f).unwrap(), b"*MK");
    // reverse strand: reverse complement of the span
    let (rec, f) = cds(&[(12, 21, Strand::Reverse)], &[]);
    assert_eq!(translate_feature(&rec, &f).unwrap(), translate(&revcomp(&rec.seq[12..21]), STANDARD));
}

#[test]
fn translate_feature_refuses_bad_features() {
    use bench_bio::translate_feature;
    let (rec, f) = cds(&[(0, 9999, Strand::Forward)], &[]);
    assert!(translate_feature(&rec, &f).is_err());
    let (rec, f) = cds(&[(5, 2, Strand::Forward)], &[]);
    assert!(translate_feature(&rec, &f).is_err());
    for bad in ["0", "4", "x", "-1"] {
        let (rec, f) = cds(&[(0, 9, Strand::Forward)], &[("codon_start", bad)]);
        assert!(translate_feature(&rec, &f).is_err(), "{bad}");
    }
    let (rec, mut f) = cds(&[(0, 9, Strand::Forward)], &[]);
    f.location.verbatim = Some("weird".into());
    assert!(translate_feature(&rec, &f).is_err());
}

/// A repeatable pseudo-random DNA string (xorshift), no external crate.
fn pseudo_random(n: usize, mut x: u64) -> Vec<u8> {
    (0..n)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            b"ACGT"[(x >> 33) as usize % 4]
        })
        .collect()
}

#[test]
fn broad_searches_on_a_megabase_are_fast() {
    use std::time::Instant;
    let seq = pseudo_random(1_000_000, 0x9E37_79B9_7F4A_7C15);
    let t = Instant::now();
    let hits = find_dna(&seq, Topology::Circular, "GAATTC").unwrap();
    assert!(!hits.is_empty());
    assert!(hits.windows(2).all(|w| w[0].start < w[1].start), "palindromic sites are reported once, in order");
    assert!(hits.iter().all(|h| h.strand == Strand::Forward));
    let slow = t.elapsed();
    assert!(slow.as_secs_f64() < 1.0, "GAATTC took {slow:?}");
    let t = Instant::now();
    // about 1M hits on each strand: refused, and refused quickly
    assert!(matches!(find_dna(&seq, Topology::Circular, "NNNN"), Err(BioError::TooManyHits { .. })));
    let slow = t.elapsed();
    assert!(slow.as_secs_f64() < 1.0, "NNNN took {slow:?}");
}

#[test]
fn too_many_hits_is_an_error_with_a_message() {
    let seq = pseudo_random(200_000, 42);
    for topology in [Topology::Linear, Topology::Circular] {
        let e = find_dna(&seq, topology, "N").unwrap_err();
        assert_eq!(e, BioError::TooManyHits { max: 100_000 });
        assert_eq!(e.to_string(), "more than 100000 hits; make the query more specific");
    }
    // 'X' matches every residue: about 3 * 66k hits on each strand
    let e = find_protein(&seq, Topology::Linear, "X", 1).unwrap_err();
    assert_eq!(e.to_string(), "more than 100000 hits; make the query more specific");
    // exactly at the limit is allowed
    let flat = vec![b'A'; 100_000];
    assert_eq!(find_dna(&flat, Topology::Linear, "A").unwrap().len(), 100_000);
    assert!(find_dna(&vec![b'A'; 100_001], Topology::Linear, "A").is_err());
}

#[test]
fn a_reverse_strand_n_in_the_sequence_matches_only_a_query_n() {
    // AANTT read on the other strand is AANTT as well (N complements to N)
    assert!(find_dna(b"AANTT", Topology::Linear, "AAATT").unwrap().is_empty());
    assert!(find_dna(b"AANTT", Topology::Linear, "AATTT").unwrap().is_empty());
    assert!(find_dna(b"AANTT", Topology::Linear, "AAANT").unwrap().is_empty());
    // the query's reverse complement is what meets the sequence N on the top strand
    assert!(find_dna(b"CCNAAGG", Topology::Linear, "CCTTA").unwrap().is_empty());
    assert!(find_dna(b"CCNAAGG", Topology::Linear, "CCTTR").unwrap().is_empty());
    let hits = find_dna(b"CCNAAGG", Topology::Linear, "CCTTN").unwrap();
    assert_eq!(hits, vec![Hit { start: 2, end: 7, strand: Strand::Reverse }]);
    let hits = find_dna(b"AANTT", Topology::Linear, "AANTT").unwrap();
    assert_eq!(hits, vec![Hit { start: 0, end: 5, strand: Strand::Forward }]);
    let hits = find_dna(b"AANGG", Topology::Linear, "CCNTT").unwrap();
    assert_eq!(hits, vec![Hit { start: 0, end: 5, strand: Strand::Reverse }]);
}

#[test]
fn translate_feature_reads_its_own_genetic_code() {
    use bench_bio::translate_feature;
    let mut seq = b"ATGTGATAA".to_vec();
    seq.extend_from_slice(b"CCCCCCCCCCCCCCCCCCCCC");
    let with = |table: &str| {
        let (mut rec, f) = cds(&[(0, 9, Strand::Forward)], &[("transl_table", table)]);
        rec.seq = seq.clone();
        translate_feature(&rec, &f)
    };
    // vertebrate mitochondria read TGA as W
    assert_eq!(with("2").unwrap(), b"MW*");
    assert_eq!(with("1").unwrap(), b"M**");
    assert_eq!(with("11").unwrap(), b"M**");
    // ciliates read TAA as Q
    assert_eq!(with("6").unwrap(), b"M*Q");
    for bad in ["7", "8", "17", "34", "200", "0", "x", "1000000"] {
        let e = with(bad).unwrap_err().to_string();
        assert!(e.contains("not supported") || e.contains("not a number"), "{bad}: {e}");
    }
    assert!(with("7").unwrap_err().to_string().contains("translation table 7 is not supported"));
}
