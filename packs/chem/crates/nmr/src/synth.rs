//! Synthetic FIDs: sums of exponentially decaying complex sinusoids with first-order multiplets
//! and optional seeded Gaussian noise. The test oracle and the demo data.

use std::f64::consts::PI;

use serde::{Deserialize, Serialize};

use crate::{Complex64, Fid, NmrError, Result, bad_param, check_points, finite};

/// Most signals in one synthetic FID.
const MAX_SIGNALS: usize = 1024;
/// Most couplings per signal.
const MAX_COUPLINGS: usize = 8;
/// Most equivalent partners in one coupling.
const MAX_PARTNERS: u32 = 16;
/// Most lines in one multiplet, and in the whole synthesis.
const MAX_LINES: usize = 1 << 16;
/// Bound on lines × points, the cost of synthesis.
const MAX_WORK: usize = 1 << 28;

/// A first-order coupling to `partners` equivalent spin-1/2 nuclei with constant `j_hz`: splits a
/// line into `partners + 1` lines with binomial intensities.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Coupling {
    pub j_hz: f64,
    pub partners: u32,
}

/// One chemical environment.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SynthSignal {
    pub ppm: f64,
    /// Number of nuclei: the signal's total integral is proportional to it.
    pub nuclei: f64,
    /// Natural line width (full width at half height) in Hz.
    pub linewidth_hz: f64,
    pub couplings: Vec<Coupling>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SynthParams {
    pub observe_mhz: f64,
    pub spectral_width_hz: f64,
    pub carrier_ppm: f64,
    /// Complex points.
    pub points: usize,
    pub nucleus: String,
    pub signals: Vec<SynthSignal>,
    /// Standard deviation of the Gaussian noise added to each of the real and imaginary channels.
    pub noise_rms: f64,
    pub seed: u64,
    /// Digital-filter group delay in points: the signal starts this late, zeros before it, and
    /// the FID records the delay so `remove_group_delay` can undo it.
    pub group_delay: f64,
}

/// Lines of a first-order multiplet as `(offset from the centre in Hz, relative intensity)`;
/// intensities sum to 1.
pub fn multiplet_lines(couplings: &[Coupling]) -> Result<Vec<(f64, f64)>> {
    if couplings.len() > MAX_COUPLINGS {
        return Err(bad_param("couplings", format!("at most {MAX_COUPLINGS} per signal")));
    }
    let mut lines = vec![(0.0, 1.0)];
    for c in couplings {
        let j = finite("J (Hz)", c.j_hz)?;
        if j.abs() > 1e4 || c.partners > MAX_PARTNERS {
            return Err(bad_param("coupling", format!("J must be within ±10000 Hz and partners at most {MAX_PARTNERS}")));
        }
        let n = c.partners;
        if lines.len().saturating_mul(n as usize + 1) > MAX_LINES {
            return Err(bad_param("couplings", format!("the multiplet would have more than {MAX_LINES} lines")));
        }
        // Binomial row n, normalised.
        let mut row = vec![1.0f64];
        for _ in 0..n {
            let mut next = vec![1.0; row.len() + 1];
            for k in 1..row.len() {
                if let (Some(slot), Some(a), Some(b)) = (next.get_mut(k), row.get(k - 1), row.get(k)) {
                    *slot = a + b;
                }
            }
            row = next;
        }
        let total: f64 = row.iter().sum();
        let mut split = Vec::with_capacity(lines.len() * row.len());
        for &(off, w) in &lines {
            for (k, c) in row.iter().enumerate() {
                split.push((off + j * (k as f64 - n as f64 / 2.0), w * c / total));
            }
        }
        lines = split;
    }
    Ok(lines)
}

/// Small seeded generator (SplitMix64) with Box–Muller Gaussians.
struct Rng(u64);

impl Rng {
    fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// Uniform in (0, 1].
    fn uniform(&mut self) -> f64 {
        ((self.next_u64() >> 11) as f64 + 1.0) / (1u64 << 53) as f64
    }

    fn gaussian(&mut self) -> f64 {
        let (u, v) = (self.uniform(), self.uniform());
        (-2.0 * u.ln()).sqrt() * (2.0 * PI * v).cos()
    }
}

/// Builds the FID: each multiplet line at `ppm` contributes
/// `nuclei · w · exp(i 2π f t) · exp(−π · linewidth · t)` with `f = (ppm − carrier) · MHz` Hz
/// plus its J offset, sampled at `t = (j − group_delay) / sw` for `j ≥ group_delay`.
pub fn synthesize_fid(p: &SynthParams) -> Result<Fid> {
    let mhz = finite("observe frequency (MHz)", p.observe_mhz)?;
    let sw = finite("spectral width (Hz)", p.spectral_width_hz)?;
    let carrier = finite("carrier (ppm)", p.carrier_ppm)?;
    let noise = finite("noise rms", p.noise_rms)?;
    let gd = finite("group delay (points)", p.group_delay)?;
    if mhz <= 0.0 || sw <= 0.0 {
        return Err(bad_param("synthesis", "observe frequency and spectral width must be positive"));
    }
    if noise < 0.0 {
        return Err(bad_param("noise rms", "must be ≥ 0"));
    }
    check_points(p.points)?;
    if p.points < 2 {
        return Err(bad_param("points", "at least 2"));
    }
    if gd < 0.0 || gd >= p.points as f64 {
        return Err(bad_param("group delay (points)", format!("must be within 0..{}", p.points)));
    }
    if p.signals.len() > MAX_SIGNALS {
        return Err(bad_param("signals", format!("at most {MAX_SIGNALS}")));
    }
    let mut lines = Vec::new();
    for s in &p.signals {
        let ppm = finite("signal ppm", s.ppm)?;
        let nuclei = finite("signal nuclei", s.nuclei)?;
        let lw = finite("signal line width (Hz)", s.linewidth_hz)?;
        if !(0.0..=1e4).contains(&lw) || nuclei.abs() > 1e9 || ppm.abs() > 1e6 {
            return Err(bad_param("signal", "line width must be within 0..10000 Hz, nuclei within ±1e9, ppm within ±1e6"));
        }
        let centre = (ppm - carrier) * mhz;
        let split = multiplet_lines(&s.couplings)?;
        let total = lines.len() + split.len();
        if total > MAX_LINES || total.saturating_mul(p.points) > MAX_WORK {
            return Err(NmrError::InvalidData(format!("synthesis too large: more than {MAX_LINES} lines or lines × points above {MAX_WORK}")));
        }
        for (off, w) in split {
            lines.push((centre + off, nuclei * w, lw));
        }
    }
    let dt = 1.0 / sw;
    let mut points = vec![Complex64::new(0.0, 0.0); p.points];
    for (j, z) in points.iter_mut().enumerate() {
        let t = (j as f64 - gd) * dt;
        if t < 0.0 {
            continue;
        }
        for &(f, a, lw) in &lines {
            *z += Complex64::from_polar(a * (-PI * lw * t).exp(), 2.0 * PI * f * t);
        }
    }
    if noise > 0.0 {
        let mut rng = Rng(p.seed);
        for z in &mut points {
            z.re += noise * rng.gaussian();
            z.im += noise * rng.gaussian();
        }
    }
    let fid =
        Fid { points, spectral_width_hz: sw, observe_mhz: mhz, nucleus: p.nucleus.clone(), carrier_ppm: carrier, group_delay: gd, solvent: String::new() };
    fid.validate()?;
    Ok(fid)
}

/// Parameters of [`sample_ethanol_1h`], to vary (noise, group delay) in tests and demos.
pub(crate) fn ethanol_params() -> SynthParams {
    let lw = 0.8;
    SynthParams {
        observe_mhz: 400.13,
        spectral_width_hz: 4807.69,
        carrier_ppm: 4.7,
        points: 32768,
        nucleus: "1H".into(),
        signals: vec![
            SynthSignal { ppm: 3.69, nuclei: 2.0, linewidth_hz: lw, couplings: vec![Coupling { j_hz: 7.0, partners: 3 }] },
            SynthSignal { ppm: 2.61, nuclei: 1.0, linewidth_hz: lw, couplings: vec![] },
            SynthSignal { ppm: 1.22, nuclei: 3.0, linewidth_hz: lw, couplings: vec![Coupling { j_hz: 7.0, partners: 2 }] },
        ],
        noise_rms: 0.005,
        seed: 7,
        group_delay: 0.0,
    }
}

/// A synthetic ¹H FID of ethanol at 400 MHz (32 768 complex points, 4807.69 Hz sweep, carrier
/// 4.7 ppm): the CH3 triplet at 1.22 ppm, the CH2 quartet at 3.69 ppm (J = 7 Hz) and the OH
/// singlet at 2.61 ppm, in the ratio 3:2:1, with a little noise.
pub fn sample_ethanol_1h() -> Fid {
    match synthesize_fid(&ethanol_params()) {
        Ok(f) => f,
        // The parameters are constants within every bound; an empty FID is never returned in practice.
        Err(_) => Fid {
            points: Vec::new(),
            spectral_width_hz: 4807.69,
            observe_mhz: 400.13,
            nucleus: "1H".into(),
            carrier_ppm: 4.7,
            group_delay: 0.0,
            solvent: String::new(),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn multiplets_are_binomial() {
        let q = multiplet_lines(&[Coupling { j_hz: 7.0, partners: 3 }]).unwrap();
        let w: Vec<f64> = q.iter().map(|l| l.1 * 8.0).collect();
        assert_eq!(w, vec![1.0, 3.0, 3.0, 1.0]);
        assert_eq!(q.iter().map(|l| l.0).collect::<Vec<_>>(), vec![-10.5, -3.5, 3.5, 10.5]);
        let dd = multiplet_lines(&[Coupling { j_hz: 10.0, partners: 1 }, Coupling { j_hz: 2.0, partners: 1 }]).unwrap();
        assert_eq!(dd.len(), 4);
        assert!(multiplet_lines(&[Coupling { j_hz: f64::NAN, partners: 1 }]).is_err());
        assert!(multiplet_lines(&[Coupling { j_hz: 1.0, partners: 99 }]).is_err());
    }

    #[test]
    fn deterministic_and_bounded() {
        let a = sample_ethanol_1h();
        let b = sample_ethanol_1h();
        assert_eq!(a, b);
        assert_eq!(a.len(), 32768);
        assert!(a.validate().is_ok());
        let mut p = ethanol_params();
        p.seed = 8;
        assert_ne!(synthesize_fid(&p).unwrap(), a);
        for bad in [
            SynthParams { points: 1, ..ethanol_params() },
            SynthParams { points: usize::MAX, ..ethanol_params() },
            SynthParams { noise_rms: -1.0, ..ethanol_params() },
            SynthParams { observe_mhz: f64::NAN, ..ethanol_params() },
            SynthParams { group_delay: 1e9, ..ethanol_params() },
            SynthParams {
                points: 2,
                signals: vec![SynthSignal { ppm: 1.0, nuclei: 1.0, linewidth_hz: 1.0, couplings: vec![Coupling { j_hz: 1.0, partners: 16 }; 4] }; 1024],
                ..ethanol_params()
            },
            SynthParams {
                signals: vec![SynthSignal { ppm: 1.0, nuclei: 1.0, linewidth_hz: 1.0, couplings: vec![Coupling { j_hz: 1.0, partners: 16 }; 8] }],
                ..ethanol_params()
            },
        ] {
            assert!(synthesize_fid(&bad).is_err());
        }
    }
}
