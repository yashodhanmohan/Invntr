//! Restriction sites against Biopython's frozen answers (`tests/oracle/expected/*.json`,
//! `enzymes.json`; conventions in `tests/oracle/README.md`). They live in the formats crate because
//! they parse the corpus and bio may not depend on formats.

mod common;

use bench_bio::{EnzymeFilter, choose, enzymes, find_sites};
use bench_core::{Record, Topology};
use serde_json::Value;
use std::collections::BTreeMap;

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

fn enzymes_json() -> Value {
    let text = std::fs::read_to_string(common::repo().join("tests/oracle/expected/enzymes.json")).unwrap();
    serde_json::from_str(&text).unwrap()
}

/// name -> sorted top-strand cut-gap indices, for every enzyme in the table
fn site_map(seq: &[u8], topology: Topology) -> BTreeMap<String, Vec<u64>> {
    let all: Vec<usize> = (0..enzymes().len()).collect();
    let mut map: BTreeMap<String, Vec<u64>> = enzymes().iter().map(|e| (e.name.clone(), Vec::new())).collect();
    for s in find_sites(seq, topology, &all).unwrap() {
        map.get_mut(&enzymes()[s.enzyme].name).unwrap().push(s.cut_top as u64);
    }
    for v in map.values_mut() {
        v.sort_unstable();
    }
    map
}

fn oracle_map(exp: &Value) -> BTreeMap<String, Vec<u64>> {
    exp["sites"].as_object().unwrap().iter().map(|(k, v)| (k.clone(), v.as_array().unwrap().iter().map(|x| x.as_u64().unwrap()).collect())).collect()
}

fn names(indices: &[usize]) -> Vec<&str> {
    indices.iter().map(|&i| enzymes()[i].name.as_str()).collect()
}

#[test]
fn sites_of_every_corpus_record_match_the_oracle() {
    let mut total = 0;
    for (file, rec, exp) in corpus() {
        assert!(exp["unverified"].as_array().unwrap().is_empty(), "{file}: unverified enzymes");
        let want = oracle_map(&exp);
        let got = site_map(&rec.seq, rec.topology);
        assert_eq!(got.len(), want.len(), "{file}: enzyme count");
        for (name, cuts) in &want {
            assert_eq!(got.get(name), Some(cuts), "{file} {} {name}", rec.name);
        }
        total += want.values().map(Vec::len).sum::<usize>();
    }
    assert!(total >= 40_000, "only {total} cuts compared");
}

#[test]
fn the_enzyme_table_equals_biopythons_definitions() {
    let json = enzymes_json();
    let defs = json["enzyme_defs"].as_object().unwrap();
    assert_eq!(defs.len(), enzymes().len());
    for e in enzymes() {
        let d = defs.get(&e.name).unwrap_or_else(|| panic!("{} is not in Biopython", e.name));
        assert_eq!(String::from_utf8_lossy(&e.site), d["site"].as_str().unwrap(), "{} site", e.name);
        assert_eq!(i64::from(e.cut_top), d["top"].as_i64().unwrap(), "{} top cut ({})", e.name, d["elucidate"]);
        assert_eq!(i64::from(e.cut_bottom), d["bottom"].as_i64().unwrap(), "{} bottom cut ({})", e.name, d["elucidate"]);
    }
}

/// Enzymes whose Biopython answer on a linear sequence differs from ours by an edge case, explained
/// in `probes_with_cuts_outside_the_site_and_on_both_strands_match_the_oracle`
const BIOPYTHON_EDGE_QUIRK: [&str; 2] = ["TspRI", "TscAI"];

#[test]
fn probes_with_cuts_outside_the_site_and_on_both_strands_match_the_oracle() {
    let json = enzymes_json();
    let probes = json["probes"].as_array().unwrap();
    assert!(probes.len() >= 2 * 200);
    let (mut linear_hits, mut circular_hits) = (0, 0);
    let mut mismatches: Vec<String> = Vec::new();
    for p in probes {
        let name = p["enzyme"].as_str().unwrap();
        let i = enzymes().iter().position(|e| e.name == name).unwrap();
        for (key, seq_key, topology) in [("linear", "seq", Topology::Linear), ("circular", "circ_seq", Topology::Circular)] {
            let seq = p[seq_key].as_str().unwrap().as_bytes();
            let want: Vec<u64> = p[key].as_array().unwrap().iter().map(|x| x.as_u64().unwrap()).collect();
            let mut got: Vec<u64> = find_sites(seq, topology, &[i]).unwrap().iter().map(|s| s.cut_top as u64).collect();
            got.sort_unstable();
            // Biopython's REBASE data gives TspRI and TscAI an overhang one base longer than their cuts
            // are apart, so on a line it drops a cut one base inside the end that really is inside.
            // We keep it, so Biopython's answer must be a subset of ours.
            let off_by_one = BIOPYTHON_EDGE_QUIRK.contains(&name) && topology == Topology::Linear;
            if off_by_one {
                assert!(want.iter().all(|w| got.contains(w)), "{name}: {got:?} vs {want:?}");
            } else if got != want {
                mismatches.push(format!("{name} {key} on {}: got {got:?}, Biopython {want:?}", p[seq_key]));
            }
            if topology == Topology::Linear {
                linear_hits += got.len();
            } else {
                circular_hits += got.len();
            }
        }
    }
    assert!(mismatches.is_empty(), "{} probes differ:\n{}", mismatches.len(), mismatches.join("\n"));
    assert!(linear_hits >= 600 && circular_hits >= 1000, "{linear_hits} linear and {circular_hits} circular probe cuts");
}

#[test]
fn every_reported_site_is_self_consistent() {
    for (file, rec, _) in corpus() {
        let n = rec.seq.len();
        let all: Vec<usize> = (0..enzymes().len()).collect();
        for s in find_sites(&rec.seq, rec.topology, &all).unwrap() {
            let e = &enzymes()[s.enzyme];
            assert!(s.site_start < n && s.cut_top < n.max(1) && s.cut_bottom <= n, "{file} {} {s:?}", e.name);
            if rec.topology == Topology::Linear {
                assert!(s.site_start + e.site.len() <= n, "{file} {} {s:?}", e.name);
            }
        }
    }
}

#[test]
fn puc19_unique_cutters() {
    let (rec, exp) = record("L09137.gb");
    let want = oracle_map(&exp);
    let unique = choose(&rec.seq, rec.topology, &EnzymeFilter::Unique);
    let got = names(&unique);
    for name in ["EcoRI", "HindIII", "BamHI"] {
        assert!(got.contains(&name), "{name}");
    }
    for name in &got {
        assert_eq!(want[*name].len(), 1, "{name} is not unique");
    }
    // and nothing that cuts once was missed
    let once = want.iter().filter(|(_, v)| v.len() == 1).count();
    assert_eq!(got.len(), once);
    let two = choose(&rec.seq, rec.topology, &EnzymeFilter::TwoCutters);
    assert!(!two.is_empty() && names(&two).iter().all(|n| want[*n].len() == 2));
    let comm = choose(&rec.seq, rec.topology, &EnzymeFilter::Commercial);
    assert!(names(&comm).iter().all(|n| !want[*n].is_empty()));
}

#[test]
fn lowercase_puc19_gives_identical_sites() {
    let (rec, exp) = record("L09137.gb");
    // the file stores lower case; test both cases and a mix explicitly
    let (lower, upper) = (rec.seq.to_ascii_lowercase(), rec.seq.to_ascii_uppercase());
    assert_ne!(lower, upper);
    let mixed: Vec<u8> = rec.seq.iter().enumerate().map(|(i, b)| if i % 2 == 0 { b.to_ascii_uppercase() } else { b.to_ascii_lowercase() }).collect();
    let want = oracle_map(&exp);
    for seq in [&lower, &upper, &mixed] {
        assert_eq!(site_map(seq, rec.topology), want);
    }
}

#[test]
fn n_over_the_ecori_site_removes_that_site_only() {
    let (rec, exp) = record("L09137.gb");
    let cut = exp["sites"]["EcoRI"][0].as_u64().unwrap() as usize;
    let start = cut - 1; // G^AATTC: the cut is one base into the site
    assert!(rec.seq[start..start + 6].eq_ignore_ascii_case(b"GAATTC"));
    for case in [false, true] {
        let mut seq = rec.seq.clone();
        seq[start..start + 6].fill(if case { b'n' } else { b'N' });
        let ecori = enzymes().iter().position(|e| e.name == "EcoRI").unwrap();
        assert!(find_sites(&seq, rec.topology, &[ecori]).unwrap().is_empty());
        // other enzymes elsewhere are unaffected
        let hind = enzymes().iter().position(|e| e.name == "HindIII").unwrap();
        assert_eq!(find_sites(&seq, rec.topology, &[hind]).unwrap().len(), 1);
    }
}

#[test]
fn rotating_a_circular_record_moves_every_site_with_it() {
    let (rec, exp) = record("L09137.gb");
    let (n, want) = (rec.seq.len() as u64, oracle_map(&exp));
    let ecori_start = want["EcoRI"][0] as usize - 1;
    // k = 3 puts the origin in the middle of EcoRI's site; the others are arbitrary
    for k in [ecori_start + 3, 1, 2, 777, rec.seq.len() - 1] {
        let mut rot = rec.seq.clone();
        rot.rotate_left(k);
        // a cut at c in the original is at (c - k) mod n in the rotated sequence
        let shifted: BTreeMap<String, Vec<u64>> = want
            .iter()
            .map(|(name, cuts)| {
                let mut v: Vec<u64> = cuts.iter().map(|c| (c + n - k as u64 % n) % n).collect();
                v.sort_unstable();
                (name.clone(), v)
            })
            .collect();
        assert_eq!(site_map(&rot, Topology::Circular), shifted, "rotated by {k}");
    }
    // with the origin inside the EcoRI site, the site is found once, running across the origin
    let mut rot = rec.seq.clone();
    rot.rotate_left(ecori_start + 3);
    let ecori = enzymes().iter().position(|e| e.name == "EcoRI").unwrap();
    let found = find_sites(&rot, Topology::Circular, &[ecori]).unwrap();
    assert_eq!(found.len(), 1);
    assert!(found[0].site_start + 6 > rot.len(), "{:?}", found[0]);
    // read as a line the same sequence has no EcoRI site
    assert!(find_sites(&rot, Topology::Linear, &[ecori]).unwrap().is_empty());
}

#[test]
fn choose_agrees_with_the_oracle_counts_on_every_corpus_record() {
    let mut picked = [0usize; 3];
    for (file, rec, exp) in corpus() {
        let want = oracle_map(&exp);
        // the enzymes of the table, in table order, whose oracle site count passes the test
        let derive =
            |keep: &dyn Fn(usize) -> bool| -> Vec<usize> { enzymes().iter().enumerate().filter(|(_, e)| keep(want[&e.name].len())).map(|(i, _)| i).collect() };
        let unique = derive(&|c| c == 1);
        let two = derive(&|c| c == 2);
        let commercial: Vec<usize> = enzymes().iter().enumerate().filter(|(_, e)| e.commercial && !want[&e.name].is_empty()).map(|(i, _)| i).collect();
        assert_eq!(choose(&rec.seq, rec.topology, &EnzymeFilter::Unique), unique, "{file} {} Unique", rec.name);
        assert_eq!(choose(&rec.seq, rec.topology, &EnzymeFilter::TwoCutters), two, "{file} {} TwoCutters", rec.name);
        assert_eq!(choose(&rec.seq, rec.topology, &EnzymeFilter::Commercial), commercial, "{file} {} Commercial", rec.name);
        picked[0] += unique.len();
        picked[1] += two.len();
        picked[2] += commercial.len();
    }
    assert!(picked.iter().all(|&p| p >= 100), "too few enzymes compared: {picked:?}");
}
