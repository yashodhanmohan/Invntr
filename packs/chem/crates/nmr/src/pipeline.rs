//! A serialisable processing recipe: an ordered list of steps run on an FID or a spectrum.

use serde::{Deserialize, Serialize};

use crate::process::{
    Apodization, AutoPhaseParams, BaselineParams, PhaseCorrection, ZeroFill, apodize, auto_phase, baseline_correct, fft, phase, reference, remove_group_delay,
    zero_fill,
};
use crate::{Fid, NmrData, NmrError, Result, Spectrum, bad_param};

/// Most steps in one pipeline.
const MAX_STEPS: usize = 64;

/// One processing step. Time-domain steps (`remove_group_delay`, `zero_fill`, `apodize`) must
/// come before `fft`; frequency-domain steps after it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Step {
    /// Undo the digital filter's group delay (see [`remove_group_delay`]).
    RemoveGroupDelay,
    ZeroFill {
        mode: ZeroFill,
    },
    /// Exponential and Gaussian broadening in Hz (see [`Apodization`]).
    Apodize {
        exponential_hz: f64,
        gaussian_hz: f64,
    },
    Fft {
        first_point_scale: f64,
    },
    /// Manual phase correction in degrees (see [`PhaseCorrection`]).
    Phase {
        p0_deg: f64,
        p1_deg: f64,
        pivot_ppm: f64,
    },
    AutoPhase {
        first_order: bool,
        max_p1_deg: f64,
    },
    Baseline {
        order: usize,
    },
    /// Shift the axis so `observed_ppm` reads `target_ppm`.
    Reference {
        observed_ppm: f64,
        target_ppm: f64,
    },
}

impl Step {
    fn is_time_domain(&self) -> bool {
        matches!(self, Step::RemoveGroupDelay | Step::ZeroFill { .. } | Step::Apodize { .. })
    }

    fn name(&self) -> &'static str {
        match self {
            Step::RemoveGroupDelay => "remove_group_delay",
            Step::ZeroFill { .. } => "zero_fill",
            Step::Apodize { .. } => "apodize",
            Step::Fft { .. } => "fft",
            Step::Phase { .. } => "phase",
            Step::AutoPhase { .. } => "auto_phase",
            Step::Baseline { .. } => "baseline",
            Step::Reference { .. } => "reference",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Pipeline {
    pub steps: Vec<Step>,
}

impl Default for Pipeline {
    fn default() -> Self {
        Pipeline::standard()
    }
}

/// The result of [`Pipeline::run_detailed`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Processed {
    pub spectrum: Spectrum,
    /// The correction chosen by the last `auto_phase` step, if any (to show or fine-tune).
    pub auto_phase: Option<PhaseCorrection>,
}

enum State {
    Time(Fid),
    Freq(Spectrum),
}

impl Pipeline {
    /// Group-delay removal, zero filling to twice the length (a power of two), 0.3 Hz exponential
    /// broadening, FFT with the first point halved, automatic phasing and a cubic baseline.
    pub fn standard() -> Self {
        let apod = Apodization::default();
        let auto = AutoPhaseParams::default();
        Pipeline {
            steps: vec![
                Step::RemoveGroupDelay,
                Step::ZeroFill { mode: ZeroFill::DoubleToPowerOfTwo },
                Step::Apodize { exponential_hz: apod.exponential_hz, gaussian_hz: apod.gaussian_hz },
                Step::Fft { first_point_scale: 0.5 },
                Step::AutoPhase { first_order: auto.first_order, max_p1_deg: auto.max_p1_deg },
                Step::Baseline { order: BaselineParams::default().order },
            ],
        }
    }

    /// Runs the steps. On a spectrum input the time-domain steps and `fft` are skipped, and so are
    /// the phase steps when that spectrum is real-only (already phased), so one pipeline serves
    /// both FIDs and processed spectra.
    pub fn run(&self, data: &NmrData) -> Result<Spectrum> {
        self.run_detailed(data).map(|p| p.spectrum)
    }

    pub fn run_fid(&self, fid: &Fid) -> Result<Spectrum> {
        self.run(&NmrData::Fid(fid.clone()))
    }

    pub fn run_detailed(&self, data: &NmrData) -> Result<Processed> {
        if self.steps.len() > MAX_STEPS {
            return Err(bad_param("pipeline", format!("at most {MAX_STEPS} steps")));
        }
        let from_spectrum = matches!(data, NmrData::Spectrum(_));
        let mut state = match data {
            NmrData::Fid(f) => State::Time(f.clone()),
            NmrData::Spectrum(s) => State::Freq(s.clone()),
        };
        let mut auto = None;
        for (i, step) in self.steps.iter().enumerate() {
            let wrap = |e: NmrError| match e {
                NmrError::InvalidParameter { name, message } => NmrError::InvalidParameter { name, message: format!("step {i} ({}): {message}", step.name()) },
                other => other,
            };
            state = match (state, step) {
                (State::Freq(s), st) if from_spectrum && (st.is_time_domain() || matches!(st, Step::Fft { .. })) => State::Freq(s),
                // A real-only spectrum read from a file is already phased.
                (State::Freq(s), Step::Phase { .. } | Step::AutoPhase { .. }) if from_spectrum && s.imag.is_none() => State::Freq(s),
                (State::Freq(_), st) if st.is_time_domain() || matches!(st, Step::Fft { .. }) => {
                    return Err(bad_param("pipeline", format!("step {i} ({}) is a time-domain step after the fft", st.name())));
                }
                (State::Time(_), st) if !st.is_time_domain() && !matches!(st, Step::Fft { .. }) => {
                    return Err(bad_param("pipeline", format!("step {i} ({}) needs a spectrum: add an fft step before it", st.name())));
                }
                (State::Time(f), Step::RemoveGroupDelay) => State::Time(remove_group_delay(&f).map_err(wrap)?),
                (State::Time(f), Step::ZeroFill { mode }) => State::Time(zero_fill(&f, *mode).map_err(wrap)?),
                (State::Time(f), Step::Apodize { exponential_hz, gaussian_hz }) => {
                    State::Time(apodize(&f, &Apodization { exponential_hz: *exponential_hz, gaussian_hz: *gaussian_hz }).map_err(wrap)?)
                }
                (State::Time(f), Step::Fft { first_point_scale }) => State::Freq(fft(&f, *first_point_scale).map_err(wrap)?),
                (State::Freq(s), Step::Phase { p0_deg, p1_deg, pivot_ppm }) => {
                    State::Freq(phase(&s, &PhaseCorrection { p0_deg: *p0_deg, p1_deg: *p1_deg, pivot_ppm: *pivot_ppm }).map_err(wrap)?)
                }
                (State::Freq(s), Step::AutoPhase { first_order, max_p1_deg }) => {
                    let (out, ph) = auto_phase(&s, &AutoPhaseParams { first_order: *first_order, max_p1_deg: *max_p1_deg }).map_err(wrap)?;
                    auto = Some(ph);
                    State::Freq(out)
                }
                (State::Freq(s), Step::Baseline { order }) => State::Freq(baseline_correct(&s, &BaselineParams { order: *order }).map_err(wrap)?),
                (State::Freq(s), Step::Reference { observed_ppm, target_ppm }) => State::Freq(reference(&s, *observed_ppm, *target_ppm).map_err(wrap)?),
                (State::Time(_), _) | (State::Freq(_), _) => {
                    return Err(bad_param("pipeline", format!("step {i} ({}) cannot run here", step.name())));
                }
            };
        }
        match state {
            State::Freq(spectrum) => Ok(Processed { spectrum, auto_phase: auto }),
            State::Time(_) => Err(bad_param("pipeline", "no fft step: the result would still be an FID")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analysis::{IntegralNorm, PeakParams, RegionParams, find_integral_regions, integrate, pick_peaks};
    use crate::synth::{ethanol_params, sample_ethanol_1h, synthesize_fid};

    fn peaks_in(peaks: &[crate::Peak], lo: f64, hi: f64) -> Vec<crate::Peak> {
        peaks.iter().copied().filter(|p| p.ppm > lo && p.ppm < hi).collect()
    }

    #[test]
    fn ethanol_full_pipeline() {
        let fid = sample_ethanol_1h();
        let spec = Pipeline::standard().run_fid(&fid).unwrap();
        assert_eq!(spec.len(), 65536);
        let peaks = pick_peaks(&spec, &PeakParams::default()).unwrap();
        let j_ppm = 7.0 / 400.13;
        for (centre, lines) in [(3.69, 4usize), (2.61, 1), (1.22, 3)] {
            let found = peaks_in(&peaks, centre - 0.1, centre + 0.1);
            assert_eq!(found.len(), lines, "lines near {centre}: {found:?}");
            let mean = found.iter().map(|p| p.ppm).sum::<f64>() / found.len() as f64;
            assert!((mean - centre).abs() < 0.001, "centre {mean} vs {centre}");
            for w in found.windows(2) {
                assert!(((w[0].ppm - w[1].ppm) - j_ppm).abs() < 0.0005, "spacing {}", w[0].ppm - w[1].ppm);
            }
            // Lorentzian 0.8 Hz natural + 0.3 Hz broadening.
            for p in &found {
                assert!((p.width_hz - 1.1).abs() < 0.25, "width {} Hz", p.width_hz);
            }
        }
        assert_eq!(peaks.len(), 8, "no spurious peaks: {peaks:?}");
        // Triplet 1:2:1 and quartet 1:3:3:1.
        let t = peaks_in(&peaks, 1.1, 1.3);
        assert!((t[1].height / t[0].height - 2.0).abs() < 0.1);
        let q = peaks_in(&peaks, 3.6, 3.8);
        assert!((q[1].height / q[0].height - 3.0).abs() < 0.15);

        let regions = find_integral_regions(&spec, &RegionParams::default()).unwrap();
        assert_eq!(regions.len(), 3, "{regions:?}");
        let ints = integrate(&spec, &regions, Some(IntegralNorm { index: 2, value: 3.0 })).unwrap();
        let values: Vec<f64> = ints.iter().map(|i| i.value).collect();
        assert!((values[0] - 2.0).abs() < 0.06, "{values:?}");
        assert!((values[1] - 1.0).abs() < 0.03, "{values:?}");
    }

    #[test]
    fn auto_phase_recovers_misphased_data() {
        let fid = sample_ethanol_1h();
        let front = Pipeline {
            steps: vec![
                Step::ZeroFill { mode: ZeroFill::DoubleToPowerOfTwo },
                Step::Apodize { exponential_hz: 0.3, gaussian_hz: 0.0 },
                Step::Fft { first_point_scale: 0.5 },
            ],
        };
        let reference = front.run_fid(&fid).unwrap();
        let max = reference.real.iter().cloned().fold(f64::MIN, f64::max);
        for (p0, p1) in [(60.0, 45.0), (180.0, 0.0), (-120.0, -150.0), (10.0, 0.0)] {
            let pivot = (reference.first_ppm + reference.last_ppm) / 2.0;
            let wrong = phase(&reference, &PhaseCorrection { p0_deg: p0, p1_deg: p1, pivot_ppm: pivot }).unwrap();
            let (fixed, found) = auto_phase(&wrong, &AutoPhaseParams::default()).unwrap();
            let worst = fixed.real.iter().zip(&reference.real).map(|(a, b)| (a - b).abs()).fold(0.0f64, f64::max);
            assert!(worst < 0.02 * max, "p0={p0} p1={p1}: worst {worst} of {max}, found {found:?}");
        }
    }

    #[test]
    fn group_delay_in_the_pipeline() {
        let fid = synthesize_fid(&crate::SynthParams { group_delay: 67.9862518310547, ..ethanol_params() }).unwrap();
        let no_phase = Pipeline {
            steps: vec![
                Step::RemoveGroupDelay,
                Step::ZeroFill { mode: ZeroFill::DoubleToPowerOfTwo },
                Step::Apodize { exponential_hz: 0.3, gaussian_hz: 0.0 },
                Step::Fft { first_point_scale: 0.5 },
            ],
        };
        let spec = no_phase.run_fid(&fid).unwrap();
        let max = spec.real.iter().cloned().fold(f64::MIN, f64::max);
        let min = spec.real.iter().cloned().fold(f64::MAX, f64::min);
        assert!(min > -0.05 * max, "absorptive without phasing: {min} vs {max}");
        let peaks = pick_peaks(&spec, &PeakParams::default()).unwrap();
        assert_eq!(peaks.len(), 8);
    }

    #[test]
    fn serde_round_trip_and_ordering_rules() {
        let mut p = Pipeline::standard();
        p.steps.push(Step::Phase { p0_deg: 1.0, p1_deg: 2.0, pivot_ppm: 3.0 });
        p.steps.push(Step::Reference { observed_ppm: 0.1, target_ppm: 0.0 });
        p.steps.insert(1, Step::ZeroFill { mode: ZeroFill::Size(70000) });
        let json = serde_json::to_string(&p).unwrap();
        assert!(json.contains("\"op\":\"auto_phase\""), "{json}");
        let back: Pipeline = serde_json::from_str(&json).unwrap();
        assert_eq!(back, p);
        let parsed: Pipeline =
            serde_json::from_str(r#"{"steps":[{"op":"zero_fill","mode":{"mode":"next_power_of_two"}},{"op":"fft","first_point_scale":0.5}]}"#).unwrap();
        assert_eq!(parsed.steps.len(), 2);

        let fid = sample_ethanol_1h();
        let late = Pipeline { steps: vec![Step::Fft { first_point_scale: 0.5 }, Step::Apodize { exponential_hz: 1.0, gaussian_hz: 0.0 }] };
        assert!(late.run_fid(&fid).is_err());
        let early = Pipeline { steps: vec![Step::Baseline { order: 2 }] };
        assert!(early.run_fid(&fid).is_err());
        assert!(Pipeline { steps: vec![] }.run_fid(&fid).is_err());
        let bad = Pipeline { steps: vec![Step::Apodize { exponential_hz: f64::NAN, gaussian_hz: 0.0 }, Step::Fft { first_point_scale: 0.5 }] };
        let err = bad.run_fid(&fid).unwrap_err().to_string();
        assert!(err.contains("step 0 (apodize)"), "{err}");
        assert!(Pipeline { steps: vec![Step::RemoveGroupDelay; 65] }.run_fid(&fid).is_err());

        // On a spectrum the time-domain steps and fft are skipped.
        let spec = Pipeline::standard().run_fid(&fid).unwrap();
        let again = Pipeline {
            steps: vec![
                Step::Apodize { exponential_hz: 5.0, gaussian_hz: 0.0 },
                Step::Fft { first_point_scale: 0.5 },
                Step::Reference { observed_ppm: 1.22, target_ppm: 1.0 },
            ],
        }
        .run(&NmrData::Spectrum(spec.clone()))
        .unwrap();
        assert_eq!(again.real, spec.real);
        assert!((again.first_ppm - spec.first_ppm + 0.22).abs() < 1e-12);
    }

    #[test]
    fn jcamp_spectrum_through_the_pipeline() {
        // Process, export the real part as JCAMP-DX, read it back and run the standard pipeline:
        // phasing is skipped for the real-only spectrum and the peaks stay put.
        let spec = Pipeline::standard().run_fid(&sample_ethanol_1h()).unwrap();
        let real_only = Spectrum { imag: None, ..spec.clone() };
        let text = crate::write_jcamp_spectrum(&real_only, &crate::JcampWriteOptions::default()).unwrap();
        let data = crate::read_jcamp(text.as_bytes()).unwrap();
        let again = Pipeline::standard().run(&data).unwrap();
        let a = pick_peaks(&spec, &PeakParams::default()).unwrap();
        let b = pick_peaks(&again, &PeakParams::default()).unwrap();
        assert_eq!(a.len(), b.len());
        for (p, q) in a.iter().zip(&b) {
            assert!((p.ppm - q.ppm).abs() < 1e-6);
        }
    }
}
