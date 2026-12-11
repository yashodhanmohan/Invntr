#![forbid(unsafe_code)]
#![recursion_limit = "256"]
//! Spectrum of an equally sampled signal.
//!
//! One windowed DFT of the whole record gives the amplitude spectrum, the peaks and the tone
//! figures (THD, SNR, SINAD, effective bits, SFDR). The power spectral density is that same
//! periodogram, or a Welch average over overlapping segments when `segment_length` is set.
//!
//! Scaling (window w of length N, S1 = sum w, S2 = sum w^2, DFT X_k of w*x):
//!   amplitude  A_k   = 2 |X_k| / S1          (|X_k| / S1 at DC and at Nyquist)
//!   density    PSD_k = 2 |X_k|^2 / (fs S2)   (half that at DC and at Nyquist)
//! so the PSD summed times fs/N is the mean square (Parseval), and a tone of amplitude A on a bin
//! reads A and holds A^2/2.
//!
//! Peak frequencies are not read off the bin grid: around each peak the frequency is refined by a
//! weighted least-squares fit of a cos + b sin, which is exact for one sinusoid at any frequency,
//! image term included. The weight is a squared Hann taper whatever the analysis window, so other
//! tones and harmonics leak into the fit only as 1/d^5 of their distance d in bins. That leak still
//! moves the best-fit frequency by up to 1e-3 bin, so each peak is fitted again on the record less
//! the other fitted peaks. Tones closer than about 6 bins still pull on each other.
//!
//! Windows are the cosine-sum definitions in their periodic (DFT-even) form: w_n = sum_j (-1)^j
//! a_j cos(2 pi j n / N). Rectangular 1; Hann 1/2, 1/2; Hamming 0.54, 0.46; Blackman 0.42, 0.5,
//! 0.08. A tone on a bin then occupies 1, 3, 3 and 5 bins, exactly.

use bench_protocol::{Request, done, fail, out};
use bench_science::read_text_or_file;
use serde_json::{Map, Value, json};
use std::f64::consts::PI;

const MAX_SAMPLES: usize = 1 << 20;
const MAX_HARMONICS: usize = 5000;

fn num(x: f64) -> Value {
    if x.is_finite() { json!(x) } else { Value::Null }
}

// ---------------------------------------------------------------- FFT

/// In-place radix-2 FFT, forward (e^{-i...}). Length must be a power of two.
fn fft_pow2(re: &mut [f64], im: &mut [f64]) {
    let n = re.len();
    if n < 2 {
        return;
    }
    let bits = n.trailing_zeros();
    for i in 0..n {
        let j = i.reverse_bits() >> (usize::BITS - bits);
        if j > i {
            re.swap(i, j);
            im.swap(i, j);
        }
    }
    let half = n / 2;
    let mut cs = Vec::with_capacity(half);
    let mut sn = Vec::with_capacity(half);
    for k in 0..half {
        let a = -2.0 * PI * k as f64 / n as f64;
        cs.push(a.cos());
        sn.push(a.sin());
    }
    let mut len = 2;
    while len <= n {
        let step = n / len;
        let h = len / 2;
        let mut start = 0;
        while start < n {
            for k in 0..h {
                let (wr, wi) = (cs[k * step], sn[k * step]);
                let (i, j) = (start + k, start + k + h);
                let tr = re[j] * wr - im[j] * wi;
                let ti = re[j] * wi + im[j] * wr;
                re[j] = re[i] - tr;
                im[j] = im[i] - ti;
                re[i] += tr;
                im[i] += ti;
            }
            start += len;
        }
        len *= 2;
    }
}

/// DFT of a real sequence of any length (Bluestein's chirp-z for lengths that are not 2^k).
fn dft_real(x: &[f64]) -> (Vec<f64>, Vec<f64>) {
    let n = x.len();
    if n.is_power_of_two() {
        let mut re = x.to_vec();
        let mut im = vec![0.0; n];
        fft_pow2(&mut re, &mut im);
        return (re, im);
    }
    let m = (2 * n - 1).next_power_of_two();
    // chirp w_k = exp(-i pi k^2 / n), the angle reduced mod 2 pi through k^2 mod 2n
    let mut wr = Vec::with_capacity(n);
    let mut wi = Vec::with_capacity(n);
    for k in 0..n {
        let r = ((k as u128 * k as u128) % (2 * n as u128)) as f64;
        let a = -PI * r / n as f64;
        wr.push(a.cos());
        wi.push(a.sin());
    }
    let mut ar = vec![0.0; m];
    let mut ai = vec![0.0; m];
    let mut br = vec![0.0; m];
    let mut bi = vec![0.0; m];
    for k in 0..n {
        ar[k] = x[k] * wr[k];
        ai[k] = x[k] * wi[k];
        br[k] = wr[k];
        bi[k] = -wi[k];
        if k > 0 {
            br[m - k] = wr[k];
            bi[m - k] = -wi[k];
        }
    }
    fft_pow2(&mut ar, &mut ai);
    fft_pow2(&mut br, &mut bi);
    // product, then the inverse transform through conjugation
    for k in 0..m {
        let pr = ar[k] * br[k] - ai[k] * bi[k];
        let pi_ = ar[k] * bi[k] + ai[k] * br[k];
        ar[k] = pr;
        ai[k] = -pi_;
    }
    fft_pow2(&mut ar, &mut ai);
    let mut re = Vec::with_capacity(n);
    let mut im = Vec::with_capacity(n);
    for k in 0..n {
        let cr = ar[k] / m as f64;
        let ci = -ai[k] / m as f64;
        re.push(cr * wr[k] - ci * wi[k]);
        im.push(cr * wi[k] + ci * wr[k]);
    }
    (re, im)
}

// ---------------------------------------------------------------- windows

/// (cosine-sum coefficients, half-width of the main lobe in bins)
fn window_def(name: &str) -> (&'static [f64], usize) {
    match name {
        "rect" => (&[1.0], 1),
        "hann" => (&[0.5, 0.5], 2),
        "hamming" => (&[0.54, 0.46], 2),
        "blackman" => (&[0.42, 0.5, 0.08], 3),
        other => fail(&format!("unknown window \"{other}\""), Some("window is one of \"rect\", \"hann\", \"hamming\", \"blackman\"")),
    }
}

fn window(coef: &[f64], n: usize) -> Vec<f64> {
    (0..n)
        .map(|i| {
            let mut w = 0.0;
            let mut sign = 1.0;
            for (j, a) in coef.iter().enumerate() {
                // angle reduced through (j i) mod n so long records stay exact
                let r = ((j as u128 * i as u128) % n as u128) as f64;
                w += sign * a * (2.0 * PI * r / n as f64).cos();
                sign = -sign;
            }
            w
        })
        .collect()
}

/// One-sided mean-square per bin (PSD times fs/N) of the windowed block: sums to the mean square.
fn bin_powers(x: &[f64], w: &[f64]) -> (Vec<f64>, Vec<f64>, Vec<f64>) {
    let n = x.len();
    let xw: Vec<f64> = x.iter().zip(w).map(|(a, b)| a * b).collect();
    let (re, im) = dft_real(&xw);
    let s2: f64 = w.iter().map(|v| v * v).sum();
    let half = n / 2;
    let mut p = Vec::with_capacity(half + 1);
    for k in 0..=half {
        let m2 = re[k] * re[k] + im[k] * im[k];
        let two = if k == 0 || (n % 2 == 0 && k == half) { 1.0 } else { 2.0 };
        p.push(two * m2 / (n as f64 * s2));
    }
    (p, re, im)
}

// ---------------------------------------------------------------- tone fit

/// Weighted least squares of x ~ a cos(w n) + b sin(w n) at `nu` cycles per record.
/// Returns (explained weighted energy, a, b), or None where the two columns are not independent.
fn tone_fit(x: &[f64], g: &[f64], nu: f64) -> Option<(f64, f64, f64)> {
    let n = x.len();
    let (mut scc, mut sss, mut scs, mut sxc, mut sxs) = (0.0, 0.0, 0.0, 0.0, 0.0);
    for i in 0..n {
        let t = nu * i as f64 / n as f64;
        let (s, c) = (2.0 * PI * (t - t.floor())).sin_cos();
        let gi = g[i];
        scc += gi * c * c;
        sss += gi * s * s;
        scs += gi * c * s;
        sxc += gi * x[i] * c;
        sxs += gi * x[i] * s;
    }
    let det = scc * sss - scs * scs;
    if !(det > 1e-12 * scc.max(sss).powi(2)) {
        return None;
    }
    let a = (sxc * sss - sxs * scs) / det;
    let b = (sxs * scc - sxc * scs) / det;
    Some((a * sxc + b * sxs, a, b))
}

/// An angle in degrees by the lab's convention (issue #5): in (-180, 180], zero as +0. A phase
/// exactly on the cut of atan2 comes out +180 or -180 by the sign of a zero, or of rounding
/// below the last digit of pi; both are the same direction, reported as +180.
fn angle_deg(rad: f64) -> f64 {
    let d = rad.to_degrees() + 0.0;
    if d <= -180.0 { d + 360.0 } else { d }
}

/// Refines a peak near bin `k` to the frequency (in bins) that explains the most energy.
fn refine(x: &[f64], g: &[f64], k: usize) -> Option<(f64, f64, f64)> {
    let n = x.len();
    let nyq = n as f64 / 2.0;
    let mut lo = (k as f64 - 1.0).max(0.25);
    let mut hi = (k as f64 + 1.0).min(nyq - 0.25);
    if hi <= lo {
        return None;
    }
    let e = |nu: f64| tone_fit(x, g, nu).map(|t| t.0).unwrap_or(f64::NEG_INFINITY);
    let phi = (5f64.sqrt() - 1.0) / 2.0;
    let mut c = hi - phi * (hi - lo);
    let mut d = lo + phi * (hi - lo);
    let (mut ec, mut ed) = (e(c), e(d));
    for _ in 0..44 {
        if ec > ed {
            hi = d;
            d = c;
            ed = ec;
            c = hi - phi * (hi - lo);
            ec = e(c);
        } else {
            lo = c;
            c = d;
            ec = ed;
            d = lo + phi * (hi - lo);
            ed = e(d);
        }
    }
    let mut nu = 0.5 * (lo + hi);
    // A tone that sits on a bin to within the search's resolution is reported on the bin.
    let kf = k as f64;
    if (nu - kf).abs() < 1e-6 && tone_fit(x, g, kf).map(|t| t.0).unwrap_or(f64::NEG_INFINITY) >= e(nu) * (1.0 - 1e-12) {
        nu = kf;
    }
    let (_, a, b) = tone_fit(x, g, nu)?;
    Some((nu, a, b))
}

// ---------------------------------------------------------------- inputs

fn get_f64(o: &Map<String, Value>, k: &str, default: f64, what: &str) -> f64 {
    match o.get(k) {
        None | Some(Value::Null) => default,
        Some(v) => match v.as_f64() {
            Some(x) if x.is_finite() => x,
            _ => fail(&format!("{what}.{k} must be a number"), Some(&format!("{k}={default}"))),
        },
    }
}

/// splitmix64, then Box-Muller: a fixed, seedable stream of unit normal numbers.
struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    fn unit(&mut self) -> f64 {
        ((self.next() >> 11) as f64 + 0.5) / (1u64 << 53) as f64
    }
    fn normal(&mut self) -> f64 {
        let (u, v) = (self.unit(), self.unit());
        (-2.0 * u.ln()).sqrt() * (2.0 * PI * v).cos()
    }
}

fn synthesise(s: &Map<String, Value>, fs: f64) -> Vec<f64> {
    let hint = "synth='{\"n\":4096,\"tones\":[{\"frequency_Hz\":50,\"amplitude\":1}]}'";
    let n = get_f64(s, "n", 0.0, "synth");
    if n < 16.0 || n > MAX_SAMPLES as f64 || n.fract() != 0.0 {
        fail(&format!("synth.n must be a whole number from 16 to {MAX_SAMPLES}"), Some(hint));
    }
    let n = n as usize;
    let nyq = fs / 2.0;
    let mut x = vec![get_f64(s, "dc", 0.0, "synth"); n];
    if let Some(tones) = s.get("tones") {
        let Some(list) = tones.as_array() else { fail("synth.tones must be a list of tones", Some(hint)) };
        if list.len() > 64 {
            fail("synth.tones holds more than 64 tones", Some("give at most 64 tones"));
        }
        for t in list {
            let Some(t) = t.as_object() else { fail("each synth tone must be an object", Some(hint)) };
            let f = get_f64(t, "frequency_Hz", f64::NAN, "tone");
            let a = get_f64(t, "amplitude", 1.0, "tone");
            let ph = get_f64(t, "phase_deg", 0.0, "tone").to_radians();
            if !(f > 0.0 && f < nyq) {
                fail(&format!("a synth tone needs frequency_Hz between 0 and the Nyquist frequency {nyq} Hz"), Some(hint));
            }
            for (i, v) in x.iter_mut().enumerate() {
                let c = f * i as f64 / fs;
                *v += a * (2.0 * PI * (c - c.floor()) + ph).sin();
            }
        }
    }
    if let Some(sq) = s.get("square") {
        if !sq.is_null() {
            let Some(sq) = sq.as_object() else { fail("synth.square must be an object", Some("square={\"frequency_Hz\":1,\"amplitude\":1}")) };
            let f = get_f64(sq, "frequency_Hz", f64::NAN, "square");
            let a = get_f64(sq, "amplitude", 1.0, "square");
            if !(f > 0.0 && f < nyq) {
                fail(&format!("synth.square needs frequency_Hz between 0 and the Nyquist frequency {nyq} Hz"), Some("square={\"frequency_Hz\":1,\"amplitude\":1}"));
            }
            for (i, v) in x.iter_mut().enumerate() {
                let c = f * i as f64 / fs;
                *v += if c - c.floor() < 0.5 { a } else { -a };
            }
        }
    }
    let noise = get_f64(s, "noise_rms", 0.0, "synth");
    if noise < 0.0 {
        fail("synth.noise_rms must not be negative", Some("noise_rms=0.1"));
    }
    if noise > 0.0 {
        let seed = get_f64(s, "seed", 1.0, "synth");
        if seed < 0.0 || seed.fract() != 0.0 || seed > 9.0e15 {
            fail("synth.seed must be a whole number, 0 or more", Some("seed=1"));
        }
        let mut rng = Rng(seed as u64);
        for v in x.iter_mut() {
            *v += noise * rng.normal();
        }
    }
    let bits = get_f64(s, "quantise_bits", 0.0, "synth");
    if bits != 0.0 {
        if !(1.0..=32.0).contains(&bits) || bits.fract() != 0.0 {
            fail("synth.quantise_bits must be a whole number from 1 to 32 (0: no quantiser)", Some("quantise_bits=12"));
        }
        let full = get_f64(s, "full_scale", 1.0, "synth");
        if !(full > 0.0) {
            fail("synth.full_scale must be above 0", Some("full_scale=1"));
        }
        // An ideal mid-tread quantiser: 2^bits steps across -full_scale..+full_scale.
        let q = 2.0 * full / 2f64.powf(bits);
        for v in x.iter_mut() {
            *v = (q * (*v / q).round()).clamp(-full, full);
        }
    }
    x
}

/// Parses csv text into its numeric rows (a header line and # comments are skipped).
fn parse_csv(text: &str) -> Vec<Vec<f64>> {
    let mut rows: Vec<Vec<f64>> = Vec::new();
    let mut seen = 0usize;
    for (ln, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        seen += 1;
        let cells: Vec<&str> = line.split(|c: char| c == ',' || c == ';' || c == '\t' || c == ' ').filter(|c| !c.is_empty()).collect();
        let parsed: Option<Vec<f64>> = cells.iter().map(|c| c.trim_matches('"').parse::<f64>().ok().filter(|v| v.is_finite())).collect();
        match parsed {
            Some(v) if !v.is_empty() => {
                if let Some(first) = rows.first() {
                    if first.len() != v.len() {
                        fail(&format!("csv line {} has {} columns, the first data line has {}", ln + 1, v.len(), first.len()), Some("give every line the same number of columns"));
                    }
                }
                rows.push(v);
            }
            _ => {
                if seen > 1 {
                    fail(&format!("csv line {} is not numbers: \"{line}\"", ln + 1), Some("only the first line may be a header; every other line holds numbers separated by commas"));
                }
            }
        }
        if rows.len() > MAX_SAMPLES {
            fail(&format!("the csv has more than {MAX_SAMPLES} rows"), Some("cut the record or decimate it"));
        }
    }
    rows
}

fn index_of(req: &Request, key: &str, cols: usize) -> Option<usize> {
    let v = req.f64(key).unwrap_or(-1.0);
    if v.fract() != 0.0 || v < -1.0 || v >= cols as f64 {
        fail(&format!("{key} = {v} is not a column of the csv, which has {cols} (counted from 0)"), Some(&format!("{key}=0 for the first column, -1 for the default")));
    }
    if v < 0.0 { None } else { Some(v as usize) }
}

fn db10(r: f64) -> f64 {
    10.0 * r.log10()
}

fn main() {
    let req = Request::read();
    let mut warnings: Vec<String> = Vec::new();

    let mut fs = req.f64("sample_rate_Hz").unwrap_or(1.0);
    if !(fs > 0.0 && fs.is_finite()) {
        fail("sample_rate_Hz must be above 0", Some("sample_rate_Hz=1000"));
    }
    let unit = req.str("unit").unwrap_or("1").to_string();

    // ---- the samples: inline, csv or synthetic (exactly one) ----
    let inline: Vec<f64> = match req.inputs.get("samples") {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(a)) => a
            .iter()
            .enumerate()
            .map(|(i, v)| match v.as_f64() {
                Some(x) if x.is_finite() => x,
                _ => fail(&format!("samples[{i}] is not a number"), Some("samples='[0.0, 0.5, 1.0, ...]'")),
            })
            .collect(),
        Some(_) => fail("samples must be a list of numbers", Some("samples='[0.0, 0.5, 1.0, ...]'")),
    };
    let csv = read_text_or_file(&req, "csv_text", "csv_file").ok();
    let synth = req.inputs.get("synth").and_then(Value::as_object).filter(|o| !o.is_empty());
    let given = usize::from(!inline.is_empty()) + usize::from(csv.is_some()) + usize::from(synth.is_some());
    if given == 0 {
        fail("no signal: samples, csv_text, csv_file and synth are all empty", Some("samples='[...]' sample_rate_Hz=1000, or csv_file='\"@r0001/trace.csv\"', or synth='{\"n\":4096,\"tones\":[{\"frequency_Hz\":50,\"amplitude\":1}]}'"));
    }
    if given > 1 {
        fail("more than one signal given (samples, csv, synth)", Some("give exactly one of samples, csv_text/csv_file, synth"));
    }
    let (raw, source) = if !inline.is_empty() {
        (inline, "samples")
    } else if let Some(text) = csv {
        let rows = parse_csv(&text);
        if rows.is_empty() {
            fail("the csv holds no numeric rows", Some("lines of numbers separated by commas; one header line is allowed"));
        }
        let cols = rows[0].len();
        let col = index_of(&req, "column", cols).unwrap_or(cols - 1);
        if let Some(tc) = index_of(&req, "time_column", cols) {
            if tc == col {
                fail("time_column and column name the same csv column", Some("column=1 time_column=0"));
            }
            if rows.len() < 2 {
                fail("the csv needs at least 2 rows to read a sample rate from its time column", None);
            }
            let dt = (rows[rows.len() - 1][tc] - rows[0][tc]) / (rows.len() - 1) as f64;
            if !(dt > 0.0) {
                fail("the csv time column does not rise", Some("sort the rows by time, or drop time_column and give sample_rate_Hz"));
            }
            let worst = rows.windows(2).map(|w| ((w[1][tc] - w[0][tc]) - dt).abs()).fold(0.0, f64::max);
            if worst > 1e-3 * dt {
                fail(
                    &format!("the csv is not equally sampled: a step differs from the mean step {dt} s by {worst} s"),
                    Some("resample the record onto equal time steps first; an FFT needs them"),
                );
            }
            fs = 1.0 / dt;
        }
        (rows.iter().map(|r| r[col]).collect(), "csv")
    } else {
        (synthesise(synth.unwrap(), fs), "synth")
    };
    let n = raw.len();
    if n < 16 {
        fail(&format!("the signal has {n} samples; a spectrum needs at least 16"), Some("give 16 samples or more"));
    }
    if n > MAX_SAMPLES {
        fail(&format!("the signal has {n} samples; the limit is {MAX_SAMPLES}"), Some("cut the record or decimate it"));
    }

    // ---- detrend ----
    let mean = raw.iter().sum::<f64>() / n as f64;
    let detrend = req.str("detrend").unwrap_or("mean");
    let x: Vec<f64> = match detrend {
        "mean" => raw.iter().map(|v| v - mean).collect(),
        "none" => raw.clone(),
        other => fail(&format!("unknown detrend \"{other}\""), Some("detrend is \"mean\" or \"none\"")),
    };
    let mean_square = x.iter().map(|v| v * v).sum::<f64>() / n as f64;
    let variance = raw.iter().map(|v| (v - mean) * (v - mean)).sum::<f64>() / n as f64;
    if !mean_square.is_finite() || !variance.is_finite() {
        fail("the samples are too large to square without overflow", Some("scale the samples (and name the scaled unit in unit)"));
    }
    if !(mean_square > 0.0) {
        fail("the signal is constant: there is no spectrum to read", Some("give a signal that varies"));
    }
    let (lo, hi) = raw.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), v| (a.min(*v), b.max(*v)));

    // ---- the whole-record spectrum ----
    let window_name = req.str("window").unwrap_or("hann").to_string();
    let (coef, span) = window_def(&window_name);
    let w = window(coef, n);
    let s1: f64 = w.iter().sum();
    let s2: f64 = w.iter().map(|v| v * v).sum();
    let enbw_bins = n as f64 * s2 / (s1 * s1);
    let df = fs / n as f64;
    let (power, re, im) = bin_powers(&x, &w);
    let half = n / 2;
    let amp: Vec<f64> = (0..=half)
        .map(|k| {
            let m = (re[k] * re[k] + im[k] * im[k]).sqrt();
            if k == 0 || (n % 2 == 0 && k == half) { m / s1 } else { 2.0 * m / s1 }
        })
        .collect();
    if half < 2 * span + 3 {
        fail(&format!("{n} samples are too few for the {window_name} window"), Some("give a longer record, or window=\"rect\""));
    }

    // ---- peaks: local maxima above the DC lobe, strongest first, one per main lobe ----
    let n_peaks = req.f64("n_peaks").unwrap_or(5.0);
    if !(1.0..=50.0).contains(&n_peaks) || n_peaks.fract() != 0.0 {
        fail("n_peaks must be a whole number from 1 to 50", Some("n_peaks=5"));
    }
    let min_ratio = req.f64("min_peak_ratio").unwrap_or(1e-3);
    if !(min_ratio > 0.0 && min_ratio <= 1.0) {
        fail("min_peak_ratio must be above 0 and at most 1", Some("min_peak_ratio=0.001 (peaks down to -60 dB of the largest)"));
    }
    let first = span + 1;
    let mut cand: Vec<usize> = (first..=half)
        .filter(|&k| amp[k] > 0.0 && amp[k] >= amp[k - 1] && (k == half || amp[k] > amp[k + 1]))
        .collect();
    cand.sort_by(|a, b| amp[*b].total_cmp(&amp[*a]).then(a.cmp(b)));
    let mut peak_bins: Vec<usize> = Vec::new();
    for k in cand {
        if peak_bins.len() >= n_peaks as usize {
            break;
        }
        if !peak_bins.is_empty() && amp[k] < min_ratio * amp[peak_bins[0]] {
            break;
        }
        if peak_bins.iter().all(|p| p.abs_diff(k) > 2 * span) {
            peak_bins.push(k);
        }
    }
    if peak_bins.is_empty() {
        // A spectrum that only falls away from DC (a ramp, a drift): no line to report.
        let k = (first..=half).max_by(|a, b| amp[*a].total_cmp(&amp[*b])).unwrap_or(first);
        peak_bins.push(k);
        warnings.push("the spectrum has no peak above the DC lobe (it only falls away from DC): the strongest bin is reported as the fundamental, and the tone figures mean little".into());
    }

    let taper: Vec<f64> = window(&[0.5, 0.5], n).iter().map(|v| v * v).collect();
    #[derive(Clone)]
    struct Peak {
        bin: usize,
        nu: f64,
        amplitude: f64,
        phase_deg: f64,
        /// the fitted a cos + b sin, where the fit worked
        ab: Option<(f64, f64)>,
    }
    // A line at the Nyquist frequency cannot be fitted: there sin(pi n) = 0, so only the part in
    // phase with cos(pi n) is in the samples at all. It is reported on the bin, with a warning.
    let at_nyquist = std::cell::Cell::new(false);
    let nyquist_bins = n as f64 / 2.0;
    let measure_on = |sig: &[f64], k: usize| -> Peak {
        match refine(sig, &taper, k) {
            Some((nu, _, _)) if nu > nyquist_bins - 0.2501 => {
                at_nyquist.set(true);
                Peak { bin: k, nu: nyquist_bins, amplitude: amp[k], phase_deg: f64::NAN, ab: None }
            }
            Some((nu, a, b)) => Peak { bin: k, nu, amplitude: a.hypot(b), phase_deg: angle_deg(a.atan2(b)), ab: Some((a, b)) },
            None => Peak { bin: k, nu: k as f64, amplitude: amp[k], phase_deg: f64::NAN, ab: None },
        }
    };
    let measure = |k: usize| -> Peak { measure_on(&x, k) };
    let mut peaks: Vec<Peak> = peak_bins.iter().map(|&k| measure(k)).collect();
    // Each fit above saw the other tones as well, and a strong neighbour pulls a fitted frequency
    // by up to 1e-3 bin. So refit each peak on the record less the other fitted peaks, and repeat
    // until nothing moves (each pass shrinks the pull by about that factor).
    // Each pass costs about 50 sums over the record per peak: at most 3, fewer on long records.
    let passes = ((1usize << 24) / (n * peaks.len())).min(3);
    if peaks.len() > 1 && passes == 0 {
        warnings.push(format!("{} peaks on {n} samples: each was fitted alone, so a strong neighbour may pull a frequency by up to 0.001 bin; ask for fewer peaks (n_peaks) for the full fit", peaks.len()));
    }
    if peaks.len() > 1 {
        for _pass in 0..passes {
            let mut moved: f64 = 0.0;
            for i in 0..peaks.len() {
                let mut rest = x.clone();
                for (j, p) in peaks.iter().enumerate() {
                    let Some((a, b)) = p.ab else { continue };
                    if j == i {
                        continue;
                    }
                    for (m, v) in rest.iter_mut().enumerate() {
                        let t = p.nu * m as f64 / n as f64;
                        let (s, c) = (2.0 * PI * (t - t.floor())).sin_cos();
                        *v -= a * c + b * s;
                    }
                }
                let q = measure_on(&rest, peaks[i].bin);
                if q.ab.is_some() {
                    moved = moved.max((q.nu - peaks[i].nu).abs());
                    peaks[i] = q;
                }
            }
            if moved < 1e-10 {
                break;
            }
        }
        // what is left of a side lobe once its tone is taken out is not a peak
        let top = peaks.iter().map(|p| p.amplitude).fold(0.0, f64::max);
        let mut rank = 0;
        peaks.retain(|p| {
            rank += 1;
            rank == 1 || p.amplitude >= min_ratio * top
        });
    }

    // ---- the fundamental ----
    let fund = match req.f64("fundamental_Hz") {
        Some(f0) => {
            if !(f0 > first as f64 * df && f0 < fs / 2.0) {
                fail(
                    &format!("fundamental_Hz = {f0} is outside what this record resolves ({} Hz to {} Hz)", first as f64 * df, fs / 2.0),
                    Some("leave fundamental_Hz out to take the largest peak, or give a longer record"),
                );
            }
            let k = ((f0 / df).round() as usize).clamp(first, half);
            // the strongest bin within the main lobe of the stated frequency
            let k = (k.saturating_sub(span).max(first)..=(k + span).min(half)).max_by(|a, b| amp[*a].total_cmp(&amp[*b])).unwrap_or(k);
            // a peak already fitted (with its neighbours taken out) is used as it is
            match peaks.iter().find(|p| p.bin == k) {
                Some(p) => p.clone(),
                None => measure(k),
            }
        }
        None => peaks[0].clone(),
    };
    let f0 = fund.nu * df;
    if at_nyquist.get() {
        warnings.push("a line sits at the Nyquist frequency (half the sample rate): only its part in phase with the sampling is in the record, so its amplitude is a lower bound and its phase is left empty; sample faster".into());
    }

    // ---- power budget: fundamental, harmonics, the rest ----
    let band = |k: usize, claimed: &mut Vec<bool>| -> f64 {
        let mut p = 0.0;
        for j in k.saturating_sub(span)..=(k + span).min(half) {
            if !claimed[j] {
                claimed[j] = true;
                p += power[j];
            }
        }
        p
    };
    let mut claimed = vec![false; half + 1];
    for c in claimed.iter_mut().take(span + 1) {
        *c = true; // the DC lobe belongs to nobody
    }
    let total: f64 = (first..=half).map(|k| power[k]).sum();
    let p1 = band(fund.bin, &mut claimed);
    if !(p1 > 0.0) {
        fail("the fundamental holds no power", Some("leave fundamental_Hz out to take the largest peak"));
    }
    let h_in = req.f64("harmonics").unwrap_or(10.0);
    if h_in < 0.0 || h_in.fract() != 0.0 || h_in > MAX_HARMONICS as f64 {
        fail(&format!("harmonics must be a whole number from 0 to {MAX_HARMONICS}"), Some("harmonics=10 (2nd to 10th, folded back from above Nyquist); 0: every harmonic below Nyquist"));
    }
    let top_order = if h_in == 0.0 { ((half as f64 / fund.nu).floor() as usize).min(MAX_HARMONICS) } else { h_in as usize };
    if h_in == 0.0 && (half as f64 / fund.nu).floor() as usize > MAX_HARMONICS {
        warnings.push(format!("only the first {MAX_HARMONICS} harmonics are counted"));
    }
    struct Harm {
        order: usize,
        freq: f64,
        folded: bool,
        power: f64,
    }
    let mut harms: Vec<Harm> = Vec::new();
    let mut p_harm = 0.0;
    for order in 2..=top_order {
        // the harmonic's place in the first Nyquist zone
        let pos = (order as f64 * fund.nu) % n as f64;
        let folded = order as f64 * fund.nu > n as f64 / 2.0;
        let pos = if pos > n as f64 / 2.0 { n as f64 - pos } else { pos };
        let k = (pos.round() as usize).min(half);
        if k < first {
            continue; // folds onto DC
        }
        let p = band(k, &mut claimed);
        p_harm += p;
        harms.push(Harm { order, freq: pos * df, folded, power: p });
    }
    let p_noise = (total - p1 - p_harm).max(0.0);
    // Below this share of the fundamental the remainder is rounding, not signal.
    let floor = 1e-20 * p1;
    let thd = (p_harm / p1).sqrt();
    let snr_db = if p_noise > floor { db10(p1 / p_noise) } else { f64::NAN };
    let sinad_db = if p_noise + p_harm > floor { db10(p1 / (p_noise + p_harm)) } else { f64::NAN };
    // effective bits: SINAD of an ideal quantiser is 10 log10(1.5) + 20 N log10(2)
    let enob = (sinad_db - db10(1.5)) / (20.0 * 2f64.log10());
    if !(p_noise > floor) {
        warnings.push("no noise above the arithmetic floor: SNR is not a finite number and is left empty".into());
    }
    let spur = (first..=half).filter(|k| k.abs_diff(fund.bin) > span).map(|k| amp[k]).fold(0.0, f64::max);
    let carrier = (fund.bin.saturating_sub(span)..=(fund.bin + span).min(half)).map(|k| amp[k]).fold(0.0, f64::max);
    let sfdr_db = if spur > 1e-10 * carrier { 20.0 * (carrier / spur).log10() } else { f64::NAN };
    if p1 < 0.5 * total {
        warnings.push(format!("the fundamental holds only {:.1} % of the power: THD, SNR and SINAD treat everything else as distortion and noise", 100.0 * p1 / total));
    }
    let offset = fund.nu - fund.nu.round();
    if window_name == "rect" && offset.abs() > 0.01 {
        warnings.push(format!("the fundamental sits {offset:.3} bins off the grid and the window is rectangular: leakage spreads it; use window=\"hann\""));
    }
    let rel = |order: usize| -> f64 { harms.iter().find(|h| h.order == order).map(|h| (h.power / p1).sqrt()).unwrap_or(f64::NAN) };

    // ---- power spectral density: the periodogram, or Welch's average ----
    let seg_in = req.f64("segment_length").unwrap_or(0.0);
    if seg_in < 0.0 || seg_in.fract() != 0.0 {
        fail("segment_length must be a whole number, 0 or more", Some("segment_length=1024 (0: one periodogram of the whole record)"));
    }
    let overlap = req.f64("overlap").unwrap_or(0.5);
    if !(0.0..=0.95).contains(&overlap) {
        fail("overlap must be from 0 to 0.95", Some("overlap=0.5"));
    }
    let seg = seg_in as usize;
    let (psd_f, psd, psd_method, seg_len, seg_count) = if seg == 0 || seg >= n {
        if seg > n {
            warnings.push(format!("segment_length {seg} is longer than the record: one periodogram of the whole record is used"));
        }
        let f: Vec<f64> = (0..=half).map(|k| k as f64 * df).collect();
        let d: Vec<f64> = power.iter().map(|p| p / df).collect();
        (f, d, "periodogram", n, 1usize)
    } else {
        if seg < 16 {
            fail("segment_length must be at least 16 samples", Some("segment_length=1024"));
        }
        let step = (seg - (overlap * seg as f64).round() as usize).max(1);
        let ws = window(coef, seg);
        let sdf = fs / seg as f64;
        let sh = seg / 2;
        let mut acc = vec![0.0; sh + 1];
        let mut count = 0usize;
        let mut start = 0;
        while start + seg <= n {
            let (p, _, _) = bin_powers(&x[start..start + seg], &ws);
            for k in 0..=sh {
                acc[k] += p[k];
            }
            count += 1;
            start += step;
        }
        let f: Vec<f64> = (0..=sh).map(|k| k as f64 * sdf).collect();
        let d: Vec<f64> = acc.iter().map(|p| p / count as f64 / sdf).collect();
        (f, d, "welch", seg, count)
    };
    let psd_df = fs / seg_len as f64;
    let psd_integral: f64 = psd.iter().sum::<f64>() * psd_df;
    let mut sorted: Vec<f64> = psd[1..].to_vec();
    sorted.sort_by(|a, b| a.total_cmp(b));
    let m = sorted.len();
    let median = if m % 2 == 1 { sorted[m / 2] } else { 0.5 * (sorted[m / 2 - 1] + sorted[m / 2]) };
    // The median of noise bins sits below their mean: by ln 2 for one periodogram (each bin is
    // exponentially distributed), by (1 - 1/(9 K))^3 for an average of K (Wilson-Hilferty for
    // chi-squared with 2 K degrees of freedom). Dividing it out gives the mean level of the noise.
    let noise_floor = if seg_count == 1 { median / std::f64::consts::LN_2 } else { median / (1.0 - 1.0 / (9.0 * seg_count as f64)).powi(3) };

    // ---- files ----
    let a_ref = fund.amplitude.max(f64::MIN_POSITIVE);
    let mut s = String::from("frequency_Hz,amplitude,amplitude_dBc,psd\n");
    for k in 0..=half {
        let dbc = if amp[k] > 0.0 { format!("{}", 20.0 * (amp[k] / a_ref).log10()) } else { String::new() };
        s.push_str(&format!("{},{},{},{}\n", k as f64 * df, amp[k], dbc, power[k] / df));
    }
    if let Err(e) = std::fs::write(out("spectrum.csv"), s) {
        fail(&format!("cannot write out/spectrum.csv: {e}"), None);
    }
    let mut s = String::from("frequency_Hz,psd\n");
    for (f, d) in psd_f.iter().zip(&psd) {
        s.push_str(&format!("{f},{d}\n"));
    }
    if let Err(e) = std::fs::write(out("psd.csv"), s) {
        fail(&format!("cannot write out/psd.csv: {e}"), None);
    }
    // the fundamental first, then the other peaks by size
    peaks.retain(|p| p.bin.abs_diff(fund.bin) > 2 * span);
    peaks.insert(0, fund.clone());
    let mut s = String::from("rank,frequency_Hz,amplitude,rms,phase_deg,bin,bin_offset,amplitude_dBc\n");
    let mut peak_rows: Vec<Value> = Vec::new();
    for (i, p) in peaks.iter().enumerate() {
        let dbc = 20.0 * (p.amplitude / a_ref).log10();
        let ph = if p.phase_deg.is_finite() { format!("{}", p.phase_deg) } else { String::new() };
        s.push_str(&format!("{},{},{},{},{},{},{},{}\n", i + 1, p.nu * df, p.amplitude, p.amplitude / 2f64.sqrt(), ph, p.bin, p.nu - p.bin as f64, dbc));
        peak_rows.push(json!({
            "name": format!("peak {}", i + 1),
            "frequency_Hz": num(p.nu * df),
            "amplitude": num(p.amplitude),
            "rms": num(p.amplitude / 2f64.sqrt()),
            "phase_deg": num(p.phase_deg),
            "bin": p.bin,
            "relative_dB": num(dbc),
        }));
    }
    if let Err(e) = std::fs::write(out("peaks.csv"), s) {
        fail(&format!("cannot write out/peaks.csv: {e}"), None);
    }
    let mut s = String::from("order,frequency_Hz,folded,amplitude,relative,relative_dB\n");
    let mut harm_rows: Vec<Value> = Vec::new();
    for h in &harms {
        let r = (h.power / p1).sqrt();
        let a = (2.0 * h.power).sqrt();
        let dbc = if r > 0.0 { format!("{}", 20.0 * r.log10()) } else { String::new() };
        s.push_str(&format!("{},{},{},{},{},{}\n", h.order, h.freq, h.folded, a, r, dbc));
        if harm_rows.len() < 20 {
            harm_rows.push(json!({
                "name": format!("H{}", h.order),
                "frequency_Hz": num(h.freq),
                "folded": h.folded,
                "amplitude": num(a),
                "relative": num(r),
                "relative_dB": num(20.0 * r.log10()),
            }));
        }
    }
    if let Err(e) = std::fs::write(out("harmonics.csv"), s) {
        fail(&format!("cannot write out/harmonics.csv: {e}"), None);
    }

    let second = peaks.get(1);
    // a line at Nyquist is +A, -A, ...: its RMS is A, not A/sqrt 2
    let fund_rms = if at_nyquist.get() && fund.nu >= nyquist_bins { fund.amplitude } else { fund.amplitude / 2f64.sqrt() };
    done(json!({
        "source": source,
        "unit": unit,
        "sample_count": n,
        "sample_rate_Hz": num(fs),
        "record_length_s": num(n as f64 / fs),
        "resolution_Hz": num(df),
        "window": window_name,
        "enbw_bins": num(enbw_bins),
        "detrend": detrend,
        "mean": num(mean),
        "rms": num(mean_square.sqrt()),
        "variance": num(variance),
        "peak_to_peak": num(hi - lo),
        "fundamental_Hz": num(f0),
        "fundamental_amplitude": num(fund.amplitude),
        "fundamental_rms": num(fund_rms),
        "fundamental_phase_deg": num(fund.phase_deg),
        "fundamental_bin": fund.bin,
        "fundamental_bin_offset": num(fund.nu - fund.bin as f64),
        "peak_count": peaks.len(),
        "peak2_frequency_Hz": second.map(|p| num(p.nu * df)).unwrap_or(Value::Null),
        "peak2_amplitude": second.map(|p| num(p.amplitude)).unwrap_or(Value::Null),
        "peaks": peak_rows,
        "harmonics_counted": harms.len(),
        "harmonics": harm_rows,
        "harmonic_2_rel": num(rel(2)),
        "harmonic_3_rel": num(rel(3)),
        "harmonic_5_rel": num(rel(5)),
        "thd": num(thd),
        "thd_percent": num(100.0 * thd),
        "thd_dB": num(if thd > 0.0 { 20.0 * thd.log10() } else { f64::NAN }),
        "snr_dB": num(snr_db),
        "sinad_dB": num(sinad_db),
        "enob_bits": num(enob),
        "sfdr_dB": num(sfdr_db),
        "signal_power": num(p1),
        "harmonic_power": num(p_harm),
        "noise_power": num(p_noise),
        "psd_method": psd_method,
        "segment_length": seg_len,
        "segment_count": seg_count,
        "psd_resolution_Hz": num(psd_df),
        "psd_integral": num(psd_integral),
        "noise_floor_psd": num(noise_floor),
        "warnings": warnings,
    }));
}
