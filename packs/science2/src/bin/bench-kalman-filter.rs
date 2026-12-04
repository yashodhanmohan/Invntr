#![forbid(unsafe_code)]
//! Linear Kalman filter for a small state-space model
//!   x[k] = F x[k-1] + w,  w ~ N(0, Q)        z[k] = H x[k] + v,  v ~ N(0, R)
//! Filtered states and their covariance (Joseph form, so a very large "diffuse" prior does not
//! lose the covariance to cancellation), innovation statistics (mean, RMS, lag-1 autocorrelation,
//! normalised innovation squared against its chi-square band), the steady-state gain and
//! covariance (the Riccati recursion run to its fixed point), and the RMS error against a truth
//! track when one is given. Measurements come inline or from a csv; a missing row is a step that
//! is predicted and not updated. States and measurements carry no unit here: the model sets them.

use bench_protocol::{Request, done, fail, out};
use bench_science::finite_json;
use serde_json::{Map, Value, json};
use std::fmt::Write as _;

type Mat = Vec<Vec<f64>>;

const MAX_DIM: usize = 12;
const MAX_STEPS: usize = 200_000;
const STEADY_MAX_ITER: usize = 50_000;
const STEADY_REL_TOL: f64 = 1e-13;

fn bad(msg: String, hint: &str) -> ! {
    fail(&msg, Some(hint))
}

// ---- small dense matrices ----

fn mul(a: &Mat, b: &Mat) -> Mat {
    let (r, k, c) = (a.len(), b.len(), b.first().map_or(0, Vec::len));
    let mut o = vec![vec![0.0; c]; r];
    for i in 0..r {
        for j in 0..c {
            let mut s = 0.0;
            for t in 0..k {
                s += a[i][t] * b[t][j];
            }
            o[i][j] = s;
        }
    }
    o
}

fn tr(a: &Mat) -> Mat {
    let (r, c) = (a.len(), a.first().map_or(0, Vec::len));
    (0..c).map(|j| (0..r).map(|i| a[i][j]).collect()).collect()
}

fn add(a: &Mat, b: &Mat) -> Mat {
    a.iter().zip(b).map(|(x, y)| x.iter().zip(y).map(|(p, q)| p + q).collect()).collect()
}

fn mat_vec(a: &Mat, x: &[f64]) -> Vec<f64> {
    a.iter().map(|row| row.iter().zip(x).map(|(p, q)| p * q).sum()).collect()
}

fn symmetrize(a: &mut Mat) {
    for i in 0..a.len() {
        for j in 0..i {
            let m = 0.5 * (a[i][j] + a[j][i]);
            a[i][j] = m;
            a[j][i] = m;
        }
    }
}

fn all_finite(a: &Mat) -> bool {
    a.iter().all(|r| r.iter().all(|x| x.is_finite()))
}

/// Lower Cholesky factor of a symmetric positive definite matrix, or None when it is not one.
fn chol(a: &Mat) -> Option<Mat> {
    let n = a.len();
    let mut l = vec![vec![0.0; n]; n];
    for j in 0..n {
        let mut d = a[j][j];
        for k in 0..j {
            d -= l[j][k] * l[j][k];
        }
        if !(d.is_finite() && d > 0.0 && d > 1e-13 * a[j][j].abs()) {
            return None;
        }
        l[j][j] = d.sqrt();
        for i in (j + 1)..n {
            let mut s = a[i][j];
            for k in 0..j {
                s -= l[i][k] * l[j][k];
            }
            l[i][j] = s / l[j][j];
        }
    }
    Some(l)
}

/// Solves (L L') x = b.
fn chol_solve(l: &Mat, b: &[f64]) -> Vec<f64> {
    let n = l.len();
    let mut y = vec![0.0; n];
    for i in 0..n {
        let mut s = b[i];
        for k in 0..i {
            s -= l[i][k] * y[k];
        }
        y[i] = s / l[i][i];
    }
    let mut x = vec![0.0; n];
    for i in (0..n).rev() {
        let mut s = y[i];
        for k in (i + 1)..n {
            s -= l[k][i] * x[k];
        }
        x[i] = s / l[i][i];
    }
    x
}

/// One measurement update of the covariance: gain K (n x m), posterior P (Joseph form) and the
/// Cholesky factor of the innovation covariance S = H P H' + R. None when S is not positive definite.
fn update_cov(p: &Mat, h: &Mat, r: &Mat) -> Option<(Mat, Mat, Mat)> {
    let n = p.len();
    let pht = mul(p, &tr(h));
    let mut s = add(&mul(h, &pht), r);
    symmetrize(&mut s);
    let l = chol(&s)?;
    let k: Mat = pht.iter().map(|row| chol_solve(&l, row)).collect();
    let kh = mul(&k, h);
    let a: Mat = (0..n).map(|i| (0..n).map(|j| if i == j { 1.0 - kh[i][j] } else { -kh[i][j] }).collect()).collect();
    let mut post = add(&mul(&mul(&a, p), &tr(&a)), &mul(&mul(&k, r), &tr(&k)));
    symmetrize(&mut post);
    Some((k, post, l))
}

fn predict_cov(p: &Mat, f: &Mat, q: &Mat) -> Mat {
    let mut o = add(&mul(&mul(f, p), &tr(f)), q);
    symmetrize(&mut o);
    o
}

// ---- chi-square quantile (computed: series for the incomplete gamma function, then bisection) ----

/// ln Gamma(k / 2) for a whole k >= 1, from Gamma(1) = 1, Gamma(1/2) = sqrt(pi) and Gamma(v + 1) = v Gamma(v).
fn ln_gamma_half(k: u64) -> f64 {
    let (mut v, mut lg) = if k % 2 == 0 { (1.0, 0.0) } else { (0.5, 0.5 * std::f64::consts::PI.ln()) };
    let target = k as f64 / 2.0;
    while v < target - 0.25 {
        lg += f64::ln(v);
        v += 1.0;
    }
    lg
}

/// Regularised lower incomplete gamma P(a, x) by its power series; `lg_a1` is ln Gamma(a + 1).
fn gamma_p(a: f64, x: f64, lg_a1: f64) -> f64 {
    if x <= 0.0 {
        return 0.0;
    }
    let (mut term, mut sum, mut n) = (1.0, 1.0, 0.0);
    while n < 5e6 {
        n += 1.0;
        term *= x / (a + n);
        sum += term;
        if term < sum * 1e-17 {
            break;
        }
    }
    ((a * x.ln() - x - lg_a1).exp() * sum).min(1.0)
}

/// The chi-square value with `dof` degrees of freedom below which a fraction `prob` falls.
fn chi2_quantile(dof: u64, prob: f64) -> f64 {
    let a = dof as f64 / 2.0;
    let lg_a1 = ln_gamma_half(dof + 2);
    let (mut lo, mut hi) = (0.0, dof as f64 + 40.0 * (2.0 * dof as f64).sqrt() + 100.0);
    for _ in 0..200 {
        let mid = 0.5 * (lo + hi);
        if gamma_p(a, mid / 2.0, lg_a1) < prob { lo = mid } else { hi = mid }
    }
    0.5 * (lo + hi)
}

// ---- inputs ----

fn matrix(req: &Request, key: &str, rows: usize, cols: usize, example: &str) -> Option<Mat> {
    let v = req.inputs.get(key).filter(|v| !v.is_null())?;
    let hint = format!("write {key} as a list of {rows} rows of {cols} numbers, for example {example}");
    let Some(arr) = v.as_array() else { bad(format!("{key} must be a list of rows"), &hint) };
    let mut m = Vec::with_capacity(arr.len());
    for (i, row) in arr.iter().enumerate() {
        let Some(row) = row.as_array() else { bad(format!("{key}: row {} is not a list of numbers", i + 1), &hint) };
        let mut r = Vec::with_capacity(row.len());
        for (j, x) in row.iter().enumerate() {
            match x.as_f64().filter(|x| x.is_finite()) {
                Some(x) => r.push(x),
                None => bad(format!("{key}: entry ({}, {}) is not a finite number", i + 1, j + 1), &hint),
            }
        }
        m.push(r);
    }
    if m.len() != rows || m.iter().any(|r| r.len() != cols) {
        bad(format!("{key} must be {rows} x {cols}; got {} row(s) of length {:?}", m.len(), m.iter().map(Vec::len).collect::<Vec<_>>()), &hint);
    }
    Some(m)
}

/// A covariance must be symmetric with a non-negative diagonal and |c_ij| <= sqrt(c_ii c_jj).
fn check_cov(c: &Mat, key: &str) {
    let hint = format!("{key} is a covariance: symmetric, variances on the diagonal (>= 0), each off-diagonal entry at most sqrt(var_i * var_j) in size");
    for i in 0..c.len() {
        if c[i][i] < 0.0 {
            bad(format!("{key}: the variance at ({0}, {0}) is negative ({1})", i + 1, c[i][i]), &hint);
        }
        for j in 0..i {
            let scale = c[i][i].abs().max(c[j][j].abs()).max(c[i][j].abs());
            if (c[i][j] - c[j][i]).abs() > 1e-9 * scale {
                bad(format!("{key} is not symmetric: ({}, {}) = {} but ({}, {}) = {}", i + 1, j + 1, c[i][j], j + 1, i + 1, c[j][i]), &hint);
            }
            if c[i][j] * c[i][j] > c[i][i] * c[j][j] * (1.0 + 1e-9) {
                bad(format!("{key}: the covariance at ({}, {}) = {} is larger than sqrt(var_i * var_j) allows", i + 1, j + 1, c[i][j]), &hint);
            }
        }
    }
}

fn names(req: &Request, key: &str) -> Option<Vec<String>> {
    let a = req.inputs.get(key)?.as_array()?;
    Some(a.iter().map(|v| v.as_str().unwrap_or("").trim().to_string()).collect())
}

type Rows = Vec<Option<Vec<f64>>>;
type Truth = Vec<Vec<Option<f64>>>;

/// Measurements given inline: one entry per step, a list of m numbers (a bare number when m = 1),
/// or null for a step without a measurement.
fn inline_z(v: &Value, m: usize) -> Rows {
    let hint = format!("write z as one entry per step: a list of {m} number(s){}, or null for a step without a measurement", if m == 1 { " (or a bare number)" } else { "" });
    let Some(arr) = v.as_array() else { bad("z must be a list".into(), &hint) };
    arr.iter()
        .enumerate()
        .map(|(k, e)| match e {
            Value::Null => None,
            Value::Number(x) if m == 1 => match x.as_f64().filter(|x| x.is_finite()) {
                Some(x) => Some(vec![x]),
                None => bad(format!("z: step {} is not a finite number", k + 1), &hint),
            },
            Value::Array(row) if row.len() == m => {
                if row.iter().all(Value::is_null) {
                    return None;
                }
                Some(row.iter().map(|x| x.as_f64().filter(|x| x.is_finite()).unwrap_or_else(|| bad(format!("z: step {} has an entry that is not a finite number (a step is either measured in full or null)", k + 1), &hint))).collect())
            }
            _ => bad(format!("z: step {} must be a list of {m} number(s) or null, got {e}", k + 1), &hint),
        })
        .collect()
}

fn inline_truth(v: &Value, n: usize) -> Truth {
    let hint = format!("write truth as one list of {n} number(s) per step (null where a state's true value is not known)");
    let Some(arr) = v.as_array() else { bad("truth must be a list".into(), &hint) };
    arr.iter()
        .enumerate()
        .map(|(k, e)| match e {
            Value::Null => vec![None; n],
            Value::Number(x) if n == 1 => vec![x.as_f64().filter(|x| x.is_finite())],
            Value::Array(row) if row.len() == n => row.iter().map(|x| x.as_f64().filter(|x| x.is_finite())).collect(),
            _ => bad(format!("truth: step {} must be a list of {n} number(s) or null, got {e}", k + 1), &hint),
        })
        .collect()
}

/// Measurements (and truth, when its columns are there) from a csv with a header row.
fn csv_rows(path: &str, m: usize, n: usize, z_cols: Option<Vec<String>>, t_cols: Option<Vec<String>>) -> (Rows, Option<Truth>) {
    let text = std::fs::read_to_string(path).unwrap_or_else(|e| bad(format!("cannot read the csv '{path}': {e}"), "give csv as a file reference such as \"@r0003/track.csv\""));
    let mut lines = text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#'));
    let header: Vec<String> = lines.next().unwrap_or_else(|| bad("the csv is empty".into(), "the csv needs a header row and one row per step")).split(',').map(|s| s.trim().trim_matches('"').to_string()).collect();
    let find = |name: &str| header.iter().position(|h| h == name);
    let z_names = z_cols.unwrap_or_else(|| if m == 1 && find("z").is_some() { vec!["z".into()] } else { (1..=m).map(|i| format!("z{i}")).collect() });
    if z_names.len() != m {
        bad(format!("z_columns names {} column(s) but H has {m} row(s)", z_names.len()), "name one csv column per measurement, in the order of the rows of H");
    }
    let z_idx: Vec<usize> = z_names.iter().map(|c| find(c).unwrap_or_else(|| bad(format!("the csv has no column '{c}'; its columns are: {}", header.join(", ")), "set z_columns to the measurement columns, in the order of the rows of H"))).collect();
    let t_idx: Option<Vec<Option<usize>>> = match t_cols {
        Some(t) => {
            if t.len() != n {
                bad(format!("truth_columns names {} column(s) but the model has {n} state(s)", t.len()), "name one csv column per state, in state order; write \"\" for a state without a truth column");
            }
            Some(t.iter().map(|c| if c.is_empty() { None } else { Some(find(c).unwrap_or_else(|| bad(format!("the csv has no column '{c}'; its columns are: {}", header.join(", ")), "set truth_columns to columns of the csv, or \"\" for a state without truth"))) }).collect())
        }
        None => {
            let idx: Vec<Option<usize>> = (1..=n).map(|i| find(&format!("x{i}_true"))).collect();
            idx.iter().any(Option::is_some).then_some(idx)
        }
    };
    let (mut zs, mut truth) = (Rows::new(), Truth::new());
    for (ln, line) in lines.enumerate() {
        let cells: Vec<&str> = line.split(',').map(str::trim).collect();
        let cell = |i: usize| -> Option<f64> {
            let c = cells.get(i).copied().unwrap_or("");
            if c.is_empty() || ["nan", "na", "null", "none"].contains(&c.to_ascii_lowercase().as_str()) {
                return None;
            }
            match c.parse::<f64>() {
                Ok(x) if x.is_finite() => Some(x),
                _ => bad(format!("csv data row {}: '{c}' in column '{}' is not a number", ln + 1, header[i]), "leave a cell empty for a missing value; use a decimal point, no thousands separators"),
            }
        };
        let z: Vec<Option<f64>> = z_idx.iter().map(|&i| cell(i)).collect();
        zs.push(if z.iter().all(Option::is_some) { Some(z.into_iter().flatten().collect()) } else { None });
        if let Some(t) = &t_idx {
            truth.push(t.iter().map(|i| i.and_then(&cell)).collect());
        }
    }
    (zs, t_idx.map(|_| truth))
}

fn mat_json(a: &Mat) -> Value {
    Value::Array(a.iter().map(|r| Value::Array(r.iter().map(|&x| finite_json(x)).collect())).collect())
}

fn vec_json(a: &[f64]) -> Value {
    Value::Array(a.iter().map(|&x| finite_json(x)).collect())
}

fn opt_json(a: &[Option<f64>]) -> Value {
    Value::Array(a.iter().map(|x| x.map_or(Value::Null, finite_json)).collect())
}

fn sigmas(p: &Mat) -> Vec<f64> {
    (0..p.len()).map(|i| p[i][i].max(0.0).sqrt()).collect()
}

fn main() {
    let req = Request::read();

    // The model.
    let n = match req.inputs.get("F").and_then(Value::as_array) {
        Some(a) if (1..=MAX_DIM).contains(&a.len()) => a.len(),
        Some(a) => bad(format!("F has {} rows; this instrument takes 1 to {MAX_DIM} states", a.len()), "give F as a square list of rows, for example [[1, 0.1], [0, 1]]"),
        None => bad("F (the state transition matrix) is missing".into(), "give F as a square list of rows, for example [[1, 0.1], [0, 1]]"),
    };
    let f = matrix(&req, "F", n, n, "[[1, 0.1], [0, 1]]").unwrap_or_else(|| bad("F is missing".into(), "give F as a square list of rows"));
    let m = match req.inputs.get("H").and_then(Value::as_array) {
        Some(a) if (1..=MAX_DIM).contains(&a.len()) => a.len(),
        Some(a) => bad(format!("H has {} rows; this instrument takes 1 to {MAX_DIM} measurements per step", a.len()), "give H as one row per measurement, each with one number per state, for example [[1, 0]]"),
        None => bad("H (the measurement matrix) is missing".into(), "give H as one row per measurement, for example [[1, 0]]"),
    };
    let h = matrix(&req, "H", m, n, "[[1, 0]]").unwrap_or_else(|| bad("H is missing".into(), "give H as one row per measurement"));
    let q = matrix(&req, "Q", n, n, "[[0.01, 0], [0, 0.01]]").unwrap_or_else(|| vec![vec![0.0; n]; n]);
    let r = matrix(&req, "R", m, m, "[[0.25]]").unwrap_or_else(|| bad("R (the measurement noise covariance) is missing".into(), "give R as an m x m covariance, for example [[0.25]]"));
    check_cov(&q, "Q");
    check_cov(&r, "R");
    if chol(&r).is_none() {
        bad(
            "R is not positive definite: a measurement with zero (or perfectly correlated) noise makes the innovation covariance singular once the state is known".into(),
            "give every measurement a positive noise variance; for near-perfect sensors use a small one, e.g. 1e-6 of the signal's variance",
        );
    }
    let diffuse = req.f64("diffuse_variance").unwrap_or(1e9);
    if !(diffuse.is_finite() && diffuse > 0.0) {
        bad(format!("diffuse_variance must be a positive number, got {diffuse}"), "use a variance far above anything the states can take, for example 1e9");
    }
    let (p0, prior) = match matrix(&req, "P0", n, n, "[[1, 0], [0, 1]]") {
        Some(p) => (p, "given"),
        None => ((0..n).map(|i| (0..n).map(|j| if i == j { diffuse } else { 0.0 }).collect()).collect(), "diffuse"),
    };
    check_cov(&p0, "P0");
    let x0: Vec<f64> = match req.inputs.get("x0").filter(|v| !v.is_null()) {
        None => vec![0.0; n],
        Some(v) => {
            let xs: Option<Vec<f64>> = v.as_array().and_then(|a| a.iter().map(|x| x.as_f64().filter(|x| x.is_finite())).collect());
            match xs {
                Some(xs) if xs.len() == n => xs,
                _ => bad(format!("x0 must be a list of {n} finite number(s), got {v}"), "give one starting value per state, for example [0, 0]"),
            }
        }
    };
    let predict_first = req.bool("predict_first").unwrap_or(true);
    let confidence = req.f64("confidence").unwrap_or(0.95);
    if !(confidence > 0.0 && confidence < 1.0) {
        bad(format!("confidence must lie strictly between 0 and 1, got {confidence}"), "use 0.95 for the usual 95 % band");
    }

    // The measurements and, when given, the truth.
    let csv = req.str("csv").filter(|s| !s.trim().is_empty());
    let z_in = req.inputs.get("z").filter(|v| !v.is_null() && v.as_array().is_none_or(|a| !a.is_empty()));
    let (zs, mut truth): (Rows, Option<Truth>) = match (csv, z_in) {
        (Some(_), Some(_)) => bad("both z and csv are given".into(), "give the measurements one way: z inline, or csv as a file"),
        (Some(path), None) => csv_rows(path, m, n, names(&req, "z_columns"), names(&req, "truth_columns")),
        (None, Some(v)) => (inline_z(v, m), None),
        (None, None) => (Rows::new(), None),
    };
    if let Some(v) = req.inputs.get("truth").filter(|v| !v.is_null() && v.as_array().is_none_or(|a| !a.is_empty())) {
        if truth.is_some() {
            bad("truth is given inline and the csv has truth columns too".into(), "give the truth one way");
        }
        truth = Some(inline_truth(v, n));
    }
    let steps = zs.len();
    if steps > MAX_STEPS {
        bad(format!("{steps} steps given; this instrument takes at most {MAX_STEPS}"), "thin the record or split it into runs");
    }
    if let Some(t) = &truth {
        if t.len() != steps {
            bad(format!("truth has {} row(s) but there are {steps} measurement step(s)", t.len()), "give one truth row per step, in the same order as z");
        }
    }

    // The filter.
    let (mut x, mut p) = (x0.clone(), p0.clone());
    let mut gain: Option<Mat> = None;
    let mut innovations: Vec<Vec<f64>> = vec![];
    let (mut nis_sum, mut loglik) = (0.0, 0.0);
    let mut err_sq = vec![0.0; n];
    let mut err_n = vec![0usize; n];
    let (mut zerr_sq, mut zerr_n) = (vec![0.0; m], 0usize);
    let mut csv_out = String::from("k");
    for j in 1..=m {
        let _ = write!(csv_out, ",z{j}");
    }
    for j in 1..=n {
        let _ = write!(csv_out, ",x{j}");
    }
    for j in 1..=n {
        let _ = write!(csv_out, ",sd{j}");
    }
    for j in 1..=m {
        let _ = write!(csv_out, ",innovation{j}");
    }
    csv_out.push_str(",nis");
    if truth.is_some() {
        for j in 1..=n {
            let _ = write!(csv_out, ",x{j}_true");
        }
        for j in 1..=n {
            let _ = write!(csv_out, ",error{j}");
        }
    }
    csv_out.push('\n');
    let cell = |s: &mut String, x: Option<f64>| match x.filter(|x| x.is_finite()) {
        Some(x) => {
            let _ = write!(s, ",{x}");
        }
        None => s.push(','),
    };
    for k in 0..steps {
        if k > 0 || predict_first {
            x = mat_vec(&f, &x);
            p = predict_cov(&p, &f, &q);
        }
        let mut nu: Option<Vec<f64>> = None;
        let mut nis: Option<f64> = None;
        if let Some(z) = &zs[k] {
            let Some((kk, post, l)) = update_cov(&p, &h, &r) else {
                bad(
                    format!("step {}: the innovation covariance S = H P H' + R is not positive definite, so the gain cannot be formed", k + 1),
                    "make R positive definite (a positive variance for every measurement), or give P0 a positive variance on every measured state; check that F, Q do not blow the covariance up",
                )
            };
            let hx = mat_vec(&h, &x);
            let v: Vec<f64> = z.iter().zip(&hx).map(|(a, b)| a - b).collect();
            let w = chol_solve(&l, &v);
            let d: f64 = v.iter().zip(&w).map(|(a, b)| a * b).sum();
            let lndet: f64 = 2.0 * (0..m).map(|i| l[i][i].ln()).sum::<f64>();
            loglik += -0.5 * (m as f64 * (2.0 * std::f64::consts::PI).ln() + lndet + d);
            nis_sum += d;
            let dx = mat_vec(&kk, &v);
            for i in 0..n {
                x[i] += dx[i];
            }
            p = post;
            gain = Some(kk);
            innovations.push(v.clone());
            nu = Some(v);
            nis = Some(d);
        }
        if !(x.iter().all(|v| v.is_finite()) && all_finite(&p)) {
            bad(format!("the filter left the range of numbers at step {}", k + 1), "the model is unstable and unobserved somewhere: check F (eigenvalues above 1 in size), H (does it see the growing states?) and the size of Q and P0");
        }
        let _ = write!(csv_out, "{}", k + 1);
        for j in 0..m {
            cell(&mut csv_out, zs[k].as_ref().map(|z| z[j]));
        }
        for j in 0..n {
            cell(&mut csv_out, Some(x[j]));
        }
        for j in 0..n {
            cell(&mut csv_out, Some(p[j][j].max(0.0).sqrt()));
        }
        for j in 0..m {
            cell(&mut csv_out, nu.as_ref().map(|v| v[j]));
        }
        cell(&mut csv_out, nis);
        if let Some(t) = &truth {
            for j in 0..n {
                cell(&mut csv_out, t[k][j]);
            }
            for j in 0..n {
                let e = t[k][j].map(|tv| x[j] - tv);
                if let Some(e) = e {
                    err_sq[j] += e * e;
                    err_n[j] += 1;
                }
                cell(&mut csv_out, e);
            }
            if let (Some(z), true) = (&zs[k], t[k].iter().all(Option::is_some)) {
                let tv: Vec<f64> = t[k].iter().flatten().copied().collect();
                let hz = mat_vec(&h, &tv);
                for j in 0..m {
                    zerr_sq[j] += (z[j] - hz[j]) * (z[j] - hz[j]);
                }
                zerr_n += 1;
            }
        }
        csv_out.push('\n');
    }
    if steps > 0 {
        if let Err(e) = std::fs::write(out("filtered.csv"), &csv_out) {
            bad(format!("cannot write out/filtered.csv: {e}"), "check the run folder is writable");
        }
    }

    // Innovation statistics.
    let updates = innovations.len();
    let mut warnings: Vec<String> = vec![];
    let (mut inn_mean, mut inn_rms, mut inn_lag1) = (vec![None; m], vec![None; m], vec![None; m]);
    if updates > 0 {
        for j in 0..m {
            let mean = innovations.iter().map(|v| v[j]).sum::<f64>() / updates as f64;
            inn_mean[j] = Some(mean);
            inn_rms[j] = Some((innovations.iter().map(|v| v[j] * v[j]).sum::<f64>() / updates as f64).sqrt());
            let c0: f64 = innovations.iter().map(|v| (v[j] - mean) * (v[j] - mean)).sum();
            if updates >= 3 && c0 > 0.0 {
                let c1: f64 = innovations.windows(2).map(|w| (w[0][j] - mean) * (w[1][j] - mean)).sum();
                inn_lag1[j] = Some(c1 / c0);
            }
        }
    }
    let (mut nis_mean, mut nis_lo, mut nis_hi, mut consistent) = (None, None, None, Value::Null);
    if updates > 0 {
        let dof = (updates * m) as u64;
        let mean = nis_sum / updates as f64;
        let lo = chi2_quantile(dof, 0.5 * (1.0 - confidence)) / updates as f64;
        let hi = chi2_quantile(dof, 0.5 * (1.0 + confidence)) / updates as f64;
        (nis_mean, nis_lo, nis_hi) = (Some(mean), Some(lo), Some(hi));
        consistent = json!(mean >= lo && mean <= hi);
        if mean < lo {
            warnings.push(format!("mean NIS {mean:.4} is below its {:.0} % band [{lo:.4}, {hi:.4}]: the innovations are smaller than the model expects (Q or R too large, or the data are cleaner than R says)", confidence * 100.0));
        } else if mean > hi {
            warnings.push(format!("mean NIS {mean:.4} is above its {:.0} % band [{lo:.4}, {hi:.4}]: the innovations are larger than the model expects (Q or R too small, or F, H do not describe the system)", confidence * 100.0));
        }
        if prior == "diffuse" {
            warnings.push(format!("no P0 was given: a diffuse prior (variance {diffuse:e} on every state) was used, so the first innovations count for almost nothing in the NIS"));
        }
    }

    // The steady state: the Riccati recursion from P0 to its fixed point (prior covariance).
    let mut sp = p0.clone();
    let mut steady: Option<(Mat, Mat, Mat)> = None; // gain, prior, posterior
    let mut steady_iter = 0usize;
    let mut steady_fail = "";
    for it in 1..=STEADY_MAX_ITER {
        steady_iter = it;
        let Some((kk, post, _)) = update_cov(&sp, &h, &r) else {
            steady_fail = "the innovation covariance stopped being positive definite";
            break;
        };
        let next = predict_cov(&post, &f, &q);
        if !all_finite(&next) {
            steady_fail = "the covariance grows without bound (an unstable state the measurements do not see)";
            break;
        }
        let scale = next.iter().flatten().fold(0.0_f64, |a, &b| a.max(b.abs()));
        let diff = next.iter().flatten().zip(sp.iter().flatten()).fold(0.0_f64, |a, (x, y)| a.max((x - y).abs()));
        sp = next;
        if diff <= STEADY_REL_TOL * scale {
            // One more update at the fixed point gives the gain and posterior that belong to it.
            if let Some((k2, post2, _)) = update_cov(&sp, &h, &r) {
                steady = Some((k2, sp.clone(), post2));
            } else {
                steady = Some((kk, sp.clone(), post));
            }
            break;
        }
    }
    if steady.is_none() {
        if steady_fail.is_empty() {
            steady_fail = "the covariance was still changing after the last iteration (with Q = 0 it shrinks towards zero for ever: there is no positive steady state)";
        }
        warnings.push(format!("no steady state: {steady_fail}"));
    }

    // Readings.
    let rms: Vec<Option<f64>> = (0..n).map(|j| (err_n[j] > 0).then(|| (err_sq[j] / err_n[j] as f64).sqrt())).collect();
    let zrms: Vec<Option<f64>> = (0..m).map(|j| (zerr_n > 0).then(|| (zerr_sq[j] / zerr_n as f64).sqrt())).collect();
    let sd = sigmas(&p);
    let steady_sd_post = steady.as_ref().map(|s| sigmas(&s.2));
    let mut states = Map::new();
    for j in 0..n {
        states.insert(
            format!("x{}", j + 1),
            json!({
                "estimate": if steps > 0 { finite_json(x[j]) } else { Value::Null },
                "sigma": if steps > 0 { finite_json(sd[j]) } else { Value::Null },
                "steady_sigma": steady_sd_post.as_ref().map_or(Value::Null, |s| finite_json(s[j])),
                "rms_error": rms[j].map_or(Value::Null, finite_json),
            }),
        );
    }
    let ran = steps > 0;
    done(json!({
        "n_states": n,
        "n_measurements": m,
        "n_steps": steps,
        "n_updates": updates,
        "prior": prior,
        "x_final": if ran { vec_json(&x) } else { Value::Null },
        "P_final": if ran { mat_json(&p) } else { Value::Null },
        "sigma_final": if ran { vec_json(&sd) } else { Value::Null },
        "gain_final": gain.as_ref().map_or(Value::Null, mat_json),
        "innovation_mean": opt_json(&inn_mean),
        "innovation_rms": opt_json(&inn_rms),
        "innovation_lag1_autocorrelation": opt_json(&inn_lag1),
        "nis_mean": nis_mean.map_or(Value::Null, finite_json),
        "nis_expected": m,
        "nis_band_lo": nis_lo.map_or(Value::Null, finite_json),
        "nis_band_hi": nis_hi.map_or(Value::Null, finite_json),
        "consistent": consistent,
        "log_likelihood": if updates > 0 { finite_json(loglik) } else { Value::Null },
        "steady_converged": steady.is_some(),
        "steady_iterations": steady_iter,
        "steady_gain": steady.as_ref().map_or(Value::Null, |s| mat_json(&s.0)),
        "steady_prior_cov": steady.as_ref().map_or(Value::Null, |s| mat_json(&s.1)),
        "steady_post_cov": steady.as_ref().map_or(Value::Null, |s| mat_json(&s.2)),
        "steady_post_sigma": steady_sd_post.as_ref().map_or(Value::Null, |s| vec_json(s)),
        "rms_error": opt_json(&rms),
        "rms_measurement_error": opt_json(&zrms),
        "states": Value::Object(states),
        "warnings": warnings,
    }))
}
