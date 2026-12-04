//! Fragments of double-stranded DNA and their cut ends (S3 spec §3.1).
//!
//! Every rule here is in **top-strand coordinates**, because that is what the rest of LifeCraft
//! holds. A fragment's [`Fragment::footprint`] is every base it covers on either strand, so it
//! holds the single-stranded bases of both its ends; [`Fragment::top_strand`] and
//! [`Fragment::bottom_strand`] give the two physical strands, whose lengths are what a gel
//! separates and what Biopython's `catalyse` returns.

use crate::BioError;
use crate::iupac::revcomp;
use bench_core::edit;
use bench_core::{Feature, Location, LocationOp, Record, Span, Strand, Topology};

/// Which strand sticks out at an end
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EndKind {
    Blunt,
    FivePrime,
    ThreePrime,
}

/// One end of a fragment. `bases` is the single-stranded part **read along the top strand, left to
/// right**, exactly as it appears in [`Fragment::footprint`] (case included); empty when `kind` is
/// `Blunt`. It is not the protruding strand's own 5′→3′ reading: [`End::spoken`] converts, and is
/// the only place that conversion lives.
///
/// `cut` is false for an end that is simply where a linear molecule stops: the two outer ends of a
/// linear digest and both ends of [`fragment_of_record`]. The UI needs it to say that end was not
/// cut; [`ends_fit`] ignores it, because a blunt end nobody cut ligates like any other blunt end.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct End {
    pub kind: EndKind,
    pub bases: Vec<u8>,
    pub cut: bool,
}

impl End {
    /// A blunt end an enzyme made
    pub fn blunt() -> End {
        End { kind: EndKind::Blunt, bases: Vec::new(), cut: true }
    }

    /// The end of a linear molecule that nobody cut
    pub fn record_end() -> End {
        End { kind: EndKind::Blunt, bases: Vec::new(), cut: false }
    }

    /// The end as a researcher writes it: `5′-AATT` or `3′-GTAC`, and `blunt` for a blunt end.
    /// `left` says which end of the fragment this is, because the protruding strand reads along
    /// the top strand for a 5′ overhang on the left and a 3′ overhang on the right, and against it
    /// for the other two.
    pub fn spoken(&self, left: bool) -> String {
        let mark = match self.kind {
            EndKind::Blunt => return "blunt".to_string(),
            EndKind::FivePrime => "5′",
            EndKind::ThreePrime => "3′",
        };
        let along_the_top = (self.kind == EndKind::FivePrime) == left;
        let bases = if along_the_top { self.bases.clone() } else { revcomp(&self.bases) };
        format!("{mark}-{}", String::from_utf8_lossy(&bases))
    }

    /// The same end seen from the other side of the molecule: the bases are reverse-complemented,
    /// the kind does not change (turning a molecule round does not turn a 5′ overhang into a 3′ one).
    pub fn flipped(&self) -> End {
        End { kind: self.kind, bases: revcomp(&self.bases), cut: self.cut }
    }
}

/// Two ends fit when they hold the same bases in the same place on the same strand: equal `kind`
/// and equal `bases`, whether or not an enzyme made them. Case does not matter, because a fragment keeps the case of its parent and a
/// lower-case parent must still ligate to an upper-case one.
pub fn ends_fit(a: &End, b: &End) -> bool {
    a.kind == b.kind && a.bases.eq_ignore_ascii_case(&b.bases)
}

/// Where a fragment came from, so history (§3.6) and feature carry-over work
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Source {
    /// The parent document's name
    pub record: String,
    /// The parent's rotation-independent fingerprint ([`crate::fingerprint`], §3.6), which
    /// [`crate::History::adopt`] keys a copied run of steps on. It is worked out once per parent
    /// record, not once per fragment (Ruling S3-R26). Empty only for a fragment nobody made from a
    /// record.
    pub fingerprint: String,
    /// 0-based, where the footprint starts on the parent's top strand
    pub start: usize,
    /// Footprint length; `start + len` may run past the end of a circular parent
    pub len: usize,
    /// The fragment was flipped before it was used
    pub reversed: bool,
    /// The parent's features, already cut to the footprint and shifted into its coordinates
    pub features: Vec<Feature>,
}

/// A double-stranded fragment.
///
/// `footprint` is every base the fragment covers on **either** strand, read along the top strand
/// 5′→3′, so it includes the single-stranded bases of both ends. Two fragments that meet at a
/// sticky end both hold that end's bases, so the footprints of a digest sum to more than the
/// record's length; [`Fragment::top_strand`] and [`Fragment::bottom_strand`] do sum to it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fragment {
    pub footprint: Vec<u8>,
    pub left: End,
    pub right: End,
    pub source: Source,
}

impl Fragment {
    /// The physical top strand: the footprint without the bases at any end where the bottom strand
    /// is the one that sticks out — a 3′ overhang on the left, a 5′ overhang on the right.
    pub fn top_strand(&self) -> &[u8] {
        let (from, to) = self.strand_window(EndKind::ThreePrime, EndKind::FivePrime);
        self.footprint.get(from..to).unwrap_or_default()
    }

    /// The physical bottom strand, 5′→3′ (so reverse-complemented): the footprint without the
    /// bases at any end where the top strand sticks out — a 5′ overhang on the left, a 3′ overhang
    /// on the right.
    pub fn bottom_strand(&self) -> Vec<u8> {
        let (from, to) = self.strand_window(EndKind::FivePrime, EndKind::ThreePrime);
        revcomp(self.footprint.get(from..to).unwrap_or_default())
    }

    /// The part of the footprint one strand covers: the ends of the named kinds belong to the
    /// other strand and are dropped.
    fn strand_window(&self, drop_left: EndKind, drop_right: EndKind) -> (usize, usize) {
        let from = if self.left.kind == drop_left { self.left.bases.len() } else { 0 };
        let to = self.footprint.len().saturating_sub(if self.right.kind == drop_right { self.right.bases.len() } else { 0 });
        (from.min(to), to)
    }

    /// The footprint length. What the UI shows and what a gel migrates on is `top_strand().len()`.
    pub fn len(&self) -> usize {
        self.footprint.len()
    }

    pub fn is_empty(&self) -> bool {
        self.footprint.is_empty()
    }

    /// The same molecule turned round: the footprint and every feature are reverse-complemented,
    /// the two ends swap and each one's bases are reverse-complemented, and `source.reversed`
    /// flips. Flipping twice gives the fragment back.
    pub fn flipped(&self) -> Fragment {
        let footprint = revcomp(&self.footprint);
        let mut scratch = Record { seq: footprint.clone(), features: self.source.features.clone(), ..Record::default() };
        // the whole sequence, which `reverse_complement` never refuses
        let _ = edit::reverse_complement(&mut scratch, None);
        Fragment {
            footprint,
            left: self.right.flipped(),
            right: self.left.flipped(),
            source: Source { reversed: !self.source.reversed, features: scratch.features, ..self.source.clone() },
        }
    }
}

/// A linear record as one fragment with two blunt ends. A **circular record has no ends**, so it is
/// not a fragment: an uncut plasmid cannot be ligated into a construct, and saying it could is the
/// mistake this error exists to stop.
pub fn fragment_of_record(rec: &Record) -> Result<Fragment, BioError> {
    if rec.topology == Topology::Circular {
        return Err(BioError::CircularHasNoEnds);
    }
    Ok(Fragment {
        footprint: rec.seq.clone(),
        left: End::record_end(),
        right: End::record_end(),
        source: Source {
            record: rec.name.clone(),
            fingerprint: crate::history::fingerprint(&rec.seq, rec.topology),
            start: 0,
            len: rec.seq.len(),
            reversed: false,
            features: rec.features.clone(),
        },
    })
}

/// The window of a parent record a footprint covers: `len` bases from `start`, around the origin of
/// a circle. Only the first `n` of them are distinct bases, so features are carried into the first
/// `n`; a circle cut once holds its overhang's bases twice and the second copy carries none.
pub(crate) struct Window {
    pub start: usize,
    pub n: usize,
    pub circular: bool,
    /// Distinct bases covered: `len`, capped at the record's length
    m: usize,
}

impl Window {
    pub fn new(start: usize, len: usize, n: usize, circular: bool) -> Window {
        Window { start, n, circular, m: len.min(n) }
    }

    /// The parent stretches the window covers, each with the local coordinate of its first base
    fn chunks(&self) -> [(usize, usize, usize); 2] {
        let end = self.start.saturating_add(self.m);
        if end <= self.n {
            [(self.start, end, 0), (0, 0, 0)]
        } else {
            [(self.start, self.n, 0), (0, end.saturating_sub(self.n), self.n.saturating_sub(self.start))]
        }
    }

    /// The local coordinate of parent base `p`, if the window covers it
    fn local(&self, p: usize) -> Option<usize> {
        self.chunks().iter().find(|&&(a, b, _)| a < b && (a..b).contains(&p)).map(|&(a, _, offset)| p.saturating_sub(a).saturating_add(offset))
    }

    /// The parent base before the window's first one, if there is one
    fn before(&self) -> Option<usize> {
        match self.start {
            0 if self.circular => self.n.checked_sub(1),
            0 => None,
            s => Some(s - 1),
        }
    }

    /// The parent base after the window's last one, if there is one
    fn after(&self) -> Option<usize> {
        let end = self.start.saturating_add(self.m);
        if end < self.n {
            Some(end)
        } else if self.circular && self.n > 0 {
            Some(end % self.n)
        } else {
            None
        }
    }
}

/// `rec`'s features cut to the window and shifted into its coordinates: a feature inside is carried
/// as it is, one that runs on past an end of the window is trimmed and the cut end is marked `<` or
/// `>` (the rule `pcr_record` uses), one outside is dropped. A feature whose location is kept as
/// text cannot be moved and is dropped.
pub(crate) fn carry_features(features: &[Feature], w: &Window) -> Vec<Feature> {
    if w.n == 0 {
        return Vec::new();
    }
    let mut out = Vec::new();
    for f in features {
        if f.location.verbatim.is_some() {
            continue;
        }
        let mut spans: Vec<Span> = f.location.spans.iter().flat_map(|sp| carry_span(sp, w)).collect();
        if spans.is_empty() {
            continue;
        }
        if f.location.op != LocationOp::Order {
            spans = joined(spans);
        }
        let op = match (spans.len(), f.location.op) {
            (0 | 1, _) => LocationOp::Single,
            (_, LocationOp::Order) => LocationOp::Order,
            _ => LocationOp::Join,
        };
        out.push(Feature { kind: f.kind.clone(), location: Location { spans, op, verbatim: None }, qualifiers: f.qualifiers.clone() });
    }
    out
}

/// Pieces of a `join()` that have become one stretch of the fragment are written as one piece: a
/// feature that ran across the parent's origin inside a fragment that runs across it too is no
/// longer split, which is what `set_origin` and `pcr_record` do with such a feature.
fn joined(spans: Vec<Span>) -> Vec<Span> {
    let mut out: Vec<Span> = Vec::with_capacity(spans.len());
    for sp in spans {
        match out.last_mut() {
            Some(last) if !last.between && !sp.between && last.strand == sp.strand && last.end == sp.start => {
                last.end = sp.end;
                last.partial_end = sp.partial_end;
            }
            Some(last) if !last.between && !sp.between && last.strand == sp.strand && sp.end == last.start => {
                last.start = sp.start;
                last.partial_start = sp.partial_start;
            }
            _ => out.push(sp),
        }
    }
    out
}

/// One span cut to the window, in the window's coordinates: nothing, one piece, or (when the window
/// runs across the origin and the span covers both of its ends) two pieces.
fn carry_span(sp: &Span, w: &Window) -> Vec<Span> {
    if sp.between {
        return w.local(sp.start).map(|p| Span { start: p, end: p, ..*sp }).into_iter().collect();
    }
    let holds = |p: usize| sp.start <= p && p < sp.end;
    let cut_at_start = w.before().is_some_and(|p| holds(p) && holds(w.start));
    let last = w.start.saturating_add(w.m).saturating_sub(1) % w.n.max(1);
    let cut_at_end = w.after().is_some_and(|p| holds(p) && holds(last));
    // the pieces of the span inside the window: where each one starts on the parent, and where it
    // lies in the window
    let mut pieces: Vec<(usize, usize, usize)> = w
        .chunks()
        .iter()
        .filter(|&&(a, b, _)| a < b)
        .filter_map(|&(a, b, offset)| {
            let (from, to) = (sp.start.max(a), sp.end.min(b));
            (from < to).then(|| (from, from.saturating_sub(a).saturating_add(offset), to.saturating_sub(a).saturating_add(offset)))
        })
        .collect();
    // biological order: along the parent's top strand for a forward span, against it for a reverse
    // one. A window across the origin holds the higher parent coordinates *first*, so this is not
    // the order of the window's own coordinates.
    pieces.sort_unstable();
    if sp.strand == Strand::Reverse {
        pieces.reverse();
    }
    let out: Vec<Span> = pieces
        .into_iter()
        .map(|(parent, from, to)| Span {
            start: from,
            end: to,
            // the span's own partial marks belong to the pieces that hold its own two ends
            partial_start: (sp.partial_start && parent == sp.start) || (from == 0 && cut_at_start),
            partial_end: (sp.partial_end && to.saturating_sub(from) == sp.end.saturating_sub(parent)) || (to == w.m && cut_at_end),
            ..*sp
        })
        .collect();
    // two pieces that meet in the window are one stretch of the fragment
    joined(out)
}

/// `len` bases of `seq` from `start`, around the origin when the window runs past the end
pub(crate) fn window_bases(seq: &[u8], start: usize, len: usize) -> Vec<u8> {
    let n = seq.len();
    if n == 0 {
        return Vec::new();
    }
    (0..len).filter_map(|k| seq.get(start.saturating_add(k) % n).copied()).collect()
}
