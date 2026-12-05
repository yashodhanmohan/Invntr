#![forbid(unsafe_code)]

use bench_core_instruments::{LineSeries, PALETTE, finite_json, write_line_plot};
use bench_protocol::{Request, done, fail, out};
use image::{Rgb, RgbImage};
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;
use std::f64::consts::{PI, SQRT_2};
use std::fmt::Write as FmtWrite;

const SAMPLES_PER_CYCLE: usize = 256;
const BLOCK_CYCLES: usize = 10;

// ---------------------------------------------------------------------------------------------
// Root finding (Brent) & bounded scalar minimization (Brent)

fn brentq<F: FnMut(f64) -> f64>(mut f: F, mut a: f64, mut b: f64, xtol: f64) -> f64 {
    let mut fa = f(a);
    let mut fb = f(b);
    if fa == 0.0 {
        return a;
    }
    if fb == 0.0 {
        return b;
    }
    let mut c = a;
    let mut fc = fa;
    let mut d = b - a;
    let mut e = d;
    for _ in 0..200 {
        if fb * fc > 0.0 {
            c = a;
            fc = fa;
            d = b - a;
            e = d;
        }
        if fc.abs() < fb.abs() {
            a = b;
            b = c;
            c = a;
            fa = fb;
            fb = fc;
            fc = fa;
        }
        let tol = 2.0 * f64::EPSILON * b.abs() + 0.5 * xtol;
        let xm = 0.5 * (c - b);
        if xm.abs() <= tol || fb == 0.0 {
            return b;
        }
        if e.abs() >= tol && fa.abs() > fb.abs() {
            let s = fb / fa;
            let (p, q) = if (a - c).abs() < 1e-30 {
                (2.0 * xm * s, 1.0 - s)
            } else {
                let q0 = fa / fc;
                let r = fb / fc;
                (
                    s * (2.0 * xm * q0 * (q0 - r) - (b - a) * (r - 1.0)),
                    (q0 - 1.0) * (r - 1.0) * (s - 1.0),
                )
            };
            let (p, q) = if p > 0.0 { (p, -q) } else { (-p, q) };
            if 2.0 * p < (3.0 * xm * q - (tol * q).abs()).min((e * q).abs()) {
                e = d;
                d = p / q;
            } else {
                d = xm;
                e = d;
            }
        } else {
            d = xm;
            e = d;
        }
        a = b;
        fa = fb;
        if d.abs() > tol {
            b += d;
        } else {
            b += if xm > 0.0 { tol } else { -tol };
        }
        fb = f(b);
    }
    b
}

fn minimize_scalar_bounded<F: FnMut(f64) -> f64>(mut f: F, mut a: f64, mut b: f64, xatol: f64) -> f64 {
    let golden = 0.5 * (3.0 - 5.0f64.sqrt());
    let mut x = a + golden * (b - a);
    let mut w = x;
    let mut v = x;
    let mut fx = f(x);
    let mut fw = fx;
    let mut fv = fx;
    let mut d = 0.0f64;
    let mut e = 0.0f64;
    let sqrt_eps = f64::EPSILON.sqrt();

    for _ in 0..500 {
        let xm = 0.5 * (a + b);
        let tol1 = sqrt_eps * x.abs() + xatol / 3.0;
        let tol2 = 2.0 * tol1;
        if (x - xm).abs() <= tol2 - 0.5 * (b - a) {
            return x;
        }
        let mut use_golden = true;
        if e.abs() > tol1 {
            let r = (x - w) * (fx - fv);
            let mut q = (x - v) * (fx - fw);
            let mut p = (x - v) * q - (x - w) * r;
            q = 2.0 * (q - r);
            if q > 0.0 {
                p = -p;
            } else {
                q = -q;
            }
            let etemp = e;
            e = d;
            if p.abs() < (0.5 * q * etemp).abs() && p > q * (a - x) && p < q * (b - x) {
                d = p / q;
                let u = x + d;
                if (u - a) < tol2 || (b - u) < tol2 {
                    d = if x < xm { tol1 } else { -tol1 };
                }
                use_golden = false;
            }
        }
        if use_golden {
            e = if x < xm { b - x } else { a - x };
            d = golden * e;
        }
        let u = if d.abs() >= tol1 {
            x + d
        } else if d > 0.0 {
            x + tol1
        } else {
            x - tol1
        };
        let fu = f(u);
        if fu <= fx {
            if u >= x { a = x; } else { b = x; }
            v = w;
            fv = fw;
            w = x;
            fw = fx;
            x = u;
            fx = fu;
        } else {
            if u < x { a = u; } else { b = u; }
            if fu <= fw || w == x {
                v = w;
                fv = fw;
                w = u;
                fw = fu;
            } else if fu <= fv || v == x || v == w {
                v = u;
                fv = fu;
            }
        }
    }
    x
}

// ---------------------------------------------------------------------------------------------
// Spring models: Not-a-knot C2 CubicSpline + Poly

struct ExtInfo {
    xe: f64,
    fe: f64,
    be: f64,
    ce: f64,
    ue: f64,
}

struct CurveSpring {
    xs: Vec<f64>,
    fs: Vec<f64>,
    c: Vec<[f64; 4]>,  // [c3, c2, c1, c0]
    ca: Vec<[f64; 5]>, // [ca4, ca3, ca2, ca1, ca0]
    lo: f64,
    hi: f64,
    ext_lo: ExtInfo,
    ext_hi: ExtInfo,
}

fn solve_tridiag(a: &[f64], b: &[f64], c: &[f64], r: &[f64]) -> Vec<f64> {
    let n = b.len();
    let mut cp = vec![0.0; n];
    let mut dp = vec![0.0; n];
    cp[0] = c[0] / b[0];
    dp[0] = r[0] / b[0];
    for i in 1..n {
        let denom = b[i] - a[i] * cp[i - 1];
        cp[i] = if i + 1 < n { c[i] / denom } else { 0.0 };
        dp[i] = (r[i] - a[i] * dp[i - 1]) / denom;
    }
    let mut x = vec![0.0; n];
    x[n - 1] = dp[n - 1];
    for i in (0..(n - 1)).rev() {
        x[i] = dp[i] - cp[i] * x[i + 1];
    }
    x
}

impl CurveSpring {
    fn new(mut pts: Vec<(f64, f64)>, extend: &str, span_frac: f64) -> Self {
        if pts.len() < 4 {
            fail("the force-deflection curve needs at least 4 points", Some("give more points"));
        }
        pts.sort_by(|a, b| a.0.total_cmp(&b.0));
        let xs: Vec<f64> = pts.iter().map(|p| p.0).collect();
        let fs: Vec<f64> = pts.iter().map(|p| p.1).collect();
        for w in xs.windows(2) {
            if w[1] <= w[0] {
                fail(
                    "the curve's deflections repeat or fold back: a spring needs one force per deflection",
                    Some("give a single-valued curve (filter one case with curve_filter) or drop repeated points"),
                );
            }
        }
        let n = xs.len() - 1;
        let h: Vec<f64> = (0..n).map(|i| xs[i + 1] - xs[i]).collect();
        let d: Vec<f64> = (0..n).map(|i| (fs[i + 1] - fs[i]) / h[i]).collect();

        // Not-a-knot cubic spline second derivatives M[0..=n]
        let m_unk = n - 1; // M[1..=n-1]
        let mut sub = vec![0.0; m_unk];
        let mut diag = vec![0.0; m_unk];
        let mut sup = vec![0.0; m_unk];
        let mut rhs = vec![0.0; m_unk];
        for idx in 0..m_unk {
            let i = idx + 1;
            sub[idx] = h[i - 1];
            diag[idx] = 2.0 * (h[i - 1] + h[i]);
            sup[idx] = h[i];
            rhs[idx] = 6.0 * (d[i] - d[i - 1]);
        }
        // Eliminate M[0] = ((h0 + h1)/h1) M[1] - (h0/h1) M[2]
        diag[0] += h[0] * (h[0] + h[1]) / h[1];
        sup[0] -= h[0] * h[0] / h[1];
        // Eliminate M[n] = ((h_{n-2} + h_{n-1})/h_{n-2}) M[n-1] - (h_{n-1}/h_{n-2}) M[n-2]
        let last = m_unk - 1;
        sub[last] -= h[n - 1] * h[n - 1] / h[n - 2];
        diag[last] += h[n - 1] * (h[n - 2] + h[n - 1]) / h[n - 2];

        let m_int = solve_tridiag(&sub, &diag, &sup, &rhs);
        let mut m = vec![0.0; n + 1];
        for idx in 0..m_unk {
            m[idx + 1] = m_int[idx];
        }
        m[0] = ((h[0] + h[1]) / h[1]) * m[1] - (h[0] / h[1]) * m[2];
        m[n] = ((h[n - 2] + h[n - 1]) / h[n - 2]) * m[n - 1] - (h[n - 1] / h[n - 2]) * m[n - 2];

        let mut c = Vec::with_capacity(n);
        let mut ca = Vec::with_capacity(n);
        let mut u_acc = 0.0;
        for i in 0..n {
            let c3 = (m[i + 1] - m[i]) / (6.0 * h[i]);
            let c2 = 0.5 * m[i];
            let c1 = d[i] - h[i] * (2.0 * m[i] + m[i + 1]) / 6.0;
            let c0 = fs[i];
            c.push([c3, c2, c1, c0]);
            let ca4 = c3 / 4.0;
            let ca3 = c2 / 3.0;
            let ca2 = c1 / 2.0;
            let ca1 = c0;
            let ca0 = u_acc;
            ca.push([ca4, ca3, ca2, ca1, ca0]);
            let hi = h[i];
            u_acc = ca0 + hi * (ca1 + hi * (ca2 + hi * (ca3 + hi * ca4)));
        }

        let lo = xs[0];
        let hi = xs[n];
        let span = (hi - lo) * span_frac;
        let eval_slope_end = |i: usize, s: f64| -> f64 {
            let [a, b, c_, _] = c[i];
            c_ + s * (2.0 * b + s * 3.0 * a)
        };
        let make_ext = |xe: f64, fe: f64, be: f64, ue: f64| -> ExtInfo {
            let ce = if extend == "quadratic" {
                let mut num = 0.0;
                let mut den = 0.0;
                for (&xi, &fi) in xs.iter().zip(fs.iter()) {
                    if (xi - xe).abs() <= span + 1e-15 {
                        let s = xi - xe;
                        let r = fi - fe - be * s;
                        let s2 = s * s;
                        num += r * s2;
                        den += s2 * s2;
                    }
                }
                if den > 0.0 { num / den } else { 0.0 }
            } else {
                0.0
            };
            ExtInfo { xe, fe, be, ce, ue }
        };
        let ext_lo = make_ext(lo, fs[0], eval_slope_end(0, 0.0), 0.0);
        let ext_hi = make_ext(hi, fs[n], eval_slope_end(n - 1, h[n - 1]), u_acc);

        Self { xs, fs, c, ca, lo, hi, ext_lo, ext_hi }
    }

    #[inline]
    fn interval(&self, x: f64) -> usize {
        let p = self.xs.partition_point(|&xi| xi <= x);
        p.saturating_sub(1).min(self.c.len() - 1)
    }

    #[inline]
    fn force(&self, x: f64) -> f64 {
        if x < self.lo {
            let s = x - self.ext_lo.xe;
            return self.ext_lo.fe + s * (self.ext_lo.be + s * self.ext_lo.ce);
        }
        if x > self.hi {
            let s = x - self.ext_hi.xe;
            return self.ext_hi.fe + s * (self.ext_hi.be + s * self.ext_hi.ce);
        }
        let i = self.interval(x);
        let [a, b, c_, d] = self.c[i];
        let s = x - self.xs[i];
        d + s * (c_ + s * (b + s * a))
    }

    #[inline]
    fn slope(&self, x: f64) -> f64 {
        if x < self.lo {
            return self.ext_lo.be + 2.0 * self.ext_lo.ce * (x - self.ext_lo.xe);
        }
        if x > self.hi {
            return self.ext_hi.be + 2.0 * self.ext_hi.ce * (x - self.ext_hi.xe);
        }
        let i = self.interval(x);
        let [a, b, c_, _] = self.c[i];
        let s = x - self.xs[i];
        c_ + s * (2.0 * b + s * 3.0 * a)
    }

    #[inline]
    fn energy(&self, x: f64) -> f64 {
        if x < self.lo {
            let s = x - self.ext_lo.xe;
            return self.ext_lo.ue + s * (self.ext_lo.fe + s * (0.5 * self.ext_lo.be + s * self.ext_lo.ce / 3.0));
        }
        if x > self.hi {
            let s = x - self.ext_hi.xe;
            return self.ext_hi.ue + s * (self.ext_hi.fe + s * (0.5 * self.ext_hi.be + s * self.ext_hi.ce / 3.0));
        }
        let i = self.interval(x);
        let [a, b, c_, d, e_] = self.ca[i];
        let s = x - self.xs[i];
        e_ + s * (d + s * (c_ + s * (b + s * a)))
    }

    fn roots(&self) -> Vec<f64> {
        let mut r = Vec::new();
        for i in 0..self.c.len() {
            let [a, b, c_, d] = self.c[i];
            let h = self.xs[i + 1] - self.xs[i];
            let poly = |s: f64| d + s * (c_ + s * (b + s * a));
            let mut pts = vec![0.0, h];
            // Critical points: 3 a s^2 + 2 b s + c_ = 0
            if a.abs() > 1e-30 {
                let disc = 4.0 * b * b - 12.0 * a * c_;
                if disc >= 0.0 {
                    let sd = disc.sqrt();
                    for s in [(-2.0 * b - sd) / (6.0 * a), (-2.0 * b + sd) / (6.0 * a)] {
                        if s > 0.0 && s < h {
                            pts.push(s);
                        }
                    }
                }
            } else if b.abs() > 1e-30 {
                let s = -c_ / (2.0 * b);
                if s > 0.0 && s < h {
                    pts.push(s);
                }
            }
            pts.sort_by(f64::total_cmp);
            for w in pts.windows(2) {
                let (s0, s1) = (w[0], w[1]);
                let (f0, f1) = (poly(s0), poly(s1));
                if f0 == 0.0 {
                    r.push(self.xs[i] + s0);
                } else if f1 == 0.0 {
                    r.push(self.xs[i] + s1);
                } else if f0 * f1 < 0.0 {
                    r.push(self.xs[i] + brentq(poly, s0, s1, 1e-15 * h.max(1e-12)));
                }
            }
        }
        let fmax = self.fs.iter().map(|v| v.abs()).fold(0.0f64, f64::max).max(1.0);
        for xe in [self.lo, self.hi] {
            if self.force(xe).abs() <= 1e-9 * fmax {
                r.push(xe);
            }
        }
        r.sort_by(f64::total_cmp);
        let tol = 1e-9 * (self.hi - self.lo);
        let mut out = Vec::new();
        for t in r {
            if out.last().is_none_or(|&prev| t - prev > tol) {
                out.push(t);
            }
        }
        out
    }
}

enum Spring {
    Curve(CurveSpring),
    Poly { k: f64, k3: f64 },
}

impl Spring {
    fn force(&self, x: f64) -> f64 {
        match self {
            Spring::Curve(c) => c.force(x),
            Spring::Poly { k, k3 } => x * (k + k3 * x * x),
        }
    }
    fn slope(&self, x: f64) -> f64 {
        match self {
            Spring::Curve(c) => c.slope(x),
            Spring::Poly { k, k3 } => k + 3.0 * k3 * x * x,
        }
    }
    fn energy(&self, x: f64) -> f64 {
        match self {
            Spring::Curve(c) => c.energy(x),
            Spring::Poly { k, k3 } => x * x * (0.5 * k + 0.25 * k3 * x * x),
        }
    }
    fn roots(&self) -> Vec<f64> {
        match self {
            Spring::Curve(c) => c.roots(),
            Spring::Poly { k, k3 } => {
                if *k3 != 0.0 && -k / k3 > 0.0 {
                    let a = (-k / k3).sqrt();
                    vec![-a, 0.0, a]
                } else {
                    vec![0.0]
                }
            }
        }
    }
    fn bounds(&self) -> (f64, f64) {
        match self {
            Spring::Curve(c) => (c.lo, c.hi),
            Spring::Poly { .. } => (f64::NEG_INFINITY, f64::INFINITY),
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Dormand-Prince 5(4) RK45 with FSAL + 4th-order Shampine dense output

type State = [f64; 8];

#[derive(Clone)]
struct DenseStep {
    t_old: f64,
    h: f64,
    y_old: State,
    k: [State; 7],
}

impl DenseStep {
    fn eval(&self, t: f64) -> State {
        const P: [[f64; 4]; 7] = [
            [1.0, -8048581381.0 / 2820520608.0, 8663915743.0 / 2820520608.0, -12715105075.0 / 11282082432.0],
            [0.0, 0.0, 0.0, 0.0],
            [0.0, 131558114200.0 / 32700410799.0, -68118460800.0 / 10900136933.0, 87487479700.0 / 32700410799.0],
            [0.0, -1754552775.0 / 470086768.0, 14199869525.0 / 1410260304.0, -10690763975.0 / 1880347072.0],
            [0.0, 127303824393.0 / 49829197408.0, -318862633887.0 / 49829197408.0, 701980252875.0 / 199316789632.0],
            [0.0, -282668133.0 / 205662961.0, 2019193451.0 / 616988883.0, -1453857185.0 / 822651844.0],
            [0.0, 40617522.0 / 29380423.0, -110615467.0 / 29380423.0, 69997945.0 / 29380423.0],
        ];
        let x = (t - self.t_old) / self.h;
        let x2 = x * x;
        let x3 = x2 * x;
        let x4 = x3 * x;
        let mut w = [0.0; 7];
        for j in 0..7 {
            w[j] = self.h * (P[j][0] * x + P[j][1] * x2 + P[j][2] * x3 + P[j][3] * x4);
        }
        let mut y = self.y_old;
        for i in 0..8 {
            y[i] += w[0] * self.k[0][i]
                + w[2] * self.k[2][i]
                + w[3] * self.k[3][i]
                + w[4] * self.k[4][i]
                + w[5] * self.k[5][i]
                + w[6] * self.k[6][i];
        }
        y
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum EvKind {
    EnterLower,
    EnterUpper,
    LeaveLower,
    LeaveUpper,
    Barrier(usize),
}

struct Model {
    m: f64,
    g_along: f64,
    spring: Spring,
    extra_k: f64,
    scale: f64,
    x_r: f64,
    u_r: f64,
    k0: f64,
    c_m: f64,
    c_e: f64,
    piezo: bool,
    theta: f64,
    cp: f64,
    stop_lo: Option<f64>,
    stop_up: Option<f64>,
    k_s: f64,
    c_s: f64,
    barriers: Vec<f64>,
    rtol: f64,
    atol: State,
}

impl Model {
    #[inline]
    fn f_spring(&self, x: f64) -> f64 {
        self.scale * self.spring.force(x) + self.extra_k * (x - self.x_r) - self.m * self.g_along
    }

    #[inline]
    fn u_spring(&self, x: f64) -> f64 {
        let dx = x - self.x_r;
        self.scale * self.spring.energy(x) + 0.5 * self.extra_k * dx * dx - self.m * self.g_along * x - self.u_r
    }

    #[inline]
    fn stored(&self, y: &State) -> f64 {
        0.5 * self.m * y[1] * y[1] + self.u_spring(self.x_r + y[0]) + 0.5 * self.cp * y[2] * y[2]
    }
}

#[derive(Clone, Default)]
struct ContactStats {
    impacts: usize,
    peak_force_n: f64,
    max_pen_m: f64,
    max_speed_mps: f64,
    restitution: Vec<f64>,
    contact_times: Vec<f64>,
    t_in: Option<f64>,
    v_in: Option<f64>,
}

struct Sim {
    r_load: Option<f64>,
    lo_on: bool,
    up_on: bool,
    nfev: usize,
    segments: usize,
    snaps: usize,
    c_lo: ContactStats,
    c_up: ContactStats,
    t: f64,
    max_outside: f64,
    ke_max: f64,
}

impl Sim {
    fn new(r_load: Option<f64>) -> Self {
        Self {
            r_load,
            lo_on: false,
            up_on: false,
            nfev: 0,
            segments: 0,
            snaps: 0,
            c_lo: ContactStats::default(),
            c_up: ContactStats::default(),
            t: 0.0,
            max_outside: 0.0,
            ke_max: 0.0,
        }
    }

    #[inline]
    fn stop_force(&self, mdl: &Model, upper: bool, u: f64, v: f64) -> f64 {
        if upper {
            if !self.up_on { return 0.0; }
            let s = mdl.stop_up.unwrap();
            -(mdl.k_s * (u - s) + mdl.c_s * v)
        } else {
            if !self.lo_on { return 0.0; }
            let s = mdl.stop_lo.unwrap();
            mdl.k_s * (s - u) - mdl.c_s * v
        }
    }

    #[inline]
    fn rhs<F: Fn(f64) -> f64>(&self, mdl: &Model, accel: &F, t: f64, y: &State) -> State {
        let (u, v, v_elec) = (y[0], y[1], y[2]);
        let fs = mdl.f_spring(mdl.x_r + u);
        let fst = if self.up_on {
            let s = mdl.stop_up.unwrap();
            -(mdl.k_s * (u - s) + mdl.c_s * v)
        } else if self.lo_on {
            let s = mdl.stop_lo.unwrap();
            mdl.k_s * (s - u) - mdl.c_s * v
        } else {
            0.0
        };
        let a = accel(t);
        let (dv_e, p_load) = match self.r_load {
            Some(r) if r > 0.0 => ((mdl.theta * v - v_elec / r) / mdl.cp, v_elec * v_elec / r),
            _ => (0.0, 0.0),
        };
        let dv = (-fs - (mdl.c_m + mdl.c_e) * v - mdl.theta * v_elec + fst) / mdl.m - a;
        [v, dv, dv_e, -mdl.m * a * v, mdl.c_m * v * v, mdl.c_e * v * v, p_load, -fst * v]
    }

    fn eval_event(&self, mdl: &Model, kind: EvKind, y: &State) -> f64 {
        match kind {
            EvKind::LeaveUpper => {
                let s = mdl.stop_up.unwrap();
                mdl.k_s * (y[0] - s) + mdl.c_s * y[1]
            }
            EvKind::LeaveLower => {
                let s = mdl.stop_lo.unwrap();
                mdl.k_s * (s - y[0]) - mdl.c_s * y[1]
            }
            EvKind::EnterUpper => {
                let s = mdl.stop_up.unwrap();
                let d = mdl.k_s * (y[0] - s);
                d.min(d + mdl.c_s * y[1])
            }
            EvKind::EnterLower => {
                let s = mdl.stop_lo.unwrap();
                let d = mdl.k_s * (s - y[0]);
                d.min(d - mdl.c_s * y[1])
            }
            EvKind::Barrier(idx) => y[0] - (mdl.barriers[idx] - mdl.x_r),
        }
    }

    fn active_events(&self, mdl: &Model) -> Vec<(EvKind, bool, i8)> {
        let mut evs = Vec::new();
        if mdl.stop_lo.is_some() {
            if self.lo_on {
                evs.push((EvKind::LeaveLower, true, -1));
            } else {
                evs.push((EvKind::EnterLower, true, 1));
            }
        }
        if mdl.stop_up.is_some() {
            if self.up_on {
                evs.push((EvKind::LeaveUpper, true, -1));
            } else {
                evs.push((EvKind::EnterUpper, true, 1));
            }
        }
        for i in 0..mdl.barriers.len() {
            evs.push((EvKind::Barrier(i), false, 0));
        }
        evs
    }

    fn run<F: Fn(f64) -> f64>(
        &mut self,
        mdl: &Model,
        mut y: State,
        t1: f64,
        accel: &F,
        ts: &[f64],
        max_step: f64,
    ) -> (State, Vec<f64>, Vec<State>) {
        let mut out_t = Vec::with_capacity(ts.len());
        let mut out_y = Vec::with_capacity(ts.len());
        let want_t1 = !ts.is_empty() && (ts[ts.len() - 1] - t1).abs() <= 1e-12 * t1.abs().max(1.0);
        let mut ts_idx = 0usize;
        while ts_idx < ts.len() && ts[ts_idx] <= self.t {
            ts_idx += 1;
        }

        while self.t < t1 - 1e-15 * t1.abs().max(1.0) {
            let evs = self.active_events(mdl);
            let in_contact = self.lo_on || self.up_on;
            let t_seg_start = self.t;
            let mut dense_segs: Vec<DenseStep> = Vec::new();

            // RK45 integration of one smooth segment
            let mut t = self.t;
            let mut k0 = self.rhs(mdl, accel, t, &y);
            self.nfev += 1;
            self.segments += 1;

            // Initial step size estimate
            let mut h = {
                let mut d0 = 0.0;
                let mut d1 = 0.0;
                for i in 0..8 {
                    let sc = mdl.atol[i] + mdl.rtol * y[i].abs();
                    d0 += (y[i] / sc).powi(2);
                    d1 += (k0[i] / sc).powi(2);
                }
                d0 = (d0 / 8.0).sqrt();
                d1 = (d1 / 8.0).sqrt();
                let h0 = if d0 < 1e-5 || d1 < 1e-5 { 1e-6 } else { 0.01 * d0 / d1 };
                h0.min(max_step).min(t1 - t)
            };
            let mut g_old: Vec<f64> = evs.iter().map(|&(ek, _, _)| self.eval_event(mdl, ek, &y)).collect();
            let mut first_step = true;
            let mut hit: Option<(EvKind, f64, State)> = None;

            for _step_guard in 0..5_000_000 {
                if t >= t1 - 1e-15 * t1.abs().max(1.0) {
                    break;
                }
                h = h.min(max_step).min(t1 - t);
                if h <= 0.0 {
                    break;
                }

                // 6 stages (FSAL)
                let mut y1 = [0.0; 8];
                for i in 0..8 { y1[i] = y[i] + h * (0.2 * k0[i]); }
                let k1 = self.rhs(mdl, accel, t + 0.2 * h, &y1);

                let mut y2 = [0.0; 8];
                for i in 0..8 { y2[i] = y[i] + h * (3.0 / 40.0 * k0[i] + 9.0 / 40.0 * k1[i]); }
                let k2 = self.rhs(mdl, accel, t + 0.3 * h, &y2);

                let mut y3 = [0.0; 8];
                for i in 0..8 { y3[i] = y[i] + h * (44.0 / 45.0 * k0[i] - 56.0 / 15.0 * k1[i] + 32.0 / 9.0 * k2[i]); }
                let k3 = self.rhs(mdl, accel, t + 0.8 * h, &y3);

                let mut y4 = [0.0; 8];
                for i in 0..8 {
                    y4[i] = y[i]
                        + h * (19372.0 / 6561.0 * k0[i] - 25360.0 / 2187.0 * k1[i] + 64448.0 / 6561.0 * k2[i] - 212.0 / 729.0 * k3[i]);
                }
                let k4 = self.rhs(mdl, accel, t + (8.0 / 9.0) * h, &y4);

                let mut y5 = [0.0; 8];
                for i in 0..8 {
                    y5[i] = y[i]
                        + h * (9017.0 / 3168.0 * k0[i] - 355.0 / 33.0 * k1[i] + 46732.0 / 5247.0 * k2[i] + 49.0 / 176.0 * k3[i]
                            - 5103.0 / 18656.0 * k4[i]);
                }
                let k5 = self.rhs(mdl, accel, t + h, &y5);

                let mut y_new = [0.0; 8];
                for i in 0..8 {
                    y_new[i] = y[i]
                        + h * (35.0 / 384.0 * k0[i] + 500.0 / 1113.0 * k2[i] + 125.0 / 192.0 * k3[i] - 2187.0 / 6784.0 * k4[i]
                            + 11.0 / 84.0 * k5[i]);
                }
                let k6 = self.rhs(mdl, accel, t + h, &y_new);
                self.nfev += 6;

                // Error norm
                let mut err_sq = 0.0;
                for i in 0..8 {
                    let e_i = h
                        * (-71.0 / 57600.0 * k0[i] + 71.0 / 16695.0 * k2[i] - 71.0 / 1920.0 * k3[i] + 17253.0 / 339200.0 * k4[i]
                            - 22.0 / 525.0 * k5[i] + 1.0 / 40.0 * k6[i]);
                    let sc = mdl.atol[i] + mdl.rtol * y[i].abs().max(y_new[i].abs());
                    let r = e_i / sc;
                    err_sq += r * r;
                }
                let err = (err_sq / 8.0).sqrt();

                if err <= 1.0 || h <= 1e-15 * t.abs().max(1.0) {
                    // Accept step
                    let t_new = t + h;
                    let ds = DenseStep { t_old: t, h, y_old: y, k: [k0, k1, k2, k3, k4, k5, k6] };

                    // Check events
                    let g_new: Vec<f64> = evs.iter().map(|&(ek, _, _)| self.eval_event(mdl, ek, &y_new)).collect();
                    let mut earliest_term: Option<(EvKind, f64, State)> = None;
                    let mut barrier_hits: Vec<f64> = Vec::new();

                    for (idx, &(ek, term, dir)) in evs.iter().enumerate() {
                        let go = g_old[idx];
                        let gn = g_new[idx];
                        if first_step && go == 0.0 {
                            continue;
                        }
                        let crossed = match dir {
                            1 => (go < 0.0 && gn >= 0.0) || (go <= 0.0 && gn > 0.0 && !first_step),
                            -1 => (go > 0.0 && gn <= 0.0) || (go >= 0.0 && gn < 0.0 && !first_step),
                            _ => (go < 0.0 && gn >= 0.0) || (go > 0.0 && gn <= 0.0),
                        };
                        if crossed {
                            let tev = brentq(|tau| self.eval_event(mdl, ek, &ds.eval(tau)), t, t_new, 1e-14 * t_new.abs().max(1.0));
                            if term {
                                if earliest_term.is_none_or(|(_, prev_t, _)| tev < prev_t) {
                                    earliest_term = Some((ek, tev, ds.eval(tev)));
                                }
                            } else {
                                barrier_hits.push(tev);
                            }
                        }
                    }

                    let t_end_step = earliest_term.map(|(_, tev, _)| tev).unwrap_or(t_new);
                    for tb in barrier_hits {
                        if tb <= t_end_step + 1e-15 {
                            self.snaps += 1;
                        }
                    }

                    // Emit requested t_eval samples in (t, t_end_step]
                    while ts_idx < ts.len() && ts[ts_idx] <= t_end_step + 1e-15 * t_end_step.abs().max(1.0) {
                        let tq = ts[ts_idx];
                        if tq < t1 - 1e-12 * t1.abs().max(1.0) || want_t1 {
                            out_t.push(tq);
                            out_y.push(ds.eval(tq.clamp(t, t_new)));
                        }
                        ts_idx += 1;
                    }

                    if in_contact {
                        dense_segs.push(ds);
                    }

                    first_step = false;
                    if let Some(term_hit) = earliest_term {
                        hit = Some(term_hit);
                        break;
                    }

                    t = t_new;
                    y = y_new;
                    k0 = k6;
                    g_old = g_new;

                    let fac = if err == 0.0 { 5.0 } else { (0.9 * err.powf(-0.2)).clamp(0.2, 5.0) };
                    h = (h * fac).min(max_step);
                } else {
                    let fac = (0.9 * err.powf(-0.2)).clamp(0.1, 0.5);
                    h *= fac;
                }
            }

            let t_seg_end = hit.map(|(_, th, _)| th).unwrap_or(t1);
            if in_contact && !dense_segs.is_empty() {
                let upper = self.up_on;
                let s_at = if upper { mdl.stop_up.unwrap() } else { mdl.stop_lo.unwrap() };
                let mut fvals = Vec::with_capacity(201);
                let mut max_pen = 0.0f64;
                let mut seg_i = 0usize;
                for j in 0..201 {
                    let tau = t_seg_start + (t_seg_end - t_seg_start) * (j as f64) / 200.0;
                    while seg_i + 1 < dense_segs.len() && tau > dense_segs[seg_i].t_old + dense_segs[seg_i].h {
                        seg_i += 1;
                    }
                    let yj = dense_segs[seg_i].eval(tau);
                    fvals.push(self.stop_force(mdl, upper, yj[0], yj[1]).abs());
                    let pen = if upper { yj[0] - s_at } else { s_at - yj[0] };
                    max_pen = max_pen.max(pen);
                }
                let mut jmax = 0usize;
                for j in 1..fvals.len() {
                    if fvals[j] > fvals[jmax] {
                        jmax = j;
                    }
                }
                let mut fpk = fvals[jmax];
                if jmax > 0 && jmax + 1 < fvals.len() {
                    let (a_, b_, c_) = (fvals[jmax - 1], fvals[jmax], fvals[jmax + 1]);
                    let den = a_ - 2.0 * b_ + c_;
                    if den < 0.0 {
                        fpk = b_ - (a_ - c_).powi(2) / (8.0 * den);
                    }
                }
                let cs = if upper { &mut self.c_up } else { &mut self.c_lo };
                cs.peak_force_n = cs.peak_force_n.max(fpk);
                cs.max_pen_m = cs.max_pen_m.max(max_pen);
            }

            match hit {
                None => {
                    self.t = t1;
                    break;
                }
                Some((ek, th, yh)) => {
                    match ek {
                        EvKind::EnterUpper => {
                            self.up_on = true;
                            self.c_up.impacts += 1;
                            self.c_up.t_in = Some(th);
                            self.c_up.v_in = Some(yh[1].abs());
                            self.c_up.max_speed_mps = self.c_up.max_speed_mps.max(yh[1].abs());
                        }
                        EvKind::EnterLower => {
                            self.lo_on = true;
                            self.c_lo.impacts += 1;
                            self.c_lo.t_in = Some(th);
                            self.c_lo.v_in = Some(yh[1].abs());
                            self.c_lo.max_speed_mps = self.c_lo.max_speed_mps.max(yh[1].abs());
                        }
                        EvKind::LeaveUpper => {
                            self.up_on = false;
                            if let (Some(ti), Some(vi)) = (self.c_up.t_in, self.c_up.v_in)
                                && vi > 0.0
                            {
                                self.c_up.restitution.push(yh[1].abs() / vi);
                                self.c_up.contact_times.push(th - ti);
                            }
                        }
                        EvKind::LeaveLower => {
                            self.lo_on = false;
                            if let (Some(ti), Some(vi)) = (self.c_lo.t_in, self.c_lo.v_in)
                                && vi > 0.0
                            {
                                self.c_lo.restitution.push(yh[1].abs() / vi);
                                self.c_lo.contact_times.push(th - ti);
                            }
                        }
                        EvKind::Barrier(_) => unreachable!(),
                    }
                    self.t = th;
                    y = yh;
                }
            }
        }
        (y, out_t, out_y)
    }

    fn track(&mut self, mdl: &Model, ys: &[State]) -> f64 {
        if ys.is_empty() {
            return 0.0;
        }
        for row in ys {
            self.ke_max = self.ke_max.max(0.5 * mdl.m * row[1] * row[1]);
        }
        if let Spring::Curve(ref cs) = mdl.spring {
            let mut cnt = 0usize;
            for row in ys {
                let x = mdl.x_r + row[0];
                let out = (cs.lo - x).max(x - cs.hi);
                if out > self.max_outside {
                    self.max_outside = out;
                }
                if out > 0.0 {
                    cnt += 1;
                }
            }
            return (cnt as f64) / (ys.len() as f64);
        }
        0.0
    }

    fn balance(&self, mdl: &Model, y0: &State, y1: &State) -> f64 {
        let e_in = y1[3] - y0[3];
        let e_out = (y1[4] - y0[4]) + (y1[5] - y0[5]) + (y1[6] - y0[6]) + (y1[7] - y0[7]);
        let ds = mdl.stored(y1) - mdl.stored(y0);
        let den = e_in.abs().max(e_out.abs()).max(self.ke_max).max(1e-300);
        (e_in - e_out - ds).abs() / den
    }
}

// ---------------------------------------------------------------------------------------------
// Linear closed-form response & window stats

fn linear_response(mdl: &Model, f: f64, a_peak: f64, r_load: Option<f64>) -> ((f64, f64), (f64, f64), f64, f64) {
    let w = 2.0 * PI * f;
    let mut d_re = mdl.k0 - mdl.m * w * w;
    let mut d_im = (mdl.c_m + mdl.c_e) * w;
    if mdl.piezo
        && let Some(r) = r_load
        && r > 0.0
    {
        let wr = w * r;
        let wrc = wr * mdl.cp;
        let denom = 1.0 + wrc * wrc;
        let num_re = w * mdl.theta * mdl.theta * r;
        // i * num_re / (1 + i wrc) = num_re * (wrc + i) / (1 + wrc^2)
        d_re += num_re * wrc / denom;
        d_im += num_re / denom;
    }
    let d_sq = d_re * d_re + d_im * d_im;
    let z_re = -mdl.m * a_peak * d_re / d_sq;
    let z_im = mdl.m * a_peak * d_im / d_sq;
    let (v_re, v_im, p_load) = if mdl.piezo
        && let Some(r) = r_load
        && r > 0.0
    {
        // Vc = i w theta R Z / (1 + i w R Cp)
        let k = w * mdl.theta * r;
        let num_re = -k * z_im;
        let num_im = k * z_re;
        let wrc = w * r * mdl.cp;
        let den = 1.0 + wrc * wrc;
        let vr = (num_re + num_im * wrc) / den;
        let vi = (num_im - num_re * wrc) / den;
        (vr, vi, (vr * vr + vi * vi) / (2.0 * r))
    } else {
        (0.0, 0.0, 0.0)
    };
    let p_ideal = 0.5 * mdl.c_e * w * w * (z_re * z_re + z_im * z_im);
    ((z_re, z_im), (v_re, v_im), p_load, p_ideal)
}

fn linear_best_load(mdl: &Model, f: f64) -> f64 {
    let w = 2.0 * PI * f;
    let a = mdl.k0 - mdl.m * w * w;
    let b = (mdl.c_m + mdl.c_e) * w;
    ((a * a + b * b) / ((b * w * mdl.cp).powi(2) + (a * w * mdl.cp + w * mdl.theta * mdl.theta).powi(2))).sqrt()
}

fn y_start(mdl: &Model, start: &str, f: Option<f64>, a_peak: f64, r_load: Option<f64>) -> State {
    let mut y = [0.0; 8];
    if start == "linear"
        && let Some(freq) = f
    {
        let (z, vc, _, _) = linear_response(mdl, freq, a_peak, r_load);
        y[0] = z.1;
        y[1] = 2.0 * PI * freq * z.0;
        y[2] = vc.1;
    }
    y
}

struct WindowStats {
    swing_mm: f64,
    swing_max_mm: f64,
    swing_min_mm: f64,
    mean_offset_mm: f64,
    swing_rms_mm: f64,
    velocity_peak_mps: f64,
    fundamental_mm: Option<f64>,
    phase_lag_deg: Option<f64>,
    power_load_uw: f64,
    power_ideal_uw: f64,
    power_uw: f64,
    power_input_uw: f64,
    power_mech_loss_uw: f64,
    power_stop_loss_uw: f64,
    voltage_rms_v: Option<f64>,
    voltage_peak_v: Option<f64>,
}

fn window_stats(mdl: &Model, sim: &Sim, ts: &[f64], ys: &[State], f: Option<f64>, e0: &State, e1: &State, dur: f64) -> WindowStats {
    let n = ys.len();
    let mut imax = 0usize;
    let mut imin = 0usize;
    let mut sum_u = 0.0;
    let mut vpeak = 0.0f64;
    for (i, row) in ys.iter().enumerate() {
        if row[0] > ys[imax][0] { imax = i; }
        if row[0] < ys[imin][0] { imin = i; }
        sum_u += row[0];
        vpeak = vpeak.max(row[1].abs());
    }
    let refine = |i: usize, sgn: f64| -> f64 {
        if i > 0 && i + 1 < n {
            let (a_, b_, c_) = (sgn * ys[i - 1][0], sgn * ys[i][0], sgn * ys[i + 1][0]);
            let den = a_ - 2.0 * b_ + c_;
            if den < 0.0 {
                return sgn * (b_ - (a_ - c_).powi(2) / (8.0 * den));
            }
        }
        ys[i][0]
    };
    let umax = refine(imax, 1.0);
    let umin = refine(imin, -1.0);
    let mean_u = sum_u / (n as f64);
    let rms_u = (ys.iter().map(|r| (r[0] - mean_u).powi(2)).sum::<f64>() / (n as f64)).sqrt();

    let (fund, phase) = if let Some(freq) = f {
        let w = 2.0 * PI * freq;
        let t0 = ts[0];
        let mut s_sin = 0.0;
        let mut s_cos = 0.0;
        for (&ti, row) in ts.iter().zip(ys.iter()) {
            let ph = w * (ti - t0);
            s_sin += row[0] * ph.sin();
            s_cos += row[0] * ph.cos();
        }
        let a1 = 2.0 * s_sin / (n as f64);
        let b1 = 2.0 * s_cos / (n as f64);
        let ph_deg = (180.0 - b1.atan2(a1).to_degrees()).rem_euclid(360.0);
        (Some(a1.hypot(b1) * 1e3), Some(ph_deg))
    } else {
        (None, None)
    };

    let p_in = (e1[3] - e0[3]) / dur * 1e6;
    let p_mech = (e1[4] - e0[4]) / dur * 1e6;
    let p_ideal = (e1[5] - e0[5]) / dur * 1e6;
    let p_load = (e1[6] - e0[6]) / dur * 1e6;
    let p_stop = (e1[7] - e0[7]) / dur * 1e6;

    let (v_rms, v_pk) = if mdl.piezo && sim.r_load.is_some_and(|r| r > 0.0) {
        let rms = (ys.iter().map(|r| r[2] * r[2]).sum::<f64>() / (n as f64)).sqrt();
        let pk = ys.iter().map(|r| r[2].abs()).fold(0.0f64, f64::max);
        (Some(rms), Some(pk))
    } else {
        (None, None)
    };

    WindowStats {
        swing_mm: 0.5 * (umax - umin) * 1e3,
        swing_max_mm: umax * 1e3,
        swing_min_mm: umin * 1e3,
        mean_offset_mm: mean_u * 1e3,
        swing_rms_mm: rms_u * 1e3,
        velocity_peak_mps: vpeak,
        fundamental_mm: fund,
        phase_lag_deg: phase,
        power_load_uw: p_load,
        power_ideal_uw: p_ideal,
        power_uw: p_load + p_ideal,
        power_input_uw: p_in,
        power_mech_loss_uw: p_mech,
        power_stop_loss_uw: p_stop,
        voltage_rms_v: v_rms,
        voltage_peak_v: v_pk,
    }
}

struct SteadyResult {
    stats: WindowStats,
    settled: bool,
    settle_cycles: usize,
    snaps_measured: usize,
    snaps_step: usize,
    well_at_end: Option<&'static str>,
    out_frac: f64,
    lo_imp_per_cyc: f64,
    lo_pk_force: f64,
    up_imp_per_cyc: f64,
    up_pk_force: f64,
    samples: (Vec<f64>, Vec<State>, f64, f64, f64), // (ts, ys, w, t_start, A)
}

fn steady(
    mdl: &Model,
    sim: &mut Sim,
    mut y: State,
    f: f64,
    a_peak: f64,
    settle_tol: f64,
    max_settle: usize,
    measure_cycles: usize,
) -> (State, SteadyResult) {
    let period = 1.0 / f;
    let w = 2.0 * PI * f;
    let t_start = sim.t;
    let accel = |t: f64| a_peak * (w * (t - t_start)).sin();
    let has_stops = mdl.stop_lo.is_some() || mdl.stop_up.is_some();
    let max_step = period / if has_stops { 200.0 } else { 16.0 };

    let mut prev: Option<[f64; 5]> = None;
    let mut settled = false;
    let mut cycles = 0usize;
    let snaps_start = sim.snaps;

    while cycles < max_settle {
        let n = BLOCK_CYCLES;
        let t0 = sim.t;
        let n_samp = n * SAMPLES_PER_CYCLE;
        let ts: Vec<f64> = (1..=n_samp).map(|k| t0 + (k as f64) * (period / (SAMPLES_PER_CYCLE as f64))).collect();
        let y0 = y;
        let (yn, tt, yy) = sim.run(mdl, y, t0 + (n as f64) * period, &accel, &ts, max_step);
        y = yn;
        sim.track(mdl, &yy);
        cycles += n;

        let mut s_sin = 0.0;
        let mut s_cos = 0.0;
        let mut umax = f64::NEG_INFINITY;
        let mut umin = f64::INFINITY;
        for (&ti, row) in tt.iter().zip(yy.iter()) {
            let ph = w * (ti - t_start);
            s_sin += row[0] * ph.sin();
            s_cos += row[0] * ph.cos();
            umax = umax.max(row[0]);
            umin = umin.min(row[0]);
        }
        let cnt = yy.len().max(1) as f64;
        let a1 = 2.0 * s_sin / cnt;
        let b1 = 2.0 * s_cos / cnt;
        let p_loss = ((y[4] - y0[4]) + (y[5] - y0[5]) + (y[6] - y0[6])) / ((n as f64) * period);
        let cur = [a1, b1, umax, umin, p_loss];
        if let Some(pr) = prev {
            let sc = cur[0].abs().max(cur[1].abs()).max(cur[2].abs()).max(cur[3].abs()).max(1e-30);
            let du = (cur[0] - pr[0])
                .abs()
                .max((cur[1] - pr[1]).abs())
                .max((cur[2] - pr[2]).abs())
                .max((cur[3] - pr[3]).abs())
                / sc;
            let dp = (cur[4] - pr[4]).abs() / cur[4].abs().max(1e-300);
            if du < settle_tol && dp < settle_tol {
                settled = true;
                break;
            }
        }
        prev = Some(cur);
    }

    // Measurement window
    let t0 = sim.t;
    let n_samp = measure_cycles * SAMPLES_PER_CYCLE;
    let ts_req: Vec<f64> = (1..n_samp).map(|k| t0 + (k as f64) * (period / (SAMPLES_PER_CYCLE as f64))).collect();
    let e0 = y;
    let snaps0 = sim.snaps;
    let imp0_lo = sim.c_lo.impacts;
    let imp0_up = sim.c_up.impacts;
    let pk0_lo = sim.c_lo.peak_force_n;
    let pk0_up = sim.c_up.peak_force_n;
    sim.c_lo.peak_force_n = 0.0;
    sim.c_up.peak_force_n = 0.0;

    let (yn, tt_rest, yy_rest) = sim.run(mdl, y, t0 + (measure_cycles as f64) * period, &accel, &ts_req, max_step);
    y = yn;
    let mut tt = Vec::with_capacity(1 + tt_rest.len());
    let mut yy = Vec::with_capacity(1 + yy_rest.len());
    tt.push(t0);
    yy.push(e0);
    tt.extend(tt_rest);
    yy.extend(yy_rest);

    let out_frac = sim.track(mdl, &yy);
    let stats = window_stats(mdl, sim, &tt, &yy, Some(f), &e0, &y, (measure_cycles as f64) * period);
    let well_at_end = if !mdl.barriers.is_empty() {
        let wi = |x: f64| mdl.barriers.iter().filter(|&&b| b < x).count();
        Some(if wi(mdl.x_r + y[0]) == wi(mdl.x_r) { "rest" } else { "other" })
    } else {
        None
    };
    let lo_imp = (sim.c_lo.impacts - imp0_lo) as f64 / (measure_cycles as f64);
    let up_imp = (sim.c_up.impacts - imp0_up) as f64 / (measure_cycles as f64);
    let lo_pk = sim.c_lo.peak_force_n;
    let up_pk = sim.c_up.peak_force_n;
    sim.c_lo.peak_force_n = sim.c_lo.peak_force_n.max(pk0_lo);
    sim.c_up.peak_force_n = sim.c_up.peak_force_n.max(pk0_up);

    let res = SteadyResult {
        stats,
        settled,
        settle_cycles: cycles,
        snaps_measured: sim.snaps - snaps0,
        snaps_step: sim.snaps - snaps_start,
        well_at_end,
        out_frac,
        lo_imp_per_cyc: lo_imp,
        lo_pk_force: lo_pk,
        up_imp_per_cyc: up_imp,
        up_pk_force: up_pk,
        samples: (tt, yy, w, t_start, a_peak),
    };
    (y, res)
}

fn restitution(z: f64) -> (f64, f64) {
    let wd = (1.0 - z * z).sqrt();
    let phi = PI - (2.0 * z * wd).atan2(1.0 - 2.0 * z * z);
    let ts_w = phi / wd;
    let e = -(-z * ts_w).exp() * (phi.cos() - (z / wd) * phi.sin());
    (e, phi)
}

fn fnum(req: &Map<String, Value>, key: &str, default: Option<f64>, min: Option<f64>, positive: bool) -> Option<f64> {
    let v = match req.get(key) {
        Some(Value::Null) | None => default?,
        Some(val) => val.as_f64().unwrap_or_else(|| fail(&format!("{key} must be a number, got {val}"), None)),
    };
    if !v.is_finite() {
        fail(&format!("{key} must be finite"), None);
    }
    if positive && v <= 0.0 {
        fail(&format!("{key} must be above 0 (got {v})"), None);
    }
    if let Some(mn) = min
        && v < mn
    {
        fail(&format!("{key} must be at least {mn} (got {v})"), None);
    }
    Some(v)
}

fn render_panels(panels: &[(Vec<LineSeries>, bool)]) {
    if panels.is_empty() {
        return;
    }
    let w = 750u32;
    let ph = 300u32;
    let mut full = RgbImage::from_pixel(w, ph * (panels.len() as u32), Rgb([255, 255, 255]));
    let tmp = out("_dyn_panel.png");
    for (idx, (series, logy)) in panels.iter().enumerate() {
        write_line_plot(&tmp, w, ph, series, *logy);
        if let Ok(img) = image::open(&tmp) {
            let rgb = img.to_rgb8();
            let y0 = (idx as u32) * ph;
            for py in 0..ph.min(rgb.height()) {
                for px in 0..w.min(rgb.width()) {
                    full.put_pixel(px, y0 + py, *rgb.get_pixel(px, py));
                }
            }
        }
    }
    let _ = std::fs::remove_file(&tmp);
    let _ = full.save(out("plot.png"));
}

fn main() {
    let req = Request::read();
    let mut warnings: Vec<String> = Vec::new();
    let m = fnum(&req.inputs, "mass_kg", None, None, true)
        .unwrap_or_else(|| fail("give mass_kg, the moving mass", Some("e.g. mass_kg=0.0167")));
    let g_along = fnum(&req.inputs, "gravity_mps2", Some(0.0), None, false).unwrap();

    let extend = req.str("extend").unwrap_or("quadratic");
    if extend != "quadratic" && extend != "linear" {
        fail("extend must be \"quadratic\" or \"linear\"", None);
    }
    let span_frac = fnum(&req.inputs, "extend_fit_span", Some(0.1), None, true).unwrap();

    let mut curve_note = Map::new();
    let is_curve = req.inputs.contains_key("curve") || req.inputs.contains_key("curve_points");
    let spring = if is_curve {
        let mut x_scale = fnum(&req.inputs, "x_scale_m", Some(1.0), None, true).unwrap();
        let mut f_scale = fnum(&req.inputs, "force_scale_N", Some(1.0), None, true).unwrap();
        let ei = fnum(&req.inputs, "curve_EI_Nm2", None, None, true);
        let l_c = fnum(&req.inputs, "curve_length_m", None, None, true);
        if ei.is_some() != l_c.is_some() {
            fail("give both curve_EI_Nm2 and curve_length_m (a dimensionless strip curve), or neither", None);
        }
        if let (Some(eiv), Some(lv)) = (ei, l_c) {
            x_scale = lv;
            f_scale = eiv / (lv * lv);
        }
        let sign = req.str("force_sign").unwrap_or("push");
        if sign != "push" && sign != "restoring" {
            fail("force_sign must be \"push\" (the force needed to hold the mass there) or \"restoring\" (the spring's force on the mass)", None);
        }
        let sgn = if sign == "push" { 1.0 } else { -1.0 };

        let pts: Vec<(f64, f64)> = if let Some(path) = req.str("curve") {
            let text = std::fs::read_to_string(path)
                .unwrap_or_else(|e| fail(&format!("cannot read the curve file: {e}"), Some("give a CSV file, e.g. curve=@r0001/curves.csv")));
            let mut lines = text.lines();
            let head_line = lines.next().unwrap_or_else(|| fail("the curve file has no rows", None));
            let headers: Vec<&str> = head_line.split(',').map(str::trim).collect();
            let cx = req.str("curve_x").unwrap_or("d_over_L");
            let cf = req.str("curve_force").unwrap_or("force");
            let ix = headers.iter().position(|&h| h == cx).unwrap_or_else(|| {
                fail(&format!("the curve file has no column {cx:?}"), Some(&format!("columns are {headers:?}: set curve_x and curve_force")))
            });
            let ifc = headers.iter().position(|&h| h == cf).unwrap_or_else(|| {
                fail(&format!("the curve file has no column {cf:?}"), Some(&format!("columns are {headers:?}: set curve_x and curve_force")))
            });
            let filt = req.inputs.get("curve_filter").and_then(Value::as_object);
            let mut out_pts = Vec::new();
            for line in lines {
                let tr = line.trim();
                if tr.is_empty() { continue; }
                let cols: Vec<&str> = tr.split(',').map(str::trim).collect();
                if cols.len() <= ix.max(ifc) { continue; }
                if let Some(fmap) = filt {
                    let mut ok = true;
                    for (fk, fv) in fmap {
                        let Some(ci) = headers.iter().position(|&h| h == fk) else { ok = false; break; };
                        let cell = cols.get(ci).copied().unwrap_or("");
                        if let (Ok(cfv), Some(vfv)) = (cell.parse::<f64>(), fv.as_f64()) {
                            ok = ok && cfv == vfv;
                        } else {
                            let s = fv.as_str().map(String::from).unwrap_or_else(|| fv.to_string());
                            ok = ok && cell == s;
                        }
                    }
                    if !ok { continue; }
                }
                let xv: f64 = cols[ix].parse().unwrap_or_else(|_| fail(&format!("columns {cx} and {cf} must hold numbers"), None));
                let fv: f64 = cols[ifc].parse().unwrap_or_else(|_| fail(&format!("columns {cx} and {cf} must hold numbers"), None));
                out_pts.push((xv * x_scale, sgn * fv * f_scale));
            }
            if out_pts.is_empty() {
                fail("no rows of the curve file pass curve_filter", None);
            }
            curve_note.insert("source".into(), json!("file"));
            curve_note.insert("rows".into(), json!(out_pts.len()));
            out_pts
        } else {
            let arr = req.inputs.get("curve_points").and_then(Value::as_array)
                .unwrap_or_else(|| fail("curve_points must be a list of [deflection, force] pairs", None));
            let mut out_pts = Vec::with_capacity(arr.len());
            for item in arr {
                let pair = item.as_array().filter(|a| a.len() >= 2)
                    .unwrap_or_else(|| fail("curve_points must be a list of [deflection, force] pairs", None));
                let xv = pair[0].as_f64().unwrap_or_else(|| fail("curve_points must be a list of [deflection, force] pairs", None));
                let fv = pair[1].as_f64().unwrap_or_else(|| fail("curve_points must be a list of [deflection, force] pairs", None));
                out_pts.push((xv * x_scale, sgn * fv * f_scale));
            }
            curve_note.insert("source".into(), json!("inline"));
            curve_note.insert("rows".into(), json!(out_pts.len()));
            out_pts
        };
        let cs = CurveSpring::new(pts, extend, span_frac);
        curve_note.insert("x_scale_m".into(), finite_json(x_scale));
        curve_note.insert("force_scale_N".into(), finite_json(f_scale));
        curve_note.insert("force_sign".into(), json!(sign));
        curve_note.insert("extend".into(), json!(extend));
        curve_note.insert("data_from_m".into(), finite_json(cs.lo));
        curve_note.insert("data_to_m".into(), finite_json(cs.hi));
        Spring::Curve(cs)
    } else if req.inputs.contains_key("stiffness_N_per_m") {
        let k = fnum(&req.inputs, "stiffness_N_per_m", None, None, false).unwrap();
        let k3 = fnum(&req.inputs, "cubic_N_per_m3", Some(0.0), None, false).unwrap();
        Spring::Poly { k, k3 }
    } else {
        fail(
            "give the spring: stiffness_N_per_m (with cubic_N_per_m3 for a Duffing spring), a curve file (curve), or curve_points",
            Some("e.g. stiffness_N_per_m=400, or curve=@r0001/curves.csv curve_EI_Nm2=7.893e-5 curve_length_m=0.05"),
        )
    };

    let extra_k = fnum(&req.inputs, "extra_stiffness_N_per_m", Some(0.0), None, false).unwrap();
    let find_rests = |sc: f64| -> (Vec<f64>, Vec<f64>) {
        let rr = if g_along == 0.0 {
            spring.roots()
        } else {
            let (lo, hi) = if is_curve { spring.bounds() } else { (-1.0, 1.0) };
            let n = 4000usize;
            let mut roots = Vec::new();
            let mut prev_x = lo;
            let mut prev_h = sc * spring.force(lo) - m * g_along;
            for i in 1..=n {
                let x = lo + (hi - lo) * (i as f64) / (n as f64);
                let h = sc * spring.force(x) - m * g_along;
                if prev_h == 0.0 {
                    roots.push(prev_x);
                } else if prev_h * h < 0.0 {
                    roots.push(brentq(|t| sc * spring.force(t) - m * g_along, prev_x, x, 1e-15));
                }
                prev_x = x;
                prev_h = h;
            }
            if prev_h == 0.0 {
                roots.push(hi);
            }
            roots
        };
        let stable: Vec<f64> = rr.iter().copied().filter(|&t| spring.slope(t) > 0.0).collect();
        let unstable: Vec<f64> = rr.iter().copied().filter(|&t| spring.slope(t) < 0.0).collect();
        (stable, unstable)
    };

    let pick_rest = |stable: &[f64]| -> f64 {
        if stable.is_empty() {
            fail(
                "the spring has no stable resting point in the given range",
                Some("check force_sign (push = the force needed to hold the mass there) and the curve"),
            );
        }
        if req.inputs.contains_key("rest_near_m") {
            let t = fnum(&req.inputs, "rest_near_m", None, None, false).unwrap();
            return *stable.iter().min_by(|&&a, &&b| (a - t).abs().total_cmp(&(b - t).abs())).unwrap();
        }
        match req.inputs.get("rest_state") {
            None | Some(Value::Null) => stable[0],
            Some(Value::String(s)) if s == "lower" => stable[0],
            Some(Value::String(s)) if s == "upper" => *stable.last().unwrap(),
            Some(Value::String(s)) => {
                let idx: usize = s.parse().unwrap_or_else(|_| fail(&format!("rest_state must be \"lower\", \"upper\" or an index below {}", stable.len()), None));
                *stable.get(idx).unwrap_or_else(|| fail(&format!("rest_state must be \"lower\", \"upper\" or an index below {}", stable.len()), None))
            }
            Some(Value::Number(n)) => {
                let idx = n.as_u64().unwrap_or(usize::MAX as u64) as usize;
                *stable.get(idx).unwrap_or_else(|| fail(&format!("rest_state must be \"lower\", \"upper\" or an index below {}", stable.len()), None))
            }
            _ => fail("invalid rest_state", None),
        }
    };

    let mut scale = 1.0;
    let (mut stable, mut unstable) = find_rests(1.0);
    let mut x_r = pick_rest(&stable);
    if let Some(tune) = fnum(&req.inputs, "tune_to_Hz", None, None, true) {
        for _ in 0..8 {
            let k_c = spring.slope(x_r);
            if k_c <= 0.0 {
                fail("cannot tune: the curve has no positive stiffness at rest", None);
            }
            scale = (m * (2.0 * PI * tune).powi(2) - extra_k) / k_c;
            if scale <= 0.0 {
                fail("cannot tune to that frequency: the extra stiffness alone is stiffer", Some("lower extra_stiffness_N_per_m or raise tune_to_Hz"));
            }
            let (s, u) = find_rests(scale);
            stable = s;
            unstable = u;
            x_r = pick_rest(&stable);
        }
        if (scale - 1.0).abs() > 0.1 {
            warnings.push(format!(
                "the curve's force was scaled by {scale:.4} to tune it to {tune} Hz: more than 10 %, a re-run of the spring itself would be truer"
            ));
        }
    }

    let u_r = scale * spring.energy(x_r) - m * g_along * x_r;
    let k0 = scale * spring.slope(x_r) + extra_k;
    if k0 <= 0.0 {
        fail("the spring has no positive stiffness at its resting point", None);
    }
    let w0 = (k0 / m).sqrt();
    let f0 = w0 / (2.0 * PI);
    unstable.sort_by(f64::total_cmp);
    let barriers = unstable;

    // Damping, transducers, stops
    let (c_m, zeta_m) = if let Some(cm) = fnum(&req.inputs, "damping_Ns_per_m", None, Some(0.0), false) {
        (cm, cm / (2.0 * m * w0))
    } else {
        let zm = fnum(&req.inputs, "zeta_mech", Some(0.0), Some(0.0), false).unwrap();
        (2.0 * zm * m * w0, zm)
    };
    let ze = match req.inputs.get("zeta_elec") {
        None | Some(Value::Null) => 0.0,
        Some(Value::String(s)) if s == "matched" => zeta_m,
        Some(v) => v.as_f64().unwrap_or_else(|| fail("zeta_elec must be a number or \"matched\"", None)),
    };
    if ze < 0.0 {
        fail("zeta_elec must be at least 0", None);
    }
    let c_e = 2.0 * ze * m * w0;

    let piezo = req.inputs.contains_key("theta_N_per_V")
        || req.inputs.contains_key("coupling_k2")
        || req.inputs.contains_key("capacitance_F");
    let (mut theta, mut cp) = (0.0, 0.0);
    if piezo {
        cp = fnum(&req.inputs, "capacitance_F", None, None, true)
            .unwrap_or_else(|| fail("give capacitance_F, the patch's clamped capacitance, with the piezo constants", None));
        if req.inputs.contains_key("theta_N_per_V") && req.inputs.contains_key("coupling_k2") {
            fail("give theta_N_per_V or coupling_k2, not both", None);
        }
        if req.inputs.contains_key("theta_N_per_V") {
            theta = fnum(&req.inputs, "theta_N_per_V", None, None, true).unwrap();
        } else if req.inputs.contains_key("coupling_k2") {
            let k2_in = fnum(&req.inputs, "coupling_k2", None, None, true).unwrap();
            theta = (k2_in * k0 * cp).sqrt();
        } else {
            fail("give theta_N_per_V (force factor) or coupling_k2 with capacitance_F", None);
        }
    }
    let k2 = if piezo { theta * theta / (k0 * cp) } else { 0.0 };

    let mut stop_lo = None;
    let mut stop_up = None;
    if req.inputs.contains_key("stop_lower_m") {
        let pos = fnum(&req.inputs, "stop_lower_m", None, None, false).unwrap();
        if pos >= 0.0 {
            fail("stop_lower_m is measured from the resting state: the lower stop below 0, the upper above", Some("e.g. stop_lower_m=-0.00075 stop_upper_m=0.00075"));
        }
        stop_lo = Some(pos);
    }
    if req.inputs.contains_key("stop_upper_m") {
        let pos = fnum(&req.inputs, "stop_upper_m", None, None, false).unwrap();
        if pos <= 0.0 {
            fail("stop_upper_m is measured from the resting state: the lower stop below 0, the upper above", Some("e.g. stop_lower_m=-0.00075 stop_upper_m=0.00075"));
        }
        stop_up = Some(pos);
    }
    let has_stops = stop_lo.is_some() || stop_up.is_some();
    let k_s = fnum(&req.inputs, "stop_stiffness_N_per_m", Some(2.0e4), None, true).unwrap();
    let e_s = fnum(&req.inputs, "stop_restitution", Some(0.5), None, false).unwrap();
    let (z_s, c_s, t_contact) = if has_stops {
        if !(e_s > 0.0 && e_s <= 1.0) {
            fail("stop_restitution must be above 0 and at most 1", None);
        }
        let zs = if e_s >= 1.0 {
            0.0
        } else {
            let e_min = restitution(0.999).0;
            if e_s <= e_min {
                fail(&format!("stop_restitution below {e_min:.3} cannot be reached by this contact model"), Some("use a restitution of 0.05 or more"));
            }
            brentq(|z| restitution(z).0 - e_s, 0.0, 0.999, 1e-15)
        };
        let cs = 2.0 * zs * (k_s * m).sqrt();
        let ws = (k_s / m).sqrt();
        let tc = restitution(zs).1 / (ws * (1.0 - zs * zs).sqrt());
        (zs, cs, tc)
    } else {
        (0.0, 0.0, 0.0)
    };

    let exc = req.str("excitation").unwrap_or("sine");
    if !matches!(exc, "sine" | "sweep" | "amplitude_sweep" | "shock" | "free") {
        fail("excitation must be sine, sweep, amplitude_sweep, shock or free", None);
    }
    let rtol = fnum(&req.inputs, "rtol", Some(1e-9), None, true).unwrap();
    if !(1e-13..=1e-4).contains(&rtol) {
        fail("rtol must be between 1e-13 and 1e-4", None);
    }
    // One integrator: Dormand-Prince 5(4). The names an earlier version took (DOP853, Radau,
    // LSODA) are refused rather than accepted and quietly run as RK45.
    let method = req.str("method").unwrap_or("RK45");
    if method != "RK45" {
        fail("method must be RK45 (Dormand-Prince 5(4)); DOP853, Radau and LSODA are not implemented", Some("leave method out"));
    }
    let settle_tol = fnum(&req.inputs, "settle_tol", Some(1e-7), None, true).unwrap();
    let max_settle = fnum(&req.inputs, "max_settle_cycles", Some(3000.0), None, true).unwrap() as usize;
    let measure_cycles = fnum(&req.inputs, "measure_cycles", Some(50.0), None, true).unwrap() as usize;
    let start = req.str("start").unwrap_or("rest");
    if start != "rest" && start != "linear" {
        fail("start must be \"rest\" or \"linear\" (the small-signal steady state)", None);
    }

    let amp_from = |f: f64| -> Option<f64> {
        if let Some(a) = req.f64("accel_rms_mps2") {
            return Some(SQRT_2 * a);
        }
        if let Some(v) = req.f64("velocity_rms_mmps") {
            return Some(SQRT_2 * v / 1000.0 * 2.0 * PI * f);
        }
        None
    };

    let f_drive = fnum(&req.inputs, "frequency_Hz", None, None, true).or_else(|| {
        if exc == "sine" || exc == "amplitude_sweep" { Some(f0) } else { None }
    });
    let a_drive = f_drive.and_then(amp_from);
    if exc == "sine" && a_drive.is_none() {
        fail("give the vibration: accel_rms_mps2 or velocity_rms_mmps (with frequency_Hz, default the natural frequency)", None);
    }
    if req.inputs.contains_key("accel_rms_mps2") && req.inputs.contains_key("velocity_rms_mmps") {
        fail("give accel_rms_mps2 or velocity_rms_mmps, not both", None);
    }

    // Build temporary model to compute state scales
    let mut mdl = Model {
        m,
        g_along,
        spring,
        extra_k,
        scale,
        x_r,
        u_r,
        k0,
        c_m,
        c_e,
        piezo,
        theta,
        cp,
        stop_lo,
        stop_up,
        k_s,
        c_s,
        barriers,
        rtol,
        atol: [1e-12; 8],
    };

    let mut u_sc = match exc {
        "sine" | "amplitude_sweep" | "sweep" => {
            let fr = f_drive.or_else(|| fnum(&req.inputs, "f_start_Hz", Some(f0), None, true)).unwrap_or(f0);
            let a_ref = a_drive.or_else(|| amp_from(fr)).unwrap_or(1.0);
            let r_ref = if piezo { Some(1.0 / (2.0 * PI * fr * cp)) } else { None };
            let (z, _, _, _) = linear_response(&mdl, fr, a_ref, r_ref);
            z.0.hypot(z.1)
        }
        "shock" => fnum(&req.inputs, "shock_peak_mps2", Some(1.0), None, false).unwrap().abs() / (w0 * w0),
        _ => {
            let u0 = fnum(&req.inputs, "u0_m", Some(0.0), None, false).unwrap().abs();
            let v0 = fnum(&req.inputs, "v0_mps", Some(0.0), None, false).unwrap().abs() / w0;
            u0.max(v0)
        }
    };
    u_sc = u_sc.max(1e-9);
    if has_stops {
        let mut smax = 0.0f64;
        if let Some(s) = stop_lo { smax = smax.max(s.abs()); }
        if let Some(s) = stop_up { smax = smax.max(s.abs()); }
        u_sc = u_sc.min(smax);
    }
    let v_sc = if piezo { theta * u_sc / cp } else { 1.0 };
    let e_sc = 0.5 * k0 * u_sc * u_sc;
    mdl.atol = [u_sc * rtol, u_sc * w0 * rtol, v_sc * rtol, e_sc * rtol, e_sc * rtol, e_sc * rtol, e_sc * rtol, e_sc * rtol];

    // Barrier wells metadata
    let mut wells = Map::new();
    for (side, filter_up) in [("inward_up", true), ("inward_down", false)] {
        let cand: Option<f64> = mdl
            .barriers
            .iter()
            .copied()
            .filter(|&b| if filter_up { b > x_r } else { b < x_r })
            .min_by(|&a, &b| (a - x_r).abs().total_cmp(&(b - x_r).abs()));
        if let Some(b) = cand {
            let mut best_f = 0.0f64;
            let mut best_x = x_r;
            for i in 0..=2000 {
                let x = x_r + (b - x_r) * (i as f64) / 2000.0;
                let fv = mdl.f_spring(x).abs();
                if fv > best_f {
                    best_f = fv;
                    best_x = x;
                }
            }
            wells.insert(
                side.into(),
                json!({
                    "barrier_at_mm": (b - x_r) * 1e3,
                    "barrier_energy_mJ": mdl.u_spring(b) * 1e3,
                    "peak_force_N": best_f,
                    "peak_force_at_mm": (best_x - x_r) * 1e3
                }),
            );
        }
    }

    let load_is_best = match req.inputs.get("load_ohm") {
        None | Some(Value::Null) => true,
        Some(Value::String(s)) if s == "best" => true,
        _ => false,
    };
    let need_r = || -> Option<f64> {
        if !piezo { return None; }
        if load_is_best {
            fail(&format!("{exc} needs a fixed load: give load_ohm as a number"), Some("find the best load first with a sine run (load_ohm=best)"));
        }
        fnum(&req.inputs, "load_ohm", None, None, true)
    };

    let mut values = Map::new();
    let mut samples_out: Option<(Vec<f64>, Vec<State>, Option<(f64, f64, f64)>)> = None; // (ts, ys, Option<(w, t_start, A)>)
    let mut load_table_vec: Vec<(f64, f64, Option<f64>, f64, usize, bool)> = Vec::new();
    let mut sweep_rows_out: Vec<Map<String, Value>> = Vec::new();
    let mut r_load: Option<f64> = None;
    let mut main_lo_imp = None;
    let mut main_lo_pk = None;
    let mut main_up_imp = None;
    let mut main_up_pk = None;

    let (sim, y_init, y_final) = match exc {
        "sine" => {
            let f = f_drive.unwrap();
            let a = a_drive.unwrap();
            let lin_r = if piezo { Some(linear_best_load(&mdl, f)) } else { None };
            if piezo {
                let r_c = 1.0 / (2.0 * PI * f * cp);
                let run_r = |r_val: f64| -> SteadyResult {
                    let mut s = Sim::new(Some(r_val));
                    let y0 = y_start(&mdl, start, Some(f), a, Some(r_val));
                    let (_, res) = steady(&mdl, &mut s, y0, f, a, settle_tol, max_settle, measure_cycles);
                    res
                };
                if load_is_best {
                    let n_pts = fnum(&req.inputs, "load_points", Some(13.0), None, true).unwrap() as usize;
                    let grid: Vec<f64> = if n_pts > 1 {
                        let l0 = r_c.log10() - 1.5;
                        let l1 = r_c.log10() + 1.5;
                        (0..n_pts).map(|i| 10f64.powf(l0 + (l1 - l0) * (i as f64) / ((n_pts - 1) as f64))).collect()
                    } else {
                        vec![r_c]
                    };
                    let mut ltab = Map::new();
                    let mut best_j = 0usize;
                    let mut best_p = f64::NEG_INFINITY;
                    for (idx, &rv) in grid.iter().enumerate() {
                        let r_ = run_r(rv);
                        if r_.stats.power_load_uw > best_p {
                            best_p = r_.stats.power_load_uw;
                            best_j = idx;
                        }
                        load_table_vec.push((rv, r_.stats.power_load_uw, r_.stats.voltage_rms_v, r_.stats.swing_mm, r_.snaps_measured, r_.settled));
                        ltab.insert(
                            format!("R{:02}", idx + 1),
                            json!({
                                "name": format!("{rv:.4} ohm"),
                                "load_ohm": rv,
                                "power_uW": r_.stats.power_load_uw,
                                "voltage_rms_V": r_.stats.voltage_rms_v,
                                "swing_mm": r_.stats.swing_mm,
                                "snaps": r_.snaps_measured,
                                "settled": r_.settled
                            }),
                        );
                    }
                    let lo = grid[best_j.saturating_sub(1)].log10();
                    let hi = grid[(best_j + 1).min(grid.len() - 1)].log10();
                    let xatol = fnum(&req.inputs, "load_xatol", Some(1e-5), None, true).unwrap();
                    let r_opt = if hi > lo {
                        let lr = minimize_scalar_bounded(|lr| -run_r(10f64.powf(lr)).stats.power_load_uw, lo, hi, xatol);
                        10f64.powf(lr)
                    } else {
                        grid[best_j]
                    };
                    r_load = Some(r_opt);
                    values.insert("load_table".into(), Value::Object(ltab));
                } else {
                    r_load = fnum(&req.inputs, "load_ohm", None, None, true);
                }
            }
            let mut s = Sim::new(r_load);
            let y0 = y_start(&mdl, start, Some(f), a, r_load);
            let (yf, res) = steady(&mdl, &mut s, y0, f, a, settle_tol, max_settle, measure_cycles);

            let (z, _, p_lin_load, p_lin_ideal) = linear_response(&mdl, f, a, r_load);
            let mut lin_est = Map::new();
            lin_est.insert("swing_mm".into(), finite_json(z.0.hypot(z.1) * 1e3));
            lin_est.insert("power_load_uW".into(), finite_json(p_lin_load * 1e6));
            lin_est.insert("power_ideal_uW".into(), finite_json(p_lin_ideal * 1e6));
            lin_est.insert("power_uW".into(), finite_json((p_lin_load + p_lin_ideal) * 1e6));
            let d_re = k0 - m * (2.0 * PI * f).powi(2);
            lin_est.insert("phase_lag_deg".into(), finite_json(((c_m + c_e) * 2.0 * PI * f).atan2(d_re).to_degrees()));
            if let Some(lr) = lin_r {
                lin_est.insert("best_load_ohm".into(), finite_json(lr));
                let (_, _, p_opt, _) = linear_response(&mdl, f, a, Some(lr));
                lin_est.insert("best_power_uW".into(), finite_json(p_opt * 1e6));
            }
            let lin_pw = (p_lin_load + p_lin_ideal) * 1e6;
            let lin_sw = z.0.hypot(z.1) * 1e3;
            values.insert("linear_estimate".into(), Value::Object(lin_est));

            let st = &res.stats;
            values.insert("swing_mm".into(), finite_json(st.swing_mm));
            values.insert("swing_max_mm".into(), finite_json(st.swing_max_mm));
            values.insert("swing_min_mm".into(), finite_json(st.swing_min_mm));
            values.insert("mean_offset_mm".into(), finite_json(st.mean_offset_mm));
            values.insert("swing_rms_mm".into(), finite_json(st.swing_rms_mm));
            values.insert("velocity_peak_mps".into(), finite_json(st.velocity_peak_mps));
            if let Some(fm) = st.fundamental_mm { values.insert("fundamental_mm".into(), finite_json(fm)); }
            if let Some(ph) = st.phase_lag_deg { values.insert("phase_lag_deg".into(), finite_json(ph)); }
            values.insert("power_load_uW".into(), finite_json(st.power_load_uw));
            values.insert("power_ideal_uW".into(), finite_json(st.power_ideal_uw));
            values.insert("power_uW".into(), finite_json(st.power_uw));
            values.insert("power_input_uW".into(), finite_json(st.power_input_uw));
            values.insert("power_mech_loss_uW".into(), finite_json(st.power_mech_loss_uw));
            values.insert("power_stop_loss_uW".into(), finite_json(st.power_stop_loss_uw));
            if let Some(vr) = st.voltage_rms_v { values.insert("voltage_rms_V".into(), finite_json(vr)); }
            if let Some(vp) = st.voltage_peak_v { values.insert("voltage_peak_V".into(), finite_json(vp)); }
            values.insert("settled".into(), json!(res.settled));
            values.insert("settle_cycles".into(), json!(res.settle_cycles));
            values.insert("snaps_measured".into(), json!(res.snaps_measured));
            values.insert("snaps_step".into(), json!(res.snaps_step));
            if let Some(we) = res.well_at_end { values.insert("well_at_end".into(), json!(we)); }
            values.insert("time_outside_data_fraction".into(), finite_json(res.out_frac));
            values.insert("frequency_Hz".into(), finite_json(f));
            values.insert("base_accel_peak_mps2".into(), finite_json(a));
            values.insert("base_velocity_rms_mmps".into(), finite_json(a / (2.0 * PI * f) / SQRT_2 * 1e3));
            values.insert("power_vs_linear".into(), if lin_pw > 0.0 { finite_json(st.power_uw / lin_pw) } else { Value::Null });
            values.insert("swing_vs_linear".into(), finite_json(st.swing_mm / lin_sw));

            if piezo {
                values.insert("load_ohm".into(), finite_json(r_load.unwrap()));
                if !load_table_vec.is_empty() {
                    values.insert("best_load_ohm".into(), finite_json(r_load.unwrap()));
                    values.insert("best_power_uW".into(), finite_json(st.power_load_uw));
                    let mut csv_buf = String::from("load_ohm,power_uW,voltage_rms_V,swing_mm,snaps,settled\n");
                    for &(rv, pw, vr, sw, sn, stl) in &load_table_vec {
                        let _ = writeln!(csv_buf, "{rv:.6e},{pw:.9e},{:.6e},{sw:.6e},{sn},{stl}", vr.unwrap_or(0.0));
                    }
                    std::fs::write(out("load.csv"), csv_buf).unwrap_or_else(|e| fail(&format!("cannot write load.csv: {e}"), None));
                }
            }
            if !res.settled {
                warnings.push(format!(
                    "no steady state within {max_settle} cycles (the motion may be chaotic, or snapping): readings are averages over the last {measure_cycles} cycles"
                ));
            }
            main_lo_imp = Some(res.lo_imp_per_cyc);
            main_lo_pk = Some(res.lo_pk_force);
            main_up_imp = Some(res.up_imp_per_cyc);
            main_up_pk = Some(res.up_pk_force);
            let (ts, ys, w_, t0_, a_) = res.samples;
            samples_out = Some((ts, ys, Some((w_, t0_, a_))));
            (s, y0, yf)
        }

        "sweep" | "amplitude_sweep" => {
            r_load = need_r();
            let mut s = Sim::new(r_load);
            let mut amp_kind = "";
            let plan: Vec<(String, f64, f64, Option<f64>)> = if exc == "sweep" {
                let fa = fnum(&req.inputs, "f_start_Hz", None, None, true).unwrap_or_else(|| fail("a sweep needs f_start_Hz and f_stop_Hz", None));
                let fb = fnum(&req.inputs, "f_stop_Hz", None, None, true).unwrap_or_else(|| fail("a sweep needs f_start_Hz and f_stop_Hz", None));
                let nst = fnum(&req.inputs, "sweep_steps", Some(41.0), None, true).unwrap() as usize;
                let mut fs_: Vec<f64> = if nst > 1 {
                    (0..nst).map(|i| fa + (fb - fa) * (i as f64) / ((nst - 1) as f64)).collect()
                } else {
                    vec![fa]
                };
                fs_.sort_by(f64::total_cmp);
                let dir = req.str("sweep_direction").unwrap_or("both");
                if !matches!(dir, "up" | "down" | "both") {
                    fail("sweep_direction must be up, down or both", None);
                }
                let mut pl = Vec::new();
                if dir == "up" || dir == "both" {
                    for &f_ in &fs_ {
                        let a_ = amp_from(f_).unwrap_or_else(|| fail("give the vibration: accel_rms_mps2 or velocity_rms_mmps (held at each frequency)", None));
                        pl.push(("up".to_string(), f_, a_, None));
                    }
                }
                if dir == "down" || dir == "both" {
                    for &f_ in fs_.iter().rev() {
                        let a_ = amp_from(f_).unwrap_or_else(|| fail("give the vibration: accel_rms_mps2 or velocity_rms_mmps (held at each frequency)", None));
                        pl.push(("down".to_string(), f_, a_, None));
                    }
                }
                pl
            } else {
                let levels = if let Some(arr) = req.inputs.get("levels_velocity_rms_mmps").and_then(Value::as_array) {
                    amp_kind = "velocity_rms_mmps";
                    arr
                } else if let Some(arr) = req.inputs.get("levels_accel_rms_mps2").and_then(Value::as_array) {
                    amp_kind = "accel_rms_mps2";
                    arr
                } else {
                    fail("an amplitude sweep needs levels_velocity_rms_mmps or levels_accel_rms_mps2 (a list, in order)", None)
                };
                if levels.is_empty() {
                    fail("an amplitude sweep needs levels_velocity_rms_mmps or levels_accel_rms_mps2 (a list, in order)", None);
                }
                let f = f_drive.unwrap();
                levels
                    .iter()
                    .map(|lv| {
                        let v = lv.as_f64().unwrap_or_else(|| fail("levels must hold numbers", None));
                        let a_ = SQRT_2 * v * if amp_kind == "velocity_rms_mmps" { 1e-3 * 2.0 * PI * f } else { 1.0 };
                        (format!("{v}"), f, a_, Some(v))
                    })
                    .collect()
            };

            let y0 = y_start(&mdl, start, Some(plan[0].1), plan[0].2, r_load);
            let mut y = y0;
            let mut sw_map = Map::new();
            for (i, (tag, f_, a_, lv_opt)) in plan.iter().enumerate() {
                let (yn, res) = steady(&mdl, &mut s, y, *f_, *a_, settle_tol, max_settle, measure_cycles);
                y = yn;
                let mut row = Map::new();
                let nm = if exc == "amplitude_sweep" {
                    format!("{:02} {tag} {}", i + 1, amp_kind.split('_').next().unwrap_or(""))
                } else {
                    format!("{:02} {tag} {f_:.4} Hz", i + 1)
                };
                row.insert("name".into(), json!(nm));
                row.insert("direction".into(), if exc == "sweep" { json!(tag) } else { Value::Null });
                row.insert("frequency_Hz".into(), finite_json(*f_));
                row.insert("base_accel_peak_mps2".into(), finite_json(*a_));
                row.insert("base_velocity_rms_mmps".into(), finite_json(*a_ / (2.0 * PI * *f_) / SQRT_2 * 1e3));
                row.insert("swing_mm".into(), finite_json(res.stats.swing_mm));
                row.insert("swing_max_mm".into(), finite_json(res.stats.swing_max_mm));
                row.insert("swing_min_mm".into(), finite_json(res.stats.swing_min_mm));
                row.insert("power_uW".into(), finite_json(res.stats.power_uw));
                row.insert("snaps".into(), json!(res.snaps_step));
                row.insert("snaps_measured".into(), json!(res.snaps_measured));
                row.insert("well_at_end".into(), res.well_at_end.map(|w| json!(w)).unwrap_or(Value::Null));
                row.insert("settled".into(), json!(res.settled));
                row.insert("time_outside_data_fraction".into(), finite_json(res.out_frac));
                if let Some(lv) = lv_opt {
                    row.insert("level".into(), finite_json(*lv));
                }
                if stop_lo.is_some() {
                    row.insert("stop_lower_peak_force_N".into(), finite_json(res.lo_pk_force));
                    row.insert("stop_lower_impacts_per_cycle".into(), finite_json(res.lo_imp_per_cyc));
                }
                if stop_up.is_some() {
                    row.insert("stop_upper_peak_force_N".into(), finite_json(res.up_pk_force));
                    row.insert("stop_upper_impacts_per_cycle".into(), finite_json(res.up_imp_per_cyc));
                }
                sw_map.insert(format!("s{:02}", i + 1), Value::Object(row.clone()));
                sweep_rows_out.push(row);
            }

            // Write out/sweep.csv
            let cols: Vec<String> = sweep_rows_out[0].keys().filter(|k| k.as_str() != "name").cloned().collect();
            let mut csv_buf = format!("step,{}\n", cols.join(","));
            for r in &sweep_rows_out {
                let mut parts = vec![r["name"].as_str().unwrap_or("").to_string()];
                for c in &cols {
                    match &r[c] {
                        Value::Number(n) => parts.push(format!("{:.9e}", n.as_f64().unwrap())),
                        Value::String(st) => parts.push(st.clone()),
                        Value::Bool(b) => parts.push(b.to_string()),
                        _ => parts.push(String::new()),
                    }
                }
                let _ = writeln!(csv_buf, "{}", parts.join(","));
            }
            std::fs::write(out("sweep.csv"), csv_buf).unwrap_or_else(|e| fail(&format!("cannot write sweep.csv: {e}"), None));

            values.insert("sweep".into(), Value::Object(sw_map));
            let best_p = sweep_rows_out.iter().max_by(|a, b| a["power_uW"].as_f64().unwrap().total_cmp(&b["power_uW"].as_f64().unwrap())).unwrap();
            let best_s = sweep_rows_out.iter().max_by(|a, b| a["swing_mm"].as_f64().unwrap().total_cmp(&b["swing_mm"].as_f64().unwrap())).unwrap();
            let unsettled = sweep_rows_out.iter().filter(|r| !r["settled"].as_bool().unwrap_or(false)).count();
            let max_out = sweep_rows_out.iter().map(|r| r["time_outside_data_fraction"].as_f64().unwrap_or(0.0)).fold(0.0f64, f64::max);
            values.insert("peak_power_uW".into(), best_p["power_uW"].clone());
            values.insert("peak_power_frequency_Hz".into(), best_p["frequency_Hz"].clone());
            values.insert("peak_swing_mm".into(), best_s["swing_mm"].clone());
            values.insert("peak_swing_frequency_Hz".into(), best_s["frequency_Hz"].clone());
            values.insert("swing_mm".into(), best_s["swing_mm"].clone());
            values.insert("power_uW".into(), best_p["power_uW"].clone());
            values.insert("unsettled_steps".into(), json!(unsettled));
            values.insert("time_outside_data_fraction".into(), finite_json(max_out));
            if exc == "sweep" {
                let ups: Vec<&Map<String, Value>> = sweep_rows_out.iter().filter(|r| r["direction"].as_str() == Some("up")).collect();
                let dns: Vec<&Map<String, Value>> = sweep_rows_out.iter().filter(|r| r["direction"].as_str() == Some("down")).collect();
                if !ups.is_empty() && !dns.is_empty() {
                    let mut gap = 0.0f64;
                    for (a, b) in ups.iter().zip(dns.iter().rev()) {
                        let sa = a["swing_mm"].as_f64().unwrap();
                        let sb = b["swing_mm"].as_f64().unwrap();
                        gap = gap.max((sa - sb).abs() / sa.max(sb).max(1e-30));
                    }
                    values.insert("up_down_max_difference".into(), finite_json(gap));
                    values.insert("hysteresis".into(), json!(gap > 0.05));
                }
            } else {
                let first_snap = sweep_rows_out.iter().find(|r| r["snaps"].as_u64().unwrap_or(0) > 0);
                values.insert("snap_level".into(), first_snap.map(|r| r["level"].clone()).unwrap_or(Value::Null));
                let first_snap_lv = first_snap.and_then(|r| r["level"].as_f64());
                let last_quiet = sweep_rows_out
                    .iter()
                    .filter(|r| {
                        r["snaps"].as_u64().unwrap_or(0) == 0
                            && first_snap_lv.is_none_or(|sl| r["level"].as_f64().unwrap() < sl)
                    })
                    .last();
                values.insert("last_level_in_well".into(), last_quiet.map(|r| r["level"].clone()).unwrap_or(Value::Null));
                values.insert("levels_unit".into(), json!(if amp_kind == "velocity_rms_mmps" { "mm/s RMS" } else { "m/s^2 RMS" }));
                values.insert("frequency_Hz".into(), finite_json(f_drive.unwrap()));
            }
            if unsettled > 0 {
                warnings.push(format!(
                    "{unsettled} of {} steps did not settle within {max_settle} cycles: their readings are averages over the last {measure_cycles} cycles",
                    sweep_rows_out.len()
                ));
            }
            (s, y0, y)
        }

        _ => {
            // shock or free
            r_load = need_r();
            let mut s = Sim::new(r_load);
            let mut y = [0.0; 8];
            if exc == "free" {
                y[0] = fnum(&req.inputs, "u0_m", Some(0.0), None, false).unwrap();
                y[1] = fnum(&req.inputs, "v0_mps", Some(0.0), None, false).unwrap();
            }
            let y0 = y;
            let rec = fnum(&req.inputs, "record_s", Some(1.0), None, true).unwrap();
            let fs_rate = ((SAMPLES_PER_CYCLE as f64) * f0).max(20000.0);
            let max_step = (1.0 / f0) / if has_stops { 200.0 } else { 16.0 };
            let mut tt = vec![0.0];
            let mut yy = vec![y];
            if exc == "shock" {
                let p_pk = fnum(&req.inputs, "shock_peak_mps2", None, None, false)
                    .unwrap_or_else(|| fail("a shock needs shock_peak_mps2 (peak base acceleration, signed) and shock_duration_s (half-sine)", None));
                let tau = fnum(&req.inputs, "shock_duration_s", None, None, true)
                    .unwrap_or_else(|| fail("a shock needs shock_peak_mps2 (peak base acceleration, signed) and shock_duration_s (half-sine)", None));
                let n_s = (tau * fs_rate) as usize;
                let ts_s: Vec<f64> = (1..=n_s).map(|k| (k as f64) / fs_rate).collect();
                let (yn, tt_s, yy_s) = s.run(&mdl, y, tau, &|t| p_pk * (PI * t / tau).sin(), &ts_s, max_step.min(tau / 50.0));
                y = yn;
                tt.extend(tt_s);
                yy.extend(yy_s);
                values.insert("shock_peak_mps2".into(), finite_json(p_pk));
                values.insert("shock_duration_s".into(), finite_json(tau));
            }
            let t_now = s.t;
            let n_r = (rec * fs_rate) as usize;
            let ts_r: Vec<f64> = (1..=n_r).map(|k| t_now + (k as f64) / fs_rate).collect();
            let (yn, tt_r, yy_r) = s.run(&mdl, y, t_now + rec, &|_| 0.0, &ts_r, max_step);
            y = yn;
            tt.extend(tt_r);
            yy.extend(yy_r);

            let out_frac = s.track(&mdl, &yy);
            values.insert("time_outside_data_fraction".into(), finite_json(out_frac));
            let st = window_stats(&mdl, &s, &tt, &yy, None, &y0, &y, *tt.last().unwrap() - tt[0]);
            values.insert("swing_max_mm".into(), finite_json(st.swing_max_mm));
            values.insert("swing_min_mm".into(), finite_json(st.swing_min_mm));
            values.insert("velocity_peak_mps".into(), finite_json(st.velocity_peak_mps));
            values.insert("energy_lost_mJ".into(), finite_json(((y[4] - y0[4]) + (y[5] - y0[5]) + (y[6] - y0[6]) + (y[7] - y0[7])) * 1e3));

            if exc == "free" {
                let mut tp = Vec::new();
                let mut up_ = Vec::new();
                for i in 1..(yy.len() - 1) {
                    let (a_, b_, c_) = (yy[i - 1][0], yy[i][0], yy[i + 1][0]);
                    if b_ > a_ && b_ >= c_ && b_ > 0.0 {
                        let den = a_ - 2.0 * b_ + c_;
                        let dt = tt[i + 1] - tt[i];
                        let off = if den < 0.0 { 0.5 * (a_ - c_) / den } else { 0.0 };
                        tp.push(tt[i] + off * dt);
                        up_.push(if den < 0.0 { b_ - (a_ - c_).powi(2) / (8.0 * den) } else { b_ });
                    }
                }
                if up_.len() >= 3 && up_.iter().all(|&v| v > 0.0) {
                    let m_dec = (up_.len() - 1).min(10);
                    let dec_mean: f64 = (0..m_dec).map(|i| (up_[i] / up_[i + 1]).ln()).sum::<f64>() / (m_dec as f64);
                    let dt_mean: f64 = (0..m_dec).map(|i| tp[i + 1] - tp[i]).sum::<f64>() / (m_dec as f64);
                    values.insert("log_decrement".into(), finite_json(dec_mean));
                    values.insert("damped_frequency_Hz".into(), finite_json(1.0 / dt_mean));
                    values.insert("peaks_used".into(), json!(m_dec + 1));
                }
            }
            samples_out = Some((tt, yy, None));
            (s, y0, y)
        }
    };

    // Common readings
    values.insert("snaps".into(), json!(sim.snaps));
    values.insert("stays_in_well".into(), json!(sim.snaps == 0));
    if !mdl.barriers.is_empty() {
        let wi = |x: f64| mdl.barriers.iter().filter(|&&b| b < x).count();
        values.insert("final_well".into(), json!(if wi(mdl.x_r + y_final[0]) == wi(mdl.x_r) { "rest" } else { "other" }));
        if matches!(exc, "shock" | "free" | "sine") {
            values.insert("snaps_per_s".into(), finite_json(if sim.t > 0.0 { (sim.snaps as f64) / sim.t } else { 0.0 }));
        }
    }
    let e_bal = sim.balance(&mdl, &y_init, &y_final);
    values.insert("energy_balance_error".into(), finite_json(e_bal));

    if has_stops {
        let mut stops_out = Map::new();
        for (side, pos_opt, cs, imp_c, pk_s) in [
            ("lower", stop_lo, &sim.c_lo, main_lo_imp, main_lo_pk),
            ("upper", stop_up, &sim.c_up, main_up_imp, main_up_pk),
        ] {
            if let Some(pos) = pos_opt {
                let mut sm = Map::new();
                sm.insert("name".into(), json!(format!("{side} stop")));
                sm.insert("at_mm".into(), finite_json(pos * 1e3));
                sm.insert("impacts".into(), json!(cs.impacts));
                sm.insert("peak_force_N".into(), finite_json(cs.peak_force_n));
                sm.insert("max_squeeze_mm".into(), finite_json(cs.max_pen_m * 1e3));
                sm.insert("max_impact_speed_mps".into(), finite_json(cs.max_speed_mps));
                if let (Some(ic), Some(ps)) = (imp_c, pk_s) {
                    sm.insert("impacts_per_cycle".into(), finite_json(ic));
                    sm.insert("peak_force_steady_N".into(), finite_json(ps));
                }
                if !cs.restitution.is_empty() {
                    sm.insert("restitution_measured".into(), finite_json(cs.restitution[0]));
                    sm.insert("contact_time_s".into(), finite_json(cs.contact_times[0]));
                }
                stops_out.insert(side.into(), Value::Object(sm));
            }
        }
        values.insert("stops".into(), Value::Object(stops_out));
        values.insert(
            "stop_model".into(),
            json!({
                "stiffness_N_per_m": k_s,
                "restitution": e_s,
                "damping_ratio": z_s,
                "damping_Ns_per_m": c_s,
                "contact_time_s": t_contact,
                "law": "push-only spring and dashpot, damping set from the restitution"
            }),
        );
    }

    values.insert("natural_frequency_Hz".into(), finite_json(f0));
    values.insert("stiffness_N_per_m".into(), finite_json(k0));
    values.insert("mass_kg".into(), finite_json(m));
    values.insert("zeta_mech".into(), finite_json(zeta_m));
    values.insert("zeta_elec".into(), finite_json(ze));
    values.insert("damping_Ns_per_m".into(), finite_json(c_m));
    values.insert("rest_m".into(), finite_json(x_r));
    if piezo {
        values.insert("coupling_k2".into(), finite_json(k2));
        values.insert("theta_N_per_V".into(), finite_json(theta));
        values.insert("capacitance_F".into(), finite_json(cp));
        values.insert("open_circuit_frequency_Hz".into(), finite_json(((k0 + theta * theta / cp) / m).sqrt() / (2.0 * PI)));
    }
    if let Spring::Curve(ref cs) = mdl.spring {
        let mut sp = Map::new();
        sp.insert("rest_m".into(), finite_json(x_r));
        sp.insert("scale".into(), finite_json(scale));
        sp.insert("extra_stiffness_N_per_m".into(), finite_json(extra_k));
        sp.insert("resting_states_m".into(), json!(stable));
        sp.insert("barriers_m".into(), json!(mdl.barriers));
        sp.insert("data_below_rest_mm".into(), finite_json((cs.lo - x_r) * 1e3));
        sp.insert("data_above_rest_mm".into(), finite_json((cs.hi - x_r) * 1e3));
        for (k, v) in curve_note {
            sp.insert(k, v);
        }
        sp.insert("extension_lower".into(), json!({"at_m": cs.ext_lo.xe, "slope_N_per_m": cs.ext_lo.be * scale, "curvature_N_per_m2": cs.ext_lo.ce * scale}));
        sp.insert("extension_upper".into(), json!({"at_m": cs.ext_hi.xe, "slope_N_per_m": cs.ext_hi.be * scale, "curvature_N_per_m2": cs.ext_hi.ce * scale}));
        for (k, v) in wells {
            sp.insert(k, v);
        }
        values.insert("spring".into(), Value::Object(sp));
        values.insert("max_outside_data_mm".into(), finite_json(if sim.max_outside > 0.0 { sim.max_outside * 1e3 } else { 0.0 }));
        if sim.max_outside > 0.0 {
            warnings.push(format!(
                "the mass went {:.3} mm beyond the curve's data ({extend} extension): there the spring is extrapolated, not computed",
                sim.max_outside * 1e3
            ));
        }
    } else if !mdl.barriers.is_empty() {
        values.insert("spring".into(), json!({"barriers_m": mdl.barriers, "resting_states_m": stable}));
        values.insert("max_outside_data_mm".into(), finite_json(0.0));
    } else {
        values.insert("max_outside_data_mm".into(), finite_json(0.0));
    }
    values.entry("time_outside_data_fraction").or_insert_with(|| finite_json(0.0));

    values.insert(
        "integrator".into(),
        json!({
            "method": method,
            "library": "pure-rust Dormand-Prince RK45",
            "rtol": rtol,
            "atol": "rtol x state scale",
            "state_scale_m": u_sc,
            "evaluations": sim.nfev,
            "segments": sim.segments,
            "events": "stop contact, separation, barrier crossing",
            "max_step_s": (1.0 / f_drive.unwrap_or(f0)) / if has_stops { 200.0 } else { 16.0 }
        }),
    );
    if e_bal > 1e-5 {
        warnings.push(format!("energy balance error {e_bal:.2e}: tighten rtol"));
    }
    if is_curve && !mdl.barriers.is_empty() && sim.snaps > 0 {
        warnings.push(format!("the mass snapped across {} times", sim.snaps));
    }
    values.insert("excitation".into(), json!(exc));
    values.insert("ok".into(), json!(warnings.is_empty()));
    values.insert("warnings".into(), json!(warnings));

    // Write out/history.csv
    let mut u_lo = 0.0f64;
    let mut u_hi = 0.0f64;
    if let Some(s) = stop_lo { u_lo = u_lo.min(s); }
    if let Some(s) = stop_up { u_hi = u_hi.max(s); }
    if let Some((ref ts, ref ys, acc_info)) = samples_out {
        for r in ys {
            u_lo = u_lo.min(r[0]);
            u_hi = u_hi.max(r[0]);
        }
        let keep_start = ys.len().saturating_sub(40000);
        let mut csv_buf = String::from("t_s,base_accel_mps2,u_mm,v_mps,voltage_V,spring_force_N\n");
        for (&t_, row) in ts[keep_start..].iter().zip(ys[keep_start..].iter()) {
            let a_ = acc_info.map(|(w_, t0_, a_)| a_ * (w_ * (t_ - t0_)).sin()).unwrap_or(0.0);
            let _ = writeln!(
                csv_buf,
                "{t_:.9e},{a_:.9e},{:.9e},{:.9e},{:.9e},{:.9e}",
                row[0] * 1e3,
                row[1],
                row[2],
                mdl.f_spring(mdl.x_r + row[0])
            );
        }
        std::fs::write(out("history.csv"), csv_buf).unwrap_or_else(|e| fail(&format!("cannot write history.csv: {e}"), None));
    }
    for r in &sweep_rows_out {
        u_lo = u_lo.min(r["swing_min_mm"].as_f64().unwrap_or(0.0) / 1e3);
        u_hi = u_hi.max(r["swing_max_mm"].as_f64().unwrap_or(0.0) / 1e3);
    }

    // Write out/spring.csv
    let pad = 0.25 * (u_hi - u_lo).max(1e-6);
    let ug: Vec<f64> = (0..401).map(|i| (u_lo - pad) + ((u_hi + pad) - (u_lo - pad)) * (i as f64) / 400.0).collect();
    let (s_lo_b, s_hi_b) = mdl.spring.bounds();
    let mut sp_csv = String::from("u_mm,force_N,energy_mJ,from\n");
    for &u_ in &ug {
        let x_ = mdl.x_r + u_;
        let src = if !is_curve || (x_ >= s_lo_b && x_ <= s_hi_b) { "data" } else { "extension" };
        let _ = writeln!(sp_csv, "{:.9e},{:.9e},{:.9e},{src}", u_ * 1e3, mdl.f_spring(x_), mdl.u_spring(x_) * 1e3);
    }
    std::fs::write(out("spring.csv"), sp_csv).unwrap_or_else(|e| fail(&format!("cannot write spring.csv: {e}"), None));

    // Render out/plot.png
    let mut panels: Vec<(Vec<LineSeries>, bool)> = Vec::new();
    if !sweep_rows_out.is_empty() {
        let xk = if exc == "sweep" { "frequency_Hz" } else { "level" };
        let xs: Vec<f64> = sweep_rows_out.iter().map(|r| r[xk].as_f64().unwrap_or(0.0)).collect();
        let ymax: Vec<f64> = sweep_rows_out.iter().map(|r| r["swing_max_mm"].as_f64().unwrap_or(0.0)).collect();
        let ymin: Vec<f64> = sweep_rows_out.iter().map(|r| r["swing_min_mm"].as_f64().unwrap_or(0.0)).collect();
        panels.push((
            vec![
                LineSeries { xs: xs.clone(), ys: ymax, color: PALETTE[0], dashed: false },
                LineSeries { xs: xs.clone(), ys: ymin, color: PALETTE[1], dashed: true },
            ],
            false,
        ));
    } else if let Some((ref ts, ref ys, _)) = samples_out {
        let n_show = if exc == "free" || exc == "shock" { ts.len() } else { ts.len().min(8 * SAMPLES_PER_CYCLE) };
        let st = ts.len().saturating_sub(n_show);
        panels.push((
            vec![LineSeries {
                xs: ts[st..].to_vec(),
                ys: ys[st..].iter().map(|r| r[0] * 1e3).collect(),
                color: PALETTE[0],
                dashed: false,
            }],
            false,
        ));
    }
    panels.push((
        vec![LineSeries {
            xs: ug.iter().map(|u| u * 1e3).collect(),
            ys: ug.iter().map(|u| mdl.f_spring(mdl.x_r + u)).collect(),
            color: PALETTE[2],
            dashed: false,
        }],
        false,
    ));
    if !load_table_vec.is_empty() {
        let mut sorted = load_table_vec.clone();
        sorted.sort_by(|a, b| a.0.total_cmp(&b.0));
        panels.push((
            vec![LineSeries {
                xs: sorted.iter().map(|r| r.0.log10()).collect(),
                ys: sorted.iter().map(|r| r.1).collect(),
                color: PALETTE[3],
                dashed: false,
            }],
            false,
        ));
    } else if !sweep_rows_out.is_empty() {
        let xk = if exc == "sweep" { "frequency_Hz" } else { "level" };
        panels.push((
            vec![LineSeries {
                xs: sweep_rows_out.iter().map(|r| r[xk].as_f64().unwrap_or(0.0)).collect(),
                ys: sweep_rows_out.iter().map(|r| r["power_uW"].as_f64().unwrap_or(0.0)).collect(),
                color: PALETTE[3],
                dashed: false,
            }],
            false,
        ));
    }
    let _ = BTreeMap::<String, f64>::new();
    render_panels(&panels);

    done(Value::Object(values));
}
