#![forbid(unsafe_code)]
#![recursion_limit = "256"]
//! bench-calibration-curve: instrument calibration by weighted or unweighted least squares.
//!
//! Model: y = a + b x (linear) or y = a + b x + c x^2 (quadratic), fitted to the standards with
//! weights w_i scaled so that their mean is 1 (the convention of the analytical-chemistry
//! textbooks: the sum of the weights equals n). All of it is closed-form linear algebra:
//!
//! * coefficients from the normal equations in the centred, scaled abscissa z = (x - xbar_w)/h;
//! * residual standard deviation s = sqrt(sum w r^2 / (n - p));
//! * standard errors from s^2 (X'WX)^-1;
//! * detection and quantitation limits k s / |b| (k = 3.3 and 10 by default; ICH Q2 form);
//! * inverse prediction x0 = (y0 - a)/b with
//!   s_x0 = (s/|b|) sqrt(1/(m w0) + 1/n + (y0 - ybar_w)^2 / (b^2 Sxx_w));
//!   for the quadratic model the root inside the calibrated range and the first-order (delta
//!   method) standard deviation sqrt(s^2/(m w0) + var(fit at x0)) / |dy/dx|;
//! * lack of fit: F = (SS_lof/df_lof)/(SS_pe/df_pe) from replicate standards.
//!
//! Student's t and Fisher's F come from the regularised incomplete beta function (continued
//! fraction), with ln Gamma of half-integers built by the recurrence Gamma(z+1) = z Gamma(z).
//! No table is stored anywhere in this file.

use bench_protocol::{Request, done, fail, out};
use bench_science::finite_json;
use bench_science::linalg::invert_matrix;
use serde_json::{Value, json};
use std::f64::consts::PI;
use std::fmt::Write as _;

const MAX_POINTS: usize = 20_000;
const TABLE_ROWS: usize = 500;

/// ln Gamma(k/2) for a positive integer k, from Gamma(1/2) = sqrt(pi), Gamma(1) = 1 and
/// Gamma(z+1) = z Gamma(z).
fn ln_gamma_half(k: u64) -> f64 {
    let (mut z, mut acc) = if k % 2 == 0 { (1.0_f64, 0.0_f64) } else { (0.5_f64, 0.5 * PI.ln()) };
    let target = k as f64 / 2.0;
    while z < target - 0.25 {
        acc += z.ln();
        z += 1.0;
    }
    acc
}

/// The continued fraction of the incomplete beta function (modified Lentz).
fn beta_cf(a: f64, b: f64, x: f64) -> f64 {
    let tiny = 1e-300;
    let fix = |v: f64| if v.abs() < tiny { tiny } else { v };
    let (qab, qap, qam) = (a + b, a + 1.0, a - 1.0);
    let mut c = 1.0;
    let mut d = 1.0 / fix(1.0 - qab * x / qap);
    let mut h = d;
    for i in 1..=20_000 {
        let m = i as f64;
        let m2 = 2.0 * m;
        let aa = m * (b - m) * x / ((qam + m2) * (a + m2));
        d = 1.0 / fix(1.0 + aa * d);
        c = fix(1.0 + aa / c);
        h *= d * c;
        let aa = -(a + m) * (qab + m) * x / ((a + m2) * (qap + m2));
        d = 1.0 / fix(1.0 + aa * d);
        c = fix(1.0 + aa / c);
        let del = d * c;
        h *= del;
        if (del - 1.0).abs() < 1e-16 {
            break;
        }
    }
    h
}

/// Regularised incomplete beta I_x(ka/2, kb/2); `xc` is 1 - x, passed so neither end loses digits.
fn inc_beta(ka: u64, kb: u64, x: f64, xc: f64) -> f64 {
    if x <= 0.0 {
        return 0.0;
    }
    if xc <= 0.0 {
        return 1.0;
    }
    let (a, b) = (ka as f64 / 2.0, kb as f64 / 2.0);
    let front = (ln_gamma_half(ka + kb) - ln_gamma_half(ka) - ln_gamma_half(kb) + a * x.ln() + b * xc.ln()).exp();
    if x < (a + 1.0) / (a + b + 2.0) { front * beta_cf(a, b, x) / a } else { 1.0 - front * beta_cf(b, a, xc) / b }
}

/// P(|T| > t) for Student's t with nu degrees of freedom.
fn t_two_tail(t: f64, nu: u64) -> f64 {
    let v = nu as f64;
    let t2 = t * t;
    inc_beta(nu, 1, v / (v + t2), t2 / (v + t2))
}

/// The t with P(|T| <= t) = conf, by bisection on the exact distribution.
fn t_two_sided(conf: f64, nu: u64) -> f64 {
    let alpha = 1.0 - conf;
    let mut hi = 1.0;
    while t_two_tail(hi, nu) > alpha && hi < 1e15 {
        hi *= 2.0;
    }
    let mut lo = 0.0;
    for _ in 0..200 {
        let mid = 0.5 * (lo + hi);
        if t_two_tail(mid, nu) > alpha { lo = mid } else { hi = mid }
    }
    0.5 * (lo + hi)
}

/// P(F > f) for Fisher's F with (d1, d2) degrees of freedom.
fn f_upper_tail(f: f64, d1: u64, d2: u64) -> f64 {
    if f <= 0.0 {
        return 1.0;
    }
    let (a, b) = (d1 as f64, d2 as f64);
    let den = b + a * f;
    inc_beta(d2, d1, b / den, a * f / den)
}

fn numbers(req: &Request, key: &str, required: bool) -> Vec<f64> {
    let Some(v) = req.inputs.get(key) else {
        if required {
            fail(&format!("input '{key}' is missing"), Some(&format!("give '{key}' as a list of numbers, e.g. {key}=[0,1,2,3,4]")));
        }
        return vec![];
    };
    let Some(a) = v.as_array() else {
        fail(&format!("input '{key}' must be a list of numbers, got {v}"), Some(&format!("write {key}=[...] (a single value is a list of one: [0.42])")));
    };
    a.iter()
        .enumerate()
        .map(|(i, e)| match e.as_f64() {
            Some(f) if f.is_finite() && f.abs() > 1.0e60 => fail(
                &format!("input '{key}' item {} is {f:e}; the limit is 1e60 in size (sums of squares and fourth powers must stay finite)", i + 1),
                Some("rescale: give concentrations and responses in a unit that keeps the numbers ordinary"),
            ),
            Some(f) if f.is_finite() => f,
            _ => fail(&format!("input '{key}' item {} is not a finite number: {e}", i + 1), Some("every item must be a plain number; leave a missing standard out of x, y and weights alike")),
        })
        .collect()
}

fn fnum(x: f64) -> String {
    if x.is_finite() { format!("{x}") } else { String::new() }
}

fn main() {
    let req = Request::read();
    let x = numbers(&req, "x", true);
    let y = numbers(&req, "y", true);
    let n = x.len();
    if n != y.len() {
        fail(&format!("x has {n} values and y has {}", y.len()), Some("x and y must pair up: one response per standard, replicates listed as repeated x values"));
    }
    if n > MAX_POINTS {
        fail(&format!("{n} points given; the limit is {MAX_POINTS}"), Some("average replicate readings or split the calibration"));
    }
    let model = req.str("model").unwrap_or("linear");
    let p = match model {
        "linear" => 2usize,
        "quadratic" => 3usize,
        other => fail(&format!("unknown model '{other}'"), Some("use model=\"linear\" or model=\"quadratic\"")),
    };
    if n < p + 1 {
        fail(
            &format!("a {model} calibration needs at least {} points to leave one degree of freedom; {n} given", p + 1),
            Some(if p == 2 { "add standards (or replicate readings)" } else { "add standards (or replicate readings), or use model=\"linear\"" }),
        );
    }
    let mut levels = x.clone();
    levels.sort_by(|a, b| a.total_cmp(b));
    levels.dedup();
    let k_levels = levels.len();
    if k_levels < p {
        fail(
            &format!("the standards sit at only {k_levels} distinct concentration(s); a {model} model needs at least {p}"),
            Some("give standards at more concentrations"),
        );
    }
    let (x_min, x_max) = (levels[0], levels[k_levels - 1]);

    let confidence = req.f64("confidence").unwrap_or(0.95);
    if !(0.5..=0.9999).contains(&confidence) {
        fail(&format!("confidence {confidence} is outside 0.5 .. 0.9999"), Some("write it as a fraction, e.g. confidence=0.95"));
    }
    let k_lod = req.f64("k_lod").unwrap_or(3.3);
    let k_loq = req.f64("k_loq").unwrap_or(10.0);
    if !(k_lod > 0.0 && k_loq > 0.0) {
        fail("k_lod and k_loq must be positive", Some("the usual factors are k_lod=3.3 and k_loq=10"));
    }

    // Weights, raw, then scaled to mean 1.
    let weighting = req.str("weighting").unwrap_or("none");
    let all_positive = |v: &[f64], what: &str| {
        if let Some(i) = v.iter().position(|&e| e <= 0.0) {
            fail(
                &format!("weighting \"{weighting}\" needs every {what} above zero; item {} is {}", i + 1, v[i]),
                Some("drop the blank from the weighted fit, or use weighting=\"none\" or weighting=\"custom\" with weights=[...]"),
            );
        }
    };
    let custom = numbers(&req, "weights", false);
    let raw: Vec<f64> = match weighting {
        "none" => vec![1.0; n],
        "1/x" => {
            all_positive(&x, "x");
            x.iter().map(|v| 1.0 / v).collect()
        }
        "1/x^2" => {
            all_positive(&x, "x");
            x.iter().map(|v| 1.0 / (v * v)).collect()
        }
        "1/y" => {
            all_positive(&y, "y");
            y.iter().map(|v| 1.0 / v).collect()
        }
        "1/y^2" => {
            all_positive(&y, "y");
            y.iter().map(|v| 1.0 / (v * v)).collect()
        }
        "custom" => {
            if custom.len() != n {
                fail(&format!("weighting \"custom\" needs one weight per point: {} weights for {n} points", custom.len()), Some("give weights=[...] with the same length as x (for instance 1/s_i^2 of each standard)"));
            }
            all_positive(&custom, "weight");
            custom.clone()
        }
        other => fail(&format!("unknown weighting '{other}'"), Some("use \"none\", \"1/x\", \"1/x^2\", \"1/y\", \"1/y^2\" or \"custom\"")),
    };
    if weighting != "custom" && !custom.is_empty() {
        fail("weights were given but weighting is not \"custom\"", Some("add weighting=\"custom\", or leave weights out"));
    }
    let raw_sum: f64 = raw.iter().sum();
    if !(raw_sum.is_finite() && raw_sum > 0.0) {
        fail("the weights do not sum to a finite positive number", Some("check x, y or weights for values near zero or far too large"));
    }
    let w_scale = n as f64 / raw_sum;
    let w: Vec<f64> = raw.iter().map(|r| r * w_scale).collect();
    let nf = n as f64;

    // Centre and scale the abscissa, then solve the normal equations.
    let xm = x.iter().zip(&w).map(|(a, b)| a * b).sum::<f64>() / nf;
    let ym = y.iter().zip(&w).map(|(a, b)| a * b).sum::<f64>() / nf;
    let h = x.iter().map(|v| (v - xm).abs()).fold(0.0_f64, f64::max);
    if !(h.is_finite() && h > 0.0) {
        fail("the x values do not span a usable range", Some("give standards at different, finite concentrations"));
    }
    let basis = |xv: f64| -> Vec<f64> {
        let z = (xv - xm) / h;
        if p == 2 { vec![1.0, z] } else { vec![1.0, z, z * z] }
    };
    let mut ata = vec![vec![0.0; p]; p];
    let mut aty = vec![0.0; p];
    for i in 0..n {
        let g = basis(x[i]);
        for r in 0..p {
            // The response is centred too: the fit of an exact line is then exact to rounding.
            aty[r] += w[i] * g[r] * (y[i] - ym);
            for c in 0..p {
                ata[r][c] += w[i] * g[r] * g[c];
            }
        }
    }
    let inv = invert_matrix(&ata).unwrap_or_else(|_| fail("the standards do not determine the model (the normal equations are singular)", Some("spread the standards over more distinct concentrations, or use model=\"linear\"")));
    let mut cz = vec![0.0; p];
    for r in 0..p {
        cz[r] = (0..p).map(|c| inv[r][c] * aty[c]).sum();
    }
    cz[0] += ym;
    let fit_at = |xv: f64| -> f64 { basis(xv).iter().zip(&cz).map(|(g, c)| g * c).sum() };
    // Unit-variance leverage g' (X'WX)^-1 g: var(fit at x) = s^2 times this.
    let leverage = |xv: f64| -> f64 {
        let g = basis(xv);
        let mut q = 0.0;
        for r in 0..p {
            for c in 0..p {
                q += g[r] * inv[r][c] * g[c];
            }
        }
        q.max(0.0)
    };

    let fitted: Vec<f64> = x.iter().map(|&v| fit_at(v)).collect();
    let resid: Vec<f64> = y.iter().zip(&fitted).map(|(a, b)| a - b).collect();
    let ss_res: f64 = resid.iter().zip(&w).map(|(r, wi)| wi * r * r).sum();
    let ss_tot: f64 = y.iter().zip(&w).map(|(v, wi)| wi * (v - ym) * (v - ym)).sum();
    let dof = n - p;
    let s2 = ss_res / dof as f64;
    let s = s2.sqrt();
    let max_abs_resid = resid.iter().fold(0.0_f64, |m, r| m.max(r.abs()));
    let (r2, adj_r2) = if ss_tot > 0.0 { (1.0 - ss_res / ss_tot, 1.0 - s2 / (ss_tot / (nf - 1.0))) } else { (f64::NAN, f64::NAN) };
    let sxx: f64 = x.iter().zip(&w).map(|(v, wi)| wi * (v - xm) * (v - xm)).sum();

    // Back to y = a + b x + c x^2, with the covariance carried through the same linear map.
    let t_map: Vec<Vec<f64>> = if p == 2 {
        vec![vec![1.0, -xm / h], vec![0.0, 1.0 / h]]
    } else {
        vec![vec![1.0, -xm / h, xm * xm / (h * h)], vec![0.0, 1.0 / h, -2.0 * xm / (h * h)], vec![0.0, 0.0, 1.0 / (h * h)]]
    };
    let mut coef = vec![0.0; p];
    let mut se = vec![0.0; p];
    for r in 0..p {
        coef[r] = (0..p).map(|c| t_map[r][c] * cz[c]).sum();
        let mut v = 0.0;
        for i in 0..p {
            for j in 0..p {
                v += t_map[r][i] * inv[i][j] * t_map[r][j];
            }
        }
        se[r] = s * v.max(0.0).sqrt();
    }
    let (a, b) = (coef[0], coef[1]);
    let c2 = if p == 3 { coef[2] } else { 0.0 };

    let t_crit = t_two_sided(confidence, dof as u64);
    let alpha = 1.0 - confidence;
    let mut warnings: Vec<String> = vec![];
    let mut notes: Vec<String> = vec![];

    let slope_t = if se[1] > 0.0 { b.abs() / se[1] } else { f64::NAN };
    let sum_wy2: f64 = y.iter().zip(&w).map(|(v, wi)| wi * v * v).sum();
    if b == 0.0 || !(ss_tot > 1e-24 * sum_wy2) {
        warnings.push("the response does not change with concentration (flat or zero slope): no calibration".into());
    } else if se[1] > 0.0 && slope_t < t_crit {
        warnings.push(format!("the slope is not distinguishable from zero at {:.4} confidence (|b|/s_b = {slope_t:.3}, t = {t_crit:.3}): no calibration", confidence));
    }
    if p == 3 && se[2] > 0.0 && c2.abs() / se[2] < t_crit {
        notes.push(format!("the quadratic term is not significant (|c|/s_c = {:.3}, t = {t_crit:.3}): a straight line may be enough", c2.abs() / se[2]));
    }

    // Detection and quantitation limits.
    let lod_basis = req.str("lod_basis").unwrap_or("residual");
    let i_low = (0..n).filter(|&i| x[i] == x_min).fold(None::<usize>, |best, i| match best {
        Some(j) if w[j] >= w[i] => Some(j),
        _ => Some(i),
    });
    let sigma = match lod_basis {
        // The standard deviation the fit implies for one reading at the lowest standard: s for an
        // unweighted fit, s / sqrt(w) for a weighted one.
        "residual" => s / i_low.map(|i| w[i]).unwrap_or(1.0).sqrt(),
        "intercept" => se[0],
        "blank" => match req.f64("blank_sd") {
            Some(v) if v >= 0.0 => v,
            _ => fail("lod_basis \"blank\" needs blank_sd, the standard deviation of replicate blank readings", Some("add blank_sd=<value in the unit of y>, or use lod_basis=\"residual\"")),
        },
        other => fail(&format!("unknown lod_basis '{other}'"), Some("use \"residual\", \"intercept\" or \"blank\"")),
    };
    let (lod, loq) = if b != 0.0 { (k_lod * sigma / b.abs(), k_loq * sigma / b.abs()) } else { (f64::NAN, f64::NAN) };
    if weighting != "none" && lod_basis == "residual" {
        notes.push("weighted fit: the limits use the standard deviation the fit implies at the lowest standard, s / sqrt(w)".into());
    }
    if p == 3 {
        notes.push("quadratic model: the limits use the slope at zero concentration (b)".into());
    }

    // The unknown.
    let y_unknown = numbers(&req, "y_unknown", false);
    let m = y_unknown.len();
    let mut x0 = f64::NAN;
    let mut s_x0 = f64::NAN;
    let mut y0 = f64::NAN;
    let mut w0 = f64::NAN;
    let mut g_factor = f64::NAN;
    if m > 0 {
        y0 = y_unknown.iter().sum::<f64>() / m as f64;
        if p == 2 {
            if b != 0.0 {
                x0 = (y0 - a) / b;
            } else {
                warnings.push("the slope is zero: the unknown cannot be read from this line".into());
            }
        } else {
            // Roots of c x^2 + b x + (a - y0) = 0, in the form that does not cancel.
            let cc = a - y0;
            let scale = (b * b).max((c2 * cc).abs());
            if c2 == 0.0 || (c2 * (x_max - x_min)).abs() < 1e-14 * b.abs() {
                if b != 0.0 {
                    x0 = -cc / b;
                }
            } else {
                let disc = b * b - 4.0 * c2 * cc;
                if disc >= -1e-14 * scale {
                    let q = -0.5 * (b + b.signum() * disc.max(0.0).sqrt());
                    let roots: Vec<f64> = [q / c2, if q != 0.0 { cc / q } else { f64::NAN }].into_iter().filter(|r| r.is_finite()).collect();
                    let mid = 0.5 * (x_min + x_max);
                    let inside: Vec<f64> = roots.iter().copied().filter(|r| *r >= x_min && *r <= x_max).collect();
                    if inside.len() == 2 && (inside[0] - inside[1]).abs() > 1e-9 * (x_max - x_min) {
                        warnings.push(format!("the quadratic curve turns over inside the calibrated range: two concentrations ({:.6} and {:.6}) give this response", inside[0].min(inside[1]), inside[0].max(inside[1])));
                    }
                    let pool = if inside.is_empty() { &roots } else { &inside };
                    x0 = pool.iter().copied().fold(f64::NAN, |best, r| if best.is_nan() || (r - mid).abs() < (best - mid).abs() { r } else { best });
                }
            }
            if !x0.is_finite() {
                warnings.push("the unknown's response is never reached by the fitted curve: no concentration can be read".into());
            }
        }
        if x0.is_finite() {
            let raw0 = match weighting {
                "none" => Some(1.0 / w_scale),
                "1/x" if x0 > 0.0 => Some(1.0 / x0),
                "1/x^2" if x0 > 0.0 => Some(1.0 / (x0 * x0)),
                "1/y" if y0 > 0.0 => Some(1.0 / y0),
                "1/y^2" if y0 > 0.0 => Some(1.0 / (y0 * y0)),
                "custom" => match req.f64("weight_unknown") {
                    Some(v) if v > 0.0 => Some(v),
                    Some(v) => fail(&format!("weight_unknown must be above zero, got {v}"), Some("give it on the same scale as weights=[...]")),
                    None => {
                        notes.push("weight_unknown not given: the unknown's reading is given the mean weight of the standards".into());
                        Some(1.0 / w_scale)
                    }
                },
                _ => None,
            };
            match raw0 {
                Some(r) => {
                    w0 = r * w_scale;
                    let dydx = b + 2.0 * c2 * x0;
                    if dydx != 0.0 {
                        s_x0 = if p == 2 {
                            // The textbook form, with weights of mean 1 (sum of weights = n).
                            (s / b.abs()) * (1.0 / (m as f64 * w0) + 1.0 / nf + (y0 - ym) * (y0 - ym) / (b * b * sxx)).sqrt()
                        } else {
                            (s2 / (m as f64 * w0) + s2 * leverage(x0)).sqrt() / dydx.abs()
                        };
                    }
                }
                None => warnings.push(format!("weighting \"{weighting}\" gives no weight at the unknown ({x0:.6}): its uncertainty is not computed")),
            }
            if x0 < x_min || x0 > x_max {
                warnings.push(format!("the unknown ({x0:.6}) lies outside the calibrated range {x_min} .. {x_max}: extrapolated"));
            }
            if loq.is_finite() && x0 < loq {
                if lod.is_finite() && x0 < lod {
                    warnings.push(format!("the unknown ({x0:.6}) is below the detection limit ({lod:.6})"));
                } else {
                    warnings.push(format!("the unknown ({x0:.6}) is below the quantitation limit ({loq:.6})"));
                }
            }
            if p == 2 && se[1] > 0.0 && b != 0.0 {
                g_factor = (t_crit * se[1] / b).powi(2);
                if g_factor > 0.05 {
                    warnings.push(format!("the symmetric interval of the unknown is approximate: g = (t s_b / b)^2 = {g_factor:.4} exceeds 0.05"));
                }
            }
        }
    }
    let (ci_lo, ci_hi) = if x0.is_finite() && s_x0.is_finite() { (x0 - t_crit * s_x0, x0 + t_crit * s_x0) } else { (f64::NAN, f64::NAN) };
    let rel_sd_pct = if x0.is_finite() && s_x0.is_finite() && x0 != 0.0 { 100.0 * s_x0 / x0.abs() } else { f64::NAN };

    // Lack of fit from replicate standards.
    let mut order: Vec<usize> = (0..n).collect();
    order.sort_by(|&i, &j| x[i].total_cmp(&x[j]));
    let mut ss_pe = 0.0;
    let mut start = 0;
    while start < n {
        let mut end = start + 1;
        while end < n && x[order[end]] == x[order[start]] {
            end += 1;
        }
        let grp = &order[start..end];
        let gw: f64 = grp.iter().map(|&i| w[i]).sum();
        let gm: f64 = grp.iter().map(|&i| w[i] * y[i]).sum::<f64>() / gw;
        ss_pe += grp.iter().map(|&i| w[i] * (y[i] - gm) * (y[i] - gm)).sum::<f64>();
        start = end;
    }
    let df_pe = n - k_levels;
    let df_lof = k_levels - p;
    let ss_lof = (ss_res - ss_pe).max(0.0);
    let (mut lof_f, mut lof_p) = (f64::NAN, f64::NAN);
    let mut lof_significant = Value::Null;
    let lof_note: String;
    if df_pe == 0 {
        lof_note = "no replicate standards: lack of fit cannot be tested".into();
    } else if df_lof == 0 {
        lof_note = format!("only {k_levels} distinct concentrations for a {model} model: no degrees of freedom left for lack of fit");
    } else if ss_pe <= 1e-28 * ss_tot.max(f64::MIN_POSITIVE) {
        lof_note = "the replicates agree exactly: no pure error to test against".into();
    } else {
        lof_f = (ss_lof / df_lof as f64) / (ss_pe / df_pe as f64);
        lof_p = f_upper_tail(lof_f, df_lof as u64, df_pe as u64);
        let sig = lof_p < alpha;
        lof_significant = json!(sig);
        lof_note = format!("F({df_lof}, {df_pe}) = {lof_f:.4}, p = {lof_p:.4}");
        if sig {
            warnings.push(format!("lack of fit: the {model} model does not describe the standards (F({df_lof}, {df_pe}) = {lof_f:.3}, p = {lof_p:.4} < {alpha:.4})"));
        }
    }

    // Files: the points, and the curve with its confidence and prediction bands.
    let mut pts = String::from("x,y,weight,fitted,residual,standardised_residual\n");
    for i in 0..n {
        let std = if s > 0.0 { resid[i] * w[i].sqrt() / s } else { f64::NAN };
        let _ = writeln!(pts, "{},{},{},{},{},{}", fnum(x[i]), fnum(y[i]), fnum(w[i]), fnum(fitted[i]), fnum(resid[i]), fnum(std));
    }
    let _ = std::fs::write(out("points.csv"), pts);
    let (mut lo, mut hi) = (x_min, x_max);
    if x0.is_finite() {
        lo = lo.min(x0);
        hi = hi.max(x0);
    }
    let mut curve = String::from("x,fit,mean_low,mean_high,single_low,single_high\n");
    let steps = 100;
    for i in 0..=steps {
        let xv = lo + (hi - lo) * i as f64 / steps as f64;
        let f = fit_at(xv);
        let lev = leverage(xv);
        let dm = t_crit * s * lev.sqrt();
        let ds = t_crit * s * (1.0 + lev).sqrt();
        let _ = writeln!(curve, "{},{},{},{},{},{}", fnum(xv), fnum(f), fnum(f - dm), fnum(f + dm), fnum(f - ds), fnum(f + ds));
    }
    let _ = std::fs::write(out("curve.csv"), curve);

    let points: Vec<Value> = (0..n.min(TABLE_ROWS))
        .map(|i| {
            json!({
                "name": format!("{}", i + 1),
                "x": finite_json(x[i]),
                "y": finite_json(y[i]),
                "weight": finite_json(w[i]),
                "fitted": finite_json(fitted[i]),
                "residual": finite_json(resid[i]),
            })
        })
        .collect();
    if n > TABLE_ROWS {
        notes.push(format!("the points table shows the first {TABLE_ROWS} of {n}; all are in points.csv"));
    }
    notes.push(format!("lack of fit: {lof_note}"));

    let equation = if p == 2 { format!("y = {a:.6} + {b:.6} x") } else { format!("y = {a:.6} + {b:.6} x + {c2:.6} x^2") };
    let all_ok = warnings.is_empty();
    done(json!({
        "model": model,
        "weighting": weighting,
        "equation": equation,
        "point_count": n,
        "level_count": k_levels,
        "degrees_of_freedom": dof,
        "x_min": finite_json(x_min),
        "x_max": finite_json(x_max),
        "x_mean": finite_json(xm),
        "y_mean": finite_json(ym),
        "sxx": finite_json(sxx),
        "intercept": finite_json(a),
        "slope": finite_json(b),
        "quadratic": if p == 3 { finite_json(c2) } else { Value::Null },
        "se_intercept": finite_json(se[0]),
        "se_slope": finite_json(se[1]),
        "se_quadratic": if p == 3 { finite_json(se[2]) } else { Value::Null },
        "t_critical": finite_json(t_crit),
        "slope_ci_low": finite_json(b - t_crit * se[1]),
        "slope_ci_high": finite_json(b + t_crit * se[1]),
        "intercept_ci_low": finite_json(a - t_crit * se[0]),
        "intercept_ci_high": finite_json(a + t_crit * se[0]),
        "ss_residual": finite_json(ss_res),
        "residual_sd": finite_json(s),
        "max_abs_residual": finite_json(max_abs_resid),
        "r2": finite_json(r2),
        "adjusted_r2": finite_json(adj_r2),
        "lod_sigma": finite_json(sigma),
        "lod": finite_json(lod),
        "loq": finite_json(loq),
        "unknown_replicates": m,
        "y_unknown_mean": finite_json(y0),
        "x_unknown": finite_json(x0),
        "s_x_unknown": finite_json(s_x0),
        "x_unknown_ci_low": finite_json(ci_lo),
        "x_unknown_ci_high": finite_json(ci_hi),
        "x_unknown_ci_half_width": finite_json(t_crit * s_x0),
        "x_unknown_rel_sd_pct": finite_json(rel_sd_pct),
        "weight_unknown_scaled": finite_json(w0),
        "g_factor": finite_json(g_factor),
        "ss_pure_error": if df_pe > 0 { finite_json(ss_pe) } else { Value::Null },
        "ss_lack_of_fit": if df_pe > 0 && df_lof > 0 { finite_json(ss_lof) } else { Value::Null },
        "df_pure_error": df_pe,
        "df_lack_of_fit": df_lof,
        "lack_of_fit_f": finite_json(lof_f),
        "lack_of_fit_p": finite_json(lof_p),
        "lack_of_fit_significant": lof_significant,
        "residuals": resid.iter().take(TABLE_ROWS).map(|r| finite_json(*r)).collect::<Vec<_>>(),
        "points": points,
        "all_ok": all_ok,
        "warnings": warnings,
        "notes": notes,
    }));
}
