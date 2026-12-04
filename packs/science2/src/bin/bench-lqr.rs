#![forbid(unsafe_code)]
//! bench-lqr: continuous-time linear-quadratic regulator for a small state-space plant.
//!
//! Plant x' = A x + B u, cost J = integral of (x'Qx + rho u'Ru) dt, law u = -K x.
//! Method (all computed here, no tables):
//!   1. the stabilising solution P of the algebraic Riccati equation from the matrix sign
//!      function of the Hamiltonian (Newton iteration with determinant scaling);
//!   2. Newton-Kleinman refinement (a Lyapunov solve per step) to round-off;
//!   3. poles of A - BK from the characteristic polynomial (Faddeev-LeVerrier) and
//!      Aberth-Ehrlich root finding, each pole then checked against an independent complex
//!      determinant of (pole I - Acl);
//!   4. the response to x0 from the exact transition matrix exp(Acl dt), and the cost paid up
//!      to each sample from the exact one-step Gramian (Van Loan block exponential), which
//!      does not use P and so checks it: cost paid + x_end' P x_end must equal x0' P x0.

use bench_protocol::{Request, done, fail, out};
use bench_science::finite_json;
use serde_json::{Value, json};
use std::fmt::Write as _;

type Mat = Vec<Vec<f64>>;

const MAX_STATES: usize = 8;

fn zeros(r: usize, c: usize) -> Mat {
    vec![vec![0.0; c]; r]
}
fn eye(n: usize) -> Mat {
    let mut m = zeros(n, n);
    for i in 0..n {
        m[i][i] = 1.0;
    }
    m
}
fn mul(a: &Mat, b: &Mat) -> Mat {
    let (r, k, c) = (a.len(), b.len(), b.first().map_or(0, Vec::len));
    let mut m = zeros(r, c);
    for i in 0..r {
        for l in 0..k {
            let x = a[i][l];
            if x != 0.0 {
                for j in 0..c {
                    m[i][j] += x * b[l][j];
                }
            }
        }
    }
    m
}
fn tr(a: &Mat) -> Mat {
    let (r, c) = (a.len(), a.first().map_or(0, Vec::len));
    let mut m = zeros(c, r);
    for i in 0..r {
        for j in 0..c {
            m[j][i] = a[i][j];
        }
    }
    m
}
fn lin(a: &Mat, sa: f64, b: &Mat, sb: f64) -> Mat {
    a.iter().zip(b).map(|(x, y)| x.iter().zip(y).map(|(p, q)| sa * p + sb * q).collect()).collect()
}
fn scaled(a: &Mat, s: f64) -> Mat {
    a.iter().map(|r| r.iter().map(|v| v * s).collect()).collect()
}
fn fro(a: &Mat) -> f64 {
    a.iter().flatten().map(|v| v * v).sum::<f64>().sqrt()
}
fn norm_inf(a: &Mat) -> f64 {
    a.iter().map(|r| r.iter().map(|v| v.abs()).sum::<f64>()).fold(0.0, f64::max)
}
fn symmetrise(a: &Mat) -> Mat {
    let n = a.len();
    let mut m = zeros(n, n);
    for i in 0..n {
        for j in 0..n {
            m[i][j] = 0.5 * (a[i][j] + a[j][i]);
        }
    }
    m
}
fn mat_vec(a: &Mat, x: &[f64]) -> Vec<f64> {
    a.iter().map(|r| r.iter().zip(x).map(|(p, q)| p * q).sum()).collect()
}
fn quad(x: &[f64], m: &Mat) -> f64 {
    mat_vec(m, x).iter().zip(x).map(|(p, q)| p * q).sum()
}

/// Solves A X = B by elimination with partial pivoting; also returns ln|det A|.
/// None when a pivot is below 1e-14 of the largest entry (singular to working precision).
fn solve(a: &Mat, b: &Mat) -> Option<(Mat, f64)> {
    let n = a.len();
    let m = b.first().map_or(0, Vec::len);
    let mut a = a.clone();
    let mut b = b.clone();
    let scale = a.iter().flatten().fold(0.0_f64, |s, v| s.max(v.abs()));
    if !(scale > 0.0) || !scale.is_finite() {
        return None;
    }
    let mut logdet = 0.0;
    for c in 0..n {
        let mut p = c;
        for r in c + 1..n {
            if a[r][c].abs() > a[p][c].abs() {
                p = r;
            }
        }
        let piv = a[p][c];
        if !(piv.abs() > 1e-14 * scale) {
            return None;
        }
        a.swap(c, p);
        b.swap(c, p);
        logdet += piv.abs().ln();
        for r in c + 1..n {
            let f = a[r][c] / piv;
            if f != 0.0 {
                for k in c..n {
                    a[r][k] -= f * a[c][k];
                }
                for k in 0..m {
                    b[r][k] -= f * b[c][k];
                }
            }
        }
    }
    let mut x = zeros(n, m);
    for k in 0..m {
        for i in (0..n).rev() {
            let mut s = b[i][k];
            for j in i + 1..n {
                s -= a[i][j] * x[j][k];
            }
            x[i][k] = s / a[i][i];
        }
    }
    if x.iter().flatten().all(|v| v.is_finite()) { Some((x, logdet)) } else { None }
}

/// sign(H) by Newton's iteration Z <- (cZ + (cZ)^-1)/2 with determinant scaling.
/// None when H has eigenvalues on the imaginary axis (the iteration meets a singular matrix
/// or does not settle).
fn matrix_sign(h: &Mat) -> Option<Mat> {
    let n = h.len();
    let id = eye(n);
    let mut z = h.clone();
    let mut scaling = true;
    let mut prev = f64::INFINITY;
    for _ in 0..200 {
        let (zi, logdet) = solve(&z, &id)?;
        let c = if scaling { (-logdet / n as f64).exp() } else { 1.0 };
        if !c.is_finite() || c <= 0.0 {
            return None;
        }
        let zn = lin(&z, 0.5 * c, &zi, 0.5 / c);
        let d = norm_inf(&lin(&zn, 1.0, &z, -1.0));
        let s = norm_inf(&zn);
        if !d.is_finite() || !s.is_finite() {
            return None;
        }
        z = zn;
        if d <= 1e-2 * s {
            scaling = false;
        }
        if d <= 1e-13 * s || (d <= 1e-7 * s && d >= 0.5 * prev) {
            return Some(z);
        }
        prev = d;
    }
    None
}

/// Solves Acl' X + X Acl = C for symmetric X (Kronecker form, n^2 unknowns).
fn lyapunov(acl: &Mat, c: &Mat) -> Option<Mat> {
    let n = acl.len();
    let mut l = zeros(n * n, n * n);
    let mut rhs = zeros(n * n, 1);
    for i in 0..n {
        for j in 0..n {
            let row = i * n + j;
            rhs[row][0] = c[i][j];
            for k in 0..n {
                l[row][k * n + j] += acl[k][i];
                l[row][i * n + k] += acl[k][j];
            }
        }
    }
    let (x, _) = solve(&l, &rhs)?;
    let mut m = zeros(n, n);
    for i in 0..n {
        for j in 0..n {
            m[i][j] = x[i * n + j][0];
        }
    }
    Some(symmetrise(&m))
}

/// Eigenvalues of a symmetric matrix by cyclic Jacobi rotations, ascending.
fn sym_eigvals(a: &Mat) -> Vec<f64> {
    let n = a.len();
    let mut a = a.clone();
    for _ in 0..100 {
        let mut off = 0.0;
        let mut diag = 0.0;
        for i in 0..n {
            diag += a[i][i] * a[i][i];
            for j in i + 1..n {
                off += a[i][j] * a[i][j];
            }
        }
        if off <= 1e-32 * (diag + off) {
            break;
        }
        for p in 0..n {
            for q in p + 1..n {
                if a[p][q] == 0.0 {
                    continue;
                }
                let theta = (a[q][q] - a[p][p]) / (2.0 * a[p][q]);
                let t = theta.signum() / (theta.abs() + (theta * theta + 1.0).sqrt());
                let c = 1.0 / (t * t + 1.0).sqrt();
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
    let mut e: Vec<f64> = (0..n).map(|i| a[i][i]).collect();
    e.sort_by(f64::total_cmp);
    e
}

/// Characteristic polynomial by Faddeev-LeVerrier: [1, c1, ..., cn].
fn charpoly(a: &Mat) -> Vec<f64> {
    let n = a.len();
    let mut c = vec![1.0];
    let mut m = eye(n);
    for k in 1..=n {
        let am = mul(a, &m);
        let ck = -(0..n).map(|i| am[i][i]).sum::<f64>() / k as f64;
        c.push(ck);
        m = am;
        for i in 0..n {
            m[i][i] += ck;
        }
    }
    c
}

type C = (f64, f64);
fn cmul(a: C, b: C) -> C {
    (a.0 * b.0 - a.1 * b.1, a.0 * b.1 + a.1 * b.0)
}
fn cdiv(a: C, b: C) -> Option<C> {
    let d = b.0 * b.0 + b.1 * b.1;
    if d > 0.0 && d.is_finite() { Some(((a.0 * b.0 + a.1 * b.1) / d, (a.1 * b.0 - a.0 * b.1) / d)) } else { None }
}
fn cabs(a: C) -> f64 {
    a.0.hypot(a.1)
}

/// All roots of a monic real polynomial whose roots lie in the unit disc (Aberth-Ehrlich).
fn poly_roots(c: &[f64]) -> Vec<C> {
    let n = c.len() - 1;
    let mut z: Vec<C> = (0..n)
        .map(|k| {
            let r = 0.4 + 0.5 * (k as f64 + 0.5) / n as f64;
            let th = 2.399963 * k as f64 + 0.7;
            (r * th.cos(), r * th.sin())
        })
        .collect();
    for _ in 0..1000 {
        let mut biggest = 0.0_f64;
        for k in 0..n {
            let zk = z[k];
            let mut p: C = (c[0], 0.0);
            let mut d: C = (0.0, 0.0);
            for cj in &c[1..] {
                let dz = cmul(d, zk);
                d = (dz.0 + p.0, dz.1 + p.1);
                let pz = cmul(p, zk);
                p = (pz.0 + cj, pz.1);
            }
            if p == (0.0, 0.0) {
                continue;
            }
            let Some(w) = cdiv(p, d) else {
                z[k] = (zk.0 + 1e-3, zk.1 + 1e-3);
                biggest = 1.0;
                continue;
            };
            let mut sum: C = (0.0, 0.0);
            for (j, zj) in z.iter().enumerate() {
                if j != k {
                    if let Some(inv) = cdiv((1.0, 0.0), (zk.0 - zj.0, zk.1 - zj.1)) {
                        sum = (sum.0 + inv.0, sum.1 + inv.1);
                    }
                }
            }
            let ws = cmul(w, sum);
            let step = cdiv(w, (1.0 - ws.0, -ws.1)).unwrap_or(w);
            z[k] = (zk.0 - step.0, zk.1 - step.1);
            biggest = biggest.max(cabs(step));
        }
        if biggest <= 1e-16 {
            break;
        }
    }
    z
}

/// Eigenvalues of a small real matrix, slowest (largest real part) first.
fn eigenvalues(a: &Mat) -> Vec<C> {
    let n = a.len();
    let s = norm_inf(a);
    if !(s > 0.0) {
        return vec![(0.0, 0.0); n];
    }
    let mut z: Vec<C> = poly_roots(&charpoly(&scaled(a, 1.0 / s)))
        .into_iter()
        .map(|(mut re, mut im)| {
            if re.abs() < 1e-12 {
                re = 0.0;
            }
            if im.abs() < 1e-12 || im.abs() < 1e-7 * re.hypot(im) {
                im = 0.0;
            }
            (re * s, im * s)
        })
        .collect();
    z.sort_by(|a, b| b.0.total_cmp(&a.0).then(b.1.total_cmp(&a.1)));
    z
}

/// |det(lambda I - A)| from a complex elimination: independent of the characteristic polynomial.
fn abs_det_shifted(a: &Mat, lam: C) -> f64 {
    let n = a.len();
    let mut m: Vec<Vec<C>> = (0..n).map(|i| (0..n).map(|j| if i == j { (lam.0 - a[i][j], lam.1) } else { (-a[i][j], 0.0) }).collect()).collect();
    let mut det = 1.0;
    for c in 0..n {
        let mut p = c;
        for r in c + 1..n {
            if cabs(m[r][c]) > cabs(m[p][c]) {
                p = r;
            }
        }
        m.swap(c, p);
        let piv = m[c][c];
        det *= cabs(piv);
        if det == 0.0 {
            return 0.0;
        }
        for r in c + 1..n {
            let Some(f) = cdiv(m[r][c], piv) else { return 0.0 };
            for k in c..n {
                let t = cmul(f, m[c][k]);
                m[r][k] = (m[r][k].0 - t.0, m[r][k].1 - t.1);
            }
        }
    }
    det
}

/// Largest first-order estimate of a pole's error, relative to the matrix norm:
/// |det(z_k I - A)| / prod_{j != k} |z_k - z_j|. None when poles coincide.
fn pole_error_estimate(a: &Mat, poles: &[C]) -> Option<f64> {
    let s = norm_inf(a);
    if !(s > 0.0) {
        return Some(0.0);
    }
    let mut worst = 0.0_f64;
    for (k, zk) in poles.iter().enumerate() {
        let mut prod = 1.0;
        for (j, zj) in poles.iter().enumerate() {
            if j != k {
                prod *= cabs((zk.0 - zj.0, zk.1 - zj.1));
            }
        }
        if !(prod > 0.0) {
            return None;
        }
        worst = worst.max(abs_det_shifted(a, *zk) / prod / s);
    }
    worst.is_finite().then_some(worst)
}

/// exp(A) by scaling and squaring with a 20-term Taylor series (norm scaled below 1/4).
fn expm(a: &Mat) -> Mat {
    let n = a.len();
    let nrm = norm_inf(a);
    let mut squarings = 0;
    let mut f = 1.0;
    while nrm * f > 0.25 && squarings < 1000 {
        f *= 0.5;
        squarings += 1;
    }
    let x = scaled(a, f);
    let mut term = eye(n);
    let mut sum = eye(n);
    for k in 1..=20 {
        term = scaled(&mul(&term, &x), 1.0 / k as f64);
        sum = lin(&sum, 1.0, &term, 1.0);
    }
    for _ in 0..squarings {
        sum = mul(&sum, &sum);
    }
    sum
}

/// Rank of [B, AB, ..., A^(n-1)B] (A scaled by its norm, blocks by theirs) by elimination with
/// complete pivoting; a pivot counts when above 1e-9 of the first.
fn controllability_rank(a: &Mat, b: &Mat) -> usize {
    let n = a.len();
    let s = norm_inf(a);
    let ah = if s > 0.0 { scaled(a, 1.0 / s) } else { a.clone() };
    let mut block = b.clone();
    let mut rows: Mat = vec![vec![]; n];
    for _ in 0..n {
        let f = fro(&block);
        if f > 0.0 {
            for i in 0..n {
                rows[i].extend(block[i].iter().map(|v| v / f));
            }
        }
        block = mul(&ah, &block);
    }
    let cols = rows[0].len();
    let mut rank = 0;
    let mut first = 0.0;
    for step in 0..n.min(cols) {
        let (mut pi, mut pj, mut best) = (step, step, 0.0);
        for i in step..n {
            for j in step..cols {
                if rows[i][j].abs() > best {
                    best = rows[i][j].abs();
                    pi = i;
                    pj = j;
                }
            }
        }
        if step == 0 {
            first = best;
        }
        if !(best > 1e-9 * first) || best == 0.0 {
            break;
        }
        rank += 1;
        rows.swap(step, pi);
        for r in rows.iter_mut() {
            r.swap(step, pj);
        }
        for i in step + 1..n {
            let f = rows[i][step] / rows[step][step];
            for j in step..cols {
                rows[i][j] -= f * rows[step][j];
            }
        }
    }
    rank
}

// ---------- inputs ----------

fn numbers(v: &Value, name: &str) -> Result<Vec<f64>, String> {
    let a = v.as_array().ok_or_else(|| format!("'{name}' must be a list of numbers"))?;
    a.iter()
        .map(|x| match x.as_f64() {
            Some(f) if f.is_finite() && f.abs() <= 1e12 => Ok(f),
            Some(f) => Err(format!("'{name}' holds {f:e}, outside the accepted range of +-1e12")),
            None => Err(format!("'{name}' holds {x}, which is not a number")),
        })
        .collect()
}

fn all_numbers(v: &Value) -> bool {
    v.as_array().is_some_and(|a| !a.is_empty() && a.iter().all(Value::is_number))
}

fn matrix(v: &Value, name: &str) -> Result<Mat, String> {
    let rows = v.as_array().ok_or_else(|| format!("'{name}' must be a list of rows"))?;
    if rows.is_empty() {
        return Err(format!("'{name}' is empty"));
    }
    let m: Mat = rows.iter().enumerate().map(|(i, r)| numbers(r, &format!("{name} row {}", i + 1))).collect::<Result<_, _>>()?;
    let c = m[0].len();
    if c == 0 || m.iter().any(|r| r.len() != c) {
        return Err(format!("'{name}' is ragged: every row must have the same number of entries"));
    }
    Ok(m)
}

/// A weight: a full square matrix, or the list of its diagonal entries. Absent: identity.
fn weight(v: Option<&Value>, name: &str, n: usize) -> Result<Mat, String> {
    let Some(v) = v.filter(|v| !v.is_null()) else { return Ok(eye(n)) };
    let m = if all_numbers(v) {
        let d = numbers(v, name)?;
        let mut m = zeros(d.len(), d.len());
        for (i, x) in d.iter().enumerate() {
            m[i][i] = *x;
        }
        m
    } else {
        matrix(v, name)?
    };
    if m.len() != n || m[0].len() != n {
        return Err(format!("'{name}' is {} x {} but must be {n} x {n} (or a list of {n} diagonal weights)", m.len(), m[0].len()));
    }
    let big = m.iter().flatten().fold(0.0_f64, |s, x| s.max(x.abs()));
    for i in 0..n {
        for j in 0..i {
            if (m[i][j] - m[j][i]).abs() > 1e-9 * big {
                return Err(format!("'{name}' is not symmetric: entry ({},{}) is {} but ({},{}) is {}", i + 1, j + 1, m[i][j], j + 1, i + 1, m[j][i]));
            }
        }
    }
    Ok(symmetrise(&m))
}

fn mat_json(m: &Mat) -> Value {
    Value::Array(m.iter().map(|r| Value::Array(r.iter().map(|v| finite_json(*v)).collect())).collect())
}

fn main() {
    let req = Request::read();
    let bad = |e: String, hint: &str| -> ! { fail(&e, Some(hint)) };

    // ---- plant ----
    let Some(a_in) = req.inputs.get("A") else { fail("input 'A' is missing", Some("give the state matrix as rows, e.g. A='[[0,1],[0,0]]'")) };
    let a = matrix(a_in, "A").unwrap_or_else(|e| bad(e, "write A as a list of rows of numbers, e.g. [[0,1],[0,0]]"));
    let n = a.len();
    if a[0].len() != n {
        fail(&format!("'A' is {} x {} but must be square", n, a[0].len()), Some("A has one row and one column per state"));
    }
    if n > MAX_STATES {
        fail(&format!("'A' has {n} states; this instrument takes at most {MAX_STATES}"), Some("reduce the model (the pole finder is a characteristic-polynomial method, trustworthy only for small plants)"));
    }
    let Some(b_in) = req.inputs.get("B") else { fail("input 'B' is missing", Some("give the input matrix as rows, e.g. B='[[0],[1]]'")) };
    let b = if all_numbers(b_in) {
        numbers(b_in, "B").map(|v| v.into_iter().map(|x| vec![x]).collect::<Mat>())
    } else {
        matrix(b_in, "B")
    }
    .unwrap_or_else(|e| bad(e, "write B as a list of rows (one per state), or a flat list for a single input"));
    if b.len() != n {
        fail(&format!("'B' has {} rows but 'A' has {n} states", b.len()), Some("B needs one row per state and one column per input"));
    }
    let m = b[0].len();
    if m > MAX_STATES {
        fail(&format!("'B' has {m} inputs; this instrument takes at most {MAX_STATES}"), Some("drop or merge actuators"));
    }
    if fro(&b) == 0.0 {
        fail("'B' is all zeros: the plant has no input to regulate with", Some("give at least one non-zero entry in B"));
    }

    // ---- weights ----
    let q = weight(req.inputs.get("Q"), "Q", n).unwrap_or_else(|e| bad(e, "Q is a symmetric n x n matrix, or a list of n diagonal weights"));
    let r0 = weight(req.inputs.get("R"), "R", m).unwrap_or_else(|e| bad(e, "R is a symmetric m x m matrix, or a list of m diagonal weights (m = number of inputs)"));
    let rho = req.f64("rho").unwrap_or(1.0);
    if !(rho > 0.0 && rho.is_finite()) {
        fail(&format!("'rho' must be positive, got {rho}"), Some("rho multiplies R; use 1 to leave R as given"));
    }
    let r = scaled(&r0, rho);
    let qe = sym_eigvals(&q);
    let q_big = qe.iter().fold(0.0_f64, |s, v| s.max(v.abs()));
    if qe[0] < -1e-10 * q_big {
        fail(&format!("'Q' is not positive semi-definite: its smallest eigenvalue is {:.6e}", qe[0]), Some("use non-negative diagonal weights, or a matrix of the form C'C"));
    }
    let re = sym_eigvals(&r);
    if !(re[0] > 1e-12 * re[m - 1]) || !(re[0] > 0.0) {
        fail(&format!("'R' (times rho) is not positive definite: its smallest eigenvalue is {:.6e}", re[0]), Some("every input needs a strictly positive effort weight"));
    }

    // ---- initial state, horizon ----
    let x0 = match req.inputs.get("x0").filter(|v| !v.is_null()) {
        Some(v) => numbers(v, "x0").unwrap_or_else(|e| bad(e, "x0 is a list with one number per state")),
        None => {
            let mut v = vec![0.0; n];
            v[0] = 1.0;
            v
        }
    };
    if x0.len() != n {
        fail(&format!("'x0' has {} entries but the plant has {n} states", x0.len()), Some("give one initial value per state, or leave x0 out for [1, 0, ...]"));
    }
    let t_end_in = req.f64("t_end_s").unwrap_or(0.0);
    if !(t_end_in >= 0.0 && t_end_in.is_finite()) {
        fail(&format!("'t_end_s' must be zero (automatic) or positive, got {t_end_in}"), Some("leave it out for eight time constants of the slowest pole"));
    }
    let steps_in = req.f64("n_steps").unwrap_or(400.0);
    if !(2.0..=20000.0).contains(&steps_in) {
        fail(&format!("'n_steps' must be between 2 and 20000, got {steps_in}"), Some("400 is a good default"));
    }
    let n_steps = steps_in as usize;

    // ---- Riccati ----
    let no_solution = |why: &str, rank: usize| -> ! {
        fail(
            &format!("no stabilising Riccati solution: {why}"),
            Some(&if rank < n {
                format!(
                    "every unstable or undamped mode of A must be reachable through B (stabilisable) and seen by Q (detectable). Controllability rank here is {rank} of {n}; add an actuator, or weight the unseen state in Q"
                )
            } else {
                format!(
                    "the plant is controllable (rank {rank} of {n}), so either an undamped mode of A is not weighted in Q, or Q and R differ by too many orders of magnitude for this solver (it is tested to a Q/R ratio of about 1e14): weight the unseen state, or rescale states and inputs so Q and R are nearer 1"
                )
            }),
        )
    };
    let rank = controllability_rank(&a, &b);
    let Some((r_inv, _)) = solve(&r, &eye(m)) else { fail("'R' could not be inverted", Some("make R positive definite and well scaled")) };
    let bt = tr(&b);
    let at = tr(&a);
    let g = mul(&mul(&b, &r_inv), &bt);
    let mut h = zeros(2 * n, 2 * n);
    for i in 0..n {
        for j in 0..n {
            h[i][j] = a[i][j];
            h[i][n + j] = -g[i][j];
            h[n + i][j] = -q[i][j];
            h[n + i][n + j] = -a[j][i];
        }
    }
    let Some(w) = matrix_sign(&h) else { no_solution("the Hamiltonian matrix has eigenvalues on the imaginary axis (or is singular)", rank) };
    // [W12; W22 + I] P = -[W11 + I; W21], solved in the least-squares sense.
    let mut mm = zeros(2 * n, n);
    let mut nn = zeros(2 * n, n);
    for i in 0..n {
        for j in 0..n {
            let d = if i == j { 1.0 } else { 0.0 };
            mm[i][j] = w[i][n + j];
            mm[n + i][j] = w[n + i][n + j] + d;
            nn[i][j] = -(w[i][j] + d);
            nn[n + i][j] = -w[n + i][j];
        }
    }
    let mt = tr(&mm);
    let Some((p0, _)) = solve(&mul(&mt, &mm), &mul(&mt, &nn)) else { no_solution("the stable subspace of the Hamiltonian does not define a gain", rank) };
    let mut p = symmetrise(&p0);

    // Newton-Kleinman refinement.
    let mut kleinman_steps = 0;
    let mut prev = f64::INFINITY;
    for _ in 0..40 {
        let k = mul(&mul(&r_inv, &bt), &p);
        let acl = lin(&a, 1.0, &mul(&b, &k), -1.0);
        let rhs = scaled(&lin(&q, 1.0, &mul(&mul(&tr(&k), &r), &k), 1.0), -1.0);
        let Some(x) = lyapunov(&acl, &rhs) else { break };
        let d = fro(&lin(&x, 1.0, &p, -1.0));
        if !d.is_finite() {
            break;
        }
        if kleinman_steps >= 2 && d > 10.0 * prev {
            break;
        }
        p = x;
        kleinman_steps += 1;
        if d <= 1e-14 * fro(&p) || (kleinman_steps >= 3 && d >= prev) {
            break;
        }
        prev = d;
    }
    if !p.iter().flatten().all(|v| v.is_finite()) {
        no_solution("the Riccati iteration did not stay finite", rank);
    }
    let k = mul(&mul(&r_inv, &bt), &p);
    let acl = lin(&a, 1.0, &mul(&b, &k), -1.0);

    // Residual of A'P + PA - P B R^-1 B' P + Q, relative to the size of its terms.
    let atp = mul(&at, &p);
    let pgp = mul(&mul(&p, &g), &p);
    let mut res = zeros(n, n);
    for i in 0..n {
        for j in 0..n {
            res[i][j] = atp[i][j] + atp[j][i] - pgp[i][j] + q[i][j];
        }
    }
    let denom = 2.0 * fro(&atp) + fro(&pgp) + fro(&q);
    let residual = if denom > 0.0 { fro(&res) / denom } else { 0.0 };

    // ---- poles ----
    let poles = eigenvalues(&acl);
    let open = eigenvalues(&a);
    let max_re = poles.iter().fold(f64::NEG_INFINITY, |s, z| s.max(z.0));
    let stable = max_re < 0.0;
    if !stable {
        no_solution(&format!("the closed loop found is not stable (largest pole real part {max_re:.6e} 1/s)"), rank);
    }
    let pole_err = pole_error_estimate(&acl, &poles);
    let open_max_re = open.iter().fold(f64::NEG_INFINITY, |s, z| s.max(z.0));
    let zeta = |z: &C| -> Option<f64> {
        let w = cabs(*z);
        (w > 0.0).then(|| -z.0 / w)
    };
    let min_zeta = poles.iter().filter_map(zeta).fold(f64::INFINITY, f64::min);
    let fastest = poles.iter().fold(0.0_f64, |s, z| s.max(cabs(*z)));
    let tau = -1.0 / max_re;
    let p_eig = sym_eigvals(&p);
    let p_big = p_eig.iter().fold(0.0_f64, |s, v| s.max(v.abs()));
    let p_psd = p_eig[0] >= -1e-9 * p_big;

    // ---- response to x0 ----
    let t_end = if t_end_in > 0.0 { t_end_in } else { 8.0 * tau };
    let dt = t_end / n_steps as f64;
    let kt = tr(&k);
    let cost_m = lin(&q, 1.0, &mul(&mul(&kt, &r), &k), 1.0);
    // Van Loan: exp([[-Acl', M],[0, Acl]] dt) = [[*, F12],[0, Phi]], W = Phi' F12 is the
    // cost Gramian of one step.
    let mut vl = zeros(2 * n, 2 * n);
    for i in 0..n {
        for j in 0..n {
            vl[i][j] = -acl[j][i] * dt;
            vl[i][n + j] = cost_m[i][j] * dt;
            vl[n + i][n + j] = acl[i][j] * dt;
        }
    }
    let e = expm(&vl);
    let mut phi = zeros(n, n);
    let mut f12 = zeros(n, n);
    for i in 0..n {
        for j in 0..n {
            phi[i][j] = e[n + i][n + j];
            f12[i][j] = e[i][n + j];
        }
    }
    let gram = symmetrise(&mul(&tr(&phi), &f12));

    let mut csv = String::from("t_s");
    for i in 1..=n {
        let _ = write!(csv, ",x{i}");
    }
    for i in 1..=m {
        let _ = write!(csv, ",u{i}");
    }
    csv.push_str(",cost_paid\n");
    let mut x = x0.clone();
    let mut paid = 0.0;
    let mut peak_u = vec![0.0_f64; m];
    for step in 0..=n_steps {
        let u: Vec<f64> = mat_vec(&k, &x).iter().map(|v| -v).collect();
        for (pk, ui) in peak_u.iter_mut().zip(&u) {
            *pk = pk.max(ui.abs());
        }
        let _ = write!(csv, "{}", step as f64 * dt);
        for v in x.iter().chain(&u) {
            let _ = write!(csv, ",{v}");
        }
        let _ = writeln!(csv, ",{paid}");
        if step < n_steps {
            paid += quad(&x, &gram);
            x = mat_vec(&phi, &x);
        }
    }
    if !x.iter().all(|v| v.is_finite()) || !paid.is_finite() {
        fail("the response did not stay finite", Some("shorten t_end_s or raise n_steps: the time step is too long for the fastest pole"));
    }
    let cost_j = quad(&x0, &p);
    let cost_left = quad(&x, &p);
    let cost_balance = if cost_j > 0.0 { Some((cost_j - paid - cost_left).abs() / cost_j) } else { None };
    if let Err(err) = std::fs::write(out("response.csv"), csv) {
        fail(&format!("cannot write out/response.csv: {err}"), None);
    }

    let mut pcsv = String::from("loop,re_per_s,im_rad_per_s,wn_rad_per_s,zeta\n");
    for (name, set) in [("closed", &poles), ("open", &open)] {
        for z in set.iter() {
            let zt = zeta(z).map_or(String::new(), |v| v.to_string());
            let _ = writeln!(pcsv, "{name},{},{},{},{zt}", z.0, z.1, cabs(*z));
        }
    }
    let mut gcsv = String::from("matrix,row");
    for j in 1..=n {
        let _ = write!(gcsv, ",x{j}");
    }
    gcsv.push('\n');
    for (name, mat) in [("K", &k), ("P", &p)] {
        for (i, row) in mat.iter().enumerate() {
            let _ = write!(gcsv, "{name},{}", i + 1);
            for v in row {
                let _ = write!(gcsv, ",{v}");
            }
            gcsv.push('\n');
        }
    }
    let _ = std::fs::write(out("poles.csv"), pcsv);
    let _ = std::fs::write(out("gain.csv"), gcsv);

    // ---- verdict ----
    let mut warnings: Vec<String> = vec![];
    let residual_ok = residual <= 1e-9;
    if !residual_ok {
        warnings.push(format!("Riccati residual is {residual:.2e} of the size of its terms (limit 1e-9): P and K are not converged, rescale the states or the weights"));
    }
    if !p_psd {
        warnings.push(format!("P is not positive semi-definite (smallest eigenvalue {:.3e}): this is not the stabilising solution", p_eig[0]));
    }
    let balance_ok = cost_balance.is_none_or(|c| c <= 1e-6);
    if let Some(c) = cost_balance.filter(|c| *c > 1e-6) {
        warnings.push(format!("cost paid along the response plus the cost left differs from x0'Px0 by {c:.2e} of it (limit 1e-6): raise n_steps (the step is {:.3} of the fastest pole's time scale)", dt * fastest));
    }
    let poles_ok = pole_err.is_none_or(|e| e <= 1e-8);
    match pole_err {
        None => warnings.push("two closed-loop poles coincide: a repeated pole is found only to about 1e-8 of the matrix norm".into()),
        Some(e) if e > 1e-8 => warnings.push(format!("closed-loop poles are uncertain by about {e:.1e} of the matrix norm (limit 1e-8): the plant is too stiff or badly scaled for the characteristic-polynomial pole finder")),
        _ => {}
    }
    if rank < n {
        warnings.push(format!("(A, B) is not completely controllable (rank {rank} of {n}): the unreachable modes stay where the plant has them"));
    }
    let design_ok = stable && residual_ok && p_psd && balance_ok && poles_ok;

    let pole_rows = |set: &[C]| -> Value {
        Value::Array(
            set.iter()
                .map(|z| {
                    json!({
                        "re_per_s": finite_json(z.0),
                        "im_rad_per_s": finite_json(z.1),
                        "wn_rad_per_s": finite_json(cabs(*z)),
                        "zeta": zeta(z).map_or(Value::Null, finite_json),
                        "time_constant_s": if z.0 < 0.0 { finite_json(-1.0 / z.0) } else { Value::Null },
                    })
                })
                .collect(),
        )
    };

    done(json!({
        "n_states": n,
        "n_inputs": m,
        "K": mat_json(&k),
        "P": mat_json(&p),
        "poles": pole_rows(&poles),
        "open_loop_poles": pole_rows(&open),
        "open_loop_stable": open_max_re < 0.0,
        "open_loop_max_real_per_s": finite_json(open_max_re),
        "max_pole_real_per_s": finite_json(max_re),
        "min_damping_ratio": finite_json(min_zeta),
        "fastest_pole_rad_per_s": finite_json(fastest),
        "slowest_time_constant_s": finite_json(tau),
        "settling_time_s": finite_json(4.0 * tau),
        "riccati_residual_rel": finite_json(residual),
        "kleinman_steps": kleinman_steps,
        "P_min_eig": finite_json(p_eig[0]),
        "pole_error_rel": pole_err.map_or(Value::Null, finite_json),
        "controllability_rank": rank,
        "controllable": rank == n,
        "cost_J": finite_json(cost_j),
        "cost_paid": finite_json(paid),
        "cost_left": finite_json(cost_left),
        "cost_balance_rel": cost_balance.map_or(Value::Null, finite_json),
        "peak_control_abs": peak_u.iter().map(|v| finite_json(*v)).collect::<Vec<_>>(),
        "peak_control_max": finite_json(peak_u.iter().fold(0.0_f64, |s, v| s.max(*v))),
        "x_end": x.iter().map(|v| finite_json(*v)).collect::<Vec<_>>(),
        "t_end_s": finite_json(t_end),
        "dt_s": finite_json(dt),
        "n_steps": n_steps,
        "rho": rho,
        "stable": stable,
        "design_ok": design_ok,
        "warnings": warnings,
    }))
}
