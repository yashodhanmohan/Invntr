//! Pure-Rust port of the Bench `acoustics` instrument: airborne ultrasound phased-array levitation,
//! Gor'kov potential, exact partial-wave rigid-sphere scattering, and self-consistent bead-to-bead
//! multiple scattering.
#![forbid(unsafe_code)]

use bench_core_instruments::finite_json;
use bench_protocol::{Request, done, fail, out};
use bench_scene::{Finish, Legend, Mesh, Scene, band_color, cylinder, sphere};
use image::{Rgb, RgbImage};
use serde_json::{Map, Value, json};
use std::collections::BTreeSet;
use std::f64::consts::PI;
use std::fs;
use std::io::Write;
use std::ops::{Add, AddAssign, Div, Mul, Neg, Sub, SubAssign};

const G: f64 = 9.80665;

// -----------------------------------------------------------------------------
// Complex f64

#[derive(Clone, Copy, Debug, Default)]
struct C64(f64, f64);

impl C64 {
    const ZERO: C64 = C64(0.0, 0.0);
    const ONE: C64 = C64(1.0, 0.0);

    #[inline]
    fn re(r: f64) -> Self {
        C64(r, 0.0)
    }

    #[inline]
    fn exp_i(theta: f64) -> Self {
        let (s, c) = theta.sin_cos();
        C64(c, s)
    }

    #[inline]
    fn conj(self) -> Self {
        C64(self.0, -self.1)
    }

    #[inline]
    fn norm_sqr(self) -> f64 {
        self.0 * self.0 + self.1 * self.1
    }

    #[inline]
    fn norm(self) -> f64 {
        self.0.hypot(self.1)
    }

    #[inline]
    fn arg(self) -> f64 {
        self.1.atan2(self.0)
    }

    #[inline]
    fn scale(self, s: f64) -> Self {
        C64(self.0 * s, self.1 * s)
    }
}

impl Add for C64 {
    type Output = Self;
    #[inline]
    fn add(self, o: Self) -> Self {
        C64(self.0 + o.0, self.1 + o.1)
    }
}
impl AddAssign for C64 {
    #[inline]
    fn add_assign(&mut self, o: Self) {
        self.0 += o.0;
        self.1 += o.1;
    }
}
impl Sub for C64 {
    type Output = Self;
    #[inline]
    fn sub(self, o: Self) -> Self {
        C64(self.0 - o.0, self.1 - o.1)
    }
}
impl SubAssign for C64 {
    #[inline]
    fn sub_assign(&mut self, o: Self) {
        self.0 -= o.0;
        self.1 -= o.1;
    }
}
impl Neg for C64 {
    type Output = Self;
    #[inline]
    fn neg(self) -> Self {
        C64(-self.0, -self.1)
    }
}
impl Mul for C64 {
    type Output = Self;
    #[inline]
    fn mul(self, o: Self) -> Self {
        C64(self.0 * o.0 - self.1 * o.1, self.0 * o.1 + self.1 * o.0)
    }
}
impl Div for C64 {
    type Output = Self;
    #[inline]
    fn div(self, o: Self) -> Self {
        let d = o.norm_sqr();
        C64((self.0 * o.0 + self.1 * o.1) / d, (self.1 * o.0 - self.0 * o.1) / d)
    }
}

fn c_pow_i(n: usize) -> C64 {
    match n % 4 {
        0 => C64(1.0, 0.0),
        1 => C64(0.0, 1.0),
        2 => C64(-1.0, 0.0),
        _ => C64(0.0, -1.0),
    }
}

fn c_pow_neg_i(n: usize) -> C64 {
    match n % 4 {
        0 => C64(1.0, 0.0),
        1 => C64(0.0, -1.0),
        2 => C64(-1.0, 0.0),
        _ => C64(0.0, 1.0),
    }
}

// -----------------------------------------------------------------------------
// Input helpers

fn num(
    d: &Map<String, Value>,
    key: &str,
    default: Option<f64>,
    positive: bool,
    allow_zero: bool,
) -> f64 {
    let v = match d.get(key) {
        Some(Value::Null) | None => match default {
            Some(def) => def,
            None => fail(&format!("{key} is required"), None),
        },
        Some(val) => match val.as_f64() {
            Some(f) => f,
            None => fail(&format!("{key} must be a number, got {val}"), None),
        },
    };
    if !v.is_finite() || (positive && (v < 0.0 || (v == 0.0 && !allow_zero))) {
        fail(&format!("{key} must be a positive number, got {v}"), None);
    }
    v
}

fn sub_obj<'a>(d: &'a Map<String, Value>, key: &str) -> &'a Map<String, Value> {
    static EMPTY: std::sync::OnceLock<Map<String, Value>> = std::sync::OnceLock::new();
    d.get(key)
        .and_then(Value::as_object)
        .unwrap_or_else(|| EMPTY.get_or_init(Map::new))
}

fn f64_vec(d: &Map<String, Value>, key: &str, default: &[f64]) -> Vec<f64> {
    match d.get(key).and_then(Value::as_array) {
        Some(arr) => arr
            .iter()
            .map(|v| {
                v.as_f64()
                    .unwrap_or_else(|| fail(&format!("{key}: expected number, got {v}"), None))
            })
            .collect(),
        None => default.to_vec(),
    }
}

fn fmt_g(x: f64) -> String {
    if x == 0.0 {
        return "0".into();
    }
    let ax = x.abs();
    if ax >= 1e-4 && ax < 1e6 {
        let s = format!("{x:.6}");
        let s = s.trim_end_matches('0').trim_end_matches('.');
        s.to_string()
    } else {
        format!("{x:e}")
    }
}

// -----------------------------------------------------------------------------
// Special functions: Bessel J1, J2; spherical j_n, y_n + derivatives; Gauss-Legendre

/// Compute (J_1(x), J_2(x)) for x >= 0 to ~15 digits via Miller's downward recurrence
/// (and Hankel asymptotic for x > 100).
fn bessel_j1_j2(x: f64) -> (f64, f64) {
    let x = x.abs();
    if x == 0.0 {
        return (0.0, 0.0);
    }
    if x < 1e-4 {
        let x2 = x * x;
        let j1 = 0.5 * x * (1.0 - x2 / 8.0 + x2 * x2 / 192.0);
        let j2 = 0.125 * x2 * (1.0 - x2 / 12.0 + x2 * x2 / 384.0);
        return (j1, j2);
    }
    if x > 100.0 {
        let hankel = |nu: f64| -> f64 {
            let mu = 4.0 * nu * nu;
            let chi = x - (0.5 * nu + 0.25) * PI;
            let inv8x = 1.0 / (8.0 * x);
            let mut p = 1.0;
            let mut q = 0.0;
            let mut term = 1.0;
            for k in 1..16 {
                let m = (2 * k - 1) as f64;
                term *= (mu - m * m) * inv8x / (k as f64);
                if k % 2 == 1 {
                    let sgn = if (k / 2) % 2 == 0 { 1.0 } else { -1.0 };
                    q += sgn * term;
                } else {
                    let sgn = if (k / 2) % 2 == 0 { 1.0 } else { -1.0 };
                    p += sgn * term;
                }
                if term.abs() < 1e-16 {
                    break;
                }
            }
            (2.0 / (PI * x)).sqrt() * (p * chi.cos() - q * chi.sin())
        };
        return (hankel(1.0), hankel(2.0));
    }
    let m = ((x as usize) + 36).max(42);
    let mut f_next = 0.0f64;
    let mut f_curr = 1e-300f64;
    let mut sum_even = 0.0f64;
    let mut j0 = 0.0;
    let mut j1 = 0.0;
    let mut j2 = 0.0;
    for k in (1..=m).rev() {
        let f_prev = (2 * k) as f64 / x * f_curr - f_next;
        f_next = f_curr;
        f_curr = f_prev;
        if k - 1 == 2 {
            j2 = f_curr;
        } else if k - 1 == 1 {
            j1 = f_curr;
        } else if k - 1 == 0 {
            j0 = f_curr;
        }
        if (k - 1) > 0 && (k - 1) % 2 == 0 {
            sum_even += f_curr;
        }
        if f_curr.abs() > 1e100 {
            let s = 1e-100;
            f_curr *= s;
            f_next *= s;
            sum_even *= s;
            j0 *= s;
            j1 *= s;
            j2 *= s;
        }
    }
    let norm = j0 + 2.0 * sum_even;
    (j1 / norm, j2 / norm)
}

/// Spherical Bessel j_n(x), y_n(x) and derivatives j_n'(x), y_n'(x) for n = 0..=n_max.
fn spherical_bessel_all(n_max: usize, x: f64) -> (Vec<f64>, Vec<f64>, Vec<f64>, Vec<f64>) {
    let mut jn = vec![0.0; n_max + 1];
    let mut yn = vec![0.0; n_max + 1];
    let mut jd = vec![0.0; n_max + 1];
    let mut yd = vec![0.0; n_max + 1];

    // j0, j1 exact (with Taylor for small x)
    let (j0_exact, j1_exact) = if x < 0.05 {
        let x2 = x * x;
        let j0 = 1.0 - x2 / 6.0 + x2 * x2 / 120.0 - x2 * x2 * x2 / 5040.0
            + x2 * x2 * x2 * x2 / 362_880.0;
        let j1 = x
            * (1.0 / 3.0 - x2 / 30.0 + x2 * x2 / 840.0 - x2 * x2 * x2 / 45_360.0
                + x2 * x2 * x2 * x2 / 3_991_680.0);
        (j0, j1)
    } else {
        let (s, c) = x.sin_cos();
        (s / x, s / (x * x) - c / x)
    };

    // Downward recurrence for j_n(x)
    let m = n_max + (x as usize) + 35;
    let mut f_next = 0.0f64;
    let mut f_curr = 1e-300f64;
    let mut f_vals = vec![0.0; n_max + 1];
    for k in (1..=m).rev() {
        let f_prev = (2 * k + 1) as f64 / x * f_curr - f_next;
        f_next = f_curr;
        f_curr = f_prev;
        if k - 1 <= n_max {
            f_vals[k - 1] = f_curr;
        }
        if f_curr.abs() > 1e100 {
            let s = 1e-100;
            f_curr *= s;
            f_next *= s;
            for v in &mut f_vals {
                *v *= s;
            }
        }
    }
    let scale = if n_max >= 1 && j1_exact.abs() > j0_exact.abs() {
        j1_exact / f_vals[1]
    } else {
        j0_exact / f_vals[0]
    };
    for n in 0..=n_max {
        jn[n] = f_vals[n] * scale;
    }

    // Upward recurrence for y_n(x)
    let (s, c) = x.sin_cos();
    yn[0] = -c / x;
    if n_max >= 1 {
        yn[1] = -c / (x * x) - s / x;
    }
    for n in 1..n_max {
        yn[n + 1] = (2 * n + 1) as f64 / x * yn[n] - yn[n - 1];
    }

    // Derivatives: f_0'(x) = -f_1(x), f_n'(x) = f_{n-1}(x) - (n+1)/x * f_n(x)
    if n_max == 0 {
        jd[0] = -j1_exact;
        yd[0] = -(-c / (x * x) - s / x);
    } else {
        jd[0] = -jn[1];
        yd[0] = -yn[1];
        for n in 1..=n_max {
            let fac = (n + 1) as f64 / x;
            jd[n] = jn[n - 1] - fac * jn[n];
            yd[n] = yn[n - 1] - fac * yn[n];
        }
    }
    (jn, yn, jd, yd)
}

fn leggauss(n: usize) -> (Vec<f64>, Vec<f64>) {
    let mut x = vec![0.0; n];
    let mut w = vec![0.0; n];
    let m = n.div_ceil(2);
    for i in 0..m {
        let mut z = (PI * (i as f64 + 0.75) / (n as f64 + 0.5)).cos();
        let mut pp = 0.0;
        for _ in 0..20 {
            let mut p1 = 1.0;
            let mut p2 = 0.0;
            for j in 1..=n {
                let p3 = p2;
                p2 = p1;
                p1 = ((2 * j - 1) as f64 * z * p2 - (j - 1) as f64 * p3) / j as f64;
            }
            pp = n as f64 * (z * p1 - p2) / (z * z - 1.0);
            let dz = p1 / pp;
            z -= dz;
            if dz.abs() < 1e-15 {
                break;
            }
        }
        x[i] = -z;
        x[n - 1 - i] = z;
        let wi = 2.0 / ((1.0 - z * z) * pp * pp);
        w[i] = wi;
        w[n - 1 - i] = wi;
    }
    (x, w)
}

/// Dense complex linear system solver A x = b (Gaussian elimination with partial pivoting).
fn solve_complex_linear(mut a: Vec<Vec<C64>>, mut b: Vec<C64>) -> Vec<C64> {
    let n = b.len();
    for col in 0..n {
        let mut pivot = col;
        let mut max_v = a[col][col].norm_sqr();
        for row in (col + 1)..n {
            let v = a[row][col].norm_sqr();
            if v > max_v {
                max_v = v;
                pivot = row;
            }
        }
        if pivot != col {
            a.swap(col, pivot);
            b.swap(col, pivot);
        }
        let diag = a[col][col];
        for row in (col + 1)..n {
            let f = a[row][col] / diag;
            a[row][col] = C64::ZERO;
            for k in (col + 1)..n {
                let v = f * a[col][k];
                a[row][k] -= v;
            }
            let bv = f * b[col];
            b[row] -= bv;
        }
    }
    let mut x = vec![C64::ZERO; n];
    for i in (0..n).rev() {
        let mut s = b[i];
        for j in (i + 1)..n {
            s -= a[i][j] * x[j];
        }
        x[i] = s / a[i][i];
    }
    x
}

// -----------------------------------------------------------------------------
// Physics context

#[derive(Clone, Copy)]
struct Medium {
    rho: f64,
    c: f64,
    w: f64,
    k: f64,
    rho_p: f64,
    c_p: f64,
    sigma: f64,
    f1: f64,
    f2: f64,
}

impl Medium {
    fn gorkov_coeffs(&self, rr: f64) -> (f64, f64) {
        let r3 = rr * rr * rr;
        let k1 = PI / 3.0 * r3 * self.f1 / (self.rho * self.c * self.c);
        let k2 = PI * r3 * self.f2 / (2.0 * self.w * self.w * self.rho);
        (k1, k2)
    }

    fn mie_fluid_s(&self, n: usize, ka: f64) -> C64 {
        let kpa = ka * (self.c / self.c_p);
        let zrel = (self.rho * self.c) / (self.rho_p * self.c_p);
        let (jn_a, yn_a, jd_a, yd_a) = spherical_bessel_all(n, ka);
        let (jn_p, _, jd_p, _) = spherical_bessel_all(n, kpa);
        let jn = C64::re(jn_a[n]);
        let hn = C64(jn_a[n], yn_a[n]);
        let jnd = C64::re(jd_a[n]);
        let hnd = C64(jd_a[n], yd_a[n]);
        let jnp = C64::re(jn_p[n]);
        let jnpd = C64::re(jd_p[n]);
        (jnpd.scale(zrel) * jn - jnd * jnp) / (hnd * jnp - jnpd.scale(zrel) * hn)
    }

    fn scattering_coeffs(&self, rr: f64, model: &str) -> (C64, C64, C64, C64) {
        let ka = self.k * rr;
        let s0 = self.mie_fluid_s(0, ka);
        let s1 = self.mie_fluid_s(1, ka);
        if model == "rayleigh" {
            let r3 = rr * rr * rr;
            let a0 = C64::re(-self.f1 * self.k * self.k * r3 / 3.0);
            let a1 = C64::re(self.f2 * r3 / 2.0);
            (a0, a1, s0, s1)
        } else {
            let a0 = s0 / C64(0.0, self.k);
            let a1 = (C64(0.0, -3.0) * s1).scale(1.0 / (self.k * self.k * self.k));
            (a0, a1, s0, s1)
        }
    }

    fn exact_sphere(&self, p_amp: f64, ka: f64, khz: f64, nq: usize) -> (f64, Vec<f64>, Vec<f64>, Vec<f64>) {
        let a_ = ka / self.k;
        let n_max = (ka + 12.0).floor() as usize;
        let (jn, yn, jd, yd) = spherical_bessel_all(n_max, ka);
        let mut rn = vec![C64::ZERO; n_max + 1];
        let mut an_rn = vec![C64::ZERO; n_max + 1];
        let e_pos = C64::exp_i(khz);
        let e_neg = C64::exp_i(-khz);
        for n in 0..=n_max {
            let hn = C64(jn[n], yn[n]);
            let hd = C64(jd[n], yd[n]);
            let s = C64::re(-jd[n]) / hd;
            rn[n] = C64::re(jn[n]) + s * hn;
            let an = (e_pos * c_pow_i(n) + e_neg * c_pow_neg_i(n))
                .scale(p_amp * (2 * n + 1) as f64 * 0.5);
            an_rn[n] = an * rn[n];
        }
        let (xq, wq) = leggauss(nq);
        let mut p2 = vec![0.0; nq];
        let mut fz = 0.0;
        let inv_4rc2 = 1.0 / (4.0 * self.rho * self.c * self.c);
        let v_denom = C64(0.0, a_ * self.w * self.rho);
        let mut pn = vec![0.0; n_max + 1];
        for q in 0..nq {
            let x = xq[q];
            let sin_t = (1.0 - x * x).max(0.0).sqrt();
            pn[0] = 1.0;
            if n_max >= 1 {
                pn[1] = x;
            }
            for m in 2..=n_max {
                pn[m] = ((2 * m - 1) as f64 * x * pn[m - 1] - (m - 1) as f64 * pn[m - 2]) / m as f64;
            }
            let mut p_val = an_rn[0].scale(pn[0]);
            let mut dp_dth = C64::ZERO;
            for m in 1..=n_max {
                p_val += an_rn[m].scale(pn[m]);
                let dpm = -(m as f64) * (pn[m - 1] - x * pn[m]) / sin_t;
                dp_dth += an_rn[m].scale(dpm);
            }
            let v_th = dp_dth / v_denom;
            let p2_q = p_val.norm_sqr() * inv_4rc2 - 0.25 * self.rho * v_th.norm_sqr();
            p2[q] = p2_q;
            fz += wq[q] * p2_q * x;
        }
        fz *= -2.0 * PI * a_ * a_;
        (fz, p2, xq, wq)
    }

    fn gorkov_plane(&self, p_amp: f64, rr: f64, khz: f64, f1_: f64, f2_: f64) -> f64 {
        PI * self.k * rr.powi(3) * p_amp * p_amp * (f1_ / 3.0 + f2_ / 2.0) * (2.0 * khz).sin()
            / (self.rho * self.c * self.c)
    }

    fn exact_ratio(&self, ka: f64) -> f64 {
        let mut max_ex = 0.0f64;
        let mut max_gk = 0.0f64;
        let n = 40usize;
        let lo = 0.02;
        let hi = PI * 0.5 - 0.02;
        for i in 0..n {
            let h = lo + (hi - lo) * (i as f64 / (n - 1) as f64);
            let ex = self.exact_sphere(1.0, ka, h, 96).0.abs();
            let gk = self.gorkov_plane(1.0, ka / self.k, h, 1.0, 1.0).abs();
            max_ex = max_ex.max(ex);
            max_gk = max_gk.max(gk);
        }
        max_ex / max_gk
    }

    fn deformation(&self, p_eq: f64, rr: f64) -> (f64, f64, f64) {
        let (_, p2, xq, wq) = self.exact_sphere(p_eq, self.k * rr, PI * 0.5, 96);
        let mut s2 = 0.0;
        for i in 0..xq.len() {
            let p2_leg = 0.5 * (3.0 * xq[i] * xq[i] - 1.0);
            s2 += wq[i] * p2[i] * p2_leg;
        }
        s2 *= 2.5;
        let eps = -s2 * rr / (4.0 * self.sigma);
        let aspect_ratio = (1.0 - 0.5 * eps) / (1.0 + eps);
        let bond = s2.abs() * rr / self.sigma;
        (eps, aspect_ratio, bond)
    }
}

// -----------------------------------------------------------------------------
// Transducer Arrays

struct Arrays {
    pos: Vec<[f64; 3]>,
    axis: Vec<[f64; 3]>,
    amp: f64,
    a: f64,
    phase: Vec<f64>,
    k: f64,
}

impl Arrays {
    fn new(pos: Vec<[f64; 3]>, axis: Vec<[f64; 3]>, amp: f64, a: f64, k: f64) -> Self {
        let n = pos.len();
        Self {
            pos,
            axis,
            amp,
            a,
            phase: vec![0.0; n],
            k,
        }
    }

    /// Transfer value h[j] at point pt from transducer j with zero phase.
    #[inline]
    fn transfer_one(&self, j: usize, pt: [f64; 3]) -> C64 {
        let dx = pt[0] - self.pos[j][0];
        let dy = pt[1] - self.pos[j][1];
        let dz = pt[2] - self.pos[j][2];
        let dist = (dx * dx + dy * dy + dz * dz).sqrt().max(1e-9);
        let ax = self.axis[j];
        let cos_t = (dx * ax[0] + dy * ax[1] + dz * ax[2]) / dist;
        if cos_t <= 0.0 {
            return C64::ZERO;
        }
        let sin_t = (1.0 - cos_t * cos_t).clamp(0.0, 1.0).sqrt();
        let x = self.k * self.a * sin_t;
        let dir = if x < 1e-6 {
            1.0
        } else {
            2.0 * bessel_j1_j2(x).0 / x
        };
        C64::exp_i(self.k * dist).scale(self.amp * dir / dist)
    }

    fn field_one(&self, pt: [f64; 3]) -> C64 {
        let mut acc = C64::ZERO;
        for j in 0..self.pos.len() {
            let dx = pt[0] - self.pos[j][0];
            let dy = pt[1] - self.pos[j][1];
            let dz = pt[2] - self.pos[j][2];
            let dist = (dx * dx + dy * dy + dz * dz).sqrt().max(1e-9);
            let ax = self.axis[j];
            let cos_t = (dx * ax[0] + dy * ax[1] + dz * ax[2]) / dist;
            if cos_t <= 0.0 {
                continue;
            }
            let sin_t = (1.0 - cos_t * cos_t).clamp(0.0, 1.0).sqrt();
            let x = self.k * self.a * sin_t;
            let dir = if x < 1e-6 {
                1.0
            } else {
                2.0 * bessel_j1_j2(x).0 / x
            };
            acc += C64::exp_i(self.phase[j] + self.k * dist).scale(self.amp * dir / dist);
        }
        acc
    }

    fn field_and_grad_one(&self, pt: [f64; 3]) -> (C64, [C64; 3]) {
        let mut p_out = C64::ZERO;
        let mut gp_out = [C64::ZERO; 3];
        let ka = self.k * self.a;
        let ka2 = ka * ka;
        for j in 0..self.pos.len() {
            let dx = pt[0] - self.pos[j][0];
            let dy = pt[1] - self.pos[j][1];
            let dz = pt[2] - self.pos[j][2];
            let dist = (dx * dx + dy * dy + dz * dz).sqrt().max(1e-9);
            let inv_r = 1.0 / dist;
            let rx = dx * inv_r;
            let ry = dy * inv_r;
            let rz = dz * inv_r;
            let ax = self.axis[j];
            let cos_t = rx * ax[0] + ry * ax[1] + rz * ax[2];
            if cos_t <= 0.0 {
                continue;
            }
            let sin_t = (1.0 - cos_t * cos_t).clamp(0.0, 1.0).sqrt();
            let x = ka * sin_t;
            let (dir, j2_x2) = if x < 1e-4 {
                let x2 = x * x;
                let d_val = if x < 1e-6 {
                    1.0 - x2 / 8.0
                } else {
                    2.0 * bessel_j1_j2(x).0 / x
                };
                (d_val, 0.125 - x2 / 96.0)
            } else {
                let (j1, j2) = bessel_j1_j2(x);
                (2.0 * j1 / x, j2 / (x * x))
            };
            let w_jm = C64::exp_i(self.phase[j] + self.k * dist).scale(self.amp * inv_r);
            p_out += w_jm.scale(dir);
            let t_rhat = C64(
                -dir * inv_r - 2.0 * ka2 * j2_x2 * cos_t * cos_t * inv_r,
                dir * self.k,
            );
            let c_rhat = w_jm * t_rhat;
            let c_axis = w_jm.scale(2.0 * ka2 * j2_x2 * cos_t * inv_r);
            gp_out[0] += c_rhat.scale(rx) + c_axis.scale(ax[0]);
            gp_out[1] += c_rhat.scale(ry) + c_axis.scale(ax[1]);
            gp_out[2] += c_rhat.scale(rz) + c_axis.scale(ax[2]);
        }
        (p_out, gp_out)
    }

    fn p_gp_hess_one(&self, pt: [f64; 3], hh: f64) -> (C64, [C64; 3], [[C64; 3]; 3]) {
        let (p, gp) = self.field_and_grad_one(pt);
        let mut hp = [[C64::ZERO; 3]; 3];
        let inv_2h = 0.5 / hh;
        for ax in 0..3 {
            let mut pp = pt;
            let mut pm = pt;
            pp[ax] += hh;
            pm[ax] -= hh;
            let (_, gpp) = self.field_and_grad_one(pp);
            let (_, gpm) = self.field_and_grad_one(pm);
            for i in 0..3 {
                hp[i][ax] = (gpp[i] - gpm[i]).scale(inv_2h);
            }
        }
        for i in 0..3 {
            for j in (i + 1)..3 {
                let avg = (hp[i][j] + hp[j][i]).scale(0.5);
                hp[i][j] = avg;
                hp[j][i] = avg;
            }
        }
        (p, gp, hp)
    }
}

// -----------------------------------------------------------------------------
// Multiple scattering kernels

fn scat_field_and_grad(
    pts: &[[f64; 3]],
    src: &[[f64; 3]],
    m: &[C64],
    d: &[[C64; 3]],
    k: f64,
) -> (Vec<C64>, Vec<[C64; 3]>) {
    let n = pts.len();
    let mut p_out = vec![C64::ZERO; n];
    let mut gp_out = vec![[C64::ZERO; 3]; n];
    for i in 0..n {
        let pi = pts[i];
        let mut p_acc = C64::ZERO;
        let mut gp_acc = [C64::ZERO; 3];
        for j in 0..src.len() {
            let dv = [pi[0] - src[j][0], pi[1] - src[j][1], pi[2] - src[j][2]];
            let r = (dv[0] * dv[0] + dv[1] * dv[1] + dv[2] * dv[2]).sqrt();
            if r <= 1e-9 {
                continue;
            }
            let kr = k * r;
            let eikr = C64::exp_i(kr);
            let ir = 1.0 / r;
            let ir2 = ir * ir;
            let ir3 = ir2 * ir;
            let ir5 = ir3 * ir2;
            let w_v = (C64(1.0, -kr) * eikr).scale(ir3);
            let wpr = (C64(kr * kr - 3.0, 3.0 * kr) * eikr).scale(ir5);
            let dr = d[j][0].scale(dv[0]) + d[j][1].scale(dv[1]) + d[j][2].scale(dv[2]);
            p_acc += eikr.scale(ir) * m[j] + dr * w_v;
            let coeff_r = dr * wpr - w_v * m[j];
            for ax in 0..3 {
                gp_acc[ax] += coeff_r.scale(dv[ax]) + w_v * d[j][ax];
            }
        }
        p_out[i] = p_acc;
        gp_out[i] = gp_acc;
    }
    (p_out, gp_out)
}

fn scat_p_gp_hess(
    pts: &[[f64; 3]],
    src: &[[f64; 3]],
    m: &[C64],
    d: &[[C64; 3]],
    k: f64,
) -> (Vec<C64>, Vec<[C64; 3]>, Vec<[[C64; 3]; 3]>) {
    let n = pts.len();
    let mut p_out = vec![C64::ZERO; n];
    let mut gp_out = vec![[C64::ZERO; 3]; n];
    let mut hp_out = vec![[[C64::ZERO; 3]; 3]; n];
    for i in 0..n {
        let pi = pts[i];
        let mut p_acc = C64::ZERO;
        let mut gp_acc = [C64::ZERO; 3];
        let mut h_acc = [[C64::ZERO; 3]; 3];
        for j in 0..src.len() {
            let dv = [pi[0] - src[j][0], pi[1] - src[j][1], pi[2] - src[j][2]];
            let r = (dv[0] * dv[0] + dv[1] * dv[1] + dv[2] * dv[2]).sqrt();
            if r <= 1e-9 {
                continue;
            }
            let kr = k * r;
            let kr2 = kr * kr;
            let eikr = C64::exp_i(kr);
            let ir = 1.0 / r;
            let ir2 = ir * ir;
            let ir3 = ir2 * ir;
            let ir5 = ir3 * ir2;
            let ir7 = ir5 * ir2;
            let w_v = (C64(1.0, -kr) * eikr).scale(ir3);
            let wpr = (C64(kr2 - 3.0, 3.0 * kr) * eikr).scale(ir5);
            let wppr = (C64(15.0 - 6.0 * kr2, -15.0 * kr + kr2 * kr) * eikr).scale(ir7);
            let dr = d[j][0].scale(dv[0]) + d[j][1].scale(dv[1]) + d[j][2].scale(dv[2]);
            p_acc += eikr.scale(ir) * m[j] + dr * w_v;
            let coeff_r = dr * wpr - w_v * m[j];
            let rr_c = dr * wppr - wpr * m[j];
            for a in 0..3 {
                gp_acc[a] += coeff_r.scale(dv[a]) + w_v * d[j][a];
                h_acc[a][a] += coeff_r;
                for b in 0..3 {
                    h_acc[a][b] += rr_c.scale(dv[a] * dv[b])
                        + wpr * (d[j][a].scale(dv[b]) + d[j][b].scale(dv[a]));
                }
            }
        }
        p_out[i] = p_acc;
        gp_out[i] = gp_acc;
        hp_out[i] = h_acc;
    }
    (p_out, gp_out, hp_out)
}

fn solve_multiple_scattering(
    pts: &[[f64; 3]],
    p_inc: &[C64],
    gp_inc: &[[C64; 3]],
    a0: C64,
    a1: C64,
    k: f64,
    tol: f64,
    max_iter: usize,
) -> (Vec<C64>, Vec<[C64; 3]>, usize, bool) {
    let n = pts.len();
    if n <= 1 {
        return (p_inc.to_vec(), gp_inc.to_vec(), 0, true);
    }
    let max_gp = gp_inc
        .iter()
        .flat_map(|g| g.iter().map(|c| c.norm()))
        .fold(0.0f64, f64::max);
    let max_p = p_inc.iter().map(|c| c.norm()).fold(0.0f64, f64::max);
    let scale_p = max_gp / k + max_p + 1e-30;
    let scale_g = max_gp + 1e-30;

    let mut p_exc = p_inc.to_vec();
    let mut gp_exc = gp_inc.to_vec();
    let mut converged = false;
    let mut iters = 0usize;
    let mut m = vec![C64::ZERO; n];
    let mut d = vec![[C64::ZERO; 3]; n];
    for it in 1..=max_iter {
        iters = it;
        for i in 0..n {
            m[i] = a0 * p_exc[i];
            for ax in 0..3 {
                d[i][ax] = a1 * gp_exc[i][ax];
            }
        }
        let (p_sc, gp_sc) = scat_field_and_grad(pts, pts, &m, &d, k);
        let mut err_p = 0.0f64;
        let mut err_g = 0.0f64;
        for i in 0..n {
            let pn = p_inc[i] + p_sc[i];
            err_p = err_p.max((pn - p_exc[i]).norm());
            p_exc[i] = pn;
            for ax in 0..3 {
                let gn = gp_inc[i][ax] + gp_sc[i][ax];
                err_g = err_g.max((gn - gp_exc[i][ax]).norm());
                gp_exc[i][ax] = gn;
            }
        }
        let err = (err_p / scale_p).max(err_g / scale_g);
        if err < tol {
            converged = true;
            break;
        }
    }
    (p_exc, gp_exc, iters, converged)
}

fn solve_multiple_scattering_dense(
    pts: &[[f64; 3]],
    p_inc: &[C64],
    gp_inc: &[[C64; 3]],
    a0: C64,
    a1: C64,
    k: f64,
) -> (Vec<C64>, Vec<[C64; 3]>) {
    let m_n = pts.len();
    let dim = 4 * m_n;
    let mut a_mat = vec![vec![C64::ZERO; dim]; dim];
    for i in 0..dim {
        a_mat[i][i] = C64::ONE;
    }
    let mut rhs = vec![C64::ZERO; dim];
    for i in 0..m_n {
        rhs[4 * i] = p_inc[i];
        rhs[4 * i + 1] = gp_inc[i][0];
        rhs[4 * i + 2] = gp_inc[i][1];
        rhs[4 * i + 3] = gp_inc[i][2];
    }
    for j in 0..m_n {
        let mut m_u = vec![C64::ZERO; m_n];
        let mut d_u = vec![[C64::ZERO; 3]; m_n];
        m_u[j] = a0;
        let (ps, gps) = scat_field_and_grad(pts, pts, &m_u, &d_u, k);
        for i in 0..m_n {
            a_mat[4 * i][4 * j] -= ps[i];
            a_mat[4 * i + 1][4 * j] -= gps[i][0];
            a_mat[4 * i + 2][4 * j] -= gps[i][1];
            a_mat[4 * i + 3][4 * j] -= gps[i][2];
        }
        m_u[j] = C64::ZERO;
        for ax in 0..3 {
            d_u[j] = [C64::ZERO; 3];
            d_u[j][ax] = a1;
            let (ps, gps) = scat_field_and_grad(pts, pts, &m_u, &d_u, k);
            for i in 0..m_n {
                a_mat[4 * i][4 * j + 1 + ax] -= ps[i];
                a_mat[4 * i + 1][4 * j + 1 + ax] -= gps[i][0];
                a_mat[4 * i + 2][4 * j + 1 + ax] -= gps[i][1];
                a_mat[4 * i + 3][4 * j + 1 + ax] -= gps[i][2];
            }
        }
    }
    let sol = solve_complex_linear(a_mat, rhs);
    let mut p_out = vec![C64::ZERO; m_n];
    let mut gp_out = vec![[C64::ZERO; 3]; m_n];
    for i in 0..m_n {
        p_out[i] = sol[4 * i];
        gp_out[i] = [sol[4 * i + 1], sol[4 * i + 2], sol[4 * i + 3]];
    }
    (p_out, gp_out)
}

// -----------------------------------------------------------------------------
// Gor'kov finite-difference helpers & Nelder-Mead 3D

fn field_and_grad_fd<F: Fn([f64; 3]) -> C64>(field: &F, pt: [f64; 3], h: f64) -> (C64, [C64; 3]) {
    let p = field(pt);
    let mut gp = [C64::ZERO; 3];
    let inv_2h = 0.5 / h;
    for ax in 0..3 {
        let mut pp = pt;
        let mut pm = pt;
        pp[ax] += h;
        pm[ax] -= h;
        gp[ax] = (field(pp) - field(pm)).scale(inv_2h);
    }
    (p, gp)
}

fn gorkov_fd<F: Fn([f64; 3]) -> C64>(field: &F, pt: [f64; 3], k1: f64, k2: f64, h: f64) -> f64 {
    let (p, gp) = field_and_grad_fd(field, pt, h);
    let gp2 = gp[0].norm_sqr() + gp[1].norm_sqr() + gp[2].norm_sqr();
    k1 * p.norm_sqr() - k2 * gp2
}

fn gorkov_force_fd<F: Fn([f64; 3]) -> C64>(
    field: &F,
    pt: [f64; 3],
    k1: f64,
    k2: f64,
    h_grad: f64,
    h_force: f64,
) -> [f64; 3] {
    let mut f = [0.0; 3];
    let inv_2h = 0.5 / h_force;
    for ax in 0..3 {
        let mut pp = pt;
        let mut pm = pt;
        pp[ax] += h_force;
        pm[ax] -= h_force;
        f[ax] = -(gorkov_fd(field, pp, k1, k2, h_grad) - gorkov_fd(field, pm, k1, k2, h_grad))
            * inv_2h;
    }
    f
}

fn g_u_from_pgh(p: C64, gp: [C64; 3], hp: [[C64; 3]; 3], k1: f64, k2: f64) -> [f64; 3] {
    let mut out = [0.0; 3];
    let pc = p.conj();
    for j in 0..3 {
        let t1 = 2.0 * k1 * (pc * gp[j]).0;
        let mut t2 = 0.0;
        for i in 0..3 {
            t2 += (gp[i].conj() * hp[i][j]).0;
        }
        out[j] = t1 - 2.0 * k2 * t2;
    }
    out
}

/// 3D Nelder-Mead matching SciPy's standard simplex initialization and tolerances.
fn nelder_mead_3d<F: Fn([f64; 3]) -> f64>(
    f: F,
    x0: [f64; 3],
    xatol: f64,
    fatol: f64,
    maxiter: usize,
) -> [f64; 3] {
    let mut sim = [[0.0f64; 3]; 4];
    sim[0] = x0;
    for k in 0..3 {
        let mut y = x0;
        if y[k] != 0.0 {
            y[k] *= 1.05;
        } else {
            y[k] = 0.00025;
        }
        sim[k + 1] = y;
    }
    let mut fsim = [f(sim[0]), f(sim[1]), f(sim[2]), f(sim[3])];

    for _ in 0..maxiter {
        // Sort 4 vertices
        let mut ord = [0usize, 1, 2, 3];
        ord.sort_by(|&a, &b| fsim[a].total_cmp(&fsim[b]));
        let s0 = sim;
        let fs0 = fsim;
        for i in 0..4 {
            sim[i] = s0[ord[i]];
            fsim[i] = fs0[ord[i]];
        }
        let max_dx = (1..4)
            .flat_map(|i| (0..3).map(move |k| (sim[i][k] - sim[0][k]).abs()))
            .fold(0.0f64, f64::max);
        let max_df = (1..4)
            .map(|i| (fsim[i] - fsim[0]).abs())
            .fold(0.0f64, f64::max);
        if max_dx <= xatol && max_df <= fatol {
            break;
        }
        // Centroid of best 3
        let mut xbar = [0.0; 3];
        for i in 0..3 {
            for k in 0..3 {
                xbar[k] += sim[i][k] / 3.0;
            }
        }
        // Reflection
        let mut xr = [0.0; 3];
        for k in 0..3 {
            xr[k] = 2.0 * xbar[k] - sim[3][k];
        }
        let fxr = f(xr);
        if fxr < fsim[0] {
            // Expansion
            let mut xe = [0.0; 3];
            for k in 0..3 {
                xe[k] = 3.0 * xbar[k] - 2.0 * sim[3][k];
            }
            let fxe = f(xe);
            if fxe < fxr {
                sim[3] = xe;
                fsim[3] = fxe;
            } else {
                sim[3] = xr;
                fsim[3] = fxr;
            }
        } else if fxr < fsim[2] {
            sim[3] = xr;
            fsim[3] = fxr;
        } else {
            let mut do_shrink = false;
            if fxr < fsim[3] {
                // Outside contraction
                let mut xc = [0.0; 3];
                for k in 0..3 {
                    xc[k] = 1.5 * xbar[k] - 0.5 * sim[3][k];
                }
                let fxc = f(xc);
                if fxc <= fxr {
                    sim[3] = xc;
                    fsim[3] = fxc;
                } else {
                    do_shrink = true;
                }
            } else {
                // Inside contraction
                let mut xcc = [0.0; 3];
                for k in 0..3 {
                    xcc[k] = 0.5 * xbar[k] + 0.5 * sim[3][k];
                }
                let fxcc = f(xcc);
                if fxcc < fsim[3] {
                    sim[3] = xcc;
                    fsim[3] = fxcc;
                } else {
                    do_shrink = true;
                }
            }
            if do_shrink {
                for i in 1..4 {
                    for k in 0..3 {
                        sim[i][k] = sim[0][k] + 0.5 * (sim[i][k] - sim[0][k]);
                    }
                    fsim[i] = f(sim[i]);
                }
            }
        }
    }
    sim[0]
}

// -----------------------------------------------------------------------------
// Closed forms: evaporation, heating, wall transmission loss, SPL

fn buck_kpa(t: f64) -> f64 {
    0.61121 * ((18.678 - t / 234.5) * (t / (257.14 + t))).exp()
}

fn massman_d(t: f64) -> f64 {
    2.178e-5 * ((t + 273.15) / 273.15).powf(1.81)
}

fn evaporation(rho_p: f64, rr: f64, t: f64, rh: f64, sh: f64) -> Map<String, Value> {
    let es = buck_kpa(t) * 1e3;
    let cs = es * 0.018015 / (8.314462 * (t + 273.15));
    let dc = cs * (1.0 - rh);
    let d = massman_d(t);
    let mut m = Map::new();
    m.insert("vapour_pressure_kPa".into(), finite_json(es / 1e3));
    m.insert("vapour_density_kg_m3".into(), finite_json(cs));
    m.insert("diffusivity_m2_s".into(), finite_json(d));
    if dc <= 0.0 {
        m.insert("lifetime_s".into(), Value::Null);
        m.insert("time_to_lose_10pct_s".into(), Value::Null);
    } else {
        let life = rho_p * rr * rr / (sh * d * dc);
        m.insert("lifetime_s".into(), finite_json(life));
        m.insert(
            "time_to_lose_10pct_s".into(),
            finite_json(life * (1.0 - 0.9f64.powf(2.0 / 3.0))),
        );
    }
    m
}

fn heating(rho_p: f64, rr: f64, p_abs: f64, nu: f64, k_air: f64, c_l: f64) -> Map<String, Value> {
    let h = nu * k_air / (2.0 * rr);
    let area = 4.0 * PI * rr * rr;
    let mass = rho_p * (4.0 / 3.0) * PI * rr.powi(3);
    let mut m = Map::new();
    m.insert("steady_rise_K".into(), finite_json(p_abs / (h * area)));
    m.insert(
        "time_constant_s".into(),
        finite_json(mass * c_l / (h * area)),
    );
    m.insert("h_W_m2K".into(), finite_json(h));
    m
}

fn wall_tl(fr: f64, c: f64, wall: &Map<String, Value>) -> Map<String, Value> {
    let t = num(wall, "thickness_mm", Some(3.0), true, false) * 1e-3;
    let dens = num(wall, "density_kg_m3", Some(1190.0), true, false);
    let e = num(wall, "E_GPa", Some(3.2), true, false) * 1e9;
    let nu = num(wall, "poisson", Some(0.37), false, true);
    let eta = num(wall, "loss_factor", Some(0.03), true, false);
    let m_surf = dens * t;
    let dp = e * t.powi(3) / (12.0 * (1.0 - nu * nu));
    let fc = c * c / (2.0 * PI) * (m_surf / dp).sqrt();
    let mass_law = 20.0 * (fr * m_surf).log10() - 47.0;
    let (tl, regime) = if fr < fc {
        (mass_law, "below coincidence: mass law")
    } else {
        (
            mass_law + 10.0 * (2.0 * eta * fr / (PI * fc)).log10(),
            "above coincidence: mass law + 10 log10(2 eta f / (pi fc)) (Cremer)",
        )
    };
    let mut out = Map::new();
    out.insert("surface_density_kg_m2".into(), finite_json(m_surf));
    out.insert("coincidence_Hz".into(), finite_json(fc));
    out.insert("mass_law_dB".into(), finite_json(mass_law));
    out.insert("tl_dB".into(), finite_json(tl));
    out.insert("regime".into(), json!(regime));
    out
}

/// Sound pressure level of a pressure amplitude. A pressure under a nanopascal is a numerical
/// zero (a node of the field), and the level of rounding noise differs from machine to machine:
/// it is reported as the level of one nanopascal, about -89 dB.
fn spl(p_amp: f64) -> f64 {
    20.0 * (p_amp.max(1e-9) / 2.0f64.sqrt() / 20e-6).log10()
}

fn magma_color(t: f64) -> Rgb<u8> {
    const STOPS: [(f64, [f64; 3]); 6] = [
        (0.0, [0.001, 0.000, 0.014]),
        (0.2, [0.165, 0.067, 0.365]),
        (0.4, [0.447, 0.122, 0.506]),
        (0.6, [0.716, 0.215, 0.475]),
        (0.8, [0.945, 0.376, 0.365]),
        (1.0, [0.987, 0.991, 0.749]),
    ];
    let t = if t.is_finite() { t.clamp(0.0, 1.0) } else { 0.0 };
    for w in STOPS.windows(2) {
        if t <= w[1].0 {
            let f = (t - w[0].0) / (w[1].0 - w[0].0);
            return Rgb([
                ((w[0].1[0] + f * (w[1].1[0] - w[0].1[0])) * 255.0).round() as u8,
                ((w[0].1[1] + f * (w[1].1[1] - w[0].1[1])) * 255.0).round() as u8,
                ((w[0].1[2] + f * (w[1].1[2] - w[0].1[2])) * 255.0).round() as u8,
            ]);
        }
    }
    Rgb([252, 253, 191])
}

// -----------------------------------------------------------------------------
// Levitator trap record

struct TrapDetail {
    target_mm: [f64; 3],
    equilibrium_mm: [f64; 3],
    offset_mm: f64,
    scat_shift_mm: f64,
    with_gravity_mm: [f64; 3],
    sag_mm: f64,
    found: bool,
    held: bool,
    restoring: [f64; 6], // x+, x-, y+, y-, z+, z-
    up_n: f64,
    lateral_n: f64,
    sf_vertical: f64,
    lateral_accel_g: f64,
    stiff: [f64; 3],
    trap_hz: [Option<f64>; 3],
    node_pa: f64,
    standing_amp_pa: f64,
    aspect_ratio: f64,
    eps: f64,
    acoustic_bond: f64,
    nearest_trap_mm: Option<f64>,
    barrier_j: Option<f64>,
    barrier_over_weight_mm: Option<f64>,
    separate: Option<bool>,
}

impl TrapDetail {
    fn to_json(&self) -> Value {
        let mut m = Map::new();
        m.insert("target_mm".into(), json!(self.target_mm));
        m.insert("equilibrium_mm".into(), json!(self.equilibrium_mm));
        m.insert("offset_mm".into(), finite_json(self.offset_mm));
        m.insert("scat_shift_mm".into(), finite_json(self.scat_shift_mm));
        m.insert("with_gravity_mm".into(), json!(self.with_gravity_mm));
        m.insert("sag_mm".into(), finite_json(self.sag_mm));
        m.insert("found".into(), json!(self.found));
        m.insert("held".into(), json!(self.held));
        m.insert(
            "restoring_N".into(),
            json!({
                "x+": finite_json(self.restoring[0]),
                "x-": finite_json(self.restoring[1]),
                "y+": finite_json(self.restoring[2]),
                "y-": finite_json(self.restoring[3]),
                "z+": finite_json(self.restoring[4]),
                "z-": finite_json(self.restoring[5]),
            }),
        );
        m.insert("up_N".into(), finite_json(self.up_n));
        m.insert("lateral_N".into(), finite_json(self.lateral_n));
        m.insert("sf_vertical".into(), finite_json(self.sf_vertical));
        m.insert("lateral_accel_g".into(), finite_json(self.lateral_accel_g));
        m.insert(
            "stiffness_N_per_m".into(),
            json!({
                "x": finite_json(self.stiff[0]),
                "y": finite_json(self.stiff[1]),
                "z": finite_json(self.stiff[2]),
            }),
        );
        m.insert(
            "trap_Hz".into(),
            json!({
                "x": self.trap_hz[0].map(finite_json).unwrap_or(Value::Null),
                "y": self.trap_hz[1].map(finite_json).unwrap_or(Value::Null),
                "z": self.trap_hz[2].map(finite_json).unwrap_or(Value::Null),
            }),
        );
        m.insert("node_Pa".into(), finite_json(self.node_pa));
        m.insert(
            "standing_amplitude_Pa".into(),
            finite_json(self.standing_amp_pa),
        );
        m.insert("aspect_ratio".into(), finite_json(self.aspect_ratio));
        m.insert("eps".into(), finite_json(self.eps));
        m.insert("acoustic_bond".into(), finite_json(self.acoustic_bond));
        if let Some(nn) = self.nearest_trap_mm {
            m.insert("nearest_trap_mm".into(), finite_json(nn));
            m.insert(
                "barrier_J".into(),
                finite_json(self.barrier_j.unwrap_or(0.0)),
            );
            m.insert(
                "barrier_over_weight_mm".into(),
                finite_json(self.barrier_over_weight_mm.unwrap_or(0.0)),
            );
            m.insert("separate".into(), json!(self.separate.unwrap_or(true)));
        }
        Value::Object(m)
    }
}

fn norm3(v: [f64; 3]) -> f64 {
    (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt()
}

fn parse_traps_array(v: &Value) -> Vec<[f64; 3]> {
    let arr = v
        .as_array()
        .unwrap_or_else(|| fail("traps and frames take lists of [x, y, z] in mm", None));
    arr.iter()
        .map(|row| {
            let r = row
                .as_array()
                .filter(|a| a.len() == 3)
                .unwrap_or_else(|| fail("traps and frames take lists of [x, y, z] in mm", None));
            let x = r[0]
                .as_f64()
                .unwrap_or_else(|| fail("traps coordinate must be a number", None));
            let y = r[1]
                .as_f64()
                .unwrap_or_else(|| fail("traps coordinate must be a number", None));
            let z = r[2]
                .as_f64()
                .unwrap_or_else(|| fail("traps coordinate must be a number", None));
            [x * 1e-3, y * 1e-3, z * 1e-3]
        })
        .collect()
}

fn parse_shift_matrix(v: &Value, nx: usize, ny: usize) -> Vec<f64> {
    let nt = nx * ny;
    let arr = v
        .as_array()
        .unwrap_or_else(|| fail("column_shifts_mm must be an array", None));
    let mut flat = Vec::with_capacity(nt);
    if arr.len() == nx && arr.first().is_some_and(Value::is_array) {
        for row in arr {
            let r = row
                .as_array()
                .filter(|a| a.len() == ny)
                .unwrap_or_else(|| {
                    fail(
                        &format!("column_shifts_mm must have shape ({nx}, {ny}) or length {nt}"),
                        None,
                    )
                });
            for x in r {
                flat.push(
                    x.as_f64()
                        .unwrap_or_else(|| fail("column_shifts_mm entry must be a number", None))
                        * 1e-3,
                );
            }
        }
    } else if arr.len() == nt {
        for x in arr {
            flat.push(
                x.as_f64()
                    .unwrap_or_else(|| fail("column_shifts_mm entry must be a number", None))
                    * 1e-3,
            );
        }
    } else {
        fail(
            &format!("column_shifts_mm must have shape ({nx}, {ny}) or length {nt}"),
            None,
        );
    }
    let mut doubled = Vec::with_capacity(2 * nt);
    doubled.extend_from_slice(&flat);
    doubled.extend_from_slice(&flat);
    doubled
}

// -----------------------------------------------------------------------------
// Main

fn main() {
    let req = Request::read();
    let inputs = &req.inputs;
    let _ = fs::create_dir_all("out");

    let mode = req.str("mode").unwrap_or("levitator");
    let f = num(inputs, "frequency_Hz", Some(40000.0), true, false);
    let rho = num(inputs, "air_density_kg_m3", Some(1.204), true, false);
    let c = num(inputs, "sound_speed_m_s", Some(343.2), true, false);
    let w = 2.0 * PI * f;
    let k = w / c;
    let lam = c / f;

    let drop = sub_obj(inputs, "drop");
    let r = num(drop, "radius_mm", Some(0.5), true, false) * 1e-3;
    let rho_p = num(drop, "density_kg_m3", Some(998.0), true, false);
    let c_p = num(drop, "sound_speed_m_s", Some(1482.0), true, false);
    let sigma = num(drop, "surface_tension_N_m", Some(0.0728), true, false);
    let f1 = 1.0 - (rho * c * c) / (rho_p * c_p * c_p);
    let f2 = 2.0 * (rho_p - rho) / (2.0 * rho_p + rho);
    let mass = rho_p * (4.0 / 3.0) * PI * r.powi(3);
    let weight = mass * G;

    let med = Medium {
        rho,
        c,
        w,
        k,
        rho_p,
        c_p,
        sigma,
        f1,
        f2,
    };

    let mut values = Map::new();
    values.insert("mode".into(), json!(mode));
    values.insert("frequency_Hz".into(), finite_json(f));
    values.insert("wavelength_mm".into(), finite_json(lam * 1e3));

    match mode {
        "piston" => {
            let a = num(inputs, "piston_radius_mm", Some(4.5), true, false) * 1e-3;
            let u0 = num(inputs, "velocity_m_s", Some(1.0), true, false);
            let nr = num(inputs, "rings", Some(120.0), true, false) as usize;
            let nphi = num(inputs, "sectors", Some(160.0), true, false) as usize;
            let dr = a / nr as f64;
            let dphi = 2.0 * PI / nphi as f64;

            let mut src_x = Vec::with_capacity(nr * nphi);
            let mut src_y = Vec::with_capacity(nr * nphi);
            let mut ds = Vec::with_capacity(nr * nphi);
            for ir in 0..nr {
                let rr = (ir as f64 + 0.5) * dr;
                let area = dr * dphi * rr;
                for ip in 0..nphi {
                    let ph = (ip as f64 + 0.5) * dphi;
                    src_x.push(rr * ph.cos());
                    src_y.push(rr * ph.sin());
                    ds.push(area);
                }
            }
            let pref = C64(0.0, -w * rho * u0 / (2.0 * PI));
            let rayleigh = |pt: [f64; 3]| -> C64 {
                let mut acc = C64::ZERO;
                for i in 0..src_x.len() {
                    let dx = pt[0] - src_x[i];
                    let dy = pt[1] - src_y[i];
                    let dz = pt[2];
                    let d = (dx * dx + dy * dy + dz * dz).sqrt();
                    acc += C64::exp_i(k * d).scale(ds[i] / d);
                }
                pref * acc
            };

            let zs_mm = f64_vec(inputs, "axis_mm", &[5.0, 20.0, 100.0]);
            let mut rows = Map::new();
            let mut worst_axis = 0.0f64;
            for z_mm in zs_mm {
                let z = z_mm * 1e-3;
                let num_p = rayleigh([0.0, 0.0, z]).norm();
                let exact = 2.0 * rho * c * u0 * (k * ((z * z + a * a).sqrt() - z) * 0.5).sin().abs();
                let rel = (num_p / exact - 1.0).abs();
                worst_axis = worst_axis.max(rel);
                rows.insert(
                    format!("z{}mm", fmt_g(z_mm)),
                    json!({
                        "rayleigh_Pa": finite_json(num_p),
                        "exact_Pa": finite_json(exact),
                        "rel_err": finite_json(rel),
                    }),
                );
            }

            let r_ff = num(inputs, "far_mm", Some(100.0), true, false) * 1e-3;
            let arr = Arrays::new(
                vec![[0.0, 0.0, 0.0]],
                vec![[0.0, 0.0, 1.0]],
                rho * c * u0 * k * a * a * 0.5,
                a,
                k,
            );
            let angles = f64_vec(inputs, "angles_deg", &[0.0, 10.0, 20.0, 30.0, 40.0]);
            let mut worst_dir = 0.0f64;
            for th in angles {
                let t = th.to_radians();
                let pt = [r_ff * t.sin(), 0.0, r_ff * t.cos()];
                let model = arr.field_one(pt).norm();
                let ray = rayleigh(pt).norm();
                let rel = (model / ray - 1.0).abs();
                worst_dir = worst_dir.max(rel);
                rows.insert(
                    format!("theta{}", fmt_g(th)),
                    json!({
                        "model_Pa": finite_json(model),
                        "rayleigh_Pa": finite_json(ray),
                        "rel_err": finite_json(rel),
                    }),
                );
            }
            values.insert("axis_worst_rel_err".into(), finite_json(worst_axis));
            values.insert("directivity_worst_rel_err".into(), finite_json(worst_dir));
            values.insert("points".into(), Value::Object(rows));
            values.insert(
                "rayleigh_distance_mm".into(),
                finite_json(a * a / lam * 1e3),
            );
        }

        "plane_wave" => {
            let p_amp = num(inputs, "amplitude_Pa", Some(1000.0), true, false);
            let khz = num(inputs, "kz", Some(PI / 4.0), false, true);
            let plane = |pt: [f64; 3]| -> C64 { C64::re(p_amp * (k * pt[2]).cos()) };
            let (k1, k2) = med.gorkov_coeffs(r);
            let fz = gorkov_force_fd(&plane, [0.0, 0.0, khz / k], k1, k2, lam / 400.0, lam / 200.0)[2];
            let closed = med.gorkov_plane(p_amp, r, khz, f1, f2);
            let mut best_u = f64::INFINITY;
            let mut zmin = 0.0;
            for i in 0..400 {
                let kz = 0.05 + (PI - 0.1) * (i as f64 / 399.0);
                let z = kz / k;
                let u = gorkov_fd(&plane, [0.0, 0.0, z], k1, k2, lam / 400.0);
                if u < best_u {
                    best_u = u;
                    zmin = z;
                }
            }
            values.insert("force_N".into(), finite_json(fz));
            values.insert("closed_form_N".into(), finite_json(closed));
            values.insert("rel_err".into(), finite_json((fz / closed - 1.0).abs()));
            values.insert("f1".into(), finite_json(f1));
            values.insert("f2".into(), finite_json(f2));
            values.insert("trap_kz".into(), finite_json(k * zmin));
            values.insert(
                "trap_offset_from_node_mm".into(),
                finite_json((zmin - PI / (2.0 * k)) * 1e3),
            );
        }

        "exact" => {
            let p_amp = num(inputs, "amplitude_Pa", Some(1000.0), true, false);
            let kas = f64_vec(inputs, "ka", &[0.05, 0.2, 0.5, 0.73, 1.0]);
            let mut rows = Map::new();
            let mut ratio_small = None;
            for ka_ in kas {
                let khz = PI / 4.0;
                let fe = med.exact_sphere(p_amp, ka_, khz, 96).0;
                let fg = med.gorkov_plane(p_amp, ka_ / k, khz, 1.0, 1.0);
                let rq = fe / fg;
                if ratio_small.is_none() {
                    ratio_small = Some(rq);
                }
                rows.insert(
                    format!("ka{}", fmt_g(ka_)),
                    json!({
                        "ka": finite_json(ka_),
                        "exact_N": finite_json(fe),
                        "gorkov_N": finite_json(fg),
                        "ratio_at_quarter": finite_json(rq),
                        "max_ratio": finite_json(med.exact_ratio(ka_)),
                    }),
                );
            }
            values.insert("table".into(), Value::Object(rows));
            if let Some(rs) = ratio_small {
                values.insert("ratio_small".into(), finite_json(rs));
            }
        }

        "focus" => {
            let n = num(inputs, "n", Some(16.0), true, false) as usize;
            let pitch = num(inputs, "pitch_mm", Some(10.5), true, false) * 1e-3;
            let a = num(inputs, "piston_radius_mm", Some(4.5), true, false) * 1e-3;
            let amp = num(inputs, "p0_Pa_m", Some(5.0), true, false);
            let hs = num(inputs, "separation_mm", Some(180.0), true, false) * 1e-3;
            let tgt_v = f64_vec(inputs, "target_mm", &[12.0, -7.0, 60.0]);
            let tgt = [tgt_v[0] * 1e-3, tgt_v[1] * 1e-3, tgt_v[2] * 1e-3];

            let xs: Vec<f64> = (0..n)
                .map(|i| (i as f64 - (n as f64 - 1.0) * 0.5) * pitch)
                .collect();
            let mut pos = Vec::with_capacity(n * n);
            for &y in &xs {
                for &x in &xs {
                    pos.push([x, y, 0.0]);
                }
            }
            let mut one = Arrays::new(pos.clone(), vec![[0.0, 0.0, 1.0]; n * n], amp, a, k);
            let mut sum_h = 0.0;
            for j in 0..(n * n) {
                let h = one.transfer_one(j, tgt);
                one.phase[j] = -h.arg();
                sum_h += h.norm();
            }
            let pf = one.field_one(tgt).norm();
            values.insert("single_focus_ratio".into(), finite_json(pf / sum_h));

            let mut pos2 = Vec::with_capacity(2 * n * n);
            let mut axis2 = Vec::with_capacity(2 * n * n);
            for &p in &pos {
                pos2.push([p[0], p[1], hs * 0.5]);
                axis2.push([0.0, 0.0, -1.0]);
            }
            for &p in &pos {
                pos2.push([p[0], p[1], -hs * 0.5]);
                axis2.push([0.0, 0.0, 1.0]);
            }
            let mut two = Arrays::new(pos2, axis2, amp, a, k);
            let tm = [tgt[0], tgt[1], 0.0];
            let mut sum_h2 = 0.0;
            for j in 0..(2 * n * n) {
                let h = two.transfer_one(j, tm);
                two.phase[j] = -h.arg() + if j >= n * n { PI } else { 0.0 };
                sum_h2 += h.norm();
            }
            let p_node = two.field_one(tm).norm();
            values.insert("twin_node_ratio".into(), finite_json(p_node / sum_h2));
            values.insert("focus_Pa".into(), finite_json(pf));
        }

        "enclosure" => {
            let wall = sub_obj(inputs, "wall");
            for (kk, vv) in wall_tl(f, c, wall) {
                values.insert(kk, vv);
            }
        }

        "evaporation" => {
            let t = num(inputs, "temperature_C", Some(25.0), false, true);
            let rh = num(inputs, "humidity", Some(0.5), false, true);
            let sh = num(inputs, "sherwood", Some(2.0), true, false);
            for (kk, vv) in evaporation(rho_p, r, t, rh, sh) {
                values.insert(kk, vv);
            }
            values.insert("temperature_C".into(), finite_json(t));
        }

        "scattering" => {
            let p_amp = num(inputs, "amplitude_Pa", Some(1000.0), true, false);
            let ka_in = num(inputs, "scattering_ka", Some(0.05), true, false);
            let rr = ka_in / k;
            let sc_model = req.str("scattering_model").unwrap_or("rayleigh");
            if sc_model != "mie" && sc_model != "rayleigh" {
                fail(
                    &format!("scattering_model {sc_model:?}: give mie or rayleigh"),
                    None,
                );
            }
            let (a0, a1, s0, s1) = med.scattering_coeffs(rr, sc_model);
            let (k1, k2) = med.gorkov_coeffs(rr);
            let e0 = p_amp * p_amp / (2.0 * rho * c * c);
            let passivity_err = (s0.0 + s0.norm_sqr())
                .abs()
                .max((s1.0 + s1.norm_sqr()).abs());

            let seps = f64_vec(inputs, "separations_lam", &[0.05, 0.25, 0.5, 1.0, 1.5, 2.0]);
            let z_node = PI / (2.0 * k);
            let mut node_rows = Map::new();
            let mut anti_rows = Map::new();
            let mut worst_node = 0.0f64;
            let mut worst_anti = 0.0f64;

            for mult in seps {
                let d_ = mult * lam;
                let kr_ = k * d_;
                // Nodal plane
                let r2 = [[0.0, 0.0, z_node]];
                let r1 = [[d_, 0.0, z_node]];
                let m2 = [C64::ZERO];
                let d2 = [[C64::ZERO, C64::ZERO, a1.scale(-k * p_amp)]];
                let (ps, gps, hps) = scat_p_gp_hess(&r1, &r2, &m2, &d2, k);
                let gp_tot = [gps[0][0], gps[0][1], C64::re(-k * p_amp) + gps[0][2]];
                let fx_num = -g_u_from_pgh(ps[0], gp_tot, hps[0], k1, k2)[0];
                let fx_sb = PI * e0 * f2 * f2 * rr.powi(6)
                    * ((kr_ * kr_ - 3.0) * kr_.cos() - 3.0 * kr_ * kr_.sin())
                    / d_.powi(4);
                let rel_n = (fx_num / fx_sb - 1.0).abs();
                worst_node = worst_node.max(rel_n);
                node_rows.insert(
                    format!("d{}lam", fmt_g(mult)),
                    json!({
                        "d_lam": finite_json(mult),
                        "num_N": finite_json(fx_num),
                        "closed_form_N": finite_json(fx_sb),
                        "rel_err": finite_json(rel_n),
                    }),
                );

                // Antinode plane
                let r2a = [[0.0, 0.0, 0.0]];
                let r1a = [[d_, 0.0, 0.0]];
                let m2a = [a0.scale(p_amp)];
                let d2a = [[C64::ZERO; 3]];
                let (psa, gpsa, hpsa) = scat_p_gp_hess(&r1a, &r2a, &m2a, &d2a, k);
                let p_tota = C64::re(p_amp) + psa[0];
                let mut hp_tota = hpsa[0];
                hp_tota[2][2] += C64::re(-k * k * p_amp);
                let fx_numa = -g_u_from_pgh(p_tota, gpsa[0], hp_tota, k1, k2)[0];
                let fx_sba = -(4.0 * PI / 9.0) * e0 * f1 * f1 * k * k * rr.powi(6)
                    * (kr_ * kr_.sin() + kr_.cos())
                    / (d_ * d_);
                let rel_a = (fx_numa / fx_sba - 1.0).abs();
                worst_anti = worst_anti.max(rel_a);
                anti_rows.insert(
                    format!("d{}lam", fmt_g(mult)),
                    json!({
                        "d_lam": finite_json(mult),
                        "num_N": finite_json(fx_numa),
                        "closed_form_N": finite_json(fx_sba),
                        "rel_err": finite_json(rel_a),
                    }),
                );
            }

            // Near-field axial vs transverse dipole ratio at d = 0.01 lam
            let d_nf = 0.01 * lam;
            let r2_nf = [[0.0, 0.0, z_node]];
            let d2_nf = [[C64::ZERO, C64::ZERO, a1.scale(-k * p_amp)]];
            let (ps_t, gps_t, hps_t) =
                scat_p_gp_hess(&[[d_nf, 0.0, z_node]], &r2_nf, &[C64::ZERO], &d2_nf, k);
            let f_trans = -g_u_from_pgh(
                ps_t[0],
                [gps_t[0][0], gps_t[0][1], C64::re(-k * p_amp) + gps_t[0][2]],
                hps_t[0],
                k1,
                k2,
            )[0];
            let z1_ax = z_node + d_nf;
            let p_inc_ax = C64::re(p_amp * (k * z1_ax).cos());
            let gp_inc_ax = [C64::ZERO, C64::ZERO, C64::re(-k * p_amp * (k * z1_ax).sin())];
            let mut hp_inc_ax = [[C64::ZERO; 3]; 3];
            hp_inc_ax[2][2] = C64::re(-k * k * p_amp * (k * z1_ax).cos());
            let (ps_a, gps_a, hps_a) =
                scat_p_gp_hess(&[[0.0, 0.0, z1_ax]], &r2_nf, &[C64::ZERO], &d2_nf, k);
            let mut hp_tot_a = hp_inc_ax;
            for i in 0..3 {
                for j in 0..3 {
                    hp_tot_a[i][j] += hps_a[0][i][j];
                }
            }
            let f_ax_tot = -g_u_from_pgh(
                p_inc_ax + ps_a[0],
                [
                    gp_inc_ax[0] + gps_a[0][0],
                    gp_inc_ax[1] + gps_a[0][1],
                    gp_inc_ax[2] + gps_a[0][2],
                ],
                hp_tot_a,
                k1,
                k2,
            )[2];
            let f_ax_pri = -g_u_from_pgh(p_inc_ax, gp_inc_ax, hp_inc_ax, k1, k2)[2];
            let axial_ratio = (f_ax_tot - f_ax_pri) / f_trans;

            // 8-sphere 3D cluster: iterative vs dense
            let (a0_m, a1_m, _, _) = med.scattering_coeffs(rr, "mie");
            let sp_xy = 10.5e-3;
            let sp_z = 5.256e-3;
            let mut pts8 = Vec::with_capacity(8);
            for sx in [-1.0, 1.0] {
                for sy in [-1.0, 1.0] {
                    for sz in [-1.0, 1.0] {
                        pts8.push([sx * sp_xy * 0.5, sy * sp_xy * 0.5, sz * sp_z * 0.5 + z_node]);
                    }
                }
            }
            let p_inc8: Vec<C64> = pts8.iter().map(|p| C64::re(p_amp * (k * p[2]).cos())).collect();
            let gp_inc8: Vec<[C64; 3]> = pts8
                .iter()
                .map(|p| [C64::ZERO, C64::ZERO, C64::re(-k * p_amp * (k * p[2]).sin())])
                .collect();
            let (p_it, gp_it, n_it, conv_it) =
                solve_multiple_scattering(&pts8, &p_inc8, &gp_inc8, a0_m, a1_m, k, 1e-11, 60);
            let (p_dn, gp_dn) =
                solve_multiple_scattering_dense(&pts8, &p_inc8, &gp_inc8, a0_m, a1_m, k);
            let max_gp_dn = gp_dn
                .iter()
                .flat_map(|g| g.iter().map(|c| c.norm()))
                .fold(0.0f64, f64::max);
            let max_p_dn = p_dn.iter().map(|c| c.norm()).fold(0.0f64, f64::max);
            let scale_v = max_gp_dn / k + max_p_dn;
            let err_p = p_it
                .iter()
                .zip(p_dn.iter())
                .map(|(&a, &b)| (a - b).norm())
                .fold(0.0f64, f64::max)
                / scale_v;
            let err_g = gp_it
                .iter()
                .zip(gp_dn.iter())
                .flat_map(|(a, b)| (0..3).map(move |ax| (a[ax] - b[ax]).norm()))
                .fold(0.0f64, f64::max)
                / max_gp_dn;
            let multi_err = err_p.max(err_g);

            values.insert("ka".into(), finite_json(ka_in));
            values.insert("scattering_model".into(), json!(sc_model));
            values.insert("passivity_err".into(), finite_json(passivity_err));
            values.insert("node_worst_rel_err".into(), finite_json(worst_node));
            values.insert("antinode_worst_rel_err".into(), finite_json(worst_anti));
            values.insert("axial_to_transverse_ratio".into(), finite_json(axial_ratio));
            values.insert("multi_solve_rel_err".into(), finite_json(multi_err));
            values.insert("multi_solve_iters".into(), json!(n_it));
            values.insert("multi_solve_converged".into(), json!(conv_it));
            values.insert("node_table".into(), Value::Object(node_rows));
            values.insert("antinode_table".into(), Value::Object(anti_rows));
        }

        "levitator" => {
            let arr_in = sub_obj(inputs, "array");
            let nx = num(arr_in, "nx", Some(16.0), true, false) as usize;
            let ny = num(arr_in, "ny", Some(16.0), true, false) as usize;
            let pitch = num(arr_in, "pitch_mm", Some(10.5), true, false) * 1e-3;
            let a = num(arr_in, "piston_radius_mm", Some(4.5), true, false) * 1e-3;
            let amp = num(arr_in, "p0_Pa_m", Some(5.0), true, false);
            let hs = num(arr_in, "separation_mm", Some(120.0), true, false) * 1e-3;

            let phasing = req.str("phasing").unwrap_or("nearest");
            if !matches!(phasing, "global" | "nearest" | "tiles" | "crystal") {
                fail(
                    &format!("phasing {phasing:?}: give global, nearest, tiles or crystal"),
                    None,
                );
            }
            let tile_n = num(inputs, "tile_n", Some(4.0), true, false) as usize;
            let pattern = req.str("trap_phase_pattern").unwrap_or("zero");
            if !matches!(pattern, "zero" | "checker" | "quad") {
                fail(
                    &format!("trap_phase_pattern {pattern:?}: give zero, checker or quad"),
                    None,
                );
            }
            let use_scattering = req.bool("scattering").unwrap_or(false);
            let sc_model = req.str("scattering_model").unwrap_or("mie");
            if sc_model != "mie" && sc_model != "rayleigh" {
                fail(
                    &format!("scattering_model {sc_model:?}: give mie or rayleigh"),
                    None,
                );
            }
            let col_shifts_in = inputs.get("column_shifts_mm").filter(|v| !v.is_null());
            let frame_shifts_in = inputs
                .get("frame_shifts_mm")
                .and_then(Value::as_array);

            let xs: Vec<f64> = (0..nx)
                .map(|i| (i as f64 - (nx as f64 - 1.0) * 0.5) * pitch)
                .collect();
            let ys: Vec<f64> = (0..ny)
                .map(|j| (j as f64 - (ny as f64 - 1.0) * 0.5) * pitch)
                .collect();
            let nt = nx * ny;
            let mut pos = Vec::with_capacity(2 * nt);
            let mut axis = Vec::with_capacity(2 * nt);
            let mut is_bottom = Vec::with_capacity(2 * nt);
            let mut col_gi = Vec::with_capacity(2 * nt);
            let mut col_gj = Vec::with_capacity(2 * nt);
            for half in 0..2 {
                let z = if half == 0 { hs * 0.5 } else { -hs * 0.5 };
                let az = if half == 0 { -1.0 } else { 1.0 };
                let bot = half == 1;
                for i in 0..nx {
                    for j in 0..ny {
                        pos.push([xs[i], ys[j], z]);
                        axis.push([0.0, 0.0, az]);
                        is_bottom.push(bot);
                        col_gi.push(i);
                        col_gj.push(j);
                    }
                }
            }
            let mut arrays = Arrays::new(pos.clone(), axis, amp, a, k);

            let base_traps: Vec<[f64; 3]> = match inputs.get("traps") {
                Some(Value::String(s)) if s == "plate" => {
                    let mut out = Vec::new();
                    let mut i0 = 0;
                    while i0 + tile_n <= nx {
                        let mut j0 = 0;
                        while j0 + tile_n <= ny {
                            let xm = xs[i0..i0 + tile_n].iter().sum::<f64>() / tile_n as f64;
                            let ym = ys[j0..j0 + tile_n].iter().sum::<f64>() / tile_n as f64;
                            out.push([xm, ym, 0.0]);
                            j0 += tile_n;
                        }
                        i0 += tile_n;
                    }
                    out
                }
                Some(v) if !v.is_null() => parse_traps_array(v),
                _ => vec![[0.0, 0.0, 0.0]],
            };

            let frames: Vec<Vec<[f64; 3]>> = match inputs.get("frames").and_then(Value::as_array) {
                Some(fr_arr) if !fr_arr.is_empty() => {
                    fr_arr.iter().map(parse_traps_array).collect()
                }
                _ => vec![base_traps],
            };

            let trap_phase = |q: [f64; 3]| -> f64 {
                if pattern == "zero" {
                    return 0.0;
                }
                let gi = ((q[0] - xs[0]) / (tile_n as f64 * pitch) - 0.5 + 1e-9).round() as i64;
                let gj = ((q[1] - ys[0]) / (tile_n as f64 * pitch) - 0.5 + 1e-9).round() as i64;
                if pattern == "checker" {
                    PI * ((gi + gj).rem_euclid(2) as f64)
                } else {
                    0.5 * PI * ((gi.rem_euclid(2) + 2 * gj.rem_euclid(2)) as f64)
                }
            };

            let set_phases = |arrays: &mut Arrays, traps: &[[f64; 3]], frame_idx: usize| {
                let npos = arrays.pos.len();
                if phasing == "crystal" {
                    let kz2 = k * k - 2.0 * (PI / pitch).powi(2);
                    if kz2 <= 0.0 {
                        fail(
                            &format!(
                                "crystal phasing requires pitch > lam/sqrt(2) ({:.2} mm), got {:.2} mm",
                                lam / 2.0f64.sqrt() * 1e3,
                                pitch * 1e3
                            ),
                            None,
                        );
                    }
                    let kz = kz2.sqrt();
                    let sh_flat: Vec<f64> = if let Some(fs) = frame_shifts_in {
                        parse_shift_matrix(&fs[frame_idx], nx, ny)
                    } else if let Some(cs) = col_shifts_in {
                        parse_shift_matrix(cs, nx, ny)
                    } else {
                        vec![0.0; npos]
                    };
                    for j in 0..npos {
                        let checker = PI * (((col_gi[j] + col_gj[j]) % 2) as f64);
                        let z_term = if is_bottom[j] {
                            PI - kz * sh_flat[j]
                        } else {
                            kz * sh_flat[j]
                        };
                        arrays.phase[j] = -k * (hs * 0.5) + checker + z_term;
                    }
                    return;
                }
                let psi: Vec<f64> = traps.iter().map(|&q| trap_phase(q)).collect();
                if phasing == "global" {
                    for j in 0..npos {
                        let mut s = C64::ZERO;
                        for (t_idx, &q) in traps.iter().enumerate() {
                            let h = arrays.transfer_one(j, q);
                            let hn = h.norm().max(1e-30);
                            s += h.conj().scale(1.0 / hn) * C64::exp_i(psi[t_idx]);
                        }
                        arrays.phase[j] = s.arg() + if is_bottom[j] { PI } else { 0.0 };
                    }
                } else {
                    for j in 0..npos {
                        let ref_xy = if phasing == "nearest" {
                            [arrays.pos[j][0], arrays.pos[j][1]]
                        } else {
                            let ti = ((((arrays.pos[j][0] - xs[0]) / pitch + 0.5) as usize)
                                / tile_n)
                                .min((nx - 1) / tile_n);
                            let tj = ((((arrays.pos[j][1] - ys[0]) / pitch + 0.5) as usize)
                                / tile_n)
                                .min((ny - 1) / tile_n);
                            [
                                xs[0] + (ti * tile_n) as f64 * pitch + 0.5 * (tile_n as f64 - 1.0) * pitch,
                                ys[0] + (tj * tile_n) as f64 * pitch + 0.5 * (tile_n as f64 - 1.0) * pitch,
                            ]
                        };
                        let mut owner = 0usize;
                        let mut best_d = f64::INFINITY;
                        for (t_idx, &q) in traps.iter().enumerate() {
                            let d = (ref_xy[0] - q[0]).hypot(ref_xy[1] - q[1]);
                            if d < best_d {
                                best_d = d;
                                owner = t_idx;
                            }
                        }
                        let hj = arrays.transfer_one(j, traps[owner]);
                        arrays.phase[j] =
                            -hj.arg() + psi[owner] + if is_bottom[j] { PI } else { 0.0 };
                    }
                }
            };

            let ratio = med.exact_ratio(k * r);
            let k_air = num(inputs, "air_conductivity_W_mK", Some(0.0262), true, false);
            let reach = lam * 0.5;
            let (k1_r, k2_r) = med.gorkov_coeffs(r);
            let (a0_sc, a1_sc, s0_sc, s1_sc) = med.scattering_coeffs(r, sc_model);
            let passivity_sc = (s0_sc.0 + s0_sc.norm_sqr())
                .abs()
                .max((s1_sc.0 + s1_sc.norm_sqr()).abs());

            let analyse_frame_vec = |arrays: &Arrays, traps: &[[f64; 3]]| -> (Vec<TrapDetail>, Map<String, Value>) {
                let n = traps.len();
                let bx = lam * 0.25;
                let hh = lam / 400.0;

                let relax_no_scat = |start: &[[f64; 3]], grav: f64| -> (Vec<[f64; 3]>, Vec<[f64; 3]>) {
                    let mut pts = start.to_vec();
                    let mut g0 = vec![[0.0; 3]; n];
                    for i in 0..n {
                        let (p, gp, hp) = arrays.p_gp_hess_one(pts[i], hh);
                        g0[i] = g_u_from_pgh(p, gp, hp, k1_r, k2_r);
                    }
                    let step_s = 0.05e-3;
                    let mut stiff_est = vec![[1e-6; 3]; n];
                    for ax in 0..3 {
                        for i in 0..n {
                            let mut q = pts[i];
                            q[ax] += step_s;
                            let (pp, gpp, hpp) = arrays.p_gp_hess_one(q, hh);
                            let gax = g_u_from_pgh(pp, gpp, hpp, k1_r, k2_r)[ax];
                            stiff_est[i][ax] = ((gax - g0[i][ax]) / step_s).max(1e-6);
                        }
                    }
                    for _ in 0..30 {
                        let mut max_step = 0.0f64;
                        for i in 0..n {
                            let (p, gp, hp) = arrays.p_gp_hess_one(pts[i], hh);
                            let mut gu = g_u_from_pgh(p, gp, hp, k1_r, k2_r);
                            gu[2] += grav;
                            let mut st = [0.0; 3];
                            for ax in 0..3 {
                                st[ax] = (-0.75 * gu[ax] / stiff_est[i][ax]).clamp(-0.5e-3, 0.5e-3);
                                pts[i][ax] += st[ax];
                            }
                            max_step = max_step.max(norm3(st));
                        }
                        if max_step < 1e-7 {
                            break;
                        }
                    }
                    (pts, stiff_est)
                };

                let (eq_nosc, stiff_est) = relax_no_scat(traps, 0.0);
                let mut sc_meta = Map::new();
                sc_meta.insert("scattering".into(), json!(use_scattering));
                sc_meta.insert("scattering_model".into(), json!(sc_model));

                let (eq, eqg, p_eq_v, gp_eq_v, m_eq, d_eq, scat_shifts) = if use_scattering && n > 1 {
                    let relax_with_scat = |start: &[[f64; 3]], grav: f64, max_outer: usize| {
                        let mut pts = start.to_vec();
                        let mut conv_all = true;
                        for _ in 0..max_outer {
                            let mut p_inc = vec![C64::ZERO; n];
                            let mut gp_inc = vec![[C64::ZERO; 3]; n];
                            let mut hp_inc = vec![[[C64::ZERO; 3]; 3]; n];
                            for i in 0..n {
                                let (p, gp, hp) = arrays.p_gp_hess_one(pts[i], hh);
                                p_inc[i] = p;
                                gp_inc[i] = gp;
                                hp_inc[i] = hp;
                            }
                            let (p_exc, gp_exc, _, conv) = solve_multiple_scattering(
                                &pts, &p_inc, &gp_inc, a0_sc, a1_sc, k, 1e-7, 35,
                            );
                            conv_all = conv_all && conv;
                            let m_s: Vec<C64> = p_exc.iter().map(|&p| a0_sc * p).collect();
                            let d_s: Vec<[C64; 3]> = gp_exc
                                .iter()
                                .map(|g| [a1_sc * g[0], a1_sc * g[1], a1_sc * g[2]])
                                .collect();
                            let (p_sc, gp_sc, hp_sc) = scat_p_gp_hess(&pts, &pts, &m_s, &d_s, k);
                            let mut max_step = 0.0f64;
                            for i in 0..n {
                                let mut hp_tot = hp_inc[i];
                                for a in 0..3 {
                                    for b in 0..3 {
                                        hp_tot[a][b] += hp_sc[i][a][b];
                                    }
                                }
                                let mut gu = g_u_from_pgh(
                                    p_inc[i] + p_sc[i],
                                    [
                                        gp_inc[i][0] + gp_sc[i][0],
                                        gp_inc[i][1] + gp_sc[i][1],
                                        gp_inc[i][2] + gp_sc[i][2],
                                    ],
                                    hp_tot,
                                    k1_r,
                                    k2_r,
                                );
                                gu[2] += grav;
                                let mut st = [0.0; 3];
                                for ax in 0..3 {
                                    st[ax] = (-0.65 * gu[ax] / stiff_est[i][ax]).clamp(-0.4e-3, 0.4e-3);
                                    pts[i][ax] += st[ax];
                                }
                                max_step = max_step.max(norm3(st));
                            }
                            if max_step < 1e-6 {
                                break;
                            }
                        }
                        // Final self-consistent moments at converged pts
                        let mut p_inc = vec![C64::ZERO; n];
                        let mut gp_inc = vec![[C64::ZERO; 3]; n];
                        let mut hp_inc = vec![[[C64::ZERO; 3]; 3]; n];
                        for i in 0..n {
                            let (p, gp, hp) = arrays.p_gp_hess_one(pts[i], hh);
                            p_inc[i] = p;
                            gp_inc[i] = gp;
                            hp_inc[i] = hp;
                        }
                        let (p_exc, gp_exc, n_it, conv) = solve_multiple_scattering(
                            &pts, &p_inc, &gp_inc, a0_sc, a1_sc, k, 1e-8, 40,
                        );
                        let m_s: Vec<C64> = p_exc.iter().map(|&p| a0_sc * p).collect();
                        let d_s: Vec<[C64; 3]> = gp_exc
                            .iter()
                            .map(|g| [a1_sc * g[0], a1_sc * g[1], a1_sc * g[2]])
                            .collect();
                        let (p_sc, gp_sc, hp_sc) = scat_p_gp_hess(&pts, &pts, &m_s, &d_s, k);
                        let mut res_max = 0.0f64;
                        let mut max_gp_sc = 0.0f64;
                        let mut max_gp_inc = 0.0f64;
                        let mut max_p_sc = 0.0f64;
                        for i in 0..n {
                            let mut hp_tot = hp_inc[i];
                            for a in 0..3 {
                                for b in 0..3 {
                                    hp_tot[a][b] += hp_sc[i][a][b];
                                }
                            }
                            let mut gu = g_u_from_pgh(
                                p_inc[i] + p_sc[i],
                                [
                                    gp_inc[i][0] + gp_sc[i][0],
                                    gp_inc[i][1] + gp_sc[i][1],
                                    gp_inc[i][2] + gp_sc[i][2],
                                ],
                                hp_tot,
                                k1_r,
                                k2_r,
                            );
                            gu[2] += grav;
                            res_max = res_max.max(norm3(gu));
                            let gsn = (gp_sc[i][0].norm_sqr()
                                + gp_sc[i][1].norm_sqr()
                                + gp_sc[i][2].norm_sqr())
                            .sqrt();
                            let gin = (gp_inc[i][0].norm_sqr()
                                + gp_inc[i][1].norm_sqr()
                                + gp_inc[i][2].norm_sqr())
                            .sqrt();
                            max_gp_sc = max_gp_sc.max(gsn);
                            max_gp_inc = max_gp_inc.max(gin);
                            max_p_sc = max_p_sc.max(p_sc[i].norm());
                        }
                        let res_w = res_max / weight;
                        let gpr = max_gp_sc / (max_gp_inc + 1e-30);
                        let pr = max_p_sc / (max_gp_inc / k + 1e-30);
                        (pts, p_exc, gp_exc, m_s, d_s, conv_all && conv, res_w, gpr, pr, n_it)
                    };

                    let (eq, p_eq_v, gp_eq_v, m_eq, d_eq, conv_eq, res_eq, gpr, pr, nit_eq) =
                        relax_with_scat(&eq_nosc, 0.0, 30);
                    let (eqg, _, _, _, _, conv_eqg, _, _, _, _) =
                        relax_with_scat(&eq, weight, 15);
                    let shifts: Vec<f64> = (0..n)
                        .map(|i| {
                            norm3([
                                eq[i][0] - eq_nosc[i][0],
                                eq[i][1] - eq_nosc[i][1],
                                eq[i][2] - eq_nosc[i][2],
                            ]) * 1e3
                        })
                        .collect();
                    let max_shift = shifts.iter().copied().fold(0.0f64, f64::max);
                    sc_meta.insert("scattering_converged".into(), json!(conv_eq && conv_eqg));
                    sc_meta.insert("scattering_iters".into(), json!(nit_eq));
                    sc_meta.insert("scattering_max_shift_mm".into(), finite_json(max_shift));
                    sc_meta.insert("scattering_max_p_ratio".into(), finite_json(pr));
                    sc_meta.insert("scattering_max_grad_ratio".into(), finite_json(gpr));
                    sc_meta.insert("scattering_residual_weight".into(), finite_json(res_eq));
                    sc_meta.insert("passivity_err".into(), finite_json(passivity_sc));
                    (eq, eqg, p_eq_v, gp_eq_v, m_eq, d_eq, shifts)
                } else {
                    let eq = eq_nosc;
                    let (eqg, _) = relax_no_scat(&eq, weight);
                    let mut p_eq_v = vec![C64::ZERO; n];
                    let mut gp_eq_v = vec![[C64::ZERO; 3]; n];
                    for i in 0..n {
                        let (p, gp) = arrays.field_and_grad_one(eq[i]);
                        p_eq_v[i] = p;
                        gp_eq_v[i] = gp;
                    }
                    if use_scattering {
                        sc_meta.insert("scattering_converged".into(), json!(true));
                        sc_meta.insert("scattering_iters".into(), json!(0));
                        sc_meta.insert("scattering_max_shift_mm".into(), finite_json(0.0));
                        sc_meta.insert("scattering_max_p_ratio".into(), finite_json(0.0));
                        sc_meta.insert("scattering_max_grad_ratio".into(), finite_json(0.0));
                        sc_meta.insert("scattering_residual_weight".into(), finite_json(0.0));
                        sc_meta.insert("passivity_err".into(), finite_json(passivity_sc));
                    }
                    (
                        eq,
                        eqg,
                        p_eq_v,
                        gp_eq_v,
                        vec![C64::ZERO; n],
                        vec![[C64::ZERO; 3]; n],
                        vec![0.0; n],
                    )
                };

                // Evaluate U at shifted point eq[i] + off, excluding self-scattering of bead i
                let eval_u_one = |i: usize, off: [f64; 3]| -> f64 {
                    let q = [eq[i][0] + off[0], eq[i][1] + off[1], eq[i][2] + off[2]];
                    let (mut p_v, mut gp_v) = arrays.field_and_grad_one(q);
                    if use_scattering && n > 1 {
                        for j in 0..n {
                            if j == i {
                                continue;
                            }
                            let dv = [q[0] - eq[j][0], q[1] - eq[j][1], q[2] - eq[j][2]];
                            let rv = norm3(dv);
                            if rv <= 1e-9 {
                                continue;
                            }
                            let kr = k * rv;
                            let eikr = C64::exp_i(kr);
                            let ir = 1.0 / rv;
                            let ir2 = ir * ir;
                            let ir3 = ir2 * ir;
                            let ir5 = ir3 * ir2;
                            let w_v = (C64(1.0, -kr) * eikr).scale(ir3);
                            let wpr = (C64(kr * kr - 3.0, 3.0 * kr) * eikr).scale(ir5);
                            let dr = d_eq[j][0].scale(dv[0])
                                + d_eq[j][1].scale(dv[1])
                                + d_eq[j][2].scale(dv[2]);
                            p_v += eikr.scale(ir) * m_eq[j] + dr * w_v;
                            let coeff_r = dr * wpr - w_v * m_eq[j];
                            for ax in 0..3 {
                                gp_v[ax] += coeff_r.scale(dv[ax]) + w_v * d_eq[j][ax];
                            }
                        }
                    }
                    let gp2 = gp_v[0].norm_sqr() + gp_v[1].norm_sqr() + gp_v[2].norm_sqr();
                    k1_r * p_v.norm_sqr() - k2_r * gp2
                };

                let n_s = if n <= 400 { 37usize } else { 21usize };
                let ds = reach / (n_s - 1) as f64;
                let hs_ = lam / 200.0;
                let mut out_list = Vec::with_capacity(n);

                for i in 0..n {
                    let found = (0..3).all(|ax| (eq[i][ax] - traps[i][ax]).abs() < bx);
                    let held = found && (0..3).all(|ax| (eqg[i][ax] - traps[i][ax]).abs() < bx);
                    let u0 = k1_r * p_eq_v[i].norm_sqr()
                        - k2_r
                            * (gp_eq_v[i][0].norm_sqr()
                                + gp_eq_v[i][1].norm_sqr()
                                + gp_eq_v[i][2].norm_sqr());

                    let mut restoring = [0.0; 6];
                    for ax in 0..3 {
                        for (si, sgn) in [(0usize, 1.0f64), (1usize, -1.0f64)] {
                            let mut u_prev = u0;
                            let mut ri = Vec::with_capacity(n_s - 1);
                            for step in 1..n_s {
                                let mut off = [0.0; 3];
                                off[ax] = sgn * (step as f64 * ds);
                                let u_cur = eval_u_one(i, off);
                                ri.push((u_cur - u_prev) / ds * ratio);
                                u_prev = u_cur;
                            }
                            let lim = ri[1..]
                                .iter()
                                .position(|&v| v < 0.0)
                                .map(|p| p + 1)
                                .unwrap_or(ri.len());
                            restoring[2 * ax + si] = ri[..lim]
                                .iter()
                                .copied()
                                .fold(f64::NEG_INFINITY, f64::max);
                        }
                    }

                    let mut stiff = [0.0; 3];
                    for ax in 0..3 {
                        let mut op = [0.0; 3];
                        let mut om = [0.0; 3];
                        op[ax] = hs_;
                        om[ax] = -hs_;
                        stiff[ax] = (eval_u_one(i, op) - 2.0 * u0 + eval_u_one(i, om))
                            / (hs_ * hs_)
                            * ratio;
                    }

                    let (nn_mm, bar_j, bar_w, sep) = if n > 1 {
                        let mut best_j = 0;
                        let mut best_d = f64::INFINITY;
                        for j in 0..n {
                            if j == i {
                                continue;
                            }
                            let d = norm3([
                                traps[i][0] - traps[j][0],
                                traps[i][1] - traps[j][1],
                                traps[i][2] - traps[j][2],
                            ]);
                            if d < best_d {
                                best_d = d;
                                best_j = j;
                            }
                        }
                        let dv = [
                            traps[best_j][0] - eq[i][0],
                            traps[best_j][1] - eq[i][1],
                            traps[best_j][2] - eq[i][2],
                        ];
                        let mut max_mid = f64::NEG_INFINITY;
                        let mut argmax = 0usize;
                        for ti in 1..20 {
                            let t = ti as f64 / 20.0;
                            let u_v = eval_u_one(i, [t * dv[0], t * dv[1], t * dv[2]]);
                            if u_v > max_mid {
                                max_mid = u_v;
                                argmax = ti - 1;
                            }
                        }
                        let bar = max_mid - u0;
                        (
                            Some(best_d * 1e3),
                            Some(bar),
                            Some(bar / weight * 1e3),
                            Some(bar > 0.0 && argmax < 18),
                        )
                    } else {
                        (None, None, None, None)
                    };

                    let f_up = restoring[5];
                    let f_lat = restoring[0]
                        .min(restoring[1])
                        .min(restoring[2])
                        .min(restoring[3]);
                    let p_node = p_eq_v[i].norm();
                    let p_eq = (gp_eq_v[i][0].norm_sqr()
                        + gp_eq_v[i][1].norm_sqr()
                        + gp_eq_v[i][2].norm_sqr())
                    .sqrt()
                        / k;
                    let (eps, aspect_ratio, bond) = med.deformation(p_eq, r);
                    let trap_hz = [
                        (stiff[0] > 0.0).then(|| (stiff[0] / mass).sqrt() / (2.0 * PI)),
                        (stiff[1] > 0.0).then(|| (stiff[1] / mass).sqrt() / (2.0 * PI)),
                        (stiff[2] > 0.0).then(|| (stiff[2] / mass).sqrt() / (2.0 * PI)),
                    ];
                    out_list.push(TrapDetail {
                        target_mm: [traps[i][0] * 1e3, traps[i][1] * 1e3, traps[i][2] * 1e3],
                        equilibrium_mm: [eq[i][0] * 1e3, eq[i][1] * 1e3, eq[i][2] * 1e3],
                        offset_mm: norm3([
                            eq[i][0] - traps[i][0],
                            eq[i][1] - traps[i][1],
                            eq[i][2] - traps[i][2],
                        ]) * 1e3,
                        scat_shift_mm: scat_shifts[i],
                        with_gravity_mm: [eqg[i][0] * 1e3, eqg[i][1] * 1e3, eqg[i][2] * 1e3],
                        sag_mm: (eq[i][2] - eqg[i][2]) * 1e3,
                        found,
                        held,
                        restoring,
                        up_n: f_up,
                        lateral_n: f_lat,
                        sf_vertical: f_up / weight,
                        lateral_accel_g: f_lat / mass / G,
                        stiff,
                        trap_hz,
                        node_pa: p_node,
                        standing_amp_pa: p_eq,
                        aspect_ratio,
                        eps,
                        acoustic_bond: bond,
                        nearest_trap_mm: nn_mm,
                        barrier_j: bar_j,
                        barrier_over_weight_mm: bar_w,
                        separate: sep,
                    });
                }
                (out_list, sc_meta)
            };

            let analyse_trap = |arrays: &Arrays, q: [f64; 3], others: &[[f64; 3]]| -> TrapDetail {
                let h_grad = lam / 400.0;
                let h_force = lam / 200.0;
                let field_fn = |pt: [f64; 3]| arrays.field_one(pt);
                let u_fn = |pt: [f64; 3]| gorkov_fd(&field_fn, pt, k1_r, k2_r, h_grad);
                let bx = lam * 0.25;
                let eq = nelder_mead_3d(|p| u_fn(p) / weight / lam, q, 1e-7, 1e-12, 2000);
                let found = (0..3).all(|ax| (eq[ax] - q[ax]).abs() < bx);
                let eqg = nelder_mead_3d(
                    |p| (u_fn(p) + weight * p[2]) / weight / lam,
                    eq,
                    1e-7,
                    1e-12,
                    2000,
                );
                let held = found && (0..3).all(|ax| (eqg[ax] - q[ax]).abs() < bx);

                let n_s = 121usize;
                let mut restoring = [0.0; 6];
                let mut stiff = [0.0; 3];
                let u_eq = u_fn(eq);
                for ax in 0..3 {
                    for (si, sgn) in [(0usize, 1.0f64), (1usize, -1.0f64)] {
                        let mut prof = Vec::with_capacity(n_s);
                        for step in 0..n_s {
                            let s = reach * (step as f64 / (n_s - 1) as f64);
                            let mut pt = eq;
                            pt[ax] += sgn * s;
                            let f_ax = gorkov_force_fd(&field_fn, pt, k1_r, k2_r, h_grad, h_force)
                                [ax]
                                * ratio;
                            prof.push(-sgn * f_ax);
                        }
                        let lim = prof[1..]
                            .iter()
                            .position(|&v| v < 0.0)
                            .map(|p| p + 1)
                            .unwrap_or(prof.len());
                        restoring[2 * ax + si] = prof[..lim]
                            .iter()
                            .copied()
                            .fold(f64::NEG_INFINITY, f64::max);
                    }
                    let mut ep = eq;
                    let mut em = eq;
                    ep[ax] += h_force;
                    em[ax] -= h_force;
                    stiff[ax] = (u_fn(ep) - 2.0 * u_eq + u_fn(em)) / (h_force * h_force) * ratio;
                }

                let f_up = restoring[5];
                let f_lat = restoring[0]
                    .min(restoring[1])
                    .min(restoring[2])
                    .min(restoring[3]);
                let (p_node_c, gp_eq) = field_and_grad_fd(&field_fn, eq, h_grad);
                let p_node = p_node_c.norm();
                let p_eq = (gp_eq[0].norm_sqr() + gp_eq[1].norm_sqr() + gp_eq[2].norm_sqr()).sqrt()
                    / k;
                let (eps, aspect_ratio, bond) = med.deformation(p_eq, r);
                let trap_hz = [
                    (stiff[0] > 0.0).then(|| (stiff[0] / mass).sqrt() / (2.0 * PI)),
                    (stiff[1] > 0.0).then(|| (stiff[1] / mass).sqrt() / (2.0 * PI)),
                    (stiff[2] > 0.0).then(|| (stiff[2] / mass).sqrt() / (2.0 * PI)),
                ];

                let (nn_mm, bar_j, bar_w, sep) = if !others.is_empty() {
                    let mut best_o = others[0];
                    let mut best_d = f64::INFINITY;
                    for &o in others {
                        let d = norm3([o[0] - q[0], o[1] - q[1], o[2] - q[2]]);
                        if d < best_d {
                            best_d = d;
                            best_o = o;
                        }
                    }
                    let mut ul = Vec::with_capacity(81);
                    for i in 0..81 {
                        let t = i as f64 / 80.0;
                        let pt = [
                            eq[0] + t * (best_o[0] - eq[0]),
                            eq[1] + t * (best_o[1] - eq[1]),
                            eq[2] + t * (best_o[2] - eq[2]),
                        ];
                        ul.push(u_fn(pt));
                    }
                    let max_mid = ul[1..80]
                        .iter()
                        .copied()
                        .fold(f64::NEG_INFINITY, f64::max);
                    let barrier = max_mid - ul[0];
                    let argmax = ul
                        .iter()
                        .enumerate()
                        .max_by(|a, b| a.1.total_cmp(b.1))
                        .map(|(idx, _)| idx)
                        .unwrap_or(0);
                    (
                        Some(best_d * 1e3),
                        Some(barrier),
                        Some(barrier / weight * 1e3),
                        Some(barrier > 0.0 && argmax != 0 && argmax != 80),
                    )
                } else {
                    (None, None, None, None)
                };

                TrapDetail {
                    target_mm: [q[0] * 1e3, q[1] * 1e3, q[2] * 1e3],
                    equilibrium_mm: [eq[0] * 1e3, eq[1] * 1e3, eq[2] * 1e3],
                    offset_mm: norm3([eq[0] - q[0], eq[1] - q[1], eq[2] - q[2]]) * 1e3,
                    scat_shift_mm: 0.0,
                    with_gravity_mm: [eqg[0] * 1e3, eqg[1] * 1e3, eqg[2] * 1e3],
                    sag_mm: (eq[2] - eqg[2]) * 1e3,
                    found,
                    held,
                    restoring,
                    up_n: f_up,
                    lateral_n: f_lat,
                    sf_vertical: f_up / weight,
                    lateral_accel_g: f_lat / mass / G,
                    stiff,
                    trap_hz,
                    node_pa: p_node,
                    standing_amp_pa: p_eq,
                    aspect_ratio,
                    eps,
                    acoustic_bond: bond,
                    nearest_trap_mm: nn_mm,
                    barrier_j: bar_j,
                    barrier_over_weight_mm: bar_w,
                    separate: sep,
                }
            };

            let mut frame_rows: Vec<Map<String, Value>> = Vec::new();
            let mut trap_rows = Map::new();
            let mut trap_order: Vec<(String, Map<String, Value>)> = Vec::new();
            let mut last_sc_meta = Map::new();
            last_sc_meta.insert("scattering".into(), json!(use_scattering));
            last_sc_meta.insert("scattering_model".into(), json!(sc_model));
            let mut first_detail: Vec<TrapDetail> = Vec::new();

            for (fi, traps) in frames.iter().enumerate() {
                set_phases(&mut arrays, traps, fi);
                let per: Vec<TrapDetail> = if use_scattering || traps.len() > 64 {
                    let (p, sc_meta) = analyse_frame_vec(&arrays, traps);
                    last_sc_meta = sc_meta;
                    p
                } else {
                    traps
                        .iter()
                        .enumerate()
                        .map(|(ti, &q)| {
                            let others: Vec<[f64; 3]> = traps
                                .iter()
                                .enumerate()
                                .filter(|&(j, _)| j != ti)
                                .map(|(_, &p)| p)
                                .collect();
                            analyse_trap(&arrays, q, &others)
                        })
                        .collect()
                };

                if fi == frames.len() - 1 || frames.len() == 1 {
                    for (ti, (q, tr)) in traps.iter().zip(per.iter()).enumerate() {
                        let mut row = Map::new();
                        row.insert("x_mm".into(), finite_json(q[0] * 1e3));
                        row.insert("y_mm".into(), finite_json(q[1] * 1e3));
                        row.insert("z_mm".into(), finite_json(q[2] * 1e3));
                        row.insert("sf_vertical".into(), finite_json(tr.sf_vertical));
                        row.insert("lateral_accel_g".into(), finite_json(tr.lateral_accel_g));
                        row.insert("offset_mm".into(), finite_json(tr.offset_mm));
                        row.insert("sag_mm".into(), finite_json(tr.sag_mm));
                        row.insert("aspect_ratio".into(), finite_json(tr.aspect_ratio));
                        row.insert("node_Pa".into(), finite_json(tr.node_pa));
                        row.insert(
                            "standing_amplitude_Pa".into(),
                            finite_json(tr.standing_amp_pa),
                        );
                        row.insert(
                            "trap_Hz_z".into(),
                            tr.trap_hz[2].map(finite_json).unwrap_or(Value::Null),
                        );
                        row.insert("held".into(), json!(tr.held));
                        if use_scattering {
                            row.insert("scat_shift_mm".into(), finite_json(tr.scat_shift_mm));
                        }
                        let key = format!("t{:02}", ti + 1);
                        trap_order.push((key.clone(), row.clone()));
                        trap_rows.insert(key, Value::Object(row));
                    }
                }

                let mut frow = Map::new();
                frow.insert("frame".into(), json!(fi + 1));
                frow.insert("traps".into(), json!(traps.len()));
                frow.insert(
                    "min_sf_vertical".into(),
                    finite_json(per.iter().map(|p| p.sf_vertical).fold(f64::INFINITY, f64::min)),
                );
                frow.insert(
                    "min_lateral_accel_g".into(),
                    finite_json(
                        per.iter()
                            .map(|p| p.lateral_accel_g)
                            .fold(f64::INFINITY, f64::min),
                    ),
                );
                frow.insert("all_held".into(), json!(per.iter().all(|p| p.held)));
                frow.insert(
                    "max_aspect_ratio".into(),
                    finite_json(
                        per.iter()
                            .map(|p| p.aspect_ratio)
                            .fold(f64::NEG_INFINITY, f64::max),
                    ),
                );
                frow.insert(
                    "max_offset_mm".into(),
                    finite_json(
                        per.iter()
                            .map(|p| p.offset_mm)
                            .fold(f64::NEG_INFINITY, f64::max),
                    ),
                );
                if use_scattering {
                    frow.insert(
                        "scattering_max_shift_mm".into(),
                        last_sc_meta
                            .get("scattering_max_shift_mm")
                            .cloned()
                            .unwrap_or(json!(0.0)),
                    );
                    frow.insert(
                        "scattering_converged".into(),
                        last_sc_meta
                            .get("scattering_converged")
                            .cloned()
                            .unwrap_or(json!(true)),
                    );
                }
                if traps.len() > 1 {
                    frow.insert(
                        "min_separation_mm".into(),
                        finite_json(
                            per.iter()
                                .filter_map(|p| p.nearest_trap_mm)
                                .fold(f64::INFINITY, f64::min),
                        ),
                    );
                    frow.insert(
                        "all_separate".into(),
                        json!(per.iter().all(|p| p.separate.unwrap_or(true))),
                    );
                    frow.insert(
                        "min_barrier_over_weight_mm".into(),
                        finite_json(
                            per.iter()
                                .filter_map(|p| p.barrier_over_weight_mm)
                                .fold(f64::INFINITY, f64::min),
                        ),
                    );
                }
                frame_rows.push(frow);
                if fi == 0 {
                    first_detail = per;
                }
            }

            // Recompute frame 0 phases for outside/pictures
            set_phases(&mut arrays, &frames[0], 0);

            let min_sf = trap_order
                .iter()
                .filter_map(|(_, r)| r["sf_vertical"].as_f64())
                .fold(f64::INFINITY, f64::min);
            let min_lat = trap_order
                .iter()
                .filter_map(|(_, r)| r["lateral_accel_g"].as_f64())
                .fold(f64::INFINITY, f64::min);
            let max_ar = trap_order
                .iter()
                .filter_map(|(_, r)| r["aspect_ratio"].as_f64())
                .fold(f64::NEG_INFINITY, f64::max);
            let max_off = trap_order
                .iter()
                .filter_map(|(_, r)| r["offset_mm"].as_f64())
                .fold(f64::NEG_INFINITY, f64::max);
            let all_held = trap_order
                .iter()
                .all(|(_, r)| r["held"].as_bool().unwrap_or(false));

            values.insert("transducers".into(), json!(pos.len()));
            values.insert("per_array".into(), json!(nt));
            values.insert("phasing".into(), json!(phasing));
            values.insert("tile_n".into(), json!(tile_n));
            values.insert("trap_phase_pattern".into(), json!(pattern));
            values.insert("separation_mm".into(), finite_json(hs * 1e3));
            values.insert("p0_Pa_m".into(), finite_json(amp));
            values.insert("drop_radius_mm".into(), finite_json(r * 1e3));
            values.insert("drop_mass_mg".into(), finite_json(mass * 1e6));
            values.insert("drop_weight_uN".into(), finite_json(weight * 1e6));
            values.insert("ka".into(), finite_json(k * r));
            values.insert("gorkov_correction".into(), finite_json(ratio));
            values.insert("f1".into(), finite_json(f1));
            values.insert("f2".into(), finite_json(f2));
            values.insert("traps_n".into(), json!(frames[0].len()));
            values.insert("min_sf_vertical".into(), finite_json(min_sf));
            values.insert("min_lateral_accel_g".into(), finite_json(min_lat));
            values.insert("max_aspect_ratio".into(), finite_json(max_ar));
            values.insert("max_offset_mm".into(), finite_json(max_off));
            values.insert("all_held".into(), json!(all_held));
            values.insert("first_trap".into(), first_detail[0].to_json());
            values.insert("traps".into(), Value::Object(trap_rows));
            for (kk, vv) in last_sc_meta {
                values.insert(kk, vv);
            }

            if frames.len() > 1 {
                let mut f_map = Map::new();
                for r in &frame_rows {
                    let fnum = r["frame"].as_u64().unwrap_or(0);
                    f_map.insert(format!("f{fnum:02}"), Value::Object(r.clone()));
                }
                values.insert("frames".into(), Value::Object(f_map));
                values.insert("frames_n".into(), json!(frames.len()));
                values.insert(
                    "path_min_sf_vertical".into(),
                    finite_json(
                        frame_rows
                            .iter()
                            .filter_map(|r| r["min_sf_vertical"].as_f64())
                            .fold(f64::INFINITY, f64::min),
                    ),
                );
                values.insert(
                    "path_min_lateral_accel_g".into(),
                    finite_json(
                        frame_rows
                            .iter()
                            .filter_map(|r| r["min_lateral_accel_g"].as_f64())
                            .fold(f64::INFINITY, f64::min),
                    ),
                );
                values.insert(
                    "path_max_offset_mm".into(),
                    finite_json(
                        frame_rows
                            .iter()
                            .filter_map(|r| r["max_offset_mm"].as_f64())
                            .fold(f64::NEG_INFINITY, f64::max),
                    ),
                );
                values.insert(
                    "path_all_held".into(),
                    json!(frame_rows
                        .iter()
                        .all(|r| r["all_held"].as_bool().unwrap_or(false))),
                );
                let merged = frame_rows
                    .iter()
                    .find(|r| r.get("all_separate").and_then(Value::as_bool) == Some(false));
                values.insert(
                    "merge_frame".into(),
                    merged
                        .and_then(|r| r.get("frame"))
                        .cloned()
                        .unwrap_or(Value::Null),
                );
                values.insert(
                    "merge_separation_mm".into(),
                    merged
                        .and_then(|r| r.get("min_separation_mm"))
                        .cloned()
                        .unwrap_or(Value::Null),
                );
            } else if frames[0].len() > 1 {
                values.insert(
                    "min_separation_mm".into(),
                    frame_rows[0]["min_separation_mm"].clone(),
                );
                values.insert(
                    "all_separate".into(),
                    frame_rows[0]["all_separate"].clone(),
                );
            }

            // Outside SPL
            let r_obs = num(inputs, "observer_m", Some(0.3), true, false);
            let mut max_pout = 0.0f64;
            for it in 0..37 {
                let tt = PI * (it as f64 / 36.0);
                let st = tt.sin();
                let ct = tt.cos();
                for ip in 0..72 {
                    let pp = 2.0 * PI * (ip as f64 / 72.0);
                    let pt = [r_obs * st * pp.cos(), r_obs * st * pp.sin(), r_obs * ct];
                    max_pout = max_pout.max(arrays.field_one(pt).norm());
                }
            }
            let spl_open = spl(max_pout);
            let limit = num(inputs, "spl_limit_dB", Some(110.0), false, true);
            let mut outside = Map::new();
            outside.insert("observer_m".into(), finite_json(r_obs));
            outside.insert("spl_open_dB".into(), finite_json(spl_open));
            if let Some(wall) = inputs.get("wall").and_then(Value::as_object) {
                let tl = wall_tl(f, c, wall);
                let tl_db = tl["tl_dB"].as_f64().unwrap_or(0.0);
                let spl_enc = spl_open - tl_db;
                outside.insert("wall".into(), Value::Object(tl));
                outside.insert("spl_enclosed_dB".into(), finite_json(spl_enc));
                outside.insert("limit_dB".into(), finite_json(limit));
                outside.insert("margin_dB".into(), finite_json(limit - spl_enc));
                values.insert("spl_enclosed_dB".into(), finite_json(spl_enc));
                values.insert("safety_margin_dB".into(), finite_json(limit - spl_enc));
            }
            values.insert("outside".into(), Value::Object(outside));
            values.insert("spl_open_dB".into(), finite_json(spl_open));
            let mut max_in = arrays.field_one([0.0, 0.0, lam * 0.25]).norm();
            for tr in &first_detail {
                max_in = max_in.max(tr.node_pa);
            }
            values.insert("spl_inside_max_dB".into(), finite_json(spl(max_in)));

            let env = sub_obj(inputs, "environment");
            let t_c = num(env, "temperature_C", Some(25.0), false, true);
            let rh = num(env, "humidity", Some(0.5), false, true);
            let sh = num(env, "sherwood", Some(2.0), true, false);
            values.insert(
                "evaporation".into(),
                Value::Object(evaporation(rho_p, r, t_c, rh, sh)),
            );
            if let Some(heat) = inputs.get("heat").and_then(Value::as_object) {
                let p_abs = num(heat, "absorbed_W", Some(0.01), true, true);
                let nu = num(heat, "nusselt", Some(2.0), true, false);
                let c_l = num(heat, "liquid_heat_capacity_J_kgK", Some(4182.0), true, false);
                values.insert(
                    "heating".into(),
                    Value::Object(heating(rho_p, r, p_abs, nu, k_air, c_l)),
                );
            }

            // Write out/traps.csv
            if let Ok(mut fh) = fs::File::create(out("traps.csv")) {
                let cols = [
                    "x_mm",
                    "y_mm",
                    "z_mm",
                    "sf_vertical",
                    "lateral_accel_g",
                    "offset_mm",
                    "sag_mm",
                    "aspect_ratio",
                    "node_Pa",
                    "standing_amplitude_Pa",
                    "trap_Hz_z",
                    "held",
                ];
                let _ = writeln!(fh, "trap,{}", cols.join(","));
                for (kk, row) in &trap_order {
                    let vals: Vec<String> = cols
                        .iter()
                        .map(|&cc| match row.get(cc) {
                            Some(Value::Number(n)) => n.to_string(),
                            Some(Value::Bool(b)) => if *b { "True" } else { "False" }.into(),
                            Some(Value::String(s)) => s.clone(),
                            _ => String::new(),
                        })
                        .collect();
                    let _ = writeln!(fh, "{},{}", kk, vals.join(","));
                }
            }

            // Write out/frames.csv if multiple frames
            if frames.len() > 1 {
                if let Ok(mut fh) = fs::File::create(out("frames.csv")) {
                    let mut col_set = BTreeSet::new();
                    for row in &frame_rows {
                        for k_col in row.keys() {
                            col_set.insert(k_col.clone());
                        }
                    }
                    let cols: Vec<String> = col_set.into_iter().collect();
                    let _ = writeln!(fh, "{}", cols.join(","));
                    for row in &frame_rows {
                        let vals: Vec<String> = cols
                            .iter()
                            .map(|cc| match row.get(cc) {
                                Some(Value::Number(n)) => n.to_string(),
                                Some(Value::Bool(b)) => if *b { "True" } else { "False" }.into(),
                                Some(Value::String(s)) => s.clone(),
                                _ => String::new(),
                            })
                            .collect();
                        let _ = writeln!(fh, "{}", vals.join(","));
                    }
                }
            }

            // Vertical slice (xz plane) through first trap: out/field.png & out/scene.glb
            let q0 = frames[0][0];
            let nx_s = 221usize;
            let nz_s = 161usize;
            let x_lo = xs[0] - pitch;
            let x_hi = xs[nx - 1] + pitch;
            let z_lo = -hs * 0.5 * 0.95;
            let z_hi = hs * 0.5 * 0.95;
            let xr: Vec<f64> = (0..nx_s)
                .map(|i| x_lo + (x_hi - x_lo) * (i as f64 / (nx_s - 1) as f64))
                .collect();
            let zr: Vec<f64> = (0..nz_s)
                .map(|i| z_lo + (z_hi - z_lo) * (i as f64 / (nz_s - 1) as f64))
                .collect();
            let mut pabs = vec![0.0; nz_s * nx_s];
            let mut vmax = 0.0f64;
            for iz in 0..nz_s {
                for ix in 0..nx_s {
                    let v = arrays.field_one([xr[ix], q0[1], zr[iz]]).norm();
                    pabs[iz * nx_s + ix] = v;
                    vmax = vmax.max(v);
                }
            }
            let vmax_safe = vmax.max(1e-30);

            // Render out/field.png (upscaled 3x for readability)
            let scale_px = 3u32;
            let img_w = nx_s as u32 * scale_px;
            let img_h = nz_s as u32 * scale_px;
            let mut img = RgbImage::new(img_w, img_h);
            for iz in 0..nz_s {
                for ix in 0..nx_s {
                    let col = magma_color(pabs[iz * nx_s + ix] / vmax_safe);
                    let py_base = ((nz_s - 1 - iz) as u32) * scale_px;
                    let px_base = (ix as u32) * scale_px;
                    for dy in 0..scale_px {
                        for dx in 0..scale_px {
                            img.put_pixel(px_base + dx, py_base + dy, col);
                        }
                    }
                }
            }
            // Mark traps near the slice plane
            let drop_col = Rgb([127, 219, 255]);
            for tr in &frames[0] {
                if (tr[1] - q0[1]).abs() < pitch {
                    let cx = ((tr[0] - x_lo) / (x_hi - x_lo) * (img_w - 1) as f64) as i32;
                    let cy = ((z_hi - tr[2]) / (z_hi - z_lo) * (img_h - 1) as f64) as i32;
                    let rad = ((r / (x_hi - x_lo)) * img_w as f64).round().max(2.0) as i32;
                    for dy in -rad..=rad {
                        for dx in -rad..=rad {
                            if dx * dx + dy * dy <= rad * rad {
                                let px = cx + dx;
                                let py = cy + dy;
                                if px >= 0 && px < img_w as i32 && py >= 0 && py < img_h as i32 {
                                    img.put_pixel(px as u32, py as u32, drop_col);
                                }
                            }
                        }
                    }
                }
            }
            let _ = img.save(out("field.png"));

            // 3D scene out/scene.glb
            let to_view = |p: [f64; 3]| -> [f32; 3] {
                [(p[0] * 1e3) as f32, (p[2] * 1e3) as f32, (-p[1] * 1e3) as f32]
            };
            let mut sc = Scene::new(&format!("levitator, {} traps", frames[0].len()), "kPa");

            let mut m_trans = Mesh::new("transducers");
            m_trans.finish = Some(Finish {
                metallic: 0.6,
                roughness: 0.35,
            });
            for j in 0..pos.len() {
                let p = pos[j];
                let back = p[2] + if !is_bottom[j] { 0.007 } else { -0.007 };
                cylinder(
                    &mut m_trans,
                    to_view(p),
                    to_view([p[0], p[1], back]),
                    5.0,
                    [70, 76, 86],
                    12,
                );
            }
            sc.meshes.push(m_trans);

            let mut m_drops = Mesh::new("drops");
            m_drops.finish = Some(Finish {
                metallic: 0.0,
                roughness: 0.1,
            });
            for tr in &first_detail {
                let wg = tr.with_gravity_mm;
                sphere(
                    &mut m_drops,
                    to_view([wg[0] * 1e-3, wg[1] * 1e-3, wg[2] * 1e-3]),
                    (r * 1e3) as f32,
                    [120, 200, 255],
                    10,
                    16,
                );
            }
            sc.meshes.push(m_drops);

            let mut m_slice = Mesh::new("pressure slice");
            for iz in 0..nz_s {
                for ix in 0..nx_s {
                    m_slice.positions.push(to_view([xr[ix], q0[1], zr[iz]]));
                    m_slice.normals.push([0.0, 0.0, 1.0]);
                    m_slice
                        .colors
                        .push(band_color(pabs[iz * nx_s + ix] / vmax_safe, 16));
                }
            }
            for iz in 0..(nz_s - 1) {
                for ix in 0..(nx_s - 1) {
                    let a0 = (iz * nx_s + ix) as u32;
                    let nxu = nx_s as u32;
                    m_slice.indices.extend_from_slice(&[
                        a0,
                        a0 + 1,
                        a0 + nxu + 1,
                        a0,
                        a0 + nxu + 1,
                        a0 + nxu,
                    ]);
                }
            }
            sc.meshes.push(m_slice);
            sc.legend = Some(Legend {
                title: "|p| (amplitude)".into(),
                unit: "kPa".into(),
                min: 0.0,
                max: vmax / 1e3,
                bands: 16,
            });
            if let Ok(bytes) = sc.to_glb() {
                let _ = fs::write(out("scene.glb"), bytes);
            }
        }

        other => fail(
            &format!(
                "mode {other:?}: give levitator, piston, plane_wave, exact, focus, enclosure, evaporation or scattering"
            ),
            None,
        ),
    }

    done(Value::Object(values));
}
