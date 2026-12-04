//! Sequence edits that keep features right (spec §5.3).
//!
//! - An insertion strictly inside a feature grows it; one at a feature's edge moves it or leaves it.
//! - A deletion that covers a whole feature removes it, one that covers a whole `join()` piece
//!   removes that piece, and one that covers part of a feature trims it.
//! - A replacement is a deletion followed by an insertion. When every replaced base belonged to a
//!   feature, the new bases belong to it too, so a substitution at a feature's first or last base
//!   keeps the feature whole.
//! - A reverse complement of a range moves the features (and `join()` pieces) fully inside it,
//!   flipped to the other strand; pieces that cross its edge are trimmed to the part outside it.
//!   A feature with only some pieces inside keeps them all (nothing is lost), with a warning.
//! - A CDS whose length changes by an amount that isn't a multiple of 3 gets a frame-shift warning.
//!
//! Every change to a feature comes back as an [`EditWarning`], and every edit names each feature
//! whose location is kept as text (`verbatim`) and so could not be moved. A primer
//! (`primer_bind`) whose bases changed gets a [`WarningKind::PrimerChanged`] as well: the oligo
//! ordered for it no longer matches (Ruling S2-R10). Qualifiers are never
//! rewritten: a CDS whose bases changed says that its `/translation` is out of date.
//!
//! Positions are 0-based and half-open. On a circular record a [`Range`] with `start > end` runs
//! across the origin. A refused edit (an `Err`) leaves the record as it was.

use crate::{CoreError, Feature, Location, LocationOp, Record, Span, Strand, Topology};

/// A stretch of the sequence, 0-based half-open. On a circular record `start > end` runs across
/// the origin: `start..len` then `0..end`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Range {
    pub start: usize,
    pub end: usize,
}

/// What an edit did to a feature
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum WarningKind {
    /// Bases were added inside it
    Grown,
    /// Some of its bases were deleted or replaced
    Trimmed,
    /// The edit covered all of it; it is gone
    Removed,
    /// The edit covered whole pieces of its `join()` (or `order()`); they are gone
    PartRemoved,
    /// A CDS whose length changed by an amount that isn't a multiple of 3
    FrameShift,
    /// Its location could not be moved with the edit (kept as text, or a site split by an insertion)
    LocationNotUpdated,
    /// Some of its pieces lay inside a reverse-complemented range and moved, flipped, to the other
    /// strand while the rest stayed: it now reads partly from the other strand
    PartReversed,
    /// A primer (`primer_bind`) whose bases changed: the oligo ordered for it no longer matches
    PrimerChanged,
}

/// The feature key of a primer
const PRIMER_KEY: &str = "primer_bind";

/// One change to one feature, for the command's `warnings` list
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditWarning {
    /// The feature's label ([`Feature::label`])
    pub feature: String,
    pub kind: WarningKind,
    pub message: String,
}

/// Insert `bases` before position `at` (`at == len` appends). On a circular record the end is the
/// origin, so `at == len` is the same as `at == 0`: the bases go at the start.
pub fn insert(rec: &mut Record, at: usize, bases: &[u8]) -> Result<Vec<EditWarning>, CoreError> {
    let len = rec.seq.len();
    if at > len {
        return Err(bad(format!("position {at} is past the end of the {len} bp sequence")));
    }
    check_bases(bases)?;
    if bases.is_empty() {
        return Ok(Vec::new());
    }
    len.checked_add(bases.len()).ok_or_else(|| bad("the sequence would be too long"))?;
    let circular = rec.topology == Topology::Circular;
    let p = if circular && at == len { 0 } else { at };
    let mut tracks = tracks(rec);
    splice(&mut rec.seq, p, p, bases)?;
    put(&mut rec.features, &mut tracks, Put { p, n: bases.len(), circular, len_before: len, covered: None });
    let what = if p == 0 { format!("inserting {} bp at the start", bases.len()) } else { format!("inserting {} bp after base {p}", bases.len()) };
    Ok(finish(rec, tracks, &what))
}

/// Delete the bases in `range`
pub fn delete(rec: &mut Record, range: Range) -> Result<Vec<EditWarning>, CoreError> {
    let Some(region) = region(rec, range)? else {
        return Ok(Vec::new());
    };
    let len = rec.seq.len();
    let mut tracks = tracks(rec);
    match region {
        Region::Plain(a, b) => {
            splice(&mut rec.seq, a, b, &[])?;
            cut(&mut rec.features, &mut tracks, a, b);
        }
        Region::Wrap(a, b) => {
            rec.seq = rec.seq.get(b..a).ok_or_else(|| bad("range outside the sequence"))?.to_vec();
            cut(&mut rec.features, &mut tracks, a, len);
            cut(&mut rec.features, &mut tracks, 0, b);
        }
    }
    Ok(finish(rec, tracks, &format!("deleting {}", shown(range))))
}

/// Replace the bases in `range` with `bases`: a deletion followed by an insertion where the range
/// was. An empty range is an insertion at `range.start`; no bases is a deletion.
pub fn replace(rec: &mut Record, range: Range, bases: &[u8]) -> Result<Vec<EditWarning>, CoreError> {
    check_bases(bases)?;
    let Some(region) = region(rec, range)? else {
        return insert(rec, range.start, bases);
    };
    if bases.is_empty() {
        return delete(rec, range);
    }
    let len = rec.seq.len();
    let parts: Vec<(usize, usize)> = match region {
        Region::Plain(a, b) => vec![(a, b)],
        Region::Wrap(a, b) => vec![(a, len), (0, b)],
    };
    let removed = parts.iter().fold(0usize, |n, (a, b)| n.saturating_add(b.saturating_sub(*a)));
    len.saturating_sub(removed).checked_add(bases.len()).ok_or_else(|| bad("the sequence would be too long"))?;
    let covered: Vec<bool> = rec.features.iter().map(|f| covers(f, &parts)).collect();
    let mut tracks = tracks(rec);
    let p = match region {
        Region::Plain(a, b) => {
            splice(&mut rec.seq, a, b, bases)?;
            cut(&mut rec.features, &mut tracks, a, b);
            a
        }
        Region::Wrap(a, b) => {
            let kept = rec.seq.get(b..a).ok_or_else(|| bad("range outside the sequence"))?;
            rec.seq = bases.iter().chain(kept).copied().collect();
            cut(&mut rec.features, &mut tracks, a, len);
            cut(&mut rec.features, &mut tracks, 0, b);
            0
        }
    };
    let circular = rec.topology == Topology::Circular;
    put(&mut rec.features, &mut tracks, Put { p, n: bases.len(), circular, len_before: len.saturating_sub(removed), covered: Some(&covered) });
    Ok(finish(rec, tracks, &format!("replacing {} with {} bp", shown(range), bases.len())))
}

/// Reverse-complement the whole sequence (`None`) or one range of it. Features fully inside move
/// with their bases to the other strand; pieces that cross the range's edge are trimmed to the
/// part outside it. A `join()` with only some pieces inside keeps them all, the inside ones
/// flipped, and gets a [`WarningKind::PartReversed`] warning.
pub fn reverse_complement(rec: &mut Record, range: Option<Range>) -> Result<Vec<EditWarning>, CoreError> {
    let len = rec.seq.len();
    let region = match range {
        None if len == 0 => return Ok(Vec::new()),
        None => Region::Plain(0, len),
        Some(r) => match region(rec, r)? {
            None => return Ok(Vec::new()),
            Some(region) => region,
        },
    };
    let mut tracks = tracks(rec);
    let what = match region {
        Region::Plain(0, b) if b == len => "reverse-complementing the whole sequence".to_string(),
        Region::Plain(a, b) | Region::Wrap(a, b) => format!("reverse-complementing {}", shown(Range { start: a, end: b })),
    };
    match region {
        Region::Plain(a, b) => flip(rec, &mut tracks, a, b),
        Region::Wrap(a, b) => {
            // trim what crosses the range's edges, turn the range so it starts at 0, flip it, turn back
            let l = len.saturating_sub(a).saturating_add(b);
            trim_to_outside(rec, &mut tracks, a, b);
            rotate(rec, a, true, |_| true);
            flip(rec, &mut tracks, 0, l);
            rotate(rec, len.saturating_sub(a), false, |_| true);
        }
    }
    Ok(finish(rec, tracks, &what))
}

/// Make base `at` the first base of a circular record. Features across the new origin become a
/// `join()` of the end and the start; a `join()` that only crossed the old origin becomes one range.
/// A feature covering the whole circle keeps its first base too (it becomes a `join()` across the
/// origin), except a `source`, which stays `1..len`: it describes the whole molecule, not a start.
///
/// Returns warnings (where the brief planned `()`): a feature whose location is kept as text can't
/// be moved, and the user must hear about it.
pub fn set_origin(rec: &mut Record, at: usize) -> Result<Vec<EditWarning>, CoreError> {
    if rec.topology != Topology::Circular {
        return Err(bad("only a circular sequence has an origin to move"));
    }
    let len = rec.seq.len();
    if at > len {
        return Err(bad(format!("position {at} is past the end of the {len} bp sequence")));
    }
    if at == 0 || at == len {
        return Ok(Vec::new());
    }
    let tracks = tracks(rec);
    rotate(rec, at, true, |f| f.kind == "source");
    Ok(finish(rec, tracks, &format!("moving the origin to base {}", at.saturating_add(1))))
}

/// Make the record linear or circular. Coordinates don't change: a feature across the origin stays
/// a `join()` of the end and the start, which on a linear molecule is two separate pieces, so it
/// gets a warning.
pub fn set_topology(rec: &mut Record, t: Topology) -> Vec<EditWarning> {
    if rec.topology == t {
        return Vec::new();
    }
    rec.topology = t;
    if t == Topology::Circular {
        return Vec::new();
    }
    let len = rec.seq.len();
    rec.features
        .iter()
        .filter(|f| f.location.verbatim.is_none() && f.location.op == LocationOp::Join)
        .filter(|f| f.location.spans.windows(2).any(|w| matches!(w, [p, c] if junction(p, c, len).is_some())))
        .map(|f| EditWarning {
            feature: f.label(),
            kind: WarningKind::LocationNotUpdated,
            message: format!(
                "making the sequence linear: it ran across the origin, so it is kept as {}, from the end of the sequence to its start",
                f.location.to_genbank()
            ),
        })
        .collect()
}

// ---------------------------------------------------------------------------------------------

fn bad(msg: impl Into<String>) -> CoreError {
    CoreError::Edit { msg: msg.into() }
}

/// IUPAC DNA codes (and RNA's U), either case, and the gap mark
fn check_bases(bases: &[u8]) -> Result<(), CoreError> {
    const OK: &[u8] = b"ACGTURYSWKMBDHVN-";
    match bases.iter().enumerate().find(|(_, b)| !OK.contains(&b.to_ascii_uppercase())) {
        Some((i, b)) => Err(bad(format!("{:?} (character {}) is not a DNA base; use IUPAC codes or -", char::from(*b), i.saturating_add(1)))),
        None => Ok(()),
    }
}

/// The IUPAC complement, case kept (`N`, `S`, `W`, `-` pair with themselves)
fn complement(b: u8) -> u8 {
    let c = match b.to_ascii_uppercase() {
        b'A' => b'T',
        b'T' | b'U' => b'A',
        b'C' => b'G',
        b'G' => b'C',
        b'R' => b'Y',
        b'Y' => b'R',
        b'K' => b'M',
        b'M' => b'K',
        b'B' => b'V',
        b'V' => b'B',
        b'D' => b'H',
        b'H' => b'D',
        _ => return b,
    };
    if b.is_ascii_lowercase() { c.to_ascii_lowercase() } else { c }
}

/// 1-based inclusive, as users read positions
fn shown(r: Range) -> String {
    format!("{}..{}", r.start.saturating_add(1), r.end)
}

fn splice(seq: &mut Vec<u8>, a: usize, b: usize, with: &[u8]) -> Result<(), CoreError> {
    if a > b || b > seq.len() {
        return Err(bad("range outside the sequence"));
    }
    drop(seq.splice(a..b, with.iter().copied()));
    Ok(())
}

/// A non-empty range checked against the record: `Plain(a, b)` with `a < b`, or `Wrap(a, b)`
/// across the origin of a circular record with `0 < b < a < len`
#[derive(Debug, Clone, Copy)]
enum Region {
    Plain(usize, usize),
    Wrap(usize, usize),
}

fn region(rec: &Record, r: Range) -> Result<Option<Region>, CoreError> {
    let len = rec.seq.len();
    if r.start > len || r.end > len {
        return Err(bad(format!("range {} is outside the {len} bp sequence", shown(r))));
    }
    if r.start == r.end {
        return Ok(None);
    }
    if r.start < r.end {
        return Ok(Some(Region::Plain(r.start, r.end)));
    }
    if rec.topology != Topology::Circular {
        return Err(bad(format!("range {} runs backwards; only a circular sequence can run across the origin", shown(r))));
    }
    Ok(match (r.start == len, r.end == 0) {
        (true, true) => None,
        (true, false) => Some(Region::Plain(0, r.end)),
        (false, true) => Some(Region::Plain(r.start, len)),
        (false, false) => Some(Region::Wrap(r.start, r.end)),
    })
}

/// What one edit did to one feature, summed over its steps
#[derive(Debug, Default)]
struct Track {
    spans_before: usize,
    /// bases cut from pieces that are still there
    lost: usize,
    gained: usize,
    pieces: usize,
    piece_bases: usize,
    removed: bool,
    notes: Vec<(WarningKind, String)>,
    /// a primer's bases before the edit, 5′→3′ on its strand
    primer: Option<Vec<u8>>,
}

/// Taken before the edit touches the record
fn tracks(rec: &Record) -> Vec<Track> {
    rec.features.iter().map(|f| Track { spans_before: f.location.spans.len(), primer: primer_bases(&rec.seq, f), ..Track::default() }).collect()
}

/// A primer's bases 5′→3′ on its strand (pieces in the order listed, each read on its own strand),
/// uppercase. `None` for anything but a movable `primer_bind` inside the sequence.
fn primer_bases(seq: &[u8], f: &Feature) -> Option<Vec<u8>> {
    if f.kind != PRIMER_KEY || !movable(f) {
        return None;
    }
    let mut out = Vec::new();
    for sp in f.location.spans.iter().filter(|sp| !sp.between) {
        let part = seq.get(sp.start..sp.end)?;
        match sp.strand {
            Strand::Forward => out.extend(part.iter().map(u8::to_ascii_uppercase)),
            Strand::Reverse => out.extend(part.iter().rev().map(|&b| complement(b).to_ascii_uppercase())),
        }
    }
    Some(out)
}

fn movable(f: &Feature) -> bool {
    f.location.verbatim.is_none() && !f.location.spans.is_empty()
}

/// Does the feature hold every base of `parts`? For a `join()` the pieces together may cover them
/// (pieces that touch, or the two sides of the origin); otherwise one piece must hold each part.
fn covers(f: &Feature, parts: &[(usize, usize)]) -> bool {
    if !movable(f) {
        return false;
    }
    let spans = &f.location.spans;
    parts.iter().all(|&(a, b)| {
        if f.location.op != LocationOp::Join {
            return spans.iter().any(|s| !s.between && s.start <= a && b <= s.end);
        }
        let mut pieces: Vec<(usize, usize)> = spans.iter().filter(|s| !s.between && s.start < b && s.end > a).map(|s| (s.start.max(a), s.end.min(b))).collect();
        pieces.sort_unstable();
        let mut reached = a;
        for (s, e) in pieces {
            if s > reached {
                return false;
            }
            reached = reached.max(e);
        }
        reached >= b
    })
}

/// Delete bases `a..b` (`a < b`) from every feature's pieces
fn cut(features: &mut [Feature], tracks: &mut [Track], a: usize, b: usize) {
    let d = b.saturating_sub(a);
    for (f, t) in features.iter_mut().zip(tracks.iter_mut()) {
        if !movable(f) {
            continue;
        }
        let mut kept = Vec::with_capacity(f.location.spans.len());
        for sp in std::mem::take(&mut f.location.spans) {
            let (s, e) = (sp.start, sp.end);
            if sp.between {
                // the site sits between bases s-1 and s
                let left = a < s && s <= b;
                let right = a <= s && s < b;
                if left && right {
                    t.pieces = t.pieces.saturating_add(1);
                } else if left || right {
                    t.notes.push((WarningKind::Trimmed, "the base on one side of its site was deleted; the site is kept where the bases now meet".into()));
                    kept.push(Span { start: a, end: a, ..sp });
                } else if s > b {
                    kept.push(Span { start: s.saturating_sub(d), end: e.saturating_sub(d), ..sp });
                } else {
                    kept.push(sp);
                }
            } else if e <= a {
                kept.push(sp);
            } else if s >= b {
                kept.push(Span { start: s.saturating_sub(d), end: e.saturating_sub(d), ..sp });
            } else if a <= s && e <= b {
                t.pieces = t.pieces.saturating_add(1);
                t.piece_bases = t.piece_bases.saturating_add(e.saturating_sub(s));
            } else {
                t.lost = t.lost.saturating_add(e.min(b).saturating_sub(s.max(a)));
                let end = if e > b { e.saturating_sub(d) } else { a };
                kept.push(Span { start: s.min(a), end, ..sp });
            }
        }
        if kept.is_empty() {
            t.removed = true;
        }
        f.location.spans = kept;
    }
}

struct Put<'a> {
    /// insert before this position
    p: usize,
    n: usize,
    circular: bool,
    /// sequence length before the insertion
    len_before: usize,
    /// for a replacement: which features held every replaced base
    covered: Option<&'a [bool]>,
}

/// Insert `n` bases at `p` into every feature's pieces
fn put(features: &mut [Feature], tracks: &mut [Track], ins: Put<'_>) {
    let Put { p, n, circular, len_before, covered } = ins;
    for (i, (f, t)) in features.iter_mut().zip(tracks.iter_mut()).enumerate() {
        if !movable(f) || t.removed {
            continue;
        }
        let join = f.location.op == LocationOp::Join;
        let spans = &f.location.spans;
        let real = |s: &Span| !s.between && s.start < s.end;
        let mut grow: Vec<bool> = spans.iter().map(|s| real(s) && s.start < p && p < s.end).collect();
        if !grow.contains(&true) {
            let target = match covered {
                // a replacement: the new bases take the place of bases this feature held
                Some(c) if c.get(i).copied().unwrap_or(false) => {
                    spans.iter().position(|s| real(s) && s.start == p).or_else(|| spans.iter().position(|s| real(s) && s.end == p))
                }
                Some(_) => None,
                // an insertion where two pieces of a join meet (on a circle, also the end and the
                // start), or at the origin of a feature that covers the whole circle
                None => spans.iter().enumerate().position(|(k, s)| {
                    let ends_here = |o: &Span| real(o) && (o.end == p || (circular && p == 0 && o.end == len_before));
                    real(s)
                        && s.start == p
                        && ((circular && p == 0 && s.end == len_before) || (join && spans.iter().enumerate().any(|(j, o)| j != k && ends_here(o))))
                }),
            };
            if let Some(k) = target.and_then(|k| grow.get_mut(k)) {
                *k = true;
            }
        }
        let mut split_site = false;
        for (sp, g) in f.location.spans.iter_mut().zip(grow) {
            if g {
                sp.end = sp.end.saturating_add(n);
                t.gained = t.gained.saturating_add(n);
            } else if sp.between {
                if sp.start > p {
                    sp.start = sp.start.saturating_add(n);
                    sp.end = sp.start;
                } else if sp.start == p {
                    split_site = true;
                }
            } else if sp.start >= p {
                sp.start = sp.start.saturating_add(n);
                sp.end = sp.end.saturating_add(n);
            }
        }
        if split_site {
            t.notes.push((
                WarningKind::LocationNotUpdated,
                "the bases went in at its site, between the two bases it marks; it is kept before the new bases".into(),
            ));
        }
    }
}

/// A piece moved with its bases when `a..b` is reverse-complemented
fn mirrored(sp: Span, a: usize, b: usize) -> Span {
    let m = a.saturating_add(b);
    let strand = match sp.strand {
        Strand::Forward => Strand::Reverse,
        Strand::Reverse => Strand::Forward,
    };
    Span {
        start: m.saturating_sub(sp.end),
        end: m.saturating_sub(sp.start),
        strand,
        partial_start: sp.partial_end,
        partial_end: sp.partial_start,
        between: sp.between,
    }
}

/// Reverse-complement `a..b` (`a < b <= len`, no wrap): the bases, the pieces inside it flipped,
/// pieces across its edges trimmed to the outside part, pieces around it kept whole
fn flip(rec: &mut Record, tracks: &mut [Track], a: usize, b: usize) {
    if let Some(part) = rec.seq.get_mut(a..b) {
        part.reverse();
        for x in part.iter_mut() {
            *x = complement(*x);
        }
    }
    let l = b.saturating_sub(a);
    for (f, t) in rec.features.iter_mut().zip(tracks.iter_mut()) {
        if !movable(f) {
            continue;
        }
        let (mut moved, mut stayed) = (0usize, 0usize);
        for sp in f.location.spans.iter_mut() {
            let (s, e) = (sp.start, sp.end);
            if sp.between {
                if a < s && s < b {
                    *sp = mirrored(*sp, a, b);
                    moved = moved.saturating_add(1);
                } else {
                    stayed = stayed.saturating_add(1);
                    if s == a || s == b {
                        t.notes.push((WarningKind::Trimmed, "the base on one side of its site was reverse-complemented; the site stays where it was".into()));
                    }
                }
            } else if s >= e {
                // an empty piece
            } else if e <= a || s >= b {
                stayed = stayed.saturating_add(1);
            } else if a <= s && e <= b {
                *sp = mirrored(*sp, a, b);
                moved = moved.saturating_add(1);
            } else if s <= a && b <= e {
                stayed = stayed.saturating_add(1);
                // around the range: kept whole, its bases inside the range replaced
                t.lost = t.lost.saturating_add(l);
                t.gained = t.gained.saturating_add(l);
            } else if s < a {
                stayed = stayed.saturating_add(1);
                t.lost = t.lost.saturating_add(e.saturating_sub(a));
                sp.end = a;
            } else {
                stayed = stayed.saturating_add(1);
                t.lost = t.lost.saturating_add(b.saturating_sub(s));
                sp.start = b;
            }
        }
        if moved > 0 && stayed > 0 {
            let total = moved.saturating_add(stayed);
            let label = f.label();
            t.notes.push((WarningKind::PartReversed, format!("part of {label} was reverse-complemented: {moved} of its {total} pieces lay inside the range and moved to the other strand, the rest stayed where they were")));
        }
    }
}

/// Before reverse-complementing `a..len` + `0..b` across the origin: trim every piece that
/// crosses the range's edges to the part outside it. Pieces fully inside, and a piece covering the
/// whole circle, are left for [`flip`] (after the turn they are inside or around its range).
fn trim_to_outside(rec: &mut Record, tracks: &mut [Track], a: usize, b: usize) {
    let len = rec.seq.len();
    let overlap = |s: usize, e: usize, x: usize, y: usize| e.min(y).saturating_sub(s.max(x));
    for (f, t) in rec.features.iter_mut().zip(tracks.iter_mut()) {
        if !movable(f) {
            continue;
        }
        for sp in f.location.spans.iter_mut().filter(|s| !s.between) {
            let (s, e) = (sp.start, sp.end);
            let inside = overlap(s, e, a, len).saturating_add(overlap(s, e, 0, b));
            if inside == 0 || inside == e.saturating_sub(s) || (s == 0 && e == len) {
                continue;
            }
            t.lost = t.lost.saturating_add(inside);
            sp.start = s.max(b);
            sp.end = e.min(a);
        }
    }
}

/// Two pieces of a join that meet at the origin of a circle of `len` bases, as one piece that runs
/// past `len` (5' to 3': the end then the start on the forward strand, the start then the end on
/// the reverse strand)
fn junction(prev: &Span, cur: &Span, len: usize) -> Option<Span> {
    if prev.between || cur.between || prev.strand != cur.strand || prev.start >= prev.end || cur.start >= cur.end {
        return None;
    }
    let (low, high) = match prev.strand {
        Strand::Forward => (prev, cur),
        Strand::Reverse => (cur, prev),
    };
    // `low` runs to the end of the sequence, `high` on from base 1, and they don't overlap
    if low.end != len || high.start != 0 || low.partial_end || high.partial_start || high.end > low.start {
        return None;
    }
    Some(Span { start: low.start, end: len.saturating_add(high.end), partial_start: low.partial_start, partial_end: high.partial_end, ..*prev })
}

/// Turn the circle so position `k` (`0 < k < len`) becomes 0. With `merge`, join pieces that
/// met at the old origin become one piece first. A piece across the new origin is split in two,
/// and so is a piece covering the whole circle unless `keep_whole` says its feature keeps `1..len`.
fn rotate(rec: &mut Record, k: usize, merge: bool, keep_whole: impl Fn(&Feature) -> bool) {
    let len = rec.seq.len();
    if k == 0 || k >= len {
        return;
    }
    rec.seq.rotate_left(k);
    let moved = |x: usize| if x >= k { x.saturating_sub(k) } else { x.saturating_add(len).saturating_sub(k) };
    for f in rec.features.iter_mut().filter(|f| f.location.verbatim.is_none()) {
        let keep = keep_whole(f);
        let before = f.location.spans.len();
        let mut spans: Vec<Span> = Vec::with_capacity(before.saturating_add(1));
        for sp in std::mem::take(&mut f.location.spans) {
            match spans.last_mut() {
                Some(prev) if merge && f.location.op == LocationOp::Join => match junction(prev, &sp, len) {
                    Some(m) => *prev = m,
                    None => spans.push(sp),
                },
                _ => spans.push(sp),
            }
        }
        let mut out = Vec::with_capacity(spans.len().saturating_add(1));
        for sp in spans {
            if sp.between {
                let at = moved(sp.start);
                out.push(Span { start: at, end: at, ..sp });
                continue;
            }
            if keep && sp.start == 0 && sp.end == len {
                out.push(sp);
                continue;
            }
            let start = moved(sp.start);
            let end = start.saturating_add(sp.end.saturating_sub(sp.start));
            if end <= len {
                out.push(Span { start, end, ..sp });
                continue;
            }
            let high = Span { start, end: len, partial_end: false, ..sp };
            let low = Span { start: 0, end: end.saturating_sub(len), partial_start: false, ..sp };
            match sp.strand {
                Strand::Forward => out.extend([high, low]),
                Strand::Reverse => out.extend([low, high]),
            }
        }
        if out.len() == 1 && before > 1 {
            f.location.op = LocationOp::Single;
        } else if out.len() > 1 && f.location.op == LocationOp::Single {
            f.location.op = LocationOp::Join;
        }
        f.location.spans = out;
    }
}

/// Tidy the locations an edit left, drop removed features, and say what happened to each feature
fn finish(rec: &mut Record, mut tracks: Vec<Track>, what: &str) -> Vec<EditWarning> {
    let len = rec.seq.len();
    let circular = rec.topology == Topology::Circular;
    let mut out = Vec::new();
    for (f, t) in rec.features.iter_mut().zip(tracks.iter_mut()) {
        if f.location.verbatim.is_some() {
            out.push(EditWarning {
                feature: f.label(),
                kind: WarningKind::LocationNotUpdated,
                message: format!("{what}: its location {} is kept as written and was not moved; check it", f.location.verbatim.as_deref().unwrap_or_default()),
            });
            continue;
        }
        tidy_sites(f, t, len, circular);
        if !t.removed && f.location.spans.len() == 1 && t.spans_before > 1 {
            f.location.op = LocationOp::Single;
        }
        out.extend(warnings(f, t, what));
        // a removed primer already says so; one still there whose bases differ gets its own warning
        if !t.removed
            && let Some(was) = &t.primer
            && primer_bases(&rec.seq, f).as_ref() != Some(was)
        {
            let name = f.label();
            out.push(EditWarning {
                message: format!("{name}: the primer site changed; the oligo you ordered no longer matches"),
                feature: name,
                kind: WarningKind::PrimerChanged,
            });
        }
    }
    let mut removed = tracks.iter().map(|t| t.removed);
    rec.features.retain(|_| !removed.next().unwrap_or(false));
    out
}

/// A site (`5^6`) needs a base on each side. One left at either end of the sequence is dropped on
/// a linear record; on a circle it sits across the origin, which only GenBank text can say
/// (`60^1`), so a feature that is just that site keeps it as text.
fn tidy_sites(f: &mut Feature, t: &mut Track, len: usize, circular: bool) {
    let at_end = |s: &Span| s.between && (s.start == 0 || s.start >= len);
    if !f.location.spans.iter().any(at_end) {
        return;
    }
    if circular && len > 0 && f.location.spans.len() == 1 {
        f.location = Location { spans: Vec::new(), op: LocationOp::Single, verbatim: Some(format!("{len}^1")) };
        t.notes.push((
            WarningKind::LocationNotUpdated,
            format!("its site now sits across the origin, so it is kept as the text {len}^1 and later edits will not move it"),
        ));
        return;
    }
    let before = f.location.spans.len();
    f.location.spans.retain(|s| !at_end(s));
    t.pieces = t.pieces.saturating_add(before.saturating_sub(f.location.spans.len()));
    if f.location.spans.is_empty() {
        t.removed = true;
    }
}

fn warnings(f: &Feature, t: &Track, what: &str) -> Vec<EditWarning> {
    let mut list: Vec<(WarningKind, String)> = Vec::new();
    if t.removed {
        list.push((WarningKind::Removed, format!("{what} removed it")));
    } else {
        if t.pieces > 0 {
            let s = if t.pieces == 1 { "piece" } else { "pieces" };
            list.push((WarningKind::PartRemoved, format!("{what} removed {} of its {s} ({} bp)", t.pieces, t.piece_bases)));
        }
        if t.lost > 0 {
            list.push((WarningKind::Trimmed, format!("{what} cut {} bp from it", t.lost)));
        }
        if t.gained > 0 {
            list.push((WarningKind::Grown, format!("{what} added {} bp to it", t.gained)));
        }
        for (kind, note) in &t.notes {
            match list.iter_mut().find(|(k, _)| k == kind) {
                Some((_, m)) => {
                    m.push_str("; ");
                    m.push_str(note);
                }
                None => list.push((*kind, format!("{what}: {note}"))),
            }
        }
        if f.kind == "CDS" {
            let lost = t.lost.saturating_add(t.piece_bases);
            let (sign, by) = if t.gained >= lost { ("+", t.gained.saturating_sub(lost)) } else { ("-", lost.saturating_sub(t.gained)) };
            if by % 3 != 0 {
                list.push((
                    WarningKind::FrameShift,
                    format!("{what} changed its length by {sign}{by} bp, not a multiple of 3, so its reading frame is shifted"),
                ));
            }
            let changed = t.lost > 0 || t.gained > 0 || t.pieces > 0;
            if let Some((_, m)) = list.first_mut().filter(|_| changed && f.qualifier("translation").is_some()) {
                m.push_str(". Its /translation qualifier is now out of date");
            }
        }
    }
    let label = f.label();
    list.into_iter().map(|(kind, message)| EditWarning { feature: label.clone(), kind, message }).collect()
}
