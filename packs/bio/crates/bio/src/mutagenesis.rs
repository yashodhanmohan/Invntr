//! Site-directed mutagenesis: the codon for a new amino acid by the fewest base changes, the mutant
//! sequence, and a primer pair that makes the change by PCR on the wild-type plasmid.
//!
//! A [`Change`] replaces template bases `start..end` (0-based, half-open on the top strand;
//! `start > end` runs across the origin of a circle; `start == end` is an insertion before
//! `start`) by `bases`. Before any design the change is trimmed to the bases that really differ
//! (the common start and end of the old and new bases are dropped), so AAG to CAG is a one-base
//! change at the A.
//!
//! Two styles, the rules chosen here (no published tool's code was read):
//! - **Overlap** (the QuikChange layout): one oligo carries the change with at least
//!   [`MIN_ARM`] matching bases on each side; the reverse primer is its exact reverse complement.
//!   Length [`OVERLAP_LEN`]. Without a `flank` the arms are picked from 10 to [`MAX_ARM`] bases
//!   each: the oligo must reach [`MIN_TM`] on the mutant, and among those the lowest score wins:
//!   40 for each 3′ end (of either primer) that is not G or C, 10 per base the arms differ (the
//!   change sits in the middle), 1 per base over 25 and 5 more per base over 35. Ties go to the
//!   shorter oligo, then the shorter left arm.
//! - **Back to back** (the Q5 site-directed layout): the forward primer starts with the new bases
//!   at its 5′ end and anneals downstream of the change; the reverse primer ends just before the
//!   change and anneals upstream. They do not overlap. Without a `flank` each annealing arm is the
//!   shortest from 10 to [`MAX_ARM`] bases whose Tm reaches [`MIN_TM`], lengthened by up to
//!   [`GC_STEPS`] bases to end in G or C. The forward oligo is at most [`MAX_PRIMER`] nt.
//!
//! With a `flank` both arms are exactly that long and nothing is searched. When no primer meets
//! the rules, the answer is an error that says which rule failed, never a weaker primer.
//!
//! Every Tm is [`crate::tm`] with the caller's conditions: `tm` of the whole oligo is its Tm on the
//! mutant (it matches the mutant over its whole length), `tm_anneal` that of its 3′ part that
//! matches the wild type, which is what primes the first cycles.

use crate::genetic_code::GeneticCode;
use crate::orf::wrap_end;
use crate::primer_bind::code;
use crate::{BioError, CheckKind, PrimerCheck, TmConditions, check_pair, check_primer, find_bindings, gc_percent, revcomp, tm};
use bench_core::{Feature, Record, Strand, Topology};

/// Fewest matching bases on each side of the change, nt
pub const MIN_ARM: usize = 10;
/// Longest arm searched, nt
pub const MAX_ARM: usize = 40;
/// Length range of an overlap primer, nt
pub const OVERLAP_LEN: (usize, usize) = (25, 45);
/// The Tm a searched primer must reach, °C (the whole oligo for overlap primers, each annealing
/// arm for back-to-back ones)
pub const MIN_TM: f64 = 55.0;
/// Longest oligo, nt
pub const MAX_PRIMER: usize = 60;
/// How many bases a back-to-back arm may grow to end in G or C
pub const GC_STEPS: usize = 3;
/// Most new bases a change may carry
pub const MAX_CHANGE: usize = MAX_PRIMER - MIN_ARM;
/// Template bases read on each side of the change
const CONTEXT: usize = 64;

/// How the two primers lie
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MutagenesisStyle {
    Overlap,
    BackToBack,
}

/// What to design with
#[derive(Debug, Clone, PartialEq)]
pub struct MutagenesisParams {
    pub style: MutagenesisStyle,
    /// Exact arm lengths (both sides), or `None` to search
    pub flank: Option<usize>,
    pub conditions: TmConditions,
    /// The 3′ exact match that counts as a binding site when the primers' sites on the mutant
    /// are counted ([`crate::find_bindings`])
    pub min3: usize,
}

impl Default for MutagenesisParams {
    fn default() -> Self {
        Self { style: MutagenesisStyle::Overlap, flank: None, conditions: TmConditions::default(), min3: crate::DEFAULT_MIN3 }
    }
}

/// Replace template `start..end` by `bases` (see the module doc)
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    pub start: usize,
    pub end: usize,
    pub bases: Vec<u8>,
}

/// One designed primer. Coordinates are 0-based, half-open on the wild-type top strand
/// (`start > end` runs across the origin).
#[derive(Debug, Clone, PartialEq)]
pub struct MutPrimer {
    /// 5′→3′
    pub oligo: Vec<u8>,
    pub strand: Strand,
    /// The wild-type bases the oligo spans, the replaced bases included
    pub start: usize,
    pub end: usize,
    /// Its 3′ part that matches the wild type, as [`crate::find_bindings`] reads it
    pub anneal_start: usize,
    pub anneal_end: usize,
    pub anneal_len: usize,
    /// The 5′ rest, 5′→3′
    pub tail: Vec<u8>,
    /// Tm of the whole oligo (on the mutant), °C
    pub tm: f64,
    /// Tm of the annealing part (on the wild type), °C; `None` when it is too short to compute
    pub tm_anneal: Option<f64>,
    pub gc: f64,
    /// Length and Tm-range notes are left out: these primers follow their own rules
    pub checks: Vec<PrimerCheck>,
    /// How many places the oligo binds the mutant (both strands); `None` when more than
    /// [`crate::MAX_BINDINGS`]
    pub mutant_sites: Option<usize>,
}

/// A designed pair
#[derive(Debug, Clone, PartialEq)]
pub struct MutagenesisDesign {
    pub style: MutagenesisStyle,
    /// The trimmed change: only the bases that differ
    pub change: Change,
    /// The wild-type bases the trimmed change replaces
    pub old: Vec<u8>,
    pub forward: MutPrimer,
    pub reverse: MutPrimer,
    /// The wild-type span both primers cover
    pub span_start: usize,
    pub span_end: usize,
    /// The mutant bases over that span
    pub mutant: Vec<u8>,
    /// Back to back only: 3′ complementarity between the two primers
    pub pair_checks: Vec<PrimerCheck>,
}

fn bad(why: impl Into<String>) -> BioError {
    BioError::BadMutation(why.into())
}

fn is_acgt(b: u8) -> bool {
    matches!(b, b'A' | b'C' | b'G' | b'T')
}

fn is_gc(b: Option<&u8>) -> bool {
    matches!(b, Some(b'G' | b'C'))
}

/// The change checked against the template: (old bases, new bases uppercased)
fn check_change(template: &[u8], topology: Topology, ch: &Change) -> Result<(Vec<u8>, Vec<u8>), BioError> {
    let n = template.len();
    if n == 0 {
        return Err(bad("the template is empty"));
    }
    if ch.start > n || ch.end > n || (ch.start == n && ch.end != n) {
        return Err(bad(format!("the change {}..{} is outside the {n} bases of the template", ch.start.saturating_add(1), ch.end)));
    }
    if ch.bases.len() > MAX_CHANGE {
        return Err(bad(format!("the change carries {} new bases; a mutagenesis primer carries at most {MAX_CHANGE}", ch.bases.len())));
    }
    let new: Vec<u8> = ch.bases.iter().map(u8::to_ascii_uppercase).collect();
    if let Some((i, &b)) = new.iter().enumerate().find(|(_, b)| !is_acgt(**b)) {
        return Err(bad(format!("new base {} is {:?}; the new bases must be A, C, G or T", i.saturating_add(1), char::from(b))));
    }
    let old = if ch.start <= ch.end {
        template.get(ch.start..ch.end).unwrap_or_default().to_vec()
    } else if topology == Topology::Circular {
        let mut v = template.get(ch.start..).unwrap_or_default().to_vec();
        v.extend_from_slice(template.get(..ch.end).unwrap_or_default());
        v
    } else {
        return Err(bad(format!("the change starts at {} after it ends at {} on a linear template", ch.start.saturating_add(1), ch.end)));
    };
    if old.len() >= n && topology == Topology::Circular {
        return Err(bad("the change replaces the whole circle; there is nothing left for a primer to bind"));
    }
    Ok((old.iter().map(u8::to_ascii_uppercase).collect(), new))
}

/// The template with the change made. A change across the origin of a circle gives the circle
/// turned so that it starts with the new bases.
pub fn apply_change(template: &[u8], topology: Topology, ch: &Change) -> Result<Vec<u8>, BioError> {
    let (_, new) = check_change(template, topology, ch)?;
    let mut out = Vec::with_capacity(template.len().saturating_add(new.len()));
    if ch.start <= ch.end {
        out.extend_from_slice(template.get(..ch.start).unwrap_or_default());
        out.extend_from_slice(&new);
        out.extend_from_slice(template.get(ch.end..).unwrap_or_default());
    } else {
        out.extend_from_slice(&new);
        out.extend_from_slice(template.get(ch.end..ch.start).unwrap_or_default());
    }
    Ok(out)
}

/// The bases around a change, read once: `wt = left + old + right`, `mt = left + new + right`.
struct Window {
    wt: Vec<u8>,
    mt: Vec<u8>,
    /// Bases before the change in the window (`left`)
    left: usize,
    old: usize,
    new: usize,
    /// Bases after the change in the window (`right`)
    right: usize,
    /// Template position of window base 0
    origin: usize,
    n: usize,
    circular: bool,
}

impl Window {
    /// Template position (0-based) of window base `i`
    fn pos(&self, i: usize) -> usize {
        if self.circular { (self.origin + i) % self.n } else { self.origin + i }
    }

    /// Template span of window bases `a..b`, 0-based half-open (start > end across the origin)
    fn span(&self, a: usize, b: usize) -> (usize, usize) {
        let s = self.pos(a);
        let len = b.saturating_sub(a);
        (s, if self.circular { wrap_end(self.n, s, len) } else { s + len })
    }
}

fn window(template: &[u8], circular: bool, start: usize, old: &[u8], new: &[u8]) -> Window {
    let n = template.len();
    let (left, right) = if circular {
        let room = n.saturating_sub(old.len());
        let l = CONTEXT.min(room / 2);
        (l, CONTEXT.min(room - l))
    } else {
        (CONTEXT.min(start), CONTEXT.min(n.saturating_sub(start + old.len())))
    };
    // n > 0 and left <= n (checked by the caller)
    let origin = if circular { (start + n - left) % n } else { start - left };
    let at = |i: usize| -> u8 {
        let p = if circular { (origin + i) % n } else { origin + i };
        template.get(p).copied().map_or(b'N', |b| b.to_ascii_uppercase())
    };
    let l: Vec<u8> = (0..left).map(at).collect();
    let r: Vec<u8> = (0..right).map(|i| at(left + old.len() + i)).collect();
    let mut wt = l.clone();
    wt.extend_from_slice(old);
    wt.extend_from_slice(&r);
    let mut mt = l;
    mt.extend_from_slice(new);
    mt.extend_from_slice(&r);
    Window { wt, mt, left, old: old.len(), new: new.len(), right, origin, n, circular }
}

/// How many 3′ bases of `x` (top-strand bases whose last base sits on window base `end - 1`)
/// match the wild type, read leftward
fn match_left(x: &[u8], wt: &[u8], end: usize) -> usize {
    x.iter().rev().zip(wt.get(..end).unwrap_or_default().iter().rev()).take_while(|(a, b)| a == b && code(**a).is_some()).count()
}

/// How many bases of `x` (top-strand bases whose first base sits on window base `start`) match
/// the wild type, read rightward
fn match_right(x: &[u8], wt: &[u8], start: usize) -> usize {
    x.iter().zip(wt.get(start..).unwrap_or_default()).take_while(|(a, b)| a == b && code(**a).is_some()).count()
}

/// The Tm, or `None` for letters other than A/C/G/T
fn tm_of(s: &[u8], c: &TmConditions) -> Result<Option<f64>, BioError> {
    match tm(s, c) {
        Ok(t) => Ok(Some(t)),
        Err(BioError::BadOligoLetter { .. } | BioError::OligoTooShort { .. }) => Ok(None),
        Err(e) => Err(e),
    }
}

fn notes(oligo: &[u8], t: f64) -> Vec<PrimerCheck> {
    check_primer(oligo, t, (f64::NEG_INFINITY, f64::INFINITY)).into_iter().filter(|c| !matches!(c.kind, CheckKind::Length | CheckKind::TmRange)).collect()
}

fn letters_error() -> BioError {
    bad("the template next to the change holds letters other than A, C, G and T, so no primer Tm can be computed there")
}

/// Design a primer pair that makes `ch` on `template`
pub fn design_mutagenesis(template: &[u8], topology: Topology, ch: &Change, p: &MutagenesisParams) -> Result<MutagenesisDesign, BioError> {
    let (old, new) = check_change(template, topology, ch)?;
    // trim to the bases that differ
    let front = old.iter().zip(&new).take_while(|(a, b)| a == b).count();
    let back = old.iter().rev().zip(new.iter().rev()).take_while(|(a, b)| a == b).count().min(old.len() - front).min(new.len() - front);
    let old_core = old.get(front..old.len() - back).unwrap_or_default().to_vec();
    let new_core = new.get(front..new.len() - back).unwrap_or_default().to_vec();
    if old_core.is_empty() && new_core.is_empty() {
        return Err(bad("the change alters no base: the new bases are the bases already there"));
    }
    let n = template.len();
    let circular = topology == Topology::Circular;
    let cs = if circular { (ch.start + front) % n } else { ch.start + front };
    let w = window(template, circular, cs, &old_core, &new_core);
    let core_end = if circular { wrap_end(n, cs, old_core.len()) } else { cs + old_core.len() };
    let change = Change { start: cs, end: core_end, bases: new_core.clone() };
    let c = &p.conditions;
    let where_ = if circular { "" } else { " on this linear template" };
    let room = |side: &str, have: usize| {
        bad(format!("only {have} bases {side} the change{where_}; a mutagenesis primer needs at least {MIN_ARM} matching bases there"))
    };
    if w.left < MIN_ARM {
        return Err(room("before", w.left));
    }
    if w.right < MIN_ARM {
        return Err(room("after", w.right));
    }
    let (k, cl, ce_wt) = (w.new, w.left, w.left + w.old);
    let (a, b) = match p.style {
        MutagenesisStyle::Overlap => overlap_arms(&w, p.flank, c)?,
        MutagenesisStyle::BackToBack => b2b_arms(&w, p.flank, c)?,
    };
    // the oligos, as top-strand bases of the mutant
    let (fwd_top, rev_top) = match p.style {
        MutagenesisStyle::Overlap => {
            let o = w.mt.get(cl - a..cl + k + b).unwrap_or_default().to_vec();
            (o.clone(), o)
        }
        MutagenesisStyle::BackToBack => (w.mt.get(cl..cl + k + b).unwrap_or_default().to_vec(), w.wt.get(cl - a..cl).unwrap_or_default().to_vec()),
    };
    let mutant_full = apply_change(template, topology, &change)?;
    let make = |top: &[u8], strand: Strand| -> Result<MutPrimer, BioError> {
        let (oligo, foot, anneal_len, anneal) = if strand == Strand::Forward {
            let foot_start = if p.style == MutagenesisStyle::Overlap { cl - a } else { cl };
            let end = ce_wt + b;
            let m = match_left(top, &w.wt, end);
            (top.to_vec(), (foot_start, end), m, (end - m, end))
        } else {
            let start = cl - a;
            let end = if p.style == MutagenesisStyle::Overlap { ce_wt + b } else { cl };
            let m = match_right(top, &w.wt, start);
            (revcomp(top), (start, end), m, (start, start + m))
        };
        let t = tm_of(&oligo, c)?.ok_or_else(letters_error)?;
        let tm_anneal = if strand == Strand::Forward {
            tm_of(top.get(top.len() - anneal_len..).unwrap_or_default(), c)?
        } else {
            tm_of(top.get(..anneal_len).unwrap_or_default(), c)?
        };
        let (start, end) = w.span(foot.0, foot.1);
        let (anneal_start, anneal_end) = w.span(anneal.0, anneal.1);
        let tail = oligo.get(..oligo.len() - anneal_len).unwrap_or_default().to_vec();
        let mutant_sites = find_bindings(&oligo, &mutant_full, topology, p.min3).ok().map(|v| v.len());
        Ok(MutPrimer {
            gc: gc_percent(&oligo),
            checks: notes(&oligo, t),
            oligo,
            strand,
            start,
            end,
            anneal_start,
            anneal_end,
            anneal_len,
            tail,
            tm: t,
            tm_anneal,
            mutant_sites,
        })
    };
    let forward = make(&fwd_top, Strand::Forward)?;
    let reverse = make(&rev_top, Strand::Reverse)?;
    let pair_checks = if p.style == MutagenesisStyle::BackToBack { check_pair(&forward.oligo, &reverse.oligo) } else { Vec::new() };
    let (span_start, span_end) = w.span(cl - a, ce_wt + b);
    let mutant = w.mt.get(cl - a..cl + k + b).unwrap_or_default().to_vec();
    Ok(MutagenesisDesign { style: p.style, change, old: old_core, forward, reverse, span_start, span_end, mutant, pair_checks })
}

/// The overlap arms (left, right)
fn overlap_arms(w: &Window, flank: Option<usize>, c: &TmConditions) -> Result<(usize, usize), BioError> {
    let k = w.new;
    let (lo, hi) = OVERLAP_LEN;
    let max_new = hi - 2 * MIN_ARM;
    if k > max_new {
        return Err(bad(format!("the change carries {k} new bases; an overlap primer of at most {hi} nt carries at most {max_new}; use style back_to_back")));
    }
    let primer = |a: usize, b: usize| w.mt.get(w.left - a..w.left + k + b).unwrap_or_default();
    if let Some(f) = flank {
        if f < MIN_ARM {
            return Err(bad(format!("`flank` {f} is too short: an overlap primer needs at least {MIN_ARM} matching bases each side")));
        }
        let len = f.saturating_mul(2).saturating_add(k);
        if !(lo..=hi).contains(&len) {
            return Err(bad(format!("`flank` {f} gives a {len} nt primer; overlap primers are {lo} to {hi} nt")));
        }
        if f > w.left || f > w.right {
            return Err(bad(format!("`flank` {f} does not fit: there are {} bases before and {} after the change", w.left, w.right)));
        }
        return Ok((f, f));
    }
    // (score, len, a, b)
    let mut best: Option<(usize, usize, usize, usize)> = None;
    let (mut any_len, mut any_tm) = (false, false);
    for a in MIN_ARM..=MAX_ARM.min(w.left) {
        for b in MIN_ARM..=MAX_ARM.min(w.right) {
            let len = a + b + k;
            if !(lo..=hi).contains(&len) {
                continue;
            }
            any_len = true;
            let o = primer(a, b);
            let Some(t) = tm_of(o, c)? else { continue };
            any_tm = true;
            if t < MIN_TM {
                continue;
            }
            let ends = usize::from(!is_gc(o.last())) + usize::from(!is_gc(o.first()));
            let score = 40 * ends + 10 * a.abs_diff(b) + (len - lo) + 5 * len.saturating_sub(35);
            let key = (score, len, a, b);
            if best.is_none_or(|bk| key < bk) {
                best = Some(key);
            }
        }
    }
    match best {
        Some((_, _, a, b)) => Ok((a, b)),
        None if !any_len => Err(bad(format!(
            "no overlap primer of {lo} to {hi} nt fits: there are {} bases before and {} after the change; use style back_to_back",
            w.left, w.right
        ))),
        None if !any_tm => Err(letters_error()),
        None => Err(bad(format!(
            "no overlap primer of {lo} to {hi} nt reaches a Tm of {MIN_TM} °C here (the template is AT-rich); give a longer `flank` or use style back_to_back"
        ))),
    }
}

/// The back-to-back arms (left, for the reverse primer; right, for the forward one)
fn b2b_arms(w: &Window, flank: Option<usize>, c: &TmConditions) -> Result<(usize, usize), BioError> {
    let k = w.new;
    let max_right = MAX_PRIMER - k;
    if let Some(f) = flank {
        if f < MIN_ARM || f > MAX_ARM {
            return Err(bad(format!("`flank` {f} must be {MIN_ARM} to {MAX_ARM} bases for back-to-back primers")));
        }
        if f > max_right {
            return Err(bad(format!("`flank` {f} with {k} new bases makes the forward primer longer than {MAX_PRIMER} nt")));
        }
        if f > w.left || f > w.right {
            return Err(bad(format!("`flank` {f} does not fit: there are {} bases before and {} after the change", w.left, w.right)));
        }
        return Ok((f, f));
    }
    let b = shortest_arm(w.mt.get(w.left + k..).unwrap_or_default(), false, MAX_ARM.min(w.right).min(max_right), c, "after")?;
    let a = shortest_arm(w.mt.get(..w.left).unwrap_or_default(), true, MAX_ARM.min(w.left), c, "before")?;
    Ok((a, b))
}

/// The shortest arm of `src` (its first bases, or its last ones when `from_end`) from
/// [`MIN_ARM`] to `hi` bases whose Tm reaches [`MIN_TM`], lengthened by up to [`GC_STEPS`] bases
/// so the primer's 3′ end is G or C. The forward primer's arm is read from the start and ends at
/// its last base; the reverse primer's from the end, and its 3′ end pairs with the arm's first base.
fn shortest_arm(src: &[u8], from_end: bool, hi: usize, c: &TmConditions, side: &str) -> Result<usize, BioError> {
    let arm = |x: usize| if from_end { src.get(src.len().saturating_sub(x)..).unwrap_or_default() } else { src.get(..x.min(src.len())).unwrap_or_default() };
    let three = |x: usize| if from_end { arm(x).first() } else { arm(x).last() };
    let mut first = None;
    for x in MIN_ARM..=hi {
        match tm_of(arm(x), c)? {
            None => return Err(letters_error()),
            Some(t) if t >= MIN_TM => {
                first = Some(x);
                break;
            }
            Some(_) => {}
        }
    }
    let Some(x0) = first else {
        return Err(bad(format!(
            "no arm of {MIN_ARM} to {hi} bases {side} the change reaches a Tm of {MIN_TM} °C (the template is AT-rich there); give a `flank`"
        )));
    };
    Ok((x0..=(x0 + GC_STEPS).min(hi)).find(|&x| is_gc(three(x))).unwrap_or(x0))
}

// ---------- codons ----------

/// A/C/G/T to its place in the T, C, A, G codon order
fn tcag(b: u8) -> Option<usize> {
    match b {
        b'T' => Some(0),
        b'C' => Some(1),
        b'A' => Some(2),
        b'G' => Some(3),
        _ => None,
    }
}

const TCAG: [u8; 4] = *b"TCAG";

/// The amino acid of `codon` (uppercase A/C/G/T) in `code`, or `None` for any other letter
pub fn amino_acid_of(code: &GeneticCode, codon: [u8; 3]) -> Option<u8> {
    let i = tcag(codon[0])? * 16 + tcag(codon[1])? * 4 + tcag(codon[2])?;
    code.amino_acids().get(i).copied()
}

/// A codon that codes for the wanted amino acid, and which of its positions (1 to 3) differ from
/// the template codon
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CodonOption {
    pub codon: [u8; 3],
    pub changed: Vec<usize>,
}

/// Every codon for `to` (`*` a stop) in `code`, fewest changes from `from` first, then in the
/// T, C, A, G order. An error when `to` is not an amino acid of this code or `from` is not three
/// of A, C, G and T. The caller decides what to do with a tie.
pub fn codons_for(code: &GeneticCode, from: [u8; 3], to: u8) -> Result<Vec<CodonOption>, BioError> {
    if from.iter().any(|b| !is_acgt(*b)) {
        return Err(bad(format!("the template codon {} is not three of A, C, G and T", String::from_utf8_lossy(&from))));
    }
    if !code.amino_acids().contains(&to) {
        return Err(bad(format!("{:?} is not an amino acid of genetic code {} (one capital letter, or * for a stop)", char::from(to), code.id)));
    }
    let mut out: Vec<CodonOption> = (0..64usize)
        .filter(|&i| code.amino_acids().get(i) == Some(&to))
        .map(|i| {
            let codon = [TCAG[i / 16], TCAG[(i / 4) % 4], TCAG[i % 4]];
            let changed = (0..3).filter(|&j| codon[j] != from[j]).map(|j| j + 1).collect();
            CodonOption { codon, changed }
        })
        .collect();
    out.sort_by_key(|o| o.changed.len());
    Ok(out)
}

/// A codon of a CDS on the template
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CodonSite {
    /// Template positions (0-based) of the codon's three bases, 5′→3′ on the CDS strand
    pub positions: [usize; 3],
    pub strand: Strand,
    /// The codon read on the CDS strand, uppercase
    pub codon: [u8; 3],
    /// Codons in the feature after `/codon_start` (the stop included)
    pub codons: usize,
    pub code: &'static GeneticCode,
}

/// Codon `residue` (1-based: 1 is the first codon after `/codon_start`) of feature `f`, read with
/// its `/transl_table`. An error when the location can't be read, the residue is outside the
/// feature, or the codon is split between two parts of a joined location.
pub fn cds_codon(rec: &Record, f: &Feature, residue: usize) -> Result<CodonSite, BioError> {
    if f.location.verbatim.is_some() {
        return Err(BioError::BadFeature("its location is kept as written and cannot be read".into()));
    }
    let skip = match f.qualifier("codon_start").map(str::trim) {
        None | Some("" | "1") => 0,
        Some("2") => 1,
        Some("3") => 2,
        Some(other) => return Err(BioError::BadFeature(format!("codon_start {other:?} is not 1, 2 or 3"))),
    };
    let code = match f.qualifier("transl_table").map(str::trim) {
        None | Some("") => crate::STANDARD,
        Some(t) => crate::genetic_code(t.parse::<u32>().map_err(|_| BioError::BadFeature(format!("transl_table {t:?} is not a number")))?)?,
    };
    let n = rec.seq.len();
    for s in &f.location.spans {
        if s.start > s.end || s.end > n {
            return Err(BioError::BadFeature(format!("{}..{} is outside the {n} bases of the sequence", s.start.saturating_add(1), s.end)));
        }
    }
    let total = f.location.spans.iter().fold(0usize, |t, s| t.saturating_add(s.end - s.start));
    let codons = total.saturating_sub(skip) / 3;
    if residue == 0 {
        return Err(bad("`residue` is 1-based; 1 is the first codon"));
    }
    if residue > codons {
        return Err(bad(format!("residue {residue} is past the end of the feature: it has {codons} codons (the stop included)")));
    }
    let first = skip + (residue - 1) * 3;
    let mut positions = [0usize; 3];
    let mut strands = [Strand::Forward; 3];
    let mut parts = [0usize; 3];
    for (j, slot) in positions.iter_mut().enumerate() {
        let mut off = first + j;
        let mut found = false;
        for (pi, s) in f.location.spans.iter().enumerate() {
            let len = s.end - s.start;
            if off < len {
                *slot = if s.strand == Strand::Reverse { s.end - 1 - off } else { s.start + off };
                strands[j] = s.strand;
                parts[j] = pi;
                found = true;
                break;
            }
            off -= len;
        }
        if !found {
            return Err(bad(format!("residue {residue} is past the end of the feature")));
        }
    }
    let strand = strands[0];
    if strands.iter().any(|s| *s != strand) {
        return Err(bad(format!("codon {residue} has bases on both strands; give the change as bases (start, end, bases)")));
    }
    // a codon split between two parts is fine when the parts touch (as they do across the origin
    // of a circle)
    let next = |x: usize| if rec.topology == Topology::Circular { (x + 1) % n.max(1) } else { x.saturating_add(1) };
    let step = |x: usize, y: usize| if strand == Strand::Reverse { next(y) == x } else { next(x) == y };
    if parts[0] != parts[2] && !(step(positions[0], positions[1]) && step(positions[1], positions[2])) {
        return Err(bad(format!("codon {residue} is split between two parts of the feature (an exon junction); give the change as bases (start, end, bases)")));
    }
    let mut codon = [0u8; 3];
    for (c, &p) in codon.iter_mut().zip(&positions) {
        let b = rec.seq.get(p).copied().unwrap_or(b'N').to_ascii_uppercase();
        *c = if strand == Strand::Reverse { crate::revcomp(&[b]).first().copied().unwrap_or(b'N') } else { b };
    }
    Ok(CodonSite { positions, strand, codon, codons, code })
}

/// The top-strand [`Change`] that puts `codon` (5′→3′ on the CDS strand) in place of `site`
pub fn codon_change(site: &CodonSite, codon: [u8; 3], n: usize) -> Change {
    let [p0, _, p2] = site.positions;
    if site.strand == Strand::Reverse {
        Change { start: p2, end: wrap_end(n, p0, 1), bases: revcomp(&codon) }
    } else {
        Change { start: p0, end: wrap_end(n, p2, 1), bases: codon.to_vec() }
    }
}
