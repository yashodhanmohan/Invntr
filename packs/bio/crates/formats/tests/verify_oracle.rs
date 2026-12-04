//! `verify` on real Sanger reads (design §3.5, §3.6). Nothing in the corpus is the construct these
//! reads came from, so the reference is built from a read's own trimmed bases: verified against
//! that, the read is `One`, forward, with no differences and identity 1.0; against the reverse
//! complement of it, `One`, reverse, the same. A substitution planted in the reverse reference
//! checks the mirrored `read_base` and `qual` against the file's own call and quality.
//!
//! Runs on the committed reads (`tests/corpus/sanger/`) and, when present, the gitignored
//! `tests/corpus-local/sanger/` set.

mod common;

use bench_bio::{AlignParams, Diff, Trace, Verdict, Verification, revcomp, verify};
use bench_core::{Strand, Topology};
use bench_formats::read_trace;
use std::path::{Path, PathBuf};

const CUTOFF: f64 = 0.05;

fn load(path: &Path) -> Trace {
    let bytes = std::fs::read(path).unwrap();
    let name = path.file_name().unwrap().to_str().unwrap();
    read_trace(&bytes, name).unwrap_or_else(|e| panic!("{name}: {e}"))
}

fn one(v: Verdict, what: &str) -> Verification {
    match v {
        Verdict::One(x) => x,
        other => panic!("{what}: expected One, got {other:?}"),
    }
}

fn acgt(b: u8) -> bool {
    matches!(b, b'A' | b'C' | b'G' | b'T')
}

/// The read's own trimmed bases as the reference: one exact placement either way round
fn check_read(t: &Trace) {
    let name = t.name.as_str();
    let trim = t.trim(CUTOFF);
    let trimmed = t.bases[trim.clone()].to_vec();
    let len = trimmed.len();
    let p = AlignParams::default();

    let fwd = one(verify(t, &trimmed, Topology::Linear, 3, CUTOFF, &p).unwrap(), name);
    assert_eq!(fwd.strand, Strand::Forward, "{name}");
    assert!(fwd.diffs.is_empty(), "{name}: {:?}", fwd.diffs);
    assert_eq!(fwd.identity, 1.0, "{name}");
    assert_eq!((fwd.ref_start, fwd.ref_end, fwd.overhang_start, fwd.overhang_end), (0, len, 0, 0), "{name}");
    assert_eq!(fwd.trim, trim, "{name}");
    assert_eq!(fwd.trim_cutoff, CUTOFF);
    assert_eq!(fwd.revision, 3);
    assert_eq!(fwd.name, name);

    let rc = revcomp(&trimmed);
    let rev = one(verify(t, &rc, Topology::Linear, 3, CUTOFF, &p).unwrap(), name);
    assert_eq!(rev.strand, Strand::Reverse, "{name}");
    assert!(rev.diffs.is_empty(), "{name}: {:?}", rev.diffs);
    assert_eq!(rev.identity, 1.0, "{name}");
    assert_eq!((rev.ref_start, rev.ref_end, rev.overhang_start, rev.overhang_end), (0, len, 0, 0), "{name}");
    assert_eq!(rev.trim, trim, "{name}: the trim stays in file order");

    // plant one substitution in the reverse reference, at a clean A/C/G/T call in the middle of
    // the read with a neighbour of different quality (so a forwards quality would be caught)
    let mid = len / 2;
    let j = (mid..len.saturating_sub(20))
        .find(|&j| {
            let file_idx = trim.end - 1 - j; // reference j pairs with this file base
            let unmirrored = trim.start + j;
            acgt(rc[j]) && t.quality[file_idx] != t.quality[unmirrored]
        })
        .unwrap_or_else(|| panic!("{name}: no clean base to plant at"));
    let file_idx = trim.end - 1 - j;
    let mut planted = rc.clone();
    planted[j] = if rc[j] == b'A' { b'C' } else { b'A' };
    let v = one(verify(t, &planted, Topology::Linear, 3, CUTOFF, &p).unwrap(), name);
    assert_eq!(v.strand, Strand::Reverse, "{name}");
    let complement = revcomp(&[t.bases[file_idx]])[0];
    assert_eq!(
        v.diffs,
        vec![Diff::Sub { at: j, ref_base: planted[j], read_base: complement, qual: t.quality[file_idx] }],
        "{name}: read_base is the complement of the file's call, qual the file's quality at the mirrored index"
    );
    assert_eq!(v.identity, (v_aligned(&rc) - 1) as f64 / v_aligned(&rc) as f64, "{name}");
}

/// Aligned bases of an exact self-placement: every A/C/G/T pair
fn v_aligned(seq: &[u8]) -> usize {
    seq.iter().filter(|&&b| acgt(b)).count()
}

#[test]
fn the_27f_read_verifies_against_its_own_bases_on_both_strands() {
    let t = load(&common::repo().join("tests/corpus/sanger/Sample_3_27F.ab1"));
    check_read(&t);
}

#[test]
fn every_committed_read_verifies_against_its_own_bases() {
    let dir = common::repo().join("tests/corpus/sanger");
    let mut n = 0;
    for e in std::fs::read_dir(&dir).unwrap() {
        let path = e.unwrap().path();
        if path.extension().and_then(|x| x.to_str()) == Some("ab1") {
            check_read(&load(&path));
            n += 1;
        }
    }
    assert_eq!(n, 3);
}

#[test]
fn every_local_read_verifies_against_its_own_bases() {
    let dir = common::repo().join("tests/corpus-local/sanger");
    if !dir.is_dir() {
        eprintln!("skipped: {} is absent (gitignored local corpus)", dir.display());
        return;
    }
    let mut files: Vec<PathBuf> = Vec::new();
    for sample in std::fs::read_dir(&dir).unwrap() {
        let sample = sample.unwrap().path();
        if !sample.is_dir() {
            continue;
        }
        for e in std::fs::read_dir(&sample).unwrap() {
            let path = e.unwrap().path();
            if path.extension().and_then(|x| x.to_str()) == Some("ab1") {
                files.push(path);
            }
        }
    }
    files.sort();
    assert!(!files.is_empty(), "{} holds no .ab1 files", dir.display());
    for path in &files {
        check_read(&load(path));
    }
    eprintln!("verified {} local reads", files.len());
}
