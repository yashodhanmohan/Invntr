//! Fitting alignment of a Sanger read into a reference (design §3.3): seeds find where to look,
//! then an exact, unbanded dynamic programme aligns the read over a reference window there.
//!
//! The read (already trimmed, already the strand to test) is aligned end to end; the reference may
//! run past both ends of the read at no cost. Full dynamic programming of a 1000-base read against
//! a 4.6 Mb genome is 4.6 billion cells, so the read is placed in three steps:
//!
//! 1. **Seeds.** Exact k-mers of the read (default k 12) found in the reference by one rolling
//!    pass over it. A read k-mer that occurs more than [`MAX_OCCURRENCES`] times in the reference
//!    is a repeat, not an anchor, and is dropped.
//! 2. **Chains.** Seeds on one diagonal merge into anchors; anchors chain colinearly across
//!    diagonals (an indel moves the diagonal). A chain only says *where* to look: its reference
//!    region `[cs, ce)` runs from its first anchor's first base to its last anchor's end.
//! 3. **Windows.** A full fitting DP, every cell computed, over the reference window
//!    `[cs − 2l, ce + 2l]` (l = read length). Chains whose windows overlap share one window.
//!
//! **Why the window is enough** (the whole correctness argument). A placement is reported only
//! with score S > 0. A pair scores at most `m` (+1), and a gap of g bases costs
//! `−open + (g − 1) × −extend`, at least `g × min(−open, −extend)`, which is at least `g × m`
//! (g + 1 at the frozen scores; other scores are refused as `BadAlignScores`). So an alignment
//! pairing a read bases and deleting D reference bases scores at most `a × m − D × m`; to score
//! above 0 it needs D < a ≤ l, so it spans `a + D < 2l` reference bases. If it overlaps
//! `[cs, ce)` it therefore lies wholly inside `[cs − 2l, ce + 2l]`, and the DP over that window
//! sees it. There is no band, so nothing is clipped and there is no band error.
//!
//! **What this promises:** each reported placement is the optimum among all alignments that
//! overlap its chain's reference region (provably, by the argument above).
//! **What it does not promise:** a better alignment at a *disjoint* locus that holds no exact
//! k-mer of the read at all (periodic errors, identity below about 92 % at k = 12). That is the
//! sensitivity of the seeds, a limit of k, not a fault of the alignment.
//!
//! **Repeats.** A window's optimum is its first placement. Each chain in the same window whose
//! pin (the middle base pair of its longest anchor) that placement does not pass through is
//! aligned again in its own window, pinned: only alignments that pair that read base with that
//! reference base count. So a second copy close by, or another offset of the read in a tandem
//! array, is found even when it overlaps the first. Two placements are the same locus only when
//! they pair some read base with the same reference base (a re-expression of one alignment);
//! overlap alone does not merge them. A secondary placement scoring under
//! `100 − SECONDARY_MARGIN_PERCENT` % of the best is dropped (ruling S4-R14).
//!
//! **Memory.** The forward pass keeps one row of scores (linear space). Traceback then reruns the
//! DP over only the reference the best alignment can span (`2a − S/m + 1` bases back from its
//! end, by the same argument) with one byte per cell: at most about
//! `(MAX_READ_LEN + 1) × (2 × MAX_READ_LEN + 2)` bytes, 32 MB, at the length cap; about 1 MB for a
//! clean 1000-base read.
//!
//! **Scores are frozen** (and Biopython's `PairwiseAligner` oracle uses the same): match +1,
//! mismatch −1, gap open −2 for the first gap position, gap extend −1 for each further one, so a
//! gap of g bases costs `open + (g − 1) × extend`. A read base that is `N` or another IUPAC
//! ambiguity scores 0 against anything and is never a [`Diff`]; so does a reference `N`/IUPAC
//! base (an assembly gap is unknown sequence, not a difference).
//!
//! **Circular references** are padded on both sides by a copy of the other end (the doubling
//! `search` and `sites` use, here on both sides because a window reaches left as well as right),
//! so a read over the origin is one placement; every position is reported modulo the length, and a
//! deletion across the origin has `start > end` (the `Hit` convention). **Overhang** exists only on
//! a linear reference: read bases before its first or after its last base are free and are
//! counted in `overhang_start`/`overhang_end`, not as insertions.
//!
//! **Indels are left-normalised**: a gap in a homopolymer run is co-optimal at every position in
//! the run, so it is reported at the leftmost one.

use crate::BioError;
use bench_core::{Strand, Topology};
use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};

/// The longest read aligned, in bases (a Sanger read is about 1000). It bounds every window and
/// the traceback memory; a longer read is refused as `ReadTooLong`.
pub const MAX_READ_LEN: usize = 4_000;

/// A read k-mer seen more often than this in the reference is a repeat and seeds nothing
pub const MAX_OCCURRENCES: usize = 64;

/// The most seed hits gathered for one read; past this, further hits are not collected
const MAX_SEEDS: usize = 1_000_000;

/// The most chains (candidate placements) aligned for one read; past it the answer says it was cut
pub const MAX_CHAINS: usize = 64;

/// How many earlier anchors one anchor looks back at when chaining
const LOOKBACK: usize = 256;

/// The largest magnitude any score may have; it keeps every DP sum far from overflow
const MAX_SCORE: i32 = 1_000;

/// The score floor's minimum aligned length: a placement must align at least this many read
/// bases (or half the read, if that is fewer), so a lone seed at a reference end does not count
pub const MIN_ALIGNED: usize = 50;

/// A secondary placement scoring within this many percent of the best is reported (the read may
/// sit in a repeat); a weaker one is dropped, so a diverged paralog elsewhere in a genome does not
/// turn a clean placement into a repeat (ruling S4-R14)
pub const SECONDARY_MARGIN_PERCENT: i32 = 5;

/// A DP cell that cannot be reached
const NEG: i32 = i32::MIN / 4;

/// The frozen scoring scheme. `open` is the score of a gap's first position, `extend` of each
/// further one (Biopython's convention).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Scores {
    pub m: i32,
    pub mm: i32,
    pub open: i32,
    pub extend: i32,
}

impl Default for Scores {
    /// Match +1, mismatch −1, gap open −2, gap extend −1: written down in design §3.3 and used by
    /// the oracle (`tests/oracle/dump_align.py`)
    fn default() -> Self {
        Scores { m: 1, mm: -1, open: -2, extend: -1 }
    }
}

/// Alignment settings. `k` is the seed length (clamped to 1..=32).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AlignParams {
    pub k: usize,
    pub scores: Scores,
}

impl Default for AlignParams {
    fn default() -> Self {
        AlignParams { k: 12, scores: Scores::default() }
    }
}

/// One difference between the read and the reference, in 0-based reference coordinates. Bases
/// are upper-case; `qual` is the read's quality at that base, as passed in (for a reverse read the
/// caller mirrors the quality before the call).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Diff {
    /// The read has `read_base` where the reference has `ref_base` (reference base `at`)
    Sub { at: usize, ref_base: u8, read_base: u8, qual: u8 },
    /// The read has extra `bases` in the reference gap before base `at`; `qual` is the lowest
    /// quality among them
    Ins { at: usize, bases: Vec<u8>, qual: u8 },
    /// The read lacks reference bases `[start, end)`; `start > end` when the range runs across
    /// the origin of a circular reference
    Del { start: usize, end: usize },
}

/// One place the read fits. `ref_start..ref_end` is the reference the aligned read covers
/// (`ref_start > ref_end` across the origin of a circular reference, `ref_end == len` at its last
/// base); `overhang_start`/`overhang_end` count read bases that run past a linear reference's
/// ends. `score` is the alignment's score under the frozen scheme.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Placement {
    pub strand: Strand,
    pub ref_start: usize,
    pub ref_end: usize,
    pub overhang_start: usize,
    pub overhang_end: usize,
    pub score: i32,
    pub diffs: Vec<Diff>,
}

fn code(b: u8) -> Option<u64> {
    match b.to_ascii_uppercase() {
        b'A' => Some(0),
        b'C' => Some(1),
        b'G' => Some(2),
        b'T' => Some(3),
        _ => None,
    }
}

fn is_base(b: u8) -> bool {
    code(b).is_some()
}

/// Read bases paired with a reference base and scored (match or mismatch) in `placement`: the
/// pairs of the alignment, rebuilt from `ref_start`, the overhangs and the diff list alone, less
/// pairs where either base is `N`/IUPAC (they score 0). This is the `aligned_len` [`score_of`]
/// needs. `reference` is the one aligned to (positions wrap modulo its length).
pub fn aligned_len(read: &[u8], reference: &[u8], placement: &Placement) -> usize {
    let n = reference.len();
    if n == 0 {
        return 0;
    }
    let end = read.len().saturating_sub(placement.overhang_end);
    let (mut i, mut j) = (placement.overhang_start, placement.ref_start);
    let mut count = 0usize;
    let mut pair_to = |i: &mut usize, j: &mut usize, stop: Option<usize>| {
        // pair read i with reference j until j reaches `stop` (mod n) or the read runs out
        let mut steps = 0usize;
        while *i < end && stop.is_none_or(|s| *j % n != s) && steps <= n {
            if read.get(*i).is_some_and(|&b| is_base(b)) && reference.get(*j % n).is_some_and(|&b| is_base(b)) {
                count += 1;
            }
            *i += 1;
            *j += 1;
            steps += 1;
        }
    };
    for d in &placement.diffs {
        match d {
            Diff::Sub { at, .. } => {
                pair_to(&mut i, &mut j, Some(*at));
                pair_to(&mut i, &mut j, Some((*at + 1) % n));
            }
            Diff::Ins { at, bases, .. } => {
                pair_to(&mut i, &mut j, Some(*at % n));
                i += bases.len();
            }
            Diff::Del { start, end: e } => {
                pair_to(&mut i, &mut j, Some(*start));
                j += if start <= e { e - start } else { n - start + e };
            }
        }
    }
    pair_to(&mut i, &mut j, None);
    count
}

/// Re-score a diff list: `aligned_len` scored read/reference pairs (see [`aligned_len`]), of
/// which each `Sub` is a mismatch and the rest match, plus each `Ins`/`Del` as one gap.
/// `ref_len` is the reference length, needed only for a `Del` across the origin (`start > end`).
/// This is the oracle's hard invariant: it must equal `Placement::score`.
pub fn score_of(diffs: &[Diff], aligned_len: usize, ref_len: usize, p: &Scores) -> i32 {
    let gap = |g: usize| -> i64 { if g == 0 { 0 } else { i64::from(p.open) + (g as i64 - 1).saturating_mul(i64::from(p.extend)) } };
    let subs = diffs.iter().filter(|d| matches!(d, Diff::Sub { .. })).count();
    let matches = aligned_len.saturating_sub(subs);
    let mut total = (matches as i64).saturating_mul(i64::from(p.m)).saturating_add((subs as i64).saturating_mul(i64::from(p.mm)));
    for d in diffs {
        let g = match d {
            Diff::Sub { .. } => 0,
            Diff::Ins { bases, .. } => bases.len(),
            Diff::Del { start, end } if start <= end => end - start,
            Diff::Del { start, end } => ref_len.saturating_sub(*start).saturating_add(*end),
        };
        total = total.saturating_add(gap(g));
    }
    total.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32
}

/// A cheap hash for 2-bit-packed k-mers (the default SipHash would dominate a genome scan)
#[derive(Default)]
struct KmerHasher(u64);

impl Hasher for KmerHasher {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.write_u64(u64::from(b));
        }
    }
    fn write_u64(&mut self, x: u64) {
        let h = (self.0 ^ x).wrapping_mul(0x9E37_79B9_7F4A_7C15);
        self.0 = h ^ (h >> 31);
    }
}

type KmerMap = HashMap<u64, usize, BuildHasherDefault<KmerHasher>>;

/// Rolling 2-bit k-mers: calls `f(end_exclusive, kmer)` for every k-mer of `seq` of A/C/G/T only
fn each_kmer(seq: &[u8], k: usize, mut f: impl FnMut(usize, u64)) {
    let mask = if k >= 32 { u64::MAX } else { (1u64 << (2 * k)) - 1 };
    let (mut word, mut valid) = (0u64, 0usize);
    for (i, &b) in seq.iter().enumerate() {
        match code(b) {
            Some(c) => {
                word = ((word << 2) | c) & mask;
                valid = valid.saturating_add(1);
                if valid >= k {
                    f(i + 1, word);
                }
            }
            None => valid = 0,
        }
    }
}

/// A run of seeds on one diagonal: read `q..q+len` matches reference `r..r+len`
#[derive(Debug, Clone, Copy)]
struct Anchor {
    q: i64,
    r: i64,
    len: i64,
}

impl Anchor {
    fn diag(&self) -> i64 {
        self.r - self.q
    }
}

/// The seeds of one read: anchors, and what the caps left out
struct Seeds {
    anchors: Vec<Anchor>,
    /// For each read position, whether the k-mer starting there was dropped for being too frequent
    dropped: Vec<bool>,
    /// Whether [`MAX_SEEDS`] stopped the collection
    cut: bool,
}

/// Seed hits of the read in `ext`, merged into anchors. A read k-mer is dropped when it occurs
/// more than [`MAX_OCCURRENCES`] times in the reference itself: on a circle only occurrences that
/// start in the canonical copy `[pad, pad + n)` count, so the padding does not inflate the count.
fn anchors(read: &[u8], frame: &Frame, k: usize) -> Seeds {
    let ext: &[u8] = &frame.ext;
    let canonical = |x: usize| !frame.circular || (frame.pad..frame.pad.saturating_add(frame.n)).contains(&x);
    let mut ids = KmerMap::default();
    let mut read_pos: Vec<Vec<usize>> = Vec::new();
    each_kmer(read, k, |end, w| {
        let id = *ids.entry(w).or_insert_with(|| {
            read_pos.push(Vec::new());
            read_pos.len() - 1
        });
        if let Some(v) = read_pos.get_mut(id) {
            v.push(end - k);
        }
    });
    let mut hits: Vec<Vec<usize>> = vec![Vec::new(); read_pos.len()];
    let mut count = vec![0usize; read_pos.len()];
    let mut over = vec![false; read_pos.len()];
    each_kmer(ext, k, |end, w| {
        if let Some(&id) = ids.get(&w)
            && let (Some(v), Some(c), Some(o)) = (hits.get_mut(id), count.get_mut(id), over.get_mut(id))
            && !*o
        {
            let start = end - k;
            if canonical(start) {
                *c = c.saturating_add(1);
            }
            if *c > MAX_OCCURRENCES {
                *o = true;
                *v = Vec::new();
            } else {
                v.push(start);
            }
        }
    });
    let mut dropped = vec![false; read.len()];
    for (id, _) in over.iter().enumerate().filter(|(_, o)| **o) {
        for &q in read_pos.get(id).map(Vec::as_slice).unwrap_or_default() {
            if let Some(x) = dropped.get_mut(q) {
                *x = true;
            }
        }
    }
    let mut seeds: Vec<(i64, i64)> = Vec::new(); // (diag, q)
    let mut cut = false;
    'all: for (id, refs) in hits.iter().enumerate() {
        let Some(qs) = read_pos.get(id) else { continue };
        for &r in refs {
            for &q in qs {
                if seeds.len() >= MAX_SEEDS {
                    cut = true;
                    break 'all;
                }
                seeds.push((r as i64 - q as i64, q as i64));
            }
        }
    }
    seeds.sort_unstable();
    let k = k as i64;
    let mut out: Vec<Anchor> = Vec::new();
    for (d, q) in seeds {
        if let Some(last) = out.last_mut()
            && last.diag() == d
            && q <= last.q + last.len - k + 1
        {
            last.len = last.len.max(q + k - last.q);
            continue;
        }
        out.push(Anchor { q, r: d + q, len: k });
    }
    Seeds { anchors: out, dropped, cut }
}

/// Colinear chaining over the anchors (sorted by `r`, then `q`): for each anchor, the best chain
/// score ending at it and its predecessor. A link may move the diagonal (an indel) by at most
/// `max_jump`, and a chain's diagonals may spread at most `max_jump` in all.
fn chain_scores(a: &[Anchor], max_jump: i64) -> (Vec<i64>, Vec<Option<usize>>) {
    let n = a.len();
    let mut f = vec![0i64; n];
    let mut prev: Vec<Option<usize>> = vec![None; n];
    let mut span = vec![(0i64, 0i64); n];
    for i in 0..n {
        let Some(ai) = a.get(i) else { continue };
        let di = ai.diag();
        let mut fi = ai.len;
        let mut pi = None;
        let mut si = (di, di);
        let mut looked = 0;
        for j in (0..i).rev() {
            let Some(aj) = a.get(j) else { continue };
            if ai.r - aj.r > max_jump.saturating_mul(2).saturating_add(ai.len) {
                break;
            }
            looked += 1;
            if looked > LOOKBACK {
                break;
            }
            let (end_q, end_r) = (aj.q + aj.len, aj.r + aj.len);
            if aj.q >= ai.q || aj.r >= ai.r || ai.q + ai.len <= end_q || ai.r + ai.len <= end_r {
                continue;
            }
            let dd = (di - aj.diag()).abs();
            let (lo, hi) = span.get(j).copied().unwrap_or((di, di));
            let (lo, hi) = (lo.min(di), hi.max(di));
            if dd > max_jump || hi - lo > max_jump {
                continue;
            }
            let added = ai.len.min(ai.q + ai.len - end_q);
            let cost = if dd == 0 { 0 } else { dd / 2 + 1 };
            let cand = f.get(j).copied().unwrap_or(0) + added - cost;
            if cand > fi {
                fi = cand;
                pi = Some(j);
                si = (lo, hi);
            }
        }
        if let (Some(x), Some(p), Some(s)) = (f.get_mut(i), prev.get_mut(i), span.get_mut(i)) {
            *x = fi;
            *p = pi;
            *s = si;
        }
    }
    (f, prev)
}

/// One alignment step
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Op {
    /// A read base against a reference base
    Pair,
    /// A read base against a gap (insertion in the read)
    Ins,
    /// A reference base against a gap (deletion from the read)
    Del,
}

/// The reference as aligned: linear, or a circle padded with `pad` bases of the other end on
/// each side. `x` in `ext` is reference base `(x − pad) mod n`.
struct Frame<'a> {
    ext: std::borrow::Cow<'a, [u8]>,
    n: usize,
    pad: usize,
    circular: bool,
}

impl Frame<'_> {
    fn pos(&self, x: usize) -> usize {
        if self.circular && self.n > 0 { (x + self.n - self.pad % self.n) % self.n } else { x }
    }
    fn end(&self, x: usize) -> usize {
        if self.circular { self.pos(x.saturating_sub(1)) + 1 } else { x }
    }
}

/// A window of the (padded) reference and which of its cells may start or end an alignment.
/// Columns are `ext` indices `lo..=hi`; column x means "reference bases before x consumed".
#[derive(Debug, Clone, Copy)]
struct Window {
    lo: usize,
    hi: usize,
    /// `Some((i, x))`: only alignments that pair read base `i − 1` with reference base `x − 1`
    /// (DP cell (i, x) in the pair state) count. Every other cell of row i is unreachable, read
    /// bases after row i cannot start as overhang, and no alignment ends before row i.
    pin: Option<(usize, usize)>,
    /// Column `lo` is a linear reference's physical start: read bases before it overhang free
    phys_start: bool,
    /// Column `hi` is a linear reference's physical end: read bases after it overhang free
    phys_end: bool,
}

/// The best end cell of a window: score, read row, `ext` column, state (0 pair, 1 ins, 2 del)
#[derive(Debug, Clone, Copy)]
struct End {
    score: i32,
    i: usize,
    x: usize,
    st: u8,
}

/// 0..=3 for A/C/G/T, 4 for `N` or another IUPAC code (scores 0 against anything)
fn code4(b: u8) -> u8 {
    code(b).map_or(4, |c| c as u8)
}

/// The scores of one read base against reference codes 0..=7 (only 0..=4 occur)
fn score_row(read_base: u8, s: &Scores) -> [i32; 8] {
    let q = code4(read_base);
    let mut row = [0i32; 8];
    for (c, v) in row.iter_mut().enumerate().take(4) {
        if q < 4 {
            *v = if usize::from(q) == c { s.m } else { s.mm };
        }
    }
    row
}

fn ok(v: i32) -> bool {
    v > NEG / 2
}

/// Forward pass of the fitting DP over a window, one row of scores at a time: the best end cell.
/// Ties keep the first end met (rows top to bottom, columns left to right; pair, ins, del).
fn forward(read: &[u8], ext: &[u8], w: &Window, s: &Scores) -> Option<End> {
    let l = read.len();
    let width = w.hi.checked_sub(w.lo)?;
    let rc: Vec<u8> = ext.get(w.lo..w.hi)?.iter().map(|&b| code4(b)).collect();
    let pin_row = w.pin.map_or(0, |p| p.0);
    let pin_col = match w.pin {
        Some((_, x)) if x > w.lo && x <= w.hi => Some(x - w.lo),
        Some(_) => return None,
        None => None,
    };
    let mut ph: Vec<i32> = vec![0; width + 1];
    let mut pm = ph.clone();
    let mut px = vec![NEG; width + 1];
    let (mut cm, mut cx, mut cy, mut ch) = (vec![NEG; width + 1], vec![NEG; width + 1], vec![NEG; width + 1], vec![NEG; width + 1]);
    let mut best: Option<End> = None;
    let mut consider = |v: i32, i: usize, x: usize, st: u8| {
        if ok(v) && best.is_none_or(|b| v > b.score) {
            best = Some(End { score: v, i, x, st });
        }
    };
    let (open, extend) = (s.open, s.extend);
    for i in 1..=l {
        let row = score_row(read.get(i - 1).copied().unwrap_or(b'N'), s);
        let m0 = if w.phys_start && (w.pin.is_none() || i < pin_row) { 0 } else { NEG };
        if let (Some(a), Some(b), Some(c), Some(d)) = (cm.first_mut(), cx.first_mut(), cy.first_mut(), ch.first_mut()) {
            (*a, *b, *c, *d) = (m0, NEG, NEG, m0);
        }
        let (mut ml, mut yl) = (m0, NEG);
        let cur = cm.iter_mut().zip(cx.iter_mut()).zip(cy.iter_mut()).zip(ch.iter_mut()).skip(1);
        let prev = ph.iter().zip(pm.iter().skip(1)).zip(px.iter().skip(1));
        for (((((m_out, x_out), y_out), h_out), ((&hd, &mu), &xu)), &r) in cur.zip(prev).zip(rc.iter()) {
            // r is a code4 value (0..=4) masked to 0..=7, and `row` has 8 entries: always in bounds
            let m = hd.saturating_add(row[usize::from(r & 7)]);
            let x = mu.saturating_add(open).max(xu.saturating_add(extend));
            let y = ml.saturating_add(open).max(yl.saturating_add(extend));
            (*m_out, *x_out, *y_out, *h_out) = (m, x, y, m.max(x).max(y));
            ml = m;
            yl = y;
        }
        if i == pin_row
            && let Some(pc) = pin_col
        {
            pin_only(&mut cm, &mut cx, &mut cy, pc);
            for (h, (&m, j)) in ch.iter_mut().zip(cm.iter().zip(0usize..)) {
                *h = if j == pc { m } else { NEG };
            }
        }
        if i < pin_row {
            // no alignment ends before the pinned row
        } else if i == l {
            for (j, ((&m, &x), &y)) in cm.iter().zip(cx.iter()).zip(cy.iter()).enumerate() {
                let at = w.lo + j;
                consider(m, i, at, 0);
                consider(x, i, at, 1);
                consider(y, i, at, 2);
            }
        } else if w.phys_end {
            let (m, x, y) = (cm.last().copied().unwrap_or(NEG), cx.last().copied().unwrap_or(NEG), cy.last().copied().unwrap_or(NEG));
            consider(m, i, w.hi, 0);
            consider(x, i, w.hi, 1);
            consider(y, i, w.hi, 2);
        }
        std::mem::swap(&mut pm, &mut cm);
        std::mem::swap(&mut px, &mut cx);
        std::mem::swap(&mut ph, &mut ch);
    }
    best
}

/// Make every cell of a row unreachable except the pair-state cell at column `pc`
fn pin_only(m: &mut [i32], x: &mut [i32], y: &mut [i32], pc: usize) {
    for (j, ((a, b), c)) in m.iter_mut().zip(x.iter_mut()).zip(y.iter_mut()).enumerate() {
        if j != pc {
            *a = NEG;
        }
        *b = NEG;
        *c = NEG;
    }
}

/// The DP result of one window, before diffs: `start`/`end` are (read row, `ext` column)
struct Path {
    score: i32,
    start: (usize, usize),
    end: (usize, usize),
    ops: Vec<Op>,
}

/// Rerun the DP over just the reference the best alignment can span, keeping one traceback byte
/// a cell, and trace the alignment that ends at `end`. An alignment pairing a ≤ `end.i` read
/// bases with score S deletes D ≤ a − S/m reference bases (module doc), so it starts no further
/// than `2 × end.i − S/m` columns before its end. Same start rules as the forward pass, so the
/// end cell's value is the forward pass's.
fn traceback(read: &[u8], ext: &[u8], w: &Window, end: End, s: &Scores) -> Result<Path, BioError> {
    traceback_inner(read, ext, w, end, s).ok_or(BioError::AlignTraceback)
}

fn traceback_inner(read: &[u8], ext: &[u8], w: &Window, end: End, s: &Scores) -> Option<Path> {
    let m = s.m.max(1);
    let ei = end.i;
    let reach = ei.saturating_mul(2).saturating_sub(usize::try_from(end.score / m).unwrap_or(0)).saturating_add(1);
    let lo = w.lo.max(end.x.saturating_sub(reach));
    let sub = Window { lo, hi: end.x, phys_start: w.phys_start && lo == w.lo, ..*w };
    let width = sub.hi.checked_sub(sub.lo)?;
    let cols = width + 1;
    let rc: Vec<u8> = ext.get(sub.lo..sub.hi)?.iter().map(|&b| code4(b)).collect();
    // traceback: bits 0-1 the M source (0 start, 1 M, 2 X, 3 Y), bit 2 X from X, bit 3 Y from Y
    let mut tb = vec![0u8; (ei + 1).checked_mul(cols)?];
    let pin_row = sub.pin.map_or(0, |p| p.0);
    let pin_col = match sub.pin {
        Some((_, x)) if x > sub.lo && x <= sub.hi => Some(x - sub.lo),
        Some(_) => return None,
        None => None,
    };
    let mut pm: Vec<i32> = vec![0; cols];
    let (mut px, mut py) = (vec![NEG; cols], vec![NEG; cols]);
    let (mut cm, mut cx, mut cy) = (vec![NEG; cols], vec![NEG; cols], vec![NEG; cols]);
    for i in 1..=ei {
        let row = score_row(read.get(i - 1).copied().unwrap_or(b'N'), s);
        let m0 = if sub.phys_start && (sub.pin.is_none() || i < pin_row) { 0 } else { NEG };
        if let (Some(a), Some(b), Some(c)) = (cm.first_mut(), cx.first_mut(), cy.first_mut()) {
            (*a, *b, *c) = (m0, NEG, NEG);
        }
        let trow = tb.get_mut(i * cols..(i + 1) * cols)?;
        for j in 1..cols {
            let (a, b, d) = (pm.get(j - 1).copied().unwrap_or(NEG), px.get(j - 1).copied().unwrap_or(NEG), py.get(j - 1).copied().unwrap_or(NEG));
            let (mut v, mut src) = (a, 1u8);
            if b > v {
                (v, src) = (b, 2);
            }
            if d > v {
                (v, src) = (d, 3);
            }
            let r = rc.get(j - 1).copied().unwrap_or(4);
            let mv = if ok(v) { v.saturating_add(row.get(usize::from(r)).copied().unwrap_or(0)) } else { NEG };
            let mut t = if ok(v) { src } else { 0 };
            let (mu, xu) = (pm.get(j).copied().unwrap_or(NEG), px.get(j).copied().unwrap_or(NEG));
            let (xo, xe) = (mu.saturating_add(s.open), xu.saturating_add(s.extend));
            let xv = if xe > xo {
                t |= 4;
                xe
            } else {
                xo
            };
            let (ml, yl) = (cm.get(j - 1).copied().unwrap_or(NEG), cy.get(j - 1).copied().unwrap_or(NEG));
            let (yo, ye) = (ml.saturating_add(s.open), yl.saturating_add(s.extend));
            let yv = if ye > yo {
                t |= 8;
                ye
            } else {
                yo
            };
            if let (Some(a), Some(b), Some(c), Some(tt)) = (cm.get_mut(j), cx.get_mut(j), cy.get_mut(j), trow.get_mut(j)) {
                (*a, *b, *c, *tt) = (mv, xv, yv, t);
            }
        }
        if i == pin_row
            && let Some(pc) = pin_col
        {
            pin_only(&mut cm, &mut cx, &mut cy, pc);
        }
        if i < ei {
            std::mem::swap(&mut pm, &mut cm);
            std::mem::swap(&mut px, &mut cx);
            std::mem::swap(&mut py, &mut cy);
        }
    }
    // the last row computed is row ei (in cm/cx/cy); with ei == 0 nothing aligned
    if ei == 0 {
        return None;
    }
    let got = match end.st {
        0 => cm.get(width),
        1 => cx.get(width),
        _ => cy.get(width),
    };
    if got.copied() != Some(end.score) {
        // cannot happen by the span argument; the caller turns this into an error, never a
        // silently missing placement
        return None;
    }
    let (mut i, mut j, mut st) = (ei, width, end.st);
    let mut ops = Vec::new();
    loop {
        let t = if i == 0 { 0 } else { *tb.get(i.checked_mul(cols)?.checked_add(j)?)? };
        match st {
            0 => {
                let src = t & 3;
                if i == 0 || src == 0 {
                    break;
                }
                ops.push(Op::Pair);
                i -= 1;
                j = j.checked_sub(1)?;
                st = src - 1;
            }
            1 => {
                ops.push(Op::Ins);
                i = i.checked_sub(1)?;
                st = if t & 4 != 0 { 1 } else { 0 };
            }
            _ => {
                ops.push(Op::Del);
                j = j.checked_sub(1)?;
                st = if t & 8 != 0 { 2 } else { 0 };
            }
        }
        if ops.len() > ei.saturating_add(cols) {
            return None;
        }
    }
    ops.reverse();
    Some(Path { score: end.score, start: (i, sub.lo + j), end: (ei, end.x), ops })
}

/// Shift every gap to its leftmost co-optimal position: a gap may move one step left past the
/// pair before it when the base that pair consumed equals the gap's last base (same score).
fn left_normalise(ops: &mut [Op], read: &[u8], ext: &[u8], start: (usize, usize)) {
    let same = |a: Option<&u8>, b: Option<&u8>| matches!((a, b), (Some(x), Some(y)) if x.eq_ignore_ascii_case(y));
    for _ in 0..=ops.len() {
        let mut changed = false;
        let (mut i, mut j) = start;
        let mut s = 0;
        while s < ops.len() {
            let op = ops.get(s).copied().unwrap_or(Op::Pair);
            if op == Op::Pair {
                i += 1;
                j += 1;
                s += 1;
                continue;
            }
            let mut e = s;
            while ops.get(e) == Some(&op) {
                e += 1;
            }
            let g = e - s;
            if s > 0 && ops.get(s - 1) == Some(&Op::Pair) {
                let movable = match op {
                    Op::Ins => same(read.get(i.wrapping_sub(1)), read.get(i + g - 1)),
                    _ => same(ext.get(j.wrapping_sub(1)), ext.get(j + g - 1)),
                };
                if movable {
                    if let Some(x) = ops.get_mut(s - 1) {
                        *x = op;
                    }
                    if let Some(x) = ops.get_mut(e - 1) {
                        *x = Op::Pair;
                    }
                    changed = true;
                    // positions after this run are unchanged; continue past it
                    match op {
                        Op::Ins => i += g,
                        _ => j += g,
                    }
                    s = e;
                    continue;
                }
            }
            match op {
                Op::Ins => i += g,
                _ => j += g,
            }
            s = e;
        }
        if !changed {
            break;
        }
    }
}

/// The diffs of a normalised path
fn diffs_of(ops: &[Op], read: &[u8], quality: &[u8], f: &Frame, start: (usize, usize)) -> Vec<Diff> {
    let (mut i, mut j) = start;
    let mut out = Vec::new();
    let mut s = 0;
    let q = |i: usize| quality.get(i).copied().unwrap_or(0);
    while s < ops.len() {
        let op = ops.get(s).copied().unwrap_or(Op::Pair);
        let mut e = s;
        while op != Op::Pair && ops.get(e) == Some(&op) {
            e += 1;
        }
        match op {
            Op::Pair => {
                let (rb, eb) = (read.get(i).copied().unwrap_or(b'N'), f.ext.get(j).copied().unwrap_or(b'N'));
                if is_base(rb) && is_base(eb) && !rb.eq_ignore_ascii_case(&eb) {
                    out.push(Diff::Sub { at: f.pos(j), ref_base: eb.to_ascii_uppercase(), read_base: rb.to_ascii_uppercase(), qual: q(i) });
                }
                i += 1;
                j += 1;
                s += 1;
            }
            Op::Ins => {
                let g = e - s;
                let bases: Vec<u8> = read.get(i..i + g).unwrap_or(&[]).iter().map(u8::to_ascii_uppercase).collect();
                let qual = (i..i + g).map(q).min().unwrap_or(0);
                out.push(Diff::Ins { at: f.pos(j), bases, qual });
                i += g;
                s = e;
            }
            Op::Del => {
                let g = e - s;
                out.push(Diff::Del { start: f.pos(j), end: f.end(j + g) });
                j += g;
                s = e;
            }
        }
    }
    out
}

/// The scores the window argument needs (module doc): a match is the best a pair can score and is
/// positive, and every gap base costs at least a match. The frozen scores pass.
fn check_scores(s: &Scores) -> Result<(), BioError> {
    let all = [s.m, s.mm, s.open, s.extend];
    if all.iter().any(|v| v.unsigned_abs() > MAX_SCORE.unsigned_abs()) {
        return Err(BioError::BadAlignScores(format!("every score must lie within ±{MAX_SCORE}")));
    }
    if s.m <= 0 || s.mm > s.m {
        return Err(BioError::BadAlignScores("a match must score above 0 and at least a mismatch".into()));
    }
    if s.open.saturating_neg().min(s.extend.saturating_neg()) < s.m {
        return Err(BioError::BadAlignScores("each gap base must cost at least what a match scores".into()));
    }
    Ok(())
}

/// A chain's reference region in `ext` (from its first anchor's start to its last anchor's end)
/// and its pin: the middle base pair of its longest anchor, read base `q` against `ext[r]`
#[derive(Debug, Clone, Copy)]
struct Region {
    cs: usize,
    ce: usize,
    q: usize,
    r: usize,
}

/// Does `[a, a + la)` overlap `[b, b + lb)`, on a line or (with `n`) on a circle of length n?
fn overlaps(a: usize, la: usize, b: usize, lb: usize, circle: Option<usize>) -> bool {
    match circle {
        Some(n) if n > 0 => (b + n - a % n) % n < la.max(1) || (a + n - b % n) % n < lb.max(1),
        _ => a < b.saturating_add(lb.max(1)) && b < a.saturating_add(la.max(1)),
    }
}

/// Every placement of `read` (already trimmed, already the strand to test) into `reference`
/// above the score floor, best first (then by reference start). Empty means no match on this
/// strand; more than one is a repeat. `strand` is reported, not acted on: the caller
/// reverse-complements the read and mirrors `quality` before testing the reverse strand.
///
/// Each placement is the optimum among all alignments overlapping its seed chain's reference
/// region (module doc). Two placements are distinct when they pair no read base with the same
/// reference base, even if they overlap (a read inside a tandem array fits at several offsets);
/// a secondary is reported only within [`SECONDARY_MARGIN_PERCENT`] of the best.
///
/// The score floor: a placement must score above 0, at least half the read bases it aligns
/// (overhang excluded; about 75 % identity), and align at least [`MIN_ALIGNED`] read bases or
/// half the read, whichever is fewer.
///
/// Errors: `ReadTooShort` for a read shorter than one seed (an empty trim included),
/// `ReadTooLong` past [`MAX_READ_LEN`], `BadAlignScores` for scores under which the window
/// argument does not hold, and `AlignTraceback` if a traceback ever fails to reproduce its own
/// score (unreachable by the window argument; loud rather than a silently missing placement).
pub fn align_one(read: &[u8], quality: &[u8], reference: &[u8], topology: Topology, strand: Strand, p: &AlignParams) -> Result<Vec<Placement>, BioError> {
    align_scored(read, quality, reference, topology, strand, p).map(|a| a.placements)
}

/// What [`align_scored`] found on one strand: the placements [`align_one`] returns, and the
/// best-scoring alignment that **failed the score floor** (rulings S4-R31, S4-R35, S4-R37).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Aligned {
    /// Every placement above the floor, best first (exactly [`align_one`]'s result)
    pub placements: Vec<Placement>,
    /// The highest-scoring candidate alignment that did not pass the floor, whether it scores
    /// above or below the placements; never one of them. `None` when every aligned candidate
    /// passed, or no seed chain had the minimum support to be aligned at all. The verdict uses it
    /// so the floor is a label, never a filter: a strand that misses the floor by a hair, or a
    /// lookalike that scores nearly as well as the best placement, is shown, not hidden.
    pub best_below_floor: Option<Placement>,
    /// Read bases inside a k-mer found more than [`MAX_OCCURRENCES`] times in the reference. Such
    /// a k-mer seeds nothing (a repeat, not an anchor), so a copy of the repeat that holds only
    /// those k-mers is never aligned (ruling S4-R50: this is said, never silent).
    pub masked: usize,
    /// When some k-mer was dropped: the highest score an alignment the seeds did not see could
    /// have. Every k-mer of the read that was not dropped and holds no `N` would seed it, so such
    /// an alignment breaks each of `D` disjoint such k-mers, less the one a chain under the
    /// minimum support can hold, and each break costs at least one edit: the bound is
    /// `l × m − (D − 1) × (the cheapest edit's cost)`. `None` when no k-mer was dropped.
    pub hidden_bound: Option<i32>,
    /// A cap cut the search: 64 chains were taken and a further candidate chain existed (counted
    /// before any judgement of whether it is a new place or how it would score, S4-R53), or seeds
    /// past the seed cap. The placements are then a lower bound, not the whole list.
    pub cut: bool,
}

impl Aligned {
    /// Nothing aligned, nothing cut (the answer for a strand not asked for)
    pub fn empty() -> Aligned {
        Aligned { placements: Vec::new(), best_below_floor: None, masked: 0, hidden_bound: None, cut: false }
    }
}

/// The read bases inside a dropped k-mer; `dropped` marks the read positions where one starts
fn masked_bases(dropped: &[bool], k: usize) -> usize {
    let mut covered_to = 0usize;
    let mut count = 0usize;
    for (q, _) in dropped.iter().enumerate().filter(|(_, d)| **d) {
        let end = q.saturating_add(k);
        count = count.saturating_add(end.saturating_sub(q.max(covered_to)));
        covered_to = covered_to.max(end);
    }
    count
}

/// [`Aligned::hidden_bound`]: `dropped` marks the read positions whose k-mer was dropped
fn hidden_bound(read: &[u8], dropped: &[bool], k: usize, s: &Scores) -> Option<i32> {
    if !dropped.contains(&true) {
        return None;
    }
    let l = read.len();
    // D: greedy, leftmost first, disjoint k-mers that hold no N and were not dropped
    let mut d = 0usize;
    let mut q = 0usize;
    while q.saturating_add(k) <= l {
        let window_ok = read.get(q..q + k).is_some_and(|w| w.iter().all(|&b| is_base(b)));
        if window_ok && dropped.get(q) != Some(&true) {
            d = d.saturating_add(1);
            q = q.saturating_add(k);
        } else {
            q = q.saturating_add(1);
        }
    }
    // a chain under the minimum support is not aligned; it holds at most this many disjoint k-mers
    let support = (2 * k).min(l / 2).max(1);
    let free = support.saturating_sub(1) / k.max(1);
    let edit = (s.m.saturating_sub(s.mm)).min(s.open.saturating_neg()).min(s.m.saturating_sub(s.open)).max(0);
    let breaks = i32::try_from(d.saturating_sub(free)).unwrap_or(i32::MAX);
    let top = i32::try_from(l).unwrap_or(i32::MAX).saturating_mul(s.m);
    Some(top.saturating_sub(breaks.saturating_mul(edit)))
}

/// [`align_one`], plus the best alignment under the floor. Same arguments, same errors.
pub fn align_scored(read: &[u8], quality: &[u8], reference: &[u8], topology: Topology, strand: Strand, p: &AlignParams) -> Result<Aligned, BioError> {
    let k = p.k.clamp(1, 32);
    let l = read.len();
    if l == 0 || l < k {
        return Err(BioError::ReadTooShort);
    }
    if l > MAX_READ_LEN {
        return Err(BioError::ReadTooLong { len: l, max: MAX_READ_LEN });
    }
    check_scores(&p.scores)?;
    let n = reference.len();
    if !reference.iter().any(|&b| is_base(b)) {
        return Err(BioError::NoReferenceBases);
    }
    let circular = topology == Topology::Circular;
    if circular && n < l {
        return Err(BioError::CircleShorterThanRead { len: n, read: l });
    }
    // A kept chain starts in [pad, pad + n) and its region is at most 2l long (its diagonals
    // spread at most l, its read positions at most l); its window reaches 2l further either side.
    // So pad ≥ 4l keeps every window inside the padded copy, and nothing is clipped.
    let pad = if circular { 4 * l + 2 } else { 0 };
    let ext: std::borrow::Cow<[u8]> = if circular {
        let off = n - pad % n;
        std::borrow::Cow::Owned((0..n + 2 * pad).filter_map(|x| reference.get((x + off) % n).copied()).collect())
    } else {
        std::borrow::Cow::Borrowed(reference)
    };
    let frame = Frame { ext, n, pad, circular };
    let (regions, dropped, cut) = chains(read, &frame, k);

    // windows: [cs − 2l, ce + 2l] per chain, merged where they overlap
    let elen = frame.ext.len();
    let reach = 2 * l;
    let window_of = |r: &Region| (r.cs.saturating_sub(reach), r.ce.saturating_add(reach).min(elen));
    let mut sorted = regions.clone();
    sorted.sort_by_key(|r| r.cs);
    let mut groups: Vec<((usize, usize), Vec<Region>)> = Vec::new();
    for r in sorted {
        let (lo, hi) = window_of(&r);
        match groups.last_mut() {
            Some(((_, ghi), members)) if lo <= *ghi => {
                *ghi = (*ghi).max(hi);
                members.push(r);
            }
            _ => groups.push(((lo, hi), vec![r])),
        }
    }

    let window =
        |lo: usize, hi: usize, pin: Option<(usize, usize)>| Window { lo, hi, pin, phys_start: !circular && lo == 0, phys_end: !circular && hi == elen };
    let mut cands: Vec<Cand> = Vec::new();
    for ((lo, hi), members) in &groups {
        // the window's optimum: every alignment overlapping any member chain lies inside it
        let Some(first) = place(read, quality, &frame, &window(*lo, *hi, None), strand, &p.scores)? else { continue };
        // a member chain whose pin the first placement does not pass through may be another
        // placement (a second copy close by, or another offset in a tandem array): align it in its
        // own window, pinned to its own anchor
        let mut found = vec![first];
        for r in members {
            let pinned_r = frame.pos(r.r);
            if found.iter().any(|c| c.pairs.get(r.q) == Some(&pinned_r)) {
                continue;
            }
            let (wlo, whi) = window_of(r);
            if let Some(c) = place(read, quality, &frame, &window(wlo, whi, Some((r.q + 1, r.r + 1))), strand, &p.scores)? {
                found.push(c);
            }
        }
        cands.extend(found);
    }
    let l = read.len();
    let best_below_floor = cands.iter().filter(|c| !passes_floor(&c.placement, l)).max_by_key(|c| c.placement.score).map(|c| c.placement.clone());
    let masked = masked_bases(&dropped, k);
    let hidden_bound = hidden_bound(read, &dropped, k, &p.scores);
    Ok(Aligned { placements: resolve(cands, read), best_below_floor, masked, hidden_bound, cut })
}

/// One aligned placement and, for each read base, the reference base it is paired with
/// (`usize::MAX` when it is not paired), modulo the length on a circle
struct Cand {
    placement: Placement,
    pairs: Vec<usize>,
}

impl Cand {
    /// The same placement: some read base is paired with the same reference base in both
    fn same_locus(&self, other: &Cand) -> bool {
        self.pairs.iter().zip(other.pairs.iter()).any(|(a, b)| *a != usize::MAX && a == b)
    }
}

/// Align over one window and turn the path into a placement
fn place(read: &[u8], quality: &[u8], frame: &Frame, w: &Window, strand: Strand, s: &Scores) -> Result<Option<Cand>, BioError> {
    let Some(end) = forward(read, &frame.ext, w, s) else { return Ok(None) };
    let mut path = traceback(read, &frame.ext, w, end, s)?;
    if !path.ops.contains(&Op::Pair) {
        return Ok(None);
    }
    left_normalise(&mut path.ops, read, &frame.ext, path.start);
    let l = read.len();
    let (i0, j0) = path.start;
    let (ie, je) = path.end;
    let mut pairs = vec![usize::MAX; l];
    let (mut i, mut j) = path.start;
    for op in &path.ops {
        match op {
            Op::Pair => {
                if let Some(x) = pairs.get_mut(i) {
                    *x = frame.pos(j);
                }
                i += 1;
                j += 1;
            }
            Op::Ins => i += 1,
            Op::Del => j += 1,
        }
    }
    let overhang_start = if frame.circular { 0 } else { i0 };
    let overhang_end = if frame.circular { 0 } else { l.saturating_sub(ie) };
    let diffs = diffs_of(&path.ops, read, quality, frame, path.start);
    let placement = Placement { strand, ref_start: frame.pos(j0), ref_end: frame.end(je), overhang_start, overhang_end, score: path.score, diffs };
    Ok(Some(Cand { placement, pairs }))
}

/// Seed chains, best first, as reference regions in `ext`. On a circle only a chain starting in
/// the canonical copy `[pad, pad + n)` is kept, so each placement is looked for once. Also
/// returns the read positions whose k-mer was dropped (too frequent), and whether a cap cut:
/// any further candidate chain once [`MAX_CHAINS`] are taken (S4-R53), or seeds past
/// [`MAX_SEEDS`].
fn chains(read: &[u8], frame: &Frame, k: usize) -> (Vec<Region>, Vec<bool>, bool) {
    let l = read.len();
    let n = frame.n;
    let Seeds { mut anchors, dropped, mut cut } = anchors(read, frame, k);
    anchors.sort_unstable_by_key(|a| (a.r, a.q));
    let mut live = vec![true; anchors.len()];
    let max_jump = (l as i64).max(1);
    let (f, prev) = chain_scores(&anchors, max_jump);
    let mut order: Vec<usize> = (0..anchors.len()).collect();
    order.sort_by_key(|&i| (std::cmp::Reverse(f.get(i).copied().unwrap_or(0)), i));
    let (lo_keep, hi_keep) = (frame.pad as i64, (frame.pad + n) as i64);
    let mut out: Vec<Region> = Vec::new();
    for &end in &order {
        if live.get(end) != Some(&true) {
            continue;
        }
        // the chain ending here, back to the first anchor already taken by a better chain
        let mut members = vec![end];
        let mut at = end;
        while let Some(&Some(p)) = prev.get(at) {
            if live.get(p) != Some(&true) || members.len() > anchors.len() {
                break;
            }
            members.push(p);
            at = p;
        }
        for &m in &members {
            if let Some(x) = live.get_mut(m) {
                *x = false;
            }
        }
        let ms: Vec<Anchor> = members.iter().rev().filter_map(|&m| anchors.get(m).copied()).collect();
        let (Some(cs), Some(ce)) = (ms.iter().map(|a| a.r).min(), ms.iter().map(|a| a.r + a.len).max()) else { continue };
        let (Some(dmin), Some(dmax), Some(long)) = (ms.iter().map(Anchor::diag).min(), ms.iter().map(Anchor::diag).max(), ms.iter().max_by_key(|a| a.len))
        else {
            continue;
        };
        // minimum support (S4-R18): a lone random k-mer hit is not worth a DP (it covers k bases;
        // a real placement covers far more), but a read barely longer than a seed needs only half
        let covered: i64 = ms.iter().map(|a| a.len).sum();
        if covered < (2 * k as i64).min(l as i64 / 2).max(1) {
            continue;
        }
        if frame.circular && !(lo_keep..hi_keep).contains(&cs) {
            // a copy of a placement in the padding; its canonical copy is taken on its own turn
            continue;
        }
        if out.len() >= MAX_CHAINS {
            // past the cap, a further candidate chain exists: the list is cut, and says so. No
            // reasoning about what this chain would score or whether it is "the same place" as a
            // taken one: reaching the cap is the signal (S4-R53)
            cut = true;
            break;
        }
        // anchors inside this region and on this chain's diagonals (modulo n on a circle) are
        // the same placement; anchors on other diagonals stay live, because another offset of the
        // read (a tandem repeat) overlaps this region
        let len = (ce - cs).max(1) as usize;
        let circle = frame.circular.then_some(n);
        let on_diag = |d: i64| if frame.circular && n > 0 { (d - dmin).rem_euclid(n as i64) <= dmax - dmin } else { (dmin..=dmax).contains(&d) };
        for (a, x) in anchors.iter().zip(live.iter_mut()) {
            if on_diag(a.diag()) && overlaps(a.r.max(0) as usize, 1, cs.max(0) as usize, len, circle) {
                *x = false;
            }
        }
        let (q, r) = (long.q + long.len / 2, long.r + long.len / 2);
        out.push(Region { cs: cs.max(0) as usize, ce: ce.max(0) as usize, q: q.max(0) as usize, r: r.max(0) as usize });
    }
    (out, dropped, cut)
}

/// The score floor for a read of `l` bases: a score above 0, at least half the read bases it
/// aligns (overhang excluded), and at least [`MIN_ALIGNED`] aligned bases or half the read
fn passes_floor(p: &Placement, l: usize) -> bool {
    let floor_len = MIN_ALIGNED.min(l / 2).max(1);
    let aligned = l.saturating_sub(p.overhang_start.saturating_add(p.overhang_end));
    p.score > 0 && i64::from(p.score) * 2 >= aligned as i64 && aligned >= floor_len
}

/// The floor, then one placement per locus (two candidates that pair any read base with the
/// same reference base are one locus; the better is kept), then S4-R14 (a secondary under
/// `100 − SECONDARY_MARGIN_PERCENT` % of the best is dropped), best first and then by start
fn resolve(mut cands: Vec<Cand>, read: &[u8]) -> Vec<Placement> {
    let l = read.len();
    cands.retain(|c| passes_floor(&c.placement, l));
    cands.sort_by(|a, b| b.placement.score.cmp(&a.placement.score).then(a.placement.ref_start.cmp(&b.placement.ref_start)));
    let mut kept: Vec<Cand> = Vec::new();
    for c in cands {
        if kept.iter().any(|o| o.same_locus(&c)) {
            continue;
        }
        kept.push(c);
    }
    let mut out: Vec<Placement> = kept.into_iter().map(|c| c.placement).collect();
    if let Some(best) = out.first().map(|b| b.score) {
        out.retain(|c| i64::from(c.score) * 100 >= i64::from(best) * i64::from(100 - SECONDARY_MARGIN_PERCENT));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ops(s: &str) -> Vec<Op> {
        s.bytes()
            .map(|b| match b {
                b'P' => Op::Pair,
                b'I' => Op::Ins,
                _ => Op::Del,
            })
            .collect()
    }

    // The DP's traceback order already puts simple homopolymer gaps leftmost, so these hand the
    // normaliser a gap at the RIGHT end of its run and check that it moves to the left end.
    #[test]
    fn an_insertion_at_the_right_of_a_run_moves_to_its_left() {
        // read CAAAAG, reference CAAAG: the extra A placed last (read index 4) moves to index 1
        let (read, ext) = (b"CAAAAG", b"CAAAG");
        let mut o = ops("PPPPIP");
        left_normalise(&mut o, read, ext, (0, 0));
        assert_eq!(o, ops("PIPPPP"));
    }

    #[test]
    fn a_deletion_at_the_right_of_a_run_moves_to_its_left() {
        // read CTTG, reference CTTTG: the missing T placed last moves to the run's start
        let (read, ext) = (b"CTTG", b"CTTTG");
        let mut o = ops("PPPDP");
        left_normalise(&mut o, read, ext, (0, 0));
        assert_eq!(o, ops("PDPPP"));
    }

    #[test]
    fn a_two_base_repeat_gap_moves_by_whole_steps_and_a_unique_gap_stays() {
        // read GACACACT, reference GACACT: the extra AC (or CA) slides left to read index 1
        let (read, ext) = (b"GACACACT", b"GACACT");
        let mut o = ops("PPPPPIIP");
        left_normalise(&mut o, read, ext, (0, 0));
        assert_eq!(o, ops("PIIPPPPP"));
        // a gap whose neighbour differs from its last base cannot move
        let (read, ext) = (b"CAGT", b"CGT");
        let mut o = ops("PIPP");
        left_normalise(&mut o, read, ext, (0, 0));
        assert_eq!(o, ops("PIPP"));
    }

    #[test]
    fn overlap_wraps_the_origin_on_a_circle_only() {
        // [95, 105) on a circle of 100 is [95, 100) + [0, 5): it meets [2, 4) and not [10, 20)
        assert!(overlaps(95, 10, 2, 2, Some(100)));
        assert!(overlaps(2, 2, 95, 10, Some(100)));
        assert!(!overlaps(95, 10, 10, 10, Some(100)));
        assert!(!overlaps(95, 10, 2, 2, None));
        assert!(overlaps(10, 10, 19, 5, None));
        assert!(!overlaps(10, 10, 20, 5, None));
    }

    /// A 100-base read placed with no indel at reference `at`
    fn placed(score: i32, at: usize) -> Cand {
        let placement = Placement { strand: Strand::Forward, ref_start: at, ref_end: at + 100, overhang_start: 0, overhang_end: 0, score, diffs: Vec::new() };
        Cand { placement, pairs: (at..at + 100).collect() }
    }

    #[test]
    fn one_placement_per_locus_and_a_weak_secondary_is_dropped() {
        let read = vec![b'A'; 100];
        let starts = |v: Vec<Placement>| v.iter().map(|p| (p.score, p.ref_start)).collect::<Vec<_>>();
        // two candidates pairing some read base with the same reference base: one locus
        let mut shifted = placed(90, 450);
        if let Some(x) = shifted.pairs.get_mut(70) {
            *x = 520;
        }
        assert_eq!(starts(resolve(vec![shifted, placed(95, 450)], &read)), vec![(95, 450)]);
        // overlapping but at another offset (a tandem array): two placements, not one
        assert_eq!(starts(resolve(vec![placed(100, 450), placed(100, 480)], &read)), vec![(100, 450), (100, 480)]);
        // a disjoint secondary within the margin is a repeat; one under it is dropped (S4-R14)
        let close = 100 * (100 - SECONDARY_MARGIN_PERCENT) / 100;
        let got = resolve(vec![placed(100, 0), placed(close, 1000), placed(close - 1, 1500)], &read);
        assert_eq!(got.iter().map(|p| p.score).collect::<Vec<_>>(), vec![100, close]);
    }

    #[test]
    fn a_traceback_that_cannot_reproduce_its_score_is_an_error_not_a_missing_placement() {
        let ext = b"TTTTACGTACGGATCCTTTT";
        let read = b"ACGTACGGATCC";
        let s = Scores::default();
        let w = Window { lo: 0, hi: ext.len(), pin: None, phys_start: true, phys_end: true };
        let end = forward(read, ext, &w, &s).unwrap();
        assert_eq!(end.score, 12);
        assert!(traceback(read, ext, &w, end, &s).is_ok());
        let wrong = End { score: end.score + 1, ..end };
        assert!(matches!(traceback(read, ext, &w, wrong, &s), Err(BioError::AlignTraceback)));
    }

    #[test]
    fn a_pinned_window_only_counts_alignments_through_its_pin() {
        // the read fits at 4 (score 8) and at 16 (score 8); pinned to read 0 against ext 16, the
        // best is the second copy
        let ext = b"TTTTACGTACGTTTTTACGTACGTTTTT";
        let read = b"ACGTACGT";
        let s = Scores::default();
        let free = Window { lo: 0, hi: ext.len(), pin: None, phys_start: true, phys_end: true };
        assert_eq!(forward(read, ext, &free, &s).map(|e| (e.score, e.x)), Some((8, 12)));
        let pinned = Window { pin: Some((1, 17)), ..free };
        let end = forward(read, ext, &pinned, &s).unwrap();
        assert_eq!((end.score, end.x), (8, 24));
        let path = traceback(read, ext, &pinned, end, &s).unwrap();
        assert_eq!(path.start, (0, 16));
    }

    #[test]
    fn scores_the_window_argument_cannot_hold_under_are_refused() {
        assert_eq!(check_scores(&Scores::default()), Ok(()));
        for s in [
            Scores { m: 0, ..Scores::default() },
            Scores { mm: 2, ..Scores::default() },
            Scores { extend: 0, ..Scores::default() },
            Scores { m: 2, ..Scores::default() },
            Scores { open: i32::MIN, ..Scores::default() },
        ] {
            assert!(matches!(check_scores(&s), Err(BioError::BadAlignScores(_))), "{s:?}");
        }
    }
}
