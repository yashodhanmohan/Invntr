//! PotionCraft's NMR core: the processing chain for 1D spectra. A [`Fid`] (complex time-domain
//! points) is read from JCAMP-DX or Bruker raw bytes, or synthesised, then corrected, apodised,
//! Fourier transformed into a [`Spectrum`], phased, baseline corrected and referenced, and finally
//! analysed (noise, peaks, integrals). Pure Rust, no I/O, wasm-safe.
//!
//! Conventions (see the README):
//! - A spectrum's index 0 is its highest ppm (`first_ppm > last_ppm`), as spectra are displayed.
//! - Phase angles are in degrees. The phase applied at chemical shift `ppm` is
//!   `p0 + p1 * (ppm - pivot_ppm) / (first_ppm - last_ppm)`, so `p1` is the phase change across
//!   the full spectral width, growing towards high ppm.
//! - A positive frequency offset in the FID (`exp(+i 2π f t)`) lands above the carrier in ppm.
#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

mod analysis;
mod asdf;
mod bruker;
mod dsp;
mod jcamp;
mod model;
mod pipeline;
mod process;
mod solvents;
mod synth;

pub use analysis::{
    Integral, IntegralNorm, Peak, PeakParams, RegionParams, find_integral_regions, integrate, noise_estimate, noise_in_region, pick_peaks, whole_number_norm,
};
pub use bruker::read_bruker_1d;
pub use dsp::group_delay;
pub use jcamp::{JcampCompression, JcampWriteOptions, read_jcamp, write_jcamp_fid, write_jcamp_spectrum};
pub use model::{Fid, NmrData, Spectrum};
pub use num_complex::Complex64;
pub use pipeline::{Pipeline, Processed, Step};
pub use process::{
    Apodization, AutoPhaseParams, BaselineParams, PhaseCorrection, ZeroFill, apodize, auto_phase, baseline_correct, fft, fit_baseline, hilbert_imaginary,
    phase, reference, reference_nearest_peak, remove_group_delay, zero_fill,
};
pub use solvents::{SolventKind, SolventPeak, find_solvent_peaks, solvent_label};
pub use synth::{Coupling, SynthParams, SynthSignal, multiplet_lines, sample_ethanol_1h, synthesize_fid};

/// Most points any FID or spectrum may hold (4 Mi). Readers and processing reject larger data.
pub const MAX_POINTS: usize = 4 * 1024 * 1024;
/// Largest input file any reader accepts.
pub const MAX_INPUT_BYTES: usize = 256 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum NmrError {
    #[error("too many points: {points} (at most {max})")]
    TooLarge { points: usize, max: usize },
    #[error("input too large: {bytes} bytes (at most {max})")]
    InputTooLarge { bytes: usize, max: usize },
    #[error("JCAMP-DX line {line}: {message}")]
    Jcamp { line: usize, message: String },
    #[error("JCAMP-DX: {0}")]
    JcampFormat(String),
    #[error("Bruker {file}: {message}")]
    Bruker { file: &'static str, message: String },
    #[error("invalid parameter {name}: {message}")]
    InvalidParameter { name: &'static str, message: String },
    #[error("invalid data: {0}")]
    InvalidData(String),
}

pub type Result<T> = std::result::Result<T, NmrError>;

pub(crate) fn bad_param(name: &'static str, message: impl Into<String>) -> NmrError {
    NmrError::InvalidParameter { name, message: message.into() }
}

/// Rejects NaN and infinity in a named parameter.
pub(crate) fn finite(name: &'static str, v: f64) -> Result<f64> {
    if v.is_finite() { Ok(v) } else { Err(bad_param(name, format!("must be a finite number, got {v}"))) }
}

pub(crate) fn check_points(points: usize) -> Result<()> {
    if points > MAX_POINTS { Err(NmrError::TooLarge { points, max: MAX_POINTS }) } else { Ok(()) }
}
