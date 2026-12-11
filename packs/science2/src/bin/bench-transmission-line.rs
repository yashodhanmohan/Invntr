#![forbid(unsafe_code)]
//! Lossless transmission line: characteristic impedance (given, coaxial, or microstrip by
//! Hammerstad's quasi-static formulas), load reflection coefficient, standing-wave ratio, return
//! and mismatch loss, input impedance of the loaded line, quarter-wave transformer and single
//! shunt-stub matching.
//!
//! Constants: c = 299 792 458 m/s (exact), mu0 = 1.256 637 062 12e-6 N/A^2 (CODATA 2018), so the
//! wave impedance of free space is eta0 = mu0 c = 376.730 ohm.
//!
//! Coax (TEM, inner diameter d, inner diameter of the shield D, filling eps_r):
//!   Z0 = eta0 / (2 pi sqrt(eps_r)) ln(D/d),  eps_eff = eps_r.
//! Microstrip (zero-thickness strip of width w on a substrate of height h, u = w/h; Hammerstad
//! 1975, as quoted in Pozar, Microwave Engineering, sec. 3.8):
//!   u <= 1: eps_eff = (er+1)/2 + (er-1)/2 [ (1+12/u)^-1/2 + 0.04 (1-u)^2 ],
//!           Z0 = eta0 / (2 pi sqrt(eps_eff)) ln(8/u + u/4)
//!   u >= 1: eps_eff = (er+1)/2 + (er-1)/2 (1+12/u)^-1/2,
//!           Z0 = eta0 / ( sqrt(eps_eff) [u + 1.393 + 0.667 ln(u + 1.444)] )
//!
//! Line (distance z' from the load toward the generator, beta = 2 pi / lambda_g):
//!   Gamma_L = (ZL - Z0)/(ZL + Z0),  Gamma(z') = Gamma_L exp(-2 j beta z'),
//!   Z(z') = Z0 (1 + Gamma(z')) / (1 - Gamma(z')),  |V(z')| / |V+| = |1 + Gamma(z')|.
//!   SWR = (1+|G|)/(1-|G|), return loss = -20 log10 |G|, mismatch loss = -10 log10(1-|G|^2).
//! With Gamma_L = |G| e^{j theta}: voltage maxima at z' = theta lambda/(4 pi), minima a quarter
//! wave further (both taken modulo lambda/2). The line impedance there is Z0 SWR and Z0 / SWR, so
//! a quarter-wave transformer placed there has Z0 sqrt(SWR) or Z0 / sqrt(SWR).
//! Shunt stub: the normalised admittance y = (1 - Gd)/(1 + Gd), Gd = |G| e^{j phi}, has real part
//! (1-|G|^2)/|1+Gd|^2, which is 1 exactly when cos phi = -|G|. Then Im y = -2|G| sin phi/(1-|G|^2),
//! the junction sits at z' = (theta - phi) lambda/(4 pi) mod lambda/2, and the stub cancels Im y:
//! short stub cot(beta l) = b, open stub tan(beta l) = -b.

use bench_protocol::{Request, done, fail, out};
use bench_science::finite_json;
use serde_json::{Map, Value, json};
use std::f64::consts::PI;
use std::fmt::Write as _;

/// Speed of light in vacuum, m/s (exact by definition of the metre).
const C0: f64 = 299_792_458.0;
/// Vacuum magnetic permeability, N/A^2 (CODATA 2018).
const MU0: f64 = 1.256_637_062_12e-6;

#[derive(Clone, Copy, Debug)]
struct Cx {
    re: f64,
    im: f64,
}

impl Cx {
    fn new(re: f64, im: f64) -> Cx {
        Cx { re, im }
    }
    fn add(self, o: Cx) -> Cx {
        Cx::new(self.re + o.re, self.im + o.im)
    }
    fn sub(self, o: Cx) -> Cx {
        Cx::new(self.re - o.re, self.im - o.im)
    }
    fn mul(self, o: Cx) -> Cx {
        Cx::new(self.re * o.re - self.im * o.im, self.re * o.im + self.im * o.re)
    }
    fn scale(self, k: f64) -> Cx {
        Cx::new(self.re * k, self.im * k)
    }
    fn abs(self) -> f64 {
        self.re.hypot(self.im)
    }
    fn arg(self) -> f64 {
        self.im.atan2(self.re)
    }
    fn div(self, o: Cx) -> Cx {
        // Smith's method keeps large and small moduli in range.
        if o.re.abs() >= o.im.abs() {
            let q = o.im / o.re;
            let d = o.re + o.im * q;
            Cx::new((self.re + self.im * q) / d, (self.im - self.re * q) / d)
        } else {
            let q = o.re / o.im;
            let d = o.re * q + o.im;
            Cx::new((self.re * q + self.im) / d, (self.im * q - self.re) / d)
        }
    }
    fn cis(t: f64) -> Cx {
        Cx::new(t.cos(), t.sin())
    }
}

fn eta0() -> f64 {
    MU0 * C0
}

/// A required number within [lo, hi] (defaults are filled by the kernel).
fn num(req: &Request, key: &str, lo: f64, hi: f64, unit: &str, hint: &str) -> f64 {
    let Some(x) = req.f64(key) else {
        fail(&format!("input '{key}' is missing or not a number"), Some(&format!("give '{key}' as a plain number in {unit}, {hint}")))
    };
    if !x.is_finite() || x < lo || x > hi {
        fail(&format!("input '{key}' must be from {lo} to {hi} {unit}, got {x}"), Some(hint));
    }
    x
}

/// An optional number: None when absent or null.
fn opt_num(req: &Request, key: &str, lo: f64, hi: f64, unit: &str, hint: &str) -> Option<f64> {
    match req.inputs.get(key) {
        None | Some(Value::Null) => None,
        Some(_) => Some(num(req, key, lo, hi, unit, hint)),
    }
}

/// Hammerstad's microstrip formulas: (Z0 in ohm, effective permittivity).
fn microstrip(u: f64, er: f64) -> (f64, f64) {
    if u <= 1.0 {
        let ee = (er + 1.0) / 2.0 + (er - 1.0) / 2.0 * ((1.0 + 12.0 / u).powf(-0.5) + 0.04 * (1.0 - u).powi(2));
        let z = eta0() / (2.0 * PI * ee.sqrt()) * (8.0 / u + u / 4.0).ln();
        (z, ee)
    } else {
        let ee = (er + 1.0) / 2.0 + (er - 1.0) / 2.0 * (1.0 + 12.0 / u).powf(-0.5);
        let z = eta0() / (ee.sqrt() * (u + 1.393 + 0.667 * (u + 1.444).ln()));
        (z, ee)
    }
}

/// Angle reduced to [0, m).
fn modp(x: f64, m: f64) -> f64 {
    let r = x.rem_euclid(m);
    if r >= m { 0.0 } else { r }
}

/// An angle in degrees by the lab's convention (issue #5): in (-180, 180], zero as +0. A phase
/// exactly on the cut of atan2 comes out +180 or -180 by the sign of a zero, or of rounding
/// below the last digit of pi; both are the same direction, reported as +180.
fn angle_deg(rad: f64) -> f64 {
    let d = rad.to_degrees() + 0.0;
    if d <= -180.0 { d + 360.0 } else { d }
}

/// Plain zero for a negative zero, so the journal reads 0 and not -0.
fn z0f(x: f64) -> f64 {
    x + 0.0
}

fn main() {
    let req = Request::read();
    let mut warnings: Vec<String> = vec![];

    // ---- the line ----
    let line = req.str("line").unwrap_or("z0").to_string();
    let eps_r = num(&req, "eps_r", 1.0, 1000.0, "", "relative permittivity of the dielectric: 1 for air, 2.1 for PTFE, about 4.4 for FR-4");
    let (z0, eps_eff, geometry): (f64, f64, Value) = match line.as_str() {
        "z0" => {
            let z = num(&req, "z0_ohm", 1e-3, 1e6, "ohm", "the characteristic impedance of the line, for example z0_ohm=50");
            (z, eps_r, json!({}))
        }
        "coax" => {
            let d_out = num(&req, "coax_outer_mm", 1e-6, 1e6, "mm", "inner diameter of the outer conductor (the shield), for example coax_outer_mm=7");
            let d_in = num(&req, "coax_inner_mm", 1e-6, 1e6, "mm", "diameter of the centre conductor, for example coax_inner_mm=3.04");
            if d_in >= d_out {
                fail(
                    &format!("the centre conductor ({d_in} mm) must be thinner than the shield's inner diameter ({d_out} mm)"),
                    Some("coax_outer_mm is the inside diameter of the outer conductor; it must exceed coax_inner_mm"),
                );
            }
            let ratio = d_out / d_in;
            let z = eta0() / (2.0 * PI * eps_r.sqrt()) * ratio.ln();
            (z, eps_r, json!({"diameter_ratio": ratio}))
        }
        "microstrip" => {
            let w = num(&req, "strip_width_mm", 1e-6, 1e6, "mm", "width of the strip, for example strip_width_mm=3");
            let h = num(&req, "substrate_height_mm", 1e-6, 1e6, "mm", "thickness of the substrate between strip and ground, for example substrate_height_mm=1.6");
            let u = w / h;
            if !(1e-3..=1e3).contains(&u) {
                fail(&format!("strip width / substrate height = {u} is outside 0.001 to 1000"), Some("a printed microstrip has w/h between about 0.1 and 10; check the two lengths are both in mm"));
            }
            if !(0.05..=20.0).contains(&u) {
                warnings.push(format!("w/h = {u:.4} is outside 0.05 to 20, where Hammerstad's fit is not trusted to 1 %"));
            }
            let (z, ee) = microstrip(u, eps_r);
            (z, ee, json!({"width_to_height": u}))
        }
        other => fail(&format!("line '{other}' is not known"), Some("write line='\"z0\"' (give z0_ohm), line='\"coax\"' or line='\"microstrip\"'")),
    };
    if line != "z0" && req.inputs.get("z0_ohm").and_then(Value::as_f64).is_some_and(|z| (z - 50.0).abs() > 0.0) {
        warnings.push(format!("z0_ohm is ignored for line '{line}': Z0 comes from the geometry"));
    }
    let freq = num(&req, "frequency_Hz", 1e-3, 1e15, "Hz", "the operating frequency, for example frequency_Hz=1e9");
    let v_phase = C0 / eps_eff.sqrt();
    let lambda_m = v_phase / freq;
    let lambda_mm = lambda_m * 1e3;

    // ---- the length ----
    let len_mm = opt_num(&req, "length_mm", 0.0, 1e12, "mm", "physical length of the line, for example length_mm=250");
    let len_wl = opt_num(&req, "length_wavelengths", 0.0, 1e6, "wavelengths", "electrical length in guided wavelengths, for example length_wavelengths=0.25");
    let (lw, length_source) = match (len_mm, len_wl) {
        (Some(_), Some(_)) => fail(
            "both length_mm and length_wavelengths are given",
            Some("give the physical length length_mm, or the electrical length length_wavelengths, not both"),
        ),
        (Some(mm), None) => (mm / lambda_mm, "length_mm"),
        (None, Some(w)) => (w, "length_wavelengths"),
        (None, None) => (0.25, "default quarter wave"),
    };
    let l_mm = lw * lambda_mm;

    // ---- the load ----
    let load = req.str("load").unwrap_or("impedance").to_string();
    let (gamma_l, zl): (Cx, Option<Cx>) = match load.as_str() {
        "impedance" => {
            let r = num(&req, "load_r_ohm", 0.0, 1e9, "ohm", "load resistance, 0 or more (a passive load), for example load_r_ohm=100");
            let x = num(&req, "load_x_ohm", -1e9, 1e9, "ohm", "load reactance, positive for inductive, negative for capacitive");
            let zl = Cx::new(r, x);
            (zl.sub(Cx::new(z0, 0.0)).div(zl.add(Cx::new(z0, 0.0))), Some(zl))
        }
        "short" => (Cx::new(-1.0, 0.0), Some(Cx::new(0.0, 0.0))),
        "open" => (Cx::new(1.0, 0.0), None),
        other => fail(&format!("load '{other}' is not known"), Some("write load='\"impedance\"' (with load_r_ohm, load_x_ohm), load='\"short\"' or load='\"open\"'")),
    };
    let swr_limit = num(&req, "swr_limit", 1.0, 1e6, "", "the largest standing-wave ratio you accept, for example swr_limit=1.5");

    let g = gamma_l.abs().min(1.0);
    let theta = gamma_l.arg();
    let matched = g < 1e-14;
    let total = 1.0 - g < 1e-12;
    let swr = if total { f64::NAN } else { (1.0 + g) / (1.0 - g) };
    let return_loss_db = if matched { f64::NAN } else { z0f(-20.0 * g.log10()) };
    let mismatch_loss_db = if total { f64::NAN } else { z0f(-10.0 * (1.0 - g * g).log10()) };
    let delivered = 1.0 - g * g;

    // ---- input impedance ----
    let zin_at = |wl: f64| -> (Cx, Option<Cx>) {
        let gd = gamma_l.mul(Cx::cis(-4.0 * PI * wl));
        let den = Cx::new(1.0, 0.0).sub(gd);
        if den.abs() < 1e-12 { (gd, None) } else { (gd, Some(Cx::new(1.0, 0.0).add(gd).div(den).scale(z0))) }
    };
    let (gamma_in, zin) = zin_at(lw);
    if zin.is_none() {
        warnings.push("the input impedance is infinite: the line looks like an open circuit at this length".into());
    }

    // ---- standing wave extrema ----
    let (vmax_wl, vmin_wl) = if matched { (f64::NAN, f64::NAN) } else { (modp(theta / (4.0 * PI), 0.5), modp((theta + PI) / (4.0 * PI), 0.5)) };

    // ---- quarter-wave transformer ----
    let qwt_real = match (load.as_str(), zl) {
        ("impedance", Some(z)) if z.im == 0.0 && z.re > 0.0 => (z0 * z.re).sqrt(),
        _ => f64::NAN,
    };
    let (qwt_vmax, qwt_vmin) = if total { (f64::NAN, f64::NAN) } else { (z0 * swr.sqrt(), z0 / swr.sqrt()) };

    // ---- single shunt stub ----
    let y0 = 1.0 / z0;
    let mut stub_rows = Map::new();
    let mut stub_flat = Map::new();
    let mut stub_residual = 0.0_f64;
    let mut stubs: Vec<[f64; 4]> = vec![];
    if !matched && !total {
        let c = (-g).acos();
        for phi in [c, -c] {
            let d = modp((theta - phi) / (4.0 * PI), 0.5);
            let b = -2.0 * g * phi.sin() / (1.0 - g * g);
            let short = 1.0_f64.atan2(b) / (2.0 * PI);
            let open = modp((-b).atan(), PI) / (2.0 * PI);
            // Check: the admittance at the junction plus the stub's must be the line's.
            let gd = gamma_l.mul(Cx::cis(-4.0 * PI * d));
            let y = Cx::new(1.0, 0.0).sub(gd).div(Cx::new(1.0, 0.0).add(gd));
            let ys = Cx::new(0.0, -1.0 / (2.0 * PI * short).tan());
            let yt = y.add(ys);
            let res = Cx::new(1.0, 0.0).sub(yt).div(Cx::new(1.0, 0.0).add(yt)).abs();
            stub_residual = stub_residual.max(res);
            stubs.push([d, b, short, open]);
        }
        stubs.sort_by(|a, b| a[0].total_cmp(&b[0]));
        for (i, s) in stubs.iter().enumerate() {
            let [d, b, short, open] = *s;
            let k = i + 1;
            stub_rows.insert(
                format!("solution_{k}"),
                json!({
                    "d_wavelengths": d, "d_mm": d * lambda_mm, "stub_susceptance_S": z0f(-b * y0), "line_susceptance_S": z0f(b * y0),
                    "short_stub_wavelengths": short, "short_stub_mm": short * lambda_mm,
                    "open_stub_wavelengths": open, "open_stub_mm": open * lambda_mm,
                }),
            );
            stub_flat.insert(format!("stub{k}_d_wavelengths"), json!(d));
            stub_flat.insert(format!("stub{k}_short_wavelengths"), json!(short));
            stub_flat.insert(format!("stub{k}_open_wavelengths"), json!(open));
        }
        if stub_residual > 1e-9 {
            warnings.push(format!("stub match check left |Gamma| = {stub_residual:.3e}; do not trust the stub lengths"));
        }
    } else if total {
        warnings.push("the load is purely reactive (|Gamma| = 1): no lossless network can match it".into());
    }
    for k in 1..=2 {
        for f in ["d", "short", "open"] {
            stub_flat.entry(format!("stub{k}_{f}_wavelengths")).or_insert(Value::Null);
        }
    }

    let swr_ok = !total && swr <= swr_limit * (1.0 + 1e-12);
    if !swr_ok {
        if total {
            warnings.push(format!("all the power is reflected; SWR is infinite against a limit of {swr_limit}"));
        } else {
            warnings.push(format!("SWR {swr:.4} exceeds the limit {swr_limit}: use the quarter-wave or stub match below"));
        }
    }

    // ---- csv: standing wave along the line ----
    let span = lw.max(0.5);
    let pts = ((span * 400.0).ceil() as usize + 1).clamp(201, 40001);
    let mut csv = String::from("distance_from_load_wavelengths,distance_from_load_mm,v_over_v_plus,i_z0_over_v_plus,z_r_ohm,z_x_ohm,gamma_re,gamma_im\n");
    for i in 0..pts {
        let zw = span * i as f64 / (pts - 1) as f64;
        let (gd, z) = zin_at(zw);
        let v = Cx::new(1.0, 0.0).add(gd).abs();
        let cur = Cx::new(1.0, 0.0).sub(gd).abs();
        let (zr, zx) = match z {
            Some(z) => (format!("{:.10e}", z.re), format!("{:.10e}", z.im)),
            None => (String::new(), String::new()),
        };
        let _ = writeln!(csv, "{zw:.10e},{:.10e},{v:.10e},{cur:.10e},{zr},{zx},{:.10e},{:.10e}", zw * lambda_mm, gd.re, gd.im);
    }
    let mut stub_csv = String::from("solution,d_wavelengths,d_mm,line_susceptance_S,short_stub_wavelengths,short_stub_mm,open_stub_wavelengths,open_stub_mm\n");
    for (i, s) in stubs.iter().enumerate() {
        let [d, b, short, open] = *s;
        let _ = writeln!(stub_csv, "{},{d:.10e},{:.10e},{:.10e},{short:.10e},{:.10e},{open:.10e},{:.10e}", i + 1, d * lambda_mm, b * y0, short * lambda_mm, open * lambda_mm);
    }
    if let Err(e) = std::fs::write(out("standing_wave.csv"), &csv).and_then(|_| std::fs::write(out("stub_match.csv"), &stub_csv)) {
        fail(&format!("cannot write the csv files: {e}"), None);
    }

    let f = finite_json;
    let mut values = json!({
        "line": line,
        "z0_ohm": f(z0),
        "eps_eff": f(eps_eff),
        "geometry": geometry,
        "velocity_factor": f(1.0 / eps_eff.sqrt()),
        "phase_velocity_m_per_s": f(v_phase),
        "wavelength_mm": f(lambda_mm),
        "length_mm": f(l_mm),
        "length_wavelengths": f(lw),
        "length_source": length_source,
        "electrical_length_deg": f(360.0 * lw),
        "load": load,
        "gamma_mag": f(g),
        "gamma_phase_deg": if matched { Value::Null } else { f(angle_deg(theta)) },
        "swr": f(swr),
        "return_loss_dB": f(return_loss_db),
        "mismatch_loss_dB": f(mismatch_loss_db),
        "power_delivered_fraction": f(delivered),
        "zin_r_ohm": zin.map_or(Value::Null, |z| f(z0f(z.re))),
        "zin_x_ohm": zin.map_or(Value::Null, |z| f(z0f(z.im))),
        "zin_infinite": zin.is_none(),
        "gamma_in_phase_deg": if matched { Value::Null } else { f(angle_deg(gamma_in.arg())) },
        "vmax_from_load_wavelengths": f(vmax_wl),
        "vmin_from_load_wavelengths": f(vmin_wl),
        "quarter_wave_z_ohm": f(qwt_real),
        "quarter_wave_at_vmax_z_ohm": f(qwt_vmax),
        "quarter_wave_at_vmin_z_ohm": f(qwt_vmin),
        "stub_match": Value::Object(stub_rows),
        "stub_residual_gamma": if stubs.is_empty() { Value::Null } else { f(stub_residual) },
        "swr_limit": f(swr_limit),
        "swr_ok": swr_ok,
        "warnings": warnings,
    });
    if let Some(o) = values.as_object_mut() {
        o.extend(stub_flat);
    }
    done(values)
}
