//! Designing the overlaps a Gibson assembly needs (the UC-LIFE-01 gap).
//!
//! [`crate::gibson`] joins fragments that **already** share their ends. A real design starts the
//! other way round: the fragments are whatever the digest, the PCR and the synthesis gave, and the
//! homology at each junction has to be put there. This module writes it down.
//!
//! A junction is "fragment `i` end → fragment `i+1` start", in the order the caller gave, and the
//! last fragment joins the first when the product is circular. Orientation is never guessed: a
//! fragment the caller wants the other way round is handed over with [`OverlapInput::reverse`] set,
//! and everything below works on the oriented bases.
//!
//! For one junction, call the overlap `B` of `L` bases. `B` is `a` bases of the upstream fragment's
//! own tail followed by `b` bases of the downstream fragment's own head, `a + b = L`. To make both
//! ends hold `B`, the upstream fragment gains the `b` bases as a right arm and the downstream
//! fragment gains the `a` bases as a left arm:
//!
//! ```text
//! up:   ...............[a]      + [b]      (right arm)
//! down:            [a] +      [b]...............   (left arm)
//! ```
//!
//! Two splits, and the command says which was used:
//! - [`Split::Half`] (the default, and what a tailed-primer pair usually carries): `a` and `b` are
//!   half of `L` each, the upstream side taking the odd base.
//! - [`Split::Left`]: `a = L`, `b = 0`, so the whole overlap is the upstream fragment's own tail and
//!   only the downstream fragment grows.
//!
//! **An end pair that already matches is left alone.** A perfect match of [`MIN_EXISTING_OVERLAP`]
//! bases or more at a junction is reported as it is and nothing is added, because adding to it
//! would write the same bases twice.
//!
//! **An overlap that is not unique is refused.** The designed bases must occur twice across the
//! finished fragments — once at each end that uses them — counted on both strands, exactly as
//! [`crate::gibson`] counts them. Anything more is a junction nobody chose, which is worse than no
//! construct ([`BioError::OverlapNotUnique`]).
//!
//! The arms themselves are the product when the fragment is made by synthesis. When it is made by
//! PCR, the product is the pair of **tailed primers** this module also returns: the arm as the 5′
//! tail, and the first (or last) [`BIND_RANGE`] bases of the fragment as the part that binds the
//! template, chosen for a binding Tm of about [`BIND_TM`] °C. Every Tm comes with the conditions it
//! was computed at, because a temperature without its salt is not a number anybody can use.

use crate::iupac::revcomp;
use crate::primer_check::three_prime_self_complement;
use crate::stats::gc_percent;
use crate::tm::{TmConditions, tm};
use crate::{BioError, MAX_LIGATE_INPUT};

/// How long a designed overlap may be, in bases. The low end is also what counts as an overlap that
/// is already there ([`MIN_EXISTING_OVERLAP`]); the high end keeps a junction inside what a
/// synthesised arm or a tailed primer can carry.
pub const OVERLAP_DESIGN_RANGE: std::ops::RangeInclusive<usize> = 15..=80;
/// The overlap a caller gets when it asks for none, in bases: the usual Gibson design.
pub const DEFAULT_OVERLAP: usize = 30;
/// The shortest perfect match already at a junction that is taken as an overlap, in bases.
pub const MIN_EXISTING_OVERLAP: usize = *OVERLAP_DESIGN_RANGE.start();
/// How many bases of a fragment a tailed primer binds, nt. The same range the primer checks hold a
/// primer to (`primer_check::LENGTH_RANGE`).
pub const BIND_RANGE: std::ops::RangeInclusive<usize> = 18..=30;
/// The Tm the binding part of a tailed primer aims for, °C: the shortest length in [`BIND_RANGE`]
/// that reaches it is used, and the longest otherwise.
pub const BIND_TM: f64 = 58.0;
/// GC percent outside this range is a warning on an overlap.
pub const GC_WARN: (f64, f64) = (30.0, 70.0);
/// A run of this many identical bases in an overlap is a warning.
pub const MAX_OVERLAP_RUN: usize = 6;
/// A 3′ stretch of an overlap this long that pairs with the overlap itself is a warning, bp. The
/// check counts matching bases only; it is not a ΔG model, so the number is well above the four
/// bases `primer_check::MAX_3_PRIME_PAIRING` uses for a primer, where a chance match in a 30-mer would
/// warn nearly every time.
pub const MAX_SELF_PAIRING: usize = 6;

/// Which side of a junction carries the overlap
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Split {
    /// Half each: both fragments grow by about half the overlap (tailed primers, the usual case)
    Half,
    /// All of it on the downstream fragment's left arm; the upstream fragment is not changed
    Left,
}

impl Split {
    /// The one word a result and a history step name this split with
    pub fn word(self) -> &'static str {
        match self {
            Split::Half => "half",
            Split::Left => "left",
        }
    }
}

/// One fragment as it goes in: its name (for the messages), its bases, and whether the design uses
/// the reverse complement of them. A fragment is a linear molecule — a digest fragment opened as a
/// document, a PCR product, a cassette.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OverlapInput {
    pub name: String,
    pub seq: Vec<u8>,
    pub reverse: bool,
}

impl OverlapInput {
    /// The bases the design works on: reverse-complemented when the caller asked for that
    fn oriented(&self) -> Vec<u8> {
        if self.reverse { revcomp(&self.seq) } else { self.seq.clone() }
    }
}

/// What to design. `overlap` must be inside [`OVERLAP_DESIGN_RANGE`]; `conditions` are the salt and
/// oligo concentrations every Tm is reported at.
#[derive(Debug, Clone, PartialEq)]
pub struct OverlapParams {
    pub overlap: usize,
    /// The last fragment joins the first
    pub circular: bool,
    pub split: Split,
    pub conditions: TmConditions,
    /// How many bases of the fragment each tailed primer binds; `None` chooses it for [`BIND_TM`]
    pub bind: Option<usize>,
}

impl Default for OverlapParams {
    /// 30 bases, circular, half on each side, typical PCR conditions, the binding length chosen
    fn default() -> OverlapParams {
        OverlapParams { overlap: DEFAULT_OVERLAP, circular: true, split: Split::Half, conditions: TmConditions::default(), bind: None }
    }
}

/// One junction's overlap: the bases the two ends will share, where they come from, and what a
/// researcher should know about them before ordering anything.
#[derive(Debug, Clone, PartialEq)]
pub struct OverlapJunction {
    /// 0-based index of the fragment whose end this is
    pub up: usize,
    /// 0-based index of the fragment whose start this is
    pub down: usize,
    pub bases: Vec<u8>,
    /// The two ends already held these bases, so nothing was added
    pub existing: bool,
    /// Bases of the overlap taken from the upstream fragment's own tail
    pub from_up: usize,
    /// Bases of the overlap taken from the downstream fragment's own head
    pub from_down: usize,
    /// Melting temperature, °C, at [`OverlapParams::conditions`]; `None` when the bases hold a
    /// letter other than A, C, G or T
    pub tm: Option<f64>,
    pub gc: f64,
    pub warnings: Vec<String>,
}

/// A primer that carries an arm: `oligo` is `tail` followed by `bind`, 5′→3′.
#[derive(Debug, Clone, PartialEq)]
pub struct TailedPrimer {
    pub oligo: Vec<u8>,
    /// The arm, which the template does not hold
    pub tail: Vec<u8>,
    /// The part that binds the fragment
    pub bind: Vec<u8>,
    /// Tm of `bind` on the fragment, °C
    pub tm_bind: Option<f64>,
    /// Tm of the whole oligo, °C: what it is on the product of the first cycle
    pub tm_full: Option<f64>,
    pub gc: f64,
}

/// What one fragment gains: the two arms, the sequence with them, and the two primers that add them
/// by PCR instead.
#[derive(Debug, Clone, PartialEq)]
pub struct FragmentDesign {
    pub left: Vec<u8>,
    pub right: Vec<u8>,
    /// `left` + the oriented fragment + `right`
    pub seq: Vec<u8>,
    pub forward: TailedPrimer,
    pub reverse: TailedPrimer,
}

/// The whole design: one entry per junction, one per fragment, and what the caller should hear.
#[derive(Debug, Clone, PartialEq)]
pub struct OverlapPlan {
    pub junctions: Vec<OverlapJunction>,
    pub fragments: Vec<FragmentDesign>,
    pub notices: Vec<String>,
}

fn bad(why: impl Into<String>) -> BioError {
    BioError::BadDesign(why.into())
}

/// `fragment 2 (cassette)`, as every message names a fragment: 1-based, with its record's name
fn named(inputs: &[OverlapInput], i: usize) -> String {
    let name = inputs.get(i).map(|f| f.name.as_str()).unwrap_or("?");
    format!("fragment {} ({name})", i.saturating_add(1))
}

/// The last `k` bases of `seq`
fn tail(seq: &[u8], k: usize) -> Vec<u8> {
    seq.get(seq.len().saturating_sub(k)..).unwrap_or_default().to_vec()
}

/// The first `k` bases of `seq`
fn head(seq: &[u8], k: usize) -> Vec<u8> {
    seq.get(..k.min(seq.len())).unwrap_or_default().to_vec()
}

/// The reading of an overlap that stands for both strands: the smaller of it and its reverse
/// complement, uppercased. Two fragments supplied the other way round hold one overlap, not two —
/// the rule [`crate::gibson`] counts overlaps by.
fn key(bases: &[u8]) -> Vec<u8> {
    let upper = bases.to_ascii_uppercase();
    let flipped = revcomp(&upper);
    if flipped < upper { flipped } else { upper }
}

/// How many times `pat` occurs in `text`, case-insensitively, overlapping occurrences included
fn count_in(text: &[u8], pat: &[u8]) -> usize {
    if pat.is_empty() || pat.len() > text.len() {
        return 0;
    }
    let last = text.len().saturating_sub(pat.len());
    (0..=last).filter(|&i| text.get(i..i.saturating_add(pat.len())).is_some_and(|w| w.eq_ignore_ascii_case(pat))).count()
}

/// Occurrences of `pat` on either strand of `text`. A palindrome is counted once per place, not
/// twice.
fn count_both_strands(text: &[u8], pat: &[u8]) -> usize {
    let flipped = revcomp(pat);
    let forward = count_in(text, pat);
    if flipped.eq_ignore_ascii_case(pat) { forward } else { forward.saturating_add(count_in(text, &flipped)) }
}

/// The longest perfect match, case-insensitive, between the end of `up` and the start of `down`,
/// from [`MIN_EXISTING_OVERLAP`] up to the top of [`OVERLAP_DESIGN_RANGE`]. A match as long as
/// either fragment is not an overlap: a fragment that is nothing but overlap adds no bases.
fn existing_overlap(up: &[u8], down: &[u8]) -> Option<usize> {
    let most = up.len().min(down.len()).saturating_sub(1).min(*OVERLAP_DESIGN_RANGE.end());
    (MIN_EXISTING_OVERLAP..=most).rev().find(|&k| tail(up, k).eq_ignore_ascii_case(&head(down, k)))
}

/// The longest run of one letter in `seq`, uppercased
fn longest_run(seq: &[u8]) -> (u8, usize) {
    let mut best = (b'?', 0usize);
    let mut cur = (b'?', 0usize);
    for b in seq.iter().map(u8::to_ascii_uppercase) {
        cur = if cur.0 == b { (b, cur.1.saturating_add(1)) } else { (b, 1) };
        if cur.1 > best.1 {
            best = cur;
        }
    }
    best
}

/// The conditions a Tm was computed at, in words, so no number travels without them
pub fn conditions_said(c: &TmConditions) -> String {
    format!("{} nM oligo, {} mM Na+, {} mM K+, {} mM Tris, {} mM Mg2+, {} mM dNTPs", c.primer_nm, c.na_mm, c.k_mm, c.tris_mm, c.mg_mm, c.dntps_mm)
}

/// What a researcher should know about these overlap bases before ordering them
fn overlap_warnings(bases: &[u8], melts: Option<f64>, c: &TmConditions) -> Vec<String> {
    let mut out = Vec::new();
    let gc = gc_percent(bases);
    if gc < GC_WARN.0 || gc > GC_WARN.1 {
        out.push(format!("GC {gc:.1} % is outside {:.0}-{:.0} %", GC_WARN.0, GC_WARN.1));
    }
    let (base, run) = longest_run(bases);
    if run >= MAX_OVERLAP_RUN {
        out.push(format!("a run of {run} {}", char::from(base)));
    }
    match melts {
        Some(t) if t < crate::MIN_OVERLAP_TM => {
            out.push(format!("Tm {t:.1} °C is below {:.0} °C ({}); it may not anneal", crate::MIN_OVERLAP_TM, conditions_said(c)));
        }
        None => out.push("the Tm cannot be computed: the overlap holds a letter other than A, C, G or T".to_string()),
        Some(_) => {}
    }
    let self3 = three_prime_self_complement(bases);
    if self3 >= MAX_SELF_PAIRING {
        out.push(format!("its 3′ end pairs with the overlap itself over {self3} bp (simple check, matching bases only)"));
    }
    out
}

/// The bases of one junction and where they come from, before anything is written
struct Plan {
    up: usize,
    down: usize,
    existing: bool,
    from_up: usize,
    from_down: usize,
}

impl Plan {
    /// `a` and `b` for one designed junction
    fn split(up: usize, down: usize, overlap: usize, split: Split) -> Plan {
        let (from_up, from_down) = match split {
            // the upstream side takes the odd base, so a 31-base overlap is 16 + 15
            Split::Half => (overlap.saturating_add(1) / 2, overlap / 2),
            Split::Left => (overlap, 0),
        };
        Plan { up, down, existing: false, from_up, from_down }
    }
}

/// Which junctions a design has: `i → i+1`, and the last to the first when circular
fn junction_pairs(n: usize, circular: bool) -> Vec<(usize, usize)> {
    let mut out: Vec<(usize, usize)> = (0..n.saturating_sub(1)).map(|i| (i, i.saturating_add(1))).collect();
    if circular && n >= 2 {
        out.push((n.saturating_sub(1), 0));
    }
    out
}

/// The overlaps a set of fragments needs to assemble in the order they were given.
///
/// Nothing here changes a document: the plan says what to add, and the caller decides whether to
/// make new fragments out of it. Refusals, each naming the fragment and the numbers:
/// fewer than two fragments, more than [`MAX_LIGATE_INPUT`], an `overlap` outside
/// [`OVERLAP_DESIGN_RANGE`], an empty fragment, an overlap that needs more bases than a fragment
/// has, two overlaps of one fragment that would share its bases, and an overlap that is not unique.
pub fn design_overlaps(inputs: &[OverlapInput], p: &OverlapParams) -> Result<OverlapPlan, BioError> {
    if inputs.len() < 2 {
        return Err(bad(format!(
            "an overlap design needs at least two fragments; {} was given. One fragment joined to itself is not a Gibson this app can assemble",
            inputs.len()
        )));
    }
    if inputs.len() > MAX_LIGATE_INPUT {
        return Err(BioError::TooManyFragmentsToLigate { max: MAX_LIGATE_INPUT });
    }
    if !OVERLAP_DESIGN_RANGE.contains(&p.overlap) {
        return Err(bad(format!("the overlap must be {} to {} bases, not {}", OVERLAP_DESIGN_RANGE.start(), OVERLAP_DESIGN_RANGE.end(), p.overlap)));
    }
    if let Some(k) = p.bind
        && !BIND_RANGE.contains(&k)
    {
        return Err(bad(format!("a primer binds {} to {} bases of the fragment, not {k}", BIND_RANGE.start(), BIND_RANGE.end())));
    }
    let bodies: Vec<Vec<u8>> = inputs.iter().map(OverlapInput::oriented).collect();
    for (i, body) in bodies.iter().enumerate() {
        if body.is_empty() {
            return Err(bad(format!("{} has no bases", named(inputs, i))));
        }
    }

    // what each junction will hold, and the bases it needs from each side
    let mut plans: Vec<Plan> = Vec::new();
    let mut notices: Vec<String> = Vec::new();
    for (up, down) in junction_pairs(inputs.len(), p.circular) {
        let (Some(a), Some(b)) = (bodies.get(up), bodies.get(down)) else { continue };
        match existing_overlap(a, b) {
            Some(k) => {
                notices.push(format!("{} and {} already share {k} bases, so nothing was added at that junction", named(inputs, up), named(inputs, down)));
                plans.push(Plan { up, down, existing: true, from_up: k, from_down: 0 });
            }
            None => plans.push(Plan::split(up, down, p.overlap, p.split)),
        }
    }

    // every fragment must be able to give the bases its two junctions take out of it
    let mut gives: Vec<(usize, usize)> = vec![(0, 0); inputs.len()];
    for plan in &plans {
        let body = bodies.get(plan.up).map(Vec::len).unwrap_or(0);
        if plan.from_up > body {
            return Err(bad(format!(
                "{} is {body} bp, shorter than the {}-base overlap it must give to {}",
                named(inputs, plan.up),
                plan.from_up,
                named(inputs, plan.down)
            )));
        }
        let down_len = bodies.get(plan.down).map(Vec::len).unwrap_or(0);
        if plan.from_down > down_len {
            return Err(bad(format!(
                "{} is {down_len} bp, shorter than the {}-base overlap it must give to {}",
                named(inputs, plan.down),
                plan.from_down,
                named(inputs, plan.up)
            )));
        }
        if let Some(g) = gives.get_mut(plan.up) {
            g.1 = g.1.saturating_add(plan.from_up);
        }
        if let Some(g) = gives.get_mut(plan.down) {
            g.0 = g.0.saturating_add(plan.from_down);
        }
    }
    for (i, (from_head, from_tail)) in gives.iter().enumerate() {
        let body = bodies.get(i).map(Vec::len).unwrap_or(0);
        if from_head.saturating_add(*from_tail) > body {
            return Err(bad(format!(
                "{} is {body} bp and its two overlaps take {from_head} bases of its start and {from_tail} of its end, so the two would share bases",
                named(inputs, i)
            )));
        }
    }

    // the arms, and the fragments with them
    let mut arms: Vec<(Vec<u8>, Vec<u8>)> = vec![(Vec::new(), Vec::new()); inputs.len()];
    let mut junctions: Vec<OverlapJunction> = Vec::new();
    for plan in &plans {
        let (Some(a), Some(b)) = (bodies.get(plan.up), bodies.get(plan.down)) else { continue };
        let mut bases = tail(a, plan.from_up);
        bases.extend(head(b, plan.from_down));
        if !plan.existing {
            if let Some(arm) = arms.get_mut(plan.down) {
                arm.0 = tail(a, plan.from_up);
            }
            if let Some(arm) = arms.get_mut(plan.up) {
                arm.1 = head(b, plan.from_down);
            }
        }
        let melts = tm(&bases, &p.conditions).ok();
        junctions.push(OverlapJunction {
            up: plan.up,
            down: plan.down,
            gc: gc_percent(&bases),
            tm: melts,
            warnings: overlap_warnings(&bases, melts, &p.conditions),
            existing: plan.existing,
            from_up: plan.from_up,
            from_down: plan.from_down,
            bases,
        });
    }

    let finished: Vec<Vec<u8>> = bodies
        .iter()
        .enumerate()
        .map(|(i, body)| {
            let (left, right) = arms.get(i).cloned().unwrap_or_default();
            let mut seq = left;
            seq.extend_from_slice(body);
            seq.extend(right);
            seq
        })
        .collect();

    // the uniqueness rule, on the finished fragments and on both strands, exactly as `gibson`
    // counts it: an overlap nobody chose is worse than no construct
    let mut seen: Vec<Vec<u8>> = Vec::new();
    for j in &junctions {
        let k = key(&j.bases);
        let text = String::from_utf8_lossy(&j.bases).to_string();
        if seen.contains(&k) {
            return Err(BioError::OverlapNotUnique { bases: text });
        }
        seen.push(k);
        let mut found = 0usize;
        for seq in &finished {
            found = found.saturating_add(count_both_strands(seq, &j.bases));
        }
        if found > 2 {
            return Err(BioError::OverlapNotUnique { bases: text });
        }
    }

    let fragments: Vec<FragmentDesign> = bodies
        .iter()
        .enumerate()
        .map(|(i, body)| {
            let (left, right) = arms.get(i).cloned().unwrap_or_default();
            let forward = tailed(&left, &head(body, bind_len(body, false, p)), p);
            let reverse = tailed(&revcomp(&right), &revcomp(&tail(body, bind_len(body, true, p))), p);
            FragmentDesign { left, right, seq: finished.get(i).cloned().unwrap_or_default(), forward, reverse }
        })
        .collect();

    Ok(OverlapPlan { junctions, fragments, notices })
}

/// How many bases of `body` a primer binds: what the caller asked for, or the shortest length in
/// [`BIND_RANGE`] whose Tm reaches [`BIND_TM`] — the longest when none does. `from_end` picks the
/// end the reverse primer binds. Never more than the fragment holds.
fn bind_len(body: &[u8], from_end: bool, p: &OverlapParams) -> usize {
    let at = |k: usize| if from_end { tail(body, k) } else { head(body, k) };
    if let Some(k) = p.bind {
        return k.min(body.len());
    }
    let most = (*BIND_RANGE.end()).min(body.len());
    let least = (*BIND_RANGE.start()).min(most);
    (least..=most).find(|&k| tm(&at(k), &p.conditions).is_ok_and(|t| t >= BIND_TM)).unwrap_or(most)
}

/// A tailed primer from its arm and its binding part
fn tailed(arm: &[u8], bind: &[u8], p: &OverlapParams) -> TailedPrimer {
    let mut oligo = arm.to_vec();
    oligo.extend_from_slice(bind);
    TailedPrimer {
        tm_bind: tm(bind, &p.conditions).ok(),
        tm_full: tm(&oligo, &p.conditions).ok(),
        gc: gc_percent(&oligo),
        tail: arm.to_vec(),
        bind: bind.to_vec(),
        oligo,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input(name: &str, seq: &str) -> OverlapInput {
        OverlapInput { name: name.to_string(), seq: seq.as_bytes().to_vec(), reverse: false }
    }

    #[test]
    fn the_junctions_of_a_circular_and_a_linear_design() {
        assert_eq!(junction_pairs(3, true), vec![(0, 1), (1, 2), (2, 0)]);
        assert_eq!(junction_pairs(3, false), vec![(0, 1), (1, 2)]);
        assert_eq!(junction_pairs(1, true), Vec::new());
    }

    #[test]
    fn half_splits_the_odd_base_onto_the_upstream_side() {
        let p = Plan::split(0, 1, 31, Split::Half);
        assert_eq!((p.from_up, p.from_down), (16, 15));
        let p = Plan::split(0, 1, 30, Split::Half);
        assert_eq!((p.from_up, p.from_down), (15, 15));
        let p = Plan::split(0, 1, 30, Split::Left);
        assert_eq!((p.from_up, p.from_down), (30, 0));
    }

    #[test]
    fn a_palindrome_is_counted_once_per_place() {
        assert_eq!(count_both_strands(b"TTGAATTCTT", b"GAATTC"), 1);
        assert_eq!(count_both_strands(b"AAACCCGGGTTT", b"AAACCC"), 2, "AAACCC and its reverse complement GGGTTT are both there");
        assert_eq!(count_in(b"AAAA", b"AA"), 3, "overlapping occurrences count");
    }

    #[test]
    fn two_fragments_are_refused_before_any_bases_are_read() {
        let one = [input("a", "ACGTACGTAC")];
        assert!(matches!(design_overlaps(&one, &OverlapParams::default()), Err(BioError::BadDesign(_))));
        let two = [input("a", "ACGTACGTAC"), input("b", "ACGTACGTAC")];
        let p = OverlapParams { overlap: 14, ..OverlapParams::default() };
        assert!(matches!(design_overlaps(&two, &p), Err(BioError::BadDesign(_))));
        let p = OverlapParams { overlap: 81, ..OverlapParams::default() };
        assert!(matches!(design_overlaps(&two, &p), Err(BioError::BadDesign(_))));
    }
}
