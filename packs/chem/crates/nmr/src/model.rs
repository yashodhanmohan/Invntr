//! The data model: a complex free induction decay and a frequency-domain spectrum with its ppm axis.

use num_complex::Complex64;
use serde::{Deserialize, Serialize};

use crate::{MAX_POINTS, NmrError, Result, check_points};

/// Longest nucleus label accepted (e.g. "1H", "13C", "19F").
const MAX_NUCLEUS_LEN: usize = 32;

/// A 1D free induction decay: complex time-domain points sampled every `1 / spectral_width_hz`
/// seconds.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Fid {
    /// Complex points, real channel in `re`, imaginary in `im`.
    pub points: Vec<Complex64>,
    /// Spectral width in Hz (the sampling rate of the complex points).
    pub spectral_width_hz: f64,
    /// Spectrometer (observe) frequency in MHz; converts Hz to ppm.
    pub observe_mhz: f64,
    /// Observed nucleus, e.g. "1H"; empty when unknown.
    pub nucleus: String,
    /// Chemical shift of the carrier (the centre of the spectrum) in ppm.
    pub carrier_ppm: f64,
    /// Group delay of a digital filter in points (fractional); 0 when absent or already removed.
    pub group_delay: f64,
    /// Solvent as the file names it (`CDCl3`, `DMSO`, `D2O`); empty when unknown.
    #[serde(default)]
    pub solvent: String,
}

impl Fid {
    pub fn len(&self) -> usize {
        self.points.len()
    }

    pub fn is_empty(&self) -> bool {
        self.points.is_empty()
    }

    /// Time between points in seconds.
    pub fn dwell_s(&self) -> f64 {
        1.0 / self.spectral_width_hz
    }

    /// Checks sizes and that every number is finite and in range.
    pub fn validate(&self) -> Result<()> {
        let n = self.points.len();
        check_points(n)?;
        if n < 2 {
            return Err(NmrError::InvalidData(format!("an FID needs at least 2 points, got {n}")));
        }
        positive("spectral width (Hz)", self.spectral_width_hz)?;
        positive("observe frequency (MHz)", self.observe_mhz)?;
        if !self.carrier_ppm.is_finite() {
            return Err(NmrError::InvalidData(format!("carrier ppm must be finite, got {}", self.carrier_ppm)));
        }
        if !self.group_delay.is_finite() || self.group_delay < 0.0 || self.group_delay >= n as f64 {
            return Err(NmrError::InvalidData(format!("group delay must be between 0 and {n} points, got {}", self.group_delay)));
        }
        check_nucleus(&self.nucleus)?;
        if let Some(i) = self.points.iter().position(|z| !z.re.is_finite() || !z.im.is_finite()) {
            return Err(NmrError::InvalidData(format!("FID point {i} is not a finite number")));
        }
        Ok(())
    }
}

/// A 1D spectrum. Index 0 is the highest chemical shift: `ppm(i)` runs linearly from `first_ppm`
/// at `i = 0` down to `last_ppm` at `i = len - 1`, so `first_ppm > last_ppm` always.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Spectrum {
    /// Real (absorptive once phased) part.
    pub real: Vec<f64>,
    /// Imaginary part, when known (needed for phasing); same length as `real`.
    pub imag: Option<Vec<f64>>,
    /// Chemical shift of point 0 (the highest).
    pub first_ppm: f64,
    /// Chemical shift of the last point (the lowest).
    pub last_ppm: f64,
    /// Spectrometer frequency in MHz, or 0 when unknown (then widths in Hz are reported as 0).
    pub observe_mhz: f64,
    /// Observed nucleus, e.g. "1H"; empty when unknown.
    pub nucleus: String,
    /// Solvent as the file names it; empty when unknown.
    #[serde(default)]
    pub solvent: String,
}

impl Spectrum {
    pub fn len(&self) -> usize {
        self.real.len()
    }

    pub fn is_empty(&self) -> bool {
        self.real.is_empty()
    }

    pub fn is_complex(&self) -> bool {
        self.imag.is_some()
    }

    /// Checks sizes, the axis direction and that every number is finite.
    pub fn validate(&self) -> Result<()> {
        let n = self.real.len();
        check_points(n)?;
        if n < 2 {
            return Err(NmrError::InvalidData(format!("a spectrum needs at least 2 points, got {n}")));
        }
        if let Some(im) = &self.imag {
            if im.len() != n {
                return Err(NmrError::InvalidData(format!("imaginary part has {} points, real part {n}", im.len())));
            }
            if let Some(i) = im.iter().position(|v| !v.is_finite()) {
                return Err(NmrError::InvalidData(format!("imaginary point {i} is not a finite number")));
            }
        }
        if let Some(i) = self.real.iter().position(|v| !v.is_finite()) {
            return Err(NmrError::InvalidData(format!("real point {i} is not a finite number")));
        }
        if !self.first_ppm.is_finite() || !self.last_ppm.is_finite() || self.first_ppm <= self.last_ppm {
            return Err(NmrError::InvalidData(format!("ppm axis must run from high to low with finite ends, got {} .. {}", self.first_ppm, self.last_ppm)));
        }
        if !self.observe_mhz.is_finite() || self.observe_mhz < 0.0 {
            return Err(NmrError::InvalidData(format!("observe frequency must be 0 (unknown) or positive, got {}", self.observe_mhz)));
        }
        check_nucleus(&self.nucleus)
    }

    /// Distance between neighbouring points in ppm (positive).
    pub fn ppm_per_point(&self) -> f64 {
        let n = self.real.len().max(2);
        (self.first_ppm - self.last_ppm) / (n - 1) as f64
    }

    /// Distance between neighbouring points in Hz, or 0 when the observe frequency is unknown.
    pub fn hz_per_point(&self) -> f64 {
        self.ppm_per_point() * self.observe_mhz
    }

    /// Chemical shift at a (fractional) index.
    pub fn ppm_at(&self, index: f64) -> f64 {
        self.first_ppm - index * self.ppm_per_point()
    }

    /// Fractional index of a chemical shift (may lie outside `0..len`).
    pub fn index_of_ppm(&self, ppm: f64) -> f64 {
        (self.first_ppm - ppm) / self.ppm_per_point()
    }

    /// The chemical shift of every point.
    pub fn ppm_axis(&self) -> Vec<f64> {
        (0..self.real.len()).map(|i| self.ppm_at(i as f64)).collect()
    }

    /// Inclusive index range covering the ppm interval between `a` and `b` (either order), clamped
    /// to the spectrum; `None` when the interval misses the spectrum or is not finite.
    pub fn index_range(&self, a: f64, b: f64) -> Option<(usize, usize)> {
        if !a.is_finite() || !b.is_finite() || self.real.is_empty() {
            return None;
        }
        let (hi, lo) = if a >= b { (a, b) } else { (b, a) };
        if hi < self.last_ppm || lo > self.first_ppm {
            return None;
        }
        let last = (self.real.len() - 1) as f64;
        let i0 = self.index_of_ppm(hi).ceil().clamp(0.0, last) as usize;
        let i1 = self.index_of_ppm(lo).floor().clamp(0.0, last) as usize;
        (i0 <= i1).then_some((i0, i1))
    }
}

/// What a reader found: raw time-domain data or an already transformed spectrum.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum NmrData {
    Fid(Fid),
    Spectrum(Spectrum),
}

impl NmrData {
    pub fn validate(&self) -> Result<()> {
        match self {
            NmrData::Fid(f) => f.validate(),
            NmrData::Spectrum(s) => s.validate(),
        }
    }
}

fn positive(what: &str, v: f64) -> Result<()> {
    if v.is_finite() && v > 0.0 { Ok(()) } else { Err(NmrError::InvalidData(format!("{what} must be positive and finite, got {v}"))) }
}

fn check_nucleus(nucleus: &str) -> Result<()> {
    if nucleus.len() > MAX_NUCLEUS_LEN {
        return Err(NmrError::InvalidData(format!("nucleus label longer than {MAX_NUCLEUS_LEN} bytes")));
    }
    Ok(())
}

/// Allocation guard used by readers before trusting a count from a file.
pub(crate) fn count_from_f64(what: &str, v: f64) -> Result<usize> {
    if !v.is_finite() || v < 0.0 || v.fract() != 0.0 {
        return Err(NmrError::InvalidData(format!("{what} must be a whole non-negative number, got {v}")));
    }
    if v > MAX_POINTS as f64 {
        return Err(NmrError::TooLarge { points: if v >= usize::MAX as f64 { usize::MAX } else { v as usize }, max: MAX_POINTS });
    }
    Ok(v as usize)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec(n: usize) -> Spectrum {
        Spectrum { real: vec![0.0; n], imag: None, first_ppm: 10.0, last_ppm: 0.0, observe_mhz: 400.0, nucleus: "1H".into(), solvent: String::new() }
    }

    #[test]
    fn axis_runs_high_to_low() {
        let s = spec(11);
        assert_eq!(s.ppm_at(0.0), 10.0);
        assert!((s.ppm_at(10.0) - 0.0).abs() < 1e-12);
        assert!((s.index_of_ppm(5.0) - 5.0).abs() < 1e-12);
        assert_eq!(s.index_range(2.5, 7.5), Some((3, 7)));
        assert_eq!(s.index_range(7.5, 2.5), Some((3, 7)));
        assert_eq!(s.index_range(20.0, 15.0), None);
        assert_eq!(s.index_range(f64::NAN, 1.0), None);
        assert!((s.hz_per_point() - 400.0).abs() < 1e-9);
    }

    #[test]
    fn validation_rejects_bad_data() {
        assert!(spec(11).validate().is_ok());
        assert!(spec(1).validate().is_err());
        let mut s = spec(4);
        s.first_ppm = -1.0;
        assert!(s.validate().is_err());
        let mut s = spec(4);
        s.real[2] = f64::NAN;
        assert!(s.validate().is_err());
        let mut s = spec(4);
        s.imag = Some(vec![0.0; 3]);
        assert!(s.validate().is_err());
        let fid = Fid {
            points: vec![Complex64::new(1.0, 0.0); 8],
            spectral_width_hz: 1000.0,
            observe_mhz: 400.0,
            nucleus: "1H".into(),
            carrier_ppm: 4.7,
            group_delay: 0.0,
            solvent: String::new(),
        };
        assert!(fid.validate().is_ok());
        assert!(Fid { spectral_width_hz: 0.0, ..fid.clone() }.validate().is_err());
        assert!(Fid { group_delay: 9.0, ..fid.clone() }.validate().is_err());
        assert!(Fid { carrier_ppm: f64::INFINITY, ..fid.clone() }.validate().is_err());
        let mut bad = fid;
        bad.points[3].im = f64::NAN;
        assert!(bad.validate().is_err());
        let huge = Spectrum { real: vec![0.0; MAX_POINTS + 1], ..spec(2) };
        assert!(matches!(huge.validate(), Err(NmrError::TooLarge { .. })));
        assert!(count_from_f64("n", 1e18).is_err());
        assert!(count_from_f64("n", -1.0).is_err());
        assert!(count_from_f64("n", 2.5).is_err());
        assert_eq!(count_from_f64("n", 16.0).ok(), Some(16));
    }
}
