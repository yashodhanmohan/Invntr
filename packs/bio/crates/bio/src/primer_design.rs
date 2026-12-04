//! Primer-pair design: up to [`MAX_PAIRS`] ranked pairs whose PCR product covers a region.
//!
//! Candidates come only from the flanks: forward primers start at most `flank` bases upstream of
//! the region (and no later than its start), reverse primers end at most `flank` bases downstream
//! (and no earlier than its end). Each candidate's Tm is computed once. The hard constraints are
//! checked cheapest first; the binding-once check, the only one that reads the whole template, runs
//! once for all the candidates that pass the rest (see [`crate::primer_bind`]).

use crate::primer_bind::{DEFAULT_MIN3, MIN3_RANGE, code, count_sites};
use crate::primer_check::{MAX_3_PRIME_PAIRING, has_gc_clamp};
use crate::{BioError, PrimerCheck, TmConditions, check_pair, check_primer, gc_percent, revcomp, three_prime_pair_complement, three_prime_self_complement, tm};
use bench_core::Topology;
use std::collections::BTreeMap;

/// The longest flank accepted, bp.
pub const MAX_FLANK: usize = 500;
/// The most pairs [`design_pair`] returns.
pub const MAX_PAIRS: usize = 5;

/// Score weights. The score is a penalty: 0 is perfect, lower is better.
/// - `W_TM` per °C that each primer's Tm is away from `tm_target`;
/// - `W_GC` per GC % that each primer is away from the middle of the GC range;
/// - `W_LEN` per base that each primer is away from [`LEN_TARGET`];
/// - `W_DTM` per °C between the two primers' Tm.
///
/// Tm counts most because it decides whether the PCR works; GC and length only nudge.
/// Ties go to the shorter product.
const W_TM: f64 = 1.0;
const W_GC: f64 = 0.1;
const W_LEN: f64 = 0.5;
const W_DTM: f64 = 1.0;
const LEN_TARGET: usize = 20;
/// Longest primer accepted in [`DesignParams::len`], nt.
const MAX_LEN: usize = 60;
/// Shortest primer accepted in [`DesignParams::len`], nt (the shortest 3′ exact match).
const MIN_LEN: usize = 10;
/// Diversity rule: a pair is kept only if, against every pair already kept, its forward start or
/// its reverse end is at least this many bases away. That stops five copies of one pair shifted
/// by a base.
const MIN_SHIFT: usize = 3;
/// At most this many candidates per side go into pairing, the best by their own score. Pairing is
/// quadratic, so without a cap wide parameters (long flanks, any length, GC or Tm) would build
/// hundreds of millions of pairs and run out of memory, which matters most in the wasm build.
/// 300 × 300 = 90 000 pairs at most.
pub const MAX_CANDIDATES_PER_SIDE: usize = 300;
/// A probe oligo for checking the Tm conditions before any design.
const TM_PROBE: &[u8] = b"ACGTGCATGCAGTCGATCGA";
/// How far `relaxed_hint` widens the Tm range on each side, °C.
const TM_RELAX: f64 = 3.0;

/// What to design for. `Default` is the S2 design defaults.
#[derive(Debug, Clone, PartialEq)]
pub struct DesignParams {
    /// How far outside the region a primer may sit, bp (0..=[`MAX_FLANK`]).
    pub flank: usize,
    /// Primer length, nt, inclusive.
    pub len: (usize, usize),
    /// Tm range, °C, inclusive.
    pub tm: (f64, f64),
    pub tm_target: f64,
    /// The largest |Tm₁ − Tm₂|, °C.
    pub max_dtm: f64,
    /// GC range, percent, inclusive.
    pub gc: (f64, f64),
    pub conditions: TmConditions,
    /// The 3′ exact match that counts as a binding site for the binds-once check, nt; clamped
    /// to [`MIN3_RANGE`], then to the whole oligo's length (as in [`crate::find_bindings`]).
    pub min3: usize,
    /// 5′ tails (forward, reverse), 5′→3′, put on the oligos as given. Tail bases at a tail's 3′
    /// end that match the template next to the primer anneal, exactly as [`crate::find_bindings`]
    /// will decide once the oligo is added (Ruling S2-R9), so every number and check is on the
    /// annealing part that the binding search will find.
    pub tails: (Vec<u8>, Vec<u8>),
}

impl Default for DesignParams {
    fn default() -> Self {
        Self {
            flank: 50,
            len: (18, 30),
            tm: (57.0, 63.0),
            tm_target: 60.0,
            max_dtm: 2.0,
            gc: (40.0, 60.0),
            conditions: TmConditions::default(),
            min3: DEFAULT_MIN3,
            tails: (Vec::new(), Vec::new()),
        }
    }
}

/// A designed pair. `forward` and `reverse` are the annealing parts, 5′→3′, and `fwd_tail` and
/// `rev_tail` the parts of the given tails that don't anneal: each oligo is tail + annealing part,
/// split as [`crate::find_bindings`] splits it. `fwd_start` is where the forward primer's annealing
/// part starts and `rev_end` where the reverse one's ends (exclusive), both 0-based on the top
/// strand; `rev_end` is the template length, not 0, when it ends on the last base. `tm_f` and
/// `tm_r` are the annealing parts' Tm. `product_len` is the whole product, tails included.
/// `checks` holds the soft notes (runs, and length or GC outside the usual ranges when the
/// parameters allow it), each message starting with "forward: ", "reverse: " or "pair: ".
#[derive(Debug, Clone, PartialEq)]
pub struct PrimerPair {
    pub forward: Vec<u8>,
    pub reverse: Vec<u8>,
    pub fwd_tail: Vec<u8>,
    pub rev_tail: Vec<u8>,
    pub fwd_start: usize,
    pub rev_end: usize,
    pub tm_f: f64,
    pub tm_r: f64,
    pub product_len: usize,
    pub score: f64,
    pub checks: Vec<PrimerCheck>,
}

/// The result of [`design_pair`]: pairs best first, or why there are none. `relaxed_hint` says
/// that widening the Tm range by 3 °C on each side would find pairs.
#[derive(Debug, Clone, PartialEq)]
pub enum DesignOutcome {
    Pairs(Vec<PrimerPair>),
    None { most_failed: String, relaxed_hint: bool },
}

/// The hard constraints, in the order they are checked.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Fail {
    Letters,
    Gc,
    Clamp,
    Tm,
    Self3,
    Binding,
    Product,
    Dtm,
    Pair3,
}

fn describe(f: Fail, p: &DesignParams) -> String {
    match f {
        Fail::Letters => "only A, C, G and T in the primer".to_string(),
        Fail::Gc => format!("GC {:.0}-{:.0} %", p.gc.0, p.gc.1),
        Fail::Clamp => "a GC clamp (G or C in the last 2 bases)".to_string(),
        Fail::Tm => format!("Tm {:.1}-{:.1} °C", p.tm.0, p.tm.1),
        Fail::Self3 => format!("no 3′ self-complementarity of {MAX_3_PRIME_PAIRING} bp or more"),
        Fail::Binding => "binds exactly once on the template".to_string(),
        Fail::Product => "room for both primers around the region".to_string(),
        Fail::Dtm => format!("Tm difference at most {:.1} °C", p.max_dtm),
        Fail::Pair3 => format!("no 3′ complementarity between the primers of {MAX_3_PRIME_PAIRING} bp or more"),
    }
}

/// A primer that passed the per-primer checks. `at` is where its designed part starts (forward)
/// or ends (reverse) in the local window, `len` that part's length. `seq` is the annealing part:
/// the designed part plus the `absorbed` tail bases that match the template next to it; `tail` is
/// what is left of the tail.
struct Cand {
    at: usize,
    len: usize,
    absorbed: usize,
    seq: Vec<u8>,
    tail: Vec<u8>,
    tm: f64,
    gc: f64,
}

/// How many bases at the 3′ end of `tail` anneal next to a primer part of `len` bases, the way
/// [`crate::find_bindings`] extends a site toward the 5′ end: only A/C/G/T match, never more bases
/// than the template holds, and on a linear template not past its ends. `next(k)` is the code of
/// the template base (read on the primer's strand) `k` bases 5′ of the part, `None` past an end.
fn absorbed(tail: &[u8], len: usize, n: usize, next: impl Fn(usize) -> Option<u64>) -> usize {
    let mut k = 0;
    while k < tail.len() && len + k < n {
        let Some(t) = tail.get(tail.len() - 1 - k).copied().and_then(code) else { break };
        if next(k) != Some(t) {
            break;
        }
        k += 1;
    }
    k
}

/// Design up to [`MAX_PAIRS`] primer pairs whose product covers `region` (0-based, half-open on
/// the top strand; `start > end` runs across the origin and needs a circular template). Pairs come
/// best first. Every returned pair meets every hard constraint: length, Tm and GC ranges, GC clamp,
/// no 3′ self- or pair-complementarity of 4 bp or more, |ΔTm| within `max_dtm`, and each primer
/// binding exactly once (3′ [`DesignParams::min3`] nt, 15 by default). No pair → [`DesignOutcome::None`] naming the constraint that
/// failed most often. A bad region or bad parameters are an error.
pub fn design_pair(template: &[u8], topology: Topology, region: (usize, usize), p: &DesignParams) -> Result<DesignOutcome, BioError> {
    design_pair_report(template, topology, region, p).map(|(outcome, _)| outcome)
}

/// [`design_pair`], and whether the candidate pool was cut: `true` when a side had more than
/// [`MAX_CANDIDATES_PER_SIDE`] candidates and only the best of them were paired. A cut pool can
/// miss pairs (and then say "no pair" when one exists), so a caller must say so; narrowing the
/// flank, the Tm range or the region keeps the pool whole.
pub fn design_pair_report(template: &[u8], topology: Topology, region: (usize, usize), p: &DesignParams) -> Result<(DesignOutcome, bool), BioError> {
    validate(p)?;
    let (outcome, cut) = design(template, topology, region, p)?;
    match outcome {
        Ok(pairs) => Ok((DesignOutcome::Pairs(pairs), cut)),
        Err((most_failed, tm_failed)) => {
            let relaxed_hint = tm_failed && {
                let wider = DesignParams { tm: (p.tm.0 - TM_RELAX, p.tm.1 + TM_RELAX), ..p.clone() };
                matches!(design(template, topology, region, &wider)?.0, Ok(pairs) if !pairs.is_empty())
            };
            Ok((DesignOutcome::None { most_failed, relaxed_hint }, cut))
        }
    }
}

fn bad(why: &str) -> BioError {
    BioError::BadDesign(why.to_string())
}

fn validate(p: &DesignParams) -> Result<(), BioError> {
    if p.flank > MAX_FLANK {
        return Err(bad(&format!("the flank must be 0-{MAX_FLANK} bp")));
    }
    if p.len.0 < MIN_LEN || p.len.0 > p.len.1 || p.len.1 > MAX_LEN {
        return Err(bad(&format!("primer lengths must be a range within {MIN_LEN}-{MAX_LEN} nt")));
    }
    let finite = [p.tm.0, p.tm.1, p.tm_target, p.max_dtm, p.gc.0, p.gc.1].iter().all(|v| v.is_finite());
    if !finite || p.tm.0 > p.tm.1 || p.gc.0 > p.gc.1 || p.max_dtm < 0.0 {
        return Err(bad("the Tm and GC ranges must be finite, low to high, and the Tm difference zero or more"));
    }
    // Bad conditions would fail every candidate's Tm; say so instead of blaming the letters.
    tm(TM_PROBE, &p.conditions)?;
    Ok(())
}

/// Pairs (possibly none found), or the most-failed constraint and whether Tm failed at all.
type Design = Result<Vec<PrimerPair>, (String, bool)>;

/// The design, and whether a side's candidates were cut to [`MAX_CANDIDATES_PER_SIDE`]
fn design(template: &[u8], topology: Topology, region: (usize, usize), p: &DesignParams) -> Result<(Design, bool), BioError> {
    let n = template.len();
    let circular = topology == Topology::Circular;
    let (rs, re) = region;
    if rs >= n || re > n || rs == re || (rs > re && !circular) {
        return Err(bad("the region must be inside the sequence, not empty, and cross the origin only on a circular sequence"));
    }
    let rlen = if rs < re { re - rs } else { re + n - rs };
    let (up, down) = if circular {
        let up = p.flank.min(n - rlen);
        (up, p.flank.min(n - rlen - up))
    } else {
        (p.flank.min(rs), p.flank.min(n - re))
    };
    // The region and its flanks as one linear window; local i is top position (ws + i) % n.
    let ws = (rs + n - up) % n;
    let wlen = up + rlen + down;
    let w: Vec<u8> = (0..wlen).map(|i| template.get((ws + i) % n).copied().unwrap_or(b'N').to_ascii_uppercase()).collect();

    let mut fails: BTreeMap<Fail, usize> = BTreeMap::new();
    let mut fail = |f: Fail| *fails.entry(f).or_insert(0) += 1;

    // Per-primer checks, cheapest first; every failed one is counted.
    let mut screen = |at: usize, len: usize, absorbed: usize, tail: &[u8], designed: Vec<u8>, out: &mut Vec<Cand>| {
        let split = tail.len().saturating_sub(absorbed);
        let mut seq = tail.get(split..).unwrap_or_default().to_vec();
        seq.extend_from_slice(&designed);
        let tail = tail.get(..split).unwrap_or_default().to_vec();
        let Ok(t) = tm(&seq, &p.conditions) else {
            fail(Fail::Letters);
            return;
        };
        let gc = gc_percent(&seq);
        let mut ok = true;
        if !(gc >= p.gc.0 && gc <= p.gc.1) {
            fail(Fail::Gc);
            ok = false;
        }
        if !has_gc_clamp(&seq) {
            fail(Fail::Clamp);
            ok = false;
        }
        if !(t >= p.tm.0 && t <= p.tm.1) {
            fail(Fail::Tm);
            ok = false;
        }
        if three_prime_self_complement(&seq) >= MAX_3_PRIME_PAIRING {
            fail(Fail::Self3);
            ok = false;
        }
        if ok {
            out.push(Cand { at, len, absorbed, seq, tail, tm: t, gc });
        }
    };
    let base = |i: usize| template.get(i).copied().and_then(code);
    let (ftail, rtail) = (&p.tails.0, &p.tails.1);
    let mut fwd = Vec::new();
    for i in 0..=up {
        // the template base k before the forward primer's first one
        let top = (ws + i) % n.max(1);
        let next = |k: usize| if circular { base((top + n - 1 - k % n) % n) } else { top.checked_sub(k + 1).and_then(base) };
        for len in p.len.0..=p.len.1 {
            if let Some(s) = w.get(i..i + len) {
                screen(i, len, absorbed(ftail, len, n, next), ftail, s.to_vec(), &mut fwd);
            }
        }
    }
    let mut rev = Vec::new();
    for j in up + rlen..=wlen {
        // the template base k after the reverse primer's last one, complemented
        let top = ws + j;
        let next = |k: usize| {
            let at = top + k;
            if circular { base(at % n) } else { base(at) }.map(|c| 3 - c)
        };
        for len in p.len.0..=p.len.1 {
            if let Some(s) = j.checked_sub(len).and_then(|a| w.get(a..j)) {
                screen(j, len, absorbed(rtail, len, n, next), rtail, revcomp(s), &mut rev);
            }
        }
    }

    // Binding once, over the whole template, in one pass per seed length.
    let min3 = p.min3.clamp(MIN3_RANGE.0, MIN3_RANGE.1);
    for list in [&mut fwd, &mut rev] {
        let mut by_k: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
        // the seed is the whole oligo's 3′ end, as in find_bindings: it reaches into the tail only
        // when the oligo's annealing part is shorter than min3, and then a tail base that doesn't
        // match makes it bind nowhere
        let oligos: Vec<Vec<u8>> = list.iter().map(|c| [c.tail.as_slice(), c.seq.as_slice()].concat()).collect();
        for (i, o) in oligos.iter().enumerate() {
            by_k.entry(min3.min(o.len())).or_default().push(i);
        }
        let mut keep = vec![false; list.len()];
        for (k, idx) in by_k {
            let seeds: Vec<&[u8]> = idx.iter().map(|&i| oligos.get(i).map_or(&[][..], |o| o.get(o.len() - k..).unwrap_or_default())).collect();
            for (&i, count) in idx.iter().zip(count_sites(template, circular, k, &seeds)) {
                if count == 1 {
                    if let Some(kp) = keep.get_mut(i) {
                        *kp = true;
                    }
                } else {
                    fail(Fail::Binding);
                }
            }
        }
        let mut flags = keep.into_iter();
        list.retain(|_| flags.next().unwrap_or(false));
    }

    // Keep only the best candidates of each side (see MAX_CANDIDATES_PER_SIDE); ties by position.
    let gc_mid = (p.gc.0 + p.gc.1) / 2.0;
    let one = |c: &Cand| W_TM * (c.tm - p.tm_target).abs() + W_GC * (c.gc - gc_mid).abs() + W_LEN * c.seq.len().abs_diff(LEN_TARGET) as f64;
    let mut cut = false;
    for list in [&mut fwd, &mut rev] {
        if list.len() > MAX_CANDIDATES_PER_SIDE {
            cut = true;
            list.sort_by(|a, b| one(a).total_cmp(&one(b)).then(a.at.cmp(&b.at)).then(a.seq.len().cmp(&b.seq.len())));
            list.truncate(MAX_CANDIDATES_PER_SIDE);
        }
    }
    #[cfg(test)]
    tests::LAST_PAIRING.with(|c| c.set((fwd.len(), rev.len())));

    // Pairs: geometry and ΔTm, then score; pair complementarity and diversity in score order.
    let mut scored: Vec<(f64, usize, usize, usize)> = Vec::new();
    for (fi, f) in fwd.iter().enumerate() {
        for (ri, r) in rev.iter().enumerate() {
            let product = r.at.saturating_sub(f.at);
            if r.at < f.at || product < f.len.max(r.len) {
                fail(Fail::Product);
                continue;
            }
            let dtm = (f.tm - r.tm).abs();
            if dtm > p.max_dtm {
                fail(Fail::Dtm);
                continue;
            }
            scored.push((one(f) + one(r) + W_DTM * dtm, product, fi, ri));
        }
    }
    scored.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    let mut pairs: Vec<PrimerPair> = Vec::new();
    let mut kept: Vec<(usize, usize)> = Vec::new();
    for (score, product, fi, ri) in scored {
        if pairs.len() >= MAX_PAIRS {
            break;
        }
        let (Some(f), Some(r)) = (fwd.get(fi), rev.get(ri)) else { continue };
        if kept.iter().any(|&(a, b)| f.at.abs_diff(a) < MIN_SHIFT && r.at.abs_diff(b) < MIN_SHIFT) {
            continue;
        }
        if three_prime_pair_complement(&f.seq, &r.seq) >= MAX_3_PRIME_PAIRING {
            fail(Fail::Pair3);
            continue;
        }
        kept.push((f.at, r.at));
        let mut checks = Vec::new();
        for (who, c) in [("forward", f), ("reverse", r)] {
            checks.extend(check_primer(&c.seq, c.tm, p.tm).into_iter().map(|k| PrimerCheck { kind: k.kind, message: format!("{who}: {}", k.message) }));
        }
        checks.extend(check_pair(&f.seq, &r.seq).into_iter().map(|k| PrimerCheck { kind: k.kind, message: format!("pair: {}", k.message) }));
        // the annealing parts' ends, the absorbed tail bases included
        let fwd_start = if circular { (ws + f.at + n - f.absorbed % n) % n } else { (ws + f.at).saturating_sub(f.absorbed) };
        let rev_end = if circular { (ws + r.at + r.absorbed - 1) % n + 1 } else { ws + r.at + r.absorbed };
        pairs.push(PrimerPair {
            forward: f.seq.clone(),
            reverse: r.seq.clone(),
            fwd_tail: f.tail.clone(),
            rev_tail: r.tail.clone(),
            fwd_start,
            rev_end,
            tm_f: f.tm,
            tm_r: r.tm,
            product_len: product + ftail.len() + rtail.len(),
            score,
            checks,
        });
    }
    if !pairs.is_empty() {
        return Ok((Ok(pairs), cut));
    }
    let tm_failed = fails.get(&Fail::Tm).is_some_and(|&c| c > 0);
    // Most often failed; on a tie the one checked first.
    let worst = fails.iter().max_by(|a, b| a.1.cmp(b.1).then(b.0.cmp(a.0))).map(|(f, _)| *f);
    let most_failed = match worst {
        Some(f) => describe(f, p),
        None => describe(Fail::Product, p),
    };
    Ok((Err((most_failed, tm_failed)), cut))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    thread_local! {
        /// Candidates per side that went into pairing in this thread's last design.
        pub(super) static LAST_PAIRING: Cell<(usize, usize)> = const { Cell::new((0, 0)) };
    }

    fn pbr322() -> Vec<u8> {
        let gb = include_str!("../../../tests/corpus/J01749.gb");
        let at = gb.find("\nORIGIN").unwrap_or(0);
        gb[at..].lines().skip(2).take_while(|l| !l.starts_with("//")).flat_map(|l| l.bytes().filter(u8::is_ascii_alphabetic)).collect()
    }

    #[test]
    fn pairing_is_bounded_with_wide_parameters() {
        let t = pbr322();
        assert_eq!(t.len(), 4361);
        let p = DesignParams { flank: 500, len: (10, 60), gc: (0.0, 100.0), tm: (-1000.0, 1000.0), ..DesignParams::default() };
        let out = design_pair(&t, Topology::Circular, (1000, 1200), &p);
        assert!(matches!(out, Ok(DesignOutcome::Pairs(_))), "{out:?}");
        let (f, r) = LAST_PAIRING.with(Cell::get);
        assert!(f > 0 && r > 0 && f <= MAX_CANDIDATES_PER_SIDE && r <= MAX_CANDIDATES_PER_SIDE, "{f} × {r}");
    }
}
