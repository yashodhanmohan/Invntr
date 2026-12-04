//! DNA and protein search. Case never matters; circular sequences are searched across the origin.

use crate::BioError;
use crate::iupac::{A, ANY, C, G, T, mask, revcomp};
use crate::orf::{reverse_start, wrap_end};
use crate::translate::translate;
use bench_core::{Strand, Topology};

/// The longest search text accepted, in letters
pub const MAX_QUERY_LEN: usize = 10_000;

/// The most hits a search returns; more is an error (`BioError::TooManyHits`)
pub const MAX_HITS: usize = 100_000;

/// A match, on the top strand. `start > end` when it runs across the origin of a circular
/// sequence. `strand` is the strand the query reads on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Hit {
    pub start: usize,
    pub end: usize,
    pub strand: Strand,
}

fn check_len(len: usize) -> Result<(), BioError> {
    if len == 0 {
        Err(BioError::EmptyQuery)
    } else if len > MAX_QUERY_LEN {
        Err(BioError::QueryTooLong { len, max: MAX_QUERY_LEN })
    } else {
        Ok(())
    }
}

/// The complement of a base set
pub(crate) fn complement_mask(m: u8) -> u8 {
    let mut out = 0;
    if m & A != 0 {
        out |= T;
    }
    if m & T != 0 {
        out |= A;
    }
    if m & C != 0 {
        out |= G;
    }
    if m & G != 0 {
        out |= C;
    }
    out
}

/// Does the sequence base (as a set) satisfy the query position? A sequence base that is not
/// exactly one of A, C, G, T (`N`, `R`, ...) satisfies only a query `N`.
pub(crate) fn base_matches(seq: u8, query: u8) -> bool {
    if seq.count_ones() == 1 { seq & query != 0 } else { seq != 0 && query == ANY }
}

/// Start positions where `query` matches `seq`, ascending; at most `MAX_HITS + 1` of them
fn scan(seq: &[u8], query: &[u8], circular: bool) -> Vec<usize> {
    let (n, q) = (seq.len(), query.len());
    if q == 0 || q > n {
        return Vec::new();
    }
    let starts = if circular { n } else { n - q + 1 };
    (0..starts).filter(|&s| query.iter().enumerate().all(|(j, &qm)| seq.get((s + j) % n).is_some_and(|&sm| base_matches(sm, qm)))).take(MAX_HITS + 1).collect()
}

/// Find a DNA sequence written with IUPAC codes (`GRATTC`) on both strands. A palindromic site
/// is reported once, on the forward strand. A sequence base that is `N` or another ambiguity code
/// matches a query position only if that position is `N`. On a circular sequence a hit may run
/// across the origin (`start > end`). Hits are sorted by start. More than
/// [`MAX_HITS`] hits is an error, and so is an empty query, a letter that is not an IUPAC code, or
/// a query over [`MAX_QUERY_LEN`].
pub fn find_dna(seq: &[u8], topology: Topology, query: &str) -> Result<Vec<Hit>, BioError> {
    check_len(query.len())?;
    let mut fwd = Vec::with_capacity(query.len());
    for (pos, ch) in query.chars().enumerate() {
        let m = if ch.is_ascii() { mask(ch as u8) } else { 0 };
        if m == 0 {
            return Err(BioError::BadQueryLetter { ch, pos });
        }
        fwd.push(m);
    }
    let rev: Vec<u8> = fwd.iter().rev().map(|&m| complement_mask(m)).collect();
    let (n, q) = (seq.len(), fwd.len());
    let circular = topology == Topology::Circular;
    let masks: Vec<u8> = seq.iter().map(|&b| mask(b)).collect();
    let forward = scan(&masks, &fwd, circular);
    let reverse = scan(&masks, &rev, circular);
    if forward.len() > MAX_HITS || reverse.len() > MAX_HITS {
        return Err(BioError::TooManyHits { max: MAX_HITS });
    }
    // Both lists ascend and every hit is `q` long, so a hit is on both strands (a palindromic
    // site) exactly when the same start is in both lists; it is reported once, as forward.
    let mut hits = Vec::with_capacity(forward.len().saturating_add(reverse.len()));
    let (mut i, mut j) = (0, 0);
    loop {
        let (f, r) = (forward.get(i).copied(), reverse.get(j).copied());
        let (start, strand) = match (f, r) {
            (Some(f), Some(r)) if f == r => {
                j += 1;
                (f, Strand::Forward)
            }
            (Some(f), Some(r)) if f < r => (f, Strand::Forward),
            (Some(f), None) => (f, Strand::Forward),
            (_, Some(r)) => {
                j += 1;
                hits.push(Hit { start: r, end: wrap_end(n, r, q), strand: Strand::Reverse });
                continue;
            }
            (None, None) => break,
        };
        i += 1;
        hits.push(Hit { start, end: wrap_end(n, start, q), strand });
    }
    if hits.len() > MAX_HITS {
        return Err(BioError::TooManyHits { max: MAX_HITS });
    }
    Ok(hits)
}

/// Find a peptide in all six reading frames (a `*` in the query is a stop, an `X` matches any
/// residue). Frames are not tied to the origin of a circular sequence, and a hit may run across it
/// (`start > end`). More than [`MAX_HITS`] hits is an error. `strand` says which strand encodes the peptide; `start` and `end` are always
/// top-strand coordinates. `table` is an NCBI genetic code number; one that is not is an error.
pub fn find_protein(seq: &[u8], topology: Topology, query: &str, table: u8) -> Result<Vec<Hit>, BioError> {
    let code = crate::genetic_code(u32::from(table))?;
    check_len(query.len())?;
    let mut q = Vec::with_capacity(query.len());
    for (pos, ch) in query.chars().enumerate() {
        let up = ch.to_ascii_uppercase();
        if !(up.is_ascii_uppercase() && "ACDEFGHIKLMNPQRSTVWYX".contains(up) || up == '*') {
            return Err(BioError::BadQueryLetter { ch, pos });
        }
        q.push(up as u8);
    }
    let (n, len) = (seq.len(), q.len());
    let nt = len * 3;
    let circular = topology == Topology::Circular;
    if nt > n {
        return Ok(Vec::new());
    }
    let fwd = seq.to_vec();
    let rev = revcomp(seq);
    let mut hits = Vec::new();
    for (strand, s) in [(Strand::Forward, &fwd), (Strand::Reverse, &rev)] {
        // On a circle, read on past the end far enough for a hit that starts on the last base.
        let mut ext = s.clone();
        if circular {
            ext.extend_from_slice(s.get(..nt - 1).unwrap_or(&[]));
        }
        for frame in 0..3 {
            let protein = translate(ext.get(frame..).unwrap_or(&[]), code);
            for (j, window) in protein.windows(len).enumerate() {
                let p = frame + 3 * j;
                if p >= n || !window.iter().zip(&q).all(|(&a, &b)| a == b || b == b'X') {
                    continue;
                }
                let start = if strand == Strand::Forward { p } else { reverse_start(n, p, nt) };
                hits.push(Hit { start, end: wrap_end(n, start, nt), strand });
                if hits.len() > MAX_HITS {
                    return Err(BioError::TooManyHits { max: MAX_HITS });
                }
            }
        }
    }
    hits.sort_by_key(|h| (h.start, h.strand == Strand::Reverse));
    Ok(hits)
}
