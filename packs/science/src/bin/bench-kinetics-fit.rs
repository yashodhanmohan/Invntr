#![forbid(unsafe_code)]

use bench_protocol::{Request, done, fail};
use serde_json::{Value, json};
use std::f64::consts::LN_10;

/// Most Levenberg-Marquardt iterations (accepted or rejected steps).
const MAX_ITERATIONS: usize = 1000;
/// The fit has converged when every column of the Jacobian is orthogonal to the residuals to this
/// relative level: |J_k . r| <= GRAD_TOL |J_k| |r| (the first-order condition of least squares,
/// independent of how the parameters are scaled).
const GRAD_TOL: f64 = 1e-9;
/// When no step lowers the sum of squares any more, the looser test the floating-point sum of
/// squares can still resolve: 64 sqrt(eps), about 1e-6 (see `lm_fit`).
const STALL_TOL: f64 = 9.5e-7;

/// A model: its value and its exact gradient in the parameters at one x, or None where it has
/// no value (a parameter outside its domain).
type Model = fn(&[f64], f64) -> Option<(f64, Vec<f64>)>;

/// Michaelis-Menten v = Vmax s / (Km + s); parameters [Vmax, Km], Km > 0.
fn michaelis_menten(p: &[f64], s: f64) -> Option<(f64, Vec<f64>)> {
    let (vmax, km) = (p[0], p[1]);
    if !(km > 0.0) {
        return None;
    }
    let d = km + s;
    Some((vmax * s / d, vec![s / d, -vmax * s / (d * d)]))
}

/// Four-parameter logistic y = bottom + (top - bottom) / (1 + (x / IC50)^h); parameters
/// [top, bottom, log10 IC50, h]. Written with w = 1 / (1 + u), u = 10^(h (log10 x - log10 IC50)),
/// so that a very large or very small u gives exact limits, not infinity over infinity.
fn four_pl(p: &[f64], x: f64) -> Option<(f64, Vec<f64>)> {
    let (top, bottom, l, h) = (p[0], p[1], p[2], p[3]);
    let (w, lx) = if x == 0.0 {
        // At zero concentration u is 0 for h > 0 (the curve starts at `top`), infinite for h < 0.
        (if h > 0.0 { 1.0 } else if h < 0.0 { 0.0 } else { 0.5 }, 0.0)
    } else {
        let lx = x.log10();
        let e = h * (lx - l);
        let w = if e > 0.0 {
            let v = 10_f64.powf(-e);
            v / (1.0 + v)
        } else {
            1.0 / (1.0 + 10_f64.powf(e))
        };
        (w, lx)
    };
    let span = top - bottom;
    let ww = w * (1.0 - w); // u / (1 + u)^2
    let (d_l, d_h) = if x == 0.0 { (0.0, 0.0) } else { (span * h * LN_10 * ww, -span * LN_10 * (lx - l) * ww) };
    let y = bottom + span * w;
    y.is_finite().then(|| (y, vec![w, 1.0 - w, d_l, d_h]))
}

struct Fit {
    p: Vec<f64>,
    sse: f64,
    iterations: usize,
}

/// Solves the small system a z = b by Gaussian elimination with partial pivoting.
fn solve(mut a: Vec<Vec<f64>>, mut b: Vec<f64>) -> Option<Vec<f64>> {
    let n = b.len();
    for c in 0..n {
        let piv = (c..n).max_by(|&i, &j| a[i][c].abs().total_cmp(&a[j][c].abs()))?;
        if !(a[piv][c].abs() > 1e-15) {
            return None;
        }
        a.swap(c, piv);
        b.swap(c, piv);
        for r in (c + 1)..n {
            let f = a[r][c] / a[c][c];
            for k in c..n {
                a[r][k] -= f * a[c][k];
            }
            b[r] -= f * b[c];
        }
    }
    let mut z = vec![0.0; n];
    for c in (0..n).rev() {
        let s: f64 = ((c + 1)..n).map(|k| a[c][k] * z[k]).sum();
        z[c] = (b[c] - s) / a[c][c];
    }
    Some(z)
}

/// Levenberg-Marquardt with exact derivatives and Marquardt's scaling (the damping is lambda
/// times the diagonal of J^T J). Returns the fit when it meets the first-order condition (or the
/// residuals are zero to rounding), and the reason when it does not.
fn lm_fit(x: &[f64], y: &[f64], mut p: Vec<f64>, model: Model, ss_tot: f64) -> Result<Fit, String> {
    let m = p.len();
    let eval = |p: &[f64]| -> Option<(Vec<f64>, Vec<Vec<f64>>)> {
        let mut r = Vec::with_capacity(x.len());
        let mut j = Vec::with_capacity(x.len());
        for (&xi, &yi) in x.iter().zip(y) {
            let (f, g) = model(p, xi)?;
            r.push(yi - f);
            j.push(g);
        }
        r.iter().all(|v| v.is_finite()).then_some((r, j))
    };
    let sse_of = |r: &[f64]| r.iter().map(|v| v * v).sum::<f64>();
    let (mut r, mut j) = eval(&p).ok_or("the starting curve has no value at the data (check x and y)")?;
    let mut sse = sse_of(&r);
    let mut lambda = 1e-3_f64;
    for it in 0..MAX_ITERATIONS {
        let rn = sse.sqrt();
        let mut g = vec![0.0; m];
        let mut jtj = vec![vec![0.0; m]; m];
        for i in 0..x.len() {
            for a in 0..m {
                g[a] += j[i][a] * r[i];
                for b in 0..m {
                    jtj[a][b] += j[i][a] * j[i][b];
                }
            }
        }
        let col: Vec<f64> = (0..m).map(|a| jtj[a][a].sqrt()).collect();
        // The rounding floor of J_k . r: each residual y - f carries an error of a few ulps of y,
        // so J_k . r cannot be known better than about 64 eps sum |J_ik| |y_i|. Data that a curve
        // fits to 1e-9 (a rounded exact curve) stop there.
        let floor: Vec<f64> = (0..m).map(|a| 64.0 * f64::EPSILON * (0..x.len()).map(|i| j[i][a].abs() * y[i].abs()).sum::<f64>()).collect();
        // Converged: the residuals are zero to rounding, or orthogonal to every Jacobian column.
        if sse <= 1e-28 * ss_tot || (0..m).all(|a| g[a].abs() <= (GRAD_TOL * col[a] * rn).max(floor[a])) {
            return Ok(Fit { p, sse, iterations: it });
        }
        if col.iter().any(|&c| !(c > 0.0)) {
            return Err("a parameter has no effect on the curve at these points, so it cannot be fitted".into());
        }
        // Scaled damped normal equations: (C + lambda I) z = D^-1 g, step = D^-1 z.
        let mut a = vec![vec![0.0; m]; m];
        for u in 0..m {
            for v in 0..m {
                a[u][v] = jtj[u][v] / (col[u] * col[v]);
            }
            a[u][u] += lambda;
        }
        let rhs: Vec<f64> = (0..m).map(|u| g[u] / col[u]).collect();
        let accepted = match solve(a, rhs) {
            Some(z) => {
                let cand: Vec<f64> = (0..m).map(|u| p[u] + z[u] / col[u]).collect();
                match eval(&cand) {
                    Some((cr, cj)) if sse_of(&cr) < sse => {
                        p = cand;
                        sse = sse_of(&cr);
                        r = cr;
                        j = cj;
                        true
                    }
                    _ => false,
                }
            }
            None => false,
        };
        if accepted {
            lambda = (lambda * 0.3).max(1e-15);
        } else {
            lambda *= 10.0;
            if lambda > 1e15 {
                // No step lowers the sum of squares: the fit sits at the floating-point minimum.
                // The sum of squares resolves a move e only down to |J e|^2 ~ eps |r|^2, so there
                // |J_k . r| <= |J_k| |J e| ~ sqrt(eps) |J_k| |r|. Accept within STALL_TOL of that.
                if (0..m).all(|a| g[a].abs() <= (STALL_TOL * col[a] * rn).max(floor[a])) {
                    return Ok(Fit { p, sse, iterations: it });
                }
                return Err(format!(
                    "the fit stopped after {it} iterations without meeting its convergence test: no step lowers the sum of squares any more, but the residuals are not yet orthogonal to the curve. The data may not follow this model: flat, falling where the curve rises, or best fitted at the edge of the parameters (such as Km near 0)"
                ));
            }
        }
    }
    Err(format!(
        "the fit did not converge in {MAX_ITERATIONS} iterations (parameters still moving, last {p:?}). Usually the best curve runs off to a limit: a slope growing without bound (a step: too few points between the plateaus), or a midpoint or plateau outside the data"
    ))
}

fn parse_vec(v: Option<&Value>, name: &str) -> Vec<f64> {
    v.and_then(Value::as_array)
        .unwrap_or_else(|| fail(&format!("missing array '{name}'"), None))
        .iter()
        .map(|x| x.as_f64().filter(|v| v.is_finite()).unwrap_or_else(|| fail(&format!("'{name}' holds {x}, not a number"), None)))
        .collect()
}

fn main() {
    let req = Request::read();
    let model = req.str("model").unwrap_or("michaelis_menten");
    let n_params = match model {
        "michaelis_menten" => 2,
        "hill_ic50" => 4,
        other => fail(&format!("unknown model '{other}'"), Some("use 'michaelis_menten' or 'hill_ic50'")),
    };
    let x = parse_vec(req.inputs.get("x"), "x");
    let y = parse_vec(req.inputs.get("y"), "y");
    if x.len() != y.len() {
        fail(&format!("x has {} values and y has {}", x.len(), y.len()), None);
    }
    // At least one point more than parameters: with as many points as parameters a curve passes
    // through every point and R^2 = 1 says nothing (0.1.2 fitted 4 parameters to 3 points).
    if x.len() <= n_params {
        fail(
            &format!("{model} fits {n_params} parameters and needs at least {} points, got {}", n_params + 1, x.len()),
            None,
        );
    }
    if let Some(v) = x.iter().find(|&&v| v < 0.0) {
        fail(&format!("x holds {v}: concentrations are 0 or more"), None);
    }
    let n = x.len() as f64;
    let y_mean = y.iter().sum::<f64>() / n;
    let ss_tot: f64 = y.iter().map(|&yi| (yi - y_mean).powi(2)).sum();
    if !(ss_tot > 0.0) {
        fail("every y is the same: there is no curve to fit and R^2 has no value", None);
    }
    let x_pos_max = x.iter().copied().fold(0.0_f64, f64::max);
    let x_pos_min = x.iter().copied().filter(|&v| v > 0.0).fold(f64::INFINITY, f64::min);
    if x_pos_max <= 0.0 {
        fail("every x is 0: there is no curve to fit", None);
    }
    let mut warnings: Vec<String> = Vec::new();
    let cp = match (req.f64("substrate_conc"), req.f64("km_substrate")) {
        (None, None) => None,
        (Some(s), Some(km)) if model == "hill_ic50" && s.is_finite() && s >= 0.0 && km.is_finite() && km > 0.0 => Some((s, km)),
        (Some(_), Some(_)) if model == "hill_ic50" => fail("substrate_conc must be 0 or more and km_substrate above 0", None),
        (Some(_), Some(_)) => fail("substrate_conc and km_substrate (for Ki) apply only to model hill_ic50", None),
        _ => fail(
            "give both substrate_conc and km_substrate, or neither",
            Some("Ki = IC50 / (1 + [S]/Km) needs both; 0.1.2 silently gave no Ki"),
        ),
    };

    // Points in order of x, for the starting values.
    let mut order: Vec<usize> = (0..x.len()).collect();
    order.sort_by(|&a, &b| x[a].total_cmp(&x[b]));
    let x_med = x[order[order.len() / 2]].max(x_pos_min);

    match model {
        "michaelis_menten" => {
            let y_max = y.iter().copied().fold(f64::NEG_INFINITY, f64::max);
            let p0 = vec![if y_max != 0.0 { y_max } else { 1.0 }, x_med];
            let fit = lm_fit(&x, &y, p0, michaelis_menten, ss_tot).unwrap_or_else(|e| fail(&e, None));
            let (vmax, km) = (fit.p[0], fit.p[1]);
            if km > x_pos_max {
                warnings.push(format!(
                    "Km ({km:.4}) is above the largest concentration ({x_pos_max}): the data do not reach the plateau, so Vmax and Km are extrapolated and strongly correlated"
                ));
            } else if km < x_pos_min {
                warnings.push(format!("Km ({km:.4}) is below the smallest concentration above 0 ({x_pos_min}): the data do not show the curve's rise"));
            }
            done(json!({
                "model": "michaelis_menten",
                "vmax": vmax,
                "km": km,
                "converged": true,
                "iterations": fit.iterations,
                "r2": 1.0 - fit.sse / ss_tot,
                "rmse": (fit.sse / n).sqrt(),
                "point_count": x.len(),
                "warnings": warnings,
            }));
        }
        _ => {
            // Start from the response at the lowest and at the highest concentration.
            let (y_lo, y_hi) = (y[order[0]], y[order[order.len() - 1]]);
            let (top0, bottom0) = if y_lo != y_hi {
                (y_lo, y_hi)
            } else {
                (y.iter().copied().fold(f64::NEG_INFINITY, f64::max), y.iter().copied().fold(f64::INFINITY, f64::min))
            };
            let p0 = vec![top0, bottom0, x_med.log10(), 1.0];
            let fit = lm_fit(&x, &y, p0, four_pl, ss_tot).unwrap_or_else(|e| fail(&e, None));
            let (mut top, mut bottom, l, mut h) = (fit.p[0], fit.p[1], fit.p[2], fit.p[3]);
            // The same curve with a negative slope is the curve with top and bottom swapped and a
            // positive slope; report it that way, so `top` is always the response at x -> 0.
            if h < 0.0 {
                std::mem::swap(&mut top, &mut bottom);
                h = -h;
            }
            let ic50 = 10_f64.powf(l);
            if !(ic50.is_finite() && ic50 > 0.0) || h == 0.0 {
                fail("the fitted curve is flat or its midpoint is out of range: no IC50 can be given", None);
            }
            if ic50 < x_pos_min || ic50 > x_pos_max {
                warnings.push(format!(
                    "IC50 ({ic50:.4}) is outside the concentrations measured ({x_pos_min} to {x_pos_max}): it is an extrapolation"
                ));
            }
            done(json!({
                "model": "hill_ic50",
                "top": top,
                "bottom": bottom,
                "ic50": ic50,
                "hill_slope": h,
                "ki": cp.map(|(s, km)| ic50 / (1.0 + s / km)),
                "converged": true,
                "iterations": fit.iterations,
                "r2": 1.0 - fit.sse / ss_tot,
                "rmse": (fit.sse / n).sqrt(),
                "point_count": x.len(),
                "warnings": warnings,
            }));
        }
    }
}
