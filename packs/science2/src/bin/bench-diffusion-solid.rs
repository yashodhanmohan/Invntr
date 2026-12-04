#![forbid(unsafe_code)]
//! Diffusion in solids (Fick's second law, constant D).
//!
//! - Arrhenius diffusivity D = D0 exp(-Q / (R T)), D0 and Q are inputs (or come from D at two
//!   temperatures); R = k_B N_A from the two exact CODATA 2018 values.
//! - Constant-surface source in a half-space: C = Cs - (Cs - C0) erf(x / (2 sqrt(D t))).
//! - Thin-film source: C = C0 + M / sqrt(pi D t) exp(-x^2 / (4 D t)) (film on the surface), half
//!   of that for a film buried in the body.
//! - Finite slab, both faces held at Cs: the Fourier series
//!   (C - Cs) / (C0 - Cs) = (4/pi) sum_{n odd} (1/n) sin(n pi x / L) exp(-n^2 pi^2 D t / L^2).
//! - Sinusoidal segregation of wavelength lambda decays as exp(-t / tau), tau = lambda^2 / (4 pi^2 D).
//!
//! erf and erfc are computed here from a power series (small argument) and a continued fraction
//! (large argument): no fitted coefficients, no tables.

use bench_protocol::{Request, done, fail, out};
use bench_science::finite_json;
use serde_json::{Value, json};
use std::f64::consts::PI;

/// Boltzmann constant, J/K (CODATA 2018, exact).
const K_B: f64 = 1.380649e-23;
/// Avogadro constant, 1/mol (CODATA 2018, exact).
const N_A: f64 = 6.02214076e23;
/// Below this Fourier number the slab series needs too many terms; the image sum is used instead.
const FO_SWITCH: f64 = 2.0e-8;
/// Argument where erf/erfc switch from the series to the continued fraction.
const ERF_SWITCH: f64 = 2.0;

/// erf x = (2 / sqrt(pi)) exp(-x^2) sum_{n>=0} 2^n x^(2n+1) / (1 * 3 * ... * (2n+1)), all terms positive.
fn erf_series(x: f64) -> f64 {
    let x2 = x * x;
    let mut term = x;
    let mut sum = x;
    let mut n = 0.0_f64;
    while n < 2000.0 {
        n += 1.0;
        term *= 2.0 * x2 / (2.0 * n + 1.0);
        sum += term;
        if term <= sum * 1e-17 {
            break;
        }
    }
    2.0 / PI.sqrt() * (-x2).exp() * sum
}

/// erfc x = exp(-x^2) / sqrt(pi) / (x + (1/2) / (x + 1 / (x + (3/2) / (x + ...)))), for x >= 2.
fn erfc_fraction(x: f64) -> f64 {
    let mut f = x;
    for k in (1..=400).rev() {
        f = x + 0.5 * k as f64 / f;
    }
    (-x * x).exp() / (PI.sqrt() * f)
}

fn erf(x: f64) -> f64 {
    if x < 0.0 {
        -erf(-x)
    } else if x < ERF_SWITCH {
        erf_series(x)
    } else {
        1.0 - erfc_fraction(x)
    }
}

fn erfc(x: f64) -> f64 {
    if x < 0.0 {
        2.0 - erfc(-x)
    } else if x < ERF_SWITCH {
        1.0 - erf_series(x)
    } else {
        erfc_fraction(x)
    }
}

/// z >= 0 with erfc(z) = y, where e = 1 - y is passed separately so neither end loses digits.
fn z_from_fraction(y: f64, e: f64) -> f64 {
    let (mut lo, mut hi) = (0.0_f64, 27.0_f64);
    for _ in 0..200 {
        let m = 0.5 * (lo + hi);
        let deeper = if y < 0.5 { erfc(m) > y } else { erf(m) < e };
        if deeper {
            lo = m;
        } else {
            hi = m;
        }
    }
    0.5 * (lo + hi)
}

/// A slab of thickness l, both faces at Cs: theta = (C - Cs) / (C0 - Cs).
struct Slab {
    l: f64,
    two_s: f64,
    fourier: bool,
    /// (n, (4 / (pi n)) exp(-n^2 pi^2 Fo)) for odd n.
    coef: Vec<(f64, f64)>,
}

impl Slab {
    fn new(l: f64, dt: f64) -> Slab {
        let fo = dt / (l * l);
        let fourier = fo >= FO_SWITCH;
        let mut coef = Vec::new();
        if fourier {
            let mut n = 1.0_f64;
            loop {
                let e = (-n * n * PI * PI * fo).exp();
                if e < 1e-20 {
                    break;
                }
                coef.push((n, 4.0 / (PI * n) * e));
                n += 2.0;
            }
        }
        Slab { l, two_s: 2.0 * dt.sqrt(), fourier, coef }
    }

    fn theta(&self, x: f64) -> f64 {
        if self.fourier {
            self.coef.iter().map(|&(n, c)| c * (n * PI * x / self.l).sin()).sum()
        } else {
            // Method of images, exact; only the first terms are not zero at these short times.
            let mut sum = 0.0;
            let mut sign = 1.0;
            for k in 0..4 {
                let k = k as f64;
                sum += sign * (erfc((k * self.l + x) / self.two_s) + erfc(((k + 1.0) * self.l - x) / self.two_s));
                sign = -sign;
            }
            1.0 - sum
        }
    }
}

/// Mean of theta over the slab: (8 / pi^2) sum_{n odd} exp(-n^2 pi^2 Fo) / n^2.
fn slab_mean_theta(fo: f64) -> f64 {
    if fo >= FO_SWITCH {
        let mut sum = 0.0;
        let mut n = 1.0_f64;
        loop {
            let e = (-n * n * PI * PI * fo).exp();
            if e < 1e-20 {
                break;
            }
            sum += e / (n * n);
            n += 2.0;
        }
        8.0 / (PI * PI) * sum
    } else {
        // Two independent half-spaces: uptake 2 sqrt(D t / pi) per face.
        1.0 - 4.0 * (fo / PI).sqrt()
    }
}

/// A number input: None when absent or null, a failure when it is not a finite number.
fn opt(req: &Request, key: &str) -> Option<f64> {
    match req.inputs.get(key) {
        None | Some(Value::Null) => None,
        Some(v) => match v.as_f64() {
            Some(x) if x.is_finite() => Some(x),
            _ => fail(&format!("'{key}' is not a finite number"), Some(&format!("write {key} as a plain number, or leave it out"))),
        },
    }
}

fn positive(req: &Request, key: &str, unit: &str, example: &str) -> f64 {
    match opt(req, key) {
        Some(x) if x > 0.0 => x,
        Some(x) => fail(&format!("'{key}' is {x} {unit}: it must be greater than zero"), Some(&format!("for example {key}={example}"))),
        None => fail(&format!("'{key}' is missing"), Some(&format!("for example {key}={example}"))),
    }
}

fn opt_positive(req: &Request, key: &str, unit: &str, example: &str) -> Option<f64> {
    opt(req, key).map(|_| positive(req, key, unit, example))
}

fn num(x: Option<f64>) -> Value {
    x.map(finite_json).unwrap_or(Value::Null)
}

fn main() {
    let req = Request::read();
    let r_gas = K_B * N_A;
    let mut warnings: Vec<String> = Vec::new();

    let source = req.str("source").unwrap_or("constant_surface").to_string();
    if !["constant_surface", "thin_film", "slab"].contains(&source.as_str()) {
        fail(&format!("unknown source '{source}'"), Some("use source=\"constant_surface\", \"thin_film\" or \"slab\""));
    }
    let t1 = positive(&req, "temperature_K", "K", "1200");
    let time = positive(&req, "time_s", "s", "3600");
    let t2 = opt_positive(&req, "temperature2_K", "K", "1300");

    // Arrhenius parameters: given, or from D at the two temperatures.
    let d_a = opt_positive(&req, "d_at_t1_m2_s", "m^2/s", "1e-14");
    let d_b = opt_positive(&req, "d_at_t2_m2_s", "m^2/s", "5e-14");
    let (d0, q_j, arrhenius_from) = match (d_a, d_b) {
        (Some(da), Some(db)) => {
            let Some(tb) = t2 else {
                fail("'d_at_t2_m2_s' is given without 'temperature2_K'", Some("add temperature2_K, the temperature at which d_at_t2_m2_s was measured"))
            };
            if tb == t1 {
                fail("'temperature_K' and 'temperature2_K' are equal: two points at one temperature do not give Q", Some("give diffusivities at two different temperatures"));
            }
            let q = r_gas * (db / da).ln() / (1.0 / t1 - 1.0 / tb);
            let d0 = da * (q / (r_gas * t1)).exp();
            if !q.is_finite() || !d0.is_finite() || d0 <= 0.0 {
                fail("the two diffusivities give a D0 outside the range of a number", Some("check d_at_t1_m2_s, d_at_t2_m2_s and the two temperatures (kelvin)"));
            }
            if q < 0.0 {
                warnings.push("the two diffusivities fall with temperature: the activation energy is negative".into());
            }
            (d0, q, "two_points")
        }
        (None, None) => {
            let d0 = positive(&req, "d0_m2_s", "m^2/s", "2e-5");
            let q = opt(&req, "q_kJ_per_mol").unwrap_or(0.0);
            if q < 0.0 {
                fail(&format!("'q_kJ_per_mol' is {q} kJ/mol: it must not be negative"), Some("for example q_kJ_per_mol=140; 0 makes D equal to d0_m2_s at every temperature"));
            }
            (d0, q * 1000.0, "inputs")
        }
        _ => fail("only one of 'd_at_t1_m2_s' and 'd_at_t2_m2_s' is given", Some("give both (with temperature_K and temperature2_K) to derive Q and D0, or neither to use d0_m2_s and q_kJ_per_mol")),
    };
    let arrhenius = |t: f64| d0 * (-q_j / (r_gas * t)).exp();
    let d = arrhenius(t1);
    if !(d.is_finite() && d > 0.0) {
        fail("the diffusivity at temperature_K is zero or not a number at double precision", Some("raise temperature_K or lower q_kJ_per_mol (Q / (R T) must stay below about 700)"));
    }
    let dt = d * time;
    let s = dt.sqrt();
    if !(s.is_finite() && s > 0.0) {
        fail("sqrt(D t) is zero or not a number at double precision", Some("raise time_s or temperature_K"));
    }
    let two_s = 2.0 * s;

    let cs = opt(&req, "c_surface").unwrap_or(1.0);
    let c0 = opt(&req, "c_initial").unwrap_or(0.0);
    let c_target = opt(&req, "c_target");
    let probe = opt(&req, "probe_depth_m").unwrap_or(0.0);
    if probe < 0.0 {
        fail(&format!("'probe_depth_m' is {probe} m: a depth cannot be negative"), Some("for example probe_depth_m=0.0005"));
    }
    let points = match req.inputs.get("points") {
        None | Some(Value::Null) => 201,
        Some(v) => match v.as_u64() {
            Some(n) if (2..=5001).contains(&n) => n as usize,
            _ => fail("'points' must be a whole number from 2 to 5001", Some("for example points=201")),
        },
    };

    // Equivalent time at the second temperature: the same D t.
    let (d2, time_equivalent) = match t2 {
        Some(tb) => {
            let d2 = arrhenius(tb);
            if d2.is_finite() && d2 > 0.0 {
                (Some(d2), Some(dt / d2))
            } else {
                warnings.push("the diffusivity at temperature2_K is zero or not a number at double precision: no equivalent time".into());
                (None, None)
            }
        }
        None => (None, None),
    };

    // The source: its profile, the depth of the target and the figures of its own.
    let mut depth_target: Option<f64> = None;
    let mut time_target_at_probe: Option<f64> = None;
    let mut extra = serde_json::Map::new();
    let depth_max;
    let conc: Box<dyn Fn(f64) -> f64>;
    match source.as_str() {
        "constant_surface" => {
            depth_max = opt_positive(&req, "depth_max_m", "m", "0.002").unwrap_or(4.0 * two_s);
            // Written with erfc so that deep, small excesses keep their digits.
            conc = Box::new(move |x: f64| c0 + (cs - c0) * erfc(x / two_s));
            extra.insert("uptake_per_area".into(), finite_json(2.0 * (cs - c0) * (dt / PI).sqrt()));
            extra.insert("surface_flux".into(), finite_json((cs - c0) * (d / (PI * time)).sqrt()));
            if let Some(ct) = c_target {
                let y = (ct - c0) / (cs - c0);
                let e = (cs - ct) / (cs - c0);
                if cs == c0 || !(y > 1e-300 && y <= 1.0) {
                    warnings.push("c_target does not lie between c_initial and c_surface: no depth has it".into());
                } else {
                    let z = z_from_fraction(y, e);
                    depth_target = Some(z * two_s);
                    if probe > 0.0 && z > 0.0 {
                        let half = probe / (2.0 * z);
                        time_target_at_probe = Some(half * half / d);
                    }
                }
            }
        }
        "thin_film" => {
            depth_max = opt_positive(&req, "depth_max_m", "m", "0.002").unwrap_or(4.0 * two_s);
            let dose = positive(&req, "film_dose", "(concentration unit) m", "1e-6");
            let buried = req.bool("film_buried").unwrap_or(false);
            // Dose going to the side x > 0: all of it for a surface film, half for a buried one.
            let side = if buried { 0.5 * dose } else { dose };
            let peak = side / (PI * dt).sqrt();
            conc = Box::new(move |x: f64| c0 + peak * (-(x / two_s) * (x / two_s)).exp());
            extra.insert("film_peak_c".into(), finite_json(c0 + peak));
            // Simpson's rule on the profile itself, out to the profile depth (or z = 7, where the
            // Gaussian is below 1e-21 of its peak).
            let top = depth_max.min(7.0 * two_s);
            let n = 2000;
            let h = top / n as f64;
            let mut sum = 0.0;
            for i in 0..=n {
                let w = if i == 0 || i == n { 1.0 } else if i % 2 == 1 { 4.0 } else { 2.0 };
                sum += w * (conc(i as f64 * h) - c0);
            }
            extra.insert("film_mass_fraction_in_profile".into(), finite_json(sum * h / 3.0 / side));
            if let Some(ct) = c_target {
                let excess = ct - c0;
                if excess > 0.0 && excess <= peak {
                    depth_target = Some(two_s * (peak / excess).ln().sqrt());
                } else {
                    warnings.push("c_target does not lie between c_initial and the peak of the film profile: no depth has it".into());
                }
            }
        }
        _ => {
            let l = positive(&req, "slab_thickness_m", "m", "0.01");
            if probe > l {
                fail(&format!("'probe_depth_m' is {probe} m, beyond the slab thickness {l} m"), Some("give a probe depth between 0 and slab_thickness_m"));
            }
            depth_max = l;
            let fo = dt / (l * l);
            let slab = Slab::new(l, dt);
            let theta_centre = slab.theta(0.5 * l);
            let theta_mean = slab_mean_theta(fo);
            extra.insert("slab_fourier_number".into(), finite_json(fo));
            extra.insert("slab_method".into(), json!(if slab.fourier { "fourier_series" } else { "image_sum" }));
            extra.insert("slab_terms".into(), json!(slab.coef.len()));
            extra.insert("slab_centre_c".into(), finite_json(cs + (c0 - cs) * theta_centre));
            extra.insert("slab_mean_c".into(), finite_json(cs + (c0 - cs) * theta_mean));
            extra.insert("slab_centre_fraction".into(), finite_json(1.0 - theta_centre));
            extra.insert("slab_mean_fraction".into(), finite_json(1.0 - theta_mean));
            // Time for the mean to reach the wanted fraction of the way from C0 to Cs.
            let target_fraction = opt(&req, "slab_target_fraction").unwrap_or(0.99);
            if !(target_fraction > 0.0 && target_fraction < 1.0) {
                fail(&format!("'slab_target_fraction' is {target_fraction}: it must lie between 0 and 1, ends excluded"), Some("for example slab_target_fraction=0.99"));
            }
            let (mut lo, mut hi) = ((1e-40_f64).ln(), (100.0_f64).ln());
            for _ in 0..200 {
                let m = 0.5 * (lo + hi);
                if 1.0 - slab_mean_theta(m.exp()) < target_fraction {
                    lo = m;
                } else {
                    hi = m;
                }
            }
            let fo_target = (0.5 * (lo + hi)).exp();
            extra.insert("slab_fourier_number_to_fraction".into(), finite_json(fo_target));
            extra.insert("slab_time_to_fraction_s".into(), finite_json(fo_target * l * l / d));
            if let Some(ct) = c_target {
                let th = (ct - cs) / (c0 - cs);
                if cs == c0 || !(th > 0.0 && th <= 1.0) {
                    warnings.push("c_target does not lie between c_initial and c_surface: no depth has it".into());
                } else if th > theta_centre {
                    warnings.push("the whole slab is already past c_target: no depth has it".into());
                } else {
                    let (mut lo, mut hi) = (0.0, 0.5 * l);
                    for _ in 0..100 {
                        let m = 0.5 * (lo + hi);
                        if slab.theta(m) < th {
                            lo = m;
                        } else {
                            hi = m;
                        }
                    }
                    depth_target = Some(0.5 * (lo + hi));
                }
            }
            conc = Box::new(move |x: f64| cs + (c0 - cs) * slab.theta(x));
        }
    }

    // Homogenisation of a sinusoidal segregation.
    let lambda = opt_positive(&req, "segregation_wavelength_m", "m", "1e-4");
    let residual = opt(&req, "residual_fraction").unwrap_or(0.01);
    if !(residual > 0.0 && residual < 1.0) {
        fail(&format!("'residual_fraction' is {residual}: it must lie between 0 and 1, ends excluded"), Some("for example residual_fraction=0.01 for 1 % of the starting amplitude"));
    }
    let tau = lambda.map(|w| w * w / (4.0 * PI * PI * d));
    let remaining = tau.map(|tau| (-time / tau).exp());
    let homogenisation = tau.map(|tau| tau * (1.0 / residual).ln());

    // The profile.
    let mut text = String::from("depth_m,z,concentration\n");
    for i in 0..points {
        let x = depth_max * i as f64 / (points - 1) as f64;
        let c = conc(x);
        if !c.is_finite() {
            fail("the profile is not a number at double precision", Some("check the concentrations and film_dose: they are too large"));
        }
        text.push_str(&format!("{x:.9e},{:.9e},{c:.9e}\n", x / two_s));
    }
    if let Err(e) = std::fs::write(out("profile.csv"), text) {
        fail(&format!("cannot write out/profile.csv: {e}"), None);
    }

    let z_probe = probe / two_s;
    let mut values = json!({
        "source": source,
        "arrhenius_from": arrhenius_from,
        "gas_constant_J_per_mol_K": r_gas,
        "d0_m2_s": finite_json(d0),
        "q_kJ_per_mol": finite_json(q_j / 1000.0),
        "diffusivity_m2_s": finite_json(d),
        "diffusion_length_m": finite_json(s),
        "characteristic_depth_m": finite_json(two_s),
        "z_probe": finite_json(z_probe),
        "erf_z_probe": finite_json(erf(z_probe)),
        "erfc_z_probe": finite_json(erfc(z_probe)),
        "c_at_probe": finite_json(conc(probe)),
        "depth_for_target_m": num(depth_target),
        "z_for_target": num(depth_target.map(|x| x / two_s)),
        "time_for_target_at_probe_s": num(time_target_at_probe),
        "diffusivity2_m2_s": num(d2),
        "time_equivalent_s": num(time_equivalent),
        "segregation_relaxation_time_s": num(tau),
        "segregation_remaining_fraction": num(remaining),
        "homogenisation_time_s": num(homogenisation),
        // Named in the present block: null unless the slab source fills it in below.
        "slab_time_to_fraction_s": Value::Null,
        "profile_depth_max_m": finite_json(depth_max),
        "profile_points": points,
        "profile_csv": "profile.csv",
        "all_ok": warnings.is_empty(),
        "warnings": warnings,
    });
    if let Some(map) = values.as_object_mut() {
        map.extend(extra);
    }
    done(values);
}
