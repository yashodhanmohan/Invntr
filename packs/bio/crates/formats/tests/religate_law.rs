//! The law of S3: cut a plasmid, join its fragments back in the order the digest returned them,
//! and you have the plasmid again — the same length, a rotation of the same bases, and every
//! feature still covering the bases it covered before (design §4).
//!
//! It runs through `join`, never `ligate`: one palindromic cutter makes `(n−1)!·2^(n−1)`
//! arrangements, so a law routed through the search would hit the assembly cap and prove nothing.
//!
//! These live in the formats crate because they parse the corpus and bio may not depend on formats
//! (Ruling R14). The law is its own reference: Biopython is not usable here, because its circular
//! digest loses bases when a cut straddles the origin.

mod common;

use std::collections::{BTreeMap, BTreeSet};

use bench_bio::{Placed, digest, enzymes, find_sites, index_of, join, revcomp};
use bench_core::{Feature, Record, Strand, Topology};

/// The most cuts the law is checked at (design §4)
const MAX_CUTS: usize = 8;

/// Every circular record in the corpus, with the file it came from
fn plasmids() -> Vec<(String, Record)> {
    let mut out = Vec::new();
    for path in common::corpus_files(&["gb"]) {
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("?").to_string();
        for rec in common::read_file(&path).records {
            if rec.topology == Topology::Circular && !rec.seq.is_empty() {
                out.push((name.clone(), rec));
            }
        }
    }
    assert!(out.len() >= 4, "the corpus must hold several plasmids");
    out
}

/// The enzymes in `which` that cut `rec` between 1 and [`MAX_CUTS`] times. One site search over the
/// whole list is far cheaper than one digest per enzyme.
fn cutters(rec: &Record, which: &[usize]) -> Vec<usize> {
    let sites = find_sites(&rec.seq, Topology::Circular, which).unwrap_or_else(|e| panic!("find_sites: {e}"));
    let mut count: BTreeMap<usize, usize> = BTreeMap::new();
    for s in sites {
        *count.entry(s.enzyme).or_default() += 1;
    }
    count.into_iter().filter(|&(_, n)| (1..=MAX_CUTS).contains(&n)).map(|(e, _)| e).collect()
}

/// `len` bases of `seq` from `start`, around the origin
fn rotation(seq: &[u8], start: usize) -> Vec<u8> {
    let n = seq.len();
    (0..n).filter_map(|k| seq.get((start + k) % n.max(1)).copied()).collect()
}

/// Every base each feature covers, in the parent's coordinates, keyed by what the feature is.
///
/// A set of positions is the right shape for the law: it does not care that the rotation split one
/// feature into two pieces, that a piece arrived with a partial mark, or in which order the pieces
/// are written — only that no base of a feature was lost, gained or moved to the other strand.
/// Features whose location is kept as text cannot be moved and are left out by design.
fn covered(features: &[Feature], place: &dyn Fn(usize, Strand) -> (usize, bool)) -> BTreeMap<(String, String), BTreeSet<(usize, bool)>> {
    let mut out: BTreeMap<(String, String), BTreeSet<(usize, bool)>> = BTreeMap::new();
    for f in features.iter().filter(|f| f.location.verbatim.is_none()) {
        let bases = out.entry((f.kind.clone(), f.label())).or_default();
        for sp in &f.location.spans {
            assert!(!sp.between, "no corpus feature sits between two bases; this test does not model one");
            for p in sp.start..sp.end {
                bases.insert(place(p, sp.strand));
            }
        }
    }
    out
}

/// Where base `p` of a construct that reads along the parent, from `start`, sits on the parent
fn along(start: usize, n: usize) -> impl Fn(usize, Strand) -> (usize, bool) {
    move |p, strand| ((p + start) % n.max(1), strand == Strand::Reverse)
}

/// Where base `p` of a construct that is a rotation of the parent's reverse complement, from
/// `start` of it, sits on the parent: base `j` of the reverse complement is base `n − 1 − j` of the
/// parent, on the other strand
fn against(start: usize, n: usize) -> impl Fn(usize, Strand) -> (usize, bool) {
    move |p, strand| {
        let j = (start + p) % n.max(1);
        (n.max(1) - 1 - j, strand != Strand::Reverse)
    }
}

/// The rotations a rejoin could start at, as offsets into the parent's reverse complement: every
/// fragment boundary, with and without its overhang. A join may pick any of them — the law is about
/// the molecule, not about which base comes first.
fn starts(fragments: &[bench_bio::Fragment], n: usize) -> Vec<usize> {
    fragments
        .iter()
        .flat_map(|f| {
            let (from, to) = (f.source.start, f.source.start.saturating_add(f.source.len));
            [from, from.saturating_add(f.left.bases.len()), to.saturating_sub(1), to.saturating_sub(1).saturating_sub(f.right.bases.len())]
        })
        // the parent position `p` is position `n − 1 − p` of the reverse complement
        .map(|p| (n.max(1) - 1 - p % n.max(1)) % n.max(1))
        .collect()
}

/// Digest every plasmid with every enzyme in `which` that cuts it 1 to [`MAX_CUTS`] times, join the
/// fragments back into a circle, and check the plasmid came back whole. The count of digests
/// checked per fragment count comes back, so the test can say the law was really exercised.
fn law(which: &[usize]) -> BTreeMap<usize, usize> {
    let mut checked: BTreeMap<usize, usize> = BTreeMap::new();
    for (file, rec) in plasmids() {
        let n = rec.seq.len();
        let back = revcomp(&rec.seq);
        let before = covered(&rec.features, &along(0, n));
        for enzyme in cutters(&rec, which) {
            let name = enzymes().get(enzyme).map_or("?", |e| e.name.as_str());
            let what = format!("{file} {} with {name}", rec.name);
            // an enzyme whose breaks all fall away (too close together) cuts nothing: no law to check
            let Ok((fragments, _notices)) = digest(&rec, &[enzyme]) else { continue };
            let parts: Vec<Placed> = (0..fragments.len()).map(|fragment| Placed { fragment, reversed: false }).collect();
            let built = join(&fragments, &parts, true).unwrap_or_else(|e| panic!("{what}: join: {e}"));
            let start = fragments.first().map_or(0, |f| f.source.start);
            assert_eq!(built.seq.len(), n, "{what}: length");
            assert_eq!(built.seq, rotation(&rec.seq, start), "{what}: bases");
            assert_eq!(covered(&built.features, &along(start, n)), before, "{what}: features");
            // the joins took nothing away: every base of every feature is in the construct, so the
            // only warning a rejoin could honestly carry is about a location it could not move
            assert!(built.warnings.is_empty(), "{what}: {:?}", built.warnings);
            // and the same fragments used the other way round, in the other order, are the same
            // molecule read on the other strand
            let turned: Vec<Placed> = (0..fragments.len()).rev().map(|fragment| Placed { fragment, reversed: true }).collect();
            let flipped = join(&fragments, &turned, true).unwrap_or_else(|e| panic!("{what} flipped: join: {e}"));
            assert_eq!(flipped.seq.len(), n, "{what} flipped: length");
            let from = starts(&fragments, n)
                .into_iter()
                .find(|&start| flipped.seq == rotation(&back, start))
                .unwrap_or_else(|| panic!("{what} flipped: not the reverse complement of any rotation"));
            assert_eq!(covered(&flipped.features, &against(from, n)), before, "{what} flipped: features");
            assert!(flipped.warnings.is_empty(), "{what} flipped: {:?}", flipped.warnings);
            *checked.entry(fragments.len()).or_default() += 1;
        }
    }
    checked
}

#[test]
fn cut_then_rejoin_is_the_original() {
    let all: Vec<usize> = (0..enzymes().len()).collect();
    let checked = law(&all);
    // every cut count from a single cut to eight, on nine plasmids
    assert_eq!(checked.keys().copied().collect::<Vec<usize>>(), (1..=MAX_CUTS).collect::<Vec<usize>>(), "{checked:?}");
    assert!(checked.values().sum::<usize>() > 2000, "{checked:?}");
}

#[test]
fn the_law_holds_for_type_two_s_enzymes() {
    // their overhangs are not their own reverse complements, so a wrong `End.bases` convention
    // fails here even though it passes every EcoRI and HindIII case
    let names = ["BsaI", "BbsI", "SapI"];
    let which: Vec<usize> = names.iter().map(|n| index_of(n).unwrap_or_else(|| panic!("no enzyme {n}"))).collect();
    let checked = law(&which);
    assert!(checked.values().sum::<usize>() >= 9, "{checked:?}");
    assert!(checked.keys().any(|&n| n > 1), "no plasmid was cut more than once: {checked:?}");
}
