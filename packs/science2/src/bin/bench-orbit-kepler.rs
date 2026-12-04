#![forbid(unsafe_code)]
#![recursion_limit = "256"]
//! bench-orbit-kepler: two-body (Kepler) orbits about a central body given by its GM.
//!
//! State vector <-> classical elements, period, specific energy, angular momentum, the speeds at
//! periapsis and apoapsis (vis-viva), and propagation in time by Kepler's equation (elliptic and
//! hyperbolic forms; Barker's equation on a parabola). Units: km, s, deg.
//!
//! The orbit is held as (p, e, 1/a) so that one set of formulas covers every conic:
//!   r = p / (1 + e cos nu),  v_perifocal = sqrt(GM/p) (-sin nu, e + cos nu),
//!   v^2 = GM (2/r - 1/a)  (vis-viva),  T = 2 pi sqrt(a^3/GM).
//! Angles follow the usual convention: the node is k x h, the inclination is between h and k, the
//! argument of periapsis runs from the node to the eccentricity vector in the direction of motion.

use bench_protocol::{Request, done, fail, out};
use bench_science::finite_json;
use serde_json::{Value, json};
use std::f64::consts::{PI, TAU};

type V3 = [f64; 3];

/// |e - 1| below this is treated as a parabola (Barker's equation; no semi-major axis).
const PARABOLIC_TOL: f64 = 1e-9;
/// e below this is circular: periapsis is undefined and the anomaly is counted from the node.
const CIRCULAR_TOL: f64 = 1e-11;
/// Node vector shorter than this fraction of h: equatorial, the node is undefined.
const PLANE_TOL: f64 = 1e-11;

fn dot(a: V3, b: V3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross(a: V3, b: V3) -> V3 {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}
fn norm(a: V3) -> f64 {
    dot(a, a).sqrt()
}
/// s a + t b
fn lin(a: V3, s: f64, b: V3, t: f64) -> V3 {
    [a[0] * s + b[0] * t, a[1] * s + b[1] * t, a[2] * s + b[2] * t]
}
/// Into [0, 2 pi).
fn wrap_tau(x: f64) -> f64 {
    let y = x.rem_euclid(TAU);
    if y >= TAU { 0.0 } else { y }
}
/// Into (-pi, pi].
fn wrap_pi(x: f64) -> f64 {
    let y = wrap_tau(x);
    if y > PI { y - TAU } else { y }
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Ellipse,
    Parabola,
    Hyperbola,
}

#[derive(Clone, Copy)]
struct Orbit {
    mu: f64,
    /// Semi-latus rectum h^2/GM, km.
    p: f64,
    e: f64,
    /// 1/a, 1/km: positive on an ellipse, negative on a hyperbola.
    alpha: f64,
    inc: f64,
    raan: f64,
    argp: f64,
    nu: f64,
}

impl Orbit {
    fn kind(&self) -> Kind {
        if (self.e - 1.0).abs() < PARABOLIC_TOL {
            Kind::Parabola
        } else if self.e < 1.0 {
            Kind::Ellipse
        } else {
            Kind::Hyperbola
        }
    }

    /// Position and velocity at true anomaly `nu` (rad), in the frame the elements refer to.
    fn state(&self, nu: f64) -> (V3, V3) {
        let (so, co) = self.raan.sin_cos();
        let (si, ci) = self.inc.sin_cos();
        let (sw, cw) = self.argp.sin_cos();
        let n = [co, so, 0.0];
        let m = [-so * ci, co * ci, si];
        let ph = lin(n, cw, m, sw);
        let qh = lin(n, -sw, m, cw);
        let (sn, cn) = nu.sin_cos();
        let r = self.p / (1.0 + self.e * cn);
        let k = (self.mu / self.p).sqrt();
        (lin(ph, r * cn, qh, r * sn), lin(ph, -k * sn, qh, k * (self.e + cn)))
    }

    /// d(anomaly)/dt: the mean motion (rad/s) on an ellipse or hyperbola; on a parabola the rate
    /// of Barker's W = D + D^3/3 (D = tan(nu/2)), which is 2 sqrt(GM/p^3).
    fn rate(&self) -> f64 {
        match self.kind() {
            Kind::Parabola => 2.0 * (self.mu / self.p.powi(3)).sqrt(),
            _ => (self.mu * self.alpha.abs().powi(3)).sqrt(),
        }
    }

    /// Mean anomaly at true anomaly `nu`: M = E - e sin E, M = e sinh H - H, or Barker's W.
    fn anomaly(&self, nu: f64) -> f64 {
        let nu = wrap_pi(nu);
        let e = self.e;
        match self.kind() {
            Kind::Ellipse => {
                let s = ((1.0 - e) * (1.0 + e)).sqrt();
                let ecc = (s * nu.sin()).atan2(e + nu.cos());
                ecc - e * ecc.sin()
            }
            Kind::Hyperbola => {
                let x = (((e - 1.0) / (e + 1.0)).sqrt() * (0.5 * nu).tan()).clamp(-1.0 + 1e-16, 1.0 - 1e-16);
                let h = 2.0 * x.atanh();
                e * h.sinh() - h
            }
            Kind::Parabola => {
                let d = (0.5 * nu).tan();
                d + d * d * d / 3.0
            }
        }
    }

    /// True anomaly (rad, [0, 2 pi)) at mean anomaly `m`, and the solver's iteration count.
    fn nu_at(&self, m: f64) -> Result<(f64, u32), String> {
        if !m.is_finite() {
            return Err("the propagation time is too long for this orbit (the mean anomaly overflows)".into());
        }
        let e = self.e;
        match self.kind() {
            Kind::Ellipse => {
                let (ecc, it) = kepler_ellipse(wrap_pi(m), e)?;
                let s = ((1.0 - e) * (1.0 + e)).sqrt();
                Ok((wrap_tau((s * ecc.sin()).atan2(ecc.cos() - e)), it))
            }
            Kind::Hyperbola => {
                let (h, it) = kepler_hyperbola(m, e)?;
                Ok((wrap_tau(2.0 * (((e + 1.0) / (e - 1.0)).sqrt() * (0.5 * h).tanh()).atan()), it))
            }
            Kind::Parabola => {
                // D^3 + 3 D - 3 W = 0 has the one real root D = y - 1/y, y^3 = 1.5 W + sqrt(2.25 W^2 + 1).
                let y = (1.5 * m + (2.25 * m * m + 1.0).sqrt()).cbrt();
                Ok((wrap_tau(2.0 * (y - 1.0 / y).atan()), 0))
            }
        }
    }
}

/// Solves E - e sin E = M (M in (-pi, pi], e < 1): Newton kept inside a bracket.
/// f is increasing and the root lies in [M - e, M + e].
fn kepler_ellipse(m: f64, e: f64) -> Result<(f64, u32), String> {
    let f = |x: f64| x - e * x.sin() - m;
    let (mut lo, mut hi) = (m - e, m + e);
    let mut x = (m + e * m.sin()).clamp(lo, hi);
    for it in 1..=200u32 {
        let fx = f(x);
        if fx == 0.0 {
            return Ok((x, it));
        }
        if fx > 0.0 {
            hi = x;
        } else {
            lo = x;
        }
        let d = 1.0 - e * x.cos();
        let mut xn = if d > 1e-300 { x - fx / d } else { 0.5 * (lo + hi) };
        if !(xn >= lo && xn <= hi) {
            xn = 0.5 * (lo + hi);
        }
        if (xn - x).abs() <= 4e-16 * x.abs().max(1.0) {
            return Ok((xn, it));
        }
        x = xn;
    }
    if f(x).abs() < 1e-12 { Ok((x, 200)) } else { Err("Kepler's equation did not converge".into()) }
}

/// Solves e sinh H - H = M (e > 1): f is odd and increasing; for M > 0 the root lies in
/// [asinh(M/e), asinh(M/(e-1))], and Newton from the upper end descends monotonically (f convex).
fn kepler_hyperbola(m: f64, e: f64) -> Result<(f64, u32), String> {
    let ma = m.abs();
    if ma == 0.0 {
        return Ok((0.0, 0));
    }
    let sign = if m < 0.0 { -1.0 } else { 1.0 };
    let f = |x: f64| e * x.sinh() - x - ma;
    let (mut lo, mut hi) = ((ma / e).asinh(), (ma / (e - 1.0)).asinh());
    if !hi.is_finite() || hi > 700.0 {
        return Err("the propagation time is too long for this hyperbola (sinh overflows)".into());
    }
    let mut x = hi;
    for it in 1..=300u32 {
        let fx = f(x);
        if fx == 0.0 {
            return Ok((sign * x, it));
        }
        if fx > 0.0 {
            hi = x;
        } else {
            lo = x;
        }
        let mut xn = x - fx / (e * x.cosh() - 1.0);
        if !(xn >= lo && xn <= hi) {
            xn = 0.5 * (lo + hi);
        }
        if (xn - x).abs() <= 4e-16 * x.abs().max(1.0) {
            return Ok((sign * xn, it));
        }
        x = xn;
    }
    if f(x).abs() < 1e-12 * ma.max(1.0) { Ok((sign * x, 300)) } else { Err("the hyperbolic Kepler equation did not converge".into()) }
}

/// Classical elements from a state vector, with the conventions used where an angle is undefined.
fn elements(mu: f64, r: V3, v: V3) -> Result<(Orbit, Vec<String>), String> {
    let (rm, vm) = (norm(r), norm(v));
    if !(rm.is_finite() && vm.is_finite() && (rm * vm).is_finite() && (vm * vm * rm).is_finite()) {
        return Err("r_km or v_km_s is too large in magnitude: the angular momentum or energy overflows".into());
    }
    if rm == 0.0 {
        return Err("r_km is the zero vector: the position must be away from the centre of the body".into());
    }
    let h = cross(r, v);
    let hm = norm(h);
    if hm == 0.0 || hm <= 1e-12 * rm * vm {
        return Err("r_km and v_km_s are parallel (or v_km_s is zero): a straight-line fall has no orbital plane and no classical elements".into());
    }
    let vxh = cross(v, h);
    let ev = [vxh[0] / mu - r[0] / rm, vxh[1] / mu - r[1] / rm, vxh[2] / mu - r[2] / rm];
    let e = norm(ev);
    let hhat = [h[0] / hm, h[1] / hm, h[2] / hm];
    let nm = h[0].hypot(h[1]);
    let mut notes = vec![];
    let (nhat, raan) = if nm <= PLANE_TOL * hm {
        notes.push("equatorial orbit: the node is undefined; raan_deg is set to 0 and argp_deg is counted from the x axis".to_string());
        ([1.0, 0.0, 0.0], 0.0)
    } else {
        ([-h[1] / nm, h[0] / nm, 0.0], h[0].atan2(-h[1]))
    };
    let mhat = cross(hhat, nhat);
    let (phat, argp) = if e < CIRCULAR_TOL {
        notes.push("circular orbit: periapsis is undefined; argp_deg is set to 0 and true_anomaly_deg is counted from the ascending node (argument of latitude)".to_string());
        (nhat, 0.0)
    } else {
        ([ev[0] / e, ev[1] / e, ev[2] / e], dot(ev, mhat).atan2(dot(ev, nhat)))
    };
    let qhat = cross(hhat, phat);
    let nu = dot(r, qhat).atan2(dot(r, phat));
    Ok((
        Orbit { mu, p: hm * hm / mu, e, alpha: 2.0 / rm - vm * vm / mu, inc: nm.atan2(h[2]), raan: wrap_tau(raan), argp: wrap_tau(argp), nu: wrap_tau(nu) },
        notes,
    ))
}

fn num(req: &Request, k: &str) -> Option<f64> {
    match req.inputs.get(k) {
        None | Some(Value::Null) => None,
        Some(v) => match v.as_f64() {
            Some(x) if x.is_finite() => Some(x),
            _ => fail(&format!("input '{k}' must be a finite number, got {v}"), Some(&format!("write a plain number, e.g. {k}=1.0"))),
        },
    }
}

fn vec3(req: &Request, k: &str) -> Option<V3> {
    let v = match req.inputs.get(k) {
        None | Some(Value::Null) => return None,
        Some(v) => v,
    };
    let xs: Vec<f64> = v.as_array().map(|a| a.iter().filter_map(Value::as_f64).filter(|x| x.is_finite()).collect()).unwrap_or_default();
    if xs.len() != 3 || v.as_array().is_none_or(|a| a.len() != 3) {
        fail(&format!("input '{k}' must be a list of three finite numbers [x, y, z], got {v}"), Some(&format!("e.g. {k}=[7000, 0, 0]")));
    }
    Some([xs[0], xs[1], xs[2]])
}

const SIZE_HINT: &str = "give exactly one of a_km, period_s, h_km2_s or periapsis_altitude_km (with apoapsis_altitude_km, or with e), plus e, i_deg, raan_deg, argp_deg, true_anomaly_deg as needed (each 0 when left out); or give a state r_km=[x,y,z] v_km_s=[vx,vy,vz]";

/// The orbit from element inputs. Any failure names the input and what to write instead.
fn from_elements(req: &Request, mu: f64, rbody: f64) -> Orbit {
    let a_in = num(req, "a_km");
    let t_in = num(req, "period_s");
    let h_in = num(req, "h_km2_s");
    let rp_alt = num(req, "periapsis_altitude_km");
    let ra_alt = num(req, "apoapsis_altitude_km");
    let e_in = num(req, "e");
    if e_in.is_some_and(|e| e < 0.0) {
        fail("e must be 0 or above", Some("0 is a circle, below 1 an ellipse, 1 a parabola, above 1 a hyperbola"));
    }
    let n_size = [a_in, t_in, h_in, rp_alt].iter().filter(|x| x.is_some()).count();
    if n_size == 0 {
        fail(if ra_alt.is_some() { "apoapsis_altitude_km needs periapsis_altitude_km" } else { "no orbit given: the size of the orbit is missing" }, Some(SIZE_HINT));
    }
    if n_size > 1 {
        fail("the size of the orbit is given more than once (a_km, period_s, h_km2_s, periapsis_altitude_km)", Some(SIZE_HINT));
    }
    if ra_alt.is_some() && rp_alt.is_none() {
        fail("apoapsis_altitude_km needs periapsis_altitude_km", Some(SIZE_HINT));
    }
    let e0 = e_in.unwrap_or(0.0);
    let parabola = (e0 - 1.0).abs() < PARABOLIC_TOL;
    // (p, e, 1/a)
    let (p, e, alpha) = if let Some(alt) = rp_alt {
        let rp = rbody + alt;
        if rp <= 0.0 {
            fail(&format!("periapsis_altitude_km = {alt} km puts periapsis at the centre of the body or beyond (radius {rbody} km)"), Some("altitudes are measured above body_radius_km; write an altitude above -body_radius_km"));
        }
        if let Some(alt_a) = ra_alt {
            if e_in.is_some() {
                fail("e was given together with both altitudes: the two altitudes already fix e", Some("leave e out, or give periapsis_altitude_km with e and leave apoapsis_altitude_km out"));
            }
            let ra = rbody + alt_a;
            if ra < rp {
                fail(&format!("apoapsis_altitude_km ({alt_a} km) is below periapsis_altitude_km ({alt} km)"), Some("swap the two altitudes"));
            }
            let e = (ra - rp) / (ra + rp);
            (2.0 * ra * rp / (ra + rp), e, 2.0 / (ra + rp))
        } else {
            (rp * (1.0 + e0), e0, (1.0 - e0) / rp)
        }
    } else if let Some(a) = a_in {
        if parabola {
            fail("a parabola (e = 1) has no finite semi-major axis", Some("give periapsis_altitude_km or h_km2_s with e=1 instead of a_km"));
        }
        if a == 0.0 || (a > 0.0) != (e0 < 1.0) {
            fail(&format!("a_km = {a} km does not fit e = {e0}"), Some("a_km is positive for an ellipse (e < 1) and negative for a hyperbola (e > 1); for a hyperbola you can also give periapsis_altitude_km or h_km2_s with e"));
        }
        (a * (1.0 - e0) * (1.0 + e0), e0, 1.0 / a)
    } else if let Some(t) = t_in {
        if t <= 0.0 || e0 >= 1.0 - PARABOLIC_TOL {
            fail("period_s needs a positive period and a closed orbit (e < 1)", Some("e.g. period_s=86164.09 e=0; for an open orbit give periapsis_altitude_km or h_km2_s with e"));
        }
        let a = (mu * (t / TAU).powi(2)).cbrt();
        (a * (1.0 - e0) * (1.0 + e0), e0, 1.0 / a)
    } else {
        let h = h_in.unwrap_or(0.0);
        if h <= 0.0 {
            fail("h_km2_s (specific angular momentum) must be above 0", Some("e.g. h_km2_s=58310 for a low Earth orbit"));
        }
        let p = h * h / mu;
        (p, e0, (1.0 - e0) * (1.0 + e0) / p)
    };
    if !(p.is_finite() && p > 0.0 && alpha.is_finite()) {
        fail("these elements do not describe an orbit (the semi-latus rectum is not positive and finite)", Some(SIZE_HINT));
    }
    let inc = num(req, "i_deg").unwrap_or(0.0);
    if !(0.0..=180.0).contains(&inc) {
        fail(&format!("i_deg must be between 0 and 180 deg, got {inc}"), Some("0 is prograde equatorial, 90 polar, 180 retrograde equatorial"));
    }
    let ang = |k: &str| wrap_tau(num(req, k).unwrap_or(0.0).to_radians());
    let o = Orbit { mu, p, e, alpha, inc: inc.to_radians(), raan: ang("raan_deg"), argp: ang("argp_deg"), nu: ang("true_anomaly_deg") };
    if o.kind() != Kind::Ellipse && 1.0 + e * o.nu.cos() <= 1e-9 {
        let lim = if o.kind() == Kind::Parabola { 180.0 } else { (-1.0 / e).acos().to_degrees() };
        fail(
            &format!("true_anomaly_deg = {} deg is not on this open orbit: it must stay inside +/-{lim:.6} deg", wrap_pi(o.nu).to_degrees()),
            Some("an open orbit (e >= 1) only exists for |true anomaly| below acos(-1/e); write a smaller angle"),
        );
    }
    o
}

fn vj(a: V3) -> Value {
    json!([finite_json(a[0]), finite_json(a[1]), finite_json(a[2])])
}
fn opt(x: Option<f64>) -> Value {
    x.map(finite_json).unwrap_or(Value::Null)
}

fn main() {
    let req = Request::read();
    let mu = num(&req, "gm_km3_s2").unwrap_or(398600.4418);
    if mu <= 0.0 {
        fail("gm_km3_s2 must be above 0", Some("the default is the Earth, 398600.4418 km^3/s^2; for another body write its GM in km^3/s^2"));
    }
    let rbody = num(&req, "body_radius_km").unwrap_or(6378.137);
    if rbody < 0.0 {
        fail("body_radius_km must be 0 or above", Some("the default is the Earth's equatorial radius, 6378.137 km; 0 measures altitudes from the centre"));
    }
    let samples = num(&req, "samples").unwrap_or(361.0);
    if samples.fract() != 0.0 || !(2.0..=20001.0).contains(&samples) {
        fail(&format!("samples must be a whole number from 2 to 20001, got {samples}"), Some("e.g. samples=361"));
    }
    let samples = samples as usize;

    const ELEM: [&str; 10] = ["a_km", "period_s", "h_km2_s", "periapsis_altitude_km", "apoapsis_altitude_km", "e", "i_deg", "raan_deg", "argp_deg", "true_anomaly_deg"];
    let given: Vec<&str> = ELEM.iter().copied().filter(|k| req.inputs.get(*k).is_some_and(|v| !v.is_null())).collect();
    let mut notes: Vec<String> = vec![];
    let (o, r0, v0, mode) = match (vec3(&req, "r_km"), vec3(&req, "v_km_s")) {
        (Some(r), Some(v)) => {
            if !given.is_empty() {
                fail(&format!("a state (r_km, v_km_s) was given together with elements ({})", given.join(", ")), Some("give either r_km and v_km_s, or the elements, not both"));
            }
            let (o, n) = elements(mu, r, v).unwrap_or_else(|e| {
                let hint = if e.contains("too large") { "check the units: position in km, velocity in km/s" } else { "write a non-zero position and a velocity that is not along it, e.g. r_km=[7000,0,0] v_km_s=[0,7.5,0]" };
                fail(&e, Some(hint))
            });
            notes = n;
            (o, r, v, "state")
        }
        (None, None) => {
            let o = from_elements(&req, mu, rbody);
            let (r, v) = o.state(o.nu);
            if o.e < CIRCULAR_TOL {
                notes.push("circular orbit: periapsis is undefined; argp_deg and true_anomaly_deg are reported as given, only their sum (the argument of latitude) is physical".to_string());
            }
            (o, r, v, "elements")
        }
        _ => fail("r_km and v_km_s must be given together", Some("e.g. r_km=[7000,0,0] v_km_s=[0,7.5,0]")),
    };

    let kind = o.kind();
    let kind_name = match kind {
        Kind::Ellipse if o.e < CIRCULAR_TOL => "circular",
        Kind::Ellipse => "elliptic",
        Kind::Parabola => "parabolic",
        Kind::Hyperbola => "hyperbolic",
    };
    let (rm, vm) = (norm(r0), norm(v0));
    let energy0 = 0.5 * vm * vm - mu / rm;
    let h0 = cross(r0, v0);
    let hm = norm(h0);
    let a = (kind != Kind::Parabola).then(|| 1.0 / o.alpha);
    let rp = o.p / (1.0 + o.e);
    let ra = (kind == Kind::Ellipse).then(|| 2.0 / o.alpha - rp);
    let period = (kind == Kind::Ellipse).then(|| TAU / (mu * o.alpha.powi(3)).sqrt());
    if !(rm.is_finite() && rm > 0.0 && vm.is_finite() && hm.is_finite() && hm > 0.0 && energy0.is_finite())
        || period.is_some_and(|t| !(t.is_finite() && t > 0.0))
        || !o.rate().is_finite()
    {
        fail(
            "this orbit is outside what double precision can hold (a radius, speed, period or angular momentum under- or overflows)",
            Some("check the units: lengths in km, GM in km^3/s^2, speeds in km/s"),
        );
    }
    // vis-viva: v^2 = GM (2/r - 1/a)
    let vis_viva = |r: f64| (mu * (2.0 / r - o.alpha)).max(0.0).sqrt();

    // Propagation by Kepler's equation.
    let dt_s = num(&req, "dt_s").unwrap_or(0.0);
    let periods = num(&req, "propagate_periods").unwrap_or(0.0);
    let dt = match (periods != 0.0, period) {
        (true, Some(t)) => dt_s + periods * t,
        (true, None) => fail(&format!("propagate_periods needs a closed orbit (e < 1); this orbit is {kind_name} (e = {})", o.e), Some("give the time as dt_s instead")),
        _ => dt_s,
    };
    let rate = o.rate();
    let m0 = o.anomaly(o.nu);
    let m1 = m0 + rate * dt;
    // Past about 1e12 rad of mean anomaly a double keeps the phase to 1e-4 rad or worse.
    if kind == Kind::Ellipse && !((rate * dt).abs() < 1e12) {
        fail(
            &format!("dt = {dt:e} s is {:e} orbits: the phase along the orbit cannot be held to useful accuracy that far", rate * dt / TAU),
            Some("write a shorter dt_s (below about 1e11 orbital periods)"),
        );
    }
    let (nu1, iterations) = if dt == 0.0 { (o.nu, 0) } else { o.nu_at(m1).unwrap_or_else(|e| fail(&e, Some("write a shorter dt_s"))) };
    // Far out on an open orbit 1 + e cos(nu) cancels: r = p / that loses its digits.
    if kind != Kind::Ellipse && dt != 0.0 && 1.0 + o.e * nu1.cos() < 1e-7 {
        fail(
            "the propagated point is more than 1e7 semi-latus recta out along the asymptote: its position loses digits in double precision",
            Some("write a shorter dt_s; that far out the path is the straight asymptote at the hyperbolic excess speed (v_infinity_km_s)"),
        );
    }
    let (r1, v1) = if dt == 0.0 { (r0, v0) } else { o.state(nu1) };
    let (r1m, v1m) = (norm(r1), norm(v1));
    let energy1 = 0.5 * v1m * v1m - mu / r1m;
    let h1 = cross(r1, v1);
    let dh = [h1[0] - h0[0], h1[1] - h0[1], h1[2] - h0[2]];
    let dr = [r1[0] - r0[0], r1[1] - r0[1], r1[2] - r0[2]];
    let dv = [v1[0] - v0[0], v1[1] - v0[1], v1[2] - v0[2]];

    // state -> elements -> state, as a relative error (0 for an exact pair of transforms).
    let roundtrip = elements(mu, r0, v0).ok().map(|(o2, _)| {
        let (r2, v2) = o2.state(o2.nu);
        let d1 = norm([r2[0] - r0[0], r2[1] - r0[1], r2[2] - r0[2]]) / rm;
        let d2 = norm([v2[0] - v0[0], v2[1] - v0[1], v2[2] - v0[2]]) / vm;
        d1.max(d2)
    });

    let (mean0, mean1) = match kind {
        Kind::Ellipse => (Some(wrap_tau(m0).to_degrees()), Some(wrap_tau(m1).to_degrees())),
        Kind::Hyperbola => (Some(m0.to_degrees()), Some(m1.to_degrees())),
        Kind::Parabola => (None, None),
    };
    let since_periapsis = if kind == Kind::Ellipse { wrap_tau(m0) / rate } else { m0 / rate };

    let mut warnings: Vec<String> = vec![];
    let clears = rp > rbody;
    if !clears {
        warnings.push(format!("periapsis is {:.3} km below the surface (periapsis radius {:.3} km, body radius {:.3} km): the orbit meets the body", rbody - rp, rp, rbody));
    }
    if kind != Kind::Parabola && (o.e - 1.0).abs() < 1e-4 {
        warnings.push("near-parabolic orbit (|e - 1| < 1e-4): the semi-major axis and Kepler's equation lose digits here; read the propagated state as approximate".to_string());
    }

    // The orbit track. Closed orbit: one period from the epoch, evenly in time (Kepler's equation
    // at every row). Open orbit: evenly in true anomaly about periapsis, time from the anomaly.
    let mut csv = String::from("t_s,true_anomaly_deg,x_km,y_km,z_km,vx_km_s,vy_km_s,vz_km_s,r_km,speed_km_s\n");
    let mut rows = 0usize;
    let nu_max = {
        let lim = if kind == Kind::Hyperbola { (-1.0 / o.e).acos() } else { PI };
        (0.9 * lim).min(150f64.to_radians()).max(wrap_pi(o.nu).abs()).max(wrap_pi(nu1).abs())
    };
    for k in 0..samples {
        let f = k as f64 / (samples - 1) as f64;
        let (t, nu) = match period {
            Some(tp) => match o.nu_at(m0 + TAU * f) {
                Ok((nu, _)) => (tp * f, nu),
                Err(_) => continue,
            },
            None => {
                let nu = -nu_max + 2.0 * nu_max * f;
                ((o.anomaly(nu) - m0) / rate, nu)
            }
        };
        let (r, v) = o.state(nu);
        let row = [t, wrap_tau(nu).to_degrees(), r[0], r[1], r[2], v[0], v[1], v[2], norm(r), norm(v)];
        if row.iter().all(|x| x.is_finite()) {
            csv.push_str(&row.iter().map(|x| format!("{x}")).collect::<Vec<_>>().join(","));
            csv.push('\n');
            rows += 1;
        }
    }
    if let Err(e) = std::fs::write(out("orbit.csv"), csv) {
        fail(&format!("cannot write out/orbit.csv: {e}"), None);
    }

    let energy_scale = energy0.abs().max(1e-9 * mu / rm);
    done(json!({
        "mode": mode,
        "orbit_type": kind_name,
        "gm_km3_s2": mu,
        "body_radius_km": rbody,
        "a_km": opt(a),
        "p_km": finite_json(o.p),
        "e": finite_json(o.e),
        "i_deg": finite_json(o.inc.to_degrees()),
        "raan_deg": finite_json(o.raan.to_degrees()),
        "argp_deg": finite_json(o.argp.to_degrees()),
        "true_anomaly_deg": finite_json(o.nu.to_degrees()),
        "mean_anomaly_deg": opt(mean0),
        "time_since_periapsis_s": finite_json(since_periapsis),
        "period_s": opt(period),
        "mean_motion_rad_s": opt((kind != Kind::Parabola).then_some(rate)),
        "specific_energy_km2_s2": finite_json(energy0),
        "h_km2_s": finite_json(hm),
        "periapsis_radius_km": finite_json(rp),
        "apoapsis_radius_km": opt(ra),
        "periapsis_altitude_km": finite_json(rp - rbody),
        "apoapsis_altitude_km": opt(ra.map(|x| x - rbody)),
        "v_periapsis_km_s": finite_json(vis_viva(rp)),
        "v_apoapsis_km_s": opt(ra.map(vis_viva)),
        "v_infinity_km_s": opt((kind == Kind::Hyperbola).then(|| (-mu * o.alpha).sqrt())),
        "turn_angle_deg": opt((kind == Kind::Hyperbola).then(|| 2.0 * (1.0 / o.e).asin().to_degrees())),
        "r_km": vj(r0),
        "v_km_s": vj(v0),
        "r_mag_km": finite_json(rm),
        "v_mag_km_s": finite_json(vm),
        "altitude_km": finite_json(rm - rbody),
        "v_circular_km_s": finite_json((mu / rm).sqrt()),
        "v_escape_km_s": finite_json((2.0 * mu / rm).sqrt()),
        "dt_s": finite_json(dt),
        "r_end_km": vj(r1),
        "v_end_km_s": vj(v1),
        "r_end_mag_km": finite_json(r1m),
        "v_end_mag_km_s": finite_json(v1m),
        "altitude_end_km": finite_json(r1m - rbody),
        "true_anomaly_end_deg": finite_json(nu1.to_degrees()),
        "mean_anomaly_end_deg": opt(mean1),
        "position_change_km": finite_json(norm(dr)),
        "velocity_change_km_s": finite_json(norm(dv)),
        "energy_rel_change": finite_json((energy1 - energy0).abs() / energy_scale),
        "h_rel_change": finite_json(norm(dh) / hm),
        "roundtrip_rel_error": opt(roundtrip),
        "kepler_iterations": iterations,
        "clears_body": clears,
        "warnings": warnings,
        "conventions": notes,
        "orbit_csv_rows": rows,
    }));
}
