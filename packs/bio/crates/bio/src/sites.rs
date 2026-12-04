//! Where restriction enzymes cut a sequence.
//!
//! One pass over the sequence finds the sites of many enzymes at once: every site pattern (an enzyme
//! on each strand) is filed under the 4-base window of it that allows the fewest 4-mers, and each
//! sequence position looks up only the patterns filed under the 4-mer that starts there. Both
//! [`find_sites`] and [`choose`] run on that pass.

use crate::BioError;
use crate::enzymes::{Enzyme, enzymes};
use crate::iupac::{A, ANY, C, G, T, mask};
use crate::search::{base_matches, complement_mask};
use bench_core::{Strand, Topology};

/// The most cut sites `find_sites` returns; more is an error (`BioError::TooManySites`)
pub const MAX_SITES: usize = 1_000_000;

/// The length of the window patterns are filed under
const K: usize = 4;

/// One place an enzyme cuts. `site_start` is the first base of the recognition site on the top
/// strand (the site then runs right, wrapping the origin of a circular sequence). `strand` is the
/// strand the enzyme's site reads on. `cut_top` and `cut_bottom` are gap indices (a cut at `i` is
/// between bases `i - 1` and `i`) on the top and bottom strands as drawn, reduced modulo the length on
/// a circle. For a reverse-strand site the enzyme's own top strand is our bottom strand and its
/// cut offsets count leftwards.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CutSite {
    /// Index into [`enzymes`]
    pub enzyme: usize,
    pub site_start: usize,
    pub strand: Strand,
    pub cut_top: usize,
    pub cut_bottom: usize,
}

/// An enzyme's site as read on one strand of the top-strand sequence
struct Pattern {
    enzyme: usize,
    strand: Strand,
    /// Base sets, left to right along the top strand
    masks: Vec<u8>,
    /// Cut offsets from the site's start on the strand the site reads on
    top: i64,
    bottom: i64,
    /// Where in the pattern its window starts (for patterns of at least `K` bases)
    window: usize,
}

enum Step {
    Continue,
    /// Stop looking for this enzyme
    Retire,
    /// Stop the whole pass
    Stop,
}

fn base_code(m: u8) -> Option<usize> {
    match m {
        A => Some(0),
        C => Some(1),
        G => Some(2),
        T => Some(3),
        _ => None,
    }
}

/// The patterns of the listed enzymes (each index once; unknown ones skipped) that can fit in a
/// sequence of `n` bases. A palindromic site gives one pattern (forward), any other two.
fn patterns_for(table: &[Enzyme], which: &[usize], n: usize) -> Vec<Pattern> {
    let mut seen = vec![false; table.len()];
    let mut out = Vec::new();
    for &index in which {
        let (Some(enzyme), Some(done)) = (table.get(index), seen.get_mut(index)) else { continue };
        if std::mem::replace(done, true) || enzyme.site.len() > n {
            continue;
        }
        let forward: Vec<u8> = enzyme.site.iter().map(|&b| mask(b)).collect();
        let reverse: Vec<u8> = forward.iter().rev().map(|&m| complement_mask(m)).collect();
        let (top, bottom) = (i64::from(enzyme.cut_top), i64::from(enzyme.cut_bottom));
        let mut push = |strand, masks: Vec<u8>| {
            let window = best_window(&masks);
            out.push(Pattern { enzyme: index, strand, masks, top, bottom, window });
        };
        let palindromic = forward == reverse;
        push(Strand::Forward, forward);
        if !palindromic {
            push(Strand::Reverse, reverse);
        }
    }
    out
}

/// Where the `K`-base window that allows the fewest 4-mers starts (0 when the pattern is shorter)
fn best_window(masks: &[u8]) -> usize {
    let cost = |w: &[u8]| w.iter().map(|m| m.count_ones() as usize).product::<usize>();
    masks.windows(K).enumerate().min_by_key(|(_, w)| cost(w)).map_or(0, |(o, _)| o)
}

/// Every 4-mer code a window of base sets allows
fn window_codes(window: &[u8]) -> Vec<usize> {
    let mut codes = vec![0usize];
    for &m in window {
        let next: Vec<usize> =
            codes.iter().flat_map(|&c| [A, C, G, T].into_iter().filter(move |b| m & b != 0).filter_map(base_code).map(move |b| c * 4 + b)).collect();
        codes = next;
    }
    codes
}

/// The 4-mer code of a window of sequence base sets, if all four are exactly one base
fn seq_code(window: &[u8]) -> Option<usize> {
    window.iter().try_fold(0usize, |acc, &m| base_code(m).map(|b| acc * 4 + b))
}

/// Does the pattern match the sequence at `start`? The window must lie inside `seq`.
fn matches_at(seq: &[u8], pattern: &[u8], start: usize) -> bool {
    start.checked_add(pattern.len()).and_then(|end| seq.get(start..end)).is_some_and(|w| w.iter().zip(pattern).all(|(&s, &q)| base_matches(s, q)))
}

/// A cut position on the sequence: reduced modulo the length on a circle, and on a line dropped
/// unless it lies between two bases of the sequence.
fn place(pos: i64, n: usize, circular: bool) -> Option<usize> {
    let len = i64::try_from(n).ok()?;
    if circular {
        usize::try_from(pos.rem_euclid(len.max(1))).ok()
    } else if (1..len).contains(&pos) {
        usize::try_from(pos).ok()
    } else {
        None
    }
}

/// The two cuts of a site that starts at `start`, or `None` if they are not both on the sequence
fn cuts(p: &Pattern, start: usize, n: usize, circular: bool) -> Option<(usize, usize)> {
    let s = i64::try_from(start).ok()?;
    let q = i64::try_from(p.masks.len()).ok()?;
    // Offsets count from the site start on the strand the site reads on: leftwards, from the
    // site's far end, when that is the bottom strand. The enzyme's top strand is then ours.
    let (t, b) = match p.strand {
        Strand::Forward => (s + p.top, s + p.bottom),
        Strand::Reverse => (s + q - p.bottom, s + q - p.top),
    };
    Some((place(t, n, circular)?, place(b, n, circular)?))
}

/// One pass over `masks` (the sequence as base sets): `found(pattern, start, cut_top, cut_bottom)`
/// is called for every site, in order of the position where its window sits.
fn run(masks: &[u8], circular: bool, enzyme_count: usize, patterns: &[Pattern], mut found: impl FnMut(&Pattern, usize, usize, usize) -> Step) {
    let n = masks.len();
    let Some(longest) = patterns.iter().map(|p| p.masks.len()).max() else { return };
    if n == 0 {
        return;
    }
    // On a circle, read on past the end far enough for a site that starts on the last base.
    let wrapped: Vec<u8>;
    let seq: &[u8] = if circular {
        wrapped = masks.iter().chain(masks.iter().take(longest.saturating_sub(1))).copied().collect();
        &wrapped
    } else {
        masks
    };
    let mut buckets: Vec<Vec<usize>> = vec![Vec::new(); 1 << (2 * K)];
    let (mut wild, mut short) = (Vec::new(), Vec::new());
    for (id, p) in patterns.iter().enumerate() {
        let Some(win) = p.masks.get(p.window..p.window + K) else {
            short.push(id);
            continue;
        };
        for code in window_codes(win) {
            if let Some(b) = buckets.get_mut(code) {
                b.push(id);
            }
        }
        // A sequence N (or other ambiguity code) matches only a site N: such windows are not in the
        // buckets, so patterns with an N in their window are tried at every ambiguous window.
        if win.contains(&ANY) {
            wild.push(id);
        }
    }
    let mut retired = vec![false; enzyme_count];
    for pos in 0..seq.len() {
        let window = seq.get(pos..pos + K);
        let by_window: &[usize] = match window {
            Some(w) => match seq_code(w) {
                Some(code) => buckets.get(code).map_or(&[], Vec::as_slice),
                None => &wild,
            },
            None => &[],
        };
        // `short` patterns have no window: their start is `pos` itself
        for (&id, from_short) in by_window.iter().map(|id| (id, false)).chain(short.iter().map(|id| (id, true))) {
            let Some(p) = patterns.get(id) else { continue };
            if retired.get(p.enzyme).copied().unwrap_or(true) {
                continue;
            }
            let offset = if from_short { 0 } else { p.window };
            let Some(start) = pos.checked_sub(offset) else { continue };
            if start >= n || !matches_at(seq, &p.masks, start) {
                continue;
            }
            let Some((cut_top, cut_bottom)) = cuts(p, start, n, circular) else { continue };
            match found(p, start, cut_top, cut_bottom) {
                Step::Continue => {}
                Step::Retire => {
                    if let Some(r) = retired.get_mut(p.enzyme) {
                        *r = true;
                    }
                }
                Step::Stop => return,
            }
        }
    }
}

/// Every cut site of the listed enzymes, over the built-in table: [`find_sites_in`] over
/// [`enzymes`].
pub fn find_sites(seq: &[u8], topology: Topology, which: &[usize]) -> Result<Vec<CutSite>, BioError> {
    find_sites_in(enzymes(), seq, topology, which)
}

/// Every cut site of the listed enzymes (indices into `table`, which is [`enzymes`] or a session's
/// [`crate::table_with`]; unknown indices and repeats are ignored), searching both strands. Case does not matter. A sequence base that is `N` or another
/// ambiguity code matches a site position only if that position is `N`. A palindromic site is
/// reported once, as forward; overlapping sites each count. On a circular sequence a site may run
/// across the origin and is found once; cuts are reduced modulo the length (a cut after the last
/// base is `0`). On a linear sequence a site counts only if the whole site is in the sequence and both
/// cuts fall between two of its bases (not at either end), which is Biopython's rule too.
/// Results are grouped by enzyme in the order listed, then sorted by `cut_top`. More than
/// [`MAX_SITES`] sites is an error (`BioError::TooManySites`): choose fewer enzymes.
pub fn find_sites_in(table: &[Enzyme], seq: &[u8], topology: Topology, which: &[usize]) -> Result<Vec<CutSite>, BioError> {
    let circular = topology == Topology::Circular;
    let patterns = patterns_for(table, which, seq.len());
    let masks: Vec<u8> = seq.iter().map(|&b| mask(b)).collect();
    // The position of each enzyme in `which`, for the order of the result
    let mut rank = vec![usize::MAX; table.len()];
    for (i, &e) in which.iter().enumerate() {
        if let Some(r) = rank.get_mut(e).filter(|r| **r == usize::MAX) {
            *r = i;
        }
    }
    let mut found: Vec<(usize, CutSite)> = Vec::new();
    let mut too_many = false;
    run(&masks, circular, table.len(), &patterns, |p, start, cut_top, cut_bottom| {
        if found.len() >= MAX_SITES {
            too_many = true;
            return Step::Stop;
        }
        let r = rank.get(p.enzyme).copied().unwrap_or(usize::MAX);
        found.push((r, CutSite { enzyme: p.enzyme, site_start: start, strand: p.strand, cut_top, cut_bottom }));
        Step::Continue
    });
    if too_many {
        return Err(BioError::TooManySites { max: MAX_SITES });
    }
    found.sort_by_key(|(r, c)| (*r, c.cut_top, c.site_start, c.strand == Strand::Reverse));
    Ok(found.into_iter().map(|(_, c)| c).collect())
}

/// Which enzymes [`choose`] picks
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EnzymeFilter {
    /// Enzymes that cut exactly once
    Unique,
    /// Enzymes that cut exactly twice
    TwoCutters,
    /// Commercially available enzymes that cut at least once (the table holds only commercial
    /// enzymes today, so this is every enzyme that cuts)
    Commercial,
    /// These enzymes by name (any case), whether or not they cut. [`choose`] skips a name the table
    /// does not hold; the commands refuse one before they build this filter
    Names(Vec<String>),
}

/// The enzymes the filter picks, over the built-in table: [`choose_in`] over [`enzymes`].
pub fn choose(seq: &[u8], topology: Topology, filter: &EnzymeFilter) -> Vec<usize> {
    choose_in(enzymes(), seq, topology, filter)
}

/// Indices into `table` ([`enzymes`] or a session's [`crate::table_with`]), ascending, of the
/// enzymes the filter picks for this sequence. The answer
/// is exact whatever the length of the sequence: each enzyme is counted on its own and counting
/// stops as soon as the answer for it is known (3 sites for `Unique` and `TwoCutters`, 1 for
/// `Commercial`), so there is no cap on sites to run into.
pub fn choose_in(table: &[Enzyme], seq: &[u8], topology: Topology, filter: &EnzymeFilter) -> Vec<usize> {
    let (limit, which): (usize, Vec<usize>) = match filter {
        EnzymeFilter::Names(names) => {
            return table.iter().enumerate().filter(|(_, e)| names.iter().any(|n| n.eq_ignore_ascii_case(&e.name))).map(|(i, _)| i).collect();
        }
        EnzymeFilter::Unique | EnzymeFilter::TwoCutters => (3, (0..table.len()).collect()),
        EnzymeFilter::Commercial => (1, table.iter().enumerate().filter(|(_, e)| e.commercial).map(|(i, _)| i).collect()),
    };
    let patterns = patterns_for(table, &which, seq.len());
    let total = patterns.iter().map(|p| p.enzyme).collect::<std::collections::BTreeSet<_>>().len();
    let masks: Vec<u8> = seq.iter().map(|&b| mask(b)).collect();
    let mut counts = vec![0usize; table.len()];
    let mut retired = 0usize;
    run(&masks, topology == Topology::Circular, table.len(), &patterns, |p, _, _, _| {
        let Some(c) = counts.get_mut(p.enzyme) else { return Step::Retire };
        *c += 1;
        if *c < limit {
            return Step::Continue;
        }
        retired += 1;
        if retired >= total { Step::Stop } else { Step::Retire }
    });
    let wanted = |count: usize| match filter {
        EnzymeFilter::Unique => count == 1,
        EnzymeFilter::TwoCutters => count == 2,
        EnzymeFilter::Commercial => count >= 1,
        EnzymeFilter::Names(_) => false,
    };
    which.into_iter().filter(|&i| counts.get(i).is_some_and(|&c| wanted(c))).collect()
}
