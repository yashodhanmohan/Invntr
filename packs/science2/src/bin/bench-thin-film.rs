#![forbid(unsafe_code)]
//! Multilayer thin-film stack by the transfer-matrix (characteristic-matrix) method.
//!
//! Convention: fields go as exp(-i w t), so an absorbing medium has N = n + i k with k >= 0.
//! Light comes from a lossless incident medium (index n0, angle theta0), crosses the layers in
//! the order they are listed, and leaves into a semi-infinite substrate.
//!
//! In medium j the normal wave-vector component is (2 pi / lambda) xi_j with
//!   xi_j = sqrt(N_j^2 - (n0 sin theta0)^2),  Im xi_j >= 0  (Snell's law, decaying branch),
//! the tilted optical admittance is eta_j = xi_j (s) or N_j^2 / xi_j (p), and the layer's
//! phase thickness is delta_j = 2 pi d_j xi_j / lambda. The tangential fields at the two faces
//! of a layer are tied by
//!   [E; H]_front = [[cos d, -i sin d / eta], [-i eta sin d, cos d]] [E; H]_back.
//! Starting from [1; eta_substrate] and walking to the front gives [B; C], and
//!   r = (eta0 B - C) / (eta0 B + C),  R = |r|^2,  T = 4 eta0 Re(eta_sub) / |eta0 B + C|^2.
//! R and T come from different numbers (r and the transmitted flux), so R + T = 1 for a
//! lossless stack is a check and not an identity. Absorptance is A = 1 - R - T.
//!
//! Every layer matrix is scaled by exp(-Im delta) and the running vector is renormalised, with
//! the logarithm of the scale carried along, so thick absorbing layers do not overflow.

use bench_protocol::{Request, done, fail, out};
use bench_science::finite_json;
use serde_json::{Map, Value, json};
use std::f64::consts::PI;
use std::fmt::Write as _;

#[derive(Clone, Copy, Debug)]
struct C {
    re: f64,
    im: f64,
}

impl C {
    fn new(re: f64, im: f64) -> C {
        C { re, im }
    }
    fn real(re: f64) -> C {
        C { re, im: 0.0 }
    }
    fn add(self, o: C) -> C {
        C::new(self.re + o.re, self.im + o.im)
    }
    fn sub(self, o: C) -> C {
        C::new(self.re - o.re, self.im - o.im)
    }
    fn mul(self, o: C) -> C {
        C::new(self.re * o.re - self.im * o.im, self.re * o.im + self.im * o.re)
    }
    fn scale(self, k: f64) -> C {
        C::new(self.re * k, self.im * k)
    }
    fn abs(self) -> f64 {
        self.re.hypot(self.im)
    }
    fn div(self, o: C) -> C {
        // Smith's method: no overflow for large or small moduli.
        if o.re.abs() >= o.im.abs() {
            let q = o.im / o.re;
            let d = o.re + o.im * q;
            C::new((self.re + self.im * q) / d, (self.im - self.re * q) / d)
        } else {
            let q = o.re / o.im;
            let d = o.re * q + o.im;
            C::new((self.re * q + self.im) / d, (self.im * q - self.re) / d)
        }
    }
    /// Square root on the branch with Im >= 0 (and Re >= 0 when the imaginary part is zero).
    fn sqrt_upper(self) -> C {
        let m = self.abs();
        let re = ((m + self.re) * 0.5).max(0.0).sqrt();
        let im = ((m - self.re) * 0.5).max(0.0).sqrt();
        if self.im < 0.0 { C::new(-re, im) } else { C::new(re, im) }
    }
    /// -i z
    fn times_minus_i(self) -> C {
        C::new(self.im, -self.re)
    }
}

#[derive(Clone, Copy)]
struct Layer {
    n: C,
    d_nm: f64,
}

#[derive(Clone, Copy)]
struct Pol {
    r: C,
    refl: f64,
    trans: f64,
}

/// One polarisation of the stack. `p` selects p (TM); otherwise s (TE). `alpha` = n0 sin theta0.
fn solve(n0: f64, cos0: f64, alpha: f64, layers: &[Layer], sub: C, lambda_nm: f64, p: bool) -> Pol {
    let xi_of = |n: C| -> C {
        let x = n.mul(n).sub(C::real(alpha * alpha)).sqrt_upper();
        // Exactly at a critical angle xi is zero and the p admittance has a pole: step off it.
        if x.abs() < 1e-14 { C::real(1e-14) } else { x }
    };
    let eta_of = |n: C, xi: C| -> C { if p { n.mul(n).div(xi) } else { xi } };
    let eta0 = if p { n0 / cos0 } else { n0 * cos0 };
    let xi_s = xi_of(sub);
    let eta_s = eta_of(sub, xi_s);
    let mut b = C::real(1.0);
    let mut c = eta_s;
    let mut log_scale = 0.0_f64;
    let norm = |b: &mut C, c: &mut C, log_scale: &mut f64| {
        let m = b.abs().max(c.abs());
        if m > 0.0 && m.is_finite() {
            *b = b.scale(1.0 / m);
            *c = c.scale(1.0 / m);
            *log_scale += m.ln();
        }
    };
    norm(&mut b, &mut c, &mut log_scale);
    for l in layers.iter().rev() {
        let xi = xi_of(l.n);
        let eta = eta_of(l.n, xi);
        let k = 2.0 * PI * l.d_nm / lambda_nm;
        let (a, im) = (k * xi.re, k * xi.im);
        // cos and sin of a + i im, both times exp(-im), im >= 0.
        let e2 = (-2.0 * im).exp();
        let (ch, sh) = (0.5 * (1.0 + e2), 0.5 * (1.0 - e2));
        let cosd = C::new(a.cos() * ch, -a.sin() * sh);
        let sind = C::new(a.sin() * ch, a.cos() * sh);
        let nb = cosd.mul(b).add(sind.mul(c).div(eta).times_minus_i());
        let nc = eta.mul(sind).mul(b).times_minus_i().add(cosd.mul(c));
        b = nb;
        c = nc;
        log_scale += im;
        norm(&mut b, &mut c, &mut log_scale);
    }
    let e0 = C::real(eta0);
    let den = e0.mul(b).add(c);
    let r = e0.mul(b).sub(c).div(den);
    let refl = r.re * r.re + r.im * r.im;
    // 4 eta0 Re(eta_s) / |den|^2, with the scale taken out in logarithms so nothing overflows.
    let flux = eta_s.re.max(0.0);
    let trans = if flux > 0.0 {
        ((4.0 * eta0 * flux).ln() - 2.0 * den.abs().ln() - 2.0 * log_scale).exp()
    } else {
        0.0
    };
    Pol { r, refl, trans }
}

#[derive(Clone, Copy)]
struct Point {
    s: Pol,
    p: Pol,
}

impl Point {
    fn r_avg(&self) -> f64 {
        0.5 * (self.s.refl + self.p.refl)
    }
    fn t_avg(&self) -> f64 {
        0.5 * (self.s.trans + self.p.trans)
    }
    fn finite(&self) -> bool {
        [self.s.refl, self.s.trans, self.p.refl, self.p.trans].iter().all(|x| x.is_finite())
    }
    /// Passive stack: nothing comes out that did not go in.
    fn passive(&self) -> bool {
        self.finite() && self.s.refl + self.s.trans <= 1.0 + 1e-9 && self.p.refl + self.p.trans <= 1.0 + 1e-9
    }
}

struct Stack {
    n0: f64,
    layers: Vec<Layer>,
    sub: C,
}

impl Stack {
    fn at(&self, lambda_nm: f64, angle_deg: f64) -> Point {
        let th = angle_deg.to_radians();
        let (cos0, alpha) = (th.cos(), self.n0 * th.sin());
        Point {
            s: solve(self.n0, cos0, alpha, &self.layers, self.sub, lambda_nm, false),
            p: solve(self.n0, cos0, alpha, &self.layers, self.sub, lambda_nm, true),
        }
    }
}

/// Absorptance, with rounding noise around zero (a lossless stack) written as zero.
fn absorb(r: f64, t: f64) -> f64 {
    let a = 1.0 - r - t;
    if a.abs() < 1e-12 { 0.0 } else { a }
}

/// Golden-section minimum of f on [lo, hi]; the bracket comes from the grid point either side.
fn golden_min(mut lo: f64, mut hi: f64, f: impl Fn(f64) -> f64) -> (f64, f64) {
    let g = 0.5 * (5.0_f64.sqrt() - 1.0);
    let (mut x1, mut x2) = (hi - g * (hi - lo), lo + g * (hi - lo));
    let (mut f1, mut f2) = (f(x1), f(x2));
    for _ in 0..200 {
        if (hi - lo).abs() <= 1e-10 * (1.0 + lo.abs().max(hi.abs())) {
            break;
        }
        if f1 <= f2 {
            hi = x2;
            x2 = x1;
            f2 = f1;
            x1 = hi - g * (hi - lo);
            f1 = f(x1);
        } else {
            lo = x1;
            x1 = x2;
            f1 = f2;
            x2 = lo + g * (hi - lo);
            f2 = f(x2);
        }
    }
    let x = 0.5 * (lo + hi);
    (x, f(x))
}

fn num(req: &Request, key: &str) -> f64 {
    match req.f64(key) {
        Some(x) if x.is_finite() => x,
        _ => fail(&format!("input '{key}' is missing or not a finite number"), Some(&format!("give '{key}' as a plain number, for example {key}=1.0"))),
    }
}

fn count(req: &Request, key: &str, lo: usize, hi: usize) -> usize {
    let x = num(req, key);
    if x.fract() != 0.0 || x < lo as f64 || x > hi as f64 {
        fail(&format!("input '{key}' must be a whole number from {lo} to {hi}, got {x}"), Some(&format!("write for example {key}={}", lo.max(2))));
    }
    x as usize
}

fn read_layers(req: &Request, design_nm: f64) -> Vec<Layer> {
    const HINT: &str = "write layers as a list, incident side first, each {\"n\": 1.38, \"k\": 0, \"d_nm\": 100} or {\"n\": 2.3, \"qwot\": 1}";
    let Some(v) = req.inputs.get("layers") else { return vec![] };
    let Some(list) = v.as_array() else { fail("input 'layers' must be a list", Some(HINT)) };
    let mut layers = Vec::with_capacity(list.len());
    for (i, item) in list.iter().enumerate() {
        let at = format!("layers[{i}]");
        let Some(o) = item.as_object() else { fail(&format!("{at} must be an object, got {item}"), Some(HINT)) };
        if let Some(k) = o.keys().find(|k| !matches!(k.as_str(), "n" | "k" | "d_nm" | "qwot" | "name")) {
            fail(&format!("{at} has an unknown field '{k}'; allowed: n, k, d_nm, qwot, name"), Some(HINT));
        }
        let field = |k: &str| -> Option<f64> {
            match o.get(k) {
                None | Some(Value::Null) => None,
                Some(x) => match x.as_f64() {
                    Some(f) if f.is_finite() => Some(f),
                    _ => fail(&format!("{at}.{k} must be a finite number, got {x}"), Some(HINT)),
                },
            }
        };
        if o.get("name").is_some_and(|x| !x.is_string()) {
            fail(&format!("{at}.name must be text"), Some(HINT));
        }
        let Some(n) = field("n") else { fail(&format!("{at} has no refractive index 'n'"), Some(HINT)) };
        if !(0.01..=20.0).contains(&n) {
            fail(&format!("{at}.n must be between 0.01 and 20, got {n}"), Some("give the real part of the refractive index at the wavelength of interest"));
        }
        let k = field("k").unwrap_or(0.0);
        if !(0.0..=50.0).contains(&k) {
            fail(&format!("{at}.k must be between 0 and 50 (absorbing media have k > 0 here), got {k}"), Some("write the extinction coefficient as a positive number, or leave it out for a lossless layer"));
        }
        let d_nm = match (field("d_nm"), field("qwot")) {
            (Some(d), None) => d,
            (None, Some(q)) => {
                if !(0.0..=1.0e4).contains(&q) {
                    fail(&format!("{at}.qwot must be between 0 and 10000 quarter-waves, got {q}"), Some("qwot=1 is a quarter-wave layer at design_wavelength_nm, qwot=2 a half-wave layer"));
                }
                q * design_nm / (4.0 * n)
            }
            (Some(_), Some(_)) => fail(&format!("{at} gives both d_nm and qwot"), Some("give the physical thickness d_nm, or the optical thickness qwot (quarter-waves at design_wavelength_nm), not both")),
            (None, None) => fail(&format!("{at} has no thickness"), Some("add \"d_nm\": 100 (physical thickness) or \"qwot\": 1 (quarter-waves at design_wavelength_nm)")),
        };
        if !(0.0..=1.0e7).contains(&d_nm) {
            fail(&format!("{at} thickness must be between 0 and 1e7 nm, got {d_nm} nm"), Some("thicknesses are in nanometres; a layer thicker than 10 mm is not a thin film"));
        }
        layers.push(Layer { n: C::new(n, k), d_nm });
    }
    layers
}

fn csv_row(s: &mut String, x: f64, pt: &Point) {
    let cell = |v: f64| if v.is_finite() { format!("{v}") } else { String::new() };
    let _ = writeln!(
        s,
        "{},{},{},{},{},{},{},{},{},{}",
        cell(x),
        cell(pt.s.refl),
        cell(pt.p.refl),
        cell(pt.r_avg()),
        cell(pt.s.trans),
        cell(pt.p.trans),
        cell(pt.t_avg()),
        cell(absorb(pt.s.refl, pt.s.trans)),
        cell(absorb(pt.p.refl, pt.p.trans)),
        cell(absorb(pt.r_avg(), pt.t_avg())),
    );
}

const CSV_TAIL: &str = "Rs,Rp,R_avg,Ts,Tp,T_avg,As,Ap,A_avg";

/// An angle in degrees by the lab's convention (issue #5): in (-180, 180], zero as +0. A phase
/// exactly on the cut of atan2 comes out +180 or -180 by the sign of a zero, or of rounding
/// below the last digit of pi; both are the same direction, reported as +180.
fn angle_deg(rad: f64) -> f64 {
    let d = rad.to_degrees() + 0.0;
    if d <= -180.0 { d + 360.0 } else { d }
}

fn phase_deg(r: C) -> Value {
    if r.abs() < 1e-12 || !r.abs().is_finite() { Value::Null } else { finite_json(angle_deg(r.im.atan2(r.re))) }
}

fn main() {
    let req = Request::read();

    let n0 = num(&req, "n_incident");
    if !(0.01..=20.0).contains(&n0) {
        fail(&format!("n_incident must be between 0.01 and 20, got {n0}"), Some("the incident medium is lossless: 1.0 for air, 1.33 for water, about 1.5 for glass"));
    }
    let (ns, ks) = (num(&req, "substrate_n"), num(&req, "substrate_k"));
    if !(0.01..=20.0).contains(&ns) {
        fail(&format!("substrate_n must be between 0.01 and 20, got {ns}"), Some("give the real part of the substrate index, for example 1.52 for crown glass"));
    }
    if !(0.0..=50.0).contains(&ks) {
        fail(&format!("substrate_k must be between 0 and 50, got {ks}"), Some("absorbing media have a positive extinction coefficient k here; write 0 for a clear substrate"));
    }
    let lambda = num(&req, "wavelength_nm");
    let design = req.f64("design_wavelength_nm").filter(|x| x.is_finite()).unwrap_or(lambda);
    let (l_min, l_max) = (num(&req, "wavelength_min_nm"), num(&req, "wavelength_max_nm"));
    for (k, v) in [("wavelength_nm", lambda), ("design_wavelength_nm", design), ("wavelength_min_nm", l_min), ("wavelength_max_nm", l_max)] {
        if !(1.0..=1.0e7).contains(&v) {
            fail(&format!("{k} must be between 1 and 1e7 nm, got {v} nm"), Some("wavelengths are vacuum wavelengths in nanometres, for example 550"));
        }
    }
    if l_min >= l_max {
        fail(&format!("wavelength_min_nm ({l_min} nm) must be below wavelength_max_nm ({l_max} nm)"), Some("write for example wavelength_min_nm=400 wavelength_max_nm=800"));
    }
    let angle = num(&req, "angle_deg");
    let angle_max = num(&req, "angle_max_deg");
    for (k, v) in [("angle_deg", angle), ("angle_max_deg", angle_max)] {
        if !(0.0..=89.999).contains(&v) {
            fail(&format!("{k} must be between 0 and 89.999 deg, got {v} deg"), Some("the angle is measured from the surface normal in the incident medium; 0 is normal incidence"));
        }
    }
    if angle_max <= 0.0 {
        fail("angle_max_deg must be above 0 deg", Some("write for example angle_max_deg=89"));
    }
    let n_l = count(&req, "wavelength_points", 2, 5001);
    let n_a = count(&req, "angle_points", 2, 2001);
    let repeat = count(&req, "repeat", 1, 500);

    let period = read_layers(&req, design);
    if period.len() * repeat > 2000 {
        fail(&format!("{} layers times repeat {repeat} is more than 2000 layers", period.len()), Some("lower repeat or shorten the layer list"));
    }
    let mut layers = Vec::with_capacity(period.len() * repeat);
    for _ in 0..repeat {
        layers.extend_from_slice(&period);
    }
    let stack = Stack { n0, layers, sub: C::new(ns, ks) };

    // The headline point.
    let pt = stack.at(lambda, angle);

    // Spectrum at the chosen angle.
    let mut spec_csv = format!("wavelength_nm,{CSV_TAIL}\n");
    let lam_at = |i: usize| l_min + (l_max - l_min) * i as f64 / (n_l - 1) as f64;
    let spectrum: Vec<Point> = (0..n_l).map(|i| stack.at(lam_at(i), angle)).collect();
    for (i, s) in spectrum.iter().enumerate() {
        csv_row(&mut spec_csv, lam_at(i), s);
    }
    // Angle scan at the chosen wavelength.
    let mut ang_csv = format!("angle_deg,{CSV_TAIL}\n");
    let ang_at = |i: usize| angle_max * i as f64 / (n_a - 1) as f64;
    let scan: Vec<Point> = (0..n_a).map(|i| stack.at(lambda, ang_at(i))).collect();
    for (i, s) in scan.iter().enumerate() {
        csv_row(&mut ang_csv, ang_at(i), s);
    }
    if let Err(e) = std::fs::write(out("spectrum.csv"), &spec_csv).and_then(|_| std::fs::write(out("angle_scan.csv"), &ang_csv)) {
        fail(&format!("cannot write the csv files: {e}"), None);
    }

    // Extremes of the unpolarised reflectance over the band, refined between grid neighbours.
    let arg_by = |pts: &[Point], key: &dyn Fn(&Point) -> f64, want_min: bool| -> usize {
        let mut best = 0;
        for i in 1..pts.len() {
            let (a, b) = (key(&pts[i]), key(&pts[best]));
            if (want_min && a < b) || (!want_min && a > b) {
                best = i;
            }
        }
        best
    };
    let refine = |i: usize, n: usize, x_at: &dyn Fn(usize) -> f64, f: &dyn Fn(f64) -> f64| -> (f64, f64) {
        let (lo, hi) = (x_at(i.saturating_sub(1)), x_at((i + 1).min(n - 1)));
        golden_min(lo, hi, f)
    };
    let i_min = arg_by(&spectrum, &|p: &Point| p.r_avg(), true);
    let i_max = arg_by(&spectrum, &|p: &Point| p.r_avg(), false);
    let (lam_rmin, rmin) = refine(i_min, n_l, &lam_at, &|l| stack.at(l, angle).r_avg());
    let (lam_rmax, neg_rmax) = refine(i_max, n_l, &lam_at, &|l| -stack.at(l, angle).r_avg());
    let rmax = -neg_rmax;
    // Band means by the trapezoid rule on the wavelength grid.
    let mean = |key: &dyn Fn(&Point) -> f64| -> f64 {
        let mut s = 0.0;
        for i in 1..n_l {
            s += 0.5 * (key(&spectrum[i]) + key(&spectrum[i - 1]));
        }
        s / (n_l - 1) as f64
    };
    let (r_mean, t_mean) = (mean(&|p: &Point| p.r_avg()), mean(&|p: &Point| p.t_avg()));
    // Lowest p reflectance over the scan (the Brewster or pseudo-Brewster angle).
    let i_pmin = arg_by(&scan, &|p: &Point| p.p.refl, true);
    let (ang_pmin, rp_min) = refine(i_pmin, n_a, &ang_at, &|a| stack.at(lambda, a).p.refl);

    // Bare-interface angles, closed form, when both media are lossless.
    let brewster = if ks == 0.0 { Some((ns / n0).atan().to_degrees()) } else { None };
    let critical = if ks == 0.0 && ns < n0 { Some((ns / n0).asin().to_degrees()) } else { None };

    let mut warnings: Vec<String> = vec![];
    let energy_ok = pt.passive() && spectrum.iter().all(Point::passive) && scan.iter().all(Point::passive);
    if !energy_ok {
        warnings.push("R + T is above 1 or not a number somewhere in the point, spectrum or angle scan: the result is not to be used".into());
    }
    let alpha = n0 * angle.to_radians().sin();
    if ks == 0.0 && alpha >= ns {
        warnings.push(format!("angle_deg {angle} is at or past the critical angle {:.4} deg: total internal reflection, T = 0", critical.unwrap_or(f64::NAN)));
    }
    let evanescent = stack.layers.iter().filter(|l| l.n.im == 0.0 && alpha >= l.n.re).count();
    if evanescent > 0 {
        warnings.push(format!("{evanescent} lossless layer(s) carry an evanescent wave at angle_deg {angle} (n0 sin(angle) >= n): light tunnels through them"));
    }
    let lossless = ks == 0.0 && stack.layers.iter().all(|l| l.n.im == 0.0);
    let thick = stack.layers.iter().filter(|l| l.d_nm * l.n.re > 50.0 * l_min).count();
    if thick > 0 {
        warnings.push(format!("{thick} layer(s) are more than 50 wavelengths thick optically: this is the coherent result, a real source with finite bandwidth averages the fringes"));
    }

    // The resolved stack, incident side first; a repeated period is listed once.
    let mut table = Map::new();
    let named = req.inputs.get("layers").and_then(Value::as_array);
    for (i, l) in period.iter().enumerate() {
        let name = named.and_then(|a| a[i]["name"].as_str()).map(|s| format!(" {s}")).unwrap_or_default();
        table.insert(
            format!("L{:02}{name}", i + 1),
            json!({"n": l.n.re, "k": l.n.im, "d_nm": l.d_nm, "qwot": finite_json(4.0 * l.n.re * l.d_nm / design)}),
        );
    }
    let total: f64 = stack.layers.iter().map(|l| l.d_nm).sum();

    let (a_s, a_p) = (absorb(pt.s.refl, pt.s.trans), absorb(pt.p.refl, pt.p.trans));
    done(json!({
        "Rs": finite_json(pt.s.refl),
        "Rp": finite_json(pt.p.refl),
        "R_avg": finite_json(pt.r_avg()),
        "Ts": finite_json(pt.s.trans),
        "Tp": finite_json(pt.p.trans),
        "T_avg": finite_json(pt.t_avg()),
        "As": finite_json(a_s),
        "Ap": finite_json(a_p),
        "A_avg": finite_json(absorb(pt.r_avg(), pt.t_avg())),
        "R_plus_Ts": finite_json(pt.s.refl + pt.s.trans),
        "R_plus_Tp": finite_json(pt.p.refl + pt.p.trans),
        "phase_r_s_deg": phase_deg(pt.s.r),
        "phase_r_p_deg": phase_deg(pt.p.r),
        "brewster_bare_deg": brewster.map(finite_json).unwrap_or(Value::Null),
        "critical_angle_deg": critical.map(finite_json).unwrap_or(Value::Null),
        "R_avg_min": finite_json(rmin),
        "wavelength_at_R_min_nm": finite_json(lam_rmin),
        "R_avg_max": finite_json(rmax),
        "wavelength_at_R_max_nm": finite_json(lam_rmax),
        "R_avg_band_mean": finite_json(r_mean),
        "T_avg_band_mean": finite_json(t_mean),
        "Rp_min": finite_json(rp_min),
        "angle_at_Rp_min_deg": finite_json(ang_pmin),
        "layer_count": stack.layers.len(),
        "total_thickness_nm": finite_json(total),
        "lossless": lossless,
        "energy_ok": energy_ok,
        "warnings": warnings,
        "layers": table,
    }));
}
