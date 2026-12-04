//! Verify a Sanger read against a construct (design §3.5, §3.6): does the read match, where, on
//! which strand, and with what differences? One call composes the trim ([`Trace::trim`]) and the
//! fitting alignment ([`align_scored`]) on both strands into a [`Verdict`].
//!
//! **Only the trimmed read is aligned**, so every [`Diff`] lies inside the trim by construction and
//! the count a researcher reads is stated with its cutoff (`trim_cutoff`).
//!
//! **Never chosen silently: one rule, the floor is a label, never a filter** (ruling S4-R35).
//!
//! 1. **Candidates** are both strands' placements (above the aligner's score floor) plus each
//!    strand's best alignment under the floor ([`crate::Aligned::best_below_floor`]) when it is not
//!    already one of them.
//! 2. **No placement on either strand** → [`Verdict::NoMatch`]. An alignment under the floor alone
//!    is not a match. Except when the seeds could not look (ruling S4-R50): if at least half the
//!    trimmed read lies in k-mers dropped for occurring more than [`MAX_OCCURRENCES`] times
//!    ([`Aligned::masked`]) and an alignment the seeds did not see could still pass the floor
//!    ([`Aligned::hidden_bound`] at least half the read), or a cap cut the search, the answer is
//!    [`Verdict::TooRepetitive`]: its pieces are found in too many places to list, which is not "no
//!    match".
//! 3. **Near** is every candidate scoring within [`SECONDARY_MARGIN_PERCENT`] of the **best
//!    placement**, or above it (ruling S4-R37; `score × 100 ≥ best × (100 − margin)`, integer):
//!    everything that scores at least nearly as well as the best real match. The anchor is a
//!    placement, which no alignment under the floor can move, so such an alignment can only add
//!    to Near, never push a real match or the other strand out of it.
//! 4. Near on **both strands** → [`Verdict::BothStrands`] (each strand's best score in Near: a
//!    read that fits both ways is a red flag, not a coin toss); **more than one** →
//!    [`Verdict::Several`], best score first; **exactly one** → [`Verdict::One`].
//! 5. **Cut** (rulings S4-R50, S4-R53): the list is a lower bound when a cap cut the search on
//!    either strand ([`Aligned::cut`]: 64 chains were taken and a further candidate chain
//!    existed; reaching the cap is the signal, whatever that chain would score), or when a k-mer
//!    was dropped and an alignment the seeds did not see could score within the margin of the
//!    best placement ([`Aligned::hidden_bound`] in Near). Then the answer is [`Verdict::Several`]
//!    with `cut: true`, even with one member: "at least N places"; a [`Verdict::BothStrands`]
//!    carries the same `cut`. A read with no dropped k-mer and fewer than 65 candidate chains is
//!    never cut, so an ordinary read (a handful of chains) never carries the label.
//!
//! Every outcome of the earlier step rules is kept: a strand that misses the floor by a hair
//! still counts against the other (a read running off a linear end clears the floor on one
//! strand far more easily, because only non-overhanging bases count), a full-length lookalike
//! under the floor is shown beside a short end hit, and a repeat lists every copy. Only one
//! alignment under the floor per strand is visible (the best one).
//!
//! **The reverse strand is mirrored, not re-derived.** The reverse test aligns the reverse
//! complement of the trimmed bases with the trimmed quality **reversed**, so for a reverse result:
//! `Diff.read_base` is the base as it pairs on the reference strand (the complement of the file's
//! call) and `Diff.qual` is the file's quality at the mirrored index (`len − 1 − i` within the
//! trimmed read). `Verification.trim` stays in the read's own file order (5′→3′ as stored), with
//! `strand` saying the orientation, so a forward and a reverse read of one amplicon show trims a
//! person can compare. Reference positions, and the overhangs (read bases past the reference's
//! start and end), are always on the reference.
//!
//! **Identity** is matches / aligned columns inside the trim: a column is a scored pair, an
//! inserted read base or a deleted reference base, so an indel lowers it. `N`/IUPAC pairs score 0
//! and are not columns.
//!
//! **A trim shorter than one seed** (including an empty trim, a read too poor to use) is
//! [`BioError::ReadTooShort`], whose message says so, not [`Verdict::NoMatch`]: "too poor to
//! align" and "does not match" ask for different actions (a lower cutoff, or another reference).
//! A negative or non-finite cutoff is [`BioError::BadTrimCutoff`] (a negative one would trim
//! every read to nothing and blame the read). A trimmed read over [`crate::MAX_READ_LEN`] is
//! `ReadTooLong` with the **file's** base count, the number the user can find. An aligner fault
//! ([`BioError::AlignTraceback`]) is an error, never a verdict.

use crate::{AlignParams, Aligned, BioError, Diff, MAX_OCCURRENCES, Placement, SECONDARY_MARGIN_PERCENT, Trace, align_scored, aligned_len, revcomp};
use core::ops::Range;
use bench_core::{Strand, Topology};

/// One placement of a read on the reference, with what differs.
#[derive(Debug, Clone, PartialEq)]
pub struct Verification {
    /// The read's file name
    pub name: String,
    /// The reference revision this was computed at; it is stale once the reference moves on
    pub revision: u64,
    /// The strand the read lies on, relative to the reference
    pub strand: Strand,
    /// Where the trimmed read sits on the reference, 0-based half-open (`ref_start > ref_end`
    /// across the origin of a circular reference)
    pub ref_start: usize,
    pub ref_end: usize,
    /// Read bases past the reference's first and last base (a linear reference only)
    pub overhang_start: usize,
    pub overhang_end: usize,
    /// The read region used, in the read's own file order whatever the strand
    pub trim: Range<usize>,
    /// The trim cutoff, stated next to the count
    pub trim_cutoff: f64,
    /// Substitutions, insertions and deletions, in reference order, all inside the trim
    pub diffs: Vec<Diff>,
    /// Matches / aligned columns inside the trim (pairs, inserted and deleted bases; `N`/IUPAC
    /// pairs are not columns), 0 to 1
    pub identity: f64,
    /// The alignment did not pass the aligner's score floor: it is shown because it scores at
    /// least nearly as well as the best placement, not because it is a placement (S4-R34)
    pub below_floor: bool,
}

/// The answer to "does this read match my construct?"
#[derive(Debug, Clone, PartialEq)]
pub enum Verdict {
    /// One placement on one strand
    One(Verification),
    /// The read fits more than one place (a repeat, or a better alignment under the floor beside
    /// a placement), best score first; a person chooses. `cut`: the search was cut (a cap, or a
    /// repeat too frequent to seed), so `members` is a lower bound, "at least N places", and may
    /// hold a single member
    Several { members: Vec<Verification>, cut: bool },
    /// The read fits both strands within the margin; each strand's best score among the near
    /// candidates (a score under the floor included), and whether that score is under the floor
    /// `cut`: either strand's search was cut (S4-R53), so more places may fit than either score
    /// says; choosing a strand gives that strand's list with its own `cut`
    BothStrands { fwd: i32, rev: i32, fwd_below_floor: bool, rev_below_floor: bool, cut: bool },
    /// The read does not match the reference on either strand
    NoMatch,
    /// Nothing can be placed because the read's pieces occur more than `limit` times in the
    /// reference (a repeat, or a low-complexity stretch such as a long run of one base), so no
    /// single place can be named
    TooRepetitive { limit: usize },
}

/// Verify `trace` against `reference`: trim at `cutoff` (Biopython's `abi-trim`, default 0.05),
/// align the trimmed read on both strands, and return the verdict (see the module notes for the
/// verdict rule and the reverse-strand mirroring). `revision` is stamped on each result.
pub fn verify(trace: &Trace, reference: &[u8], topology: Topology, revision: u64, cutoff: f64, p: &AlignParams) -> Result<Verdict, BioError> {
    verify_strand(trace, reference, topology, revision, cutoff, p, None)
}

/// [`verify`] with the strand chosen by the caller: `Some(strand)` aligns that strand only and runs
/// the same rule on it, so the answer can still be `Several` or `NoMatch` but never `BothStrands`.
/// `None` is [`verify`].
pub fn verify_strand(
    trace: &Trace,
    reference: &[u8],
    topology: Topology,
    revision: u64,
    cutoff: f64,
    p: &AlignParams,
    strand: Option<Strand>,
) -> Result<Verdict, BioError> {
    if !cutoff.is_finite() || cutoff < 0.0 {
        return Err(BioError::BadTrimCutoff(cutoff.to_string()));
    }
    // `Trace`'s fields are public, so a hand-built one may disagree on lengths: trim the read cut
    // to the shorter field, as the reader cuts it (§3.2)
    let n = trace.bases.len().min(trace.quality.len());
    let bases = trace.bases.get(..n).unwrap_or_default();
    let quality = trace.quality.get(..n).unwrap_or_default();
    let trim = trim_of(quality, cutoff);
    let (Some(fwd_read), Some(fwd_qual)) = (bases.get(trim.clone()), quality.get(trim.clone())) else {
        return Err(BioError::ReadTooShort);
    };
    let rev_read = revcomp(fwd_read);
    let rev_qual: Vec<u8> = fwd_qual.iter().rev().copied().collect();

    // a read too long is reported by the file's own base count, not the trimmed length
    let file_len = |e: BioError| match e {
        BioError::ReadTooLong { max, .. } => BioError::ReadTooLong { len: trace.bases.len(), max },
        e => e,
    };
    let side = |read: &[u8], qual: &[u8], s: Strand| -> Result<Aligned, BioError> {
        if strand.is_some_and(|want| want != s) {
            return Ok(Aligned::empty());
        }
        align_scored(read, qual, reference, topology, s, p).map_err(file_len)
    };
    let fwd = side(fwd_read, fwd_qual, Strand::Forward)?;
    let rev = side(&rev_read, &rev_qual, Strand::Reverse)?;

    // 1. candidates: every placement, and each strand's best alignment under the floor
    let mut cands: Vec<Cand> = Vec::new();
    for (side, read) in [(&fwd, fwd_read), (&rev, rev_read.as_slice())] {
        cands.extend(side.placements.iter().map(|pl| Cand { pl, read, placed: true }));
        // never one of the placements (it failed the floor they passed)
        if let Some(u) = &side.best_below_floor {
            cands.push(Cand { pl: u, read, placed: false });
        }
    }
    // 2. no placement on either strand: no match, unless the seeds could not look (S4-R50)
    let l = fwd_read.len();
    let half = |x: i64| x.saturating_mul(2) >= l as i64;
    if !cands.iter().any(|c| c.placed) {
        let deep = |a: &Aligned| a.cut || (half(a.masked as i64) && a.hidden_bound.is_some_and(|b| b > 0 && half(i64::from(b))));
        return Ok(if deep(&fwd) || deep(&rev) { Verdict::TooRepetitive { limit: MAX_OCCURRENCES } } else { Verdict::NoMatch });
    }
    // 3. best first; a placement sorts before an equal-scoring alignment under the floor
    cands.sort_by(|a, b| b.pl.score.cmp(&a.pl.score).then(b.placed.cmp(&a.placed)));
    // Near (S4-R37) = every candidate scoring within the margin of the best placement, or above
    // it. The anchor is a placement, which nothing under the floor can move, so junk can only add
    // to Near: it can never push a real match, or the other strand, out of view
    let Some(best_placed) = cands.iter().find(|c| c.placed).map(|c| c.pl.score) else { return Ok(Verdict::NoMatch) };
    let near = |score: i32| i64::from(score).saturating_mul(100) >= i64::from(best_placed).saturating_mul(i64::from(100 - SECONDARY_MARGIN_PERCENT));
    let chosen: Vec<&Cand> = cands.iter().filter(|c| near(c.pl.score)).collect();
    // 5. cut: a cap was reached, or a dropped k-mer could hide a copy that scores within the margin
    // (said on both_strands too, S4-R53)
    let cut = [&fwd, &rev].iter().any(|a| a.cut || a.hidden_bound.is_some_and(near));
    // 4. both strands, several, or one
    // `chosen` is best first and a placement sorts before an equal alignment under the floor, so
    // the first of a strand is its best and says whether that best is under the floor
    let strand_best = |s: Strand| chosen.iter().find(|c| c.pl.strand == s).map(|c| (c.pl.score, !c.placed));
    if let (Some((f, fb)), Some((r, rb))) = (strand_best(Strand::Forward), strand_best(Strand::Reverse)) {
        return Ok(Verdict::BothStrands { fwd: f, rev: r, fwd_below_floor: fb, rev_below_floor: rb, cut });
    }
    let make = |c: &Cand| Verification {
        name: trace.name.clone(),
        revision,
        strand: c.pl.strand,
        ref_start: c.pl.ref_start,
        ref_end: c.pl.ref_end,
        overhang_start: c.pl.overhang_start,
        overhang_end: c.pl.overhang_end,
        trim: trim.clone(),
        trim_cutoff: cutoff,
        diffs: c.pl.diffs.clone(),
        identity: identity(c.read, reference, c.pl),
        below_floor: !c.placed,
    };
    match chosen.as_slice() {
        [] => Ok(Verdict::NoMatch),
        [one] if !cut => Ok(Verdict::One(make(one))),
        many => Ok(Verdict::Several { members: many.iter().map(|c| make(c)).collect(), cut }),
    }
}

/// One candidate answer: an alignment, the oriented read it aligned (for its identity), and
/// whether it passed the score floor
struct Cand<'a> {
    pl: &'a Placement,
    read: &'a [u8],
    placed: bool,
}

/// [`Trace::trim`] over `quality` alone (the read cut to its shorter field)
fn trim_of(quality: &[u8], cutoff: f64) -> Range<usize> {
    let t = Trace {
        name: String::new(),
        bases: Vec::new(),
        quality: quality.to_vec(),
        peaks: Vec::new(),
        channels: Default::default(),
        order: *b"GATC",
        notices: Vec::new(),
    };
    let r = t.trim(cutoff);
    // a finite cutoff gives start <= finish; keep it so for any input
    r.start.min(r.end)..r.end
}

/// Matches / aligned columns of `pl`, where `read` is the oriented read given to the aligner. A
/// column is a scored pair (`aligned_len`: `N`/IUPAC pairs excluded, as `score_of` does), an
/// inserted read base or a deleted reference base, so a read missing 30 bases is not 100 %
fn identity(read: &[u8], reference: &[u8], pl: &Placement) -> f64 {
    let n = reference.len();
    let pairs = aligned_len(read, reference, pl);
    let mut subs = 0usize;
    let mut gaps = 0usize;
    for d in &pl.diffs {
        match d {
            Diff::Sub { .. } => subs = subs.saturating_add(1),
            Diff::Ins { bases, .. } => gaps = gaps.saturating_add(bases.len()),
            Diff::Del { start, end } if start <= end => gaps = gaps.saturating_add(end - start),
            Diff::Del { start, end } => gaps = gaps.saturating_add(n.saturating_sub(*start).saturating_add(*end)),
        }
    }
    let columns = pairs.saturating_add(gaps);
    if columns == 0 {
        return 0.0;
    }
    pairs.saturating_sub(subs) as f64 / columns as f64
}
