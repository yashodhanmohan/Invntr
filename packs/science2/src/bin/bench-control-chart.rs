#![forbid(unsafe_code)]
//! Statistical process control: X-bar and R, X-bar and S, individuals and moving range charts,
//! run rules, capability (Cp, Cpk, Pp, Ppk) and the expected parts per million outside the limits.
//!
//! No table is copied. The control-chart constants come from their definitions, for standard
//! normal samples of size n:
//!   d2(n) = E[range]             = integral over x of 1 - Phi^n - (1 - Phi)^n
//!   d3(n) = sd of the range, with E[W^2] = 2 * integral over x < y of
//!                                  1 - Phi(y)^n - (1 - Phi(x))^n + (Phi(y) - Phi(x))^n
//!   c4(n) = E[s] / sigma         = ratio of two integrals of the chi density (nu = n - 1), and,
//!                                  as a second route, sqrt(2/(n-1)) Gamma(n/2) / Gamma((n-1)/2)
//!                                  by the recurrence Gamma(x + 1) = x Gamma(x) from Gamma(1/2).
//! The normal distribution function is the Maclaurin series of erf below 1.5 and Laplace's
//! continued fraction for erfc above it; the Gauss-Legendre nodes are found by Newton's method.

use bench_protocol::{Request, done, fail, out};
use bench_science::finite_json;
use serde_json::{Map, Value, json};
use std::f64::consts::{PI, SQRT_2};

/// The normal integrals are cut at +-TAIL standard deviations (1 - Phi(9) is 1e-19).
const TAIL: f64 = 9.0;
/// Width of one Gauss-Legendre panel, in standard deviations.
const PANEL: f64 = 0.5;
const GL_ORDER: usize = 12;
const MAX_SUBGROUP: usize = 50;
const MAX_OBSERVATIONS: usize = 200_000;
const MAX_ROWS: usize = 200;
const MAX_SIGNAL_LINES: usize = 60;

/// Complementary error function: series for z < 1.5, continued fraction above.
fn erfc(z: f64) -> f64 {
    if z < 0.0 {
        return 2.0 - erfc(-z);
    }
    if z < 1.5 {
        let (mut sum, mut term) = (z, z);
        for k in 1..200 {
            term *= -z * z / k as f64;
            let t = term / (2 * k + 1) as f64;
            sum += t;
            if t.abs() <= 1e-17 * sum.abs() {
                break;
            }
        }
        1.0 - 2.0 / PI.sqrt() * sum
    } else {
        // erfc(z) = exp(-z^2) / (sqrt(pi) (z + (1/2)/(z + 1/(z + (3/2)/(z + ...))))), bottom up.
        let terms = (300.0 / (z * z)).ceil().min(200.0) as usize + 20;
        let mut k = z;
        for j in (1..=terms).rev() {
            k = z + 0.5 * j as f64 / k;
        }
        (-z * z).exp() / (PI.sqrt() * k)
    }
}

/// (Phi(x), 1 - Phi(x)), each small tail taken directly so neither loses digits.
fn tails(x: f64) -> (f64, f64) {
    if x < 0.0 {
        let p = 0.5 * erfc(-x / SQRT_2);
        (p, 1.0 - p)
    } else {
        let q = 0.5 * erfc(x / SQRT_2);
        (1.0 - q, q)
    }
}

/// Nodes and weights of the m-point Gauss-Legendre rule on [-1, 1], by Newton on P_m.
fn gauss_legendre(m: usize) -> Vec<(f64, f64)> {
    let mf = m as f64;
    (0..m)
        .map(|i| {
            let mut z = (PI * (i as f64 + 0.75) / (mf + 0.5)).cos();
            let mut dp = 1.0;
            for _ in 0..60 {
                let (mut p0, mut p1) = (1.0, z);
                for k in 2..=m {
                    let kf = k as f64;
                    let p2 = ((2.0 * kf - 1.0) * z * p1 - (kf - 1.0) * p0) / kf;
                    p0 = p1;
                    p1 = p2;
                }
                dp = mf * (z * p1 - p0) / (z * z - 1.0);
                let dz = p1 / dp;
                z -= dz;
                if dz.abs() < 1e-16 {
                    break;
                }
            }
            (z, 2.0 / ((1.0 - z * z) * dp * dp))
        })
        .collect()
}

fn integrate<F: Fn(f64) -> f64>(f: F, a: f64, b: f64, panels: usize, gl: &[(f64, f64)]) -> f64 {
    let h = (b - a) / panels as f64;
    let mut s = 0.0;
    for p in 0..panels {
        let mid = a + (p as f64 + 0.5) * h;
        for &(x, w) in gl {
            s += w * f(mid + 0.5 * h * x);
        }
    }
    0.5 * h * s
}

/// 1 - (1 - q)^n without losing a small q.
fn one_minus_pow(q: f64, nf: f64) -> f64 {
    -(nf * (-q).ln_1p()).exp_m1()
}

/// Mean range of n standard normals.
fn d2_of(n: usize, gl: &[(f64, f64)]) -> f64 {
    let nf = n as f64;
    let panels = (TAIL / PANEL).round() as usize;
    // The integrand is even in x.
    2.0 * integrate(
        |x| {
            let (_, q) = tails(x);
            one_minus_pow(q, nf) - q.powf(nf)
        },
        0.0,
        TAIL,
        panels,
        gl,
    )
}

/// E[W^2] of the range W of n standard normals: W^2 = 2 * area of {s < t} inside [X(1), X(n)].
fn range_second_moment(n: usize, gl: &[(f64, f64)]) -> f64 {
    let nf = n as f64;
    let outer = (2.0 * TAIL / PANEL).round() as usize;
    2.0 * integrate(
        |y| {
            let (py, qy) = tails(y);
            let a = one_minus_pow(qy, nf);
            let inner = (((y + TAIL) / PANEL).ceil() as usize).max(1);
            integrate(
                |x| {
                    let (px, qx) = tails(x);
                    let d = if x > 0.0 { qx - qy } else { py - px };
                    a - qx.powf(nf) + d.max(0.0).powf(nf)
                },
                -TAIL,
                y,
                inner,
                gl,
            )
        },
        -TAIL,
        TAIL,
        outer,
        gl,
    )
}

/// c4 = E[chi_nu] / sqrt(nu), nu = n - 1, as a ratio of integrals of t^(nu-1) exp(-t^2/2).
fn c4_integral(n: usize, gl: &[(f64, f64)]) -> f64 {
    let nu = (n - 1) as f64;
    let peak = (nu - 1.0).max(0.0).sqrt();
    let g = |t: f64| -> f64 {
        if nu == 1.0 {
            (-0.5 * t * t).exp()
        } else {
            ((nu - 1.0) * (t / peak).ln() - 0.5 * (t * t - peak * peak)).exp()
        }
    };
    let top = peak + 12.0;
    let panels = (top / 0.25).ceil() as usize;
    let num = integrate(|t| t * g(t), 0.0, top, panels, gl);
    let den = integrate(g, 0.0, top, panels, gl);
    num / (den * nu.sqrt())
}

/// c4 from the Gamma recurrence: r(k) = Gamma(k/2)/Gamma((k-1)/2), r(2) = 1/sqrt(pi),
/// r(k+1) = ((k-1)/2) / r(k).
fn c4_gamma(n: usize) -> f64 {
    let mut r = 1.0 / PI.sqrt();
    for k in 2..n {
        r = 0.5 * (k as f64 - 1.0) / r;
    }
    (2.0 / (n as f64 - 1.0)).sqrt() * r
}

#[derive(Clone, Copy)]
struct Consts {
    n: usize,
    d2: f64,
    d3: f64,
    c4: f64,
    c4_gamma: f64,
}

impl Consts {
    fn new(n: usize, gl: &[(f64, f64)]) -> Consts {
        let d2 = d2_of(n, gl);
        let d3 = (range_second_moment(n, gl) - d2 * d2).max(0.0).sqrt();
        Consts { n, d2, d3, c4: c4_integral(n, gl), c4_gamma: c4_gamma(n) }
    }
    /// sd of s / sigma.
    fn c5(&self) -> f64 {
        (1.0 - self.c4 * self.c4).max(0.0).sqrt()
    }
    /// The factors for limits at l standard deviations (l = 3 gives the textbook table).
    fn factors(&self, l: f64) -> Vec<(&'static str, f64)> {
        let rn = (self.n as f64).sqrt();
        let (d2, d3, c4, c5) = (self.d2, self.d3, self.c4, self.c5());
        vec![
            ("d2", d2),
            ("d3", d3),
            ("c4", c4),
            ("c4_gamma", self.c4_gamma),
            ("A2", l / (d2 * rn)),
            ("A3", l / (c4 * rn)),
            ("B3", (1.0 - l * c5 / c4).max(0.0)),
            ("B4", 1.0 + l * c5 / c4),
            ("B5", (c4 - l * c5).max(0.0)),
            ("B6", c4 + l * c5),
            ("D1", (d2 - l * d3).max(0.0)),
            ("D2", d2 + l * d3),
            ("D3", (1.0 - l * d3 / d2).max(0.0)),
            ("D4", 1.0 + l * d3 / d2),
            ("E2", l / d2),
        ]
    }
    fn json(&self, l: f64) -> Value {
        let mut m = Map::new();
        m.insert("n".into(), json!(self.n));
        for (k, v) in self.factors(l) {
            m.insert(k.into(), finite_json(v));
        }
        Value::Object(m)
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Chart {
    XbarR,
    XbarS,
    Imr,
}

impl Chart {
    fn name(self) -> &'static str {
        match self {
            Chart::XbarR => "xbar_r",
            Chart::XbarS => "xbar_s",
            Chart::Imr => "i_mr",
        }
    }
    fn location(self) -> &'static str {
        if self == Chart::Imr { "value" } else { "mean" }
    }
    fn dispersion(self) -> &'static str {
        match self {
            Chart::XbarR => "range",
            Chart::XbarS => "standard deviation",
            Chart::Imr => "moving range",
        }
    }
}

const R_LIMITS: &str = "beyond_limits";
const R_2OF3: &str = "two_of_three_beyond_2_sigma";
const R_4OF5: &str = "four_of_five_beyond_1_sigma";
const R_RUN: &str = "run_same_side";
const R_TREND: &str = "trend_of_six";
const R_ALT: &str = "fourteen_alternating";
const R_HUG: &str = "fifteen_within_1_sigma";
const R_AVOID: &str = "eight_beyond_1_sigma_both_sides";
const R_DISP: &str = "dispersion_beyond_limits";

fn active_rules(set: &str) -> Vec<&'static str> {
    match set {
        "limits_only" => vec![R_LIMITS, R_DISP],
        "nelson" => vec![R_LIMITS, R_2OF3, R_4OF5, R_RUN, R_TREND, R_ALT, R_HUG, R_AVOID, R_DISP],
        _ => vec![R_LIMITS, R_2OF3, R_4OF5, R_RUN, R_DISP],
    }
}

fn sign(x: f64) -> f64 {
    if x > 0.0 {
        1.0
    } else if x < 0.0 {
        -1.0
    } else {
        0.0
    }
}

/// The run rules on the location chart: (point index from 0, rule). `se` is the standard
/// deviation of the plotted statistic; the zone rules need it positive.
fn location_rules(v: &[f64], cl: f64, lcl: f64, ucl: f64, se: f64, set: &str) -> Vec<(usize, &'static str)> {
    let n = v.len();
    let mut hits = vec![];
    for i in 0..n {
        if v[i] > ucl || v[i] < lcl {
            hits.push((i, R_LIMITS));
        }
    }
    if set == "limits_only" || !(se > 0.0) {
        return hits;
    }
    let z: Vec<f64> = v.iter().map(|x| (x - cl) / se).collect();
    for i in 0..n {
        for s in [1.0, -1.0] {
            let beyond = |j: usize, k: f64| s * z[j] > k;
            if beyond(i, 2.0) && (i.saturating_sub(2)..=i).filter(|&j| beyond(j, 2.0)).count() >= 2 {
                hits.push((i, R_2OF3));
            }
            if beyond(i, 1.0) && (i.saturating_sub(4)..=i).filter(|&j| beyond(j, 1.0)).count() >= 4 {
                hits.push((i, R_4OF5));
            }
        }
    }
    // Western Electric: 8 in a row on one side of the centre line; Nelson: 9.
    let need = if set == "nelson" { 9 } else { 8 };
    let (mut run, mut side) = (0usize, 0.0);
    for i in 0..n {
        let s = sign(z[i]);
        if s != 0.0 && s == side {
            run += 1;
        } else {
            run = usize::from(s != 0.0);
            side = s;
        }
        if run >= need {
            hits.push((i, R_RUN));
        }
    }
    if set == "nelson" {
        // Six points steadily rising or falling: five steps of one sign.
        let (mut up, mut down) = (0usize, 0usize);
        // Fourteen points alternating up and down: thirteen steps of alternating sign.
        let (mut alt, mut last) = (0usize, 0.0);
        for i in 1..n {
            let s = sign(v[i] - v[i - 1]);
            if s > 0.0 {
                up += 1;
                down = 0;
            } else if s < 0.0 {
                down += 1;
                up = 0;
            } else {
                up = 0;
                down = 0;
            }
            if up >= 5 || down >= 5 {
                hits.push((i, R_TREND));
            }
            if s != 0.0 && last != 0.0 && s == -last {
                alt += 1;
            } else {
                alt = usize::from(s != 0.0);
            }
            last = s;
            if alt >= 13 {
                hits.push((i, R_ALT));
            }
        }
        let (mut inside, mut outside) = (0usize, 0usize);
        for i in 0..n {
            let a = z[i].abs();
            if a < 1.0 {
                inside += 1;
                outside = 0;
            } else if a > 1.0 {
                outside += 1;
                inside = 0;
            } else {
                inside = 0;
                outside = 0;
            }
            if inside >= 15 {
                hits.push((i, R_HUG));
            }
            if outside >= 8 {
                let w = &z[i + 1 - 8..=i];
                if w.iter().any(|x| *x > 0.0) && w.iter().any(|x| *x < 0.0) {
                    hits.push((i, R_AVOID));
                }
            }
        }
    }
    hits
}

#[derive(Default)]
struct Cap {
    cp: Option<f64>,
    cpu: Option<f64>,
    cpl: Option<f64>,
    cpk: Option<f64>,
    ppm_below: Option<f64>,
    ppm_above: Option<f64>,
    ppm: Option<f64>,
}

fn capability(mean: f64, sigma: f64, lsl: Option<f64>, usl: Option<f64>) -> Cap {
    if !(sigma > 0.0) || (lsl.is_none() && usl.is_none()) {
        return Cap::default();
    }
    let cpu = usl.map(|u| (u - mean) / (3.0 * sigma));
    let cpl = lsl.map(|a| (mean - a) / (3.0 * sigma));
    let cp = match (lsl, usl) {
        (Some(a), Some(u)) => Some((u - a) / (6.0 * sigma)),
        _ => None,
    };
    let cpk = match (cpu, cpl) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (a, b) => a.or(b),
    };
    let ppm_below = lsl.map(|a| 1e6 * tails((a - mean) / sigma).0);
    let ppm_above = usl.map(|u| 1e6 * tails((u - mean) / sigma).1);
    let ppm = Some(ppm_below.unwrap_or(0.0) + ppm_above.unwrap_or(0.0));
    Cap { cp, cpu, cpl, cpk, ppm_below, ppm_above, ppm }
}

fn opt(x: Option<f64>) -> Value {
    x.map(finite_json).unwrap_or(Value::Null)
}

fn num_opt(req: &Request, key: &str) -> Option<f64> {
    match req.inputs.get(key) {
        None | Some(Value::Null) => None,
        Some(v) => match v.as_f64() {
            Some(x) if x.is_finite() => Some(x),
            _ => fail(&format!("input '{key}' must be a finite number, got {v}"), Some(&format!("write {key}=10.5, or leave it out"))),
        },
    }
}

fn int_in(req: &Request, key: &str, default: usize, lo: usize, hi: usize) -> usize {
    match req.inputs.get(key) {
        None | Some(Value::Null) => default,
        Some(v) => match v.as_u64() {
            Some(k) if (lo as u64..=hi as u64).contains(&k) => k as usize,
            _ => fail(&format!("input '{key}' must be a whole number from {lo} to {hi}, got {v}"), Some(&format!("write {key}={}", default.max(lo)))),
        },
    }
}

/// The subgroups: a list of lists as given, or a flat list cut into subgroups of `size`.
fn parse_data(v: Option<&Value>, size: usize) -> Vec<Vec<f64>> {
    let a = match v {
        None | Some(Value::Null) => return vec![],
        Some(Value::Array(a)) => a,
        Some(other) => fail(
            &format!("data must be a list, got {}", if other.is_object() { "an object" } else { "a single value" }),
            Some("write data='[[9.9,10.1,10.0],[10.2,9.8,10.1]]' (one inner list per subgroup) or a flat list with subgroup_size"),
        ),
    };
    if a.is_empty() {
        return vec![];
    }
    let num = |x: &Value, at: String| -> f64 {
        match x.as_f64() {
            Some(f) if f.is_finite() => f,
            _ => fail(&format!("data {at} is not a finite number: {x}"), Some("every measurement must be a number; drop missing values before the run")),
        }
    };
    if a.iter().all(Value::is_array) {
        a.iter()
            .enumerate()
            .map(|(i, g)| g.as_array().unwrap().iter().enumerate().map(|(j, x)| num(x, format!("subgroup {} item {}", i + 1, j + 1))).collect())
            .collect()
    } else if a.iter().all(|x| !x.is_array()) {
        let flat: Vec<f64> = a.iter().enumerate().map(|(i, x)| num(x, format!("item {}", i + 1))).collect();
        if flat.len() % size != 0 {
            fail(
                &format!("data has {} values, which does not divide into subgroups of {size}", flat.len()),
                Some(&format!("give a multiple of {size} values, change subgroup_size, or write the subgroups as inner lists")),
            );
        }
        flat.chunks(size).map(<[f64]>::to_vec).collect()
    } else {
        fail("data mixes numbers and lists", Some("write either a flat list of numbers with subgroup_size, or a list of subgroups, each an inner list"))
    }
}

fn mean(x: &[f64]) -> f64 {
    x.iter().sum::<f64>() / x.len() as f64
}

/// Sample standard deviation (n - 1).
fn sd(x: &[f64]) -> f64 {
    let m = mean(x);
    (x.iter().map(|v| (v - m) * (v - m)).sum::<f64>() / (x.len() as f64 - 1.0)).sqrt()
}

fn main() {
    let req = Request::read();
    let l = req.f64("limit_sigmas").unwrap_or(3.0);
    if !(l.is_finite() && (1.0..=6.0).contains(&l)) {
        fail("limit_sigmas must be between 1 and 6", Some("limit_sigmas=3 gives the usual three-sigma limits"));
    }
    let chart_in = req.str("chart").unwrap_or("auto").to_string();
    if !["auto", "xbar_r", "xbar_s", "i_mr"].contains(&chart_in.as_str()) {
        fail(&format!("chart '{chart_in}' is not known"), Some("chart is one of \"auto\", \"xbar_r\", \"xbar_s\", \"i_mr\""));
    }
    let rules = req.str("rules").unwrap_or("western_electric").to_string();
    if !["western_electric", "nelson", "limits_only"].contains(&rules.as_str()) {
        fail(&format!("rules '{rules}' is not known"), Some("rules is one of \"western_electric\", \"nelson\", \"limits_only\""));
    }
    let size_in = int_in(&req, "subgroup_size", 1, 1, MAX_SUBGROUP);
    let table_n = int_in(&req, "constants_table_max_n", 0, 0, 25);
    let lsl = num_opt(&req, "lsl");
    let usl = num_opt(&req, "usl");
    let mu0 = num_opt(&req, "process_mean");
    let s0 = num_opt(&req, "process_sigma");
    if let (Some(a), Some(b)) = (lsl, usl) {
        if a >= b {
            fail(&format!("lsl ({a}) must be below usl ({b})"), Some("swap them, or give only one for a one-sided specification"));
        }
    }
    if let Some(s) = s0 {
        if s <= 0.0 {
            fail(&format!("process_sigma must be greater than 0, got {s}"), Some("give the known standard deviation, or leave it out to estimate it from the data"));
        }
    }
    let groups = parse_data(req.inputs.get("data"), size_in);

    let gl = gauss_legendre(GL_ORDER);
    if (gl.iter().map(|g| g.1).sum::<f64>() - 2.0).abs() > 1e-12 {
        fail("internal: the Gauss-Legendre rule did not converge", None);
    }

    let mut v = Map::new();
    let mut notes: Vec<String> = vec![];
    v.insert("data_unit".into(), json!(req.str("data_unit").unwrap_or("1")));
    let fa = 2.0 * tails(l).1;
    v.insert("limit_sigmas".into(), json!(l));
    v.insert("false_alarm_rate".into(), finite_json(fa));
    v.insert("arl_in_control".into(), finite_json(1.0 / fa));

    if table_n >= 2 {
        let mut csv = String::from("n,d2,d3,c4,c4_gamma,A2,A3,B3,B4,B5,B6,D1,D2,D3,D4,E2\n");
        let mut rows = vec![];
        for n in 2..=table_n {
            let c = Consts::new(n, &gl);
            csv.push_str(&n.to_string());
            for (_, x) in c.factors(l) {
                csv.push_str(&format!(",{x}"));
            }
            csv.push('\n');
            rows.push(c.json(l));
        }
        if let Err(e) = std::fs::write(out("constants.csv"), csv) {
            fail(&format!("cannot write out/constants.csv: {e}"), None);
        }
        v.insert("constants_table".into(), Value::Array(rows));
    }

    if groups.is_empty() {
        // No data: the constants for this subgroup size and, when a process is described, its capability.
        if (lsl.is_some() || usl.is_some()) && (mu0.is_none() || s0.is_none()) {
            fail(
                "specification limits were given without data, and without both process_mean and process_sigma",
                Some("give data, or describe the process: process_mean=10 process_sigma=0.1 lsl=9.7 usl=10.3"),
            );
        }
        let nc = size_in.max(2);
        let c = Consts::new(nc, &gl);
        if size_in == 1 {
            notes.push("Constants are for a moving range of two (subgroup_size 1).".into());
        }
        v.insert("mode".into(), json!("model"));
        v.insert("chart".into(), json!("none"));
        v.insert("subgroup_size".into(), json!(size_in));
        v.insert("constants".into(), c.json(l));
        v.insert("in_control".into(), Value::Null);
        v.insert("signals".into(), json!([]));
        v.insert("signals_n".into(), json!(0));
        // Every reading the present block names exists in this mode too (null where it has no meaning).
        for k in ["mean", "sigma_within", "location_lcl", "location_ucl", "dispersion_ucl", "cp", "cpk", "ppk", "ppm_expected"] {
            v.insert(k.into(), Value::Null);
        }
        if let (Some(m), Some(s)) = (mu0, s0) {
            let cap = capability(m, s, lsl, usl);
            v.insert("mean".into(), finite_json(m));
            v.insert("sigma_within".into(), finite_json(s));
            v.insert("cp".into(), opt(cap.cp));
            v.insert("cpk".into(), opt(cap.cpk));
            v.insert("cpu".into(), opt(cap.cpu));
            v.insert("cpl".into(), opt(cap.cpl));
            v.insert("sigma_level".into(), opt(cap.cpk.map(|x| 3.0 * x)));
            v.insert("ppm_expected".into(), opt(cap.ppm));
            v.insert("fraction_outside_expected".into(), opt(cap.ppm.map(|p| p * 1e-6)));
            v.insert("ppm_below_lsl".into(), opt(cap.ppm_below));
            v.insert("ppm_above_usl".into(), opt(cap.ppm_above));
            notes.push("Capability is that of the described normal process (process_mean, process_sigma); no data was given, so Pp and Ppk are not defined.".into());
        }
        v.insert("notes".into(), json!(notes));
        done(Value::Object(v));
    }

    // ---- data ----
    let n = groups[0].len();
    if let Some((i, g)) = groups.iter().enumerate().find(|(_, g)| g.len() != n) {
        fail(
            &format!("subgroup {} has {} values but subgroup 1 has {n}; this instrument needs equal subgroups", i + 1, g.len()),
            Some("drop or complete the short subgroups, or chart the values one by one with a flat list and subgroup_size=1"),
        );
    }
    if n == 0 {
        fail("the subgroups are empty", Some("write data='[[9.9,10.1,10.0],[10.2,9.8,10.1]]'"));
    }
    if n > MAX_SUBGROUP {
        fail(&format!("subgroups of {n} are larger than this instrument takes ({MAX_SUBGROUP})"), Some("split the subgroups, or chart subgroup means as individuals"));
    }
    let m = groups.len();
    if m * n > MAX_OBSERVATIONS {
        fail(&format!("{} observations are more than this instrument takes ({MAX_OBSERVATIONS})", m * n), Some("chart a shorter window"));
    }
    let chart = match chart_in.as_str() {
        "auto" => {
            if n == 1 {
                Chart::Imr
            } else if n <= 10 {
                Chart::XbarR
            } else {
                Chart::XbarS
            }
        }
        "i_mr" => {
            if n != 1 {
                fail(&format!("chart \"i_mr\" plots single values, but the subgroups hold {n}"), Some("use chart=\"xbar_r\" or \"xbar_s\", or give a flat list with subgroup_size=1"));
            }
            Chart::Imr
        }
        name => {
            if n < 2 {
                fail(&format!("chart \"{name}\" needs subgroups of at least 2, got single values"), Some("use chart=\"i_mr\", or set subgroup_size to the number of parts measured together"));
            }
            if name == "xbar_r" { Chart::XbarR } else { Chart::XbarS }
        }
    };
    let least = if chart == Chart::Imr { 3 } else { 2 };
    if m < least {
        fail(&format!("{m} point(s) are too few to estimate limits; a {} chart needs at least {least}", chart.name()), Some("give more subgroups (20 to 25 is the usual practice)"));
    }

    let all: Vec<f64> = groups.iter().flatten().copied().collect();
    let grand = mean(&all);
    let sigma_overall = sd(&all);
    if !(grand.is_finite() && sigma_overall.is_finite()) {
        fail(
            "the measurements are too large in magnitude: their mean or spread overflows",
            Some("rescale the data (subtract a nominal value, or use a larger unit) so that values stay below about 1e150"),
        );
    }
    let loc: Vec<f64> = groups.iter().map(|g| mean(g)).collect();
    // Dispersion per point; the first individual has no moving range.
    let disp: Vec<Option<f64>> = match chart {
        Chart::XbarR => groups.iter().map(|g| Some(g.iter().copied().fold(f64::NEG_INFINITY, f64::max) - g.iter().copied().fold(f64::INFINITY, f64::min))).collect(),
        Chart::XbarS => groups.iter().map(|g| Some(sd(g))).collect(),
        Chart::Imr => (0..m).map(|i| if i == 0 { None } else { Some((loc[i] - loc[i - 1]).abs()) }).collect(),
    };
    let disp_vals: Vec<f64> = disp.iter().flatten().copied().collect();
    let disp_bar = mean(&disp_vals);
    let c = Consts::new(n.max(2), &gl);
    let c5 = c.c5();
    let sigma_within = if chart == Chart::XbarS { disp_bar / c.c4 } else { disp_bar / c.d2 };

    let center = mu0.unwrap_or(grand);
    let sigma = s0.unwrap_or(sigma_within);
    let se = sigma / (n as f64).sqrt();
    let (loc_lcl, loc_ucl) = (center - l * se, center + l * se);
    let (disp_cl, disp_lcl, disp_ucl) = match (s0, chart == Chart::XbarS) {
        (Some(s), false) => (c.d2 * s, (c.d2 - l * c.d3).max(0.0) * s, (c.d2 + l * c.d3) * s),
        (Some(s), true) => (c.c4 * s, (c.c4 - l * c5).max(0.0) * s, (c.c4 + l * c5) * s),
        (None, false) => (disp_bar, (1.0 - l * c.d3 / c.d2).max(0.0) * disp_bar, (1.0 + l * c.d3 / c.d2) * disp_bar),
        (None, true) => (disp_bar, (1.0 - l * c5 / c.c4).max(0.0) * disp_bar, (1.0 + l * c5 / c.c4) * disp_bar),
    };
    let limits_from = match (mu0.is_some(), s0.is_some()) {
        (true, true) => "standards",
        (false, false) => "data",
        (true, false) => "process_mean given, sigma from data",
        (false, true) => "process_sigma given, centre from data",
    };

    // ---- rules ----
    let mut at: Vec<Vec<&'static str>> = vec![vec![]; m];
    for (i, r) in location_rules(&loc, center, loc_lcl, loc_ucl, se, &rules) {
        at[i].push(r);
    }
    for i in 0..m {
        if let Some(d) = disp[i] {
            if d > disp_ucl || d < disp_lcl {
                at[i].push(R_DISP);
            }
        }
    }
    let mut counts = Map::new();
    for r in active_rules(&rules) {
        counts.insert(r.into(), json!(at.iter().flatten().filter(|x| **x == r).count()));
    }
    let signals_n: usize = at.iter().map(Vec::len).sum();
    let signal_points = at.iter().filter(|a| !a.is_empty()).count();
    let mut lines: Vec<String> = vec![];
    let mut detail: Vec<Value> = vec![];
    for i in 0..m {
        for r in &at[i] {
            let (which, value) = if *r == R_DISP { (chart.dispersion(), disp[i].unwrap_or(f64::NAN)) } else { (chart.location(), loc[i]) };
            if lines.len() < MAX_SIGNAL_LINES {
                lines.push(format!("point {}: {which} {:.6} - {}", i + 1, value, r.replace('_', " ")));
                detail.push(json!({"point": i + 1, "rule": r, "value": finite_json(value)}));
            }
        }
    }
    if signals_n > lines.len() {
        lines.push(format!("and {} more (all are in out/chart.csv)", signals_n - lines.len()));
    }

    // ---- capability ----
    let within = capability(grand, sigma_within, lsl, usl);
    let overall = capability(grand, sigma_overall, lsl, usl);
    if lsl.is_some() || usl.is_some() {
        if !(sigma_within > 0.0) {
            notes.push("The within-subgroup spread is zero, so Cp and Cpk are not defined (written as null).".into());
        }
        let outside = all.iter().filter(|x| lsl.is_some_and(|a| **x < a) || usl.is_some_and(|u| **x > u)).count();
        v.insert("ppm_observed".into(), finite_json(1e6 * outside as f64 / all.len() as f64));
        if signals_n > 0 {
            notes.push("The process is not in statistical control: capability figures describe a process that is not stable.".into());
        }
    }
    notes.push(match chart {
        Chart::XbarR => "sigma_within = mean range / d2.".to_string(),
        Chart::XbarS => "sigma_within = mean subgroup standard deviation / c4.".to_string(),
        Chart::Imr => "sigma_within = mean moving range (of two) / d2(2); the constants are those for n = 2.".to_string(),
    });
    if chart != Chart::Imr && m < 20 {
        notes.push(format!("Limits rest on {m} subgroups; 20 to 25 is the usual minimum for trial limits."));
    }
    if limits_from != "data" {
        notes.push(format!("Limits: {limits_from}. Capability always uses the data's own mean and spread."));
    }

    // ---- files and table ----
    let mut csv = String::from("point,location,location_lcl,location_cl,location_ucl,z,dispersion,dispersion_lcl,dispersion_cl,dispersion_ucl,rules\n");
    let mut rows = vec![];
    for i in 0..m {
        let z = if se > 0.0 { Some((loc[i] - center) / se) } else { None };
        let d = disp[i];
        csv.push_str(&format!(
            "{},{},{},{},{},{},{},{},{},{},{}\n",
            i + 1,
            loc[i],
            loc_lcl,
            center,
            loc_ucl,
            z.map(|x| x.to_string()).unwrap_or_default(),
            d.map(|x| x.to_string()).unwrap_or_default(),
            disp_lcl,
            disp_cl,
            disp_ucl,
            at[i].join(" ")
        ));
        if i < MAX_ROWS {
            rows.push(json!({
                "location": finite_json(loc[i]),
                "dispersion": opt(d),
                "z": opt(z),
                "rules": at[i].join(", "),
                "ok": at[i].is_empty(),
            }));
        }
    }
    if let Err(e) = std::fs::write(out("chart.csv"), csv) {
        fail(&format!("cannot write out/chart.csv: {e}"), None);
    }

    v.insert("mode".into(), json!("data"));
    v.insert("chart".into(), json!(chart.name()));
    v.insert("subgroup_size".into(), json!(n));
    v.insert("subgroups_n".into(), json!(m));
    v.insert("observations_n".into(), json!(all.len()));
    v.insert("limits_from".into(), json!(limits_from));
    v.insert("mean".into(), finite_json(grand));
    v.insert("sigma_within".into(), finite_json(sigma_within));
    v.insert("sigma_overall".into(), finite_json(sigma_overall));
    v.insert("dispersion_mean".into(), finite_json(disp_bar));
    v.insert("location_cl".into(), finite_json(center));
    v.insert("location_lcl".into(), finite_json(loc_lcl));
    v.insert("location_ucl".into(), finite_json(loc_ucl));
    v.insert("dispersion_cl".into(), finite_json(disp_cl));
    v.insert("dispersion_lcl".into(), finite_json(disp_lcl));
    v.insert("dispersion_ucl".into(), finite_json(disp_ucl));
    v.insert("in_control".into(), json!(signals_n == 0));
    v.insert("signals_n".into(), json!(signals_n));
    v.insert("signal_points_n".into(), json!(signal_points));
    v.insert("signals".into(), json!(lines));
    v.insert("signals_detail".into(), Value::Array(detail));
    v.insert("rule_counts".into(), Value::Object(counts));
    v.insert("cp".into(), opt(within.cp));
    v.insert("cpk".into(), opt(within.cpk));
    v.insert("cpu".into(), opt(within.cpu));
    v.insert("cpl".into(), opt(within.cpl));
    v.insert("pp".into(), opt(overall.cp));
    v.insert("ppk".into(), opt(overall.cpk));
    v.insert("sigma_level".into(), opt(within.cpk.map(|x| 3.0 * x)));
    v.insert("ppm_expected".into(), opt(within.ppm));
    v.insert("fraction_outside_expected".into(), opt(within.ppm.map(|p| p * 1e-6)));
    v.insert("ppm_below_lsl".into(), opt(within.ppm_below));
    v.insert("ppm_above_usl".into(), opt(within.ppm_above));
    v.insert("ppm_expected_overall".into(), opt(overall.ppm));
    v.insert("constants".into(), c.json(l));
    v.insert("points".into(), Value::Array(rows));
    v.insert("points_truncated".into(), json!(m > MAX_ROWS));
    v.insert("notes".into(), json!(notes));
    done(Value::Object(v));
}
