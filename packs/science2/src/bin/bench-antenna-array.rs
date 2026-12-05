#![forbid(unsafe_code)]
#![recursion_limit = "256"]
//! Uniform-spacing linear antenna array of isotropic elements: the array factor against angle.
//!
//! Angle theta is measured from the array axis (0 = endfire, 90 = broadside, 180 = the other
//! endfire). With spacing d (in wavelengths), k d = 2 pi d and progressive phase beta,
//!
//!   psi = k d cos(theta) + beta,   AF(psi) = sum_n a_n cos((n - (N-1)/2) psi)
//!
//! for real, symmetric, non-negative weights a_n (so AF is real and its largest value, sum a_n,
//! sits at psi = 0 and at every psi = 2 pi m: the main beam and the grating lobes).
//!
//! Everything is found on the exact array factor: a grid in u = cos(theta) only brackets the
//! features, then nulls and half-power points are bisected and lobe peaks refined by golden
//! section. Directivity is the exact double sum
//!
//!   D = P_peak / sum_{n,m} a_n a_m cos((n-m) beta) sin((n-m) k d) / ((n-m) k d)
//!
//! (the average of |AF|^2 over the sphere, done term by term), checked against Simpson's rule.
//!
//! Tapers: uniform; binomial a_n = C(N-1, n); Dolph-Chebyshev, AF = T_{N-1}(x0 cos(psi/2)) with
//! T_{N-1}(x0) = R, weights by the discrete Fourier sum of that polynomial over N points (exact,
//! because AF holds N harmonics); custom weights given by the caller.

use bench_protocol::{Request, done, fail, out};
use bench_science::finite_json;
use serde_json::{Value, json};
use std::f64::consts::PI;
use std::fmt::Write as _;

const N_MAX: usize = 500;
const LIST_MAX: usize = 200;

/// AF(psi) = sum a_n cos((n - c) psi), c = (N-1)/2, by rotating one phasor (one sin_cos call).
fn af(w: &[f64], psi: f64) -> f64 {
    let c = (w.len() as f64 - 1.0) / 2.0;
    let (mut ci, mut cr) = (-c * psi).sin_cos();
    let (si, sr) = psi.sin_cos();
    let mut s = 0.0;
    for &a in w {
        s += a * cr;
        let t = cr * sr - ci * si;
        ci = ci * sr + cr * si;
        cr = t;
    }
    s
}

/// Chebyshev polynomial of the first kind, any real x.
fn cheb(m: usize, x: f64) -> f64 {
    let mf = m as f64;
    if x.abs() <= 1.0 {
        (mf * x.acos()).cos()
    } else {
        let v = (mf * x.abs().acosh()).cosh();
        if x < 0.0 && m % 2 == 1 { -v } else { v }
    }
}

/// Root of g in [a, b], g(a) and g(b) of opposite sign (or one of them zero).
fn bisect(g: &dyn Fn(f64) -> f64, mut a: f64, mut b: f64) -> f64 {
    let mut ga = g(a);
    if ga == 0.0 {
        return a;
    }
    for _ in 0..200 {
        let m = 0.5 * (a + b);
        if m <= a.min(b) || m >= a.max(b) {
            break;
        }
        let gm = g(m);
        if gm == 0.0 {
            return m;
        }
        if (gm < 0.0) == (ga < 0.0) {
            a = m;
            ga = gm;
        } else {
            b = m;
        }
    }
    0.5 * (a + b)
}

/// Minimiser of a unimodal g on [a, b] by golden section; the end points are candidates too.
fn golden_min(g: &dyn Fn(f64) -> f64, mut a: f64, mut b: f64) -> (f64, f64) {
    let (a0, b0) = (a, b);
    let r = 0.5 * (5f64.sqrt() - 1.0);
    let mut x1 = b - r * (b - a);
    let mut x2 = a + r * (b - a);
    let (mut g1, mut g2) = (g(x1), g(x2));
    for _ in 0..90 {
        if g1 < g2 {
            b = x2;
            x2 = x1;
            g2 = g1;
            x1 = b - r * (b - a);
            g1 = g(x1);
        } else {
            a = x1;
            x1 = x2;
            g1 = g2;
            x2 = a + r * (b - a);
            g2 = g(x2);
        }
    }
    let mut best = (0.5 * (a + b), g(0.5 * (a + b)));
    for x in [a0, b0] {
        let gx = g(x);
        if gx < best.1 {
            best = (x, gx);
        }
    }
    best
}

fn theta_deg(u: f64) -> f64 {
    u.clamp(-1.0, 1.0).acos().to_degrees()
}

/// Width in degrees of a beam bounded by u_low (larger theta) and u_high (smaller theta). A side
/// with no bound means the beam runs into the array axis, where the pattern mirrors: the width is
/// then twice the angle from the axis to the bound that exists.
fn width_deg(u_low: Option<f64>, u_high: Option<f64>) -> Option<f64> {
    match (u_low, u_high) {
        (Some(a), Some(b)) => Some(theta_deg(a) - theta_deg(b)),
        (Some(a), None) => Some(2.0 * theta_deg(a)),
        (None, Some(b)) => Some(2.0 * (180.0 - theta_deg(b))),
        (None, None) => None,
    }
}

fn db(ratio: f64) -> f64 {
    10.0 * ratio.log10()
}

fn opt(x: Option<f64>) -> Value {
    x.map_or(Value::Null, finite_json)
}

fn weights_for(taper: &str, n: usize, sidelobe_db: f64) -> Vec<f64> {
    match taper {
        "binomial" => {
            let mut w = vec![1.0; n];
            for i in 1..n {
                w[i] = w[i - 1] * (n - i) as f64 / i as f64;
            }
            w
        }
        "chebyshev" => {
            let r = 10f64.powf(sidelobe_db / 20.0);
            let x0 = (r.acosh() / (n as f64 - 1.0)).cosh();
            let c = (n as f64 - 1.0) / 2.0;
            let g: Vec<f64> = (0..n).map(|i| cheb(n - 1, x0 * (PI * i as f64 / n as f64).cos())).collect();
            let mut w: Vec<f64> = (0..n)
                .map(|k| (0..n).map(|i| g[i] * ((k as f64 - c) * 2.0 * PI * i as f64 / n as f64).cos()).sum::<f64>() / n as f64)
                .collect();
            for k in 0..n / 2 {
                let m = 0.5 * (w[k] + w[n - 1 - k]);
                w[k] = m;
                w[n - 1 - k] = m;
            }
            w
        }
        _ => vec![1.0; n],
    }
}

fn main() {
    let req = Request::read();
    let taper = req.str("taper").unwrap_or("uniform").to_string();
    if !["uniform", "binomial", "chebyshev", "custom"].contains(&taper.as_str()) {
        fail(&format!("taper \"{taper}\" is not known"), Some("use \"uniform\", \"binomial\", \"chebyshev\" or \"custom\""));
    }
    let d = req.f64("spacing_wavelengths").unwrap_or(0.5);
    if !d.is_finite() || d < 0.01 || d > 10.0 {
        fail("spacing_wavelengths must lie between 0.01 and 10", Some("give the element spacing divided by the wavelength, for example 0.5"));
    }
    let kd = 2.0 * PI * d;

    // Weights.
    let mut w: Vec<f64>;
    if taper == "custom" {
        let Some(arr) = req.inputs.get("weights").and_then(Value::as_array) else {
            fail("taper \"custom\" needs weights", Some("give weights as a list of element amplitudes, for example weights='[1,2,2,1]'"));
        };
        w = Vec::with_capacity(arr.len());
        for v in arr {
            match v.as_f64() {
                Some(x) if x.is_finite() && x >= 0.0 => w.push(x),
                _ => fail("every weight must be a number that is zero or positive", Some("give real amplitudes such as [1, 2, 2, 1]; phase is set by phase_deg or steer_angle_deg")),
            }
        }
        if w.len() < 2 || w.len() > N_MAX {
            fail(&format!("weights holds {} values; an array needs 2 to {N_MAX} elements", w.len()), Some("give one amplitude per element"));
        }
        let top = w.iter().cloned().fold(0.0, f64::max);
        if top <= 0.0 {
            fail("all weights are zero", Some("give at least one positive amplitude"));
        }
        for k in 0..w.len() / 2 {
            if (w[k] - w[w.len() - 1 - k]).abs() > 1e-9 * top {
                fail("custom weights must be symmetric about the centre of the array", Some("mirror the list, for example [1, 2, 3, 2, 1]"));
            }
        }
    } else {
        let nf = req.f64("n_elements").unwrap_or(8.0);
        if !nf.is_finite() || nf.fract() != 0.0 || nf < 2.0 || nf > N_MAX as f64 {
            fail(&format!("n_elements must be a whole number from 2 to {N_MAX}"), Some("for example n_elements=8"));
        }
        let n = nf as usize;
        let sl = req.f64("sidelobe_db").unwrap_or(26.0);
        if taper == "chebyshev" {
            if n < 3 {
                fail("a Chebyshev taper needs at least 3 elements", Some("two elements have no sidelobe to set; use taper \"uniform\""));
            }
            if !sl.is_finite() || !(5.0..=100.0).contains(&sl) {
                fail("sidelobe_db must lie between 5 and 100", Some("give the sidelobe level below the main beam as a positive number of dB, for example 26"));
            }
        }
        w = weights_for(&taper, n, sl);
        if w.iter().any(|x| !x.is_finite() || *x <= 0.0) {
            fail("the taper could not be computed for these inputs", Some("lower sidelobe_db or the number of elements"));
        }
    }
    let n = w.len();
    let top = w.iter().cloned().fold(0.0, f64::max);
    for x in w.iter_mut() {
        *x /= top;
    }
    let sum: f64 = w.iter().sum();
    let sum_sq: f64 = w.iter().map(|x| x * x).sum();

    // Phase.
    let steer = req.inputs.get("steer_angle_deg").and_then(Value::as_f64);
    let beta = match steer {
        Some(t) => {
            if !t.is_finite() || !(0.0..=180.0).contains(&t) {
                fail("steer_angle_deg must lie between 0 and 180", Some("the angle is measured from the array axis: 90 is broadside, 0 and 180 are endfire"));
            }
            let c = if (t - 90.0).abs() < 1e-12 { 0.0 } else { t.to_radians().cos() };
            -kd * c
        }
        None => {
            let p = req.f64("phase_deg").unwrap_or(0.0);
            if !p.is_finite() || p.abs() > 3600.0 {
                fail("phase_deg must lie between -3600 and 3600", Some("give the phase step from one element to the next in degrees, for example -90"));
            }
            p.to_radians()
        }
    };

    let mut warnings: Vec<String> = vec![];
    let fu = |u: f64| af(&w, kd * u + beta);
    let pw = |u: f64| {
        let f = fu(u);
        f * f
    };

    // Grid in u = cos(theta): about 64 samples per lobe.
    let mut m = (64.0 * (2.0 * d * n as f64 + 2.0).ceil()) as usize;
    m = m.clamp(2048, 640_000);
    m += m % 2;
    let h = 2.0 / m as f64;
    let ug = |i: usize| if i == m { 1.0 } else { -1.0 + i as f64 * h };
    let f: Vec<f64> = (0..=m).map(|i| fu(ug(i))).collect();
    let p: Vec<f64> = f.iter().map(|x| x * x).collect();
    let p_grid_max = p.iter().cloned().fold(0.0, f64::max);

    // Principal maxima psi = 2 pi m inside visible space.
    let m_lo = ((beta - kd) / (2.0 * PI)).floor() as i64 - 1;
    let m_hi = ((beta + kd) / (2.0 * PI)).ceil() as i64 + 1;
    let mut principal: Vec<(i64, f64)> = vec![];
    for mm in m_lo..=m_hi {
        let u = (2.0 * PI * mm as f64 - beta) / kd;
        if u.abs() <= 1.0 + 1e-12 {
            principal.push((mm, u.clamp(-1.0, 1.0)));
        }
    }
    principal.sort_by_key(|x| x.0.abs());

    // Lobe peaks: (u, power).
    let mut maxima: Vec<(f64, f64)> = vec![];
    for i in 0..=m {
        let is_max = if i == 0 {
            p[0] > p[1]
        } else if i == m {
            p[m] >= p[m - 1]
        } else {
            p[i] >= p[i - 1] && p[i] > p[i + 1]
        };
        if !is_max || p[i] <= 1e-20 * p_grid_max {
            continue;
        }
        let (a, b) = (ug(i.saturating_sub(1)), ug((i + 1).min(m)));
        let (u, neg) = golden_min(&|u| -pw(u), a, b);
        maxima.push((u, -neg));
    }
    if maxima.is_empty() {
        fail("the pattern has no maximum", Some("check the weights and the spacing"));
    }

    let main_visible = !principal.is_empty();
    let (u_main, p_peak, main_idx);
    if main_visible {
        let um = principal[0].1;
        let mut k = 0;
        for (i, x) in maxima.iter().enumerate() {
            if (x.0 - um).abs() < (maxima[k].0 - um).abs() {
                k = i;
            }
        }
        maxima[k] = (um, sum * sum);
        u_main = um;
        p_peak = sum * sum;
        main_idx = k;
        if principal[0].0 != 0 {
            warnings.push("the phase step exceeds k d: the lobe taken as the main beam is a grating lobe (psi is a multiple of 360 deg other than 0)".into());
        }
    } else {
        let mut k = 0;
        for (i, x) in maxima.iter().enumerate() {
            if x.1 > maxima[k].1 {
                k = i;
            }
        }
        u_main = maxima[k].0;
        p_peak = maxima[k].1;
        main_idx = k;
        warnings.push("the phase step exceeds k d: the peak of the main lobe (psi = 0) lies outside visible space; figures refer to the strongest part that is visible".into());
    }

    // Grating lobes and sidelobes.
    let mut grating: Vec<f64> = vec![];
    let mut side: Vec<(f64, f64)> = vec![];
    let mut adjacent: Vec<(f64, f64)> = vec![];
    for (i, &(u, pk)) in maxima.iter().enumerate() {
        if i == main_idx {
            continue;
        }
        if let Some(g) = principal.iter().skip(1).find(|g| (g.1 - u).abs() < 1e-6) {
            grating.push(g.1);
            continue;
        }
        side.push((u, pk));
        if i + 1 == main_idx || i == main_idx + 1 {
            adjacent.push((u, pk));
        }
    }
    // A grating lobe exactly on a grid edge may have been merged with a neighbour: list from the closed form.
    let grating: Vec<f64> = if main_visible { principal.iter().skip(1).map(|g| g.1).collect() } else { grating };
    // The strongest of a list of lobes (u, power). A symmetric pattern has its sidelobes in equal
    // pairs, and which of two equal lobes a machine calls the stronger hangs on the last bit of its
    // arithmetic. So lobes equal to within 1e-9 are a tie, and a tie goes to the lobe nearer the
    // main beam, then to the one at the larger u: the same lobe on every machine.
    let strongest = |lobes: &[(f64, f64)]| -> Option<(f64, f64)> {
        lobes.iter().cloned().fold(None, |best: Option<(f64, f64)>, x| match best {
            None => Some(x),
            Some(b) => {
                let tie = (b.1 - x.1).abs() <= 1e-9 * b.1.abs().max(x.1.abs());
                let (db_, dx) = ((b.0 - u_main).abs(), (x.0 - u_main).abs());
                let x_wins = if tie { dx < db_ - 1e-9 || ((dx - db_).abs() <= 1e-9 && x.0 > b.0) } else { x.1 > b.1 };
                Some(if x_wins { x } else { b })
            }
        })
    };
    let first_side = strongest(&adjacent);
    let max_side = strongest(&side);

    // Nulls (u values).
    let amp = p_peak.sqrt();
    let mut nulls: Vec<f64> = vec![];
    if taper == "binomial" {
        // AF = (2 cos(psi/2))^(N-1): one null of order N-1 at psi = pi (mod 2 pi).
        for mm in m_lo - 1..=m_hi + 1 {
            let u = ((2 * mm + 1) as f64 * PI - beta) / kd;
            if u.abs() <= 1.0 + 1e-12 {
                nulls.push(u.clamp(-1.0, 1.0));
            }
        }
    } else {
        if f[0].abs() < 1e-12 * amp {
            nulls.push(-1.0);
        }
        for i in 0..m {
            if (f[i] < 0.0) != (f[i + 1] < 0.0) {
                nulls.push(bisect(&fu, ug(i), ug(i + 1)));
            } else if taper == "custom" && i > 0 && p[i] <= p[i - 1] && p[i] < p[i + 1] && p[i] < 1e-6 * p_peak && (f[i - 1] < 0.0) == (f[i] < 0.0) {
                let (u, v) = golden_min(&pw, ug(i - 1), ug(i + 1));
                if v < 1e-18 * p_peak {
                    nulls.push(u);
                }
            }
        }
        if f[m].abs() < 1e-12 * amp {
            nulls.push(1.0);
        }
    }
    nulls.sort_by(|a, b| a.total_cmp(b));
    let mut clean: Vec<f64> = vec![];
    for u in nulls {
        let u = if u < -1.0 + 1e-7 { -1.0 } else if u > 1.0 - 1e-7 { 1.0 } else { u };
        if clean.last().is_none_or(|l| (u - l).abs() > 1e-9) {
            clean.push(u);
        }
    }
    let nulls = clean;
    let null_low = nulls.iter().cloned().filter(|u| *u < u_main).last();
    let null_high = nulls.iter().cloned().find(|u| *u > u_main);
    let fnbw = width_deg(null_low, null_high);

    // Half-power points.
    let half = 0.5 * p_peak;
    let gh = |u: f64| pw(u) - half;
    let mut hp_low = None;
    let mut prev = u_main;
    let mut i = (((u_main + 1.0) / h).floor() as usize).min(m);
    loop {
        let ui = ug(i);
        if ui <= prev {
            if p[i] < half {
                hp_low = Some(bisect(&gh, ui, prev));
                break;
            }
            prev = ui;
        }
        if i == 0 {
            break;
        }
        i -= 1;
    }
    let mut hp_high = None;
    let mut prev = u_main;
    let mut i = (((u_main + 1.0) / h).ceil() as usize).min(m);
    while i <= m {
        let ui = ug(i);
        if ui >= prev {
            if p[i] < half {
                hp_high = Some(bisect(&gh, ui, prev));
                break;
            }
            prev = ui;
        }
        i += 1;
    }
    let hpbw = width_deg(hp_low, hp_high);
    if hpbw.is_none() {
        warnings.push("the pattern never falls 3 dB below its peak: no half-power beamwidth".into());
    } else if hp_low.is_none() || hp_high.is_none() {
        if u_main.abs() < 1.0 - 1e-9 {
            warnings.push("the main beam is still above half power on the array axis: the beamwidth given spans the axis (twice the angle from the axis to the one half-power point)".into());
        }
    }

    // Directivity: exact sum over lags, and Simpson's rule on the grid as a check.
    let mut mean = sum_sq;
    for l in 1..n {
        let r: f64 = (0..n - l).map(|k| w[k] * w[k + l]).sum();
        let x = l as f64 * kd;
        mean += 2.0 * r * (l as f64 * beta).cos() * x.sin() / x;
    }
    if !(mean > 0.0) {
        fail("the radiated power came out as zero or negative (rounding, at very small spacing)", Some("use a larger spacing_wavelengths or fewer elements"));
    }
    let directivity = p_peak / mean;
    let mut simpson = p[0] + p[m];
    for i in 1..m {
        simpson += if i % 2 == 1 { 4.0 * p[i] } else { 2.0 * p[i] };
    }
    let mean_q = 0.5 * simpson * h / 3.0;
    let d_check = ((mean_q - mean) / mean).abs();
    if d_check > 1e-6 {
        warnings.push(format!("directivity: the exact sum and Simpson's rule differ by {d_check:.1e} (relative); the sum loses digits at very small spacing"));
    }

    let grating_free = grating.is_empty() && principal.first().is_none_or(|g| g.0 == 0);
    if !grating.is_empty() {
        warnings.push(format!("{} grating lobe(s) at full strength in visible space", grating.len()));
    }
    let d_limit = if main_visible && principal[0].0 == 0 { Some(1.0 / (1.0 + u_main.abs())) } else { None };

    // Files.
    let lobes_n = 2.0 * d * n as f64;
    let steps = ((40.0 * lobes_n) as usize).clamp(1800, 36_000);
    let mut csv = String::from("theta_deg,psi_deg,af_normalised,power_db\n");
    for i in 0..=steps {
        let th = 180.0 * i as f64 / steps as f64;
        let u = if i == steps { -1.0 } else { th.to_radians().cos() };
        let v = fu(u) / amp;
        let dbv = db(v * v).max(-150.0);
        let _ = writeln!(csv, "{th:.6},{:.6},{v:.9e},{dbv:.4}", (kd * u + beta).to_degrees());
    }
    let _ = std::fs::write(out("pattern.csv"), csv);
    let mut csv = String::from("element,weight,phase_deg\n");
    for (k, a) in w.iter().enumerate() {
        let _ = writeln!(csv, "{},{a:.12},{:.9}", k + 1, (k as f64 * beta).to_degrees());
    }
    let _ = std::fs::write(out("weights.csv"), csv);
    let mut null_deg: Vec<f64> = nulls.iter().map(|u| theta_deg(*u)).collect();
    null_deg.reverse();
    let mut csv = String::from("null_theta_deg\n");
    for t in &null_deg {
        let _ = writeln!(csv, "{t:.9}");
    }
    let _ = std::fs::write(out("nulls.csv"), csv);
    let mut lobes: Vec<(f64, f64, &str)> = vec![(theta_deg(u_main), 0.0, "main")];
    lobes.extend(grating.iter().map(|u| (theta_deg(*u), 0.0, "grating")));
    lobes.extend(side.iter().map(|x| (theta_deg(x.0), db(x.1 / p_peak), "sidelobe")));
    lobes.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut csv = String::from("theta_deg,level_db,kind\n");
    for l in &lobes {
        let _ = writeln!(csv, "{:.9},{:.6},{}", l.0, l.1, l.2);
    }
    let _ = std::fs::write(out("lobes.csv"), csv);

    if null_deg.len() > LIST_MAX || w.len() > LIST_MAX {
        warnings.push(format!("lists in the readings stop at {LIST_MAX} entries; out/nulls.csv and out/weights.csv hold all"));
    }
    let theta_main = theta_deg(u_main);
    let mut grating_deg: Vec<f64> = grating.iter().map(|u| theta_deg(*u)).collect();
    grating_deg.sort_by(|a, b| a.total_cmp(b));
    let list = |v: &[f64]| Value::Array(v.iter().take(LIST_MAX).map(|x| finite_json(*x)).collect());
    let edge = w[0];

    done(json!({
        "n_elements": n,
        "taper": taper,
        "spacing_wavelengths": d,
        "array_length_wavelengths": (n as f64 - 1.0) * d,
        "phase_deg": finite_json(beta.to_degrees()),
        "main_beam_visible": main_visible,
        "beam_angle_deg": finite_json(theta_main),
        "beam_from_broadside_deg": finite_json(90.0 - theta_main),
        "hpbw_deg": opt(hpbw),
        "half_power_low_deg": opt(hp_high.map(theta_deg)),
        "half_power_high_deg": opt(hp_low.map(theta_deg)),
        "fnbw_deg": opt(fnbw),
        "first_null_low_deg": opt(null_high.map(theta_deg)),
        "first_null_high_deg": opt(null_low.map(theta_deg)),
        "null_count": null_deg.len(),
        "nulls_deg": list(&null_deg),
        "sidelobe_count": side.len(),
        "first_sidelobe_db": opt(first_side.map(|x| db(x.1 / p_peak))),
        "first_sidelobe_angle_deg": opt(first_side.map(|x| theta_deg(x.0))),
        "max_sidelobe_db": opt(max_side.map(|x| db(x.1 / p_peak))),
        "max_sidelobe_angle_deg": opt(max_side.map(|x| theta_deg(x.0))),
        "directivity": finite_json(directivity),
        "directivity_db": finite_json(db(directivity)),
        "directivity_check_rel_diff": finite_json(d_check),
        "taper_efficiency": finite_json(sum * sum / (n as f64 * sum_sq)),
        "centre_over_edge": if edge > 0.0 { finite_json(1.0 / edge) } else { Value::Null },
        "weights": list(&w),
        "grating_lobe_free": grating_free,
        "single_main_beam": main_visible && grating_free,
        "grating_lobe_count": grating_deg.len(),
        "grating_lobe_angles_deg": list(&grating_deg),
        "max_spacing_no_grating_wavelengths": opt(d_limit),
        "warnings": warnings,
    }))
}
