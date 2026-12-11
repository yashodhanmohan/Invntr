#![forbid(unsafe_code)]

use bench_core_instruments::solve_linear;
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

/// Exact O(N * k^2) solver for a bordered tridiagonal system of size (N + 1 + k):
/// - Rows 0..N-1 are tridiagonal in columns 0..=N plus k dense border columns N+1..N+1+k.
/// - Rows N..N+k (k+1 rows) are stored densely in `bot`.
/// Partial pivoting between rows `col` and `col+1` for `col = 0..=N-2` keeps all pivots >= 1/H^2,
/// pushing any potential singularity into the tiny (k+2)x(k+2) Schur complement solved with full
/// partial pivoting.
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

    // Solve the remaining (K + 2) x (K + 2) dense system for columns [n-1, n, n+1..m).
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

struct Elastica {
    n: usize,
    h: f64,
    w: Vec<f64>,
    ei: f64,
    l: f64,
    pinned: bool,
}

impl Elastica {
    fn new(n: usize, ei: f64, l: f64, pinned: bool) -> Self {
        let h = 1.0 / (n as f64);
        let mut w = vec![h; n + 1];
        w[0] = h / 2.0;
        w[n] = h / 2.0;
        Self { n, h, w, ei, l, pinned }
    }

    fn residual(&self, z: &[f64], theta_in: f64, lam: f64, stable: bool) -> Vec<f64> {
        let n = self.n;
        let h = self.h;
        let h2 = h * h;
        let p = z[n + 1];
        let v = z[n + 2];
        let mut r = vec![0.0; n + 3];
        let mut wc = 0.0;
        let mut ws = 0.0;
        for i in 0..=n {
            let (s, c) = z[i].sin_cos();
            wc += self.w[i] * c;
            ws += self.w[i] * s;
        }
        r[0] = if self.pinned {
            (2.0 * z[1] - 2.0 * z[0]) / h2 - p * z[0].sin() + v * z[0].cos()
        } else {
            z[0]
        };
        for j in 1..n {
            r[j] = (z[j + 1] - 2.0 * z[j] + z[j - 1]) / h2 - p * z[j].sin() + v * z[j].cos();
        }
        r[n] = if stable {
            (3.0 * z[n] - 4.0 * z[n - 1] + z[n - 2]) / (2.0 * h)
        } else {
            z[n] - theta_in
        };
        r[n + 1] = wc - lam;
        r[n + 2] = ws;
        r
    }

    fn solve_newton_step(&self, z: &[f64], rhs: &[f64], stable: bool) -> Result<Vec<f64>, String> {
        let n = self.n;
        let h = self.h;
        let inv_h2 = 1.0 / (h * h);
        let p = z[n + 1];
        let v = z[n + 2];

        let mut sub = vec![0.0; n];
        let mut diag = vec![0.0; n];
        let mut sup = vec![0.0; n];
        let mut b_cols = vec![[0.0; 2]; n];

        let mut rhs_scaled = rhs[..n].to_vec();
        if self.pinned {
            let (s0, c0) = z[0].sin_cos();
            diag[0] = -2.0 * inv_h2 - p * c0 - v * s0;
            sup[0] = 2.0 * inv_h2;
            b_cols[0] = [-s0, c0];
        } else {
            diag[0] = inv_h2;
            rhs_scaled[0] *= inv_h2;
        }
        for j in 1..n {
            let (sj, cj) = z[j].sin_cos();
            sub[j] = inv_h2;
            diag[j] = -2.0 * inv_h2 - p * cj - v * sj;
            sup[j] = inv_h2;
            b_cols[j] = [-sj, cj];
        }

        let m = n + 3;
        let mut bot = vec![vec![0.0; m]; 3];
        if stable {
            bot[0][n - 2] = 1.0 / (2.0 * h);
            bot[0][n - 1] = -4.0 / (2.0 * h);
            bot[0][n] = 3.0 / (2.0 * h);
        } else {
            bot[0][n] = 1.0;
        }
        for k in 0..=n {
            let (sk, ck) = z[k].sin_cos();
            bot[1][k] = -self.w[k] * sk;
            bot[2][k] = self.w[k] * ck;
        }
        let bot_rhs = vec![rhs[n], rhs[n + 1], rhs[n + 2]];

        solve_bordered_tridiag::<2>(n, &sub, &diag, &sup, &b_cols, &rhs_scaled, bot, bot_rhs)
    }

    fn solve_cont_step(&self, u: &[f64], last_row: &[f64], rhs: &[f64]) -> Result<Vec<f64>, String> {
        let n = self.n;
        let h = self.h;
        let inv_h2 = 1.0 / (h * h);
        let p = u[n + 1];
        let v = u[n + 2];

        let mut sub = vec![0.0; n];
        let mut diag = vec![0.0; n];
        let mut sup = vec![0.0; n];
        let mut b_cols = vec![[0.0; 3]; n];

        let mut rhs_scaled = rhs[..n].to_vec();
        if self.pinned {
            let (s0, c0) = u[0].sin_cos();
            diag[0] = -2.0 * inv_h2 - p * c0 - v * s0;
            sup[0] = 2.0 * inv_h2;
            b_cols[0] = [-s0, c0, 0.0];
        } else {
            diag[0] = inv_h2;
            rhs_scaled[0] *= inv_h2;
        }
        for j in 1..n {
            let (sj, cj) = u[j].sin_cos();
            sub[j] = inv_h2;
            diag[j] = -2.0 * inv_h2 - p * cj - v * sj;
            sup[j] = inv_h2;
            b_cols[j] = [-sj, cj, 0.0];
        }

        let m = n + 4;
        let mut bot = vec![vec![0.0; m]; 4];
        bot[0][n] = 1.0;
        bot[0][n + 3] = -1.0;
        for k in 0..=n {
            let (sk, ck) = u[k].sin_cos();
            bot[1][k] = -self.w[k] * sk;
            bot[2][k] = self.w[k] * ck;
        }
        bot[3].copy_from_slice(last_row);
        let bot_rhs = vec![rhs[n], rhs[n + 1], rhs[n + 2], rhs[n + 3]];

        solve_bordered_tridiag::<3>(n, &sub, &diag, &sup, &b_cols, &rhs_scaled, bot, bot_rhs)
    }

    fn newton(&self, mut z: Vec<f64>, theta_in: f64, lam: f64, stable: bool, maxit: usize) -> (Vec<f64>, bool) {
        for _ in 0..maxit {
            let r = self.residual(&z, theta_in, lam, stable);
            let dz = match self.solve_newton_step(&z, &r, stable) {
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
            if max_dz < 1e-13 * max_z {
                return (z, true);
            }
        }
        (z, false)
    }

    fn readings(&self, z: &[f64]) -> (f64, f64, f64) {
        let n = self.n;
        let h = self.h;
        let d_right = (3.0 * z[n] - 4.0 * z[n - 1] + z[n - 2]) / (2.0 * h);
        let d_left = (-3.0 * z[0] + 4.0 * z[1] - z[2]) / (2.0 * h);
        let m_in = self.ei / self.l * d_right;
        let out_val = if self.pinned { z[0] } else { self.ei / self.l * d_left };
        let mut sum_sq = 0.0;
        for i in 0..n {
            let dth = (z[i + 1] - z[i]) / h;
            sum_sq += dth * dth;
        }
        let u = self.ei / (2.0 * self.l) * sum_sq * h;
        (m_in, out_val, u)
    }

    fn shape(&self, z: &[f64]) -> (Vec<f64>, Vec<f64>) {
        let n = self.n;
        let h = self.h;
        let mut x = vec![0.0; n + 1];
        let mut y = vec![0.0; n + 1];
        let mut cx = 0.0;
        let mut cy = 0.0;
        for i in 0..n {
            cx += 0.5 * (z[i + 1].cos() + z[i].cos()) * h;
            cy += 0.5 * (z[i + 1].sin() + z[i].sin()) * h;
            x[i + 1] = cx * self.l;
            y[i + 1] = cy * self.l;
        }
        (x, y)
    }

    fn trace(&self, dl: f64) -> (Vec<f64>, Vec<PathPt>) {
        let n = self.n;
        let lam = 1.0 - dl / self.l;
        let sq = (dl / self.l).sqrt();
        let (k, mut g) = if self.pinned {
            let k = PI;
            let g: Vec<f64> = (0..=n).map(|i| (k * (i as f64) / (n as f64)).cos()).collect();
            (k, g)
        } else {
            let k: f64 = 4.493409457909064;
            let coeff = (k - k.sin()) / (1.0 - k.cos());
            let g: Vec<f64> = (0..=n)
                .map(|i| {
                    let xi = (i as f64) / (n as f64);
                    (k * xi).cos() + coeff * (k * xi).sin() - 1.0
                })
                .collect();
            (k, g)
        };
        let wg2: f64 = self.w.iter().zip(&g).map(|(&wi, &gi)| wi * gi * gi).sum();
        let scale = (2.0 * (dl / self.l) / wg2).sqrt();
        for gi in &mut g {
            *gi *= scale;
        }
        let mut z = Vec::with_capacity(n + 3);
        z.extend_from_slice(&g);
        z.push(-(k * k));
        z.push(0.0);

        let (mut z, ok) = self.newton(z, 0.0, lam, true, 50);
        if !ok {
            fail(&format!("no stable state found for dl = {dl}"), None);
        }
        if z[n] > 0.0 {
            for zi in &mut z[..=n] {
                *zi = -*zi;
            }
            z[n + 2] = -z[n + 2];
        }
        let stable_z = z.clone();

        let mut u = Vec::with_capacity(n + 4);
        u.extend_from_slice(&z);
        u.push(z[n]);

        let mut weights = vec![1.0 / ((n + 1) as f64); n + 1];
        let p_sq = u[n + 1] * u[n + 1];
        // The angles and theta_in move by O(sqrt(dl/L)) along the path, but p moves by O(1) (from
        // -pi^2 to about -(2 pi)^2). Weighting p by (dl/L)/p0^2 makes every part O(sqrt(dl/L)), so
        // the number of steps no longer grows as dl shrinks (0.1.2 ran out of steps before the
        // fold below dl/L of about 1e-4 and reported the last point as the limit).
        weights.push(sq * sq / p_sq);
        weights.push(1.0 / p_sq);
        weights.push(1.0);

        let tangent = |u_cur: &[f64], t_prev: &[f64]| -> Result<Vec<f64>, String> {
            let last_row: Vec<f64> = weights.iter().zip(t_prev).map(|(&wi, &ti)| wi * ti).collect();
            let mut rhs = vec![0.0; n + 4];
            rhs[n + 3] = 1.0;
            let mut tt = self.solve_cont_step(u_cur, &last_row, &rhs)?;
            let norm: f64 = tt.iter().zip(&weights).map(|(&ti, &wi)| wi * ti * ti).sum::<f64>().sqrt();
            for ti in &mut tt {
                *ti /= norm;
            }
            Ok(tt)
        };

        let mut t = vec![0.0; n + 4];
        t[n + 3] = 1.0;
        t = tangent(&u, &t).unwrap_or_else(|e| fail(&format!("tangent failed: {e}"), None));
        if t[n + 3] < 0.0 {
            for ti in &mut t {
                *ti = -*ti;
            }
        }

        // With every part of the path O(sqrt(dl/L)), these steps give about 400 path points from
        // the stable state to past the fold, whatever dl is.
        let mut step = 0.005 * sq;
        let step_max = 0.015 * sq;
        let mut s_cur = 0.0f64;
        let mut path: Vec<PathPt> = Vec::new();
        let mut turned = 0usize;

        let mut fresh = true;
        for _ in 0..20000 {
            if !fresh {
                // A rejected step: same point, smaller step; record nothing twice.
                fresh = true;
            } else {
            let (m_in, out_val, energy) = self.readings(&u[..n + 3]);
            path.push(PathPt {
                theta_in: u[n + 3],
                m_in,
                out_val,
                energy,
                p: u[n + 1],
                s: s_cur,
                dth: t[n + 3],
                u: u.clone(),
            });
            if path.len() > 3 && path[path.len() - 1].theta_in < path[path.len() - 2].theta_in {
                turned += 1;
                if turned > 6 {
                    break;
                }
            }
            if u[n + 1] > 0.0 {
                break;
            }
            }
            let pred: Vec<f64> = u.iter().zip(&t).map(|(&ui, &ti)| ui + step * ti).collect();
            let mut v_cur = pred.clone();
            let wt: Vec<f64> = weights.iter().zip(&t).map(|(&wi, &ti)| wi * ti).collect();
            let mut ok_step = false;
            let mut its = 0usize;
            let mut prev_dv = f64::INFINITY;
            for it in 1..25 {
                its = it;
                let mut r = self.residual(&v_cur[..n + 3], v_cur[n + 3], lam, false);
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
                // Newton has reached rounding when the update is tiny and no longer shrinks. Below
                // dl/L of about 1e-4 that floor sits just above 1e-12 (0.1.2 then rejected every
                // step and the path stopped short of the fold).
                if it >= 3 && max_dv < 1e-9 * max_v && max_dv > 0.25 * prev_dv {
                    ok_step = true;
                    break;
                }
                prev_dv = max_dv;
            }
            if !ok_step {
                fresh = false;
                step /= 2.0;
                if step < 1e-6 * sq {
                    break;
                }
                continue;
            }
            let mut t_new = match tangent(&v_cur, &t) {
                Ok(tn) => tn,
                Err(_) => break,
            };
            let align: f64 = weights.iter().zip(&t_new).zip(&t).map(|((&wi, &tni), &ti)| wi * tni * ti).sum();
            if align < 0.0 {
                for ti in &mut t_new {
                    *ti = -*ti;
                }
            }
            u = v_cur;
            t = t_new;
            s_cur += step;
            step = (step * if its <= 4 { 1.4 } else { 0.8 }).min(step_max);
        }

        (stable_z, path)
    }
}

struct PathPt {
    theta_in: f64,
    m_in: f64,
    out_val: f64,
    energy: f64,
    p: f64,
    /// Pseudo-arclength from the stable state, and d(theta_in)/ds there (the tangent's last part).
    s: f64,
    dth: f64,
    u: Vec<f64>,
}

/// The quadratic through (x[i-1], y[i-1]), (x[i], y[i]), (x[i+1], y[i+1]) evaluated at x0, on the
/// path's own (unequal) spacing.
fn quad_at(x: &[f64], y: &[f64], i: usize, x0: f64) -> f64 {
    let i = i.clamp(1, x.len() - 2);
    let (a, b, c) = (x[i - 1], x[i], x[i + 1]);
    let la = (x0 - b) * (x0 - c) / ((a - b) * (a - c));
    let lb = (x0 - a) * (x0 - c) / ((b - a) * (b - c));
    let lc = (x0 - a) * (x0 - b) / ((c - a) * (c - b));
    y[i - 1] * la + y[i] * lb + y[i + 1] * lc
}

/// The extreme value of the quadratic through three unequally spaced points around i.
fn vertex(x: &[f64], y: &[f64], i: usize) -> f64 {
    if i == 0 || i + 1 >= x.len() {
        return y[i];
    }
    let (x0, x1, x2) = (x[i - 1], x[i], x[i + 1]);
    let (y0, y1, y2) = (y[i - 1], y[i], y[i + 1]);
    let d01 = (y1 - y0) / (x1 - x0);
    let d12 = (y2 - y1) / (x2 - x1);
    let a = (d12 - d01) / (x2 - x0);
    if a == 0.0 {
        return y1;
    }
    let b = d01 - a * (x0 + x1);
    let xv = -b / (2.0 * a);
    if xv < x0 || xv > x2 {
        return y1;
    }
    quad_at(x, y, i, xv)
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

fn main() {
    let req = Request::read();
    let ends = req.str("ends").unwrap_or("pinned_pinned");
    if ends != "pinned_pinned" && ends != "fixed_pinned" {
        fail(&format!("ends must be pinned_pinned or fixed_pinned, not '{ends}'"), None);
    }
    let e_pa = req.f64("E_Pa").unwrap_or(210e9);
    let b = req.f64("width_m").unwrap_or(0.025);
    let h = req.f64("thickness_m").unwrap_or(0.25e-3);
    let l = req.f64("length_m").unwrap_or(0.2);
    let dls: Vec<f64> = match req.inputs.get("precompressions_m") {
        None => vec![0.003, 0.005, 0.0075],
        Some(v) => {
            let a = v.as_array().unwrap_or_else(|| fail("precompressions_m must be a list of numbers (m)", None));
            a.iter()
                .map(|x| x.as_f64().unwrap_or_else(|| fail(&format!("precompressions_m has {x}, which is not a number"), None)))
                .collect()
        }
    };
    let n = req
        .inputs
        .get("nodes")
        .and_then(|v| v.as_u64().or_else(|| v.as_f64().map(|f| f as u64)))
        .unwrap_or(800) as usize;
    let ei = e_pa * b * h.powi(3) / 12.0;
    let pinned = ends == "pinned_pinned";
    // 0.1.2 checked none of these and could panic or loop on them.
    if !(l > 0.0 && b > 0.0 && h > 0.0 && e_pa > 0.0) {
        fail("length, width, thickness and E must be positive", None);
    }
    if !(50..=20000).contains(&n) {
        fail("nodes must be 50 to 20000", None);
    }
    if dls.is_empty() || dls.iter().any(|&d| d <= 0.0 || d >= l) {
        fail("each precompression must be between 0 and the length", None);
    }
    if let Some(&d) = dls.iter().find(|&&d| d / l < 1e-6) {
        fail(
            &format!("precompression {d} m is {:.2e} of the length, below 1e-6, where the continuation cannot follow the path to the fold", d / l),
            Some("use buckled_beam: at so small a precompression the small-deflection model agrees with the elastica to about dl/L"),
        );
    }
    let mut keys_seen: Vec<String> = Vec::new();
    for &d in &dls {
        let k = format!("dl_{}mm", fmt_g(d * 1000.0)).replace('.', "p");
        if keys_seen.contains(&k) {
            fail(&format!("two precompressions give the same result name {k}"), Some("give each precompression once"));
        }
        keys_seen.push(k);
    }

    let el = Elastica::new(n, ei, l, pinned);

    let mut critical = Map::new();
    let mut curves: Vec<(f64, Vec<PathPt>)> = Vec::new();
    let mut shapes: Vec<(f64, Vec<f64>, Vec<f64>, Vec<f64>)> = Vec::new();

    for &dl in &dls {
        let (stable_z, path) = el.trace(dl);
        let ths: Vec<f64> = path.iter().map(|p| p.theta_in).collect();
        let ms: Vec<f64> = path.iter().map(|p| p.m_in).collect();
        let outs: Vec<f64> = path.iter().map(|p| p.out_val).collect();
        let us: Vec<f64> = path.iter().map(|p| p.energy).collect();

        let ss: Vec<f64> = path.iter().map(|p| p.s).collect();
        // The fold (angle limit) is where theta_in stops growing along the path: d(theta_in)/ds
        // changes sign. Its arclength s* comes from the two tangents around it; every reading at
        // the fold is the quadratic through the three nearest path points at s*. A path that ends
        // before the fold is refused (0.1.2 reported its last point as the limit).
        let Some(i_al) = (0..path.len().saturating_sub(1)).find(|&i| path[i].dth > 0.0 && path[i + 1].dth <= 0.0) else {
            fail(
                &format!("the continuation for dl = {dl} m stopped before the angle limit (the fold) after {} path points", path.len()),
                Some("try more nodes, or a precompression that is not extreme"),
            )
        };
        let (d0, d1) = (path[i_al].dth, path[i_al + 1].dth);
        let s_fold = ss[i_al] + (ss[i_al + 1] - ss[i_al]) * d0 / (d0 - d1);
        let i_near = if s_fold - ss[i_al] < ss[i_al + 1] - s_fold { i_al } else { i_al + 1 };
        let at_fold = |q: &[f64]| -> f64 { quad_at(&ss, q, i_near, s_fold) };
        // Largest |q| from the stable state to the fold: an interior peak by its vertex, else the
        // value at the fold.
        let extreme = |q: &[f64]| -> f64 {
            let aq: Vec<f64> = q.iter().map(|v| v.abs()).collect();
            let mut i_max = 0usize;
            for i in 0..=i_al {
                if aq[i] > aq[i_max] {
                    i_max = i;
                }
            }
            let fold_v = at_fold(q).abs();
            if i_max + 1 >= i_al {
                fold_v.max(aq[i_max])
            } else {
                vertex(&ss, &aq, i_max).max(fold_v)
            }
        };

        let (_, out0, u0) = el.readings(&stable_z);
        let key = format!("dl_{}mm", fmt_g(dl * 1000.0)).replace('.', "p");

        let mut c = Map::new();
        c.insert("precompression_mm".into(), json!(dl * 1000.0));
        c.insert("theta_stable_deg".into(), json!(stable_z[n].abs().to_degrees()));
        c.insert("M_in_lim_Nmm".into(), json!(extreme(&ms) * 1000.0));
        c.insert("theta_in_lim_deg".into(), json!(at_fold(&ths).abs().to_degrees()));
        c.insert("energy_to_switch_mJ".into(), json!((at_fold(&us) - u0) * 1000.0));
        c.insert("energy_stable_mJ".into(), json!(u0 * 1000.0));
        c.insert("axial_force_stable_N".into(), json!(-stable_z[n + 1] * ei / (l * l)));
        c.insert("p_stable".into(), json!(-stable_z[n + 1]));
        c.insert("path_points".into(), json!(path.len()));
        if pinned {
            c.insert("theta_out_max_deg".into(), json!(extreme(&outs).to_degrees()));
        } else {
            c.insert("M_stable_Nmm".into(), json!(out0.abs() * 1000.0));
            c.insert("M_out_max_Nmm".into(), json!(extreme(&outs) * 1000.0));
        }

        let mut i_ml = 0usize;
        for i in 1..=i_al.min(ms.len() - 1) {
            if ms[i].abs() > ms[i_ml].abs() {
                i_ml = i;
            }
        }
        let zm = path[i_ml].u[..n + 3].to_vec();
        let za = path[i_al].u[..n + 3].to_vec();

        critical.insert(key, Value::Object(c));
        curves.push((dl, path));
        shapes.push((dl, stable_z, zm, za));
    }

    let mut csv_buf = String::from("precompression_mm,theta_in_deg,M_in_Nmm,output,energy_mJ,p\n");
    for (dl, path) in &curves {
        let dl_str = fmt_g(dl * 1000.0);
        for pt in path {
            let o = if pinned { pt.out_val.to_degrees() } else { pt.out_val * 1000.0 };
            let _ = writeln!(
                csv_buf,
                "{},{:.6},{:.6},{:.6},{:.6},{:.6}",
                dl_str,
                pt.theta_in.to_degrees(),
                pt.m_in * 1000.0,
                o,
                pt.energy * 1000.0,
                -pt.p
            );
        }
    }
    std::fs::write(out("curves.csv"), csv_buf).expect("write curves.csv");

    let mut scene = Scene::new(&format!("elastica ({})", ends.replace('_', "-")), "mm");
    let mut edge_pts: Vec<[f32; 3]> = Vec::new();
    if let Some((dl, zs, zm, za)) = shapes.last() {
        let states: [(&str, &[f64], f32, Rgb); 3] = [
            ("stable state", zs, 0.0, [70, 140, 230]),
            ("moment limit", zm, 40.0, [240, 170, 40]),
            ("angle limit (snap)", za, 80.0, [220, 60, 50]),
        ];
        let step = (n / 200).max(1);
        for (label, z, zoff, col) in states {
            let (x, y) = el.shape(z);
            let mut bm = Mesh::new(label);
            bm.finish = Some(Finish { metallic: 0.6, roughness: 0.35 });
            let mut i = 0;
            while i < n {
                let j = (i + step).min(n);
                let p0 = [(x[i] * 1000.0) as f32, (y[i] * 1000.0) as f32, 0.0];
                let p1 = [(x[j] * 1000.0) as f32, (y[j] * 1000.0) as f32, 0.0];
                let dx = p1[0] - p0[0];
                let dy = p1[1] - p0[1];
                let ln = (dx * dx + dy * dy).sqrt();
                if ln > 0.0 {
                    let t_ = [dx / ln, dy / ln, 0.0];
                    let nrm = [-t_[1], t_[0], 0.0];
                    let mid = [0.5 * (p0[0] + p1[0]), 0.5 * (p0[1] + p1[1]), zoff];
                    add_oriented_box(
                        &mut bm,
                        None,
                        mid,
                        [t_, nrm, [0.0, 0.0, 1.0]],
                        [ln / 2.0, (h * 1000.0 * 3.0) as f32, (b * 1000.0 / 2.0) as f32],
                        col,
                    );
                }
                i += step;
            }
            scene.meshes.push(bm);

            let mut pv = Mesh::new(&format!("{label} pivots"));
            pv.finish = Some(Finish { metallic: 0.8, roughness: 0.4 });
            for px in [0.0f32, ((l - *dl) * 1000.0) as f32] {
                add_oriented_box(
                    &mut pv,
                    Some(&mut edge_pts),
                    [px, 0.0, zoff],
                    [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
                    [2.0, 2.0, (b * 1000.0 / 2.0 + 3.0) as f32],
                    [60, 64, 72],
                );
            }
            scene.meshes.push(pv);
        }
    }
    scene.lines.push(Lines {
        name: "edges".into(),
        positions: edge_pts,
        color: [28, 30, 34],
    });
    let glb = scene.to_glb().expect("encode scene.glb");
    std::fs::write(out("scene.glb"), glb).expect("write scene.glb");

    done(json!({
        "ends": ends,
        "EI_Nm2": ei,
        "nodes": n,
        "critical": critical,
        "scene": {
            "meshes": scene.meshes.len(),
            "triangles": scene.triangle_count(),
        }
    }))
}
