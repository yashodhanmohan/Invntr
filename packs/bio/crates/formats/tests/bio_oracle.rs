//! LifeCraft's sequence algorithms against Biopython's frozen answers
//! (`tests/oracle/expected/*.json`, conventions in `tests/oracle/README.md`).
//! These live in the formats crate because they parse the corpus and bio may not depend on formats.

mod common;

use bench_bio::{Hit, Orf, find_dna, find_orfs, find_protein, revcomp, translate, translate_feature};
use bench_core::{Record, Strand, Topology};
use serde_json::Value;

fn expected(stem: &str, index: usize, count: usize) -> Value {
    let name = if count == 1 { format!("{stem}.json") } else { format!("{stem}.{index}.json") };
    let text = std::fs::read_to_string(common::repo().join("tests/oracle/expected").join(&name)).unwrap();
    serde_json::from_str(&text).unwrap()
}

/// Every record of every corpus file with its oracle answers: `(file, record, expected)`.
fn corpus() -> Vec<(String, Record, Value)> {
    let mut out = Vec::new();
    for path in common::corpus_files(&["gb", "fasta"]) {
        let file = path.file_name().unwrap().to_str().unwrap().to_string();
        let stem = path.file_stem().unwrap().to_str().unwrap().to_string();
        let loaded = common::read_file(&path);
        let n = loaded.records.len();
        for (i, rec) in loaded.records.into_iter().enumerate() {
            let exp = expected(&stem, i, n);
            out.push((file.clone(), rec, exp));
        }
    }
    out
}

fn record(file: &str) -> (Record, Value) {
    let (_, rec, exp) = corpus().into_iter().find(|(f, _, _)| f == file).unwrap();
    (rec, exp)
}

fn strand_num(s: Strand) -> i64 {
    if s == Strand::Forward { 1 } else { -1 }
}

#[test]
fn cds_translations_match_the_oracle() {
    let mut checked = 0;
    for (file, rec, exp) in corpus() {
        let translations = exp["translations"].as_object().unwrap();
        for (i, f) in rec.features.iter().enumerate() {
            if f.kind != "CDS" {
                assert!(!translations.contains_key(&i.to_string()), "{file}: {i}");
                continue;
            }
            let want = translations[&i.to_string()].as_str().unwrap();
            let got = translate_feature(&rec, f).unwrap_or_else(|e| panic!("{file} {} feature {i}: {e}", rec.name));
            assert_eq!(String::from_utf8(got).unwrap(), want, "{file} {} feature {i}", rec.name);
            checked += 1;
        }
    }
    assert!(checked >= 80, "only {checked} CDS checked");
}

#[test]
fn six_frames_match_the_oracle() {
    for (file, rec, exp) in corpus() {
        let want: Vec<&str> = exp["six_frame"].as_array().unwrap().iter().map(|v| v.as_str().unwrap()).collect();
        assert_eq!(want.len(), 6);
        let rc = revcomp(&rec.seq);
        let mut got = Vec::new();
        for s in [&rec.seq, &rc] {
            for frame in 0..3 {
                got.push(String::from_utf8(translate(s.get(frame..).unwrap_or(&[]), bench_bio::STANDARD)).unwrap());
            }
        }
        assert_eq!(got, want, "{file} {}", rec.name);
    }
}

#[test]
fn the_ambiguous_record_exercises_both_outcomes() {
    let (rec, exp) = record("AF398636.gb");
    assert!(rec.seq.iter().any(|b| b.eq_ignore_ascii_case(&b'n')));
    let frames: Vec<&str> = exp["six_frame"].as_array().unwrap().iter().map(|v| v.as_str().unwrap()).collect();
    assert!(frames.iter().filter(|f| f.contains('X')).count() >= 5);
    assert!(frames.iter().any(|f| !f.contains('X')));
}

#[test]
fn orfs_match_the_oracle() {
    let mut total = 0;
    let mut wrapped = [false; 2];
    for (file, rec, exp) in corpus() {
        let want: Vec<(u64, u64, i64)> =
            exp["orfs_75"].as_array().unwrap().iter().map(|o| (o[0].as_u64().unwrap(), o[1].as_u64().unwrap(), o[2].as_i64().unwrap())).collect();
        let orfs: Vec<Orf> = find_orfs(&rec.seq, rec.topology, 75, 1);
        let got: Vec<(u64, u64, i64)> = orfs.iter().map(|o| (o.start as u64, o.end as u64, strand_num(o.strand))).collect();
        assert_eq!(got, want, "{file} {}", rec.name);
        for o in &orfs {
            // aa_len excludes the stop codon; a wrapping ORF has start > end
            let len = if o.start < o.end { o.end - o.start } else { o.end + rec.seq.len() - o.start };
            assert_eq!(len, 3 * (o.aa_len + 1), "{file}");
            if o.start > o.end {
                assert_eq!(rec.topology, Topology::Circular);
                wrapped[usize::from(o.strand == Strand::Reverse)] = true;
            }
        }
        total += got.len();
    }
    assert!(total >= 150, "only {total} ORFs");
    assert_eq!(wrapped, [true, true], "wrap_orf.gb must wrap on both strands");
}

#[test]
fn orfs_of_a_circular_record_do_not_depend_on_where_the_origin_is() {
    for (file, rec, _) in corpus() {
        if rec.topology != Topology::Circular || rec.seq.len() > 6000 {
            continue;
        }
        let n = rec.seq.len();
        let key = |orfs: &[Orf], shift: usize| {
            let mut v: Vec<(usize, usize, i64)> = orfs
                .iter()
                .map(|o| ((o.start + shift) % n, if o.start < o.end { o.end - o.start } else { o.end + n - o.start }, strand_num(o.strand)))
                .collect();
            v.sort();
            v
        };
        let base = key(&find_orfs(&rec.seq, rec.topology, 75, 1), 0);
        for k in [1usize, 2, 3, n / 3 + 1, n - 1] {
            let mut rot = rec.seq.clone();
            rot.rotate_left(k);
            // a site at p in the rotated sequence is at p + k in the original
            assert_eq!(key(&find_orfs(&rot, rec.topology, 75, 1), k), base, "{file} {} rotated by {k}", rec.name);
        }
    }
}

fn first_ecori_cut(exp: &Value) -> usize {
    exp["sites"]["EcoRI"][0].as_u64().unwrap() as usize
}

#[test]
fn ecori_is_found_where_the_oracle_cuts() {
    let (rec, exp) = record("L09137.gb");
    let cut = first_ecori_cut(&exp);
    let hits = find_dna(&rec.seq, rec.topology, "GAATTC").unwrap();
    assert_eq!(hits.len(), 1, "{hits:?}");
    assert_eq!(hits[0], Hit { start: cut - 1, end: cut + 5, strand: Strand::Forward });
    let iupac = find_dna(&rec.seq, rec.topology, "GRATTC").unwrap();
    assert!(iupac.contains(&hits[0]));
    // the same sites, whatever the case of the query
    assert_eq!(find_dna(&rec.seq, rec.topology, "gaattc").unwrap(), hits);
}

#[test]
fn an_ecori_site_across_the_origin_is_found() {
    // pBR322's oracle cut (4359 of 4361) puts the site across the origin
    let (rec, exp) = record("J01749.gb");
    let n = rec.seq.len();
    let cut = first_ecori_cut(&exp);
    let start = (cut + n - 1) % n;
    let hits = find_dna(&rec.seq, rec.topology, "GAATTC").unwrap();
    assert_eq!(hits.len(), 1, "{hits:?}");
    assert_eq!(hits[0].start, start);
    assert_eq!(hits[0].end, (start + 6) % n);
    assert!(hits[0].start > hits[0].end);
    // a linear reading of the same bases does not see it
    assert!(find_dna(&rec.seq, Topology::Linear, "GAATTC").unwrap().is_empty());
}

#[test]
fn ecori_sites_on_every_record_match_the_oracle_cuts() {
    // EcoRI on every record, from the oracle's list of cuts
    for (file, rec, exp) in corpus() {
        let cuts: Vec<usize> = exp["sites"]["EcoRI"].as_array().unwrap().iter().map(|c| c.as_u64().unwrap() as usize).collect();
        let n = rec.seq.len();
        let mut want: Vec<usize> = cuts.iter().map(|c| (c + n - 1) % n).collect();
        want.sort();
        let mut got: Vec<usize> = find_dna(&rec.seq, rec.topology, "GAATTC").unwrap().iter().map(|h| h.start).collect();
        got.sort();
        assert_eq!(got, want, "{file} {}", rec.name);
    }
}

#[test]
fn a_query_across_the_origin_is_found_with_start_after_end() {
    let (rec, _) = record("wrap_origin.gb");
    let n = rec.seq.len();
    let cds = rec.features.iter().find(|f| f.kind == "CDS").unwrap();
    // the CDS is join(51..60,1..8): its bases, read in order, are the query
    let mut bases = Vec::new();
    for s in &cds.location.spans {
        bases.extend_from_slice(&rec.seq[s.start..s.end]);
    }
    let first = cds.location.spans[0];
    assert!(first.start > cds.location.spans[1].start);
    let query = String::from_utf8(bases.clone()).unwrap();
    let hits = find_dna(&rec.seq, rec.topology, &query).unwrap();
    let want = Hit { start: first.start, end: cds.location.spans[1].end, strand: Strand::Forward };
    assert!(hits.contains(&want), "{hits:?} lacks {want:?}");
    assert!(want.start > want.end);
    // the reverse complement of the query is the same place on the other strand
    let rc_query = String::from_utf8(revcomp(&bases)).unwrap();
    let hits = find_dna(&rec.seq, rec.topology, &rc_query).unwrap();
    assert!(hits.contains(&Hit { strand: Strand::Reverse, ..want }), "{hits:?}");
    // on a line it is not there
    assert!(!find_dna(&rec.seq, Topology::Linear, &query).unwrap().contains(&want));
    assert!(n > 0);
}

#[test]
fn the_start_of_the_longest_cds_is_found_on_its_own_strand() {
    // The brief names pUC19, whose corpus record has no CDS; pBR322 (J01749) is circular with three.
    let (rec, _) = record("J01749.gb");
    let (cds, _) = rec.features.iter().filter(|f| f.kind == "CDS").map(|f| (f, f.location.len())).max_by_key(|(_, l)| *l).unwrap();
    assert_eq!(cds.location.spans.len(), 1);
    let span = cds.location.spans[0];
    // raw translation (no forced M), not the /translation qualifier
    let protein = translate_feature(&rec, cds).unwrap();
    let query = String::from_utf8(protein[..8].to_vec()).unwrap();
    let hits = find_protein(&rec.seq, rec.topology, &query, 1).unwrap();
    let own = if span.strand == Strand::Forward {
        Hit { start: span.start, end: span.start + 24, strand: Strand::Forward }
    } else {
        Hit { start: span.end - 24, end: span.end, strand: Strand::Reverse }
    };
    assert!(hits.contains(&own), "{hits:?} lacks {own:?}");
}

#[test]
fn every_cds_start_is_found_by_protein_search() {
    for (file, rec, _) in corpus() {
        if rec.seq.len() > 10_000 {
            continue;
        }
        for f in rec.features.iter().filter(|f| f.kind == "CDS") {
            let protein = translate_feature(&rec, f).unwrap();
            if protein.len() < 8 || f.location.spans.len() != 1 || f.qualifier("codon_start").is_some_and(|c| c != "1") {
                continue;
            }
            let span = f.location.spans[0];
            let query = String::from_utf8(protein[..8].to_vec()).unwrap();
            let table = f.qualifier("transl_table").map_or(1, |t| t.parse().unwrap());
            let hits = find_protein(&rec.seq, rec.topology, &query, table).unwrap();
            let own = if span.strand == Strand::Forward {
                Hit { start: span.start, end: span.start + 24, strand: Strand::Forward }
            } else {
                Hit { start: span.end - 24, end: span.end, strand: Strand::Reverse }
            };
            assert!(hits.contains(&own), "{file}: {hits:?} lacks {own:?}");
        }
    }
}

#[test]
fn orfs_do_not_depend_on_the_case_of_the_sequence() {
    for (file, rec, _) in corpus() {
        let lower = rec.seq.to_ascii_lowercase();
        let mixed: Vec<u8> = rec.seq.iter().enumerate().map(|(i, b)| if i % 3 == 0 { b.to_ascii_lowercase() } else { b.to_ascii_uppercase() }).collect();
        let upper = find_orfs(&rec.seq.to_ascii_uppercase(), rec.topology, 75, 1);
        assert_eq!(find_orfs(&lower, rec.topology, 75, 1), upper, "{file} {} lower case", rec.name);
        assert_eq!(find_orfs(&mixed, rec.topology, 75, 1), upper, "{file} {} mixed case", rec.name);
        assert_eq!(find_orfs(&rec.seq, rec.topology, 75, 1), upper, "{file} {} as read", rec.name);
    }
}

/// The search as it was before the hit cap: both strands by brute force, a reverse hit dropped
/// when a forward hit has the same coordinates.
fn brute_force_dna(seq: &[u8], topology: Topology, query: &str) -> Vec<Hit> {
    let set = |b: u8| -> &'static [u8] {
        match b.to_ascii_uppercase() {
            b'A' => b"A",
            b'C' => b"C",
            b'G' => b"G",
            b'T' => b"T",
            b'R' => b"AG",
            b'Y' => b"CT",
            b'S' => b"CG",
            b'W' => b"AT",
            b'K' => b"GT",
            b'M' => b"AC",
            b'B' => b"CGT",
            b'D' => b"AGT",
            b'H' => b"ACT",
            b'V' => b"ACG",
            _ => b"ACGT",
        }
    };
    let (n, q) = (seq.len(), query.len());
    let circular = topology == Topology::Circular;
    let starts = if circular { n } else { n + 1 - q };
    let find =
        |query: &[u8]| -> Vec<usize> { (0..starts).filter(|&s| (0..q).all(|j| set(query[j]).contains(&seq[(s + j) % n].to_ascii_uppercase()))).collect() };
    let end = |s: usize| if s + q > n { s + q - n } else { s + q };
    let mut hits: Vec<Hit> = find(query.as_bytes()).into_iter().map(|s| Hit { start: s, end: end(s), strand: Strand::Forward }).collect();
    for s in find(&revcomp(query.as_bytes())) {
        if !hits.iter().any(|h| h.start == s && h.end == end(s)) {
            hits.push(Hit { start: s, end: end(s), strand: Strand::Reverse });
        }
    }
    hits.sort_by_key(|h| (h.start, h.strand == Strand::Reverse));
    hits
}

#[test]
fn dna_search_on_puc19_agrees_with_a_brute_force_search() {
    let (rec, _) = record("L09137.gb");
    let mut found = 0;
    for query in ["GAATTC", "GRATTC", "GGATCC", "RGATCY", "GGTCTC", "CCWGG", "ATGN", "TTTT", "GCGGCCGC"] {
        for topology in [Topology::Circular, Topology::Linear] {
            let got = find_dna(&rec.seq, topology, query).unwrap();
            found += got.len();
            assert_eq!(got, brute_force_dna(&rec.seq, topology, query), "{query} {topology:?}");
        }
    }
    assert!(found > 100, "{found} hits in all");
}

#[test]
fn genetic_codes_match_the_oracle() {
    let text = std::fs::read_to_string(common::repo().join("tests/oracle/expected/genetic_codes.json")).unwrap();
    let want: Value = serde_json::from_str(&text).unwrap();
    let want = want.as_object().unwrap();
    let ids: Vec<String> = bench_bio::GENETIC_CODES.iter().map(|c| c.id.to_string()).collect();
    let mut oracle_ids: Vec<String> = want.keys().cloned().collect();
    oracle_ids.sort_by_key(|k| k.parse::<u32>().unwrap());
    assert_eq!(ids, oracle_ids, "the same set of tables");
    let codons = |v: &Value| -> Vec<String> { v.as_array().unwrap().iter().map(|c| c.as_str().unwrap().to_string()).collect() };
    let text3 = |cs: Vec<[u8; 3]>| -> Vec<String> { cs.iter().map(|c| String::from_utf8(c.to_vec()).unwrap()).collect() };
    for code in bench_bio::GENETIC_CODES {
        let w = &want[&code.id.to_string()];
        assert_eq!(std::str::from_utf8(code.amino_acids()).unwrap(), w["amino_acids"].as_str().unwrap(), "table {}", code.id);
        assert_eq!(text3(code.stop_codons()), codons(&w["stops"]), "table {} stops", code.id);
        assert_eq!(text3(code.start_codons()), codons(&w["starts"]), "table {} starts", code.id);
    }
}

#[test]
fn the_corpus_has_cds_read_with_other_codes() {
    let (rec, exp) = record("alt_codes.gb");
    let tables: Vec<&str> = rec.features.iter().filter(|f| f.kind == "CDS").filter_map(|f| f.qualifier("transl_table")).collect();
    assert_eq!(tables, ["2", "6"]);
    let t = exp["translations"].as_object().unwrap();
    assert_eq!(t["1"], "MWMWKLWA*", "table 2: TGA is W, ATA is M, AGA a stop");
    assert_eq!(t["2"], "MQPQGKFQ*", "table 6: TAA and TAG are Q");
}
