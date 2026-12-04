//! Analysis of a processed spectrum's real part: noise level, peak picking, integration and an
//! automatic integral-region finder.

use serde::{Deserialize, Serialize};

use crate::process::{detrended_rms, robust_noise};
use crate::{NmrError, Result, Spectrum, bad_param, finite};

/// Most peaks returned by [`pick_peaks`] (the tallest are kept).
const MAX_PEAKS_LIMIT: usize = 100_000;
/// Most regions accepted by [`integrate`].
const MAX_REGIONS: usize = 10_000;

/// Noise standard deviation of the real part, estimated from the whole spectrum: the lower
/// quartile of the RMS (about a fitted line) of 32 segments, so peaks and a sloping baseline barely
/// affect it.
pub fn noise_estimate(spec: &Spectrum) -> Result<f64> {
    spec.validate()?;
    Ok(robust_noise(&spec.real))
}

/// Standard deviation of the real part about a straight line over a signal-free ppm range.
pub fn noise_in_region(spec: &Spectrum, from_ppm: f64, to_ppm: f64) -> Result<f64> {
    spec.validate()?;
    let (i0, i1) = spec
        .index_range(finite("from ppm", from_ppm)?, finite("to ppm", to_ppm)?)
        .ok_or_else(|| bad_param("noise region", format!("{from_ppm}..{to_ppm} ppm is outside the spectrum")))?;
    let y = spec.real.get(i0..=i1).unwrap_or(&[]);
    if y.len() < 3 {
        return Err(bad_param("noise region", "needs at least 3 points"));
    }
    Ok(detrended_rms(y))
}

/// A picked peak.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Peak {
    /// Interpolated position.
    pub ppm: f64,
    /// Interpolated height of the real part.
    pub height: f64,
    /// Full width at half height in ppm.
    pub width_ppm: f64,
    /// Full width at half height in Hz (0 when the observe frequency is unknown).
    pub width_hz: f64,
    /// Index of the local maximum.
    pub index: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct PeakParams {
    /// A peak must exceed this many noise standard deviations.
    pub snr_threshold: f64,
    /// ...and this fraction of the tallest point in the searched range.
    pub min_relative_height: f64,
    /// Only search between these two ppm values (either order).
    pub region: Option<(f64, f64)>,
    /// Keep at most this many (the tallest).
    pub max_peaks: usize,
}

impl Default for PeakParams {
    fn default() -> Self {
        PeakParams { snr_threshold: 5.0, min_relative_height: 0.01, region: None, max_peaks: 1000 }
    }
}

/// Picks local maxima of the real part above `max(snr_threshold × noise, min_relative_height ×
/// tallest)`. Positions and heights come from a parabola through the maximum and its neighbours;
/// widths from linear interpolation at half height. Sorted from high to low ppm.
pub fn pick_peaks(spec: &Spectrum, params: &PeakParams) -> Result<Vec<Peak>> {
    spec.validate()?;
    let k = finite("SNR threshold", params.snr_threshold)?;
    let rel = finite("minimum relative height", params.min_relative_height)?;
    if k < 0.0 || !(0.0..=1.0).contains(&rel) {
        return Err(bad_param("peak threshold", "the SNR threshold must be ≥ 0 and the relative height within 0..1"));
    }
    if params.max_peaks == 0 || params.max_peaks > MAX_PEAKS_LIMIT {
        return Err(bad_param("max peaks", format!("must be 1..={MAX_PEAKS_LIMIT}")));
    }
    let y = &spec.real;
    let n = y.len();
    let (lo, hi) = match params.region {
        Some((a, b)) => spec.index_range(a, b).ok_or_else(|| bad_param("peak region", format!("{a}..{b} ppm is outside the spectrum")))?,
        None => (0, n - 1),
    };
    let tallest = y.get(lo..=hi).unwrap_or(&[]).iter().cloned().fold(0.0f64, f64::max);
    let threshold = (k * robust_noise(y)).max(rel * tallest);
    let at = |i: usize| y.get(i).copied().unwrap_or(0.0);
    let mut peaks = Vec::new();
    for i in lo.max(1)..hi.min(n - 2) + 1 {
        let (a, b, c) = (at(i - 1), at(i), at(i + 1));
        if !(b > a && b >= c && b > threshold && b > 0.0) {
            continue;
        }
        let denom = a - 2.0 * b + c;
        let delta = if denom < 0.0 { (0.5 * (a - c) / denom).clamp(-0.5, 0.5) } else { 0.0 };
        let height = b - 0.25 * (a - c) * delta;
        let half = height / 2.0;
        let mut l = i;
        while l > 0 && at(l) > half {
            l -= 1;
        }
        let left = if at(l) <= half && at(l + 1) > at(l) { l as f64 + (half - at(l)) / (at(l + 1) - at(l)) } else { l as f64 };
        let mut r = i;
        while r + 1 < n && at(r) > half {
            r += 1;
        }
        let right = if r > 0 && at(r) <= half && at(r - 1) > at(r) { r as f64 - (half - at(r)) / (at(r - 1) - at(r)) } else { r as f64 };
        let width_ppm = (right - left).max(0.0) * spec.ppm_per_point();
        peaks.push(Peak { ppm: spec.ppm_at(i as f64 + delta), height, width_ppm, width_hz: width_ppm * spec.observe_mhz, index: i });
    }
    if peaks.len() > params.max_peaks {
        peaks.sort_by(|p, q| q.height.total_cmp(&p.height));
        peaks.truncate(params.max_peaks);
    }
    peaks.sort_by(|p, q| q.ppm.total_cmp(&p.ppm));
    Ok(peaks)
}

/// One integral.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Integral {
    /// High end of the range.
    pub from_ppm: f64,
    /// Low end of the range.
    pub to_ppm: f64,
    /// Area of the real part (intensity × ppm).
    pub raw: f64,
    /// `raw` after normalisation (equal to `raw` without it).
    pub value: f64,
}

/// Scales all integrals so that integral `index` equals `value` (e.g. 3 for a methyl group).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct IntegralNorm {
    pub index: usize,
    pub value: f64,
}

/// Integrates the real part over each ppm range (either order) with the trapezoid rule.
pub fn integrate(spec: &Spectrum, regions: &[(f64, f64)], norm: Option<IntegralNorm>) -> Result<Vec<Integral>> {
    spec.validate()?;
    if regions.len() > MAX_REGIONS {
        return Err(bad_param("integral regions", format!("at most {MAX_REGIONS}")));
    }
    let dx = spec.ppm_per_point();
    let mut out = Vec::with_capacity(regions.len());
    for &(a, b) in regions {
        let (a, b) = (finite("integral start (ppm)", a)?, finite("integral end (ppm)", b)?);
        let (hi, lo) = if a >= b { (a, b) } else { (b, a) };
        let raw = match spec.index_range(hi, lo) {
            Some((i0, i1)) => {
                let ys = spec.real.get(i0..=i1).unwrap_or(&[]);
                let sum: f64 = ys.iter().sum();
                let ends = ys.first().copied().unwrap_or(0.0) + ys.last().copied().unwrap_or(0.0);
                (sum - 0.5 * ends) * dx
            }
            None => 0.0,
        };
        out.push(Integral { from_ppm: hi, to_ppm: lo, raw, value: raw });
    }
    if let Some(IntegralNorm { index, value }) = norm {
        let value = finite("normalised integral value", value)?;
        let reference = out.get(index).map(|i| i.raw).ok_or_else(|| bad_param("normalisation index", format!("no integral {index}")))?;
        if reference == 0.0 || !reference.is_finite() {
            return Err(NmrError::InvalidData(format!("integral {index} is zero: cannot normalise to it")));
        }
        let f = value / reference;
        for i in &mut out {
            i.value = i.raw * f;
        }
    }
    Ok(out)
}

/// The normalisation that makes the integrals closest to whole numbers of nuclei, preferring
/// fewer nuclei: each region in turn is tried as 1 to 6 nuclei, scored by how far the others land
/// from whole numbers plus a small charge per nucleus. Regions that come out near 0 are left as
/// impurities. `None` without a positive integral.
pub fn whole_number_norm(raws: &[f64]) -> Option<IntegralNorm> {
    let positive: Vec<(usize, f64)> = raws.iter().copied().enumerate().filter(|(_, r)| r.is_finite() && *r > 0.0).collect();
    let mut best: Option<(f64, IntegralNorm)> = None;
    for &(k, rk) in &positive {
        for m in 1..=6 {
            let unit = rk / f64::from(m);
            let xs: Vec<f64> = positive.iter().map(|(_, r)| r / unit).collect();
            if xs.iter().any(|x| *x > 60.0) {
                continue;
            }
            // Misfit relative to each count (5.24 is a fine 5, 1.26 is a poor 1).
            let misfit: f64 = xs.iter().map(|x| ((x - x.round()) / x.round().max(1.0)).powi(2)).sum();
            let nuclei: f64 = xs.iter().map(|x| x.round()).sum();
            let score = misfit + 0.002 * nuclei;
            if best.as_ref().is_none_or(|(s, _)| score < *s - 1e-12) {
                best = Some((score, IntegralNorm { index: k, value: f64::from(m) }));
            }
        }
    }
    best.map(|(_, n)| n)
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct RegionParams {
    /// Signal must exceed this many noise standard deviations...
    pub snr_threshold: f64,
    /// ...and this fraction of the tallest point.
    pub min_relative_height: f64,
    /// Extra margin added on both sides of each region, in ppm.
    pub pad_ppm: f64,
    /// Regions closer than this are merged, in ppm.
    pub merge_ppm: f64,
}

impl Default for RegionParams {
    fn default() -> Self {
        RegionParams { snr_threshold: 10.0, min_relative_height: 0.01, pad_ppm: 0.01, merge_ppm: 0.02 }
    }
}

/// Finds integral regions: runs of points above the threshold, widened while the signal stays
/// above a tenth of it (and above the noise), padded and merged. Returns `(high, low)` ppm pairs
/// from high to low ppm.
pub fn find_integral_regions(spec: &Spectrum, params: &RegionParams) -> Result<Vec<(f64, f64)>> {
    spec.validate()?;
    let k = finite("SNR threshold", params.snr_threshold)?;
    let rel = finite("minimum relative height", params.min_relative_height)?;
    let pad = finite("pad (ppm)", params.pad_ppm)?;
    let merge = finite("merge gap (ppm)", params.merge_ppm)?;
    if k < 0.0 || !(0.0..=1.0).contains(&rel) || pad < 0.0 || merge < 0.0 {
        return Err(bad_param("region parameters", "thresholds and widths must be non-negative, the relative height within 0..1"));
    }
    let y = &spec.real;
    let n = y.len();
    let at = |i: usize| y.get(i).copied().unwrap_or(0.0);
    let sigma = robust_noise(y);
    let tallest = y.iter().cloned().fold(0.0f64, f64::max);
    let threshold = (k * sigma).max(rel * tallest);
    if threshold <= 0.0 {
        return Ok(Vec::new());
    }
    let floor = (threshold * 0.1).max(2.0 * sigma);
    let step = spec.ppm_per_point();
    // Clamped to the length so huge widths cannot overflow the index arithmetic.
    let pad_pts = (pad / step).round().min(n as f64) as usize;
    let merge_pts = (merge / step).round().min(n as f64) as usize;
    let mut runs: Vec<(usize, usize)> = Vec::new();
    let mut i = 0;
    while i < n {
        if at(i) > threshold {
            let mut a = i;
            let mut b = i;
            while b + 1 < n && at(b + 1) > threshold {
                b += 1;
            }
            i = b + 1;
            while a > 0 && at(a - 1) > floor {
                a -= 1;
            }
            while b + 1 < n && at(b + 1) > floor {
                b += 1;
            }
            let a = a.saturating_sub(pad_pts);
            let b = (b + pad_pts).min(n - 1);
            match runs.last_mut() {
                Some(last) if a <= last.1 + merge_pts => last.1 = last.1.max(b),
                _ => runs.push((a, b)),
            }
        } else {
            i += 1;
        }
    }
    Ok(runs.into_iter().map(|(a, b)| (spec.ppm_at(a as f64), spec.ppm_at(b as f64))).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lorentz(n: usize, centres: &[(f64, f64)], width: f64) -> Spectrum {
        let real = (0..n)
            .map(|i| {
                let x = i as f64;
                centres.iter().map(|(c, h)| h / (1.0 + ((x - c) / (width / 2.0)).powi(2))).sum()
            })
            .collect();
        Spectrum { real, imag: None, first_ppm: 10.0, last_ppm: 0.0, observe_mhz: 400.0, nucleus: "1H".into(), solvent: String::new() }
    }

    #[test]
    fn picks_interpolated_peaks_with_widths() {
        let s = lorentz(1001, &[(200.3, 100.0), (700.0, 50.0)], 8.0);
        let peaks = pick_peaks(&s, &PeakParams::default()).unwrap();
        assert_eq!(peaks.len(), 2);
        assert!((peaks[0].ppm - s.ppm_at(200.3)).abs() < 0.2 * s.ppm_per_point());
        assert!((peaks[0].height - 100.0).abs() < 2.0);
        assert!((peaks[0].width_ppm / s.ppm_per_point() - 8.0).abs() < 0.3);
        assert!((peaks[0].width_hz - peaks[0].width_ppm * 400.0).abs() < 1e-9);
        assert!(peaks[0].ppm > peaks[1].ppm);
        let only = pick_peaks(&s, &PeakParams { region: Some((2.0, 4.0)), ..Default::default() }).unwrap();
        assert_eq!(only.len(), 1);
        assert!(pick_peaks(&s, &PeakParams { snr_threshold: f64::NAN, ..Default::default() }).is_err());
        assert!(pick_peaks(&s, &PeakParams { max_peaks: 0, ..Default::default() }).is_err());
        assert!(pick_peaks(&s, &PeakParams { region: Some((50.0, 60.0)), ..Default::default() }).is_err());
    }

    #[test]
    fn integrates_and_normalises() {
        let s = lorentz(2001, &[(500.0, 3.0), (1500.0, 1.0)], 6.0);
        let ints =
            integrate(&s, &[(s.ppm_at(400.0), s.ppm_at(600.0)), (s.ppm_at(1600.0), s.ppm_at(1400.0))], Some(IntegralNorm { index: 1, value: 1.0 })).unwrap();
        assert!((ints[0].value - 3.0).abs() < 0.01, "{}", ints[0].value);
        assert!((ints[1].value - 1.0).abs() < 1e-12);
        assert!(ints[0].from_ppm > ints[0].to_ppm);
        assert!(integrate(&s, &[(1.0, f64::NAN)], None).is_err());
        assert!(integrate(&s, &[(1.0, 2.0)], Some(IntegralNorm { index: 5, value: 1.0 })).is_err());
        assert!(integrate(&s, &[(50.0, 60.0)], Some(IntegralNorm { index: 0, value: 1.0 })).is_err());
    }

    #[test]
    fn finds_regions_and_noise() {
        let mut s = lorentz(4001, &[(1000.0, 10.0), (1010.0, 10.0), (3000.0, 5.0)], 4.0);
        // Deterministic pseudo-noise of known size.
        let mut state = 12345u64;
        for v in &mut s.real {
            // Sum of 12 uniforms: near-Gaussian with standard deviation 1.
            let mut g = -6.0;
            for _ in 0..12 {
                state = state.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                g += (state >> 11) as f64 / (1u64 << 53) as f64;
            }
            *v += g * 0.01;
        }
        let regions = find_integral_regions(&s, &RegionParams::default()).unwrap();
        assert_eq!(regions.len(), 2, "{regions:?}");
        assert!(regions[0].0 > s.ppm_at(1000.0) && regions[0].1 < s.ppm_at(1010.0));
        let sd = 0.01;
        let est = noise_estimate(&s).unwrap();
        assert!((est - sd).abs() < 0.2 * sd, "{est} vs {sd}");
        let local = noise_in_region(&s, s.ppm_at(1500.0), s.ppm_at(2500.0)).unwrap();
        assert!((local - sd).abs() < 0.1 * sd, "{local} vs {sd}");
        assert!(noise_in_region(&s, 50.0, 60.0).is_err());
        assert!(find_integral_regions(&s, &RegionParams { pad_ppm: -1.0, ..Default::default() }).is_err());
        let wide = find_integral_regions(&s, &RegionParams { pad_ppm: 1e300, merge_ppm: 1e300, ..Default::default() }).unwrap();
        assert_eq!(wide, vec![(s.first_ppm, s.last_ppm)]);
    }

    #[test]
    fn whole_numbers_beat_the_smallest_region() {
        // ethanol in D2O without the water: CH2 and CH3 measured 1.00 : 1.52
        let whole = |raws: &[f64]| -> Vec<f64> {
            let n = whole_number_norm(raws).unwrap();
            let unit = raws[n.index] / n.value;
            raws.iter().map(|r| (r / unit).round()).collect()
        };
        assert_eq!(whole(&[1.0, 1.52]), vec![2.0, 3.0]);
        // with a tiny impurity, the compound still comes out 1 : 1 : 3 (impurity ~0)
        assert_eq!(whole(&[0.98, 1.02, 0.04, 3.05]), vec![1.0, 1.0, 0.0, 3.0]);
        // ethylbenzene in DMSO as measured: aromatic, CH2, CH3 at 2.0 : 0.85 : 1.26 is 5 : 2 : 3
        assert_eq!(whole(&[2.0, 0.85, 1.26]), vec![5.0, 2.0, 3.0]);
        // aspirin's four aromatic CH, one CH3
        assert_eq!(whole(&[0.97, 1.03, 1.0, 0.99, 3.1]), vec![1.0, 1.0, 1.0, 1.0, 3.0]);
        assert!(whole_number_norm(&[]).is_none());
        assert!(whole_number_norm(&[0.0, -1.0, f64::NAN]).is_none());
    }
}
