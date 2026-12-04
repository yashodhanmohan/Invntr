//! No false alarms (ruling S4-R50). The repeat labels, `cut` on a `several` list and the
//! `too_repetitive` verdict, must never appear on an ordinary read. Real reads against references
//! that hold them once (both strands, linear and circular, in flanks), clean synthetic reads, and
//! the 27F read against the E. coli genome (16S, seven copies): every answer is uncut, and no seed
//! k-mer was dropped as too frequent.
//!
//! The rule that makes this hold (crates/bio/src/verify.rs, step 5): a list is cut only when a
//! cap was reached at a new place, or when a k-mer of the read was dropped for occurring more than
//! 64 times and the copies it could hide might score within the margin. A read with no dropped
//! k-mer and no cap reached cannot carry the label, and these reads have neither.

mod common;

use bench_bio::{AlignParams, Aligned, Trace, Verdict, align_scored, revcomp, verify, verify_strand};
use bench_core::{Strand, Topology};
use bench_formats::read_trace;
use std::path::{Path, PathBuf};

const CUTOFF: f64 = 0.05;

fn random_seq(seed: u64, n: usize) -> Vec<u8> {
    let mut x = seed.wrapping_add(0x9E37_79B9_7F4A_7C15);
    (0..n)
        .map(|_| {
            x = x.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            b"ACGT"[(x >> 62) as usize]
        })
        .collect()
}

fn load(path: &Path) -> Trace {
    let name = path.file_name().unwrap().to_string_lossy().into_owned();
    read_trace(&std::fs::read(path).unwrap(), &name).unwrap_or_else(|e| panic!("{name}: {e}"))
}

/// Both strands' alignment of the trimmed read, as `verify` runs them
fn sides(t: &Trace, reference: &[u8], topology: Topology) -> [Aligned; 2] {
    let trim = t.trim(CUTOFF);
    let read = &t.bases[trim.clone()];
    let qual = &t.quality[trim];
    let rq: Vec<u8> = qual.iter().rev().copied().collect();
    let p = AlignParams::default();
    [
        align_scored(read, qual, reference, topology, Strand::Forward, &p).unwrap(),
        align_scored(&revcomp(read), &rq, reference, topology, Strand::Reverse, &p).unwrap(),
    ]
}

/// The read must be `One`, and neither strand may have dropped a k-mer or reached a cap
fn clean(what: &str, t: &Trace, reference: &[u8], topology: Topology, strand: Strand) {
    let v = verify(t, reference, topology, 1, CUTOFF, &AlignParams::default()).unwrap();
    match &v {
        Verdict::One(x) => assert_eq!(x.strand, strand, "{what}"),
        other => panic!("{what}: expected One, got {other:?}"),
    }
    for a in sides(t, reference, topology) {
        assert_eq!((a.masked, a.hidden_bound, a.cut), (0, None, false), "{what}: nothing dropped, nothing cut");
    }
}

/// The read's trimmed bases in random flanks, forward and reverse, linear and circular (the
/// circle turned so its origin falls inside the read)
fn in_flanks(t: &Trace, seed: u64) {
    let trim = t.trim(CUTOFF);
    let read = &t.bases[trim];
    let mut fwd = random_seq(seed, 150);
    fwd.extend_from_slice(read);
    fwd.extend(random_seq(seed + 1, 150));
    let rev = revcomp(&fwd);
    let name = &t.name;
    for (label, reference, strand) in [("forward", fwd, Strand::Forward), ("reverse", rev, Strand::Reverse)] {
        clean(&format!("{name} {label} linear"), t, &reference, Topology::Linear, strand);
        let turn = 150 + read.len() / 2;
        let mut circle = reference[turn..].to_vec();
        circle.extend_from_slice(&reference[..turn]);
        clean(&format!("{name} {label} circular, over the origin"), t, &circle, Topology::Circular, strand);
    }
}

fn ab1_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for e in entries.flatten() {
        let p = e.path();
        if p.is_dir() {
            ab1_files(&p, out);
        } else if p.extension().is_some_and(|x| x == "ab1") {
            out.push(p);
        }
    }
}

#[test]
fn the_committed_reads_carry_no_repeat_label() {
    let mut files = Vec::new();
    for e in std::fs::read_dir(common::repo().join("tests/corpus/sanger")).unwrap().flatten() {
        if e.path().extension().is_some_and(|x| x == "ab1") {
            files.push(e.path());
        }
    }
    files.sort();
    assert_eq!(files.len(), 3, "{files:?}");
    for (i, f) in files.iter().enumerate() {
        in_flanks(&load(f), 10 + i as u64 * 7);
    }
}

#[test]
fn the_local_reads_carry_no_repeat_label() {
    let dir = common::repo().join("tests/corpus-local/sanger");
    let mut files = Vec::new();
    ab1_files(&dir, &mut files);
    if files.is_empty() {
        println!("skipped: no .ab1 files under {}", dir.display());
        return;
    }
    files.sort();
    for (i, f) in files.iter().enumerate() {
        in_flanks(&load(f), 100 + i as u64 * 7);
    }
    println!("{} local reads: no label", files.len());
}

#[test]
fn clean_synthetic_reads_carry_no_repeat_label() {
    for (i, len) in [30usize, 60, 200, 500, 1000, 1500].into_iter().enumerate() {
        let seed = 500 + i as u64;
        let read = random_seq(seed, len);
        let t = Trace {
            name: format!("synthetic-{len}.ab1"),
            bases: read.clone(),
            quality: vec![40; len],
            peaks: (0..len as u32).map(|i| i * 10).collect(),
            channels: [vec![0; 10], vec![0; 10], vec![0; 10], vec![0; 10]],
            order: *b"GATC",
            notices: Vec::new(),
        };
        in_flanks(&t, seed * 3);
        // and inside a 20 kb reference
        let mut big = random_seq(seed * 5, 10_000);
        big.extend_from_slice(&t.bases[t.trim(CUTOFF)]);
        big.extend(random_seq(seed * 5 + 1, 10_000));
        clean(&format!("{len} bases in 20 kb"), &t, &big, Topology::Linear, Strand::Forward);
        clean(&format!("{len} bases in 20 kb, circular"), &t, &big, Topology::Circular, Strand::Forward);
    }
}

/// Release only, with the genome:
/// `cargo test --release -p lifecraft-formats --test repeat_notice -- --ignored --nocapture`
#[test]
#[ignore = "release only; needs tests/corpus-local/NC_000913.gb"]
fn the_27f_read_against_e_coli_carries_no_repeat_label() {
    let path = common::repo().join("tests/corpus-local/NC_000913.gb");
    let Ok(bytes) = std::fs::read(&path) else {
        println!("skipped: {} is not readable", path.display());
        return;
    };
    let rec = bench_formats::read(&bytes, "NC_000913.gb").unwrap().records.remove(0);
    let t = load(&common::repo().join("tests/corpus/sanger/Sample_3_27F.ab1"));
    let p = AlignParams::default();
    // both strands at once is BothStrands (16S lies on both strands of the genome), which lists
    // no members, so each strand is asked on its own: the list it gives must not be cut
    assert!(matches!(verify(&t, &rec.seq, rec.topology, 1, CUTOFF, &p).unwrap(), Verdict::BothStrands { cut: false, .. }));
    for strand in [Strand::Forward, Strand::Reverse] {
        let v = verify_strand(&t, &rec.seq, rec.topology, 1, CUTOFF, &p, Some(strand)).unwrap();
        match &v {
            Verdict::One(_) | Verdict::Several { cut: false, .. } => {}
            other => panic!("{strand:?}: expected an uncut answer, got {other:?}"),
        }
        let n = if let Verdict::Several { members, .. } = &v { members.len() } else { 1 };
        println!("{strand:?}: {n} placement(s), not cut");
    }
    for (a, s) in sides(&t, &rec.seq, rec.topology).iter().zip(["forward", "reverse"]) {
        println!("{s}: {} read bases in dropped k-mers, bound {:?}, cap reached {}", a.masked, a.hidden_bound, a.cut);
        assert_eq!((a.masked, a.hidden_bound, a.cut), (0, None, false), "{s}: nothing dropped, nothing cut");
    }
}
