#![forbid(unsafe_code)]

use bench_protocol::{Request, done, fail};
use bench_science::linalg::{invert_matrix, solve_linear};
use serde_json::{Value, json};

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

fn main() {
    let req = Request::read();
    let x_raw = parse_matrix(
        req.inputs.get("train_x").unwrap_or_else(|| fail("missing required 'train_x'", None)),
        "train_x",
    )
    .unwrap_or_else(|e| fail(&e, None));
    let y: Vec<f64> = req
        .inputs
        .get("train_y")
        .and_then(Value::as_array)
        .unwrap_or_else(|| fail("missing required 'train_y'", None))
        .iter()
        .map(|v| v.as_f64().unwrap_or_else(|| fail("non-number in train_y", None)))
        .collect();
    let alpha = req.f64("alpha").unwrap_or(1.0).max(1e-12);

    let n = x_raw.len();
    if n < 3 || y.len() != n {
        fail("train_x and train_y must have matching length >= 3", None);
    }
    let p = x_raw[0].len();
    if p == 0 || x_raw.iter().any(|r| r.len() != p) {
        fail("all rows of train_x must have identical non-zero feature count", None);
    }

    // Standardize features (zero mean, unit sd)
    let mut mu = vec![0.0; p];
    for r in &x_raw {
        for j in 0..p {
            mu[j] += r[j];
        }
    }
    for j in 0..p {
        mu[j] /= n as f64;
    }
    let mut sd = vec![0.0; p];
    for r in &x_raw {
        for j in 0..p {
            sd[j] += (r[j] - mu[j]).powi(2);
        }
    }
    for j in 0..p {
        sd[j] = (sd[j] / n as f64).sqrt();
        if sd[j] < 1e-12 {
            sd[j] = 1.0;
        }
    }

    // Design matrix Z = [1, standardized features]
    let d = p + 1;
    let z: Vec<Vec<f64>> = x_raw
        .iter()
        .map(|r| {
            let mut row = Vec::with_capacity(d);
            row.push(1.0);
            for j in 0..p {
                row.push((r[j] - mu[j]) / sd[j]);
            }
            row
        })
        .collect();

    // A = Z^T Z + alpha * diag(0, 1, ..., 1)
    let mut a = vec![vec![0.0; d]; d];
    let mut zty = vec![0.0; d];
    for i in 0..n {
        for r in 0..d {
            zty[r] += z[i][r] * y[i];
            for c in 0..d {
                a[r][c] += z[i][r] * z[i][c];
            }
        }
    }
    for j in 1..d {
        a[j][j] += alpha;
    }

    let w = solve_linear(a.clone(), zty).unwrap_or_else(|e| fail(&format!("ridge solve failed: {e}"), None));
    let a_inv = invert_matrix(&a).unwrap_or_else(|e| fail(&format!("matrix inverse failed: {e}"), None));

    // Training metrics + exact Hat-matrix LOO CV
    let y_mean = y.iter().sum::<f64>() / n as f64;
    let ss_tot: f64 = y.iter().map(|&yi| (yi - y_mean).powi(2)).sum();
    let mut ss_res = 0.0;
    let mut ss_loo = 0.0;
    for i in 0..n {
        let pred: f64 = (0..d).map(|j| z[i][j] * w[j]).sum();
        let err = y[i] - pred;
        ss_res += err * err;
        // Leverage h_ii = z_i^T A^-1 z_i
        let mut h_ii = 0.0;
        for r in 0..d {
            for c in 0..d {
                h_ii += z[i][r] * a_inv[r][c] * z[i][c];
            }
        }
        let e_loo = err / (1.0 - h_ii).max(1e-6);
        ss_loo += e_loo * e_loo;
    }
    let r2 = if ss_tot > 0.0 { 1.0 - ss_res / ss_tot } else { 1.0 };
    let q2_loo = if ss_tot > 0.0 { 1.0 - ss_loo / ss_tot } else { 1.0 };
    let rmse_train = (ss_res / n as f64).sqrt();
    let rmse_loo = (ss_loo / n as f64).sqrt();
    let h_star = 3.0 * d as f64 / n as f64;

    // Optional candidate predictions + applicability domain leverage
    let mut preds = Vec::new();
    if let Some(px_val) = req.inputs.get("predict_x") {
        let px = parse_matrix(px_val, "predict_x").unwrap_or_else(|e| fail(&e, None));
        for (idx, r) in px.iter().enumerate() {
            if r.len() != p {
                fail(&format!("predict_x[{idx}] has {} features, expected {p}", r.len()), None);
            }
            let mut zr = Vec::with_capacity(d);
            zr.push(1.0);
            for j in 0..p {
                zr.push((r[j] - mu[j]) / sd[j]);
            }
            let yhat: f64 = (0..d).map(|j| zr[j] * w[j]).sum();
            let mut h = 0.0;
            for a_i in 0..d {
                for b_i in 0..d {
                    h += zr[a_i] * a_inv[a_i][b_i] * zr[b_i];
                }
            }
            preds.push(json!({
                "index": idx,
                "predicted_y": yhat,
                "leverage": h,
                "in_domain": h <= h_star,
            }));
        }
    }

    let first_pred = preds.first().and_then(|p| p["predicted_y"].as_f64());

    done(json!({
        "n_train": n,
        "n_features": p,
        "alpha": alpha,
        "r2_train": r2,
        "q2_loo": q2_loo,
        "rmse_train": rmse_train,
        "rmse_loo": rmse_loo,
        "leverage_threshold": h_star,
        "first_prediction": first_pred,
        "predictions": preds,
    }));
}
