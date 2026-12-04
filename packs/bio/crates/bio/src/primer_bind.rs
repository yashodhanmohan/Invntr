//! Where a primer binds on a template.
//!
//! A primer binds where its 3′-most `min3` bases (10–30, default 15; the whole primer if it is
//! shorter) match the template exactly, on either strand, and across the origin of a circular
//! template. From there the annealing part extends toward the primer's 5′ end while the bases keep
//! matching; whatever is left 5′ of that is the tail. No mismatches are allowed inside the
//! annealing part.
//!
//! The template is read once with a rolling 2-bit code of the current k-mer, the same circular
//! wrap as [`crate::find_dna`] (read on `k − 1` bases past the end of a circle) without its IUPAC
//! masks: a template base that is not A, C, G or T never matches.

use crate::BioError;
use crate::orf::wrap_end;
use bench_core::{Strand, Topology};
use std::collections::HashMap;

/// More binding sites than this is an error ([`BioError::TooManyBindings`]).
pub const MAX_BINDINGS: usize = 100;
/// Bases at the 3′ end that must match exactly, by default.
pub const DEFAULT_MIN3: usize = 15;
/// The allowed range of the 3′ exact match; anything outside is clamped into it.
pub const MIN3_RANGE: (usize, usize) = (10, 30);

/// One place a primer binds. `anneal_start..anneal_end` is 0-based and half-open on the top
/// strand, whichever strand the primer reads on; `anneal_start > anneal_end` when it runs across
/// the origin, and `anneal_end` is the template length (not 0) when it ends on the last base.
/// `tail` is the primer's unmatched 5′ part, 5′→3′.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Binding {
    pub strand: Strand,
    pub anneal_start: usize,
    pub anneal_end: usize,
    pub anneal_len: usize,
    pub tail: Vec<u8>,
}

/// A/C/G/T in either case as 0..4
pub(crate) fn code(b: u8) -> Option<u64> {
    match b.to_ascii_uppercase() {
        b'A' => Some(0),
        b'C' => Some(1),
        b'G' => Some(2),
        b'T' => Some(3),
        _ => None,
    }
}

/// The 2-bit codes of `seed` and of its reverse complement, or `None` if it holds anything but
/// A/C/G/T. `seed` is at most 32 bases.
pub(crate) fn seed_codes(seed: &[u8]) -> Option<(u64, u64)> {
    let (mut fw, mut rc) = (0u64, 0u64);
    for (i, &b) in seed.iter().enumerate() {
        let c = code(b)?;
        fw = (fw << 2) | c;
        rc |= (3 - c) << (2 * i);
    }
    Some((fw, rc))
}

/// Calls `visit(start, code)` for every `k`-mer of only A/C/G/T, `start` ascending. On a circle
/// the k-mers that run across the origin are included. Stops when `visit` returns `false`.
/// Nothing is visited when `k` is 0, over 32, or longer than the template.
pub(crate) fn for_each_kmer(template: &[u8], circular: bool, k: usize, mut visit: impl FnMut(usize, u64) -> bool) {
    let n = template.len();
    if k == 0 || k > 32 || k > n {
        return;
    }
    let mask = if k == 32 { u64::MAX } else { (1u64 << (2 * k)) - 1 };
    let total = if circular { n + k - 1 } else { n };
    let (mut cur, mut valid) = (0u64, 0usize);
    for i in 0..total {
        match template.get(i % n).copied().and_then(code) {
            Some(c) => {
                cur = ((cur << 2) | c) & mask;
                valid += 1;
            }
            None => valid = 0,
        }
        if valid >= k && !visit(i + 1 - k, cur) {
            return;
        }
    }
}

/// How many times each seed binds `template` (both strands, across the origin on a circle), in
/// one pass. Every seed must be `k` long and only A/C/G/T; any other seed counts as 0. A seed that
/// is its own reverse complement counts each site twice, once per strand, as
/// [`find_bindings`] does.
pub(crate) fn count_sites(template: &[u8], circular: bool, k: usize, seeds: &[&[u8]]) -> Vec<usize> {
    let codes: Vec<Option<(u64, u64)>> = seeds.iter().map(|s| if s.len() == k { seed_codes(s) } else { None }).collect();
    let mut counts: HashMap<u64, usize> = HashMap::new();
    // A 16-bit prefilter on the low bits keeps most k-mers away from the map.
    let mut filter = vec![false; 1 << 16];
    for &(fw, rc) in codes.iter().flatten() {
        for c in [fw, rc] {
            counts.insert(c, 0);
            if let Some(f) = filter.get_mut((c & 0xFFFF) as usize) {
                *f = true;
            }
        }
    }
    for_each_kmer(template, circular, k, |_, c| {
        if filter.get((c & 0xFFFF) as usize).copied().unwrap_or(false)
            && let Some(n) = counts.get_mut(&c)
        {
            *n += 1;
        }
        true
    });
    let get = |c: u64| counts.get(&c).copied().unwrap_or(0);
    codes.iter().map(|c| c.map_or(0, |(fw, rc)| get(fw) + get(rc))).collect()
}

/// Every place `primer` binds `template`, sorted by `anneal_start` then strand (forward first).
///
/// `min3` is clamped to [`MIN3_RANGE`], then to the primer's length. Case never matters. A letter
/// other than A/C/G/T inside the 3′ `min3` bases is an error ([`BioError::BadOligoLetter`]); one
/// further 5′ just ends the annealing part, so it and everything 5′ of it is tail. An empty primer
/// is an error, and so is more than [`MAX_BINDINGS`] sites.
pub fn find_bindings(primer: &[u8], template: &[u8], topology: Topology, min3: usize) -> Result<Vec<Binding>, BioError> {
    if primer.is_empty() {
        return Err(BioError::EmptyPrimer);
    }
    let len = primer.len();
    let k = min3.clamp(MIN3_RANGE.0, MIN3_RANGE.1).min(len);
    let seed_from = len - k;
    for (pos, &b) in primer.iter().enumerate().skip(seed_from) {
        if code(b).is_none() {
            return Err(BioError::BadOligoLetter { ch: char::from(b), pos });
        }
    }
    let seed = primer.get(seed_from..).unwrap_or_default();
    let Some((fw, rc)) = seed_codes(seed) else {
        return Ok(Vec::new()); // not reached: every seed letter was checked above
    };
    let circular = topology == Topology::Circular;
    let mut sites: Vec<(usize, Strand)> = Vec::new();
    for_each_kmer(template, circular, k, |s, c| {
        if c == fw {
            sites.push((s, Strand::Forward));
        }
        if c == rc {
            sites.push((s, Strand::Reverse));
        }
        sites.len() <= MAX_BINDINGS
    });
    if sites.len() > MAX_BINDINGS {
        return Err(BioError::TooManyBindings { max: MAX_BINDINGS });
    }

    let n = template.len();
    let base = |i: usize| template.get(i).copied().and_then(code);
    let mut out = Vec::with_capacity(sites.len());
    for (s, strand) in sites {
        // Extend toward the primer's 5′ end: on `+` that is leftward on the top strand from `s`,
        // on `−` rightward from `s + k`, comparing the complement. Never longer than the template.
        let mut ext = 0;
        while ext < seed_from && k + ext < n {
            let Some(p) = primer.get(seed_from - 1 - ext).copied().and_then(code) else { break };
            let t = match strand {
                Strand::Forward if circular => base((s + n - 1 - ext) % n),
                Strand::Forward if s > ext => base(s - 1 - ext),
                Strand::Forward => None,
                _ if circular => base((s + k + ext) % n).map(|c| 3 - c),
                _ => base(s + k + ext).map(|c| 3 - c),
            };
            if t != Some(p) {
                break;
            }
            ext += 1;
        }
        let anneal_len = k + ext;
        let start = if strand == Strand::Forward { (s + n - ext) % n } else { s };
        let tail = primer.get(..seed_from - ext).unwrap_or_default().to_vec();
        out.push(Binding { strand, anneal_start: start, anneal_end: wrap_end(n, start, anneal_len), anneal_len, tail });
    }
    out.sort_by_key(|b| (b.anneal_start, b.strand == Strand::Reverse));
    Ok(out)
}
