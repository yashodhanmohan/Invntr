//! Gibson assembly (S3 spec §3.4).
//!
//! A Gibson join is a sticky end made of sequence instead of a cut: the end of one fragment and the
//! start of the next hold the same bases, the exonuclease chews one copy back and the polymerase
//! fills it in. That is exactly what [`crate::join`] already does with an overhang — it keeps the
//! upstream footprint whole and drops the shared bases from the front of the downstream one — so
//! this module finds the overlaps, writes them onto the fragments' ends as 5′ overhangs, and hands
//! the result to [`ligate`]. The search, its caps and its canonical reduction are then the same as
//! a ligation's, and a part supplied the wrong way round still assembles.
//!
//! **The overlap must be the only one.** An overlap is the longest exact match between those two
//! ends, and it must occur exactly twice across the whole input: once at each end that uses it.
//! Three ends holding it, or one end holding two different overlaps (a 20-mer with one partner and
//! a 22-mer with another), means more than one arrangement uses the same bases, and a construct
//! nobody chose is worse than no construct. An overlap is counted on both strands, because a
//! fragment supplied turned round holds its reverse complement.

use std::collections::BTreeMap;

use crate::iupac::revcomp;
use crate::tm::{TmConditions, tm};
use crate::{BioError, End, EndKind, Fragment, LigateOutcome, LigateParams, MAX_LIGATE_INPUT, find_dna, ligate};
use bench_core::Topology;

/// An overlap that melts below this is a notice, never a refusal: it will still anneal in a
/// well-run reaction, and the researcher is the one who decides. °C.
pub const MIN_OVERLAP_TM: f64 = 50.0;

/// How long an overlap may be asked to be, and the longest match the search looks for.
///
/// The top end is the longest overlap `clone.overlaps` may design
/// ([`crate::OVERLAP_DESIGN_RANGE`]): a design this app produces must be one this app can join,
/// and the search only finds a match it is allowed to look for. It was 60 until overlap design
/// existed, which left an 80-base designed overlap invisible to the search.
pub const OVERLAP_RANGE: std::ops::RangeInclusive<usize> = 10..=80;

/// What to look for. `min_overlap` is clamped to [`OVERLAP_RANGE`]; `conditions` are the salt and
/// oligo concentrations each overlap's melting temperature is reported at.
#[derive(Debug, Clone, PartialEq)]
pub struct GibsonParams {
    pub min_overlap: usize,
    pub max_assemblies: usize,
    pub conditions: TmConditions,
}

impl Default for GibsonParams {
    /// 20 bases of overlap, 20 assemblies, typical PCR conditions
    fn default() -> GibsonParams {
        GibsonParams { min_overlap: 20, max_assemblies: 20, conditions: TmConditions::default() }
    }
}

/// Which end of a fragment, in the reading it was given in
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Side {
    Left,
    Right,
}

/// Every circular product these fragments make through their overlaps.
///
/// Only circles are returned: a Gibson is for building a plasmid, and an open chain is the reaction
/// having failed. Nothing found is [`BioError::NoCircle`] naming a fragment that joins nothing.
pub fn gibson(fragments: &[Fragment], p: &GibsonParams) -> Result<LigateOutcome, BioError> {
    // before the search for overlaps, not only before the search for arrangements: looking for
    // overlaps is quadratic in the fragments, so the cap is on the question here too
    if fragments.len() > MAX_LIGATE_INPUT {
        return Err(BioError::TooManyFragmentsToLigate { max: MAX_LIGATE_INPUT });
    }
    let min = p.min_overlap.clamp(*OVERLAP_RANGE.start(), *OVERLAP_RANGE.end());
    let readings = readings(fragments);
    // every overlap the input offers, keyed by the reading of it that sorts first so that a
    // fragment supplied turned round does not look like a second overlap
    let mut by_bases: BTreeMap<Vec<u8>, Vec<(usize, Side)>> = BTreeMap::new();
    for (i, a) in readings.iter().enumerate() {
        for (j, b) in readings.iter().enumerate() {
            if i > j {
                // the pair the other way round names the same two ends
                continue;
            }
            for (ra, rb) in [(0usize, 0usize), (0, 1), (1, 0), (1, 1)] {
                // a fragment can close on itself, but never onto its own other reading
                if i == j && ra != rb {
                    continue;
                }
                let (Some(up), Some(down)) = (a.get(ra), b.get(rb)) else { continue };
                let Some(k) = longest_overlap(up, down, min) else { continue };
                let bases = down.get(..k).unwrap_or_default().to_vec();
                let slots = by_bases.entry(key(&bases)).or_default();
                // the same overlap read the other way round names the same two ends
                for slot in [(i, side(ra == 1, Side::Right)), (j, side(rb == 1, Side::Left))] {
                    if !slots.contains(&slot) {
                        slots.push(slot);
                    }
                }
            }
        }
    }
    // which end of which fragment holds which overlap, as a length: the bases themselves come
    // from the footprint, so a fragment's end keeps its parent's case
    let mut ends: BTreeMap<(usize, Side), usize> = BTreeMap::new();
    for (bases, slots) in &by_bases {
        let text = String::from_utf8_lossy(bases).to_string();
        if slots.len() > 2 {
            return Err(BioError::OverlapNotUnique { bases: text });
        }
        // not only at the ends: an overlap that also sits inside a fragment is one more place the
        // same bases could have come from
        let mut seen = 0usize;
        for f in fragments {
            seen = seen.saturating_add(find_dna(&f.footprint, Topology::Linear, &text)?.len());
        }
        if seen > 2 {
            return Err(BioError::OverlapNotUnique { bases: text });
        }
        for &(fragment, which) in slots {
            if ends.insert((fragment, which), bases.len()).is_some() {
                // this end already has an overlap of another length with another partner, so two
                // arrangements start here
                return Err(BioError::OverlapNotUnique { bases: text });
            }
        }
    }

    // Only a fragment with an overlap at each end can be in a circle, so the others are left out
    // of the search rather than given an end that must fit nothing: no bases are sure to fit
    // nothing.
    //
    // A fragment whose two overlaps are longer **together** than the fragment is, is left out too.
    // Its two overlaps would then share bases, so its two neighbours would both claim the same
    // bases of it and no arrangement of the three says what the molecule is. The case this really
    // catches is a fragment that matches itself along all but one base — a homopolymer, where both
    // overlaps are `len - 1` — whose circle would be one base long.
    //
    // A fragment that is **exactly** its two overlaps stays: that is a splint, an ordinary Gibson
    // part. `join` keeps the upstream footprint whole and drops the shared bases from the front of
    // the downstream one, so a splint's bases arrive in its neighbours, each overlap is in the
    // product once, and the product is right. (Round 1 of this task excluded it on the opposite
    // claim, which `join`'s own arithmetic contradicts.)
    let mut excluded: Vec<String> = Vec::new();
    let mut usable: Vec<usize> = Vec::new();
    let mut prepared: Vec<Fragment> = Vec::new();
    for (i, f) in fragments.iter().enumerate() {
        let named = format!("fragment {} ({})", i.saturating_add(1), f.source.record);
        match (ends.get(&(i, Side::Left)), ends.get(&(i, Side::Right))) {
            (Some(&left), Some(&right)) if left.saturating_add(right) > f.footprint.len() => excluded
                .push(format!("{named} is {} bp and its overlaps are {left} bp and {right} bp, so the two would have to share bases", f.footprint.len())),
            (Some(&left), Some(&right)) => {
                // pushed together with its index, so the two lists cannot come apart
                usable.push(i);
                prepared.push(Fragment {
                    left: overlap_end(left, f, Side::Left),
                    right: overlap_end(right, f, Side::Right),
                    footprint: f.footprint.clone(),
                    source: f.source.clone(),
                });
            }
            _ => excluded.push(format!("{named} has no overlap of {min} bases or more at one of its ends")),
        }
    }
    let mut notices: Vec<String> = excluded.iter().map(|why| format!("{why}; it was left out")).collect();
    let mut outcome = ligate(&prepared, &LigateParams { want_circular: Some(true), max_assemblies: p.max_assemblies })?;
    if outcome.assemblies.is_empty() && !outcome.more {
        // the reason the fragment was left out, not only its number: it is the only place the
        // caller hears it, because notices do not come back with an error
        return Err(BioError::NoCircle { fragment: excluded.first().cloned().unwrap_or_else(|| in_no_circle(fragments)) });
    }
    // a part names a fragment of the list the caller gave, never of the shortened one
    for part in outcome.assemblies.iter_mut().flat_map(|a| a.parts.iter_mut()) {
        if let Some(&i) = usable.get(part.fragment) {
            part.fragment = i;
        }
    }
    notices.extend(cold_overlaps(&outcome, &p.conditions));
    outcome.notices.extend(notices);
    Ok(outcome)
}

/// Each fragment's bases both ways round, upper-cased: `[forward, turned round]`
fn readings(fragments: &[Fragment]) -> Vec<[Vec<u8>; 2]> {
    fragments
        .iter()
        .map(|f| {
            let forward = f.footprint.to_ascii_uppercase();
            let back = revcomp(&forward);
            [forward, back]
        })
        .collect()
}

/// The reading of an overlap that stands for both: the smaller of it and its reverse complement, so
/// one overlap is one key however the two fragments holding it were supplied.
fn key(bases: &[u8]) -> Vec<u8> {
    let upper = bases.to_ascii_uppercase();
    let flipped = revcomp(&upper);
    if flipped < upper { flipped } else { upper }
}

/// Which end of the forward reading an end of a turned-round reading is
fn side(turned: bool, which: Side) -> Side {
    match (turned, which) {
        (false, w) => w,
        (true, Side::Left) => Side::Right,
        (true, Side::Right) => Side::Left,
    }
}

/// The longest exact match of at least `min` bases between the end of `up` and the start of
/// `down`, both already upper-cased. Longer matches are tried first, because the overlap is the
/// longest one; [`OVERLAP_RANGE`]'s top end keeps the work bounded on a long fragment.
///
/// A match can never be as long as either fragment: a fragment that is nothing but overlap adds no
/// bases to the construct, and every fragment trivially matches the whole of itself, which would
/// make a one-fragment circle out of any sequence at all.
fn longest_overlap(up: &[u8], down: &[u8], min: usize) -> Option<usize> {
    let most = up.len().min(down.len()).saturating_sub(1).min(*OVERLAP_RANGE.end());
    (min..=most).rev().find(|&k| up.get(up.len().saturating_sub(k)..) == down.get(..k))
}

/// An end as a 5′ overhang of the `k` bases it shares with its partner. Every end reaching here has
/// a partner: a fragment with an unmatched end is not in the search at all, because an end that
/// must fit nothing cannot be written as bases that are sure to fit nothing.
fn overlap_end(k: usize, f: &Fragment, which: Side) -> End {
    let k = k.min(f.footprint.len());
    let bases = match which {
        Side::Left => f.footprint.get(..k),
        Side::Right => f.footprint.get(f.footprint.len().saturating_sub(k)..),
    };
    End { kind: EndKind::FivePrime, bases: bases.unwrap_or_default().to_vec(), cut: false }
}

/// What to say when every fragment could be in a circle and none is: the first one is in no circle
/// either, and that is the whole of the answer.
fn in_no_circle(fragments: &[Fragment]) -> String {
    let name = fragments.first().map(|f| f.source.record.as_str()).unwrap_or("?");
    format!("fragment 1 ({name}) is in no arrangement of these fragments that closes")
}

/// One notice per overlap in a product that melts below [`MIN_OVERLAP_TM`], with the conditions it
/// was worked out at, because a temperature without its salt is not a number anybody can use.
fn cold_overlaps(outcome: &LigateOutcome, c: &TmConditions) -> Vec<String> {
    let mut seen: Vec<Vec<u8>> = Vec::new();
    let mut out = Vec::new();
    for j in outcome.assemblies.iter().flat_map(|a| a.junctions.iter()) {
        let k = key(&j.bases);
        if j.bases.is_empty() || seen.contains(&k) {
            continue;
        }
        seen.push(k);
        let Ok(melts) = tm(&j.bases, c) else { continue };
        if melts < MIN_OVERLAP_TM {
            out.push(format!(
                "the overlap {} melts at {melts:.1} °C, below {MIN_OVERLAP_TM:.0} °C ({} nM oligo, {} mM Na+, {} mM Mg2+, {} mM dNTPs); it may not anneal",
                String::from_utf8_lossy(&j.bases),
                c.primer_nm,
                c.na_mm,
                c.mg_mm,
                c.dntps_mm
            ));
        }
    }
    out
}
