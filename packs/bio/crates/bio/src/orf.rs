//! Open reading frames, by the rule in `tests/oracle/README.md`.

use crate::iupac::revcomp;
use bench_core::{Strand, Topology};
use std::collections::BTreeMap;

/// An open reading frame: ATG to the first stop in frame, stop included in `end`.
/// On a circular sequence it may run across the origin, then `start > end`; one that ends on the
/// last base has `end == len`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Orf {
    pub start: usize,
    pub end: usize,
    pub strand: Strand,
    /// Amino acids, the stop not counted
    pub aa_len: usize,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Other,
    Start,
    Stop,
}

fn kind_at(s: &[u8], p: usize) -> Kind {
    let n = s.len();
    let at = |i: usize| s.get(i % n).copied();
    match (at(p), at(p.wrapping_add(1)), at(p.wrapping_add(2))) {
        (Some(b'A'), Some(b'T'), Some(b'G')) => Kind::Start,
        (Some(b'T'), Some(b'A'), Some(b'A' | b'G')) | (Some(b'T'), Some(b'G'), Some(b'A')) => Kind::Stop,
        _ => Kind::Other,
    }
}

/// ORFs on one strand (`s` upper case) as `(start, length in bases with the stop)` in the
/// strand's own coordinates. For each stop only the longest ORF is kept.
fn strand_orfs(s: &[u8], circular: bool, min_aa: usize) -> Vec<(usize, usize)> {
    let n = s.len();
    // Each reading frame is `(first codon start, codon count)`; codon `k` starts at `first + 3k`
    // (modulo n on a circle). On a line these are the three frames. On a circle the frame is not
    // tied to the origin, so a frame is a cycle of positions p, p+3, ... modulo n: three cycles
    // when 3 divides n, else one.
    let frames: Vec<(usize, usize)> = if circular {
        let cycles = if n.is_multiple_of(3) { 3 } else { 1 };
        (0..cycles).map(|c| (c, n / cycles)).collect()
    } else {
        (0..3).map(|f| (f, (n - f) / 3)).collect()
    };
    let pos_of = |first: usize, k: usize| first.saturating_add(k.saturating_mul(3)) % n;
    let cap = n / 3; // codons, stop included: the ORF may not be longer than the sequence
    let mut out = Vec::new();
    for &(first, len) in &frames {
        if len == 0 {
            continue;
        }
        let kinds: Vec<Kind> = (0..len).map(|k| kind_at(s, pos_of(first, k))).collect();
        // longest[stop codon start] = (aa_len, ATG codon start)
        let mut longest: BTreeMap<usize, (usize, usize)> = BTreeMap::new();
        let mut next_stop: Option<(usize, usize)> = None; // (step, codon start)
        let passes = if circular { 2 * len } else { len };
        for t in (0..passes).rev() {
            let idx = t % len;
            match kinds.get(idx) {
                Some(Kind::Stop) => next_stop = Some((t, pos_of(first, idx))),
                Some(Kind::Start) if t < len => {
                    let Some((stop_t, stop)) = next_stop else { continue };
                    let start = pos_of(first, idx);
                    let aa = stop_t - t; // codons after the ATG up to the stop
                    if aa >= min_aa && aa < cap {
                        let best = longest.entry(stop).or_insert((aa, start));
                        if aa > best.0 {
                            *best = (aa, start);
                        }
                    }
                }
                _ => {}
            }
        }
        out.extend(longest.values().map(|&(aa, start)| (start, 3 * (aa + 1))));
    }
    out
}

/// Every open reading frame of at least `min_aa` amino acids on both strands, sorted by
/// `(start, strand)` with the reverse strand first on a tie.
///
/// An ORF starts at `ATG` (the only start used), runs to the first in-frame stop (`TAA`, `TAG`,
/// `TGA`; a stop is required) and for each stop only the longest ORF is reported, from the most
/// upstream `ATG` with no stop in between. Upper and lower case are the same, and a base that is
/// not A, C, G or T belongs to no codon. On a circular sequence the frame is not tied to the
/// origin, an ORF may run across it, and none may be longer than the sequence itself.
/// Tables 1 and 11 use the same start and stops; any other `table` is read as table 1.
pub fn find_orfs(seq: &[u8], topology: Topology, min_aa: usize, table: u8) -> Vec<Orf> {
    let _ = table;
    let n = seq.len();
    if n < 3 {
        return Vec::new();
    }
    let circular = topology == Topology::Circular;
    let fwd: Vec<u8> = seq.iter().map(u8::to_ascii_uppercase).collect();
    let rev = revcomp(&fwd);
    let mut out = Vec::new();
    for (strand, s) in [(Strand::Forward, &fwd), (Strand::Reverse, &rev)] {
        for (start_s, length) in strand_orfs(s, circular, min_aa) {
            let start = match strand {
                Strand::Forward => start_s,
                Strand::Reverse => reverse_start(n, start_s, length),
            };
            out.push(Orf { start, end: wrap_end(n, start, length), strand, aa_len: length / 3 - 1 });
        }
    }
    out.sort_by_key(|o| (o.start, o.strand == Strand::Forward));
    out
}

/// Top-strand start of a stretch found at `[start_s, start_s + length)` on the reverse complement
pub(crate) fn reverse_start(n: usize, start_s: usize, length: usize) -> usize {
    let end_s = start_s.saturating_add(length) % n;
    (n - end_s) % n
}

/// End of a stretch of `length` bases from `start`: wrapped past the origin, but `n` (not 0) when
/// it ends exactly on the last base.
pub(crate) fn wrap_end(n: usize, start: usize, length: usize) -> usize {
    let end = start.saturating_add(length);
    if end > n { end - n } else { end }
}
