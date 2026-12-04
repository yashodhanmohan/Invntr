# potioncraft-nmr

The processing core for 1D NMR spectra in PotionCraft. Pure Rust, layer 0: no file I/O, no UI,
no threads, and it builds for `wasm32-unknown-unknown`. Readers take bytes, every function
returns `Result`, and hostile input (garbage, truncated files, absurd sizes, NaN) gives an
error, never a panic. Every FID or spectrum is capped at `MAX_POINTS` (4 Mi points) and every
input file at `MAX_INPUT_BYTES` (256 MiB).

Dependencies: `serde`, `thiserror`, `rustfft` (MIT OR Apache-2.0, built without its SIMD
features) and `num-complex` (MIT OR Apache-2.0, for serialisable complex points).

## Pipeline at a glance

```text
bytes ─ read_jcamp / read_bruker_1d ─► Fid ─ remove_group_delay ─ zero_fill ─ apodize ─ fft ─►
Spectrum ─ phase / auto_phase ─ baseline_correct ─ reference ─► pick_peaks / integrate
```

```rust
use potioncraft_nmr::*;

let fid = sample_ethanol_1h();                       // or read_jcamp(bytes) / read_bruker_1d(..)
let spec = Pipeline::standard().run_fid(&fid)?;      // serialisable recipe of steps
let peaks = pick_peaks(&spec, &PeakParams::default())?;
let regions = find_integral_regions(&spec, &RegionParams::default())?;
let ints = integrate(&spec, &regions, Some(IntegralNorm { index: 2, value: 3.0 }))?;
```

## Conventions

- **ppm axis.** A `Spectrum` stores points from high to low chemical shift, the way spectra are
  drawn: index 0 is `first_ppm` (the highest), the last index is `last_ppm`, and
  `first_ppm > last_ppm` always (`Spectrum::validate` enforces it; readers reverse ascending
  files). `ppm(i) = first_ppm − i · (first_ppm − last_ppm) / (n − 1)`.
- **Frequency sign.** In a `Fid`, a component `exp(+i 2π f t)` with `f > 0` lies above the
  carrier: it lands at `carrier_ppm + f / observe_mhz`. After `fft`, point `i` of `n` sits at
  `carrier_ppm + (n − 1 − i − ⌊n/2⌋) · (sw / n) / observe_mhz`.
- **Phase.** Angles are in degrees. The phase applied at chemical shift `ppm` is
  `φ = p0 + p1 · (ppm − pivot_ppm) / (first_ppm − last_ppm)` and each point is multiplied by
  `exp(i φ)`. So `p1` is the total phase change across the spectral width, it is zero at the
  pivot, and it grows towards high ppm. `auto_phase` puts the pivot on the largest point.
- **Group delay** is in points (fractional) and is removed by a linear phase in the frequency
  domain. In this convention a residual delay of `d` points is fixed by `p1 = 360 · d`.
- **Units.** Line broadening, widths and couplings are in Hz. Integrals are areas of the real
  part in intensity × ppm (`raw`), plus `value` after optional normalisation.
- `Spectrum::observe_mhz = 0` means "unknown" (a JCAMP-DX file in ppm without a frequency).
  Widths in Hz are then 0.

## Public API

### Data model (`model.rs`)

- `struct Fid { points: Vec<Complex64>, spectral_width_hz, observe_mhz, nucleus: String, carrier_ppm, group_delay }`:
  `len`, `is_empty`, `dwell_s`, `validate`.
- `struct Spectrum { real: Vec<f64>, imag: Option<Vec<f64>>, first_ppm, last_ppm, observe_mhz, nucleus }`:
  `len`, `is_empty`, `is_complex`, `validate`, `ppm_per_point`, `hz_per_point`, `ppm_at(f64)`,
  `index_of_ppm(f64)`, `ppm_axis()`, `index_range(a, b) -> Option<(usize, usize)>`.
- `enum NmrData { Fid(Fid), Spectrum(Spectrum) }` (serde tag `kind`).
- `Complex64` (re-exported from `num-complex`), `MAX_POINTS`, `MAX_INPUT_BYTES`,
  `enum NmrError`, `type Result<T>`.

### Readers and writers

- `read_jcamp(&[u8]) -> Result<NmrData>`: JCAMP-DX 1D. `##XYDATA=(X++(Y..Y))` spectra and
  `##NTUPLES` (`NMR FID` and `NMR SPECTRUM`) with real and imaginary pages. Ordinates may be
  AFFN, PAC or ASDF (SQZ, DIF with Y checks, DUP). It reads `FIRSTX`, `LASTX`, `NPOINTS`,
  `YFACTOR`, `XUNITS` (HZ or PPM), the NTUPLES `FIRST`, `LAST`, `FACTOR`, `VAR_DIM`, `UNITS`,
  plus `.OBSERVE FREQUENCY`, `.OBSERVE NUCLEUS`, `$SF`, `$SFO1`, `$BF1`, `$O1`, `$SW_h` and
  `$GRPDLY`. Hz are converted to ppm with `$SF` when present, else `.OBSERVE FREQUENCY`.
- `write_jcamp_spectrum(&Spectrum, &JcampWriteOptions) -> Result<String>`: `XYDATA` when the
  spectrum is real, `NTUPLES` when it is complex.
- `write_jcamp_fid(&Fid, &JcampWriteOptions) -> Result<String>`.
- `JcampWriteOptions { title, compression: JcampCompression::{Affn, Dif} }`. Ordinates are scaled
  to integers (relative precision about 1e-9).
- `read_bruker_1d(acqus: &[u8], fid: &[u8], procs: Option<&[u8]>) -> Result<Fid>`. It reads
  `TD`, `SW_h`, `SFO1` (or `BF1 + O1`), `BF1`, `O1`, `NUC1`, `BYTORDA`, `DTYPA` (0 int32,
  2 float64), `NC` and `GRPDLY`. The carrier is `(SFO1 − SF) / SF · 1e6`, with `SF` from
  `procs` when given and `BF1` otherwise.

### Processing (`process.rs`)

- `remove_group_delay(&Fid) -> Result<Fid>`
- `zero_fill(&Fid, ZeroFill) -> Result<Fid>`, with
  `ZeroFill::{None, NextPowerOfTwo, DoubleToPowerOfTwo, Size(usize)}`.
- `apodize(&Fid, &Apodization { exponential_hz, gaussian_hz }) -> Result<Fid>`. The window is
  `exp(−π·lb·t − (π·gb·t)²/(4 ln 2))`.
- `fft(&Fid, first_point_scale: f64) -> Result<Spectrum>`. Use 0.5 to halve the first point.
- `phase(&Spectrum, &PhaseCorrection { p0_deg, p1_deg, pivot_ppm }) -> Result<Spectrum>`
- `auto_phase(&Spectrum, &AutoPhaseParams { first_order, max_p1_deg }) -> Result<(Spectrum, PhaseCorrection)>`.
  A coarse grid over p0 and p1, then simplex refinement of an entropy-plus-negativity score.
- `hilbert_imaginary(&Spectrum) -> Result<Spectrum>` rebuilds the imaginary part of a real
  spectrum.
- `fit_baseline(&Spectrum, &BaselineParams { order }) -> Result<Vec<f64>>` and
  `baseline_correct(..) -> Result<Spectrum>`. This is a Chebyshev polynomial (order ≤ 8) fitted
  to signal-free points, found from the derivative and then by one-sided iterative clipping.
- `reference(&Spectrum, observed_ppm, target_ppm) -> Result<Spectrum>` and
  `reference_nearest_peak(&Spectrum, approx_ppm, window_ppm, target_ppm)`.

### Pipeline (`pipeline.rs`)

- `struct Pipeline { steps: Vec<Step> }`, with `Pipeline::standard()` (also its `Default`),
  `run(&NmrData) -> Result<Spectrum>`, `run_fid(&Fid)` and
  `run_detailed(&NmrData) -> Result<Processed { spectrum, auto_phase }>`.
- `enum Step` (serde tag `op`, snake_case):
  - `remove_group_delay`
  - `zero_fill { mode }`
  - `apodize { exponential_hz, gaussian_hz }`
  - `fft { first_point_scale }`
  - `phase { p0_deg, p1_deg, pivot_ppm }`
  - `auto_phase { first_order, max_p1_deg }`
  - `baseline { order }`
  - `reference { observed_ppm, target_ppm }`

  Time-domain steps must come before `fft`. On a spectrum input they and `fft` are skipped. So
  are the phase steps when that spectrum is real-only.
- The standard recipe is: remove group delay, zero fill ×2 to a power of two, 0.3 Hz exponential
  broadening, FFT with the first point halved, auto-phase, cubic baseline.

### Analysis (`analysis.rs`)

- `noise_estimate(&Spectrum) -> Result<f64>` is the lower quartile of detrended RMS over 32
  segments. `noise_in_region(&Spectrum, from_ppm, to_ppm)` is the same over one range.
- `pick_peaks(&Spectrum, &PeakParams { snr_threshold, min_relative_height, region, max_peaks }) -> Result<Vec<Peak>>`.
  It returns `Peak { ppm, height, width_ppm, width_hz, index }`, from high to low ppm. Position
  and height come from a parabola fit; width is at half height.
- `integrate(&Spectrum, &[(f64, f64)], Option<IntegralNorm { index, value }>) -> Result<Vec<Integral>>`.
  It returns `Integral { from_ppm, to_ppm, raw, value }`.
- `find_integral_regions(&Spectrum, &RegionParams { snr_threshold, min_relative_height, pad_ppm, merge_ppm }) -> Result<Vec<(f64, f64)>>`.
  It returns `(high, low)` pairs.

### Synthetic data (`synth.rs`)

- `synthesize_fid(&SynthParams) -> Result<Fid>`. The FID is a sum of decaying complex
  sinusoids with first-order multiplets (`SynthSignal { ppm, nuclei, linewidth_hz, couplings: Vec<Coupling { j_hz, partners }> }`).
  Optional seeded Gaussian noise comes from a SplitMix64 + Box–Muller generator. An optional
  group delay starts the signal late, with zeros before it.
- `multiplet_lines(&[Coupling]) -> Result<Vec<(offset_hz, weight)>>` gives binomial patterns.
- `sample_ethanol_1h() -> Fid` is ethanol at 400.13 MHz: 32 768 points, 4807.69 Hz sweep,
  carrier 4.7 ppm. It has the CH3 triplet at 1.22 ppm, the OH singlet at 2.61 ppm and the CH2
  quartet at 3.69 ppm, with J = 7 Hz, intensities 3:1:2 and a little noise.

## Limits

- Only 1D data. Multi-block JCAMP-DX files use their first data table. `##XYPOINTS`, peak
  tables and `##.SHIFT REFERENCE` are not read.
- Bruker group delay comes from `GRPDLY` only. Older data without it (the `DECIM`/`DSPFVS`
  table) gets a delay of 0, and a first-order phase correction then has to absorb it.
- The Bruker frequency sign convention follows the published layout. It has been tested on
  synthetic bytes only, not on a spectrometer dataset.
