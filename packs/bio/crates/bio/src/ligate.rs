//! Joining fragments back together (S3 spec §3.3).
//!
//! Two functions, on purpose. [`join`] realises one arrangement somebody already chose: no search,
//! no cap, deterministic. [`ligate`] searches for every arrangement that fits. The law of §4 runs
//! through [`join`], so it is never limited by a search cap.
//!
//! **The join loses nothing.** A fragment's footprint holds the single-stranded bases of both its
//! ends, so two fragments that meet at a sticky end both hold that end's bases. Joining the right
//! end of A to the left end of B keeps A's footprint whole and drops the first
//! `b.left.bases.len()` bases from B's. Closing a circle trims the same number from one of the two
//! copies at the ends of the chain: a circle cut once is one fragment that holds its overhang
//! twice, and the spare copy is the one that annotates less, which is the back on a tie.
//!
//! **The trim rule here is not the one [`crate::assembly_record`] states, on purpose.** This is
//! the **join** trim: a feature that lost bases at a junction is in [`Assembly::warnings`] only
//! when the part across that junction does not hold the same bases, because otherwise the
//! construct is whole and a warning would be a lie about the sequence. `assembly.rs`'s module
//! comment describes the **digest** trim, which the cut that made a fragment did, and reports it
//! whether or not a later join put the bases back. Two different events, and each errs toward
//! over-reporting rather than silence.

use std::collections::{BTreeMap, BTreeSet};

use crate::fragment::{Window, carry_features};
use crate::{BioError, End, Fragment, ends_fit};
use bench_core::edit::{EditWarning, WarningKind};
use bench_core::{Feature, Strand};

/// More input fragments than this is an error ([`BioError::TooManyFragmentsToLigate`]). The search
/// space grows factorially, so this is a limit on the question, not only on the answer.
pub const MAX_LIGATE_INPUT: usize = 20;

/// The most arrangements the search looks at before it gives up and says there may be more. It is
/// never reached by a real ligation; it exists so that no set of fragments can make the search run
/// for longer than a moment.
pub const MAX_LIGATE_STEPS: usize = 200_000;

/// One fragment in one place of an arrangement: which fragment, and whether it is used turned round
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Placed {
    /// Index into the fragments given to [`join`] or [`ligate`]
    pub fragment: usize,
    pub reversed: bool,
}

/// Where two parts meet in an assembly: the bases they shared there, and where the downstream part
/// starts.
///
/// A record built from an assembly draws a feature over every junction (§3.5), and by then the
/// fragments it was given can no longer say where the joins fell: a Gibson overlap is not an end at
/// all, and the part boundaries depend on which copy of the closing overhang [`join`] trimmed. So
/// [`join`] says it here, once.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Junction {
    /// Where the downstream part's first kept base sits in [`Assembly::seq`]. The join that closes
    /// a circle is at `0`, because that is where the first part begins.
    pub at: usize,
    /// The bases the two parts shared there, read along the top strand: a sticky end's overhang or
    /// a Gibson overlap, and empty for a blunt join
    pub bases: Vec<u8>,
    /// Index into [`Assembly::parts`] of the part before the junction
    pub up: usize,
    /// Index into [`Assembly::parts`] of the part after it
    pub down: usize,
}

/// One product: the parts in order, their joined bases, and the features carried over.
///
/// `seq` is a footprint like a fragment's: for a linear assembly it holds the single-stranded bases
/// of the two outer ends. [`Assembly::features`] is filled here and nowhere else, so a record built
/// from an assembly never shifts them a second time. **Nothing is merged across a join** (§3.5),
/// even when two halves of one gene meet there: a `join()` location would be a claim the code
/// cannot back, so each part's half arrives as its own feature.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Assembly {
    pub circular: bool,
    pub parts: Vec<Placed>,
    pub seq: Vec<u8>,
    pub features: Vec<Feature>,
    /// Every junction, in part order, the one that closes a circle last
    pub junctions: Vec<Junction>,
    /// What the joins really took away: a feature whose bases the part across the junction does not
    /// carry either, and a location nobody could move into the construct at all. A feature trimmed
    /// at a junction whose other side holds the same bases is not here: the construct is whole.
    pub warnings: Vec<EditWarning>,
}

/// What to look for. `want_circular` keeps only circles (`Some(true)`) or only open chains
/// (`Some(false)`); `None` returns both.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LigateParams {
    pub want_circular: Option<bool>,
    pub max_assemblies: usize,
}

impl Default for LigateParams {
    fn default() -> LigateParams {
        LigateParams { want_circular: None, max_assemblies: 20 }
    }
}

/// What a search found. Over the cap, `more` is true and the list is what was found first, not the
/// best; `reason` says what stopped the search when it found nothing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LigateOutcome {
    pub assemblies: Vec<Assembly>,
    pub more: bool,
    pub reason: Option<String>,
    /// What a search did that the caller should hear about but that is not a refusal: a Gibson
    /// overlap that melts below [`crate::MIN_OVERLAP_TM`], a Golden Gate fragment dropped
    /// because it still holds the enzyme's site. One line each, as `digest`'s notices are.
    pub notices: Vec<String>,
}

/// Realise one arrangement. Every neighbouring pair must fit, and for a circle the last part's
/// right end must fit the first part's left end; a pair that does not fit is
/// [`BioError::EndsDoNotFit`] naming the part the junction leaves. An arrangement with no parts in
/// it is [`BioError::NothingToJoin`], never an empty molecule.
pub fn join(fragments: &[Fragment], parts: &[Placed], circular: bool) -> Result<Assembly, BioError> {
    if parts.is_empty() {
        return Err(BioError::NothingToJoin);
    }
    let mut pieces: Vec<Fragment> = Vec::with_capacity(parts.len());
    for p in parts {
        let f = fragments.get(p.fragment).ok_or(BioError::NoSuchFragment { number: p.fragment.saturating_add(1), count: fragments.len() })?;
        pieces.push(if p.reversed { f.flipped() } else { f.clone() });
    }
    for (at, pair) in pieces.windows(2).enumerate() {
        if let [a, b] = pair
            && !ends_fit(&a.right, &b.left)
        {
            return Err(BioError::EndsDoNotFit { at });
        }
    }
    let last = pieces.len().saturating_sub(1);
    if circular
        && let (Some(a), Some(b)) = (pieces.last(), pieces.first())
        && !ends_fit(&a.right, &b.left)
    {
        return Err(BioError::EndsDoNotFit { at: last });
    }
    // The closing junction of a circle holds the overhang twice, once at each end of the chain, and
    // only one copy is spare — so trim the copy that annotates less. A one-part circle used
    // forwards keeps its features in the leading copy, because `Window` carries them into the first
    // `n` distinct bases of the footprint; flipped, that copy is at the back and the spare one is at
    // the front. On a tie — the usual case, where both neighbours hold the same parent's features —
    // the back is trimmed, so the construct starts where its first part does.
    let close_front = circular
        && match (pieces.first(), pieces.last()) {
            (Some(first), Some(end)) => {
                let shared = end.right.bases.len();
                let n = end.footprint.len();
                annotated(first, 0, shared).values().flatten().count() < annotated(end, n.saturating_sub(shared), n).values().flatten().count()
            }
            _ => false,
        };
    let mut seq: Vec<u8> = Vec::new();
    let mut features: Vec<Feature> = Vec::new();
    let mut warnings: Vec<EditWarning> = Vec::new();
    let mut junctions: Vec<Junction> = Vec::new();
    for (i, f) in pieces.iter().enumerate() {
        // the bases this part shares with the part before it, which that part already holds
        let drop_front = if i > 0 || close_front { f.left.bases.len() } else { 0 };
        let drop_back = if circular && i == last && !close_front { f.right.bases.len() } else { 0 };
        let n = f.footprint.len();
        let shift = seq.len();
        if i > 0 {
            junctions.push(Junction { at: shift, bases: f.left.bases.clone(), up: i.saturating_sub(1), down: i });
        }
        let kept = f.footprint.get(drop_front..n.saturating_sub(drop_back)).unwrap_or_default();
        seq.extend_from_slice(kept);
        let (carried, notes) = carry_part_features(f, drop_front, drop_back, shift);
        features.extend(carried);
        // What a trim at a junction really took away. The part on the other side of the junction
        // holds the same bases, so a feature it annotates too is not lost from the construct, only
        // from this part's copy — but a feature the neighbour does not annotate, which is what
        // happens when the two parts have different parents, is gone, and §2 calls that an
        // anti-goal.
        let mut lost: BTreeSet<String> = BTreeSet::new();
        if drop_front > 0
            && let Some(before) = pieces.get(if i > 0 { i.saturating_sub(1) } else { last })
        {
            let there = before.footprint.len();
            lost.extend(really_lost(f, (0, drop_front), before, (there.saturating_sub(drop_front), there)));
        }
        if drop_back > 0
            && let Some(after) = pieces.first()
        {
            lost.extend(really_lost(f, (n.saturating_sub(drop_back), n), after, (0, drop_back)));
        }
        warnings.extend(notes.into_iter().filter(|w| w.kind == WarningKind::LocationNotUpdated || lost.contains(&w.feature)));
    }
    if circular && let Some(end) = pieces.last() {
        junctions.push(Junction { at: 0, bases: end.right.bases.clone(), up: last, down: 0 });
    }
    Ok(Assembly { circular, parts: parts.to_vec(), seq, features, junctions, warnings })
}

/// Which features a trim really takes away from the construct.
///
/// `region` is the stretch of `part`'s footprint the join dropped and `twin` is the same stretch of
/// the part on the other side of that junction, which holds the same bases. A dropped base that the
/// twin annotates with the same feature is still in the construct; one it does not annotate is
/// gone, and its feature's label comes back here so somebody is told.
fn really_lost(part: &Fragment, region: (usize, usize), twin: &Fragment, twin_region: (usize, usize)) -> BTreeSet<String> {
    let dropped = annotated(part, region.0, region.1);
    let held = annotated(twin, twin_region.0, twin_region.1);
    dropped.into_iter().filter(|(key, offsets)| !held.get(key).is_some_and(|there| offsets.is_subset(there))).map(|((_, label, _), _)| label).collect()
}

/// Which bases of `from..to` each of a part's features annotates, as offsets from `from`, keyed by
/// the feature's kind, label and strand. Two parts hold the same bases at a junction in the same
/// top-strand order, so the same offset means the same base in both.
fn annotated(part: &Fragment, from: usize, to: usize) -> BTreeMap<(String, String, bool), BTreeSet<usize>> {
    let mut out: BTreeMap<(String, String, bool), BTreeSet<usize>> = BTreeMap::new();
    for f in &part.source.features {
        for sp in f.location.spans.iter().filter(|sp| !sp.between) {
            let key = (f.kind.clone(), f.label(), sp.strand == Strand::Reverse);
            let bases = out.entry(key).or_default();
            for p in sp.start.max(from)..sp.end.min(to) {
                bases.insert(p.saturating_sub(from));
            }
        }
    }
    out.retain(|_, bases| !bases.is_empty());
    out
}

/// A part's features moved into the construct: cut to the bases the join kept, shifted by `shift`,
/// and trimmed with a partial mark where a join cut through one.
///
/// `drop_front` and `drop_back` are the bases the join removed from the two ends of the part's
/// footprint. The carry, shift and trim rule itself is [`carry_features`], which `pcr_record` and
/// `digest` already use; this only names the window and counts what changed (Ruling S3-R13). For a
/// part used turned round, flip it with [`Fragment::flipped`] first: that reverse-complements its
/// features already.
pub fn carry_part_features(part: &Fragment, drop_front: usize, drop_back: usize, shift: usize) -> (Vec<Feature>, Vec<EditWarning>) {
    let n = part.footprint.len();
    let keep = n.saturating_sub(drop_front).saturating_sub(drop_back);
    let window = Window::new(drop_front, keep, n, false);
    let mut features: Vec<Feature> = Vec::with_capacity(part.source.features.len());
    let mut warnings: Vec<EditWarning> = Vec::new();
    for f in &part.source.features {
        let note = |kind: WarningKind, message: String| EditWarning { feature: f.label(), kind, message };
        let before = bases_of(f);
        match carry_features(std::slice::from_ref(f), &window).pop() {
            None if f.location.verbatim.is_some() => {
                warnings.push(note(WarningKind::LocationNotUpdated, "its location is kept as text and cannot be moved into the construct".into()));
            }
            None => warnings.push(note(WarningKind::Removed, "the join kept none of its bases".into())),
            Some(mut carried) => {
                let after = bases_of(&carried);
                if after < before {
                    warnings.push(note(WarningKind::Trimmed, format!("the join cut {} bp from it", before.saturating_sub(after))));
                }
                for sp in &mut carried.location.spans {
                    sp.start = sp.start.saturating_add(shift);
                    sp.end = sp.end.saturating_add(shift);
                }
                features.push(carried);
            }
        }
    }
    (features, warnings)
}

/// How much of the sequence a feature claims: its bases, counting a span between two bases as one
/// so that losing it is still a change
fn bases_of(f: &Feature) -> usize {
    f.location.spans.iter().map(|sp| if sp.between { 1 } else { sp.end.saturating_sub(sp.start) }).sum()
}

/// The one arrangement that stands for every arrangement describing the same molecule: the
/// lexicographically smallest of every rotation of `parts` (a circle only) and of its flipped
/// reading.
///
/// The reduction is on the arrangement, never on the product sequence: two fragments with the same
/// bases and the same ends are still two different choices.
pub fn canonical(parts: &[Placed], circular: bool) -> Vec<Placed> {
    let mut best: Option<Vec<Placed>> = None;
    for list in [parts.to_vec(), flipped_reading(parts)] {
        let rotations = if circular { list.len().max(1) } else { 1 };
        for r in 0..rotations {
            let candidate: Vec<Placed> = list.iter().cycle().skip(r).take(list.len()).copied().collect();
            if best.as_ref().is_none_or(|b| candidate < *b) {
                best = Some(candidate);
            }
        }
    }
    best.unwrap_or_default()
}

/// The same arrangement read from the other end, on the other strand
fn flipped_reading(parts: &[Placed]) -> Vec<Placed> {
    parts.iter().rev().map(|p| Placed { fragment: p.fragment, reversed: !p.reversed }).collect()
}

/// Every arrangement of these fragments that fits, each fragment used at most once and either way
/// round.
///
/// A circle is returned whenever the two ends of a chain close, however many fragments are left
/// over: self-circularisation of a vector is a real product, and the one people are usually trying
/// to avoid. An open chain is returned only when nothing left over can be added to either end and
/// its own ends do not close, because ligase would have closed it.
///
/// Results are ordered: circles first, then more fragments used, then shorter, then the canonical
/// form, so an assembly number means the same thing twice. Over `max_assemblies` the search stops
/// and `more` is true — never an error.
pub fn ligate(fragments: &[Fragment], p: &LigateParams) -> Result<LigateOutcome, BioError> {
    if fragments.len() > MAX_LIGATE_INPUT {
        return Err(BioError::TooManyFragmentsToLigate { max: MAX_LIGATE_INPUT });
    }
    let ends: Vec<(End, End)> = fragments.iter().flat_map(|f| [(f.left.clone(), f.right.clone()), (f.right.flipped(), f.left.flipped())]).collect();
    let mut walk = Walk { ends, want: p.want_circular, max: p.max_assemblies, steps: 0, stopped: false, more: false, found: Vec::new() };
    let mut used = vec![false; fragments.len()];
    for seed in placements(fragments.len()) {
        if let Some(slot) = used.get_mut(seed.fragment) {
            *slot = true;
        }
        walk.extend(&mut vec![seed], &mut used);
        if let Some(slot) = used.get_mut(seed.fragment) {
            *slot = false;
        }
    }
    let mut assemblies: Vec<Assembly> = Vec::with_capacity(walk.found.len());
    for (parts, circular) in &walk.found {
        assemblies.push(join(fragments, parts, *circular)?);
    }
    assemblies
        .sort_by(|a, b| b.circular.cmp(&a.circular).then(b.parts.len().cmp(&a.parts.len())).then(a.seq.len().cmp(&b.seq.len())).then(a.parts.cmp(&b.parts)));
    // nothing found, and nothing left behind by the cap: say what stopped it
    let reason = (assemblies.is_empty() && !walk.more).then(|| why_nothing(fragments, &walk, p));
    Ok(LigateOutcome { assemblies, more: walk.more, reason, notices: Vec::new() })
}

/// Every fragment, both ways round
fn placements(count: usize) -> impl Iterator<Item = Placed> {
    (0..count).flat_map(|fragment| [Placed { fragment, reversed: false }, Placed { fragment, reversed: true }])
}

/// The walk: it holds the ends of every placement, so no footprint is copied while it searches
struct Walk {
    /// `(left, right)` per placement, indexed as `fragment * 2 + reversed`
    ends: Vec<(End, End)>,
    want: Option<bool>,
    max: usize,
    steps: usize,
    stopped: bool,
    more: bool,
    found: Vec<(Vec<Placed>, bool)>,
}

impl Walk {
    fn ends_of(&self, p: &Placed) -> Option<&(End, End)> {
        self.ends.get(p.fragment.saturating_mul(2).saturating_add(usize::from(p.reversed)))
    }

    fn left(&self, p: &Placed) -> Option<&End> {
        self.ends_of(p).map(|(left, _)| left)
    }

    fn right(&self, p: &Placed) -> Option<&End> {
        self.ends_of(p).map(|(_, right)| right)
    }

    /// Keep one complete arrangement, as its canonical form. Finding one past the cap is what makes
    /// `more` true: the cap is on the answer, not on the question.
    fn keep(&mut self, parts: &[Placed], circular: bool) {
        if self.want.is_some_and(|want| want != circular) {
            return;
        }
        let key = (canonical(parts, circular), circular);
        if self.found.contains(&key) {
            return;
        }
        if self.found.len() >= self.max {
            self.more = true;
            self.stopped = true;
            return;
        }
        self.found.push(key);
    }

    /// Extend `parts` to the right in every way that fits, keeping the arrangements that are
    /// complete. Every order of fragments is built left to right from its own first fragment, so
    /// extending one way round is enough.
    fn extend(&mut self, parts: &mut Vec<Placed>, used: &mut [bool]) {
        if self.stopped {
            return;
        }
        if self.steps >= MAX_LIGATE_STEPS {
            self.more = true;
            self.stopped = true;
            return;
        }
        self.steps = self.steps.saturating_add(1);
        let (Some(first), Some(last)) = (parts.first().copied(), parts.last().copied()) else { return };
        let (Some(open_left), Some(open_right)) = (self.left(&first).cloned(), self.right(&last).cloned()) else { return };
        let closes = ends_fit(&open_right, &open_left);
        if closes {
            self.keep(parts, true);
        }
        let free: Vec<Placed> = placements(used.len()).filter(|p| !used.get(p.fragment).copied().unwrap_or(true)).collect();
        let onto_right: Vec<Placed> = free.iter().copied().filter(|p| self.left(p).is_some_and(|left| ends_fit(&open_right, left))).collect();
        let onto_left = free.iter().any(|p| self.right(p).is_some_and(|right| ends_fit(right, &open_left)));
        if !closes && onto_right.is_empty() && !onto_left {
            self.keep(parts, false);
        }
        for next in onto_right {
            if let Some(slot) = used.get_mut(next.fragment) {
                *slot = true;
            }
            parts.push(next);
            self.extend(parts, used);
            parts.pop();
            if let Some(slot) = used.get_mut(next.fragment) {
                *slot = false;
            }
        }
    }
}

/// Why the search found nothing: the first fragment whose ends fit nothing, else the shape of the
/// question. Fragment numbers are 1-based, as the command API is.
fn why_nothing(fragments: &[Fragment], walk: &Walk, p: &LigateParams) -> String {
    if fragments.is_empty() {
        return "there are no fragments to join".into();
    }
    for (i, f) in fragments.iter().enumerate() {
        let fits_anything = placements(fragments.len()).filter(|o| o.fragment != i).any(|o| {
            let (Some(left), Some(right)) = (walk.left(&o), walk.right(&o)) else { return false };
            ends_fit(&f.right, left) || ends_fit(right, &f.left)
        });
        let itself = ends_fit(&f.right, &f.left);
        if !fits_anything && !itself {
            let number = i.saturating_add(1);
            return format!(
                "fragment {number} has no end that fits another: its left end is {}, its right end is {}",
                f.left.spoken(true),
                f.right.spoken(false)
            );
        }
    }
    match p.want_circular {
        Some(true) => "the fragments fit together, but no arrangement of them closes into a circle".into(),
        Some(false) => "every arrangement of these fragments closes into a circle; none stays open".into(),
        None => "no arrangement of these fragments fits".into(),
    }
}
