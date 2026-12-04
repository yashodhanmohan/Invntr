#![forbid(unsafe_code)]
//! Allan deviation of a frequency (rate) or phase (integrated) time series.
//!
//! Estimator: the overlapping Allan variance, computed on the phase x (the time integral of the
//! rate y) at averaging time tau = m tau0:
//!   AVAR(tau) = sum_i (x[i+2m] - 2 x[i+m] + x[i])^2 / (2 tau^2 (Nx - 2m)),  i = 0 .. Nx-2m-1.
//! Averaging factors m are spaced logarithmically.
//!
//! Noise terms (the usual power-law model, fitted to the variance with non-negative coefficients):
//!   white noise      sigma^2 = N^2 / tau              (slope -1/2)
//!   bias instability sigma^2 = B^2 * 2 ln2 / pi       (slope 0)
//!   random walk      sigma^2 = K^2 tau / 3            (slope +1/2)
//!   drift (ramp)     sigma^2 = R^2 tau^2 / 2          (slope +1)
//! Sampling error of each point: delta = 1 / sqrt(2 (N/m - 1)), the simple estimate for N rate
//! samples in clusters of m (a conservative figure for the overlapping estimator).
//!
//! Units: `unit` is the unit of the rate samples (kind=phase: the phase samples are in unit times
//! seconds). The coefficients carry unit s^0.5 (N), unit (B), unit s^-0.5 (K) and unit/s (R); the
//! kernel's units take whole powers only, so each is reported as its term's value at 1 s, which is
//! the coefficient's number in the unit of the samples (the true dimension is in
//! regions.<term>.coefficient_unit).

use bench_protocol::{Request, done, fail, out};
use bench_science::finite_json;
use bench_science::linalg::solve_linear;
use serde_json::{Map, Value, json};
use std::f64::consts::{LN_2, PI};
use std::fmt::Write as _;

const MAX_SAMPLES: usize = 2_000_000;
const TERMS: [&str; 4] = ["white_noise", "bias_instability", "random_walk", "drift"];
const SLOPES: [f64; 4] = [-0.5, 0.0, 0.5, 1.0];

/// xoshiro256** seeded through splitmix64: the same seed gives the same series everywhere.
struct Rng {
    s: [u64; 4],
}

impl Rng {
    fn new(seed: u64) -> Rng {
        let mut z = seed;
        let mut next = || {
            z = z.wrapping_add(0x9E37_79B9_7F4A_7C15);
            let mut x = z;
            x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            x ^ (x >> 31)
        };
        Rng { s: [next(), next(), next(), next()] }
    }
    fn next_u64(&mut self) -> u64 {
        let r = self.s[1].wrapping_mul(5).rotate_left(7).wrapping_mul(9);
        let t = self.s[1] << 17;
        self.s[2] ^= self.s[0];
        self.s[3] ^= self.s[1];
        self.s[1] ^= self.s[2];
        self.s[0] ^= self.s[3];
        self.s[2] ^= t;
        self.s[3] = self.s[3].rotate_left(45);
        r
    }
    /// Uniform in (0, 1), never 0 or 1.
    fn uniform(&mut self) -> f64 {
        ((self.next_u64() >> 11) as f64 + 0.5) / (1u64 << 53) as f64
    }
    /// Standard normal by Box-Muller.
    fn normal(&mut self) -> f64 {
        let u1 = self.uniform();
        let u2 = self.uniform();
        (-2.0 * u1.ln()).sqrt() * (2.0 * PI * u2).cos()
    }
}

/// Overlapping Allan variance of phase `x` at averaging factor `m`; also the number of terms.
fn avar(x: &[f64], m: usize, tau0: f64) -> (f64, usize) {
    let n = x.len() - 2 * m;
    let mut s = 0.0;
    for i in 0..n {
        let d = x[i + 2 * m] - 2.0 * x[i + m] + x[i];
        s += d * d;
    }
    let tau = m as f64 * tau0;
    (s / (2.0 * tau * tau * n as f64), n)
}

/// The variance each noise term contributes at `tau` for a unit coefficient squared.
fn basis(tau: f64) -> [f64; 4] {
    [1.0 / tau, 2.0 * LN_2 / PI, tau / 3.0, tau * tau / 2.0]
}

/// Non-negative weighted least squares of the variance on the four terms, by trying every subset
/// (15) and keeping the one with the smallest chi^2 + 2 k (k terms): exact for so few terms, and
/// a term is added only when it buys more than its count.
fn fit_terms(taus: &[f64], var: &[f64], delta: &[f64]) -> Option<[f64; 4]> {
    let vmax = var.iter().copied().fold(0.0, f64::max);
    if vmax <= 0.0 || vmax.is_nan() {
        return None;
    }
    let floor = vmax * 1e-12;
    // The variance of a variance estimate is (2 delta sigma^2)^2.
    let w: Vec<f64> = var.iter().zip(delta).map(|(&v, &d)| 1.0 / (2.0 * d * v.max(floor)).powi(2)).collect();
    let f: Vec<[f64; 4]> = taus.iter().map(|&t| basis(t)).collect();
    let mut scale = [0.0; 4];
    for j in 0..4 {
        scale[j] = f.iter().zip(&w).map(|(fi, wi)| wi * fi[j] * fi[j]).sum::<f64>().sqrt();
        if !(scale[j] > 0.0) || !scale[j].is_finite() {
            return None;
        }
    }
    let mut best: Option<(f64, [f64; 4])> = None;
    for mask in 1u32..16 {
        let cols: Vec<usize> = (0..4).filter(|j| mask & (1 << j) != 0).collect();
        let k = cols.len();
        if k > taus.len() {
            continue;
        }
        let mut a = vec![vec![0.0; k]; k];
        let mut b = vec![0.0; k];
        for i in 0..taus.len() {
            for (p, &jp) in cols.iter().enumerate() {
                let fp = f[i][jp] / scale[jp];
                b[p] += w[i] * fp * var[i];
                for (q, &jq) in cols.iter().enumerate() {
                    a[p][q] += w[i] * fp * f[i][jq] / scale[jq];
                }
            }
        }
        let Ok(sol) = solve_linear(a, b) else { continue };
        if sol.iter().any(|c| !c.is_finite() || *c < 0.0) {
            continue;
        }
        let mut c = [0.0; 4];
        for (p, &jp) in cols.iter().enumerate() {
            c[jp] = sol[p] / scale[jp];
        }
        let chi2: f64 = (0..taus.len())
            .map(|i| {
                let model: f64 = (0..4).map(|j| c[j] * f[i][j]).sum();
                w[i] * (var[i] - model).powi(2)
            })
            .sum();
        let score = chi2 + 2.0 * k as f64;
        if score.is_finite() && best.as_ref().is_none_or(|(s, _)| score < *s) {
            best = Some((score, c));
        }
    }
    best.map(|(_, c)| c)
}

fn number_list(v: &Value, name: &str) -> Vec<f64> {
    let Some(a) = v.as_array() else {
        fail(&format!("'{name}' must be a list of numbers"), Some("write values='[0.1, -0.2, 0.05, ...]' (equally spaced samples)"))
    };
    let mut xs = Vec::with_capacity(a.len());
    for (i, x) in a.iter().enumerate() {
        match x.as_f64() {
            Some(f) if f.is_finite() => xs.push(f),
            _ => fail(&format!("'{name}' item {} is not a finite number", i + 1), Some("remove gaps and text; every sample must be a number")),
        }
    }
    xs
}

fn whole(req: &Request, key: &str, default: f64, lo: f64, hi: f64) -> f64 {
    let x = req.f64(key).unwrap_or(default);
    if !x.is_finite() || x.fract() != 0.0 || x < lo || x > hi {
        fail(&format!("'{key}' must be a whole number from {lo} to {hi}"), Some(&format!("write {key}={default}")));
    }
    x
}

fn nonneg(req: &Request, key: &str, default: f64) -> f64 {
    let x = req.f64(key).unwrap_or(default);
    if !x.is_finite() || x < 0.0 {
        fail(&format!("'{key}' must be zero or positive"), Some(&format!("write {key}={default}")));
    }
    x
}

fn main() {
    let req = Request::read();

    let kind = req.str("kind").unwrap_or("frequency");
    if kind != "frequency" && kind != "phase" {
        fail(&format!("unknown kind '{kind}'"), Some("use kind='\"frequency\"' (rate samples) or kind='\"phase\"' (their time integral)"));
    }
    let tau0 = req.f64("sample_interval_s").unwrap_or(1.0);
    if !tau0.is_finite() || tau0 <= 0.0 {
        fail("'sample_interval_s' must be a positive number of seconds", Some("write sample_interval_s=0.01 for 100 Hz data"));
    }
    let unit = req.str("unit").unwrap_or("1").to_string();
    let ppd = whole(&req, "points_per_decade", 10.0, 1.0, 100.0);
    let frac = req.f64("max_tau_fraction").unwrap_or(0.2);
    if !frac.is_finite() || frac <= 0.0 || frac > 0.5 {
        fail("'max_tau_fraction' must be above 0 and at most 0.5", Some("write max_tau_fraction=0.2 (the longest averaging time as a share of the record)"));
    }

    // The series: given, or synthesised from a seeded generator.
    let given = req.inputs.get("values").filter(|v| !v.is_null()).map(|v| number_list(v, "values")).filter(|v| !v.is_empty());
    let synth_n = whole(&req, "synth_n", 0.0, 0.0, MAX_SAMPLES as f64) as usize;
    let mut source = "values";
    let series: Vec<f64> = match (given, synth_n) {
        (Some(_), n) if n > 0 => fail("both 'values' and 'synth_n' were given", Some("pass measured samples in 'values', or set synth_n to synthesise a series, not both")),
        (Some(v), _) => v,
        (None, 0) => fail("no data: 'values' is empty and 'synth_n' is 0", Some("pass values='[...]' (equally spaced samples), or synth_n=100000 with synth_white_sd, synth_walk_step_sd, synth_drift_per_sample")),
        (None, n) => {
            if kind != "frequency" {
                fail("the synthetic series is a rate series", Some("use kind='\"frequency\"' with synth_n"));
            }
            source = "synthetic";
            let white = nonneg(&req, "synth_white_sd", 1.0);
            let step = nonneg(&req, "synth_walk_step_sd", 0.0);
            let drift = req.f64("synth_drift_per_sample").unwrap_or(0.0);
            let offset = req.f64("synth_offset").unwrap_or(0.0);
            if !drift.is_finite() || !offset.is_finite() {
                fail("'synth_drift_per_sample' and 'synth_offset' must be finite numbers", Some("write synth_drift_per_sample=0 synth_offset=0"));
            }
            let seed = whole(&req, "seed", 1.0, 0.0, 9_007_199_254_740_992.0) as u64;
            let mut rw = Rng::new(seed);
            let mut rk = Rng::new(seed ^ 0x5DEE_CE66_D1CE_4E5B);
            let mut walk = 0.0;
            (0..n)
                .map(|k| {
                    if step > 0.0 && k > 0 {
                        walk += step * rk.normal();
                    }
                    let noise = if white > 0.0 { white * rw.normal() } else { 0.0 };
                    offset + drift * k as f64 + noise + walk
                })
                .collect()
        }
    };
    if series.len() < 4 {
        fail(&format!("{} samples are too few", series.len()), Some("give at least 4 equally spaced samples; hundreds or more for a useful curve"));
    }
    if series.len() > MAX_SAMPLES {
        fail(&format!("{} samples exceed the limit of {MAX_SAMPLES}", series.len()), Some("decimate the record (average neighbouring samples) and raise sample_interval_s to match"));
    }

    // Phase x: given, or the running integral of the rate with its mean removed (a constant rate
    // does not change an Allan deviation; removing it keeps the sum small).
    let x: Vec<f64> = if kind == "phase" {
        series.clone()
    } else {
        let mean = series.iter().sum::<f64>() / series.len() as f64;
        let mut x = Vec::with_capacity(series.len() + 1);
        let mut acc = 0.0;
        x.push(0.0);
        for &y in &series {
            acc += (y - mean) * tau0;
            x.push(acc);
        }
        x
    };
    let nx = x.len();
    let n_rate = nx - 1;
    let m_cap = (nx - 1) / 2;
    let m_max = ((frac * n_rate as f64).floor() as usize).clamp(1, m_cap);

    // Logarithmic averaging factors.
    let mut ms: Vec<usize> = vec![];
    let mut j = 0.0_f64;
    loop {
        let m = 10_f64.powf(j / ppd).round() as usize;
        if m > m_max {
            break;
        }
        if ms.last() != Some(&m) {
            ms.push(m);
        }
        j += 1.0;
    }

    let rel_err = |m: usize| 1.0 / (2.0 * (n_rate as f64 / m as f64 - 1.0)).sqrt();
    let taus: Vec<f64> = ms.iter().map(|&m| m as f64 * tau0).collect();
    let mut var = Vec::with_capacity(ms.len());
    let mut terms = Vec::with_capacity(ms.len());
    for &m in &ms {
        let (v, n) = avar(&x, m, tau0);
        var.push(v);
        terms.push(n);
    }
    let adev: Vec<f64> = var.iter().map(|v| v.sqrt()).collect();
    let delta: Vec<f64> = ms.iter().map(|&m| rel_err(m)).collect();
    if adev.iter().any(|a| !a.is_finite()) {
        fail("the deviation overflowed", Some("rescale the samples (they are too large to square) and state the new unit"));
    }

    // One averaging time on request, snapped to a whole number of samples.
    let mut query = (Value::Null, Value::Null);
    if let Some(tq) = req.f64("tau_query_s") {
        let mq = (tq / tau0).round();
        if !tq.is_finite() || tq <= 0.0 || mq < 1.0 || mq > m_cap as f64 {
            fail(
                &format!("'tau_query_s' = {tq} s is outside what this record supports ({} s to {} s)", tau0, m_cap as f64 * tau0),
                Some("ask for an averaging time between one sample interval and half the record"),
            );
        }
        let (v, _) = avar(&x, mq as usize, tau0);
        query = (finite_json(v.sqrt()), json!(mq * tau0));
    }

    // Minimum and whether the record resolves it (2 sigma on both sides).
    let n_tau = ms.len();
    let mut i_min = 0;
    for i in 1..n_tau {
        if adev[i] < adev[i_min] {
            i_min = i;
        }
    }
    let upper_min = adev[i_min] * (1.0 + 2.0 * delta[i_min]);
    let clears = |i: usize| adev[i] * (1.0 - 2.0 * delta[i]) > upper_min;
    let falls_before = (0..i_min).any(clears);
    let rises_after = (i_min + 1..n_tau).any(clears);
    let all_zero = adev.iter().all(|a| *a == 0.0);
    let location = if all_zero {
        "flat_zero"
    } else if n_tau == 1 {
        "single_tau"
    } else if i_min == 0 {
        "shortest_tau"
    } else if i_min == n_tau - 1 {
        "longest_tau"
    } else {
        "interior"
    };
    let resolved = location == "interior" && falls_before && rises_after;
    let mut warnings: Vec<String> = vec![];
    match location {
        "flat_zero" => warnings.push("Every deviation is zero: the series is constant (or a pure offset in rate).".into()),
        "single_tau" => warnings.push("Only one averaging time fits this record: give more samples.".into()),
        "shortest_tau" => warnings.push("The deviation rises from the shortest averaging time: the white-noise region lies below the sample interval; sample faster to see it.".into()),
        "longest_tau" => warnings.push("The deviation is still falling at the longest averaging time: the record is too short to show the floor; record longer.".into()),
        _ => {
            if !rises_after {
                warnings.push("The rise after the minimum is inside the sampling error (2 sigma): the floor is not established; record longer.".into());
            }
            if !falls_before {
                warnings.push("The fall before the minimum is inside the sampling error (2 sigma).".into());
            }
        }
    }

    // Overall log-log slope (weights 1/delta^2), over the points with a positive deviation.
    let pos: Vec<usize> = (0..n_tau).filter(|&i| adev[i] > 0.0).collect();
    let slope = if pos.len() >= 2 {
        let (mut sw, mut sx, mut sy) = (0.0, 0.0, 0.0);
        for &i in &pos {
            let w = 1.0 / (delta[i] * delta[i]);
            sw += w;
            sx += w * taus[i].ln();
            sy += w * adev[i].ln();
        }
        let (xm, ym) = (sx / sw, sy / sw);
        let (mut sxx, mut sxy) = (0.0, 0.0);
        for &i in &pos {
            let w = 1.0 / (delta[i] * delta[i]);
            sxx += w * (taus[i].ln() - xm).powi(2);
            sxy += w * (taus[i].ln() - xm) * (adev[i].ln() - ym);
        }
        if sxx > 0.0 { Some(sxy / sxx) } else { None }
    } else {
        None
    };

    // The four-term fit and where each term is the largest.
    let coef2 = if n_tau >= 2 { fit_terms(&taus, &var, &delta) } else { None };
    let mut dominant: Vec<Option<usize>> = vec![None; n_tau];
    let mut model: Vec<Option<f64>> = vec![None; n_tau];
    if let Some(c) = coef2 {
        for i in 0..n_tau {
            let f = basis(taus[i]);
            let parts: Vec<f64> = (0..4).map(|j| c[j] * f[j]).collect();
            let total: f64 = parts.iter().sum();
            model[i] = Some(total.sqrt());
            let mut jb = 0;
            for j in 1..4 {
                if parts[j] > parts[jb] {
                    jb = j;
                }
            }
            if parts[jb] > 0.0 {
                dominant[i] = Some(jb);
            }
        }
    }
    let coef_units = [format!("({unit}) s^0.5"), unit.clone(), format!("({unit}) s^-0.5"), format!("({unit})/s")];
    let mut regions = Map::new();
    let mut coefs: [Value; 4] = [Value::Null, Value::Null, Value::Null, Value::Null];
    for j in 0..4 {
        let idx: Vec<usize> = (0..n_tau).filter(|&i| dominant[i] == Some(j)).collect();
        let seen = !idx.is_empty();
        if seen {
            coefs[j] = finite_json(coef2.map(|c| c[j].sqrt()).unwrap_or(f64::NAN));
        }
        regions.insert(
            TERMS[j].to_string(),
            json!({
                "slope": SLOPES[j],
                "seen": seen,
                "coefficient": coefs[j].clone(),
                "coefficient_unit": coef_units[j],
                "tau_from_s": idx.first().map(|&i| taus[i]),
                "tau_to_s": idx.last().map(|&i| taus[i]),
                "points": idx.len(),
            }),
        );
    }

    // The curve as csv.
    let mut csv = String::from("tau_s,m,adev,adev_low_1sigma,adev_high_1sigma,rel_error,terms,local_slope,model_adev,dominant_term\n");
    for i in 0..n_tau {
        let (lo, hi) = (if i > 0 { i - 1 } else { i }, if i + 1 < n_tau { i + 1 } else { i });
        let local = if hi > lo && adev[lo] > 0.0 && adev[hi] > 0.0 { format!("{:.6}", (adev[hi] / adev[lo]).ln() / (taus[hi] / taus[lo]).ln()) } else { String::new() };
        let _ = writeln!(
            csv,
            "{:e},{},{:e},{:e},{:e},{:.6},{},{},{},{}",
            taus[i],
            ms[i],
            adev[i],
            adev[i] * (1.0 - delta[i]).max(0.0),
            adev[i] * (1.0 + delta[i]),
            delta[i],
            terms[i],
            local,
            model[i].filter(|m| m.is_finite()).map(|m| format!("{m:e}")).unwrap_or_default(),
            dominant[i].map(|j| TERMS[j]).unwrap_or(""),
        );
    }
    if let Err(e) = std::fs::write(out("allan.csv"), csv) {
        fail(&format!("cannot write out/allan.csv: {e}"), None);
    }

    let adev_max = adev.iter().copied().fold(0.0, f64::max);
    done(json!({
        "source": source,
        "kind": kind,
        "unit": unit,
        "sample_count": series.len(),
        "record_length_s": n_rate as f64 * tau0,
        "tau_count": n_tau,
        "tau_min_s": taus[0],
        "tau_max_s": taus[n_tau - 1],
        "adev_tau0": finite_json(adev[0]),
        "adev_min": finite_json(adev[i_min]),
        "tau_at_min_s": taus[i_min],
        "adev_min_rel_error": finite_json(delta[i_min]),
        "adev_max": finite_json(adev_max),
        "adev_at_query": query.0,
        "query_tau_s": query.1,
        "minimum_location": location,
        "minimum_resolved": resolved,
        "loglog_slope": slope.map(finite_json).unwrap_or(Value::Null),
        "white_noise_coefficient": coefs[0].clone(),
        "bias_instability": coefs[1].clone(),
        "random_walk_coefficient": coefs[2].clone(),
        "drift_rate": coefs[3].clone(),
        "regions": Value::Object(regions),
        "curve": {
            "tau_s": taus,
            "adev": adev.iter().map(|a| finite_json(*a)).collect::<Vec<_>>(),
            "rel_error": delta,
        },
        "warnings": warnings,
    }));
}
