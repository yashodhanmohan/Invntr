//! An assembly as a document (S3 spec §3.5).
//!
//! The features are [`Assembly::features`] as they are. [`crate::join`] is the only place a
//! fragment's features are shifted into the construct and trimmed at its joins, so shifting them
//! again here would move them twice. What this adds is the record around them: the topology, a
//! header that inherits nothing, the construct's history, and a feature over every junction.
//!
//! **A junction is two bases, not a point between two bases.** The join that closes a circle sits
//! across the origin, where a site between two bases (`n^1`) has no representation in
//! `location.rs` except text and would never draw. The last base of the upstream part and the
//! first base of the downstream one are an ordinary wrapping location that the map and the
//! sequence view already draw.
//!
//! **The warnings.** A trim at a junction is [`Assembly::warnings`]' business and is already
//! filtered there: the part on the other side holds the same bases, so the construct is whole. A
//! trim the **digest** made is not in there at all, because `digest` reports no warnings, so it is
//! worked out here from the partial marks `carry_features` left at a fragment's own ends. The
//! vocabulary is `pcr_record`'s, and a test holds the two to the same words for the same window.
//!
//! **This is not the rule [`crate::join`] states, on purpose.** `ligate.rs`'s module comment
//! describes the **join** trim — bases one side of a junction drops, reported only when the other
//! side does not hold them. This one describes the **digest** trim — bases the cut that made a
//! fragment took out of a feature — and reports it whether or not the join put them back, parents'
//! own `<1..23` marks included. Two different events, and each errs toward over-reporting: a
//! researcher told a feature may be short can look, and one told nothing cannot.

use crate::history::{History, Step};
use crate::{Assembly, BioError, Fragment, Junction};
use bench_core::edit::{EditWarning, WarningKind};
use bench_core::{Feature, Header, Location, LocationOp, Qualifier, Record, Span, Strand, Topology};

/// The construct as a document, and what the researcher should be told about its features.
///
/// `f` is the fragment list [`Assembly::parts`] indexes into, as it was given to [`crate::join`],
/// [`crate::gibson`] or [`crate::golden_gate`]. `how` is the one step that made this construct;
/// the history block holds it and nothing else, and a caller that knows the parents' own histories
/// ([`History::adopt`]) writes the fuller block over this one.
pub fn assembly_record(a: &Assembly, f: &[Fragment], name: &str, how: &Step) -> Result<(Record, Vec<EditWarning>), BioError> {
    if a.parts.is_empty() || a.seq.is_empty() {
        return Err(BioError::NothingToJoin);
    }
    let mut rec = Record {
        name: name.to_string(),
        topology: if a.circular { Topology::Circular } else { Topology::Linear },
        seq: a.seq.clone(),
        features: a.features.clone(),
        // nothing inherited: a construct is not its parent, and its parent's ACCESSION or
        // REFERENCE would be a false claim about where these bases come from
        header: Header { locus_name: name.split_whitespace().collect::<Vec<_>>().join("_"), locus_rest: "DNA".into(), blocks: Vec::new() },
    };
    for j in &a.junctions {
        rec.features.push(junction_feature(a, f, j)?);
    }
    let mut warnings: Vec<EditWarning> = Vec::new();
    for part in &a.parts {
        let fragment = f.get(part.fragment).ok_or(BioError::NoSuchFragment { number: part.fragment.saturating_add(1), count: f.len() })?;
        let piece = if part.reversed { fragment.flipped() } else { fragment.clone() };
        warnings.extend(cut_by_the_digest(&piece));
    }
    for w in &a.warnings {
        if !warnings.iter().any(|seen| seen.feature == w.feature && seen.kind == w.kind) {
            warnings.push(w.clone());
        }
    }
    History { steps: vec![how.clone()] }.write_to(&mut rec)?;
    Ok((rec, warnings))
}

/// The two bases a join holds together, labelled with the parents and the overhang.
///
/// For the join that closes a circle the two bases are the last and the first of the construct, so
/// the location wraps the origin as a `join()` of two one-base pieces.
fn junction_feature(a: &Assembly, f: &[Fragment], j: &Junction) -> Result<Feature, BioError> {
    let n = a.seq.len();
    let parent = |which: usize| -> Result<String, BioError> {
        let placed = a.parts.get(which).ok_or(BioError::NoSuchFragment { number: which.saturating_add(1), count: a.parts.len() })?;
        let fragment = f.get(placed.fragment).ok_or(BioError::NoSuchFragment { number: placed.fragment.saturating_add(1), count: f.len() })?;
        Ok(fragment.source.record.clone())
    };
    let (up, down) = (parent(j.up)?, parent(j.down)?);
    let one = |start: usize, end: usize| Span { start, end, strand: Strand::Forward, partial_start: false, partial_end: false, between: false };
    let (spans, op) = if j.at == 0 {
        (vec![one(n.saturating_sub(1), n), one(0, 1)], LocationOp::Join)
    } else {
        (vec![one(j.at.saturating_sub(1), j.at.saturating_add(1))], LocationOp::Single)
    };
    let shared = if j.bases.is_empty() { "blunt".to_string() } else { format!("shared bases {}", String::from_utf8_lossy(&j.bases.to_ascii_uppercase())) };
    Ok(Feature {
        kind: "misc_feature".into(),
        location: Location { spans, op, verbatim: None },
        qualifiers: vec![
            Qualifier { key: "label".into(), value: Some(format!("{up}-{down} junction")) },
            Qualifier { key: "note".into(), value: Some(format!("junction of {up} and {down}, {shared}")) },
        ],
    })
}

/// Which of a part's features the cut that made it took bases from.
///
/// `carry_features` marks a feature it cut at the edge of the fragment with `<` or `>`, so a span
/// that reaches an end of the footprint and carries that end's mark is one the cut went through. A
/// parent that wrote the mark itself (`<1..23`) is reported too; saying a feature arrived
/// incomplete when its parent already said so is the safe way round.
///
/// A `source` describes the whole molecule rather than a stretch of it, so it is left out, as
/// `pcr_record` leaves it out.
fn cut_by_the_digest(piece: &Fragment) -> Vec<EditWarning> {
    let n = piece.footprint.len();
    let mut out = Vec::new();
    for feature in &piece.source.features {
        if feature.kind == "source" || feature.location.verbatim.is_some() {
            continue;
        }
        let spans = || feature.location.spans.iter().filter(|sp| !sp.between);
        let at_start = spans().any(|sp| sp.start == 0 && sp.partial_start);
        let at_end = spans().any(|sp| sp.end == n && sp.partial_end);
        let message = match (at_start, at_end) {
            (true, true) => "trimmed at both ends of the fragment it came from",
            (true, false) => "trimmed at the start of the fragment it came from",
            (false, true) => "trimmed at the end of the fragment it came from",
            (false, false) => continue,
        };
        out.push(EditWarning { feature: feature.label(), kind: WarningKind::Trimmed, message: message.into() });
    }
    out
}
