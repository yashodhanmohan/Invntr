//! Restriction digests against Biopython's frozen answers (`tests/oracle/expected/digest.json`,
//! built by `dump_digest.py`): 20 enzymes on every corpus record. These live in the formats crate
//! because they parse the corpus and bio may not depend on formats (Ruling R14).
//!
//! The comparison is on `Fragment::top_strand()`, the physical top strand, because that is what
//! Biopython's `catalyse` returns and its lengths sum to the record's length. A `footprint` holds
//! the single-stranded bases of both its ends, so the footprints of a digest sum to more.
//!
//! Biopython's `ovhg` has the opposite sign to LifeCraft's `bottom − top`: a 4-base 5′ overhang is
//! `-4` there and `+4` here.

mod common;

use std::path::Path;
use std::time::{Duration, Instant};

use bench_bio::{BioError, End, EndKind, Fragment, digest, index_of};
use bench_core::{Record, Topology};
use serde_json::Value;

/// The digest of the 4.6 Mb E. coli genome with a six-base cutter (design §4)
const GENOME_BUDGET: Duration = Duration::from_secs(2);

fn oracle() -> Vec<Value> {
    let text = std::fs::read_to_string(common::repo().join("tests/oracle/expected/digest.json")).unwrap();
    let v: Value = serde_json::from_str(&text).unwrap();
    v.as_array().unwrap().clone()
}

fn record(file: &str, index: usize) -> Record {
    common::read_file(&common::repo().join("tests/corpus").join(file)).records.remove(index)
}

fn u(v: &Value, key: &str) -> usize {
    v[key].as_u64().unwrap() as usize
}

fn i(v: &Value, key: &str) -> i64 {
    v[key].as_i64().unwrap()
}

fn s<'a>(v: &'a Value, key: &str) -> &'a str {
    v[key].as_str().unwrap()
}

/// What `ovhg` says an end cut by this enzyme must look like: the kind and the number of bases
fn wanted_end(ovhg: i64) -> (EndKind, usize) {
    match ovhg {
        0 => (EndKind::Blunt, 0),
        // Biopython's sign is the opposite of bottom − top
        v if v < 0 => (EndKind::FivePrime, v.unsigned_abs() as usize),
        v => (EndKind::ThreePrime, v.unsigned_abs() as usize),
    }
}

fn check_end(end: &End, ovhg: i64, what: &str) {
    let (kind, len) = wanted_end(ovhg);
    assert_eq!((end.kind, end.bases.len()), (kind, len), "{what}: {end:?} does not match ovhg {ovhg}");
}

/// Every end a digest with one enzyme cut: both ends of every fragment, except the two ends of a
/// linear record, which were never cut
fn cut_ends(fragments: &[Fragment], topology: Topology) -> Vec<(&End, String)> {
    let last = fragments.len().saturating_sub(1);
    let mut out = Vec::new();
    for (k, f) in fragments.iter().enumerate() {
        if topology == Topology::Circular || k > 0 {
            out.push((&f.left, format!("fragment {k} left")));
        }
        if topology == Topology::Circular || k < last {
            out.push((&f.right, format!("fragment {k} right")));
        }
    }
    out
}

#[test]
fn every_digest_matches_the_oracle() {
    let entries = oracle();
    assert!(entries.len() >= 300, "{} entries; rerun dump_digest.py", entries.len());
    let mut cutting = 0;
    for entry in &entries {
        let (file, name) = (s(entry, "file"), s(entry, "enzyme"));
        let what = format!("{file}[{}] {name}", u(entry, "record"));
        let rec = record(file, u(entry, "record"));
        let enzyme = index_of(name).unwrap_or_else(|| panic!("{what}: LifeCraft has no enzyme {name}"));
        assert_eq!(rec.seq.len(), u(entry, "length"), "{what}: length");
        let topology = rec.topology;
        assert_eq!(topology == Topology::Circular, s(entry, "topology") == "circular", "{what}: topology");
        let cuts = u(entry, "cuts");
        let got = digest(&rec, &[enzyme]);
        if cuts == 0 {
            // a circle with no site cannot be cut at all; a line is simply not cut
            match (topology, got) {
                (Topology::Circular, Err(BioError::NoSite { enzymes })) => assert_eq!(enzymes, name, "{what}"),
                (Topology::Linear, Ok((fragments, notices))) => {
                    assert_eq!(fragments.len(), 1, "{what}");
                    assert_eq!(fragments[0].top_strand().len(), rec.seq.len(), "{what}");
                    assert!(notices.is_empty(), "{what}: {notices:?}");
                }
                (t, other) => panic!("{what}: {t:?} with no site gave {:?}", other.map(|(f, n)| (f.len(), n))),
            }
            continue;
        }
        cutting += 1;
        let (fragments, notices) = got.unwrap_or_else(|e| panic!("{what}: {e}"));
        assert!(notices.is_empty(), "{what}: {notices:?}");
        let want: Vec<usize> = entry["fragments"].as_array().unwrap().iter().map(|f| u(f, "len")).collect();
        assert_eq!(fragments.len(), want.len(), "{what}: fragment count");
        let mut got_lens: Vec<usize> = fragments.iter().map(|f| f.top_strand().len()).collect();
        assert_eq!(got_lens.iter().sum::<usize>(), rec.seq.len(), "{what}: top strands do not sum to the record");
        let mut want_sorted = want.clone();
        got_lens.sort_unstable();
        want_sorted.sort_unstable();
        assert_eq!(got_lens, want_sorted, "{what}: fragment lengths");
        let ovhg = i(entry, "ovhg");
        for (end, which) in cut_ends(&fragments, topology) {
            check_end(end, ovhg, &format!("{what} {which}"));
        }
        // the ends of one break fit each other, so the pieces can be put back together
        for pair in fragments.windows(2) {
            assert!(bench_bio::ends_fit(&pair[0].right, &pair[1].left), "{what}: {:?} and {:?}", pair[0].right, pair[1].left);
        }
    }
    assert!(cutting >= 100, "only {cutting} entries cut anything; rerun dump_digest.py");
}

/// The oracle set must keep covering every kind of end and the awkward cases design §4 names
#[test]
fn the_oracle_set_covers_every_kind_of_end() {
    let entries = oracle();
    let cutting: Vec<&Value> = entries.iter().filter(|e| u(e, "cuts") > 0).collect();
    for (what, ovhg) in [("blunt", 0i64), ("5′ overhang", -4), ("3′ overhang", 4)] {
        assert!(cutting.iter().any(|e| i(e, "ovhg") == ovhg), "no {what} enzyme cuts anything in digest.json");
    }
    for name in ["BsaI", "BbsI", "SapI"] {
        assert!(cutting.iter().any(|e| s(e, "enzyme") == name), "no Type IIS case for {name} in digest.json");
    }
    assert!(cutting.iter().any(|e| s(e, "topology") == "circular"), "no circular case in digest.json");
    // pUC19 with BsmBI: one of its two sites straddles the origin (Review Focus 2)
    let straddling = entries.iter().find(|e| s(e, "file") == "L09137.gb" && s(e, "enzyme") == "BsmBI").unwrap();
    assert_eq!(u(straddling, "cuts"), 2, "pUC19/BsmBI no longer has the site across the origin");
}

/// A site that straddles the origin of pUC19: the overhang keeps its kind and its length, and the
/// fragment that wraps claims more bases than the record has.
#[test]
fn the_origin_straddling_site_of_puc19_cuts_like_any_other() {
    let rec = record("L09137.gb", 0);
    let enzyme = index_of("BsmBI").unwrap();
    let (fragments, notices) = digest(&rec, &[enzyme]).unwrap();
    assert!(notices.is_empty(), "{notices:?}");
    assert_eq!(fragments.len(), 2);
    let mut lens: Vec<usize> = fragments.iter().map(|f| f.top_strand().len()).collect();
    lens.sort_unstable();
    assert_eq!(lens, [42, 2644]);
    for f in &fragments {
        for end in [&f.left, &f.right] {
            assert_eq!((end.kind, end.bases.len()), (EndKind::FivePrime, 4), "{end:?}");
        }
    }
    assert!(fragments.iter().any(|f| f.source.start + f.source.len > rec.seq.len()), "no fragment runs past the end of the record");
}

/// The features of pBR322 come across to its fragments: each one lands in exactly one fragment
/// unless a cut goes through it, and no fragment claims a feature it does not cover.
#[test]
fn features_come_across_to_the_fragments() {
    let rec = record("J01749.gb", 0);
    let which = [index_of("EcoRI").unwrap(), index_of("HindIII").unwrap()];
    let (fragments, notices) = digest(&rec, &which).unwrap();
    assert!(notices.is_empty(), "{notices:?}");
    assert!(fragments.len() >= 2);
    let kept: usize = fragments.iter().map(|f| f.source.features.len()).sum();
    assert!(kept >= rec.features.len(), "{kept} features over {} fragments, from {}", fragments.len(), rec.features.len());
    for f in &fragments {
        for feature in &f.source.features {
            assert!(!feature.location.spans.is_empty(), "{:?} has no spans", feature.label());
            for span in &feature.location.spans {
                assert!(span.end <= f.len(), "{} reaches {} in a fragment of {}", feature.label(), span.end, f.len());
            }
        }
    }
}

/// Design §4's size budget. Release only:
/// `cargo test --release -p lifecraft-formats --test digest_oracle -- --ignored --nocapture`
#[test]
#[ignore = "release-only size budget; needs tests/corpus-local/NC_000913.gb"]
fn the_e_coli_genome_is_digested_in_under_two_seconds() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/corpus-local/NC_000913.gb");
    let Ok(bytes) = std::fs::read(&path) else {
        println!("skipped: {} is not readable", path.display());
        return;
    };
    let rec = bench_formats::read(&bytes, "NC_000913.gb").unwrap().records.remove(0);
    assert!(rec.seq.len() > 4_000_000, "{} bases", rec.seq.len());
    let enzyme = index_of("EcoRI").unwrap();
    let start = Instant::now();
    let (fragments, _) = digest(&rec, &[enzyme]).unwrap();
    let took = start.elapsed();
    println!("{} fragments of {} bases in {took:?}", fragments.len(), rec.seq.len());
    assert!(took < GENOME_BUDGET, "{took:?} is over the {GENOME_BUDGET:?} budget");
}

/// A feature as this test compares it: its key, its name, and each span with its partial marks
type Shape = (String, String, Vec<(usize, usize, bool, bool)>);

/// The partial-mark rule is written twice: `pcr.rs` carries features across a window of a record,
/// and `digest` carries them across a fragment's footprint. Nothing shares code between them, so
/// this test pins that they agree: for the same window of pBR322 they must give the same spans and
/// the same `<`/`>` marks. A blunt cutter is used so that a fragment's footprint and the amplified
/// window are the same bases.
#[test]
fn digest_and_pcr_mark_a_cut_feature_the_same_way() {
    let rec = record("J01749.gb", 0);
    let (fragments, notices) = digest(&rec, &[index_of("AluI").unwrap()]).unwrap();
    assert!(notices.is_empty(), "{notices:?}");
    let n = rec.seq.len();
    let (mut compared, mut partials) = (0, 0);
    for f in &fragments {
        let (start, len) = (f.source.start, f.source.len);
        // a window that does not run across the origin, long enough for two 25-base primers
        if start + len > n || len < 120 {
            continue;
        }
        let fwd = rec.seq.get(start..start + 25).unwrap().to_vec();
        let rev = bench_bio::revcomp(rec.seq.get(start + len - 25..start + len).unwrap());
        let products = bench_bio::pcr_products(&rec.seq, rec.topology, &fwd, &rev, 25).unwrap();
        // a primer that binds twice gives several products; such a window is not comparable
        let Some(product) = products.iter().find(|p| p.template_start == start && p.template_len() == len).filter(|_| products.len() == 1) else {
            continue;
        };
        let (amplified, _) = bench_bio::pcr_record(&rec, product, "F", "R", &fwd, &rev).unwrap();
        let shape = |features: &[bench_core::Feature]| -> Vec<Shape> {
            features
                .iter()
                .filter(|f| !(f.kind == "primer_bind" && matches!(f.qualifier("label"), Some("F") | Some("R"))))
                .map(|f| {
                    let spans = f.location.spans.iter().map(|sp| (sp.start, sp.end, sp.partial_start, sp.partial_end)).collect();
                    (f.kind.clone(), f.label(), spans)
                })
                .collect()
        };
        let (from_digest, from_pcr) = (shape(&f.source.features), shape(&amplified.features));
        assert_eq!(from_digest, from_pcr, "window {start}..{} of {n}", start + len);
        partials += from_digest.iter().flat_map(|(_, _, spans)| spans).filter(|&&(_, _, a, b)| a || b).count();
        compared += 1;
    }
    assert!(compared >= 3, "only {compared} windows compared");
    assert!(partials > 0, "no feature was trimmed in any of the {compared} windows, so the marks were never tested");
}
