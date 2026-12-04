#![forbid(unsafe_code)]
#![recursion_limit = "256"]
//! Real-gas equations of state from the critical point: ideal, van der Waals, Redlich-Kwong (1949)
//! and Peng-Robinson (1976), all written as one cubic
//!
//!   P = R T / (V - b) - a(T) / ((V + d1 b)(V + d2 b))
//!
//! with (d1, d2) = (0, 0), (1, 0) and (1 + sqrt 2, 1 - sqrt 2). The numbers Omega_a, Omega_b and Zc
//! of each model are computed here from the critical conditions (dP/dV = d2P/dV2 = 0 at Tc, Pc),
//! not copied. The substance (Tc, Pc, acentric factor) is an input.

use bench_protocol::{Request, done, fail, out};
use bench_science::finite_json;
use serde_json::{Value, json};
use std::fmt::Write as _;

/// Boltzmann constant, J/K: SI defining constant (exact, CODATA 2018).
const K_B: f64 = 1.380649e-23;
/// Avogadro constant, 1/mol: SI defining constant (exact, CODATA 2018).
const N_A: f64 = 6.02214076e23;

/// The Peng-Robinson (1976) correlation kappa(omega) = k0 + k1 omega - k2 omega^2: it is part of
/// the definition of that equation of state. The input `kappa` replaces it.
const PR_KAPPA: [f64; 3] = [0.37464, 1.54226, 0.26992];

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Ideal,
    Vdw,
    Rk,
    Pr,
}

/// One cubic equation of state at one temperature.
#[derive(Clone, Copy)]
struct Eos {
    r: f64,
    a: f64,
    b: f64,
    d1: f64,
    d2: f64,
}

impl Eos {
    fn pressure(&self, t: f64, v: f64) -> f64 {
        self.r * t / (v - self.b) - self.a / ((v + self.d1 * self.b) * (v + self.d2 * self.b))
    }
    fn dp_dv(&self, t: f64, v: f64) -> f64 {
        let d = (v + self.d1 * self.b) * (v + self.d2 * self.b);
        let dd = 2.0 * v + (self.d1 + self.d2) * self.b;
        -self.r * t / (v - self.b).powi(2) + self.a * dd / (d * d)
    }
    fn d2p_dv2(&self, t: f64, v: f64) -> f64 {
        let d = (v + self.d1 * self.b) * (v + self.d2 * self.b);
        let dd = 2.0 * v + (self.d1 + self.d2) * self.b;
        2.0 * self.r * t / (v - self.b).powi(3) + self.a * (2.0 / (d * d) - 2.0 * dd * dd / (d * d * d))
    }
    /// Dimensionless A = a P / (R T)^2 and B = b P / (R T).
    fn ab(&self, t: f64, p: f64) -> (f64, f64) {
        let rt = self.r * t;
        (self.a * p / (rt * rt), self.b * p / rt)
    }
    /// Coefficients of Z^3 + c2 Z^2 + c1 Z + c0 = 0.
    fn coefficients(&self, t: f64, p: f64) -> [f64; 3] {
        let (a, b) = self.ab(t, p);
        let s = self.d1 + self.d2;
        let q = self.d1 * self.d2;
        [(s - 1.0) * b - 1.0, a + q * b * b - s * b * (b + 1.0), -(a * b + q * b * b * (b + 1.0))]
    }
    /// ln of the fugacity coefficient of the root z.
    fn ln_phi(&self, t: f64, p: f64, z: f64) -> f64 {
        let (a, b) = self.ab(t, p);
        let attract = if self.d1 == self.d2 {
            a / (z + self.d1 * b)
        } else {
            let dd = self.d1 - self.d2;
            a / (b * dd) * (dd * b / (z + self.d2 * b)).ln_1p()
        };
        z - 1.0 - (z - 1.0 - b).ln_1p() - attract
    }
    /// The real roots with V > b, ascending, each polished by Newton steps.
    fn roots(&self, t: f64, p: f64) -> Vec<f64> {
        let c = self.coefficients(t, p);
        let (_, b) = self.ab(t, p);
        let (re, im) = cubic(c);
        let mut v: Vec<f64> = (0..3).filter(|&i| im[i] == 0.0).map(|i| polish(c, re[i])).filter(|&z| z > b * (1.0 + 1e-12)).collect();
        v.sort_by(|x, y| x.total_cmp(y));
        v
    }
}

fn poly(c: [f64; 3], z: f64) -> f64 {
    ((z + c[2 - 2]) * z + c[1]) * z + c[2]
}

/// Roots of z^3 + c[0] z^2 + c[1] z + c[2] = 0 as (real parts, imaginary parts). Trigonometric
/// form for three real roots, Cardano's for one.
fn cubic(c: [f64; 3]) -> ([f64; 3], [f64; 3]) {
    let (c2, c1, c0) = (c[0], c[1], c[2]);
    let shift = -c2 / 3.0;
    let p = c1 - c2 * c2 / 3.0;
    let q = 2.0 * c2 * c2 * c2 / 27.0 - c2 * c1 / 3.0 + c0;
    let disc = q * q / 4.0 + p * p * p / 27.0;
    if disc > 0.0 {
        let s = disc.sqrt();
        let u = if q > 0.0 { (-q / 2.0 - s).cbrt() } else { (-q / 2.0 + s).cbrt() };
        let v = if u != 0.0 { -p / (3.0 * u) } else { 0.0 };
        let half = -(u + v) / 2.0 + shift;
        let imag = 3f64.sqrt() / 2.0 * (u - v).abs();
        ([u + v + shift, half, half], [0.0, imag, -imag])
    } else if p == 0.0 {
        ([shift; 3], [0.0; 3])
    } else {
        let m = 2.0 * (-p / 3.0).sqrt();
        let arg = (3.0 * q / (p * m)).clamp(-1.0, 1.0);
        let th = arg.acos() / 3.0;
        let k = 2.0 * std::f64::consts::PI / 3.0;
        ([m * th.cos() + shift, m * (th - k).cos() + shift, m * (th - 2.0 * k).cos() + shift], [0.0; 3])
    }
}

/// Newton steps on the cubic, kept only while they lower the residual.
fn polish(c: [f64; 3], mut z: f64) -> f64 {
    let mut f = poly(c, z);
    for _ in 0..40 {
        let d = (3.0 * z + 2.0 * c[0]) * z + c[1];
        if d == 0.0 || f == 0.0 {
            break;
        }
        let zn = z - f / d;
        let fnew = poly(c, zn);
        if !fnew.is_finite() || fnew.abs() >= f.abs() {
            break;
        }
        z = zn;
        f = fnew;
    }
    z
}

struct Saturation {
    p: f64,
    zl: f64,
    zv: f64,
    spin_min: f64,
    spin_max: f64,
    gap: f64,
}

/// Root of f on [lo, hi] by bisection; f(lo) and f(hi) must differ in sign.
fn bisect(mut lo: f64, mut hi: f64, f: impl Fn(f64) -> f64) -> Option<f64> {
    let (flo, fhi) = (f(lo), f(hi));
    if !(flo.is_finite() && fhi.is_finite()) || flo.signum() == fhi.signum() {
        return None;
    }
    for _ in 0..300 {
        let mid = 0.5 * (lo + hi);
        if mid <= lo || mid >= hi {
            break;
        }
        if f(mid).signum() == flo.signum() { lo = mid } else { hi = mid }
    }
    Some(0.5 * (lo + hi))
}

/// Saturation pressure at t < Tc: the pressure at which the liquid and the vapour root have the
/// same fugacity. It lies between the two spinodal pressures (the local minimum and maximum of
/// the isotherm), and ln(phi_L) - ln(phi_V) falls steadily with pressure there.
fn saturation(e: &Eos, t: f64, vc: f64) -> Result<Saturation, String> {
    let slope = |v: f64| e.dp_dv(t, v);
    if slope(vc) <= 0.0 {
        return Err("the isotherm has no van der Waals loop at this temperature".into());
    }
    let v_liq = bisect(e.b * (1.0 + 1e-9), vc, slope).ok_or("liquid spinodal not found")?;
    let mut far = 2.0 * vc;
    let mut tries = 0;
    while slope(far) > 0.0 {
        far *= 2.0;
        tries += 1;
        if tries > 400 {
            return Err("vapour spinodal not found".into());
        }
    }
    let v_vap = bisect(vc, far, slope).ok_or("vapour spinodal not found")?;
    let spin_min = e.pressure(t, v_liq);
    let spin_max = e.pressure(t, v_vap);
    if !(spin_max > 0.0) {
        return Err("the spinodal maximum is not a positive pressure".into());
    }
    let pair = |p: f64| -> Option<(f64, f64, f64)> {
        let r = e.roots(t, p);
        if r.len() < 3 {
            return None;
        }
        let (zl, zv) = (r[0], r[r.len() - 1]);
        let g = e.ln_phi(t, p, zl) - e.ln_phi(t, p, zv);
        g.is_finite().then_some((zl, zv, g))
    };
    // Ends just inside the range where the cubic has three roots.
    let floor = if spin_min > 0.0 { spin_min } else { 0.0 };
    let mut lo = None;
    for eps in [1e-12, 1e-9, 1e-6, 1e-3] {
        let p = if floor > 0.0 { floor + eps * (spin_max - floor) } else { spin_max * eps };
        if let Some((_, _, g)) = pair(p) {
            if g > 0.0 {
                lo = Some(p);
                break;
            }
        }
    }
    let mut hi = None;
    for eps in [1e-12, 1e-9, 1e-6, 1e-3] {
        let p = spin_max - eps * (spin_max - floor);
        if let Some((_, _, g)) = pair(p) {
            if g < 0.0 {
                hi = Some(p);
                break;
            }
        }
    }
    let (Some(mut lo), Some(mut hi)) = (lo, hi) else {
        return Err("no pressure bracket with equal fugacity (below 1e-12 of the spinodal maximum the saturation pressure is not resolved)".into());
    };
    for _ in 0..400 {
        let mid = (lo * hi).sqrt();
        if mid <= lo || mid >= hi {
            break;
        }
        match pair(mid) {
            Some((_, _, g)) if g > 0.0 => lo = mid,
            Some(_) => hi = mid,
            None => return Err("the cubic lost a root inside the bracket".into()),
        }
    }
    let mut p = (lo * hi).sqrt();
    // Newton on g(P): dg/dP = (Z_L - Z_V) / P.
    for _ in 0..3 {
        let Some((zl, zv, g)) = pair(p) else { break };
        let pn = p - g * p / (zl - zv);
        if !(pn >= lo && pn <= hi) {
            break;
        }
        p = pn;
    }
    let (zl, zv, gap) = pair(p).ok_or("the cubic lost a root at the saturation pressure")?;
    Ok(Saturation { p, zl, zv, spin_min, spin_max, gap })
}

fn num(req: &Request, key: &str) -> Option<f64> {
    match req.inputs.get(key) {
        None | Some(Value::Null) => None,
        Some(v) => match v.as_f64() {
            Some(x) if x.is_finite() => Some(x),
            _ => fail(&format!("'{key}' must be a finite number, got {v}"), Some(&format!("write {key}=<number>"))),
        },
    }
}

fn main() {
    let req = Request::read();
    let r = K_B * N_A;
    let name = match req.inputs.get("eos") {
        None | Some(Value::Null) => "peng_robinson",
        Some(Value::String(s)) => s.as_str(),
        Some(v) => fail(&format!("eos must be a name in quotes, got {v}"), Some("write eos='\"peng_robinson\"'")),
    };
    let kind = match name {
        "ideal" => Kind::Ideal,
        "van_der_waals" => Kind::Vdw,
        "redlich_kwong" => Kind::Rk,
        "peng_robinson" => Kind::Pr,
        other => fail(&format!("unknown eos '{other}'"), Some("use eos=\"ideal\", \"van_der_waals\", \"redlich_kwong\" or \"peng_robinson\"")),
    };
    let t = num(&req, "T_K").unwrap_or(300.0);
    let p = num(&req, "P_Pa").unwrap_or(101_325.0);
    if t <= 0.0 {
        fail(&format!("T_K = {t} K is not above absolute zero"), Some("give the temperature in kelvin, e.g. T_K=300"));
    }
    if p <= 0.0 {
        fail(&format!("P_Pa = {p} Pa is not a positive absolute pressure"), Some("give the absolute pressure in pascal, e.g. P_Pa=101325"));
    }
    let n_iso = match req.inputs.get("isotherm_points") {
        None | Some(Value::Null) => 200,
        Some(v) => match v.as_u64() {
            Some(n) if (10..=5000).contains(&n) => n as usize,
            _ => fail(&format!("isotherm_points must be a whole number from 10 to 5000, got {v}"), Some("write isotherm_points=200")),
        },
    };
    let mut warnings: Vec<String> = vec![];

    if kind == Kind::Ideal {
        let v = r * t / p;
        let lo = 0.1 * v;
        let hi = 10.0 * v;
        let mut csv = String::from("V_L_per_mol,P_Pa,Z,P_ideal_Pa,P_coexistence_Pa\n");
        for i in 0..n_iso {
            let vi = lo * (hi / lo).powf(i as f64 / (n_iso - 1) as f64);
            let pi = r * t / vi;
            let _ = writeln!(csv, "{:.9e},{:.9e},1,{:.9e},{:.9e}", vi * 1e3, pi, pi, pi);
        }
        if let Err(e) = std::fs::write(out("isotherm.csv"), csv) {
            fail(&format!("cannot write out/isotherm.csv: {e}"), None);
        }
        done(json!({
            "eos": name,
            "R_J_per_mol_K": r,
            "T_K": t,
            "P_Pa": p,
            "Z": 1.0,
            "phase": "ideal gas",
            "real_root_count": 1,
            "molar_volume_m3_per_mol": finite_json(v),
            "molar_volume_L_per_mol": finite_json(v * 1e3),
            "density_mol_per_m3": finite_json(1.0 / v),
            "ln_fugacity_coefficient": 0.0,
            "fugacity_coefficient": 1.0,
            "fugacity_Pa": p,
            "second_virial_m3_per_mol": 0.0,
            "saturation_pressure_Pa": Value::Null,
            "saturation_V_liquid_L_per_mol": Value::Null,
            "saturation_V_vapor_L_per_mol": Value::Null,
            "Zc": Value::Null,
            "isotherm_csv": "isotherm.csv",
            "isotherm_points": n_iso,
            "all_ok": true,
            "warnings": warnings,
        }));
    }

    let (Some(tc), Some(pc)) = (num(&req, "Tc_K"), num(&req, "Pc_Pa")) else {
        fail(
            &format!("eos \"{name}\" needs the critical point of the substance: Tc_K and Pc_Pa"),
            Some("add Tc_K=<critical temperature, K> Pc_Pa=<critical pressure, Pa> (and omega=<acentric factor> for peng_robinson), or use eos=\"ideal\""),
        );
    };
    if tc <= 0.0 {
        fail(&format!("Tc_K = {tc} K is not a positive temperature"), Some("give the critical temperature in kelvin, e.g. Tc_K=304.13"));
    }
    if pc <= 0.0 {
        fail(&format!("Pc_Pa = {pc} Pa is not a positive pressure"), Some("give the critical pressure in pascal, e.g. Pc_Pa=7.3773e6"));
    }
    let omega = num(&req, "omega").unwrap_or(0.0);
    let tr = t / tc;

    // The model: Omega_a, Omega_b, the two pole offsets and alpha(T).
    let (oa, ob, d1, d2, alpha, kappa) = match kind {
        Kind::Vdw => (27.0 / 64.0, 1.0 / 8.0, 0.0, 0.0, 1.0, None),
        Kind::Rk => {
            let c = 2f64.cbrt() - 1.0;
            (1.0 / (9.0 * c), c / 3.0, 1.0, 0.0, 1.0 / tr.sqrt(), None)
        }
        _ => {
            // eta = b / Vc from the critical conditions of the Peng-Robinson form.
            let s8 = 8f64.sqrt();
            let eta = 1.0 / (1.0 + (4.0 - s8).cbrt() + (4.0 + s8).cbrt());
            let kappa = num(&req, "kappa").unwrap_or(PR_KAPPA[0] + PR_KAPPA[1] * omega - PR_KAPPA[2] * omega * omega);
            let root = 1.0 + kappa * (1.0 - tr.sqrt());
            if root <= 0.0 {
                warnings.push(format!("T/Tc = {tr:.3} is beyond the range of the Peng-Robinson alpha function (1 + kappa (1 - sqrt(T/Tc)) is not positive)"));
            }
            ((8.0 + 40.0 * eta) / (49.0 - 37.0 * eta), eta / (3.0 + eta), 1.0 + 2f64.sqrt(), 1.0 - 2f64.sqrt(), root * root, Some(kappa))
        }
    };
    let b = ob * r * tc / pc;
    let a_c = oa * r * r * tc * tc / pc;
    let e = Eos { r, a: a_c * alpha, b, d1, d2 };
    let e_crit = Eos { a: a_c, ..e };
    let zc = (1.0 - (d1 + d2 - 1.0) * ob) / 3.0;
    let vc = zc * r * tc / pc;

    // The state point.
    let (aa, bb) = e.ab(t, p);
    let coef = e.coefficients(t, p);
    let (re, im) = cubic(coef);
    let mean = (re[0] + re[1] + re[2]) / 3.0;
    let spread = (0..3).map(|i| (re[i] - mean).hypot(im[i])).fold(0.0, f64::max);
    let roots = e.roots(t, p);
    if roots.is_empty() {
        fail(
            "the cubic has no root with V > b at this temperature and pressure",
            Some("check Tc_K, Pc_Pa and omega (kappa): the attraction term a(T) must be positive and finite"),
        );
    }
    let residual = roots.iter().map(|&z| poly(coef, z).abs()).fold(0.0, f64::max);
    let (zl, zv) = (roots[0], roots[roots.len() - 1]);
    let two = roots.len() >= 2 && zv > zl;
    let (lpl, lpv) = (e.ln_phi(t, p, zl), e.ln_phi(t, p, zv));
    let (z, ln_phi, phase) = if two {
        if lpl < lpv { (zl, lpl, "liquid (vapour root is metastable)") } else { (zv, lpv, "vapour (liquid root is metastable)") }
    } else if tr >= 1.0 {
        (zv, lpv, if p > pc { "supercritical fluid" } else { "gas (above the critical temperature)" })
    } else if zv * r * t / p < vc {
        (zv, lpv, "liquid")
    } else {
        (zv, lpv, "vapour")
    };
    let v = z * r * t / p;
    if residual > 1e-10 {
        warnings.push(format!("cubic residual {residual:.2e} is above 1e-10"));
    }

    // Second virial coefficient: the closed form, and the low-pressure slope of the solved Z.
    let b2 = b - e.a / (r * t);
    let p_low = 1e-8 * r * t / b2.abs().max(1e-3 * b);
    let b2_from_z = e.roots(t, p_low).last().map(|&z_low| (z_low - 1.0) * r * t / p_low);

    // Saturation by equal fugacity.
    let sat = if tr < 1.0 {
        match saturation(&e, t, vc) {
            Ok(s) => Some(s),
            Err(why) => {
                warnings.push(format!("saturation pressure not found: {why}"));
                None
            }
        }
    } else {
        None
    };
    if tr < 1.0 && tr > 0.999 {
        warnings.push("within 0.1 % of the critical temperature the two roots merge: saturation figures lose digits".into());
    }

    // Isotherm at T: log-spaced volumes from just above b to well into the gas.
    let v_lo = 1.05 * b;
    let v_hi = (30.0 * vc).max(2.0 * zv * r * t / p).max(sat.as_ref().map_or(0.0, |s| 2.0 * s.zv * r * t / s.p));
    let mut csv = String::from("V_L_per_mol,P_Pa,Z,P_ideal_Pa,P_coexistence_Pa\n");
    let (sat_vl, sat_vv) = sat.as_ref().map_or((0.0, 0.0), |s| (s.zl * r * t / s.p, s.zv * r * t / s.p));
    for i in 0..n_iso {
        let vi = v_lo * (v_hi / v_lo).powf(i as f64 / (n_iso - 1) as f64);
        let pi = e.pressure(t, vi);
        let flat = match &sat {
            Some(s) if vi > sat_vl && vi < sat_vv => s.p,
            _ => pi,
        };
        let _ = writeln!(csv, "{:.9e},{:.9e},{:.9e},{:.9e},{:.9e}", vi * 1e3, pi, pi * vi / (r * t), r * t / vi, flat);
    }
    if let Err(err) = std::fs::write(out("isotherm.csv"), csv) {
        fail(&format!("cannot write out/isotherm.csv: {err}"), None);
    }

    // Vapour-pressure curve from 0.45 Tc to 0.995 Tc (a(T) is rebuilt at every temperature).
    let mut curve = String::from("T_K,T_over_Tc,P_sat_Pa,V_liquid_L_per_mol,V_vapor_L_per_mol\n");
    let mut curve_rows = 0;
    let n_curve = 56;
    for i in 0..n_curve {
        let tri = 0.45 + (0.995 - 0.45) * i as f64 / (n_curve - 1) as f64;
        let ti = tri * tc;
        let alpha_i = match kind {
            Kind::Rk => 1.0 / tri.sqrt(),
            Kind::Pr => (1.0 + kappa.unwrap_or(0.0) * (1.0 - tri.sqrt())).powi(2),
            _ => 1.0,
        };
        let ei = Eos { a: a_c * alpha_i, ..e };
        if let Ok(s) = saturation(&ei, ti, vc) {
            let _ = writeln!(curve, "{:.6},{:.6},{:.9e},{:.9e},{:.9e}", ti, tri, s.p, s.zl * r * ti / s.p * 1e3, s.zv * r * ti / s.p * 1e3);
            curve_rows += 1;
        }
    }
    if let Err(err) = std::fs::write(out("saturation_curve.csv"), curve) {
        fail(&format!("cannot write out/saturation_curve.csv: {err}"), None);
    }

    let opt = |x: Option<f64>| x.map_or(Value::Null, finite_json);
    let all_ok = warnings.is_empty();
    done(json!({
        "eos": name,
        "R_J_per_mol_K": r,
        "T_K": t,
        "P_Pa": p,
        "reduced_temperature": finite_json(tr),
        "reduced_pressure": finite_json(p / pc),
        "omega_a": oa,
        "omega_b": ob,
        "alpha": finite_json(alpha),
        "kappa": opt(kappa),
        "a_Pa_m6_per_mol2": finite_json(e.a),
        "b_m3_per_mol": finite_json(b),
        "A": finite_json(aa),
        "B": finite_json(bb),
        "Z": finite_json(z),
        "phase": phase,
        "real_root_count": roots.len(),
        "Z_liquid": opt(two.then_some(zl)),
        "Z_vapor": opt(two.then_some(zv)),
        "molar_volume_m3_per_mol": finite_json(v),
        "molar_volume_L_per_mol": finite_json(v * 1e3),
        "density_mol_per_m3": finite_json(1.0 / v),
        "V_liquid_L_per_mol": opt(two.then_some(zl * r * t / p * 1e3)),
        "V_vapor_L_per_mol": opt(two.then_some(zv * r * t / p * 1e3)),
        "ln_fugacity_coefficient": finite_json(ln_phi),
        "fugacity_coefficient": finite_json(ln_phi.exp()),
        "fugacity_Pa": finite_json(ln_phi.exp() * p),
        "fugacity_coefficient_liquid": opt(two.then_some(lpl.exp())),
        "fugacity_coefficient_vapor": opt(two.then_some(lpv.exp())),
        "cubic_residual": finite_json(residual),
        "triple_root_spread": finite_json(spread),
        "second_virial_m3_per_mol": finite_json(b2),
        "second_virial_from_Z_m3_per_mol": opt(b2_from_z),
        "Zc": finite_json(zc),
        "Vc_L_per_mol": finite_json(vc * 1e3),
        "critical_pressure_ratio": finite_json(e_crit.pressure(tc, vc) / pc),
        "critical_dP_dV_reduced": finite_json(e_crit.dp_dv(tc, vc) * vc / pc),
        "critical_d2P_dV2_reduced": finite_json(e_crit.d2p_dv2(tc, vc) * vc * vc / pc),
        "saturation_pressure_Pa": opt(sat.as_ref().map(|s| s.p)),
        "saturation_Z_liquid": opt(sat.as_ref().map(|s| s.zl)),
        "saturation_Z_vapor": opt(sat.as_ref().map(|s| s.zv)),
        "saturation_V_liquid_L_per_mol": opt(sat.as_ref().map(|_| sat_vl * 1e3)),
        "saturation_V_vapor_L_per_mol": opt(sat.as_ref().map(|_| sat_vv * 1e3)),
        "saturation_fugacity_coefficient": opt(sat.as_ref().map(|s| e.ln_phi(t, s.p, s.zv).exp())),
        "saturation_ln_phi_gap": opt(sat.as_ref().map(|s| s.gap)),
        "spinodal_min_Pa": opt(sat.as_ref().map(|s| s.spin_min)),
        "spinodal_max_Pa": opt(sat.as_ref().map(|s| s.spin_max)),
        "pressure_over_saturation": opt(sat.as_ref().map(|s| p / s.p)),
        "isotherm_csv": "isotherm.csv",
        "isotherm_points": n_iso,
        "saturation_curve_csv": "saturation_curve.csv",
        "saturation_curve_points": curve_rows,
        "all_ok": all_ok,
        "warnings": warnings,
    }));
}
