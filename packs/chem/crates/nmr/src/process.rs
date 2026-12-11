//! Processing steps, each a pure function from data to new data: digital-filter group-delay
//! removal, zero filling, apodization, Fourier transform, phase correction (manual and automatic),
//! polynomial baseline correction and chemical-shift referencing.

use std::f64::consts::PI;

use rustfft::FftPlannerScalar;
use serde::{Deserialize, Serialize};

use crate::{Complex64, Fid, MAX_POINTS, NmrError, Result, Spectrum, bad_param, finite};

/// One code path on every machine (issue #5): `FftPlanner::new` picks AVX, SSE or NEON code by
/// what the processor has, and each path sums in its own order; the scalar planner does not look.
fn fft_in_place(data: &mut [Complex64], inverse: bool) {
    let mut planner = FftPlannerScalar::<f64>::new();
    let plan = if inverse { planner.plan_fft_inverse(data.len()) } else { planner.plan_fft_forward(data.len()) };
    plan.process(data);
}

/// Signed frequency index of DFT bin `k` of `n`: `0, 1, .., -2, -1`.
fn signed_bin(k: usize, n: usize) -> f64 {
    if k < n.div_ceil(2) { k as f64 } else { k as f64 - n as f64 }
}

/// Removes the group delay of a digital filter: the FID is shifted `group_delay` points earlier
/// (fractional shifts by a linear phase in the frequency domain), and the points that wrap round
/// to the end are zeroed. The result has `group_delay = 0`.
pub fn remove_group_delay(fid: &Fid) -> Result<Fid> {
    fid.validate()?;
    let gd = fid.group_delay;
    if gd == 0.0 {
        return Ok(fid.clone());
    }
    let n = fid.len();
    let mut data = fid.points.clone();
    fft_in_place(&mut data, false);
    for (k, z) in data.iter_mut().enumerate() {
        *z *= Complex64::from_polar(1.0, 2.0 * PI * signed_bin(k, n) * gd / n as f64);
    }
    fft_in_place(&mut data, true);
    let inv = 1.0 / n as f64;
    let tail = (gd.ceil() as usize).min(n);
    for (i, z) in data.iter_mut().enumerate() {
        *z = if i >= n - tail { Complex64::new(0.0, 0.0) } else { *z * inv };
    }
    Ok(Fid { points: data, group_delay: 0.0, ..fid.clone() })
}

/// How many points to zero fill to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(tag = "mode", content = "size", rename_all = "snake_case")]
pub enum ZeroFill {
    /// Leave the length alone.
    None,
    /// The smallest power of two at least as long as the FID.
    NextPowerOfTwo,
    /// The smallest power of two at least twice as long as the FID (the usual choice).
    #[default]
    DoubleToPowerOfTwo,
    /// Exactly this many points (at least the FID length).
    Size(usize),
}

/// Appends zeros to the FID (more points, finer digital resolution after the transform).
pub fn zero_fill(fid: &Fid, mode: ZeroFill) -> Result<Fid> {
    fid.validate()?;
    let n = fid.len();
    let target = match mode {
        ZeroFill::None => n,
        ZeroFill::NextPowerOfTwo => n.checked_next_power_of_two().unwrap_or(usize::MAX),
        ZeroFill::DoubleToPowerOfTwo => n.saturating_mul(2).checked_next_power_of_two().unwrap_or(usize::MAX),
        ZeroFill::Size(s) => s,
    };
    if target > MAX_POINTS {
        return Err(NmrError::TooLarge { points: target, max: MAX_POINTS });
    }
    if target < n {
        return Err(bad_param("zero fill size", format!("{target} is shorter than the FID ({n} points)")));
    }
    let mut points = fid.points.clone();
    points.resize(target, Complex64::new(0.0, 0.0));
    Ok(Fid { points, ..fid.clone() })
}

/// Window functions applied to the FID before the transform.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Apodization {
    /// Exponential line broadening in Hz, `exp(-π·lb·t)` (negative sharpens lines; 0 is off).
    pub exponential_hz: f64,
    /// Gaussian broadening in Hz: the full width at half height of the Gaussian line it imposes,
    /// `exp(-(π·gb·t)² / (4 ln 2))` (0 is off).
    pub gaussian_hz: f64,
}

impl Default for Apodization {
    fn default() -> Self {
        Apodization { exponential_hz: 0.3, gaussian_hz: 0.0 }
    }
}

/// Multiplies the FID by the window: trades resolution for signal-to-noise.
pub fn apodize(fid: &Fid, apod: &Apodization) -> Result<Fid> {
    fid.validate()?;
    let lb = finite("exponential line broadening (Hz)", apod.exponential_hz)?;
    let gb = finite("Gaussian broadening (Hz)", apod.gaussian_hz)?;
    if lb.abs() > 1e4 {
        return Err(bad_param("exponential line broadening (Hz)", format!("{lb} is outside -10000..10000")));
    }
    if !(0.0..=1e4).contains(&gb) {
        return Err(bad_param("Gaussian broadening (Hz)", format!("{gb} is outside 0..10000")));
    }
    let dt = fid.dwell_s();
    let g = (PI * gb).powi(2) / (4.0 * 2f64.ln());
    let mut points = fid.points.clone();
    for (i, z) in points.iter_mut().enumerate() {
        let t = i as f64 * dt;
        let w = (-PI * lb * t - g * t * t).exp();
        *z *= w;
        if !z.re.is_finite() || !z.im.is_finite() {
            return Err(bad_param("exponential line broadening (Hz)", format!("{lb} Hz makes the FID overflow")));
        }
    }
    Ok(Fid { points, ..fid.clone() })
}

/// Fourier transforms the FID into a complex spectrum.
///
/// `first_point_scale` multiplies the first point before the transform (0.5 removes the baseline
/// offset that the discrete transform otherwise adds). Frequencies are ordered so that index 0 is
/// the highest frequency, i.e. the highest ppm: point `i` of `n` sits at
/// `carrier_ppm + (n - 1 - i - n/2) · (sw / n) / observe_mhz` (integer `n/2`).
pub fn fft(fid: &Fid, first_point_scale: f64) -> Result<Spectrum> {
    fid.validate()?;
    let scale = finite("first point scale", first_point_scale)?;
    if !(0.0..=2.0).contains(&scale) {
        return Err(bad_param("first point scale", format!("{scale} is outside 0..2")));
    }
    let n = fid.len();
    let mut data = fid.points.clone();
    if let Some(z) = data.first_mut() {
        *z *= scale;
    }
    fft_in_place(&mut data, false);
    let h = n / 2;
    let mut real = Vec::with_capacity(n);
    let mut imag = Vec::with_capacity(n);
    for i in 0..n {
        // Shifted (ascending frequency) index s, then the raw bin k it came from.
        let s = n - 1 - i;
        let k = (s + n - h) % n;
        let z = data.get(k).copied().unwrap_or_default();
        real.push(z.re);
        imag.push(z.im);
    }
    let hz_per_ppm = fid.observe_mhz;
    let df = fid.spectral_width_hz / n as f64;
    let first_ppm = fid.carrier_ppm + ((n - 1 - h) as f64) * df / hz_per_ppm;
    let last_ppm = fid.carrier_ppm - (h as f64) * df / hz_per_ppm;
    let spec =
        Spectrum { real, imag: Some(imag), first_ppm, last_ppm, observe_mhz: fid.observe_mhz, nucleus: fid.nucleus.clone(), solvent: fid.solvent.clone() };
    spec.validate()?;
    Ok(spec)
}

/// Zero- and first-order phase correction in degrees. The phase applied at `ppm` is
/// `p0_deg + p1_deg · (ppm − pivot_ppm) / (first_ppm − last_ppm)`: `p1_deg` is the phase change
/// across the whole spectral width, increasing towards high ppm, and is zero at the pivot.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct PhaseCorrection {
    pub p0_deg: f64,
    pub p1_deg: f64,
    pub pivot_ppm: f64,
}

fn require_imag(spec: &Spectrum) -> Result<&[f64]> {
    spec.imag.as_deref().ok_or_else(|| NmrError::InvalidData("phasing needs a complex spectrum; this one has no imaginary part (see hilbert_imaginary)".into()))
}

/// Rotates every point by its phase: `z · exp(i·φ(ppm))`.
pub fn phase(spec: &Spectrum, ph: &PhaseCorrection) -> Result<Spectrum> {
    spec.validate()?;
    let imag = require_imag(spec)?;
    let p0 = finite("p0 (degrees)", ph.p0_deg)?.to_radians();
    let p1 = finite("p1 (degrees)", ph.p1_deg)?.to_radians();
    let pivot = finite("pivot (ppm)", ph.pivot_ppm)?;
    let width = spec.first_ppm - spec.last_ppm;
    let mut re = Vec::with_capacity(spec.len());
    let mut im = Vec::with_capacity(spec.len());
    for (i, (&a, &b)) in spec.real.iter().zip(imag).enumerate() {
        let phi = p0 + p1 * (spec.ppm_at(i as f64) - pivot) / width;
        let z = Complex64::new(a, b) * Complex64::from_polar(1.0, phi);
        re.push(z.re);
        im.push(z.im);
    }
    Ok(Spectrum { real: re, imag: Some(im), ..spec.clone() })
}

/// Settings for automatic phasing.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct AutoPhaseParams {
    /// Also fit the first-order phase (otherwise only p0).
    pub first_order: bool,
    /// Largest |p1| searched, in degrees.
    pub max_p1_deg: f64,
}

impl Default for AutoPhaseParams {
    fn default() -> Self {
        AutoPhaseParams { first_order: true, max_p1_deg: 360.0 }
    }
}

/// Entropy-and-negativity score of the real part after phasing (lower is better): the Shannon
/// entropy of the normalised absolute first derivative, plus a penalty on negative intensity,
/// in the spirit of entropy-minimisation phasing (ACME). Works on data scaled to a maximum
/// magnitude of 1.
struct PhaseScorer {
    re: Vec<f64>,
    im: Vec<f64>,
    pivot_index: f64,
    buf: Vec<f64>,
}

impl PhaseScorer {
    const GAMMA: f64 = 1000.0;

    fn score(&mut self, p0_deg: f64, p1_deg: f64) -> f64 {
        let n = self.re.len();
        let p0 = p0_deg.to_radians();
        // φ_i = p0 + p1 (pivot - i) / (n - 1), stepping by a fixed rotation and re-anchored often.
        let dphi = -p1_deg.to_radians() / (n.max(2) - 1) as f64;
        let step = Complex64::from_polar(1.0, dphi);
        let mut rot = Complex64::new(1.0, 0.0);
        let mut penalty = 0.0;
        for i in 0..n {
            if i % 256 == 0 {
                rot = Complex64::from_polar(1.0, p0 + dphi * (i as f64 - self.pivot_index));
            }
            let a = self.re.get(i).copied().unwrap_or(0.0);
            let b = self.im.get(i).copied().unwrap_or(0.0);
            let r = a * rot.re - b * rot.im;
            if r < 0.0 {
                penalty += r * r;
            }
            if let Some(slot) = self.buf.get_mut(i) {
                *slot = r;
            }
            rot *= step;
        }
        let total: f64 = self.buf.windows(2).map(|w| (w[1] - w[0]).abs()).sum();
        let mut entropy = 0.0;
        if total > 0.0 {
            for w in self.buf.windows(2) {
                let h = (w[1] - w[0]).abs() / total;
                if h > 0.0 {
                    entropy -= h * h.ln();
                }
            }
        }
        entropy + Self::GAMMA * penalty
    }
}

/// Nelder–Mead downhill simplex in one or two dimensions.
fn nelder_mead(f: &mut dyn FnMut(&[f64]) -> f64, start: &[f64], step: &[f64], iterations: usize) -> (Vec<f64>, f64) {
    let d = start.len();
    let mut simplex: Vec<(Vec<f64>, f64)> = Vec::with_capacity(d + 1);
    simplex.push((start.to_vec(), f(start)));
    for j in 0..d {
        let mut p = start.to_vec();
        if let (Some(x), Some(s)) = (p.get_mut(j), step.get(j)) {
            *x += s;
        }
        let v = f(&p);
        simplex.push((p, v));
    }
    let combine = |a: &[f64], b: &[f64], t: f64| a.iter().zip(b).map(|(x, y)| x + t * (y - x)).collect::<Vec<f64>>();
    for _ in 0..iterations {
        simplex.sort_by(|a, b| a.1.total_cmp(&b.1));
        let (Some(best), Some(worst)) = (simplex.first().cloned(), simplex.last().cloned()) else { break };
        let spread = simplex.iter().flat_map(|(p, _)| p.iter().zip(&best.0).map(|(x, y)| (x - y).abs())).fold(0.0f64, f64::max);
        if spread < 1e-3 {
            break;
        }
        let mut centroid = vec![0.0; d];
        for (p, _) in simplex.iter().take(d) {
            for (c, x) in centroid.iter_mut().zip(p) {
                *c += x / d as f64;
            }
        }
        let second_worst = simplex.get(d.saturating_sub(1)).map(|s| s.1).unwrap_or(worst.1);
        let reflected = combine(&centroid, &worst.0, -1.0);
        let fr = f(&reflected);
        let replacement = if fr < best.1 {
            let expanded = combine(&centroid, &worst.0, -2.0);
            let fe = f(&expanded);
            if fe < fr { Some((expanded, fe)) } else { Some((reflected, fr)) }
        } else if fr < second_worst {
            Some((reflected, fr))
        } else {
            let contracted = combine(&centroid, &worst.0, 0.5);
            let fc = f(&contracted);
            if fc < worst.1 { Some((contracted, fc)) } else { None }
        };
        match replacement {
            Some(r) => {
                if let Some(last) = simplex.last_mut() {
                    *last = r;
                }
            }
            None => {
                for s in simplex.iter_mut().skip(1) {
                    let p = combine(&best.0, &s.0, 0.5);
                    let v = f(&p);
                    *s = (p, v);
                }
            }
        }
    }
    simplex.sort_by(|a, b| a.1.total_cmp(&b.1));
    simplex.into_iter().next().unwrap_or((start.to_vec(), f64::INFINITY))
}

fn wrap_degrees(d: f64) -> f64 {
    let w = (d + 180.0).rem_euclid(360.0) - 180.0;
    if w == -180.0 { 180.0 } else { w }
}

/// Finds the phase correction that makes the spectrum absorptive and positive: a coarse grid over
/// p0 (and p1) followed by simplex refinement of the entropy-and-negativity score. The pivot is the
/// point of largest magnitude. Returns the phased spectrum and the correction applied.
pub fn auto_phase(spec: &Spectrum, params: &AutoPhaseParams) -> Result<(Spectrum, PhaseCorrection)> {
    spec.validate()?;
    let imag = require_imag(spec)?;
    let max_p1 = finite("maximum p1 (degrees)", params.max_p1_deg)?;
    if !(0.0..=36000.0).contains(&max_p1) {
        return Err(bad_param("maximum p1 (degrees)", format!("{max_p1} is outside 0..36000")));
    }
    let n = spec.len();
    let (mut pivot_index, mut peak) = (0usize, 0.0f64);
    for (i, (a, b)) in spec.real.iter().zip(imag).enumerate() {
        let m = a.hypot(*b);
        if m > peak {
            peak = m;
            pivot_index = i;
        }
    }
    if peak == 0.0 {
        return Ok((spec.clone(), PhaseCorrection { pivot_ppm: spec.ppm_at(0.0), ..Default::default() }));
    }
    let mut scorer = PhaseScorer {
        re: spec.real.iter().map(|v| v / peak).collect(),
        im: imag.iter().map(|v| v / peak).collect(),
        pivot_index: pivot_index as f64,
        buf: vec![0.0; n],
    };
    let fit_p1 = params.first_order && max_p1 > 0.0;
    let p1_values: Vec<f64> = if fit_p1 { (-8..=8).map(|k| k as f64 * max_p1 / 8.0).collect() } else { vec![0.0] };
    let mut grid: Vec<(f64, f64, f64)> = Vec::new();
    for p1 in &p1_values {
        for k in 0..24 {
            let p0 = -180.0 + 15.0 * k as f64;
            grid.push((p0, *p1, scorer.score(p0, *p1)));
        }
    }
    grid.sort_by(|a, b| a.2.total_cmp(&b.2));
    let mut best = (0.0, 0.0, f64::INFINITY);
    for &(p0, p1, _) in grid.iter().take(3) {
        let (x, v) = if fit_p1 {
            let mut f = |x: &[f64]| {
                let p1 = x.get(1).copied().unwrap_or(0.0);
                if p1.abs() > max_p1 * 1.5 { f64::INFINITY } else { scorer.score(x.first().copied().unwrap_or(0.0), p1) }
            };
            nelder_mead(&mut f, &[p0, p1], &[7.5, (max_p1 / 16.0).max(1.0)], 300)
        } else {
            let mut f = |x: &[f64]| scorer.score(x.first().copied().unwrap_or(0.0), 0.0);
            nelder_mead(&mut f, &[p0], &[7.5], 200)
        };
        if v < best.2 {
            best = (x.first().copied().unwrap_or(0.0), x.get(1).copied().unwrap_or(0.0), v);
        }
    }
    let correction = PhaseCorrection { p0_deg: wrap_degrees(best.0), p1_deg: best.1, pivot_ppm: spec.ppm_at(pivot_index as f64) };
    Ok((phase(spec, &correction)?, correction))
}

/// Rebuilds the imaginary part of a real spectrum by the Hilbert transform, so a real-only
/// spectrum (e.g. from a JCAMP-DX `##XYDATA` file) can be phased.
pub fn hilbert_imaginary(spec: &Spectrum) -> Result<Spectrum> {
    spec.validate()?;
    let n = spec.len();
    let mut data: Vec<Complex64> = spec.real.iter().map(|&v| Complex64::new(v, 0.0)).collect();
    fft_in_place(&mut data, false);
    // Analytic signal: keep DC (and Nyquist), double positive frequencies, drop negative ones.
    for (k, z) in data.iter_mut().enumerate() {
        let w = if k == 0 || (n.is_multiple_of(2) && k == n / 2) {
            1.0
        } else if k < n.div_ceil(2) {
            2.0
        } else {
            0.0
        };
        *z *= w;
    }
    fft_in_place(&mut data, true);
    // The imaginary part of the analytic signal is the dispersion in this module's sign convention.
    let imag = data.iter().map(|z| z.im / n as f64).collect();
    Ok(Spectrum { imag: Some(imag), ..spec.clone() })
}

/// Settings for polynomial baseline correction.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct BaselineParams {
    /// Polynomial order, 0..=8.
    pub order: usize,
}

impl Default for BaselineParams {
    fn default() -> Self {
        BaselineParams { order: 3 }
    }
}

/// Robust noise level of a series: the series is cut into up to 32 segments, each gives the RMS
/// about its own least-squares line, and the lower quartile of those is returned. Segments holding
/// peaks score high and are ignored, a sloping baseline does not count as noise, and (unlike
/// estimates from point-to-point differences) it stays right for zero-filled spectra whose
/// neighbouring points are correlated.
pub(crate) fn robust_noise(values: &[f64]) -> f64 {
    let n = values.len();
    if n < 8 {
        return 0.0;
    }
    let seg = (n / 32).max(8);
    let mut rms: Vec<f64> = values.chunks(seg).filter(|c| c.len() >= 4).map(detrended_rms).collect();
    if rms.is_empty() {
        return 0.0;
    }
    rms.sort_by(|a, b| a.total_cmp(b));
    rms.get((rms.len() - 1) / 4).copied().unwrap_or(0.0)
}

/// RMS of the residuals about the least-squares line through `y`.
pub(crate) fn detrended_rms(y: &[f64]) -> f64 {
    let n = y.len();
    if n < 3 {
        return 0.0;
    }
    let nf = n as f64;
    let mx = (nf - 1.0) / 2.0;
    let my = y.iter().sum::<f64>() / nf;
    let (mut sxy, mut sxx) = (0.0, 0.0);
    for (i, v) in y.iter().enumerate() {
        let dx = i as f64 - mx;
        sxy += dx * (v - my);
        sxx += dx * dx;
    }
    let slope = if sxx > 0.0 { sxy / sxx } else { 0.0 };
    let ss: f64 = y.iter().enumerate().map(|(i, v)| (v - my - slope * (i as f64 - mx)).powi(2)).sum();
    (ss / (nf - 2.0)).sqrt()
}

/// Grows a mask by `w` points on each side.
fn dilate(mask: &[bool], w: usize) -> Vec<bool> {
    let n = mask.len();
    let mut out = vec![false; n];
    let mut last_set: Option<usize> = None;
    for i in 0..n {
        if mask.get(i).copied().unwrap_or(false) {
            last_set = Some(i);
        }
        if last_set.is_some_and(|j| i - j <= w)
            && let Some(o) = out.get_mut(i)
        {
            *o = true;
        }
    }
    let mut next_set: Option<usize> = None;
    for i in (0..n).rev() {
        if mask.get(i).copied().unwrap_or(false) {
            next_set = Some(i);
        }
        if next_set.is_some_and(|j| j - i <= w)
            && let Some(o) = out.get_mut(i)
        {
            *o = true;
        }
    }
    out
}

/// Least-squares fit of Chebyshev polynomials on x in [-1, 1] to the unmasked points.
fn fit_chebyshev(y: &[f64], use_point: &[bool], order: usize) -> Option<Vec<f64>> {
    let n = y.len();
    let m = order + 1;
    let x_of = |i: usize| 2.0 * i as f64 / (n.max(2) - 1) as f64 - 1.0;
    let basis = |x: f64, out: &mut [f64]| {
        let mut t0 = 1.0;
        let mut t1 = x;
        for (k, o) in out.iter_mut().enumerate() {
            *o = match k {
                0 => 1.0,
                1 => x,
                _ => {
                    let t2 = 2.0 * x * t1 - t0;
                    t0 = t1;
                    t1 = t2;
                    t2
                }
            };
        }
    };
    let mut ata = vec![0.0; m * m];
    let mut aty = vec![0.0; m];
    let mut row = vec![0.0; m];
    let mut count = 0;
    for i in 0..n {
        if !use_point.get(i).copied().unwrap_or(false) {
            continue;
        }
        count += 1;
        basis(x_of(i), &mut row);
        let yi = y.get(i).copied().unwrap_or(0.0);
        for a in 0..m {
            let ra = row.get(a).copied().unwrap_or(0.0);
            if let Some(v) = aty.get_mut(a) {
                *v += ra * yi;
            }
            for b in 0..m {
                if let Some(v) = ata.get_mut(a * m + b) {
                    *v += ra * row.get(b).copied().unwrap_or(0.0);
                }
            }
        }
    }
    if count < m * 2 {
        return None;
    }
    let coeffs = solve(ata, aty, m)?;
    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        basis(x_of(i), &mut row);
        out.push(row.iter().zip(&coeffs).map(|(r, c)| r * c).sum());
    }
    Some(out)
}

/// Gaussian elimination with partial pivoting on an m×m system.
fn solve(mut a: Vec<f64>, mut b: Vec<f64>, m: usize) -> Option<Vec<f64>> {
    let at = |a: &Vec<f64>, r: usize, c: usize| a.get(r * m + c).copied().unwrap_or(0.0);
    for col in 0..m {
        let pivot = (col..m).max_by(|&r1, &r2| at(&a, r1, col).abs().total_cmp(&at(&a, r2, col).abs()))?;
        if at(&a, pivot, col).abs() < 1e-300 {
            return None;
        }
        for c in 0..m {
            a.swap(col * m + c, pivot * m + c);
        }
        b.swap(col, pivot);
        let d = at(&a, col, col);
        for r in col + 1..m {
            let f = at(&a, r, col) / d;
            for c in col..m {
                let v = at(&a, col, c);
                if let Some(x) = a.get_mut(r * m + c) {
                    *x -= f * v;
                }
            }
            let bc = b.get(col).copied().unwrap_or(0.0);
            if let Some(x) = b.get_mut(r) {
                *x -= f * bc;
            }
        }
    }
    let mut x = vec![0.0; m];
    for r in (0..m).rev() {
        let s: f64 = (r + 1..m).map(|c| at(&a, r, c) * x.get(c).copied().unwrap_or(0.0)).sum();
        let v = (b.get(r).copied().unwrap_or(0.0) - s) / at(&a, r, r);
        if !v.is_finite() {
            return None;
        }
        if let Some(xr) = x.get_mut(r) {
            *xr = v;
        }
    }
    Some(x)
}

/// Fits the baseline of the real part: signal regions are detected from the smoothed derivative
/// and then refined by iterative clipping of points far above the fit; a Chebyshev polynomial is
/// fitted to the remaining signal-free points. Returns the baseline, one value per point.
pub fn fit_baseline(spec: &Spectrum, params: &BaselineParams) -> Result<Vec<f64>> {
    spec.validate()?;
    if params.order > 8 {
        return Err(bad_param("baseline order", format!("{} is above the maximum of 8", params.order)));
    }
    let y = &spec.real;
    let n = y.len();
    let max = y.iter().fold(0.0f64, |m, v| m.max(v.abs()));
    let sigma = robust_noise(y).max(max * 1e-6).max(f64::MIN_POSITIVE);
    // Derivative-based first guess: signal where the smoothed |dy| stands out of the noise.
    let w = (n / 2048).max(2);
    let deriv: Vec<f64> = (0..n)
        .map(|i| {
            let a = y.get(i.saturating_sub(1)).copied().unwrap_or(0.0);
            let b = y.get((i + 1).min(n - 1)).copied().unwrap_or(0.0);
            (b - a).abs() / 2.0
        })
        .collect();
    let mut csum = Vec::with_capacity(n + 1);
    csum.push(0.0);
    for d in &deriv {
        csum.push(csum.last().copied().unwrap_or(0.0) + d);
    }
    let smooth = |i: usize| {
        let lo = i.saturating_sub(w);
        let hi = (i + w + 1).min(n);
        (csum.get(hi).copied().unwrap_or(0.0) - csum.get(lo).copied().unwrap_or(0.0)) / (hi - lo) as f64
    };
    let signal: Vec<bool> = (0..n).map(|i| smooth(i) > 3.0 * sigma).collect();
    let mut signal = dilate(&signal, w * 4);
    let mut baseline = vec![0.0; n];
    for _ in 0..20 {
        let free: Vec<bool> = signal.iter().map(|s| !s).collect();
        let Some(fit) = fit_chebyshev(y, &free, params.order) else {
            return Err(NmrError::InvalidData("too few signal-free points to fit a baseline".into()));
        };
        let mut changed = false;
        let mut grow = vec![false; n];
        for i in 0..n {
            let r = y.get(i).copied().unwrap_or(0.0) - fit.get(i).copied().unwrap_or(0.0);
            // One-sided: signals stand above the baseline. Clipping points below the fit too would
            // let a bad fit eat its own support and run away at the edges.
            if r > 4.0 * sigma && !signal.get(i).copied().unwrap_or(true) {
                if let Some(g) = grow.get_mut(i) {
                    *g = true;
                }
                changed = true;
            }
        }
        baseline = fit;
        if !changed {
            break;
        }
        let grow = dilate(&grow, w);
        let mut next = signal.clone();
        for (s, g) in next.iter_mut().zip(grow) {
            *s |= g;
        }
        // Keep at least a tenth of the spectrum as baseline support.
        if next.iter().filter(|s| !**s).count() < n / 10 {
            break;
        }
        signal = next;
    }
    Ok(baseline)
}

/// Subtracts the fitted polynomial baseline from the real part (the imaginary part is kept).
pub fn baseline_correct(spec: &Spectrum, params: &BaselineParams) -> Result<Spectrum> {
    let baseline = fit_baseline(spec, params)?;
    let real = spec.real.iter().zip(&baseline).map(|(y, b)| y - b).collect();
    Ok(Spectrum { real, ..spec.clone() })
}

/// Shifts the ppm axis so that `observed_ppm` lands on `target_ppm` (e.g. TMS at 0.00, CDCl3 at
/// 7.26).
pub fn reference(spec: &Spectrum, observed_ppm: f64, target_ppm: f64) -> Result<Spectrum> {
    spec.validate()?;
    let shift = finite("target ppm", target_ppm)? - finite("observed ppm", observed_ppm)?;
    if shift.abs() > 1e6 {
        return Err(bad_param("target ppm", format!("a shift of {shift} ppm is out of range")));
    }
    let out = Spectrum { first_ppm: spec.first_ppm + shift, last_ppm: spec.last_ppm + shift, ..spec.clone() };
    out.validate()?;
    Ok(out)
}

/// References on the tallest point of the real part within `window_ppm` of `approx_ppm`
/// (e.g. find TMS near 0 and set it to exactly 0.00).
pub fn reference_nearest_peak(spec: &Spectrum, approx_ppm: f64, window_ppm: f64, target_ppm: f64) -> Result<Spectrum> {
    spec.validate()?;
    let a = finite("approximate ppm", approx_ppm)?;
    let w = finite("window (ppm)", window_ppm)?.abs();
    let (i0, i1) = spec.index_range(a - w, a + w).ok_or_else(|| bad_param("approximate ppm", format!("{a} ± {w} ppm is outside the spectrum")))?;
    let best = (i0..=i1).max_by(|&x, &y| spec.real.get(x).copied().unwrap_or(0.0).total_cmp(&spec.real.get(y).copied().unwrap_or(0.0)));
    let best = best.ok_or_else(|| bad_param("approximate ppm", "empty window"))?;
    reference(spec, spec.ppm_at(best as f64), target_ppm)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(n: usize, offset_hz: f64, sw: f64, lw: f64) -> Fid {
        let dt = 1.0 / sw;
        let points = (0..n)
            .map(|j| {
                let t = j as f64 * dt;
                Complex64::from_polar((-PI * lw * t).exp(), 2.0 * PI * offset_hz * t)
            })
            .collect();
        Fid { points, spectral_width_hz: sw, observe_mhz: 400.0, nucleus: "1H".into(), carrier_ppm: 5.0, group_delay: 0.0, solvent: String::new() }
    }

    fn argmax(v: &[f64]) -> usize {
        (0..v.len()).max_by(|&a, &b| v[a].total_cmp(&v[b])).unwrap()
    }

    #[test]
    fn fft_puts_positive_offsets_at_higher_ppm() {
        for n in [1024usize, 1023] {
            // +400 Hz at 400 MHz is carrier + 1 ppm; -800 Hz is carrier - 2 ppm.
            for (hz, ppm) in [(400.0, 6.0), (-800.0, 3.0), (0.0, 5.0)] {
                let s = fft(&tone(n, hz, 4000.0, 2.0), 0.5).unwrap();
                let i = argmax(&s.real);
                assert!((s.ppm_at(i as f64) - ppm).abs() <= s.ppm_per_point() * 0.51, "n={n} hz={hz}: {}", s.ppm_at(i as f64));
                assert!(s.first_ppm > s.last_ppm);
            }
        }
        let s = fft(&tone(1024, 0.0, 4000.0, 2.0), 0.5).unwrap();
        // 10 ppm wide (4000 Hz / 400 MHz), the carrier at 5 ppm just right of the centre.
        assert!((s.first_ppm - s.last_ppm - 10.0 * 1023.0 / 1024.0).abs() < 1e-9);
    }

    #[test]
    fn zero_fill_sizes() {
        let f = tone(1000, 0.0, 4000.0, 2.0);
        assert_eq!(zero_fill(&f, ZeroFill::NextPowerOfTwo).unwrap().len(), 1024);
        assert_eq!(zero_fill(&f, ZeroFill::DoubleToPowerOfTwo).unwrap().len(), 2048);
        assert_eq!(zero_fill(&f, ZeroFill::Size(1500)).unwrap().len(), 1500);
        assert_eq!(zero_fill(&f, ZeroFill::None).unwrap().len(), 1000);
        assert!(zero_fill(&f, ZeroFill::Size(10)).is_err());
        assert!(zero_fill(&f, ZeroFill::Size(usize::MAX)).is_err());
        assert!(zero_fill(&f, ZeroFill::Size(MAX_POINTS + 1)).is_err());
    }

    #[test]
    fn apodization_and_parameters() {
        let f = tone(256, 0.0, 1000.0, 0.0);
        let a = apodize(&f, &Apodization { exponential_hz: 10.0, gaussian_hz: 5.0 }).unwrap();
        assert_eq!(a.points[0], f.points[0]);
        assert!(a.points[255].norm() < f.points[255].norm());
        assert!(apodize(&f, &Apodization { exponential_hz: f64::NAN, gaussian_hz: 0.0 }).is_err());
        assert!(apodize(&f, &Apodization { exponential_hz: 0.0, gaussian_hz: -1.0 }).is_err());
        assert!(apodize(&f, &Apodization { exponential_hz: 1e9, gaussian_hz: 0.0 }).is_err());
        assert!(fft(&f, f64::INFINITY).is_err());
        assert!(fft(&f, 3.0).is_err());
    }

    #[test]
    fn phase_round_trips_and_rejects_real_spectra() {
        let s = fft(&tone(512, 300.0, 4000.0, 3.0), 0.5).unwrap();
        let ph = PhaseCorrection { p0_deg: 33.0, p1_deg: -71.0, pivot_ppm: 4.2 };
        let back = phase(&phase(&s, &ph).unwrap(), &PhaseCorrection { p0_deg: -33.0, p1_deg: 71.0, pivot_ppm: 4.2 }).unwrap();
        for (a, b) in s.real.iter().zip(&back.real) {
            assert!((a - b).abs() < 1e-9);
        }
        let real_only = Spectrum { imag: None, ..s.clone() };
        assert!(phase(&real_only, &ph).is_err());
        assert!(auto_phase(&real_only, &AutoPhaseParams::default()).is_err());
        assert!(phase(&s, &PhaseCorrection { p0_deg: f64::NAN, ..ph }).is_err());
    }

    #[test]
    fn hilbert_rebuilds_the_dispersion() {
        let s = fft(&tone(4096, 120.0, 4000.0, 4.0), 0.5).unwrap();
        let rebuilt = hilbert_imaginary(&Spectrum { imag: None, ..s.clone() }).unwrap();
        let im = s.imag.as_ref().unwrap();
        let re_im = rebuilt.imag.as_ref().unwrap();
        let max = im.iter().fold(0.0f64, |m, v| m.max(v.abs()));
        // Compare away from the edges, where the periodic transform wraps.
        for i in 1000..3000 {
            assert!((im[i] - re_im[i]).abs() < 0.02 * max, "point {i}: {} vs {}", im[i], re_im[i]);
        }
    }

    #[test]
    fn group_delay_is_removed() {
        // Signal delayed by a fractional number of points, zeros before it.
        let n = 2048;
        let sw = 4000.0;
        let gd = 20.6;
        let points = (0..n)
            .map(|j| {
                let t = (j as f64 - gd) / sw;
                if t < 0.0 { Complex64::new(0.0, 0.0) } else { Complex64::from_polar((-PI * 3.0 * t).exp(), 2.0 * PI * 250.0 * t) }
            })
            .collect();
        let fid = Fid { points, spectral_width_hz: sw, observe_mhz: 400.0, nucleus: "1H".into(), carrier_ppm: 5.0, group_delay: gd, solvent: String::new() };
        let fixed = remove_group_delay(&fid).unwrap();
        assert_eq!(fixed.group_delay, 0.0);
        let s = fft(&fixed, 0.5).unwrap();
        let max = s.real.iter().cloned().fold(f64::MIN, f64::max);
        let min = s.real.iter().cloned().fold(f64::MAX, f64::min);
        assert!(min > -0.05 * max, "absorptive after correction: min {min}, max {max}");
        let raw = fft(&Fid { group_delay: 0.0, ..fid }, 0.5).unwrap();
        let raw_min = raw.real.iter().cloned().fold(f64::MAX, f64::min);
        assert!(raw_min < -0.3 * max, "uncorrected data should be badly phased");
    }

    #[test]
    fn baseline_removes_a_polynomial() {
        let mut s = fft(&tone(4096, 300.0, 4000.0, 3.0), 0.5).unwrap();
        let max = s.real.iter().cloned().fold(f64::MIN, f64::max);
        let n = s.len();
        let clean = s.real.clone();
        for (i, v) in s.real.iter_mut().enumerate() {
            let x = 2.0 * i as f64 / (n - 1) as f64 - 1.0;
            *v += max * (0.05 + 0.03 * x - 0.04 * x * x);
        }
        let fixed = baseline_correct(&s, &BaselineParams { order: 2 }).unwrap();
        for i in 0..n {
            assert!((fixed.real[i] - clean[i]).abs() < 0.003 * max, "point {i}");
        }
        assert!(fit_baseline(&s, &BaselineParams { order: 9 }).is_err());
    }

    #[test]
    fn referencing_moves_the_axis() {
        let s = fft(&tone(1024, 0.0, 4000.0, 2.0), 0.5).unwrap();
        let r = reference(&s, 5.0, 7.26).unwrap();
        assert!((r.first_ppm - s.first_ppm - 2.26).abs() < 1e-12);
        let p = reference_nearest_peak(&s, 5.1, 0.3, 0.0).unwrap();
        let i = argmax(&p.real);
        assert!(p.ppm_at(i as f64).abs() < 1e-9);
        assert!(reference(&s, f64::NAN, 0.0).is_err());
        assert!(reference_nearest_peak(&s, 100.0, 0.1, 0.0).is_err());
    }
}
