//! Size targets (spec §5.3): bacterial genomes up to 15 Mb open and stay usable.
//!
//! Every test here is `#[ignore]`d and only means something in release:
//! `cargo test --release -p lifecraft-engine --test perf -- --ignored --nocapture`
//!
//! The E. coli genome (`tests/corpus-local/NC_000913.gb`, 4.6 Mb, about 9000 features) is local
//! only; when it is absent its cases print a note and the generated 15 Mb record still runs, so a
//! test never passes on nothing.

use std::path::Path;
use std::time::{Duration, Instant};

use base64::Engine as _;
use bench_life_engine::core::{Feature, Location, LocationOp, Qualifier, Record, Span, Strand, Topology};
use bench_life_engine::{Session, execute};
use serde_json::{Value, json};

const OPEN_BUDGET: Duration = Duration::from_secs(5);
const SITES_BUDGET: Duration = Duration::from_secs(2);
const EDIT_BUDGET: Duration = Duration::from_millis(50);

fn ecoli() -> Option<Vec<u8>> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/corpus-local/NC_000913.gb");
    match std::fs::read(&path) {
        Ok(bytes) => Some(bytes),
        Err(e) => {
            println!("skipping E. coli: {} is not readable ({e})", path.display());
            None
        }
    }
}

/// `n` pseudo-random bases (xorshift: the same every run)
fn bases(n: usize, mut x: u64) -> Vec<u8> {
    (0..n)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            b"ACGT"[(x >> 33) as usize % 4]
        })
        .collect()
}

/// A 15 Mb linear record with a feature every 2 kb, each 12 kb long (six overlap everywhere),
/// alternating strands, with a few qualifiers each: written as one GenBank file
fn genbank_15mb() -> Vec<u8> {
    let len = 15_000_000;
    let seq = bases(len, 0x2545_f491_4f6c_dd1d);
    let features = (0..len / 2000)
        .map(|k| {
            let start = k * 2000;
            let end = (start + 12_000).min(len);
            let strand = if k % 2 == 0 { Strand::Forward } else { Strand::Reverse };
            Feature {
                kind: if k % 3 == 0 { "CDS".into() } else { "gene".into() },
                location: Location {
                    spans: vec![Span { start, end, strand, partial_start: false, partial_end: false, between: false }],
                    op: LocationOp::Single,
                    verbatim: None,
                },
                qualifiers: vec![
                    Qualifier { key: "label".into(), value: Some(format!("f{k}")) },
                    Qualifier { key: "note".into(), value: Some("a generated feature for the size checks".into()) },
                ],
            }
        })
        .collect();
    let mut rec = Record { name: "big15".into(), topology: Topology::Linear, seq, features, ..Record::default() };
    rec.header.locus_name = "big15".into();
    rec.header.locus_rest = "DNA".into();
    bench_life_engine::formats::genbank::write(&rec).into_bytes()
}

/// 15 Mb of A, C and G only, with seven classic six-cutter sites (each has a T) planted once:
/// no enzyme that needs a T is ruled out early, so the unique filter reads all 15 Mb, and there
/// are unique cutters to find. As FASTA
fn acg_15mb_with_planted_sites() -> Vec<u8> {
    let mut seq: Vec<u8> = bases(15_000_000, 0x2545_f491_4f6c_dd1d).into_iter().map(|b| if b == b'T' { b'G' } else { b }).collect();
    for (k, site) in [b"GAATTC", b"AAGCTT", b"GGATCC", b"TCTAGA", b"CTGCAG", b"GAGCTC", b"GGTACC"].iter().enumerate() {
        let at = 1_000_000 + k * 2_000_000;
        seq[at..at + 6].copy_from_slice(&site[..]);
    }
    let mut out = b">acg15 planted\n".to_vec();
    for line in seq.chunks(80) {
        out.extend_from_slice(line);
        out.push(b'\n');
    }
    out
}

/// A 5 Mb FASTA record with the whole sequence on one line
fn fasta_5mb_one_line() -> Vec<u8> {
    let mut out = b">one_line 5 Mb on a single line\n".to_vec();
    out.extend(bases(5_000_000, 0x9e37_79b9_7f4a_7c15));
    out.push(b'\n');
    out
}

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    execute(s, id, &p).unwrap_or_else(|e| panic!("{id}: {e}"))
}

/// Time `file.open_bytes` (base64 decoding included: the browser's path) and return the session
fn open_timed(name: &str, bytes: &[u8]) -> (Session, Duration) {
    let b64 = base64::engine::general_purpose::STANDARD.encode(bytes);
    let mut s = Session::new();
    let start = Instant::now();
    let r = run(&mut s, "file.open_bytes", json!({"name": name, "base64": b64}));
    let took = start.elapsed();
    assert_eq!(r["docs"].as_array().map(Vec::len), Some(1), "{name}: one record");
    (s, took)
}

fn length(s: &mut Session) -> u64 {
    run(s, "seq.info", json!({}))["length"].as_u64().unwrap_or(0)
}

#[test]
#[ignore = "timing: run with --release --ignored --nocapture"]
fn open_bytes_of_large_files_takes_under_five_seconds() {
    let mut cases: Vec<(&str, Vec<u8>, u64)> = vec![("big15.gb", genbank_15mb(), 15_000_000), ("one_line.fasta", fasta_5mb_one_line(), 5_000_000)];
    if let Some(bytes) = ecoli() {
        cases.insert(0, ("NC_000913.gb", bytes, 4_641_652));
    }
    for (name, bytes, want) in cases {
        let (mut s, took) = open_timed(name, &bytes);
        println!("open_bytes {name} ({:.1} MB): {took:?}", bytes.len() as f64 / 1e6);
        assert_eq!(length(&mut s), want, "{name}");
        assert!(took < OPEN_BUDGET, "{name}: open_bytes took {took:?}");
    }
}

/// Choose the unique cutters, then find their sites, as the enzymes panel does
fn unique_sites_timed(s: &mut Session) -> (usize, usize, Duration) {
    let start = Instant::now();
    let chosen = run(s, "enzyme.choose", json!({"filter": "unique"}));
    let sites = run(s, "enzyme.sites", json!({}));
    let took = start.elapsed();
    let enzymes = chosen["enzymes"].as_array().map_or(0, Vec::len);
    let sites = sites.as_array().map_or(0, Vec::len);
    // a unique cutter cuts once (an enzyme whose site is a palindrome is found once too)
    assert_eq!(sites, enzymes, "one site per unique cutter");
    (enzymes, sites, took)
}

#[test]
#[ignore = "timing: run with --release --ignored --nocapture"]
fn unique_cutters_and_their_sites_take_under_two_seconds() {
    let mut cases: Vec<(&str, Vec<u8>)> = vec![("big15.gb", genbank_15mb()), ("acg15.fasta", acg_15mb_with_planted_sites())];
    if let Some(bytes) = ecoli() {
        cases.insert(0, ("NC_000913.gb", bytes));
    }
    for (name, bytes) in cases {
        let (mut s, _) = open_timed(name, &bytes);
        let (enzymes, sites, took) = unique_sites_timed(&mut s);
        if name == "acg15.fasta" {
            // EcoRI, HindIII, BamHI, XbaI, PstI, SacI, KpnI and their isoschizomers at least
            assert!(enzymes >= 7, "{name}: the planted sites make unique cutters ({enzymes})");
        }
        println!("unique filter + find_sites on {name}: {enzymes} enzymes, {sites} sites in {took:?}");
        assert!(took < SITES_BUDGET, "{name}: took {took:?}");
        // and on the circle, where sites across the origin count too
        run(&mut s, "seq.topology", json!({"circular": true}));
        let (enzymes, sites, took) = unique_sites_timed(&mut s);
        println!("unique filter + find_sites on {name} as a circle: {enzymes} enzymes, {sites} sites in {took:?}");
        assert!(took < SITES_BUDGET, "{name} circular: took {took:?}");
    }
}

#[test]
#[ignore = "timing: run with --release --ignored --nocapture"]
fn one_insert_and_its_undo_take_under_fifty_milliseconds() {
    let mut cases: Vec<(&str, Vec<u8>)> = vec![("big15.gb", genbank_15mb())];
    if let Some(bytes) = ecoli() {
        cases.insert(0, ("NC_000913.gb", bytes));
    }
    for (name, bytes) in cases {
        let (mut s, _) = open_timed(name, &bytes);
        let len = length(&mut s);
        let mut slowest = Duration::ZERO;
        // inside features, at the start, in the middle and appended at the end
        for at in [1, len / 2, len + 1] {
            let start = Instant::now();
            run(&mut s, "seq.insert", json!({"at": at, "bases": "GAATTC"}));
            run(&mut s, "edit.undo", json!({}));
            let took = start.elapsed();
            assert_eq!(length(&mut s), len, "{name}: undone");
            println!("seq.insert at {at} + edit.undo on {name}: {took:?}");
            slowest = slowest.max(took);
        }
        assert!(slowest < EDIT_BUDGET, "{name}: insert + undo took {slowest:?}");
    }
}
