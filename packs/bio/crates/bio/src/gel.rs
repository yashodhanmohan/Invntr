//! The virtual agarose gel (S3 spec §3.7): where a set of fragment lengths would run, as a drawing.
//!
//! **This is a drawing of what the bands would look like, not a measurement.** Real migration
//! depends on the buffer, the voltage, the run time and the conformation of the DNA; this is the
//! textbook log-linear picture over the range an agarose percentage resolves, so a researcher can
//! see whether a digest looks like what they expect. The UI says "approximate migration" for that
//! reason.

use crate::BioError;

/// Most bands one gel draws, over all its lanes. A 4.6 Mb genome cut by a frequent cutter gives
/// thousands of fragments, which is still a picture; far past this it is a smear nobody can read.
pub const MAX_GEL_BANDS: usize = 20_000;

/// Most lanes one gel draws
pub const MAX_GEL_LANES: usize = 64;

/// Fragment sizes a gel lane plausibly holds, bp. A sample whose sizes are all under 10 bp is
/// almost always kb typed as bp (`[3, 5]` for 3 and 5 kb); one short piece among normal ones is a
/// real digest fragment (a multiple cloning site cut twice) and is not warned. Over 1 Mb is beyond
/// any agarose gel (pulsed-field territory) or a typing slip, and is warned wherever it is.
pub const PLAUSIBLE_GEL_BP: (usize, usize) = (10, 1_000_000);

/// What each agarose percentage resolves, in bp, as `(percent, shortest, longest)`. The source is
/// the table in S3 spec §3.7: the textbook rule of thumb for agarose gels, good enough for a
/// drawing and not a calibration.
const RANGES: [(f64, usize, usize); 5] = [(0.5, 1_000, 30_000), (0.8, 800, 12_000), (1.0, 500, 10_000), (1.5, 200, 4_000), (2.0, 50, 2_000)];

/// Generic size ladders: plain, evenly spaced length lists. They are not any supplier's marker, so
/// no vendor data is shipped.
const ONE_KB: [usize; 10] = [1_000, 2_000, 3_000, 4_000, 5_000, 6_000, 7_000, 8_000, 9_000, 10_000];
const HUNDRED_BP: [usize; 10] = [100, 200, 300, 400, 500, 600, 700, 800, 900, 1_000];

/// The size marker run in the first lane
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ladder {
    /// 1 to 10 kb in 1 kb steps
    OneKb,
    /// 100 bp to 1 kb in 100 bp steps
    HundredBp,
    None,
}

/// A lane's DNA: the double-stranded length of every molecule species in it. A length that
/// appears twice is two copies.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sample {
    pub name: String,
    pub lengths: Vec<usize>,
}

/// One band
#[derive(Debug, Clone, PartialEq)]
pub struct Band {
    /// bp
    pub length: usize,
    /// 0 at the well, 1 at the bottom of the gel
    pub y: f64,
    /// Brightness, 0 to 1: length times copies, over the brightest band of the lane
    pub mass: f64,
    /// The gel cannot resolve this length, so the band sits at the top (too long) or the bottom
    /// (too short) rather than where it would run
    pub clipped: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Lane {
    pub name: String,
    /// Longest first, so nearest the well first
    pub bands: Vec<Band>,
}

/// The shortest and longest length, in bp, that a gel of this agarose percentage resolves. Only
/// the five percentages of the table (0.5, 0.8, 1.0, 1.5 and 2.0) are known.
pub fn gel_range(percent: f64) -> Option<(usize, usize)> {
    RANGES.iter().find(|(p, ..)| (p - percent).abs() < 1e-9).map(|&(_, min, max)| (min, max))
}

fn ladder_lengths(ladder: Ladder) -> &'static [usize] {
    match ladder {
        Ladder::OneKb => &ONE_KB,
        Ladder::HundredBp => &HUNDRED_BP,
        Ladder::None => &[],
    }
}

/// The sizes in `samples` that look like a slip (see [`PLAUSIBLE_GEL_BP`]): a sample whose sizes
/// are all under 10 bp, and any size over 1 Mb. One message per sample and kind, naming the sample
/// and the sizes. Empty when nothing looks like a slip. Zero is not here: [`gel`] refuses it.
pub fn gel_size_warnings(samples: &[Sample]) -> Vec<String> {
    let (lo, hi) = PLAUSIBLE_GEL_BP;
    let list = |v: &[usize]| v.iter().take(5).map(|n| format!("{n} bp")).collect::<Vec<_>>().join(", ");
    let mut out = Vec::new();
    for s in samples {
        let all_small = !s.lengths.is_empty() && s.lengths.iter().all(|&n| n < lo);
        let small: Vec<usize> = if all_small { s.lengths.iter().copied().filter(|&n| n > 0).collect() } else { Vec::new() };
        let large: Vec<usize> = s.lengths.iter().copied().filter(|&n| n > hi).collect();
        if !small.is_empty() {
            out.push(format!("{}: every size ({}) is under {lo} bp; lengths are in bp, so was it kb? (3 kb is 3000)", s.name, list(&small)));
        }
        if !large.is_empty() {
            out.push(format!("{}: {} is over {hi} bp (1 Mb); no agarose gel resolves that", s.name, list(&large)));
        }
    }
    out
}

/// Where each sample's bands run on a gel of `percent` agarose, with `ladder` in the first lane.
///
/// `y = (log10(max) - log10(len)) / (log10(max) - log10(min))` over the resolving range. Outside
/// it the band is `clipped` at the top or the bottom. Bands of equal length are one band of more
/// copies, so its mass is the sum.
///
/// Errors, never a panic or a `NaN`: no samples, a length of zero, a percentage that is not in the
/// table, or more than [`MAX_GEL_BANDS`] bands.
pub fn gel(samples: &[Sample], percent: f64, ladder: Ladder) -> Result<Vec<Lane>, BioError> {
    let bad = |why: String| Err(BioError::BadGel(why));
    let Some((min, max)) = gel_range(percent) else {
        let known: Vec<String> = RANGES.iter().map(|(p, ..)| format!("{p:.1}")).collect();
        return bad(format!("{percent} % is not a gel this can draw; the percentages are {}", known.join(", ")));
    };
    if samples.is_empty() {
        return bad("there is nothing to run: give at least one sample".into());
    }
    if samples.len() > MAX_GEL_LANES {
        return bad(format!("{} samples; a gel holds at most {MAX_GEL_LANES} lanes", samples.len()));
    }
    let total = samples.iter().map(|s| s.lengths.len()).fold(0usize, usize::saturating_add);
    if total > MAX_GEL_BANDS {
        return bad(format!("{total} bands; a gel draws at most {MAX_GEL_BANDS}"));
    }
    let (log_min, log_max) = (lg(min), lg(max));
    let span = log_max - log_min;
    // the table's ends differ, so this holds; a gel with no span has nowhere to put a band
    if !(span.is_finite() && span > 0.0) {
        return bad("the resolving range of this gel is empty".into());
    }
    let mut lanes = Vec::with_capacity(samples.len().saturating_add(1));
    let rungs = ladder_lengths(ladder);
    if !rungs.is_empty() {
        lanes.push(lane("Ladder", rungs, (min, max), (log_max, span)));
    }
    for s in samples {
        if s.lengths.contains(&0) {
            return bad(format!("{}: a fragment of 0 bp cannot be run", s.name));
        }
        lanes.push(lane(&s.name, &s.lengths, (min, max), (log_max, span)));
    }
    Ok(lanes)
}

fn lg(len: usize) -> f64 {
    (len as f64).log10()
}

/// One lane. Every length is at least 1 here, so `log10` is finite.
fn lane(name: &str, lengths: &[usize], (min, max): (usize, usize), (log_max, span): (f64, f64)) -> Lane {
    let mut sorted = lengths.to_vec();
    sorted.sort_unstable_by(|a, b| b.cmp(a));
    let mut species: Vec<(usize, usize)> = Vec::new();
    for len in sorted {
        match species.last_mut() {
            Some((l, copies)) if *l == len => *copies = copies.saturating_add(1),
            _ => species.push((len, 1)),
        }
    }
    let masses: Vec<f64> = species.iter().map(|&(len, copies)| len as f64 * copies as f64).collect();
    let brightest = masses.iter().copied().fold(0.0f64, f64::max);
    let bands = species
        .iter()
        .zip(&masses)
        .map(|(&(length, _), &m)| {
            let clipped = length > max || length < min;
            let y = if length > max {
                0.0
            } else if length < min {
                1.0
            } else {
                ((log_max - lg(length)) / span).clamp(0.0, 1.0)
            };
            let mass = if brightest > 0.0 { m / brightest } else { 0.0 };
            Band { length, y, mass, clipped }
        })
        .collect();
    Lane { name: name.to_string(), bands }
}
