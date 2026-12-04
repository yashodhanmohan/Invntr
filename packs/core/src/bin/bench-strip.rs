#![forbid(unsafe_code)]

use bench_core_instruments::{finite_json, solve_linear};
use bench_protocol::{Request, done, fail, out};
use bench_scene::{Finish, Lines, Mesh, Rgb, Scene};
use serde_json::{Map, Value, json};
use std::f64::consts::PI;
use std::fmt::Write as _;

fn fmt_g(x: f64) -> String {
    if x == 0.0 {
        return "0".to_string();
    }
    let s = format!("{x:.5e}");
    let (mant, exp_str) = s.split_once('e').unwrap();
    let exp: i32 = exp_str.parse().unwrap();
    if (-4..6).contains(&exp) {
        let dec = (5 - exp).max(0) as usize;
        let mut f = format!("{x:.dec$}");
        if f.contains('.') {
            while f.ends_with('0') {
                f.pop();
            }
            if f.ends_with('.') {
                f.pop();
            }
        }
        f
    } else {
        let mut m = mant.to_string();
        if m.contains('.') {
            while m.ends_with('0') {
                m.pop();
            }
            if m.ends_with('.') {
                m.pop();
            }
        }
        format!("{m}e{exp:+03}")
    }
}

fn case_key(delta: f64) -> String {
    format!("dl_{}pct", fmt_g(delta * 100.0))
        .replace('.', "p")
        .replace('-', "m")
}

/// Exact O(N * k^2) solver for a bordered tridiagonal system of size (N + 1 + k).
fn solve_bordered_tridiag<const K: usize>(
    n: usize,
    sub: &[f64],
    diag: &[f64],
    sup: &[f64],
    b_cols: &[[f64; K]],
    rhs: &[f64],
    mut bot: Vec<Vec<f64>>,
    mut bot_rhs: Vec<f64>,
) -> Result<Vec<f64>, String> {
    let m = n + 1 + K;
    let mut u0 = vec![0.0; n - 1];
    let mut u1 = vec![0.0; n - 1];
    let mut u2 = vec![0.0; n - 1];
    let mut ub = vec![[0.0; K]; n - 1];
    let mut urhs = vec![0.0; n - 1];

    let mut cur_d0 = diag[0];
    let mut cur_d1 = sup[0];
    let mut cur_b = b_cols[0];
    let mut cur_rhs = rhs[0];

    for col in 0..(n - 1) {
        let nxt_sub = sub[col + 1];
        let nxt_diag = diag[col + 1];
        let nxt_sup = sup[col + 1];
        let nxt_b = b_cols[col + 1];
        let nxt_rhs = rhs[col + 1];

        let (e0, e1, e2, eb, erhs);
        if nxt_sub.abs() > cur_d0.abs() {
            u0[col] = nxt_sub;
            u1[col] = nxt_diag;
            u2[col] = nxt_sup;
            ub[col] = nxt_b;
            urhs[col] = nxt_rhs;
            e0 = cur_d0;
            e1 = cur_d1;
            e2 = 0.0;
            eb = cur_b;
            erhs = cur_rhs;
        } else {
            u0[col] = cur_d0;
            u1[col] = cur_d1;
            u2[col] = 0.0;
            ub[col] = cur_b;
            urhs[col] = cur_rhs;
            e0 = nxt_sub;
            e1 = nxt_diag;
            e2 = nxt_sup;
            eb = nxt_b;
            erhs = nxt_rhs;
        }

        let piv = u0[col];
        if piv.abs() < 1e-30 {
            return Err("zero pivot in tridiagonal block".into());
        }
        let f = e0 / piv;
        cur_d0 = e1 - f * u1[col];
        cur_d1 = e2 - f * u2[col];
        for c in 0..K {
            cur_b[c] = eb[c] - f * ub[col][c];
        }
        cur_rhs = erhs - f * urhs[col];

        for r in 0..bot.len() {
            let bv = bot[r][col];
            if bv != 0.0 {
                let bf = bv / piv;
                bot[r][col] = 0.0;
                bot[r][col + 1] -= bf * u1[col];
                bot[r][col + 2] -= bf * u2[col];
                for c in 0..K {
                    bot[r][n + 1 + c] -= bf * ub[col][c];
                }
                bot_rhs[r] -= bf * urhs[col];
            }
        }
    }

    let sdim = K + 2;
    let mut smat = vec![vec![0.0; sdim]; sdim];
    let mut srhs = vec![0.0; sdim];
    smat[0][0] = cur_d0;
    smat[0][1] = cur_d1;
    for c in 0..K {
        smat[0][2 + c] = cur_b[c];
    }
    srhs[0] = cur_rhs;
    for r in 0..bot.len() {
        for j in 0..sdim {
            smat[1 + r][j] = bot[r][n - 1 + j];
        }
        srhs[1 + r] = bot_rhs[r];
    }

    for i in 0..sdim {
        let mut rmax = 0.0f64;
        for j in 0..sdim {
            rmax = rmax.max(smat[i][j].abs());
        }
        if rmax > 0.0 {
            for j in 0..sdim {
                smat[i][j] /= rmax;
            }
            srhs[i] /= rmax;
        }
    }

    let small = solve_linear(smat, srhs)?;
    let mut x = vec![0.0; m];
    for j in 0..sdim {
        x[n - 1 + j] = small[j];
    }

    for col in (0..(n - 1)).rev() {
        let mut s = urhs[col] - u1[col] * x[col + 1] - u2[col] * x[col + 2];
        for c in 0..K {
            s -= ub[col][c] * x[n + 1 + c];
        }
        x[col] = s / u0[col];
    }
    Ok(x)
}

/// Apply symmetric Householder transformation A <- (I - beta u u^T) A (I - beta u u^T)
/// where u is nonzero only on indices `start..m`.
fn apply_sym_householder(a: &mut [f64], m: usize, start: usize, u: &[f64], beta: f64) {
    if beta == 0.0 {
        return;
    }
    let len = m - start;
    let mut p = vec![0.0; m];
    for i in 0..m {
        let mut s = 0.0;
        let row = i * m;
        for j in 0..len {
            s += a[row + start + j] * u[j];
        }
        p[i] = beta * s;
    }
    let mut utp = 0.0;
    for j in 0..len {
        utp += u[j] * p[start + j];
    }
    let alpha = 0.5 * beta * utp;
    for j in 0..len {
        p[start + j] -= alpha * u[j];
    }
    // Update A <- A - u p^T - p u^T
    for i in 0..m {
        let ui = if i >= start { u[i - start] } else { 0.0 };
        let pi = p[i];
        let row = i * m;
        if ui != 0.0 {
            for j in 0..m {
                a[row + j] -= ui * p[j];
            }
        }
        for j in 0..len {
            a[row + start + j] -= pi * u[j];
        }
    }
}

/// Compute Householder reflection (u, beta) for vector x so that (I - beta u u^T) x = [+-||x||, 0, ...].
fn householder_vec(x: &[f64]) -> (Vec<f64>, f64) {
    let mut sigma = 0.0;
    for &xi in &x[1..] {
        sigma += xi * xi;
    }
    let mut u = x.to_vec();
    if sigma == 0.0 {
        return (u, 0.0);
    }
    let norm = (x[0] * x[0] + sigma).sqrt();
    let v0 = if x[0] <= 0.0 {
        x[0] - norm
    } else {
        -sigma / (x[0] + norm)
    };
    u[0] = v0;
    let beta = 2.0 / (v0 * v0 + sigma);
    (u, beta)
}

/// Reduce symmetric n x n matrix `a` (row-major) to symmetric tridiagonal form `(d, e)`
/// via Householder reflections (`e` has length `n`, with `e[0] = 0`).
fn tridiagonalize(a: &mut [f64], n: usize) -> (Vec<f64>, Vec<f64>) {
    let mut d = vec![0.0; n];
    let mut e = vec![0.0; n];
    let mut p = vec![0.0; n];

    for i in (1..n).rev() {
        let l = i - 1;
        let mut h = 0.0;
        let mut scale = 0.0;
        if l > 0 {
            for k in 0..=l {
                scale += a[i * n + k].abs();
            }
            if scale == 0.0 {
                e[i] = a[i * n + l];
            } else {
                for k in 0..=l {
                    a[i * n + k] /= scale;
                    h += a[i * n + k] * a[i * n + k];
                }
                let mut f = a[i * n + l];
                let g = if f >= 0.0 { -h.sqrt() } else { h.sqrt() };
                e[i] = scale * g;
                h -= f * g;
                a[i * n + l] = f - g;
                f = 0.0;
                for j in 0..=l {
                    let mut g_sum = 0.0;
                    for k in 0..=j {
                        g_sum += a[j * n + k] * a[i * n + k];
                    }
                    for k in (j + 1)..=l {
                        g_sum += a[k * n + j] * a[i * n + k];
                    }
                    p[j] = g_sum / h;
                    f += p[j] * a[i * n + j];
                }
                let hh = f / (h + h);
                for j in 0..=l {
                    f = a[i * n + j];
                    let g_val = p[j] - hh * f;
                    p[j] = g_val;
                    for k in 0..=j {
                        a[j * n + k] -= f * p[k] + g_val * a[i * n + k];
                    }
                }
            }
        } else {
            e[i] = a[i * n + l];
        }
        d[i] = h;
    }
    e[0] = 0.0;
    for i in 0..n {
        d[i] = a[i * n + i];
    }
    (d, e)
}

/// Implicit QL algorithm with Wilkinson shifts for eigenvalues of a symmetric tridiagonal matrix.
/// Returns eigenvalues sorted in ascending order.
fn symmetric_tridiag_eigvals(mut d: Vec<f64>, mut e: Vec<f64>) -> Vec<f64> {
    let n = d.len();
    if n == 0 {
        return d;
    }
    for i in 1..n {
        e[i - 1] = e[i];
    }
    e[n - 1] = 0.0;

    for l in 0..n {
        let mut iter = 0usize;
        loop {
            let mut m = l;
            while m < n - 1 {
                let dd = d[m].abs() + d[m + 1].abs();
                if e[m].abs() <= 1e-15 * dd {
                    break;
                }
                m += 1;
            }
            if m == l {
                break;
            }
            iter += 1;
            if iter > 60 {
                break;
            }
            let mut g = (d[l + 1] - d[l]) / (2.0 * e[l]);
            let mut r = g.hypot(1.0);
            g = d[m] - d[l] + e[l] / (g + if g >= 0.0 { r } else { -r });
            let mut s = 1.0;
            let mut c = 1.0;
            let mut p = 0.0;
            let mut broke = false;
            for i in (l..m).rev() {
                let f = s * e[i];
                let b = c * e[i];
                r = f.hypot(g);
                e[i + 1] = r;
                if r == 0.0 {
                    d[i + 1] -= p;
                    e[m] = 0.0;
                    broke = true;
                    break;
                }
                s = f / r;
                c = g / r;
                g = d[i + 1] - p;
                r = (d[i] - g) * s + 2.0 * c * b;
                p = s * r;
                d[i + 1] = g + p;
                g = c * r - b;
            }
            if broke {
                continue;
            }
            d[l] -= p;
            e[l] = g;
            e[m] = 0.0;
        }
    }
    d.sort_by(|a, b| a.total_cmp(b));
    d
}

/// Not-a-knot cubic spline antiderivative evaluated at the knots `xs`, with `integ[0] = 0`.
fn cubic_spline_antiderivative(xs: &[f64], ys: &[f64]) -> Vec<f64> {
    let n = xs.len();
    let mut out_v = vec![0.0; n];
    if n < 2 {
        return out_v;
    }
    if n == 2 {
        out_v[1] = 0.5 * (ys[0] + ys[1]) * (xs[1] - xs[0]);
        return out_v;
    }
    if n == 3 {
        // Unique quadratic through 3 points
        let h0 = xs[1] - xs[0];
        let h1 = xs[2] - xs[1];
        let d0 = (ys[1] - ys[0]) / h0;
        let d1 = (ys[2] - ys[1]) / h1;
        let a = (d1 - d0) / (h0 + h1);
        let b0 = d0 - a * h0;
        out_v[1] = ys[0] * h0 + 0.5 * b0 * h0 * h0 + (a / 3.0) * h0 * h0 * h0;
        let b1 = d1 - a * h1;
        out_v[2] = out_v[1] + ys[1] * h1 + 0.5 * b1 * h1 * h1 + (a / 3.0) * h1 * h1 * h1;
        return out_v;
    }

    let mut h = vec![0.0; n - 1];
    let mut del = vec![0.0; n - 1];
    for i in 0..(n - 1) {
        h[i] = xs[i + 1] - xs[i];
        del[i] = (ys[i + 1] - ys[i]) / h[i];
    }

    // Tridiagonal system for Hermite slopes s[0..n] with not-a-knot end conditions.
    let mut sub = vec![0.0; n];
    let mut diag = vec![0.0; n];
    let mut sup = vec![0.0; n];
    let mut rhs = vec![0.0; n];

    // Left not-a-knot
    diag[0] = h[1];
    sup[0] = h[0] + h[1];
    rhs[0] = (h[1] * (3.0 * h[0] + 2.0 * h[1]) * del[0] + h[0] * h[0] * del[1]) / (h[0] + h[1]);

    // Interior
    for i in 1..(n - 1) {
        sub[i] = h[i];
        diag[i] = 2.0 * (h[i - 1] + h[i]);
        sup[i] = h[i - 1];
        rhs[i] = 3.0 * (h[i] * del[i - 1] + h[i - 1] * del[i]);
    }

    // Right not-a-knot
    let a = h[n - 3];
    let b = h[n - 2];
    sub[n - 1] = a + b;
    diag[n - 1] = a;
    rhs[n - 1] = (b * b * del[n - 3] + a * (2.0 * a + 3.0 * b) * del[n - 2]) / (a + b);

    // Solve tridiagonal with partial pivoting
    let mut u0 = vec![0.0; n];
    let mut u1 = vec![0.0; n];
    let mut u2 = vec![0.0; n];
    let mut ur = vec![0.0; n];
    let mut c0 = diag[0];
    let mut c1 = sup[0];
    let mut cr = rhs[0];
    for i in 0..(n - 1) {
        let (e0, e1, e2, er);
        if sub[i + 1].abs() > c0.abs() {
            u0[i] = sub[i + 1];
            u1[i] = diag[i + 1];
            u2[i] = sup[i + 1];
            ur[i] = rhs[i + 1];
            e0 = c0;
            e1 = c1;
            e2 = 0.0;
            er = cr;
        } else {
            u0[i] = c0;
            u1[i] = c1;
            u2[i] = 0.0;
            ur[i] = cr;
            e0 = sub[i + 1];
            e1 = diag[i + 1];
            e2 = sup[i + 1];
            er = rhs[i + 1];
        }
        let f = e0 / u0[i];
        c0 = e1 - f * u1[i];
        c1 = e2 - f * u2[i];
        cr = er - f * ur[i];
    }
    let mut s = vec![0.0; n];
    s[n - 1] = cr / c0;
    for i in (0..(n - 1)).rev() {
        let t2 = if i + 2 < n { u2[i] * s[i + 2] } else { 0.0 };
        s[i] = (ur[i] - u1[i] * s[i + 1] - t2) / u0[i];
    }

    for i in 0..(n - 1) {
        out_v[i + 1] = out_v[i]
            + 0.5 * (ys[i] + ys[i + 1]) * h[i]
            + (s[i] - s[i + 1]) * h[i] * h[i] / 12.0;
    }
    out_v
}

fn interp_sorted(x: f64, xp: &[f64], fp: &[f64]) -> f64 {
    if xp.is_empty() {
        return 0.0;
    }
    if x <= xp[0] {
        return fp[0];
    }
    let last = xp.len() - 1;
    if x >= xp[last] {
        return fp[last];
    }
    let idx = xp.partition_point(|&v| v <= x).saturating_sub(1).min(last - 1);
    let t = (x - xp[idx]) / (xp[idx + 1] - xp[idx]);
    fp[idx] + t * (fp[idx + 1] - fp[idx])
}

fn gradient_1d(y: &[f64], h: f64) -> Vec<f64> {
    let m = y.len();
    let mut g = vec![0.0; m];
    if m < 2 {
        return g;
    }
    g[0] = (y[1] - y[0]) / h;
    for i in 1..(m - 1) {
        g[i] = (y[i + 1] - y[i - 1]) / (2.0 * h);
    }
    g[m - 1] = (y[m - 1] - y[m - 2]) / h;
    g
}

struct Strip {
    n: usize,
    h: f64,
    tl: f64,
    tr: f64,
    w: Vec<f64>,
    wc: Vec<f64>,
    side: Vec<f64>,
}

const P_CAP: f64 = 4.0 * (8.99 * PI) * (8.99 * PI);

impl Strip {
    fn new(n: usize, tl: f64, tr: f64, jc: usize) -> Self {
        let h = 1.0 / (n as f64);
        let mut w = vec![h; n + 1];
        w[0] = h / 2.0;
        w[n] = h / 2.0;
        let mut wc = vec![0.0; n + 1];
        for i in 0..=jc {
            wc[i] = h;
        }
        wc[0] = h / 2.0;
        wc[jc] = h / 2.0;
        let mut side = vec![0.0; n + 1];
        side[jc] = 0.5;
        for i in (jc + 1)..=n {
            side[i] = 1.0;
        }
        Self { n, h, tl, tr, w, wc, side }
    }

    fn residual(&self, z: &[f64], d: f64, lam: f64) -> Vec<f64> {
        let n = self.n;
        let inv_h2 = 1.0 / (self.h * self.h);
        let p = z[n + 1];
        let v = z[n + 2];
        let f = z[n + 3];
        let mut r = vec![0.0; n + 4];
        r[0] = z[0] - self.tl;
        r[n] = z[n] - self.tr;
        let mut sum_w_1mc = 0.0;
        let mut sum_ws = 0.0;
        let mut sum_wcs = 0.0;
        for i in 0..=n {
            let (si, ci) = z[i].sin_cos();
            let sh = (0.5 * z[i]).sin();
            sum_w_1mc += self.w[i] * (2.0 * sh * sh);
            sum_ws += self.w[i] * si;
            sum_wcs += self.wc[i] * si;
            if i > 0 && i < n {
                let vv = v - f * self.side[i];
                r[i] = (z[i + 1] - 2.0 * z[i] + z[i - 1]) * inv_h2 - p * si + vv * ci;
            }
        }
        r[n + 1] = (1.0 - lam) - sum_w_1mc;
        r[n + 2] = sum_ws;
        r[n + 3] = sum_wcs - d;
        r
    }

    fn energy(&self, z: &[f64]) -> f64 {
        let mut s = 0.0;
        for i in 0..self.n {
            let dth = (z[i + 1] - z[i]) / self.h;
            s += dth * dth;
        }
        0.5 * s * self.h
    }

    fn solve_jac_step(&self, z: &[f64], rhs: &[f64], rest_mode: bool) -> Result<Vec<f64>, String> {
        let n = self.n;
        let inv_h2 = 1.0 / (self.h * self.h);
        let p = z[n + 1];
        let v = z[n + 2];
        let f = z[n + 3];

        let mut sub = vec![0.0; n];
        let mut diag = vec![0.0; n];
        let mut sup = vec![0.0; n];
        let mut b_cols = vec![[0.0; 3]; n];

        diag[0] = inv_h2;
        let mut rhs_scaled = rhs[..n].to_vec();
        rhs_scaled[0] *= inv_h2;
        for j in 1..n {
            let (sj, cj) = z[j].sin_cos();
            let vv = v - f * self.side[j];
            sub[j] = inv_h2;
            diag[j] = -2.0 * inv_h2 - p * cj - vv * sj;
            sup[j] = inv_h2;
            b_cols[j] = if rest_mode {
                [-sj, cj, 0.0]
            } else {
                [-sj, cj, -self.side[j] * cj]
            };
        }

        let m = n + 4;
        let mut bot = vec![vec![0.0; m]; 4];
        bot[0][n] = 1.0;
        for k in 0..=n {
            let (sk, ck) = z[k].sin_cos();
            bot[1][k] = -self.w[k] * sk;
            bot[2][k] = self.w[k] * ck;
            bot[3][k] = self.wc[k] * ck;
        }
        if rest_mode {
            bot[3][n + 3] = -1.0;
        }
        let bot_rhs = vec![rhs[n], rhs[n + 1], rhs[n + 2], rhs[n + 3]];

        solve_bordered_tridiag::<3>(n, &sub, &diag, &sup, &b_cols, &rhs_scaled, bot, bot_rhs)
    }

    fn solve_cont_step(&self, u: &[f64], last_row: &[f64], rhs: &[f64]) -> Result<Vec<f64>, String> {
        let n = self.n;
        let inv_h2 = 1.0 / (self.h * self.h);
        let p = u[n + 1];
        let v = u[n + 2];
        let f = u[n + 3];

        let mut sub = vec![0.0; n];
        let mut diag = vec![0.0; n];
        let mut sup = vec![0.0; n];
        let mut b_cols = vec![[0.0; 4]; n];

        diag[0] = inv_h2;
        let mut rhs_scaled = rhs[..n].to_vec();
        rhs_scaled[0] *= inv_h2;
        for j in 1..n {
            let (sj, cj) = u[j].sin_cos();
            let vv = v - f * self.side[j];
            sub[j] = inv_h2;
            diag[j] = -2.0 * inv_h2 - p * cj - vv * sj;
            sup[j] = inv_h2;
            b_cols[j] = [-sj, cj, -self.side[j] * cj, 0.0];
        }

        let m = n + 5;
        let mut bot = vec![vec![0.0; m]; 5];
        bot[0][n] = 1.0;
        for k in 0..=n {
            let (sk, ck) = u[k].sin_cos();
            bot[1][k] = -self.w[k] * sk;
            bot[2][k] = self.w[k] * ck;
            bot[3][k] = self.wc[k] * ck;
        }
        bot[3][n + 4] = -1.0;
        bot[4].copy_from_slice(last_row);
        let bot_rhs = vec![rhs[n], rhs[n + 1], rhs[n + 2], rhs[n + 3], rhs[n + 4]];

        solve_bordered_tridiag::<4>(n, &sub, &diag, &sup, &b_cols, &rhs_scaled, bot, bot_rhs)
    }

    fn solve_at(&self, mut z: Vec<f64>, d: f64, lam: f64) -> (Vec<f64>, bool) {
        let mut best = f64::INFINITY;
        for _ in 0..60 {
            let r = self.residual(&z, d, lam);
            let dz = match self.solve_jac_step(&z, &r, false) {
                Ok(v) => v,
                Err(_) => return (z, false),
            };
            let mut max_dz = 0.0f64;
            let mut max_z = 1.0f64;
            for i in 0..z.len() {
                z[i] -= dz[i];
                max_dz = max_dz.max(dz[i].abs());
                max_z = max_z.max(z[i].abs());
            }
            if max_dz < 1e-11 * max_z {
                return (z, true);
            }
            best = max_dz;
        }
        let max_z = z.iter().fold(1.0f64, |acc, &v| acc.max(v.abs()));
        (z, best < 1e-9 * max_z)
    }

    fn solve_at_rest(&self, z: &[f64], lam: f64) -> (Vec<f64>, bool) {
        let n = self.n;
        let d0: f64 = self.wc.iter().enumerate().map(|(i, &wci)| wci * z[i].sin()).sum();
        let mut y = Vec::with_capacity(n + 4);
        y.extend_from_slice(&z[..n + 3]);
        y.push(d0);

        let mut zz = vec![0.0; n + 4];
        for _ in 0..60 {
            zz[..n + 3].copy_from_slice(&y[..n + 3]);
            zz[n + 3] = 0.0;
            let r = self.residual(&zz, y[n + 3], lam);
            let dy = match self.solve_jac_step(&zz, &r, true) {
                Ok(v) => v,
                Err(_) => return (z.to_vec(), false),
            };
            let mut max_dy = 0.0f64;
            let mut max_y = 1.0f64;
            for i in 0..y.len() {
                y[i] -= dy[i];
                max_dy = max_dy.max(dy[i].abs());
                max_y = max_y.max(y[i].abs());
            }
            if max_dy < 1e-11 * max_y {
                let mut res_z = Vec::with_capacity(n + 4);
                res_z.extend_from_slice(&y[..n + 3]);
                res_z.push(0.0);
                return (res_z, true);
            }
        }
        (z.to_vec(), false)
    }

    fn branch(
        &self,
        u0: &[f64],
        direction: f64,
        lam: f64,
        dmax: f64,
        stop_at: Option<f64>,
        f_cap: Option<f64>,
    ) -> (Vec<Vec<f64>>, BranchEnd) {
        let n = self.n;
        let ang = (4.0 * (1.0 - lam))
            .sqrt()
            .max(self.tl.abs())
            .max(self.tr.abs())
            .max(1e-3);
        let fsc = 800.0;
        let mut weights = vec![1.0 / (((n + 1) as f64) * ang * ang); n + 1];
        weights.push(1.0 / (fsc * fsc));
        weights.push(1.0 / (fsc * fsc));
        weights.push(1.0 / (fsc * fsc));
        weights.push(1.0 / (dmax * dmax));

        let tangent = |u_cur: &[f64], t_prev: &[f64]| -> Result<Vec<f64>, String> {
            let last_row: Vec<f64> = weights.iter().zip(t_prev).map(|(&wi, &ti)| wi * ti).collect();
            let mut rhs = vec![0.0; n + 5];
            rhs[n + 4] = 1.0;
            let mut tt = self.solve_cont_step(u_cur, &last_row, &rhs)?;
            let norm = tt.iter().zip(&weights).map(|(&ti, &wi)| wi * ti * ti).sum::<f64>().sqrt();
            for ti in &mut tt {
                *ti /= norm;
            }
            Ok(tt)
        };

        let mut t = vec![0.0; n + 5];
        t[n + 4] = direction;
        t = match tangent(u0, &t) {
            Ok(v) => v,
            Err(_) => {
                return (
                    vec![u0.to_vec()],
                    BranchEnd {
                        reason: "continuation failed (tangent failed)".into(),
                        d_over_l: u0[n + 4],
                        force: u0[n + 3],
                        axial_force: -u0[n + 1],
                    },
                );
            }
        };
        if t[n + 4] * direction < 0.0 {
            for ti in &mut t {
                *ti = -*ti;
            }
        }

        let mut u = u0.to_vec();
        let mut step = 0.005;
        let step_max = 0.01;
        let mut path = vec![u.clone()];
        let mut reason = "step limit (4000 steps)".to_string();

        for _ in 0..4000 {
            if u[n + 4].abs() > dmax {
                reason = "deflection limit".into();
                break;
            }
            if let Some(sa) = stop_at
                && path.len() > 2
                && (u[n + 4] - sa) * direction >= 0.0
            {
                reason = "margin reached".into();
                break;
            }
            if let Some(fc) = f_cap
                && u[n + 3].abs() > fc
            {
                reason = "force cap reached".into();
                break;
            }
            if u[n + 1].abs() > P_CAP {
                reason = if u[n + 1] > 0.0 {
                    "nearly taut: tension above the cap".into()
                } else {
                    "axial compression above the cap".into()
                };
                break;
            }

            let pred: Vec<f64> = u.iter().zip(&t).map(|(&ui, &ti)| ui + step * ti).collect();
            let mut v_cur = pred.clone();
            let wt: Vec<f64> = weights.iter().zip(&t).map(|(&wi, &ti)| wi * ti).collect();
            let mut ok_step = false;
            let mut its = 0usize;
            for it in 1..25 {
                its = it;
                let mut r = self.residual(&v_cur[..n + 4], v_cur[n + 4], lam);
                let dot: f64 = wt.iter().zip(&v_cur).zip(&pred).map(|((&wti, &vi), &pi)| wti * (vi - pi)).sum();
                r.push(dot);
                let dv = match self.solve_cont_step(&v_cur, &wt, &r) {
                    Ok(v) => v,
                    Err(_) => break,
                };
                let mut max_dv = 0.0f64;
                let mut max_v = 1.0f64;
                for i in 0..v_cur.len() {
                    v_cur[i] -= dv[i];
                    max_dv = max_dv.max(dv[i].abs());
                    max_v = max_v.max(v_cur[i].abs());
                }
                if max_dv < 1e-12 * max_v {
                    ok_step = true;
                    break;
                }
            }
            if !ok_step {
                step /= 2.0;
                if step < 1e-7 {
                    reason = "continuation failed (step too small)".into();
                    break;
                }
                continue;
            }
            if (v_cur[n + 4] - u[n + 4]) * direction <= 0.0 {
                if step > 1e-5 {
                    step /= 4.0;
                    continue;
                }
                reason = "fold: the deflection turns back here".into();
                break;
            }
            let mut tn = match tangent(&v_cur, &t) {
                Ok(v) => v,
                Err(_) => {
                    reason = "continuation failed (tangent failed)".into();
                    break;
                }
            };
            let align: f64 = weights.iter().zip(&tn).zip(&t).map(|((&wi, &tni), &ti)| wi * tni * ti).sum();
            if align < 0.0 {
                for ti in &mut tn {
                    *ti = -*ti;
                }
            }
            u = v_cur;
            t = tn;
            path.push(u.clone());
            step = (step * if its <= 4 { 1.4 } else { 0.8 }).min(step_max);
        }

        let end = BranchEnd {
            reason,
            d_over_l: u[n + 4],
            force: u[n + 3],
            axial_force: -u[n + 1],
        };
        (path, end)
    }

    fn stability(&self, z: &[f64]) -> (f64, usize, Vec<f64>) {
        let n = self.n;
        let m = n - 1;
        let inv_h2 = 1.0 / (self.h * self.h);
        let p = z[n + 1];
        let v = z[n + 2];
        let f = z[n + 3];

        // S = -A[1..N, 1..N] (symmetric tridiagonal m x m)
        let mut s_mat = vec![0.0; m * m];
        let mut g0 = vec![0.0; m];
        let mut g1 = vec![0.0; m];
        for i in 0..m {
            let j = i + 1;
            let (sj, cj) = z[j].sin_cos();
            let vv = v - f * self.side[j];
            s_mat[i * m + i] = 2.0 * inv_h2 + p * cj + vv * sj;
            if i + 1 < m {
                s_mat[i * m + (i + 1)] = -inv_h2;
                s_mat[(i + 1) * m + i] = -inv_h2;
            }
            g0[i] = -self.w[j] * sj;
            g1[i] = self.w[j] * cj;
        }

        // First Householder reflection on g0
        let (u1, b1) = householder_vec(&g0);
        if b1 != 0.0 {
            let dot: f64 = u1.iter().zip(&g1).map(|(&a, &b)| a * b).sum();
            for i in 0..m {
                g1[i] -= b1 * dot * u1[i];
            }
            apply_sym_householder(&mut s_mat, m, 0, &u1, b1);
        }
        // Second Householder reflection on g1[1..m]
        let (u2, b2) = householder_vec(&g1[1..]);
        if b2 != 0.0 {
            apply_sym_householder(&mut s_mat, m, 1, &u2, b2);
        }

        // Extract (m - 2) x (m - 2) projected Hessian Z^T S Z
        let q = m - 2;
        let mut red = vec![0.0; q * q];
        for i in 0..q {
            for j in 0..q {
                red[i * q + j] = 0.5 * (s_mat[(i + 2) * m + (j + 2)] + s_mat[(j + 2) * m + (i + 2)]);
            }
        }

        let (td, te) = tridiagonalize(&mut red, q);
        let ev = symmetric_tridiag_eigvals(td, te);
        let scale = 1.0f64.max(z[n + 1].abs());
        let neg = ev.iter().filter(|&&x| x < -1e-8 * scale).count();
        let top3 = ev.iter().take(3).copied().collect();
        (ev[0], neg, top3)
    }

    fn inflections(&self, z: &[f64]) -> usize {
        let mut cv = Vec::with_capacity(self.n);
        let mut max_cv = 1e-12f64;
        for i in 0..self.n {
            let c = (z[i + 1] - z[i]) / self.h;
            max_cv = max_cv.max(c.abs());
            cv.push(c);
        }
        let thresh = 1e-3 * max_cv;
        let mut prev_sign = 0i8;
        let mut count = 0usize;
        for c in cv {
            if c.abs() > thresh {
                let sg = if c > 0.0 { 1 } else { -1 };
                if prev_sign != 0 && sg != prev_sign {
                    count += 1;
                }
                prev_sign = sg;
            }
        }
        count
    }

    fn guess(&self, delta: f64, sign: f64, shape: usize) -> Vec<f64> {
        let n = self.n;
        let mut lin = vec![0.0; n + 1];
        let mut m = vec![0.0; n + 1];
        for i in 0..=n {
            let xi = (i as f64) / (n as f64);
            lin[i] = self.tl * (1.0 - xi) + self.tr * xi
                - 0.5 * (self.tl + self.tr) * (PI / 2.0) * (PI * xi).sin();
            m[i] = if shape == 1 {
                (2.0 * PI * xi).sin()
            } else {
                let k = 8.986818916;
                (k * (xi - 0.5)).cos() - (k / 2.0).cos()
            };
        }
        let a2: f64 = 0.5 * self.w.iter().zip(&m).map(|(&wi, &mi)| wi * mi * mi).sum::<f64>();
        let a1: f64 = self.w.iter().zip(&lin).zip(&m).map(|((&wi, &li), &mi)| wi * li * mi).sum();
        let a0: f64 = 0.5 * self.w.iter().zip(&lin).map(|(&wi, &li)| wi * li * li).sum::<f64>() - delta;
        let disc = a1 * a1 - 4.0 * a2 * a0;
        let cm = if disc > 0.0 {
            let r1 = (-a1 - disc.sqrt()) / (2.0 * a2);
            let r2 = (-a1 + disc.sqrt()) / (2.0 * a2);
            let (lo, hi) = if r1 <= r2 { (r1, r2) } else { (r2, r1) };
            if sign > 0.0 { hi } else { lo }
        } else {
            0.0
        };
        let mut z = Vec::with_capacity(n + 4);
        for i in 0..=n {
            z.push(lin[i] + cm * m[i]);
        }
        let p0 = if shape == 1 {
            -(4.0 * PI * PI)
        } else {
            -(8.986818916 * 8.986818916)
        };
        z.push(p0);
        z.push(0.0);
        z.push(0.0);
        z
    }
}

#[derive(Clone)]
struct BranchEnd {
    reason: String,
    d_over_l: f64,
    force: f64,
    axial_force: f64,
}

impl BranchEnd {
    fn to_json(&self, lf: Option<f64>, f_n: Option<f64>) -> Value {
        let mut m = Map::new();
        m.insert("reason".into(), json!(self.reason));
        m.insert("d_over_L".into(), finite_json(self.d_over_l));
        m.insert("force".into(), finite_json(self.force));
        m.insert("axial_force".into(), finite_json(self.axial_force));
        if let (Some(l), Some(fn_scale)) = (lf, f_n) {
            m.insert("deflection_mm".into(), finite_json(self.d_over_l * l * 1000.0));
            m.insert("force_N".into(), finite_json(self.force * fn_scale));
        }
        Value::Object(m)
    }
}

fn add_oriented_box(
    m: &mut Mesh,
    edges: Option<&mut Vec<[f32; 3]>>,
    center: [f32; 3],
    axes: [[f32; 3]; 3],
    half: [f32; 3],
    col: Rgb,
) {
    let pt = |sx: f32, sy: f32, sz: f32| -> [f32; 3] {
        [
            center[0] + sx * half[0] * axes[0][0] + sy * half[1] * axes[1][0] + sz * half[2] * axes[2][0],
            center[1] + sx * half[0] * axes[0][1] + sy * half[1] * axes[1][1] + sz * half[2] * axes[2][1],
            center[2] + sx * half[0] * axes[0][2] + sy * half[1] * axes[1][2] + sz * half[2] * axes[2][2],
        ]
    };
    let v = [
        pt(-1.0, -1.0, -1.0), pt(1.0, -1.0, -1.0), pt(1.0, 1.0, -1.0), pt(-1.0, 1.0, -1.0),
        pt(-1.0, -1.0, 1.0), pt(1.0, -1.0, 1.0), pt(1.0, 1.0, 1.0), pt(-1.0, 1.0, 1.0),
    ];
    let c = [col; 4];
    m.quad([v[4], v[5], v[6], v[7]], c);
    m.quad([v[3], v[2], v[1], v[0]], c);
    m.quad([v[0], v[1], v[5], v[4]], c);
    m.quad([v[2], v[3], v[7], v[6]], c);
    m.quad([v[1], v[2], v[6], v[5]], c);
    m.quad([v[3], v[0], v[4], v[7]], c);
    if let Some(ev) = edges {
        for &(i, j) in &[
            (0, 1), (1, 2), (2, 3), (3, 0),
            (4, 5), (5, 6), (6, 7), (7, 4),
            (0, 4), (1, 5), (2, 6), (3, 7),
        ] {
            ev.push(v[i]);
            ev.push(v[j]);
        }
    }
}

fn add_capped_cylinder(m: &mut Mesh, a: [f32; 3], b: [f32; 3], r: f32, col: Rgb, segs: u32) {
    bench_scene::cylinder(m, a, b, r, col, segs);
    let dx = b[0] - a[0];
    let dy = b[1] - a[1];
    let dz = b[2] - a[2];
    let ln = (dx * dx + dy * dy + dz * dz).sqrt();
    if ln == 0.0 {
        return;
    }
    let ax = [dx / ln, dy / ln, dz / ln];
    let helper = if ax[0].abs() < 0.9 { [1.0, 0.0, 0.0] } else { [0.0, 1.0, 0.0] };
    let ux = ax[1] * helper[2] - ax[2] * helper[1];
    let uy = ax[2] * helper[0] - ax[0] * helper[2];
    let uz = ax[0] * helper[1] - ax[1] * helper[0];
    let ul = (ux * ux + uy * uy + uz * uz).sqrt();
    let u = [ux / ul, uy / ul, uz / ul];
    let v = [
        ax[1] * u[2] - ax[2] * u[1],
        ax[2] * u[0] - ax[0] * u[2],
        ax[0] * u[1] - ax[1] * u[0],
    ];
    let segs = segs.max(3);
    let ring_pt = |base: [f32; 3], j: u32| -> [f32; 3] {
        let t = 2.0 * std::f32::consts::PI * (j as f32) / (segs as f32);
        let (st, ct) = t.sin_cos();
        [
            base[0] + r * (u[0] * ct + v[0] * st),
            base[1] + r * (u[1] * ct + v[1] * st),
            base[2] + r * (u[2] * ct + v[2] * st),
        ]
    };
    for j in 0..segs {
        m.tri([a, ring_pt(a, j + 1), ring_pt(a, j)], [col; 3]);
        m.tri([b, ring_pt(b, j), ring_pt(b, j + 1)], [col; 3]);
    }
}

fn main() {
    let req = Request::read();
    let config = req.str("config").unwrap_or("bidirectional");
    let alpha = req.f64("alpha_deg").unwrap_or(5.0);
    let beta = req.f64("beta_deg").unwrap_or(0.0);
    let (tl, tr) = match config {
        "bidirectional" => (alpha + beta, alpha - beta),
        "unidirectional" => (alpha + beta, -(alpha - beta)),
        "angles" => (
            req.f64("theta_left_deg").unwrap_or(0.0),
            req.f64("theta_right_deg").unwrap_or(0.0),
        ),
        _ => fail(&format!("config must be bidirectional, unidirectional or angles, not '{config}'"), None),
    };
    let eps = req.f64("imperfection_deg").unwrap_or(0.01);
    let tl_rad = (tl + eps).to_radians();
    let tr_rad = (tr + eps).to_radians();
    let deltas: Vec<f64> = req
        .inputs
        .get("precompressions")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_f64).collect())
        .unwrap_or_else(|| vec![0.01]);
    let load_at = req.f64("load_at").unwrap_or(0.5);
    let margin_rel = req.f64("margin").unwrap_or(0.5);
    let margin_abs = req.f64("margin_d_over_L");
    let force_cap = req.f64("force_cap");
    let mut n = req
        .inputs
        .get("nodes")
        .and_then(|v| v.as_u64().or_else(|| v.as_f64().map(|f| f as u64)))
        .unwrap_or(400) as usize;
    n -= n % 2;

    let mut ei_opt = req.f64("EI_Nm2");
    let lm_opt = req.f64("length_m").filter(|&v| v != 0.0);
    let mass_opt = req.f64("mass_kg").filter(|&v| v != 0.0);
    let e_mod = req.f64("E_Pa").filter(|&v| v != 0.0);
    let thick = req.f64("thickness_m").filter(|&v| v != 0.0);
    let width = req.f64("width_m").filter(|&v| v != 0.0);
    if ei_opt.is_none()
        && let (Some(e), Some(t), Some(w)) = (e_mod, thick, width)
    {
        ei_opt = Some(e * w * t.powi(3) / 12.0);
    }
    let ei_active = ei_opt.filter(|&v| v != 0.0);

    if !(margin_rel > 0.0) || margin_abs.is_some_and(|m| !(m > 0.0)) {
        fail(
            "margin (a fraction of the rest deflection) and margin_d_over_L must be positive",
            Some("e.g. margin=0.5"),
        );
    }
    if !deltas.iter().all(|&d| d > 0.0 && d < 0.5) {
        fail("each precompression dl/L must be between 0 and 0.5", None);
    }
    let jc = (load_at * (n as f64)).round() as usize;
    if !(jc > 0 && jc < n) {
        fail("load_at must be inside the strip", None);
    }

    let strip = Strip::new(n, tl_rad, tr_rad, jc);

    let mut cases_map = Map::new();
    let mut all_states: Vec<Value> = Vec::new();
    let mut curves: Vec<(f64, Vec<f64>, Vec<f64>, Vec<f64>)> = Vec::new();
    let mut shapes: Vec<(f64, Vec<Vec<f64>>)> = Vec::new();

    for &delta in &deltas {
        let lam = 1.0 - delta;
        let rise = (2.0 / PI) * delta.sqrt() + tl_rad.abs() + tr_rad.abs();

        struct FoundState {
            d: f64,
            u: f64,
            z: Vec<f64>,
            mode: usize,
        }
        let mut found: Vec<FoundState> = Vec::new();
        for &(sign, shape) in &[(1.0, 1usize), (-1.0, 1usize), (1.0, 2usize)] {
            let g = strip.guess(delta, sign, shape);
            let (z, ok) = strip.solve_at_rest(&g, lam);
            if !ok {
                continue;
            }
            let dd: f64 = strip.wc.iter().enumerate().map(|(i, &wci)| wci * z[i].sin()).sum();
            let uu = strip.energy(&z);
            if found
                .iter()
                .any(|f_| (dd - f_.d).abs() < 1e-6 * rise.max(1.0) && (uu - f_.u).abs() < 1e-9)
            {
                continue;
            }
            found.push(FoundState { d: dd, u: uu, z, mode: shape });
        }
        found.sort_by(|a, b| a.d.total_cmp(&b.d));

        struct StateInfo {
            d_over_l: f64,
            energy: f64,
            stiffness: f64,
            stable: bool,
            axial_force: f64,
            max_curvature: f64,
            curvature_per_deflection: f64,
            stability_eigenvalue: f64,
            unstable_directions: usize,
            lowest_eigenvalues: Vec<f64>,
            push_stiffness_positive: bool,
            stable_by_old_test: bool,
            inflections: usize,
            slope_at_load_deg: f64,
            found_from: &'static str,
            energy_above_lower: Option<f64>,
            z: Vec<f64>,
        }

        let mut states: Vec<StateInfo> = Vec::new();
        for f_ in found {
            let hd = 1e-7;
            let (zp, okp) = strip.solve_at(f_.z.clone(), f_.d + hd, lam);
            let (zm, okm) = strip.solve_at(f_.z.clone(), f_.d - hd, lam);
            let k = if okp && okm {
                (zp[n + 3] - zm[n + 3]) / (2.0 * hd)
            } else {
                f64::NAN
            };
            let (ev, neg, ev3) = strip.stability(&f_.z);
            let stable = ev > 0.0 && neg == 0;
            let old = f_.mode == 1 && k > 0.0;
            let curv = gradient_1d(&f_.z[..=n], strip.h);
            let max_curv = curv.iter().fold(0.0f64, |acc, &v| acc.max(v.abs()));
            let max_dcurv = if okp && okm {
                let gp = gradient_1d(&zp[..=n], strip.h);
                let gm = gradient_1d(&zm[..=n], strip.h);
                gp.iter()
                    .zip(&gm)
                    .fold(0.0f64, |acc, (&a, &b)| acc.max(((a - b) / (2.0 * hd)).abs()))
            } else {
                f64::NAN
            };
            states.push(StateInfo {
                d_over_l: f_.d,
                energy: f_.u,
                stiffness: k,
                stable,
                axial_force: -f_.z[n + 1],
                max_curvature: max_curv,
                curvature_per_deflection: max_dcurv,
                stability_eigenvalue: ev,
                unstable_directions: neg,
                lowest_eigenvalues: ev3,
                push_stiffness_positive: k > 0.0,
                stable_by_old_test: old,
                inflections: strip.inflections(&f_.z),
                slope_at_load_deg: f_.z[jc].to_degrees(),
                found_from: if f_.mode == 1 {
                    "first-mode guess"
                } else {
                    "antisymmetric (S) guess"
                },
                energy_above_lower: None,
                z: f_.z,
            });
        }

        let stable_idx: Vec<usize> = states
            .iter()
            .enumerate()
            .filter_map(|(i, s)| s.stable.then_some(i))
            .collect();

        let mut c = Map::new();
        c.insert("precompression".into(), json!(delta));
        c.insert("theta_left_deg".into(), json!(tl));
        c.insert("theta_right_deg".into(), json!(tr));
        c.insert("states".into(), Value::Null);
        c.insert("stable_count".into(), json!(stable_idx.len()));
        c.insert("bistable".into(), json!(stable_idx.len() >= 2));
        c.insert("push_up_snap_force".into(), Value::Null);
        c.insert("push_down_snap_force".into(), Value::Null);
        c.insert("path_points".into(), json!(0));

        let disagree: Vec<usize> = states
            .iter()
            .enumerate()
            .filter_map(|(i, s)| (s.stable != s.stable_by_old_test).then_some(i))
            .collect();
        if !disagree.is_empty() {
            c.insert("stability_tests_disagree_on_states".into(), json!(disagree));
        }

        let dmax = 1.6 * rise;
        let mut path: Vec<Vec<f64>> = Vec::new();
        let mut ends_opt: Option<(BranchEnd, BranchEnd)> = None;
        if !stable_idx.is_empty() {
            let lo = &states[*stable_idx.first().unwrap()];
            let hi = &states[*stable_idx.last().unwrap()];
            let m_lo = margin_abs.unwrap_or_else(|| margin_rel * lo.d_over_l.abs().max(1e-6));
            let m_hi = margin_abs.unwrap_or_else(|| margin_rel * hi.d_over_l.abs().max(1e-6));
            c.insert("margin_d_over_L".into(), json!([m_lo, m_hi]));
            let mut u0 = lo.z.clone();
            u0.push(lo.d_over_l);
            let cap_lo = force_cap.unwrap_or_else(|| 5.0 * lo.stiffness.abs() * m_lo);
            let cap_hi = force_cap.unwrap_or_else(|| 5.0 * hi.stiffness.abs() * m_hi);
            c.insert("force_cap".into(), json!([cap_lo, cap_hi]));
            let (mut down, end_dn) = strip.branch(&u0, -1.0, lam, dmax, Some(lo.d_over_l - m_lo), Some(cap_lo));
            let (up, end_up) = strip.branch(&u0, 1.0, lam, dmax, Some(hi.d_over_l + m_hi), Some(cap_hi));
            down.reverse();
            path = down;
            if up.len() > 1 {
                path.extend_from_slice(&up[1..]);
            }
            ends_opt = Some((end_dn, end_up));
        }

        let ds: Vec<f64> = path.iter().map(|p| p[n + 4]).collect();
        let fs: Vec<f64> = path.iter().map(|p| p[n + 3]).collect();
        let us: Vec<f64> = path.iter().map(|p| strip.energy(&p[..n + 4])).collect();
        c.insert("path_points".into(), json!(path.len()));

        let si_scales = match (ei_active, lm_opt) {
            (Some(eif), Some(lf)) => Some((eif, lf, eif / (lf * lf), eif / lf)),
            _ => None,
        };

        if !path.is_empty() {
            let (end_dn, end_up) = ends_opt.as_ref().unwrap();
            let lo = &states[*stable_idx.first().unwrap()];
            let hi = &states[*stable_idx.last().unwrap()];
            let on: Vec<usize> = states
                .iter()
                .enumerate()
                .filter_map(|(i, s)| {
                    (s.stable && ds[0] - 1e-12 <= s.d_over_l && s.d_over_l <= ds[ds.len() - 1] + 1e-12).then_some(i)
                })
                .collect();
            let beyond_lo = lo.d_over_l - ds[0];
            let beyond_hi = ds[ds.len() - 1] - hi.d_over_l;
            let reached_hi = ds[ds.len() - 1] >= hi.d_over_l - 1e-12;

            let integ = cubic_spline_antiderivative(&ds, &fs);
            let u_min = us.iter().copied().fold(f64::INFINITY, f64::min);
            let u_max = us.iter().copied().fold(f64::NEG_INFINITY, f64::max);
            let span_u = (u_max - u_min).max(1e-300);
            let mut max_err = 0.0f64;
            for i in 0..us.len() {
                max_err = max_err.max((us[i] - us[0] - integ[i]).abs());
            }
            let energy_vs_force = max_err / span_u;

            let a = (-ds[0]).min(ds[ds.len() - 1]);
            let oddness = if a > 0.0 {
                let max_f = fs.iter().fold(1e-300f64, |acc, &v| acc.max(v.abs()));
                let mut max_odd = 0.0f64;
                for k in 0..=200 {
                    let g = a * (k as f64) / 200.0;
                    let fp = interp_sorted(g, &ds, &fs);
                    let fm = interp_sorted(-g, &ds, &fs);
                    max_odd = max_odd.max((fp + fm).abs());
                }
                Some(max_odd / max_f)
            } else {
                None
            };

            let (lf_opt, fn_opt) = match si_scales {
                Some((_, lf, fn_s, _)) => (Some(lf), Some(fn_s)),
                None => (None, None),
            };
            let mut cv = Map::new();
            cv.insert("from_d_over_L".into(), finite_json(ds[0]));
            cv.insert("to_d_over_L".into(), finite_json(ds[ds.len() - 1]));
            cv.insert("points".into(), json!(path.len()));
            cv.insert("end_below".into(), end_dn.to_json(lf_opt, fn_opt));
            cv.insert("end_above".into(), end_up.to_json(lf_opt, fn_opt));
            cv.insert("stable_states_on_path".into(), json!(on));
            cv.insert("beyond_lower_state_d_over_L".into(), finite_json(beyond_lo));
            cv.insert("beyond_upper_state_d_over_L".into(), finite_json(beyond_hi));
            cv.insert("reaches_margin_below".into(), json!(end_dn.reason == "margin reached"));
            cv.insert("reaches_margin_above".into(), json!(end_up.reason == "margin reached"));
            cv.insert("reaches_upper_state".into(), json!(reached_hi));
            cv.insert("energy_vs_force_integral".into(), finite_json(energy_vs_force));
            cv.insert(
                "oddness_mismatch".into(),
                oddness.map(finite_json).unwrap_or(Value::Null),
            );
            if let Some((_, lf, _, _)) = si_scales {
                cv.insert("from_m".into(), finite_json(ds[0] * lf));
                cv.insert("to_m".into(), finite_json(ds[ds.len() - 1] * lf));
                cv.insert("beyond_lower_state_mm".into(), finite_json(beyond_lo * lf * 1000.0));
                cv.insert("beyond_upper_state_mm".into(), finite_json(beyond_hi * lf * 1000.0));
                c.insert("curve_beyond_lower_state_mm".into(), finite_json(beyond_lo * lf * 1000.0));
                c.insert("curve_beyond_upper_state_mm".into(), finite_json(beyond_hi * lf * 1000.0));
            }
            c.insert("curve".into(), Value::Object(cv));
            c.insert("curve_from_d_over_L".into(), finite_json(ds[0]));
            c.insert("curve_to_d_over_L".into(), finite_json(ds[ds.len() - 1]));
            c.insert("curve_end_below".into(), json!(end_dn.reason));
            c.insert("curve_end_above".into(), json!(end_up.reason));
        }

        let mut path_saddle_val: Option<Map<String, Value>> = None;
        let mut path_saddle_same: Option<usize> = None;

        if stable_idx.len() >= 2 {
            let lo_idx = *stable_idx.first().unwrap();
            let hi_idx = *stable_idx.last().unwrap();
            let lo_d = states[lo_idx].d_over_l;
            let hi_d = states[hi_idx].d_over_l;
            let lo_u = states[lo_idx].energy;
            let hi_u = states[hi_idx].energy;
            let lo_k = states[lo_idx].stiffness;
            let hi_k = states[hi_idx].stiffness;

            c.insert("lower_state_d_over_L".into(), finite_json(lo_d));
            c.insert("upper_state_d_over_L".into(), finite_json(hi_d));
            c.insert("energy_difference".into(), finite_json(hi_u - lo_u));
            c.insert("stiffness_ratio_upper_to_lower".into(), finite_json(hi_k / lo_k));

            let inside_idx: Vec<usize> = ds
                .iter()
                .enumerate()
                .filter_map(|(i, &d)| (d > lo_d && d < hi_d).then_some(i))
                .collect();
            let covers = !path.is_empty() && ds[0] <= lo_d + 1e-12 && ds[ds.len() - 1] >= hi_d - 1e-12;
            if !covers {
                c.insert(
                    "path_barrier_note".into(),
                    json!("the pushed path does not reach from the lower to the upper state (see curve.end_below and curve.end_above): no snap forces, path saddle or path barrier"),
                );
            }
            if !inside_idx.is_empty() && covers {
                let f_up = inside_idx.iter().map(|&i| fs[i]).fold(f64::NEG_INFINITY, f64::max);
                let f_dn = inside_idx.iter().map(|&i| fs[i]).fold(f64::INFINITY, f64::min);
                c.insert("push_up_snap_force".into(), finite_json(f_up));
                c.insert("push_down_snap_force".into(), finite_json(f_dn));
                if let Some((_, _, fn_s, _)) = si_scales {
                    c.insert("snap_up_force_N".into(), finite_json(f_up * fn_s));
                    c.insert("snap_down_force_N".into(), finite_json(f_dn * fn_s));
                }

                let mut k_top = inside_idx[0];
                for &i in &inside_idx[1..] {
                    if us[i] > us[k_top] {
                        k_top = i;
                    }
                }
                let peak_lo = us[k_top] - lo_u;
                let peak_hi = us[k_top] - hi_u;
                c.insert("curve_energy_peak_above_lower".into(), finite_json(peak_lo));
                c.insert("curve_energy_peak_above_upper".into(), finite_json(peak_hi));

                let (zt, mut okt) = strip.solve_at_rest(&path[k_top][..n + 4], lam);
                if okt {
                    let dt_ = strip.wc.iter().enumerate().map(|(i, &wci)| wci * zt[i].sin()).sum::<f64>();
                    let (_, neg_, _) = strip.stability(&zt);
                    if !(lo_d + 1e-9 < dt_ && dt_ < hi_d - 1e-9 && neg_ >= 1) {
                        okt = false;
                        c.insert(
                            "path_barrier_note".into(),
                            json!(format!(
                                "the refined top of the path (d/L {}, {} unstable directions) is not a saddle between the states: the barrier is the curve's own energy peak, unrefined",
                                fmt_g(dt_),
                                neg_
                            )),
                        );
                    }
                }
                let ut = if okt {
                    let dt = strip.wc.iter().enumerate().map(|(i, &wci)| wci * zt[i].sin()).sum::<f64>();
                    let (ev, neg, ev3) = strip.stability(&zt);
                    let u_zt = strip.energy(&zt);
                    let mut same = None;
                    for (i, s_) in states.iter().enumerate() {
                        let max_th_diff = s_.z[..=n]
                            .iter()
                            .zip(&zt[..=n])
                            .fold(0.0f64, |acc, (&a, &b)| acc.max((a - b).abs()));
                        if (s_.d_over_l - dt).abs() < 1e-6 && max_th_diff < 1e-5 {
                            same = Some(i);
                        }
                    }
                    path_saddle_same = same;
                    let mut top = Map::new();
                    top.insert("d_over_L".into(), finite_json(dt));
                    top.insert("energy".into(), finite_json(u_zt));
                    top.insert("axial_force".into(), finite_json(-zt[n + 1]));
                    top.insert("stability_eigenvalue".into(), finite_json(ev));
                    top.insert("unstable_directions".into(), json!(neg));
                    top.insert("lowest_eigenvalues".into(), json!(ev3));
                    top.insert("inflections".into(), json!(strip.inflections(&zt)));
                    top.insert("slope_at_load_deg".into(), finite_json(zt[jc].to_degrees()));
                    top.insert("refined_from_path_point_at_d_over_L".into(), finite_json(ds[k_top]));
                    top.insert("same_as_state".into(), same.map(|i| json!(i)).unwrap_or(Value::Null));
                    if let Some((_, lf, fn_s, _)) = si_scales {
                        top.insert("deflection_mm".into(), finite_json(dt * lf * 1000.0));
                        top.insert("axial_force_N".into(), finite_json(-zt[n + 1] * fn_s));
                    }
                    c.insert("path_saddle".into(), Value::Object(top.clone()));
                    path_saddle_val = Some(top);
                    u_zt
                } else {
                    c.insert("path_saddle".into(), Value::Null);
                    us[k_top]
                };

                let pb_lo = ut - lo_u;
                let pb_hi = ut - hi_u;
                c.insert("path_barrier_from_lower".into(), finite_json(pb_lo));
                c.insert("path_barrier_from_upper".into(), finite_json(pb_hi));
                c.insert("energy_barrier_from_lower".into(), finite_json(pb_lo));
                c.insert("energy_barrier_from_upper".into(), finite_json(pb_hi));
                if let Some((_, _, _, u_j)) = si_scales {
                    c.insert("path_barrier_from_lower_mJ".into(), finite_json(pb_lo * u_j * 1000.0));
                    c.insert("path_barrier_from_upper_mJ".into(), finite_json(pb_hi * u_j * 1000.0));
                    c.insert("curve_energy_peak_above_lower_mJ".into(), finite_json(peak_lo * u_j * 1000.0));
                    c.insert("energy_barrier_mJ".into(), finite_json(pb_lo * u_j * 1000.0));
                }
            }

            for s_ in &mut states {
                s_.energy_above_lower = Some(s_.energy - lo_u);
            }
            let off_max = states
                .iter()
                .enumerate()
                .filter(|(i, s_)| !s_.stable && path_saddle_same != Some(*i))
                .map(|(_, s_)| s_.energy)
                .reduce(f64::max);
            if let Some(om) = off_max {
                let diff = om - lo_u;
                c.insert("other_state_energy_above_lower".into(), finite_json(diff));
                if let Some((_, _, _, u_j)) = si_scales {
                    c.insert("other_state_energy_above_lower_mJ".into(), finite_json(diff * u_j * 1000.0));
                }
            }

            let s_states: Vec<usize> = states
                .iter()
                .enumerate()
                .filter_map(|(i, s_)| s_.found_from.starts_with("antisymmetric").then_some(i))
                .collect();
            let passes_s = if !s_states.is_empty() && path_saddle_val.is_some() {
                json!(path_saddle_same.is_some_and(|i| s_states.contains(&i)))
            } else {
                Value::Null
            };
            c.insert("pushed_path_passes_s_state".into(), passes_s);

            let sym_d = (hi_d + lo_d).abs() / hi_d.abs().max(lo_d.abs());
            let sym_u = (hi_u - lo_u).abs() / hi_u.max(lo_u);
            let sym_k = (hi_k - lo_k).abs() / hi_k.abs().max(lo_k.abs());
            c.insert("symmetry_mismatch".into(), finite_json(sym_d.max(sym_u).max(sym_k)));
        } else if stable_idx.len() == 1 {
            c.insert("only_state_d_over_L".into(), finite_json(states[stable_idx[0]].d_over_l));
            c.insert("symmetry_mismatch".into(), json!(1.0));
        }

        // Build serialized states array + SI fields
        let mut states_json: Vec<Value> = Vec::with_capacity(states.len());
        let mut last_stable_stiff_nm: Option<f64> = None;
        let mut last_stable_freq_hz: Option<f64> = None;
        let mut max_rest_stress: Option<f64> = None;
        let mut max_stress_per_mm: Option<f64> = None;

        for s_ in &states {
            let mut sm = Map::new();
            sm.insert("d_over_L".into(), finite_json(s_.d_over_l));
            sm.insert("energy".into(), finite_json(s_.energy));
            sm.insert("stiffness".into(), finite_json(s_.stiffness));
            sm.insert("stable".into(), json!(s_.stable));
            sm.insert("axial_force".into(), finite_json(s_.axial_force));
            sm.insert("max_curvature".into(), finite_json(s_.max_curvature));
            sm.insert("curvature_per_deflection".into(), finite_json(s_.curvature_per_deflection));
            sm.insert("stability_eigenvalue".into(), finite_json(s_.stability_eigenvalue));
            sm.insert("unstable_directions".into(), json!(s_.unstable_directions));
            sm.insert("lowest_eigenvalues".into(), json!(s_.lowest_eigenvalues));
            sm.insert("push_stiffness_positive".into(), json!(s_.push_stiffness_positive));
            sm.insert("stable_by_old_test".into(), json!(s_.stable_by_old_test));
            sm.insert("inflections".into(), json!(s_.inflections));
            sm.insert("slope_at_load_deg".into(), finite_json(s_.slope_at_load_deg));
            sm.insert("found_from".into(), json!(s_.found_from));
            if let Some(eal) = s_.energy_above_lower {
                sm.insert("energy_above_lower".into(), finite_json(eal));
            }
            if let Some((eif, lf, fn_s, _)) = si_scales {
                sm.insert("deflection_mm".into(), finite_json(s_.d_over_l * lf * 1000.0));
                sm.insert("axial_force_N".into(), finite_json(s_.axial_force * fn_s));
                let k_nm = s_.stiffness * eif / lf.powi(3);
                sm.insert("stiffness_N_per_m".into(), finite_json(k_nm));
                if s_.stable {
                    last_stable_stiff_nm = Some(k_nm);
                }
                if let Some(m_kg) = mass_opt
                    && s_.stiffness > 0.0
                {
                    let f_hz = (k_nm / m_kg).sqrt() / (2.0 * PI);
                    sm.insert("natural_frequency_Hz".into(), finite_json(f_hz));
                    if s_.stable {
                        last_stable_freq_hz = Some(f_hz);
                    }
                }
                if let (Some(em), Some(tk)) = (e_mod, thick) {
                    let half = em * tk / 2.0;
                    let ms = half * s_.max_curvature / lf / 1e6;
                    let spm = half * s_.curvature_per_deflection / lf / (lf * 1000.0) / 1e6;
                    sm.insert("max_stress_MPa".into(), finite_json(ms));
                    sm.insert("stress_per_mm_MPa".into(), finite_json(spm));
                    if s_.stable {
                        max_rest_stress = Some(max_rest_stress.map_or(ms, |cur| cur.max(ms)));
                        max_stress_per_mm = Some(max_stress_per_mm.map_or(spm, |cur| cur.max(spm)));
                    }
                }
            }
            states_json.push(Value::Object(sm));
        }

        if let Some(k_nm) = last_stable_stiff_nm {
            c.insert("stable_stiffness_N_per_m".into(), finite_json(k_nm));
        }
        if let Some(f_hz) = last_stable_freq_hz {
            c.insert("natural_frequency_Hz".into(), finite_json(f_hz));
        }
        if let Some(ms) = max_rest_stress {
            c.insert("rest_stress_MPa".into(), finite_json(ms));
        }
        if let Some(spm) = max_stress_per_mm {
            c.insert("stress_per_mm_MPa".into(), finite_json(spm));
        }

        let min_eig = states
            .iter()
            .filter(|s_| s_.stable)
            .map(|s_| s_.stability_eigenvalue)
            .reduce(f64::min);
        c.insert(
            "min_stability_eigenvalue_of_stable_states".into(),
            min_eig.map(finite_json).unwrap_or(Value::Null),
        );

        let k_str = case_key(delta);
        for (i, s_val) in states_json.iter().enumerate() {
            let so = s_val.as_object().unwrap();
            all_states.push(json!({
                "case": k_str,
                "index": i,
                "kind": "resting state",
                "d_over_L": so.get("d_over_L").cloned().unwrap_or(Value::Null),
                "deflection_mm": so.get("deflection_mm").cloned().unwrap_or(Value::Null),
                "energy": so.get("energy").cloned().unwrap_or(Value::Null),
                "stability_eigenvalue": so.get("stability_eigenvalue").cloned().unwrap_or(Value::Null),
                "unstable_directions": so.get("unstable_directions").cloned().unwrap_or(Value::Null),
                "stable": so.get("stable").cloned().unwrap_or(Value::Null),
                "found_from": so.get("found_from").cloned().unwrap_or(Value::Null),
            }));
        }
        if let Some(ref ps) = path_saddle_val {
            all_states.push(json!({
                "case": k_str,
                "index": Value::Null,
                "kind": "path saddle",
                "found_from": "top of the pushed path",
                "stable": false,
                "d_over_L": ps.get("d_over_L").cloned().unwrap_or(Value::Null),
                "deflection_mm": ps.get("deflection_mm").cloned().unwrap_or(Value::Null),
                "energy": ps.get("energy").cloned().unwrap_or(Value::Null),
                "stability_eigenvalue": ps.get("stability_eigenvalue").cloned().unwrap_or(Value::Null),
                "unstable_directions": ps.get("unstable_directions").cloned().unwrap_or(Value::Null),
            }));
        }

        c.insert("states".into(), Value::Array(states_json));
        cases_map.insert(k_str, Value::Object(c));
        curves.push((delta, ds, fs, us));
        let stable_zs: Vec<Vec<f64>> = states.into_iter().filter(|s| s.stable).map(|s| s.z).collect();
        shapes.push((delta, stable_zs));
    }

    // Write out/curves.csv
    let mut csv_buf = String::from("precompression_pct,d_over_L,force,energy,case,deflection_m,force_N,energy_J\n");
    for (d_, ds, fs, us) in &curves {
        let pct_str = fmt_g(d_ * 100.0);
        let k_str = case_key(*d_);
        for ((&a, &b), &e) in ds.iter().zip(fs).zip(us) {
            if let (Some(eif), Some(lf)) = (ei_active, lm_opt) {
                let _ = writeln!(
                    csv_buf,
                    "{},{:.8},{:.8},{:.8},{},{:.10e},{:.10e},{:.10e}",
                    pct_str,
                    a,
                    b,
                    e,
                    k_str,
                    a * lf,
                    b * eif / (lf * lf),
                    e * eif / lf
                );
            } else {
                let _ = writeln!(csv_buf, "{},{:.8},{:.8},{:.8},{},,,", pct_str, a, b, e, k_str);
            }
        }
    }
    std::fs::write(out("curves.csv"), csv_buf).expect("write curves.csv");

    // Build out/scene.glb
    let (d_last, st_last) = shapes.last().unwrap();
    let scene = if let (Some(lf), Some(tk), Some(wd)) = (lm_opt, thick, width)
        && !st_last.is_empty()
    {
        let lmm = (lf * 1000.0) as f32;
        let tmm = (tk * 1000.0) as f32;
        let wmm = (wd * 1000.0) as f32;
        let mut sc = Scene::new(
            &format!("harvester assembly ({config}, {} / {} deg, dl/L {} %)", fmt_g(tl), fmt_g(tr), fmt_g(d_last * 100.0)),
            "mm",
        );
        let mut edge_pts: Vec<[f32; 3]> = Vec::new();
        let steel: Rgb = [190, 194, 200];
        let dark: Rgb = [52, 56, 64];
        let pzt: Rgb = [40, 70, 150];
        let tungsten: Rgb = [120, 124, 130];

        let build_strip = |sc: &mut Scene, z: &[f64], name: &str, col: Rgb, fin: Option<Finish>| -> (Vec<f64>, Vec<f64>) {
            let mut x = vec![0.0; n + 1];
            let mut y = vec![0.0; n + 1];
            for i in 0..n {
                x[i + 1] = x[i] + 0.5 * (z[i + 1].cos() + z[i].cos()) * strip.h * (lf * 1000.0);
                y[i + 1] = y[i] + 0.5 * (z[i + 1].sin() + z[i].sin()) * strip.h * (lf * 1000.0);
            }
            let mut bm = Mesh::new(name);
            bm.finish = fin;
            let step = (n / 160).max(1);
            let mut i = 0;
            while i < n {
                let j = (i + step).min(n);
                let p0 = [x[i] as f32, y[i] as f32, 0.0];
                let p1 = [x[j] as f32, y[j] as f32, 0.0];
                let dx = p1[0] - p0[0];
                let dy = p1[1] - p0[1];
                let ln = (dx * dx + dy * dy).sqrt();
                if ln > 0.0 {
                    let t_ = [dx / ln, dy / ln, 0.0];
                    let nrm = [-t_[1], t_[0], 0.0];
                    add_oriented_box(
                        &mut bm,
                        None,
                        [0.5 * (p0[0] + p1[0]), 0.5 * (p0[1] + p1[1]), 0.0],
                        [t_, nrm, [0.0, 0.0, 1.0]],
                        [ln / 2.0, (tmm * 2.0).max(0.15), wmm / 2.0],
                        col,
                    );
                }
                i += step;
            }
            sc.meshes.push(bm);
            (x, y)
        };

        let hi_z = st_last.last().unwrap();
        let (x, y) = build_strip(&mut sc, hi_z, "flexure strip", steel, Some(Finish { metallic: 1.0, roughness: 0.25 }));
        if st_last.len() > 1 {
            build_strip(&mut sc, &st_last[0], "mirror state (ghost)", [150, 160, 175], None);
        }

        let cx = x[jc] as f32;
        let cy = y[jc] as f32;
        let ct = hi_z[jc] as f32;
        if let Some(m_kg) = mass_opt
            && m_kg > 0.0
        {
            let r = ((m_kg / 17000.0 / (PI * (wd))).sqrt() * 1000.0) as f32;
            let nrm = [-ct.sin(), ct.cos(), 0.0];
            for &(sgn, nm) in &[(1.0f32, "tip mass (upper half)"), (-1.0f32, "tip mass (lower half)")] {
                let off = (tmm * 2.0).max(0.15) + r * 0.42;
                let c0 = [cx + nrm[0] * sgn * off, cy + nrm[1] * sgn * off, 0.0];
                let mut bm = Mesh::new(nm);
                bm.finish = Some(Finish { metallic: 1.0, roughness: 0.45 });
                add_capped_cylinder(&mut bm, [c0[0], c0[1], -wmm / 2.0], [c0[0], c0[1], wmm / 2.0], r * 0.85, tungsten, 32);
                sc.meshes.push(bm);
            }
        }

        for &(frac, nm) in &[(0.12f64, "piezo patch (left)"), (0.88f64, "piezo patch (right)")] {
            let k_ = (frac * (n as f64)) as usize;
            let thk = hi_z[k_] as f32;
            let nrm = [-thk.sin(), thk.cos(), 0.0];
            let t_ = [thk.cos(), thk.sin(), 0.0];
            let off = (tmm * 2.0).max(0.15) + 0.15;
            let mut bm = Mesh::new(nm);
            bm.finish = Some(Finish { metallic: 0.2, roughness: 0.35 });
            add_oriented_box(
                &mut bm,
                Some(&mut edge_pts),
                [x[k_] as f32 + nrm[0] * off, y[k_] as f32 + nrm[1] * off, 0.0],
                [t_, nrm, [0.0, 0.0, 1.0]],
                [0.08 * lmm, 0.12, wmm * 0.4],
                pzt,
            );
            sc.meshes.push(bm);
        }

        let l_ = ((1.0 - d_last) as f32) * lmm;
        for &(px, ang, nm) in &[(0.0f32, tl_rad as f32, "fixed clamp"), (l_, tr_rad as f32, "sliding clamp")] {
            let t_ = [ang.cos(), ang.sin(), 0.0];
            let nrm = [-ang.sin(), ang.cos(), 0.0];
            let out_ = if px == 0.0 { -1.0 } else { 1.0 };
            let mut bm = Mesh::new(nm);
            bm.finish = Some(Finish { metallic: 0.7, roughness: 0.4 });
            add_oriented_box(
                &mut bm,
                Some(&mut edge_pts),
                [px + t_[0] * out_ * 4.0, t_[1] * out_ * 4.0, 0.0],
                [t_, nrm, [0.0, 0.0, 1.0]],
                [4.0, 3.0, wmm / 2.0 + 2.0],
                dark,
            );
            sc.meshes.push(bm);
        }

        let mut fr = Mesh::new("frame");
        fr.finish = Some(Finish { metallic: 0.9, roughness: 0.45 });
        let eye = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
        add_oriented_box(&mut fr, Some(&mut edge_pts), [l_ / 2.0, -9.0, 0.0], eye, [l_ / 2.0 + 10.0, 1.5, wmm / 2.0 + 5.0], [176, 180, 186]);
        for px in [-6.0f32, l_ + 6.0] {
            add_oriented_box(&mut fr, Some(&mut edge_pts), [px, -4.0, 0.0], eye, [3.0, 4.0, wmm / 2.0 + 5.0], [176, 180, 186]);
        }
        sc.meshes.push(fr);

        let mut wg = Mesh::new("trim wedge and M3 screw");
        wg.finish = Some(Finish { metallic: 1.0, roughness: 0.35 });
        let a01 = 0.1f32;
        add_oriented_box(
            &mut wg,
            Some(&mut edge_pts),
            [l_ + 10.5, -3.0, 0.0],
            [[a01.cos(), a01.sin(), 0.0], [-a01.sin(), a01.cos(), 0.0], [0.0, 0.0, 1.0]],
            [1.2, 5.0, wmm / 2.0],
            [200, 150, 60],
        );
        add_capped_cylinder(&mut wg, [l_ + 13.0, -7.5, 0.0], [l_ + 22.0, -7.5, 0.0], 1.5, [60, 60, 64], 16);
        sc.meshes.push(wg);

        sc.lines.push(Lines { name: "edges".into(), positions: edge_pts, color: [28, 30, 34] });
        sc
    } else {
        let mut sc = Scene::new(&format!("strip ({config}, {} / {} deg)", fmt_g(tl), fmt_g(tr)), "L");
        let mut edge_pts: Vec<[f32; 3]> = Vec::new();
        let cols: [Rgb; 4] = [[70, 140, 230], [230, 120, 50], [90, 180, 110], [180, 90, 200]];
        let step = (n / 150).max(1);
        for (idx, z) in st_last.iter().enumerate() {
            let mut x = vec![0.0; n + 1];
            let mut y = vec![0.0; n + 1];
            for i in 0..n {
                x[i + 1] = x[i] + 0.5 * (z[i + 1].cos() + z[i].cos()) * strip.h;
                y[i + 1] = y[i] + 0.5 * (z[i + 1].sin() + z[i].sin()) * strip.h;
            }
            let mut bm = Mesh::new(&format!("resting state {}", idx + 1));
            bm.finish = Some(Finish { metallic: 0.6, roughness: 0.35 });
            let mut i = 0;
            while i < n {
                let j = (i + step).min(n);
                let p0 = [x[i] as f32, y[i] as f32, 0.0];
                let p1 = [x[j] as f32, y[j] as f32, 0.0];
                let dx = p1[0] - p0[0];
                let dy = p1[1] - p0[1];
                let ln = (dx * dx + dy * dy).sqrt();
                if ln > 0.0 {
                    let t_ = [dx / ln, dy / ln, 0.0];
                    let nrm = [-t_[1], t_[0], 0.0];
                    add_oriented_box(
                        &mut bm,
                        None,
                        [0.5 * (p0[0] + p1[0]), 0.5 * (p0[1] + p1[1]), 0.0],
                        [t_, nrm, [0.0, 0.0, 1.0]],
                        [ln / 2.0, 0.004, 0.06],
                        cols[idx % cols.len()],
                    );
                }
                i += step;
            }
            sc.meshes.push(bm);
        }
        let mut fr = Mesh::new("clamps");
        fr.finish = Some(Finish { metallic: 0.8, roughness: 0.4 });
        for &(px, ang) in &[(0.0f32, tl_rad as f32), ((1.0 - d_last) as f32, tr_rad as f32)] {
            let sgn = if px == 0.0 { 1.0 } else { -1.0 };
            add_oriented_box(
                &mut fr,
                Some(&mut edge_pts),
                [px - 0.03 * ang.cos() * sgn, -0.03 * ang.sin() * sgn, 0.0],
                [[ang.cos(), ang.sin(), 0.0], [-ang.sin(), ang.cos(), 0.0], [0.0, 0.0, 1.0]],
                [0.03, 0.012, 0.08],
                [60, 64, 72],
            );
        }
        sc.meshes.push(fr);
        sc.lines.push(Lines { name: "edges".into(), positions: edge_pts, color: [28, 30, 34] });
        sc
    };

    let glb = scene.to_glb().expect("encode scene.glb");
    std::fs::write(out("scene.glb"), glb).expect("write scene.glb");

    done(json!({
        "EI_Nm2": ei_opt.map(finite_json).unwrap_or(Value::Null),
        "length_m": lm_opt.map(finite_json).unwrap_or(Value::Null),
        "mass_kg": mass_opt.map(finite_json).unwrap_or(Value::Null),
        "all_states": all_states,
        "config": config,
        "theta_left_deg": tl,
        "theta_right_deg": tr,
        "nodes": n,
        "load_at": load_at,
        "cases": cases_map,
        "scene": {
            "meshes": scene.meshes.len(),
            "triangles": scene.triangle_count(),
        }
    }))
}
