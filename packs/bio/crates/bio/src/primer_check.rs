//! Simple primer checks, shown next to a primer and never blocking: length, GC content, GC clamp,
//! runs of one base, Tm range, and 3′ complementarity with itself or with its partner. The
//! complementarity checks count matching bases only; they are not a ΔG model.

use crate::gc_percent;

/// Shortest and longest primer without a [`CheckKind::Length`] note, nt.
pub const LENGTH_RANGE: (usize, usize) = (18, 30);
/// GC content without a [`CheckKind::Gc`] note, percent.
pub const GC_RANGE: (f64, f64) = (40.0, 60.0);
/// A run of this many identical bases or more gets a [`CheckKind::Run`] note.
pub const MAX_RUN: usize = 4;
/// A 3′ stretch this long or longer that pairs gets a complementarity note, bp.
pub const MAX_3_PRIME_PAIRING: usize = 4;

/// What a [`PrimerCheck`] is about
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CheckKind {
    Length,
    Gc,
    GcClamp,
    Run,
    TmRange,
    SelfComplement3,
    PairComplement3,
}

/// One note about a primer, with a message for people
#[derive(Debug, Clone, PartialEq)]
pub struct PrimerCheck {
    pub kind: CheckKind,
    pub message: String,
}

fn check(kind: CheckKind, message: String) -> PrimerCheck {
    PrimerCheck { kind, message }
}

/// Codes for matching: A/C/G/T (either case) as 0..4, anything else a code no other position
/// shares, so it never matches. `rc` gives the reverse complement instead.
fn codes(seq: &[u8], rc: bool, salt: u32) -> Vec<u32> {
    let one = |(i, &b): (usize, &u8)| -> u32 {
        let c = match b.to_ascii_uppercase() {
            b'A' => Some(0),
            b'C' => Some(1),
            b'G' => Some(2),
            b'T' => Some(3),
            _ => None,
        };
        match c {
            Some(c) if rc => 3 - c,
            Some(c) => c,
            None => salt.saturating_add(u32::try_from(i).unwrap_or(u32::MAX - salt)),
        }
    };
    if rc { seq.iter().enumerate().rev().map(one).collect() } else { seq.iter().enumerate().map(one).collect() }
}

/// Longest prefix of `pat` that occurs anywhere in `text` (Z-algorithm on `pat · sep · text`).
fn longest_prefix_in(pat: &[u32], text: &[u32]) -> usize {
    let mut s = Vec::with_capacity(pat.len() + 1 + text.len());
    s.extend_from_slice(pat);
    s.push(u32::MAX);
    s.extend_from_slice(text);
    let n = s.len();
    let mut z = vec![0usize; n];
    let (mut l, mut r) = (0usize, 0usize);
    let mut best = 0;
    for i in 1..n {
        let mut k = if i < r { z.get(i - l).copied().unwrap_or(0).min(r - i) } else { 0 };
        while i + k < n && s.get(k) == s.get(i + k) {
            k += 1;
        }
        if let Some(zi) = z.get_mut(i) {
            *zi = k;
        }
        if i + k > r {
            (l, r) = (i, i + k);
        }
        if i > pat.len() {
            best = best.max(k.min(pat.len()));
        }
    }
    best
}

/// The longest stretch at the 3′ end of `a` that can pair, antiparallel, with any part of `b`.
/// That stretch's reverse complement is a prefix of `rc(a)`, so this is the longest prefix of
/// `rc(a)` found in `b`.
fn three_prime_into(a: &[u8], b: &[u8]) -> usize {
    // Separate salts keep unknown letters of `a` and `b` from matching each other.
    let pat = codes(a, true, 4);
    let salt = u32::try_from(a.len()).unwrap_or(u32::MAX / 2).saturating_add(8);
    let text = codes(b, false, salt);
    longest_prefix_in(&pat, &text)
}

/// The longest stretch at the 3′ end of `p` that pairs with any part of `p` (a self-dimer).
pub fn three_prime_self_complement(p: &[u8]) -> usize {
    three_prime_into(p, p)
}

/// The longest stretch at the 3′ end of either primer that pairs with any part of the other.
pub fn three_prime_pair_complement(a: &[u8], b: &[u8]) -> usize {
    three_prime_into(a, b).max(three_prime_into(b, a))
}

/// Notes on one primer: its length, GC, GC clamp, runs, whether `tm` (°C) is inside `range`,
/// and 3′ self-complementarity. Empty when nothing needs a note.
pub fn check_primer(p: &[u8], tm: f64, range: (f64, f64)) -> Vec<PrimerCheck> {
    let mut out = Vec::new();
    let len = p.len();
    if len < LENGTH_RANGE.0 || len > LENGTH_RANGE.1 {
        out.push(check(CheckKind::Length, format!("{len} nt; aim for {}-{} nt", LENGTH_RANGE.0, LENGTH_RANGE.1)));
    }
    let gc = gc_percent(p);
    if gc < GC_RANGE.0 || gc > GC_RANGE.1 {
        out.push(check(CheckKind::Gc, format!("GC {gc:.1} %; aim for {}-{} %", GC_RANGE.0, GC_RANGE.1)));
    }
    if !has_gc_clamp(p) {
        out.push(check(CheckKind::GcClamp, "no G or C in the last 2 bases (no GC clamp)".to_string()));
    }
    if let Some((base, run)) = longest_run(p).filter(|&(_, run)| run >= MAX_RUN) {
        out.push(check(CheckKind::Run, format!("a run of {run} {}", char::from(base))));
    }
    if !(tm >= range.0 && tm <= range.1) {
        out.push(check(CheckKind::TmRange, format!("Tm {tm:.1} °C is outside {:.1}-{:.1} °C", range.0, range.1)));
    }
    let self3 = three_prime_self_complement(p);
    if self3 >= MAX_3_PRIME_PAIRING {
        out.push(check(CheckKind::SelfComplement3, format!("the 3′ end pairs with the primer itself over {self3} bp (simple check)")));
    }
    out
}

/// Notes on a pair of primers: 3′ complementarity between them. Empty when nothing needs a note.
pub fn check_pair(a: &[u8], b: &[u8]) -> Vec<PrimerCheck> {
    let pair3 = three_prime_pair_complement(a, b);
    if pair3 >= MAX_3_PRIME_PAIRING {
        vec![check(CheckKind::PairComplement3, format!("the 3′ ends of the two primers pair over {pair3} bp (simple check)"))]
    } else {
        Vec::new()
    }
}

/// A GC clamp: a G or C among the last 2 bases.
pub(crate) fn has_gc_clamp(p: &[u8]) -> bool {
    let tail = p.get(p.len().saturating_sub(2)..).unwrap_or_default();
    tail.iter().any(|b| matches!(b.to_ascii_uppercase(), b'G' | b'C'))
}

/// The longest run of one letter (case-insensitive, uppercased), or `None` for an empty primer.
fn longest_run(p: &[u8]) -> Option<(u8, usize)> {
    let mut best: Option<(u8, usize)> = None;
    let mut cur: Option<(u8, usize)> = None;
    for b in p.iter().map(u8::to_ascii_uppercase) {
        cur = match cur {
            Some((c, n)) if c == b => Some((c, n + 1)),
            _ => Some((b, 1)),
        };
        if cur.map(|c| c.1) > best.map(|b| b.1) {
            best = cur;
        }
    }
    best
}
