//! An NMR spectrum in the document: the raw data, how to process it, the integral regions and
//! their assignment to atoms. Processing is derived (cached in the session), never saved.

use std::collections::BTreeMap;

use bench_chem::AtomId;
use bench_nmr::{
    Integral, IntegralNorm, NmrData, Peak, PeakParams, PhaseCorrection, Pipeline, RegionParams, SolventPeak, Spectrum, Step, ZeroFill, find_integral_regions,
    find_solvent_peaks, integrate, noise_estimate, pick_peaks, solvent_label,
};
use serde::{Deserialize, Serialize};

use crate::Session;

/// How the raw data becomes a spectrum.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct NmrSettings {
    /// Exponential line broadening, Hz.
    pub line_broadening_hz: f64,
    /// Zero fill to twice the next power of two.
    pub zero_fill: bool,
    /// Automatic phasing; when off, `p0`/`p1` apply (degrees, pivot at `pivot_ppm`).
    pub auto_phase: bool,
    pub p0: f64,
    pub p1: f64,
    pub pivot_ppm: f64,
    pub baseline: bool,
    /// Added to every chemical shift (referencing), ppm.
    pub reference_offset: f64,
    /// Peaks must stand this many times above the noise.
    pub peak_snr: f64,
}

impl Default for NmrSettings {
    fn default() -> Self {
        NmrSettings {
            line_broadening_hz: 0.3,
            zero_fill: true,
            auto_phase: true,
            p0: 0.0,
            p1: 0.0,
            pivot_ppm: 0.0,
            baseline: true,
            reference_offset: 0.0,
            peak_snr: 8.0,
        }
    }
}

impl NmrSettings {
    pub fn pipeline(&self) -> Pipeline {
        let mut steps = vec![
            Step::RemoveGroupDelay,
            Step::ZeroFill { mode: if self.zero_fill { ZeroFill::DoubleToPowerOfTwo } else { ZeroFill::None } },
            Step::Apodize { exponential_hz: self.line_broadening_hz.clamp(0.0, 100.0), gaussian_hz: 0.0 },
            Step::Fft { first_point_scale: 0.5 },
        ];
        if self.auto_phase {
            steps.push(Step::AutoPhase { first_order: true, max_p1_deg: 360.0 });
        } else {
            steps.push(Step::Phase { p0_deg: self.p0, p1_deg: self.p1, pivot_ppm: self.pivot_ppm });
        }
        if self.baseline {
            steps.push(Step::Baseline { order: 3 });
        }
        if self.reference_offset != 0.0 {
            steps.push(Step::Reference { observed_ppm: 0.0, target_ppm: self.reference_offset });
        }
        Pipeline { steps }
    }
}

/// What the cached integrals were computed for: the regions and the norm.
pub(crate) type RegionsKey = (Vec<(f64, f64)>, Option<Norm>);

/// One integral region set to a number of nuclei.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Norm {
    pub region: usize,
    pub value: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NmrDoc {
    pub name: String,
    pub source: NmrData,
    #[serde(default)]
    pub settings: NmrSettings,
    /// Integral regions as (high, low) ppm, high to low.
    #[serde(default)]
    pub regions: Vec<(f64, f64)>,
    #[serde(default)]
    pub norm: Option<Norm>,
    /// Atoms each region belongs to (by region index).
    #[serde(default)]
    pub assignments: BTreeMap<usize, Vec<AtomId>>,
}

impl NmrDoc {
    pub fn new(name: &str, source: NmrData) -> NmrDoc {
        // A spectrum processed on the instrument is already phased: keep that phase.
        let settings = match source {
            NmrData::Spectrum(_) => NmrSettings { auto_phase: false, ..NmrSettings::default() },
            NmrData::Fid(_) => NmrSettings::default(),
        };
        NmrDoc { name: name.into(), source, settings, regions: Vec::new(), norm: None, assignments: BTreeMap::new() }
    }

    /// Sort regions high to low and keep assignments and the norm pointing at the same regions.
    pub fn sort_regions(&mut self) {
        let mut idx: Vec<usize> = (0..self.regions.len()).collect();
        idx.sort_by(|a, b| self.regions[*b].0.total_cmp(&self.regions[*a].0));
        let regions: Vec<(f64, f64)> = idx.iter().map(|i| self.regions[*i]).collect();
        let new_of = |old: usize| idx.iter().position(|i| *i == old);
        self.assignments = std::mem::take(&mut self.assignments).into_iter().filter_map(|(k, v)| new_of(k).map(|n| (n, v))).collect();
        self.norm = self.norm.and_then(|n| new_of(n.region).map(|r| Norm { region: r, value: n.value }));
        self.regions = regions;
    }

    /// Remove region `i`, keeping later assignments and the norm aligned.
    pub fn remove_region(&mut self, i: usize) {
        if i >= self.regions.len() {
            return;
        }
        self.regions.remove(i);
        self.assignments =
            std::mem::take(&mut self.assignments).into_iter().filter(|(k, _)| *k != i).map(|(k, v)| (if k > i { k - 1 } else { k }, v)).collect();
        self.norm = match self.norm {
            Some(n) if n.region == i => None,
            Some(n) if n.region > i => Some(Norm { region: n.region - 1, value: n.value }),
            other => other,
        };
    }
}

/// A multiplet read from the peaks inside one integral region.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Multiplet {
    pub ppm: f64,
    /// s, d, t, q, quint, sext, sept or m.
    pub kind: String,
    pub j_hz: Option<f64>,
    /// Every coupling constant of the pattern, largest first (dd: two).
    pub j_all: Vec<f64>,
    pub nuclei: f64,
    pub lines: usize,
}

/// The processed spectrum and what was found in it.
#[derive(Clone, Debug)]
pub struct NmrView {
    key: (NmrSettings, usize, u64),
    pub spectrum: Option<Spectrum>,
    pub auto_phase: Option<PhaseCorrection>,
    pub noise: f64,
    pub peaks: Vec<Peak>,
    pub integrals: Vec<Integral>,
    pub multiplets: Vec<Multiplet>,
    /// The solvent's residual and water peaks found in the spectrum.
    pub solvent: Vec<SolventPeak>,
    pub error: Option<String>,
}

impl NmrView {
    /// Whether a peak at `ppm` is a solvent or water line.
    pub fn is_solvent(&self, ppm: f64) -> bool {
        self.solvent.iter().any(|s| s.covers(ppm))
    }

    /// 1H (and 19F, 31P…) spectra are integrated; 13C spectra are reported as a list of shifts.
    pub fn integrable(&self) -> bool {
        self.spectrum.as_ref().is_none_or(|s| !(s.nucleus.contains("13") && s.nucleus.contains('C')))
    }
}

/// A cheap fingerprint of the raw data, so the cache notices a new spectrum.
fn fingerprint(d: &NmrData) -> (usize, u64) {
    let (n, sample): (usize, Vec<f64>) = match d {
        NmrData::Fid(f) => (f.points.len(), f.points.iter().take(64).flat_map(|c| [c.re, c.im]).chain([f.spectral_width_hz, f.carrier_ppm]).collect()),
        NmrData::Spectrum(s) => (s.real.len(), s.real.iter().take(128).copied().chain([s.first_ppm, s.last_ppm]).collect()),
    };
    let h = sample.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, v| (h ^ v.to_bits()).wrapping_mul(0x0100_0000_01b3));
    (n, h)
}

fn multiplicity(lines: usize) -> &'static str {
    match lines {
        1 => "s",
        2 => "d",
        3 => "t",
        4 => "q",
        5 => "quint",
        6 => "sext",
        7 => "sept",
        _ => "m",
    }
}

/// Pattern names for one, two and three couplings: `(neighbours, …)` → `d`, `dt`, `ddd`…
fn pattern_name(ns: &[u32]) -> String {
    ns.iter().map(|n| multiplicity(*n as usize + 1)).collect()
}

fn binomial(n: u32, k: u32) -> f64 {
    (0..k).fold(1.0, |acc, i| acc * f64::from(n - i) / f64::from(i + 1))
}

/// Lines (Hz from the centre, relative intensity) of a first-order multiplet: coupling to `n`
/// equivalent spins with constant `j` for each `(n, j)`. Lines closer than 0.2 Hz add up.
fn lines_of(pattern: &[(u32, f64)]) -> Vec<(f64, f64)> {
    let mut lines = vec![(0.0, 1.0)];
    for &(n, j) in pattern {
        lines = lines.iter().flat_map(|(c, w)| (0..=n).map(move |k| (c + (f64::from(k) - f64::from(n) / 2.0) * j, w * binomial(n, k)))).collect();
    }
    lines.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut merged: Vec<(f64, f64)> = Vec::new();
    for (x, w) in lines {
        match merged.last_mut() {
            Some(m) if (x - m.0).abs() < 0.2 => m.1 += w,
            _ => merged.push((x, w)),
        }
    }
    merged
}

/// The simplest first-order pattern (fewest couplings, then best fit) whose lines land on the
/// observed ones (Hz from the centre, sorted, with heights) at roughly the right intensities, as
/// a name and coupling constants, largest first. Couplings under 1 Hz are left out of the
/// description (`dt, J = 6.9, 0.4` reads `d, J = 6.9`).
fn fit_pattern(observed: &[(f64, f64)]) -> Option<(String, Vec<f64>)> {
    let (name, js) = fit_lines(observed)?;
    let kept: Vec<usize> = (0..js.len()).filter(|i| js.get(*i).is_some_and(|j| *j >= 1.0)).collect();
    if kept.len() == js.len() {
        return Some((name, js));
    }
    // Rebuild the name from the couplings that remain: each letter is one coupling.
    let letters = split_name(&name);
    let name: String = kept.iter().filter_map(|i| letters.get(*i).cloned()).collect();
    Some((if name.is_empty() { "s".into() } else { name }, kept.iter().filter_map(|i| js.get(*i).copied()).collect()))
}

/// `dt` → `["d", "t"]`, `quint` → `["quint"]`.
fn split_name(name: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = name;
    while !rest.is_empty() {
        let word = ["quint", "sext", "sept", "d", "t", "q"].iter().find(|w| rest.starts_with(**w)).copied().unwrap_or("m");
        out.push(word.to_string());
        rest = rest.get(word.len().min(rest.len())..).unwrap_or("");
        if word == "m" {
            break;
        }
    }
    out
}

fn fit_lines(observed_lines: &[(f64, f64)]) -> Option<(String, Vec<f64>)> {
    let observed: Vec<f64> = observed_lines.iter().map(|l| l.0).collect();
    let observed = &observed[..];
    let tallest = observed_lines.iter().map(|l| l.1).fold(0.0, f64::max);
    let n = observed.len();
    if n < 2 {
        return None;
    }
    let span = observed.last().copied().unwrap_or(0.0) - observed.first().copied().unwrap_or(0.0);
    let tol = 0.6 + 0.02 * span;
    // Candidate coupling constants: every distance between two lines (deduplicated).
    let mut js: Vec<f64> = Vec::new();
    for (a, x) in observed.iter().enumerate() {
        for y in observed.iter().skip(a + 1) {
            let d = (y - x).abs();
            if d > 0.3 && d < 25.0 && !js.iter().any(|j| (j - d).abs() < 0.15) {
                js.push(d);
            }
        }
    }
    let fits = |pattern: &[(u32, f64)]| -> Option<f64> {
        let lines = lines_of(pattern);
        if lines.len() != n || tallest <= 0.0 {
            return None;
        }
        let worst = lines.iter().zip(observed).map(|(a, b)| (a.0 - b).abs()).fold(0.0, f64::max);
        // Intensities within a factor of 2.5 of first order (roofing bends them a little).
        let top = lines.iter().map(|l| l.1).fold(0.0, f64::max);
        let shaped = lines.iter().zip(observed_lines).all(|(p, o)| {
            let ratio = (o.1 / tallest) / (p.1 / top);
            (0.4..=2.5).contains(&ratio)
        });
        (worst <= tol && shaped).then_some(worst)
    };
    // One coupling: d … sept.
    for k in 1..=6u32 {
        let j = span / f64::from(k);
        if fits(&[(k, j)]).is_some() {
            return Some((pattern_name(&[k]), vec![j]));
        }
    }
    // Two couplings (dd, dt, td, dq, qd), then three (ddd): the best fit wins.
    let mut best: Option<(f64, String, Vec<f64>)> = None;
    let consider = |best: &mut Option<(f64, String, Vec<f64>)>, pattern: Vec<(u32, f64)>| {
        if let Some(err) = fits(&pattern)
            && best.as_ref().is_none_or(|(e, _, _)| err < *e)
        {
            let mut ordered = pattern.clone();
            ordered.sort_by(|a, b| b.1.total_cmp(&a.1));
            let name = pattern_name(&ordered.iter().map(|(k, _)| *k).collect::<Vec<_>>());
            *best = Some((err, name, ordered.iter().map(|(_, j)| *j).collect()));
        }
    };
    for &a in &js {
        for &b in &js {
            if b >= a {
                continue;
            }
            for (ka, kb) in [(1, 1), (1, 2), (2, 1), (1, 3), (3, 1)] {
                consider(&mut best, vec![(ka, a), (kb, b)]);
            }
        }
    }
    if best.is_none() && n == 8 {
        for &a in &js {
            for &b in js.iter().filter(|b| **b < a) {
                for &c in js.iter().filter(|c| **c < b) {
                    consider(&mut best, vec![(1, a), (1, b), (1, c)]);
                }
            }
        }
    }
    best.map(|(_, name, j)| (name, j))
}

/// The multiplet in one region: its centre, a first-order pattern when the lines fit one (s, d,
/// t, q, dd, dt, td, ddd…), else m. Broad, weak bumps (ringing, baseline) are not lines.
fn multiplet(peaks: &[&Peak], mhz: f64, nuclei: f64) -> Option<Multiplet> {
    let tallest = peaks.iter().map(|p| p.height).fold(0.0, f64::max);
    if peaks.is_empty() || tallest <= 0.0 {
        return None;
    }
    // The width of a real line: the median among the strong ones.
    let mut widths: Vec<f64> = peaks.iter().filter(|p| p.height >= 0.3 * tallest).map(|p| p.width_hz).collect();
    widths.sort_by(f64::total_cmp);
    let typical = widths.get(widths.len() / 2).copied().unwrap_or(0.0);
    let lines: Vec<&Peak> = peaks.iter().copied().filter(|p| p.height > 0.0 && !(p.width_hz > 4.0 * typical && p.height < 0.15 * tallest)).collect();
    let total: f64 = lines.iter().map(|p| p.height).sum();
    if lines.is_empty() || total <= 0.0 {
        return None;
    }
    let centre = lines.iter().map(|p| p.ppm * p.height).sum::<f64>() / total;
    let (kind, js) = if lines.len() == 1 {
        ("s".to_string(), Vec::new())
    } else if mhz > 0.0 && lines.len() <= 16 {
        let mut hz: Vec<(f64, f64)> = lines.iter().map(|p| ((p.ppm - centre) * mhz, p.height)).collect();
        hz.sort_by(|a, b| a.0.total_cmp(&b.0));
        // Centre on the middle of the outer lines, as a first-order pattern is symmetric.
        let mid = (hz.first().map_or(0.0, |l| l.0) + hz.last().map_or(0.0, |l| l.0)) / 2.0;
        let hz: Vec<(f64, f64)> = hz.iter().map(|(h, y)| (h - mid, *y)).collect();
        fit_pattern(&hz).unwrap_or(("m".to_string(), Vec::new()))
    } else {
        ("m".to_string(), Vec::new())
    };
    Some(Multiplet { ppm: centre, kind, j_hz: js.first().copied(), j_all: js, nuclei, lines: lines.len() })
}

pub fn analyse(doc: &NmrDoc) -> NmrView {
    let (n, h) = fingerprint(&doc.source);
    let mut view = NmrView {
        key: (doc.settings.clone(), n, h),
        spectrum: None,
        auto_phase: None,
        noise: 0.0,
        peaks: Vec::new(),
        integrals: Vec::new(),
        multiplets: Vec::new(),
        solvent: Vec::new(),
        error: None,
    };
    let processed = match doc.settings.pipeline().run_detailed(&doc.source) {
        Ok(p) => p,
        Err(e) => {
            view.error = Some(e.to_string());
            return view;
        }
    };
    let spec = processed.spectrum;
    view.auto_phase = processed.auto_phase;
    view.noise = noise_estimate(&spec).unwrap_or(0.0);
    view.peaks = pick_peaks(&spec, &PeakParams { snr_threshold: doc.settings.peak_snr.clamp(1.0, 1000.0), ..PeakParams::default() }).unwrap_or_default();
    view.solvent = find_solvent_peaks(&spec, &view.peaks);
    let norm =
        doc.norm.filter(|n| n.region < doc.regions.len() && n.value.is_finite() && n.value > 0.0).map(|n| IntegralNorm { index: n.region, value: n.value });
    view.integrals = integrate(&spec, &doc.regions, norm).unwrap_or_default();
    view.multiplets = doc
        .regions
        .iter()
        .zip(&view.integrals)
        .filter_map(|((hi, lo), integral)| {
            let all: Vec<&Peak> = view.peaks.iter().filter(|p| p.ppm <= *hi && p.ppm >= *lo).collect();
            // Solvent lines inside a region are not part of the multiplet (unless that is all
            // there is: the user integrated the solvent on purpose).
            let compound: Vec<&Peak> = all.iter().copied().filter(|p| !view.is_solvent(p.ppm)).collect();
            multiplet(if compound.is_empty() { &all } else { &compound }, spec.observe_mhz, integral.value)
        })
        .collect();
    view.spectrum = Some(spec);
    view
}

/// The usual journal line: `1H NMR (400 MHz, CDCl3) δ 3.69 (q, J = 7.0 Hz, 2H), 1.22 (t, …, 3H).`
/// Carbon spectra are a list of shifts: `13C NMR (101 MHz, CDCl3) δ 170.5, 67.6, 21.8.` Solvent
/// and water peaks are left out, and so are regions that come to less than half a nucleus.
pub fn report(doc: &NmrDoc, view: &NmrView) -> String {
    let Some(spec) = &view.spectrum else { return String::new() };
    let nucleus = nucleus_label(&spec.nucleus);
    let symbol = nucleus.trim_start_matches(|c: char| c.is_ascii_digit()).to_string();
    let mut conditions = Vec::new();
    if spec.observe_mhz > 0.0 {
        conditions.push(format!("{:.0} MHz", spec.observe_mhz));
    }
    if !spec.solvent.trim().is_empty() {
        conditions.push(solvent_label(&spec.solvent));
    }
    let head = if conditions.is_empty() { format!("{nucleus} NMR") } else { format!("{nucleus} NMR ({})", conditions.join(", ")) };
    let entries: Vec<String> = if !view.integrable() || view.multiplets.is_empty() {
        // One shift per line, close lines (within 0.05 ppm) counted once.
        let mut shifts: Vec<f64> = Vec::new();
        // Truncation wiggles and baseline bumps: much broader than the real lines and weak.
        let mut widths: Vec<f64> = {
            let mut top: Vec<&Peak> = view.peaks.iter().collect();
            top.sort_by(|a, b| b.height.total_cmp(&a.height));
            top.iter().take(10).map(|p| p.width_ppm).collect()
        };
        widths.sort_by(f64::total_cmp);
        let typical = widths.get(widths.len() / 2).copied().unwrap_or(f64::MAX);
        let tallest = view.peaks.iter().map(|p| p.height).fold(0.0, f64::max);
        let mut peaks: Vec<&Peak> =
            view.peaks.iter().filter(|p| !view.is_solvent(p.ppm) && (p.width_ppm <= 3.0 * typical || p.height >= 0.1 * tallest)).collect();
        peaks.sort_by(|a, b| b.ppm.total_cmp(&a.ppm));
        for p in peaks {
            match shifts.last() {
                Some(last) if (last - p.ppm).abs() < 0.05 => {}
                _ => shifts.push(p.ppm),
            }
        }
        let places = if view.integrable() { 2 } else { 1 };
        shifts.iter().map(|s| format!("{s:.places$}")).collect()
    } else {
        let mut ms: Vec<&Multiplet> = view.multiplets.iter().filter(|m| m.nuclei >= 0.5 && !view.is_solvent(m.ppm)).collect();
        ms.sort_by(|a, b| b.ppm.total_cmp(&a.ppm));
        ms.iter()
            .map(|m| {
                let n = m.nuclei.round().max(1.0) as i64;
                if m.j_all.is_empty() {
                    format!("{:.2} ({}, {n}{symbol})", m.ppm, m.kind)
                } else {
                    let js: Vec<String> = m.j_all.iter().map(|j| format!("{j:.1}")).collect();
                    format!("{:.2} ({}, J = {} Hz, {n}{symbol})", m.ppm, m.kind, js.join(", "))
                }
            })
            .collect()
    };
    let _ = doc;
    format!("{head} δ {}.", entries.join(", "))
}

/// `1H`, `13C`… from the many ways files write the nucleus (`1H`, `H1`, `^1H`).
pub fn nucleus_label(raw: &str) -> String {
    let s: String = raw.chars().filter(|c| c.is_ascii_alphanumeric()).collect();
    let digits: String = s.chars().filter(char::is_ascii_digit).collect();
    let letters: String = s.chars().filter(char::is_ascii_alphabetic).collect();
    if letters.is_empty() {
        return "1H".into();
    }
    let mut sym = letters.to_ascii_lowercase();
    if let Some(f) = sym.get_mut(0..1) {
        f.make_ascii_uppercase();
    }
    let mass = if digits.is_empty() { if sym == "H" { "1".to_string() } else { String::new() } } else { digits };
    format!("{mass}{sym}")
}

/// Automatic integral regions for a processed spectrum, high to low: none for carbon, and none
/// that hold only solvent or water.
pub fn auto_regions(view: &NmrView) -> Vec<(f64, f64)> {
    if !view.integrable() {
        return Vec::new();
    }
    let regions = view.spectrum.as_ref().and_then(|s| find_integral_regions(s, &RegionParams::default()).ok()).unwrap_or_default();
    // Cut each solvent or water span out of the regions it overlaps (DMSO's 2.50 next to an
    // ethyl quartet at 2.60), then keep the pieces that still hold a compound peak.
    let mut pieces = regions;
    for s in &view.solvent {
        let (top, bottom) = (s.found_ppm + s.half_width_ppm, s.found_ppm - s.half_width_ppm);
        pieces = pieces
            .into_iter()
            .flat_map(|(hi, lo)| {
                if bottom >= hi || top <= lo {
                    return vec![(hi, lo)];
                }
                let mut v = Vec::new();
                if hi > top {
                    v.push((hi, top));
                }
                if bottom > lo {
                    v.push((bottom, lo));
                }
                v
            })
            .collect();
    }
    pieces
        .into_iter()
        .filter(|(hi, lo)| {
            let inside: Vec<&Peak> = view.peaks.iter().filter(|p| p.ppm <= *hi && p.ppm >= *lo).collect();
            inside.iter().any(|p| !view.is_solvent(p.ppm))
        })
        .collect()
}

impl Session {
    /// The processed spectrum of the open NMR data, recomputed only when the data or settings
    /// change.
    pub fn nmr_view(&mut self) -> Option<&NmrView> {
        let doc = self.doc.nmr.as_ref()?;
        let (n, h) = fingerprint(&doc.source);
        let stale = self.nmr_cache.as_ref().is_none_or(|c| c.key.0 != doc.settings || c.key.1 != n || c.key.2 != h);
        let regions_changed = self.nmr_cache_regions.as_ref() != Some(&(doc.regions.clone(), doc.norm));
        if stale || regions_changed {
            self.nmr_cache = Some(analyse(doc));
            self.nmr_cache_regions = Some((doc.regions.clone(), doc.norm));
        }
        self.nmr_cache.as_ref()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ethanol_report() {
        let mut doc = NmrDoc::new("ethanol", NmrData::Fid(bench_nmr::sample_ethanol_1h()));
        let first = analyse(&doc);
        assert!(first.error.is_none(), "{:?}", first.error);
        doc.regions = auto_regions(&first);
        assert_eq!(doc.regions.len(), 3);
        // The CH3 triplet (lowest shift) is three protons.
        doc.norm = Some(Norm { region: 2, value: 3.0 });
        let view = analyse(&doc);
        let r = report(&doc, &view);
        assert!(r.starts_with("1H NMR (400 MHz) δ 3.69 (q, J = 7.0 Hz, 2H), 2.61 (s, 1H), 1.22 (t, J = 7.0 Hz, 3H)"), "{r}");
    }

    #[test]
    fn first_order_patterns() {
        let fit = |hz: &[(f64, f64)]| fit_pattern(hz).map(|(k, j)| (k, j.iter().map(|x| (x * 10.0).round() / 10.0).collect::<Vec<_>>()));
        assert_eq!(fit(&[(-7.6, 0.6), (0.0, 1.0), (7.6, 0.55)]), Some(("t".into(), vec![7.6])));
        assert_eq!(fit(&[(-10.5, 0.3), (-3.5, 1.0), (3.5, 0.95), (10.5, 0.35)]), Some(("q".into(), vec![7.0])));
        // cytisine H-4 at 600 MHz: dd 9.0, 6.9 (lines 6.84, 2.16, 6.84 Hz apart, all equal)
        assert_eq!(fit(&[(-7.92, 0.93), (-1.08, 0.98), (1.08, 1.0), (7.92, 0.98)]), Some(("dd".into(), vec![9.0, 6.8])));
        // aspirin H-6: dd 7.8, 1.7
        assert_eq!(fit(&[(-4.75, 0.92), (-3.05, 0.95), (3.05, 1.0), (4.75, 1.0)]), Some(("dd".into(), vec![7.8, 1.7])));
        // equal lines are not a quartet's 1:3:3:1, even when the spacing fits
        assert_ne!(fit(&[(-10.5, 1.0), (-3.5, 1.0), (3.5, 1.0), (10.5, 1.0)]).map(|x| x.0), Some("q".into()));
        // a doublet of triplets: d 10, t 2
        let dt: Vec<(f64, f64)> = [-5.0, 5.0].iter().flat_map(|c| [(c - 2.0, 0.5), (*c, 1.0), (c + 2.0, 0.5)]).collect();
        assert_eq!(fit(&dt).map(|x| x.0), Some("dt".into()));
        // a 0.4 Hz splitting is not worth naming: dt 6.9, 0.4 reads d 6.9
        let fine: Vec<(f64, f64)> = [-3.45, 3.45].iter().flat_map(|c| [(c - 0.4, 0.5), (*c, 1.0), (c + 0.4, 0.5)]).collect();
        assert_eq!(fit(&fine), Some(("d".into(), vec![6.9])));
        // nothing first-order
        assert_eq!(fit(&[(-9.0, 1.0), (-1.3, 1.0), (0.4, 1.0), (6.1, 1.0), (8.8, 1.0)]), None);
    }

    #[test]
    fn nucleus_labels() {
        assert_eq!(nucleus_label("1H"), "1H");
        assert_eq!(nucleus_label("H1"), "1H");
        assert_eq!(nucleus_label("^13C"), "13C");
        assert_eq!(nucleus_label("C13"), "13C");
        assert_eq!(nucleus_label(""), "1H");
    }

    #[test]
    fn removing_regions_keeps_assignments_aligned() {
        let mut doc = NmrDoc::new("x", NmrData::Fid(bench_nmr::sample_ethanol_1h()));
        doc.regions = vec![(4.0, 3.5), (2.7, 2.5), (1.3, 1.1)];
        doc.assignments.insert(2, vec![AtomId(0)]);
        doc.norm = Some(Norm { region: 2, value: 3.0 });
        doc.remove_region(0);
        assert_eq!(doc.assignments.get(&1), Some(&vec![AtomId(0)]));
        assert_eq!(doc.norm.map(|n| n.region), Some(1));
    }
}
