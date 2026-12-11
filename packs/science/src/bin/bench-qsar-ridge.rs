#![forbid(unsafe_code)]
//! Ridge regression for small QSAR/ADMET data sets.
//!
//! Model: y = b0 + sum_j w_j z_j, with z_j the descriptor standardised by the training mean and
//! population standard deviation, b0 unpenalised and the penalty alpha * |w|^2 on the standardised
//! coefficients. Because the standardised columns have mean 0, b0 = mean(y) and
//! w = (Z^T Z + alpha I)^-1 Z^T (y - mean(y)).
//!
//! Leave-one-out is done by n refits, each standardising with its own n - 1 rows, so the held-out
//! row never shapes the scaling it is predicted with. (The hat-matrix shortcut e_i / (1 - h_ii) is
//! exact only when the scaling is fixed; it was used up to version 0.1.2.)
//!
//! Applicability domain: the ordinary least-squares leverage h = 1/n + z (Z^T Z)^-1 z^T of the
//! descriptors, against the warning leverage h* = 3 p'/n, p' = descriptors + 1.

use bench_protocol::{Request, done, fail};
use bench_science::linalg::solve_linear;
use serde_json::{Value, json};

/// Above this condition number of the matrix solved for the coefficients, about 10 of the 16
/// digits of a double are gone and the coefficients are not trusted.
const MAX_COND: f64 = 1e10;

fn parse_matrix(v: &Value, name: &str) -> Result<Vec<Vec<f64>>, String> {
    let rows = v.as_array().ok_or_else(|| format!("'{name}' must be a 2D array"))?;
    let mut out = Vec::with_capacity(rows.len());
    for (i, r) in rows.iter().enumerate() {
        let cols = r.as_array().ok_or_else(|| format!("'{name}[{i}]' must be an array"))?;
        let mut row = Vec::with_capacity(cols.len());
        for c in cols {
            row.push(c.as_f64().ok_or_else(|| format!("non-number in '{name}[{i}]'"))?);
        }
        out.push(row);
    }
    Ok(out)
}

/// Eigenvalues of a symmetric matrix (cyclic Jacobi).
fn sym_eigenvalues(mut a: Vec<Vec<f64>>) -> Result<Vec<f64>, String> {
    let n = a.len();
    let scale = a.iter().flatten().map(|x| x * x).sum::<f64>().sqrt();
    let tol = 1e-15 * scale.max(f64::MIN_POSITIVE);
    for _sweep in 0..100 {
        let off = (0..n).flat_map(|i| (0..n).filter(move |&j| j != i).map(move |j| (i, j))).map(|(i, j)| a[i][j] * a[i][j]).sum::<f64>().sqrt();
        if off <= tol {
            return Ok((0..n).map(|i| a[i][i]).collect());
        }
        for p in 0..n {
            for q in (p + 1)..n {
                if a[p][q].abs() <= tol * 1e-3 {
                    continue;
                }
                let tau = (a[q][q] - a[p][p]) / (2.0 * a[p][q]);
                let t = if tau >= 0.0 { 1.0 / (tau + (1.0 + tau * tau).sqrt()) } else { -1.0 / (-tau + (1.0 + tau * tau).sqrt()) };
                let c = 1.0 / (1.0 + t * t).sqrt();
                let s = t * c;
                for k in 0..n {
                    let (akp, akq) = (a[k][p], a[k][q]);
                    a[k][p] = c * akp - s * akq;
                    a[k][q] = s * akp + c * akq;
                }
                for k in 0..n {
                    let (apk, aqk) = (a[p][k], a[q][k]);
                    a[p][k] = c * apk - s * aqk;
                    a[q][k] = s * apk + c * aqk;
                }
            }
        }
    }
    Err("eigenvalue iteration did not converge".into())
}

fn condition(m: &[Vec<f64>]) -> Result<f64, String> {
    let ev = sym_eigenvalues(m.to_vec())?;
    let hi = ev.iter().copied().fold(f64::MIN, f64::max);
    let lo = ev.iter().copied().fold(f64::MAX, f64::min);
    Ok(if lo > 0.0 { hi / lo } else { f64::INFINITY })
}

struct Fit {
    mu: Vec<f64>,
    sd: Vec<f64>, // 0 marks a constant column (its standardised value is 0)
    b0: f64,
    w: Vec<f64>,
    cond: f64,
    gram: Vec<Vec<f64>>, // Z^T Z of the standardised training columns
}

impl Fit {
    fn z(&self, x: &[f64]) -> Vec<f64> {
        x.iter().zip(&self.mu).zip(&self.sd).map(|((&v, &m), &s)| if s > 0.0 { (v - m) / s } else { 0.0 }).collect()
    }
    fn predict(&self, x: &[f64]) -> f64 {
        self.b0 + self.z(x).iter().zip(&self.w).map(|(a, b)| a * b).sum::<f64>()
    }
}

fn fit(x: &[&Vec<f64>], y: &[f64], alpha: f64) -> Result<Fit, String> {
    let n = x.len();
    let p = x[0].len();
    let mut mu = vec![0.0; p];
    for r in x {
        for j in 0..p {
            mu[j] += r[j];
        }
    }
    for m in mu.iter_mut() {
        *m /= n as f64;
    }
    let mut sd = vec![0.0; p];
    for r in x {
        for j in 0..p {
            sd[j] += (r[j] - mu[j]) * (r[j] - mu[j]);
        }
    }
    for j in 0..p {
        sd[j] = (sd[j] / n as f64).sqrt();
        // A column constant to rounding carries no information: it is held at 0.
        if sd[j] <= 1e-12 * mu[j].abs().max(1e-300) {
            sd[j] = 0.0;
        }
    }
    let b0 = y.iter().sum::<f64>() / n as f64;
    let mut f = Fit { mu, sd, b0, w: vec![], cond: 0.0, gram: vec![] };
    let z: Vec<Vec<f64>> = x.iter().map(|r| f.z(r)).collect();
    let mut gram = vec![vec![0.0; p]; p];
    let mut zty = vec![0.0; p];
    for i in 0..n {
        for a in 0..p {
            zty[a] += z[i][a] * (y[i] - b0);
            for b in 0..p {
                gram[a][b] += z[i][a] * z[i][b];
            }
        }
    }
    let mut pen = gram.clone();
    for j in 0..p {
        pen[j][j] += alpha;
    }
    f.cond = condition(&pen)?;
    if f.cond > MAX_COND {
        return Err(format!("the ridge system has condition number {:.3e} (above {MAX_COND:.0e}): descriptors are nearly collinear for this alpha", f.cond));
    }
    f.w = solve_linear(pen, zty)?;
    f.gram = gram;
    Ok(f)
}

fn main() {
    let req = Request::read();
    let x_raw = parse_matrix(req.inputs.get("train_x").unwrap_or_else(|| fail("missing required 'train_x'", None)), "train_x")
        .unwrap_or_else(|e| fail(&e, None));
    let y: Vec<f64> = req
        .inputs
        .get("train_y")
        .and_then(Value::as_array)
        .unwrap_or_else(|| fail("missing required 'train_y'", None))
        .iter()
        .map(|v| v.as_f64().unwrap_or_else(|| fail("non-number in train_y", None)))
        .collect();
    let alpha = req.f64("alpha").unwrap_or(1.0);
    if !(alpha > 0.0 && alpha.is_finite()) {
        fail(&format!("'alpha' must be a number above 0, got {alpha}"), Some("the ridge penalty must be positive; use a small value such as 1e-6 for a nearly unpenalised fit"));
    }
    let n = x_raw.len();
    if n < 3 || y.len() != n {
        fail("train_x and train_y must have matching length >= 3", None);
    }
    let p = x_raw[0].len();
    if p == 0 || x_raw.iter().any(|r| r.len() != p) {
        fail("all rows of train_x must have identical non-zero feature count", None);
    }
    let y_mean = y.iter().sum::<f64>() / n as f64;
    let ss_tot: f64 = y.iter().map(|&v| (v - y_mean) * (v - y_mean)).sum();
    if !(ss_tot > 0.0) {
        fail("train_y is constant: R² and Q² are undefined", Some("give training targets that vary"));
    }
    let hint = Some("raise alpha, or drop one of each pair of strongly correlated descriptors");
    let rows: Vec<&Vec<f64>> = x_raw.iter().collect();
    let model = fit(&rows, &y, alpha).unwrap_or_else(|e| fail(&e, hint));
    let mut warnings: Vec<String> = Vec::new();
    let constant: Vec<usize> = (0..p).filter(|&j| model.sd[j] == 0.0).collect();
    if !constant.is_empty() {
        warnings.push(format!("descriptor column(s) {constant:?} are constant in the training set; they carry no information and get weight 0"));
    }

    let ss_res: f64 = (0..n).map(|i| (y[i] - model.predict(&x_raw[i])).powi(2)).sum();
    let mut press = 0.0;
    for i in 0..n {
        let keep: Vec<&Vec<f64>> = (0..n).filter(|&k| k != i).map(|k| &x_raw[k]).collect();
        let yk: Vec<f64> = (0..n).filter(|&k| k != i).map(|k| y[k]).collect();
        let fold = fit(&keep, &yk, alpha).unwrap_or_else(|e| fail(&format!("leave-one-out fold without row {i}: {e}"), hint));
        let e = y[i] - fold.predict(&x_raw[i]);
        press += e * e;
    }
    let r2 = 1.0 - ss_res / ss_tot;
    let q2_loo = 1.0 - press / ss_tot;

    // Applicability domain: OLS leverage over the non-constant descriptors.
    let active: Vec<usize> = (0..p).filter(|&j| model.sd[j] > 0.0).collect();
    let p_prime = active.len() + 1;
    let h_star = 3.0 * p_prime as f64 / n as f64;
    let gram_a: Vec<Vec<f64>> = active.iter().map(|&a| active.iter().map(|&b| model.gram[a][b]).collect()).collect();
    let lev_ok = if active.is_empty() {
        true
    } else if p_prime >= n {
        warnings.push(format!("no leverage: {} descriptors need more than {} training rows for the least-squares leverage", active.len(), n));
        false
    } else {
        match condition(&gram_a) {
            Ok(c) if c <= MAX_COND => true,
            _ => {
                warnings.push("no leverage: the descriptors are collinear, so the least-squares leverage is undefined".into());
                false
            }
        }
    };
    if lev_ok && h_star >= 1.0 {
        warnings.push(format!("leverage threshold h* = {h_star:.3} is not below 1: with so few rows the check cannot flag any training-like point"));
    }

    let mut preds = Vec::new();
    if let Some(px_val) = req.inputs.get("predict_x") {
        let px = parse_matrix(px_val, "predict_x").unwrap_or_else(|e| fail(&e, None));
        for (idx, r) in px.iter().enumerate() {
            if r.len() != p {
                fail(&format!("predict_x[{idx}] has {} features, expected {p}", r.len()), None);
            }
            let yhat = model.predict(r);
            // A descriptor that never varied in training says nothing about a candidate that
            // differs in it: the model cannot judge that candidate, whatever its leverage.
            let moved: Vec<usize> = constant.iter().copied().filter(|&j| (r[j] - model.mu[j]).abs() > 1e-12 * model.mu[j].abs().max(1.0)).collect();
            if !moved.is_empty() {
                warnings.push(format!("predict_x[{idx}] differs in descriptor(s) {moved:?}, which were constant in training: it is outside the domain"));
            }
            let (lev, dom) = if !moved.is_empty() {
                (Value::Null, json!(false))
            } else if lev_ok {
                let z = model.z(r);
                let za: Vec<f64> = active.iter().map(|&j| z[j]).collect();
                let h = 1.0 / n as f64
                    + if za.is_empty() {
                        0.0
                    } else {
                        let sol = solve_linear(gram_a.clone(), za.clone()).unwrap_or_else(|e| fail(&e, None));
                        za.iter().zip(&sol).map(|(a, b)| a * b).sum::<f64>()
                    };
                (json!(h), json!(h <= h_star))
            } else {
                (Value::Null, Value::Null)
            };
            preds.push(json!({"index": idx, "predicted_y": yhat, "leverage": lev, "in_domain": dom}));
        }
    }
    let first_pred = preds.first().and_then(|p| p["predicted_y"].as_f64());

    done(json!({
        "n_train": n,
        "n_features": p,
        "alpha": alpha,
        "r2_train": r2,
        "q2_loo": q2_loo,
        "rmse_train": (ss_res / n as f64).sqrt(),
        "rmse_loo": (press / n as f64).sqrt(),
        "condition_number": model.cond,
        "intercept": model.b0,
        "coefficients_standardised": model.w,
        "leverage_threshold": h_star,
        "first_prediction": first_pred,
        "predictions": preds,
        "warnings": warnings,
    }));
}
