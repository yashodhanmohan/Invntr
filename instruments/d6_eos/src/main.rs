//! Invntr instrument: real-fluid properties of siloxane D6 (dodecamethylcyclohexasiloxane,
//! C12H36O6Si6) from the multiparameter Helmholtz-energy equation of state of Colonna, Nannan &
//! Guardone (2008), including the fundamental derivative of gas dynamics Γ.

mod eos;
mod solve;

use serde_json::{json, Map, Value};
use std::fs;
use std::process;

/// Triple-point temperature, K (Colonna, Guardone & Nannan, Phys. Fluids 19, 086102 (2007), Table I).
const T_TRIPLE: f64 = 270.15;
/// Lower end of the Aly-Lee c_p^0 range, K (thesis Table 3.13 caption).
const T_CP0_LO: f64 = 273.0;
/// Upper end of the c_p^0 range and of this instrument, K (thesis Table 3.13 caption: 273-673 K,
/// "approximately given by the decomposition temperature of the fluid in stainless steel").
const T_MAX: f64 = 673.0;
/// Highest pressure accepted, Pa. The open sources state no pressure limit for this EoS; 30 MPa is
/// the limit CoolProp documents for its implementation of the same equation (secondary source).
const P_MAX: f64 = 30.0e6;

struct Refusal {
    error: String,
    hint: Option<String>,
}

fn refuse(error: impl Into<String>, hint: Option<&str>) -> Refusal {
    Refusal { error: error.into(), hint: hint.map(String::from) }
}

fn fail(msg: &str, hint: Option<&str>) -> ! {
    let mut obj = Map::new();
    obj.insert("error".into(), json!(msg));
    if let Some(h) = hint {
        obj.insert("hint".into(), json!(h));
    }
    let _ = fs::write("result.json", serde_json::to_string_pretty(&Value::Object(obj)).unwrap());
    process::exit(0);
}

fn main() {
    let raw = match fs::read_to_string("request.json") {
        Ok(s) => s,
        Err(e) => fail(&format!("cannot read request.json: {e}"), None),
    };
    let req: Value = match serde_json::from_str(&raw) {
        Ok(v) => v,
        Err(e) => fail(&format!("invalid request.json: {e}"), None),
    };
    let Some(inputs) = req["inputs"].as_object() else {
        fail("request.json missing inputs object", None);
    };
    match dispatch(inputs) {
        Ok(values) => {
            let out = json!({ "values": values });
            if let Err(e) = fs::write("result.json", serde_json::to_string_pretty(&out).unwrap()) {
                eprintln!("cannot write result.json: {e}");
                process::exit(1);
            }
        }
        Err(r) => fail(&r.error, r.hint.as_deref()),
    }
}

fn num(inputs: &Map<String, Value>, key: &str, mode: &str) -> Result<f64, Refusal> {
    match inputs.get(key).and_then(Value::as_f64) {
        Some(x) if x.is_finite() => Ok(x),
        _ => Err(refuse(format!("mode `{mode}` needs `{key}` (a finite number)"), None)),
    }
}

fn check_t(t: f64, warnings: &mut Vec<String>) -> Result<(), Refusal> {
    if t < T_TRIPLE {
        return Err(refuse(
            format!("T_K = {t} K is below the triple point of D6, {T_TRIPLE} K (Colonna et al. 2007, Table I); the EoS describes fluid states only"),
            Some("use T_K >= 270.15"),
        ));
    }
    if t > T_MAX {
        return Err(refuse(
            format!("T_K = {t} K is above {T_MAX} K, the upper end of the ideal-gas heat capacity correlation (273-673 K, thesis Table 3.13) and roughly the decomposition temperature of D6 in stainless steel"),
            Some("use T_K <= 673"),
        ));
    }
    if t < T_CP0_LO {
        warnings.push(format!("T_K = {t} K is below 273 K, the lower end of the ideal-gas heat capacity correlation (thesis Table 3.13); c_p^0 is extrapolated"));
    }
    Ok(())
}

fn check_p(p: f64, what: &str) -> Result<(), Refusal> {
    if !(p > 0.0) {
        return Err(refuse(format!("{what} = {p} Pa is not positive; the EoS gives no stable fluid state here"), None));
    }
    if p > P_MAX {
        return Err(refuse(
            format!("{what} = {:.6} MPa is above 30 MPa; no source states a pressure range for this EoS, and 30 MPa is the limit CoolProp documents for its implementation of it", p / 1e6),
            Some("use pressures up to 300 bar"),
        ));
    }
    Ok(())
}

fn critical_warning(t: f64, rho: f64, crit: &solve::Critical, warnings: &mut Vec<String>) {
    if libm::fabs(t / crit.t - 1.0) < 0.02 && libm::fabs(rho / crit.rho - 1.0) < 0.5 {
        warnings.push(
            "near the critical point: the 12-term Span-Wagner form has no critical-region terms, and the thesis (Sec. 3.3.4) says the siloxane equations fitted this way are not intended for high accuracy in the critical region; Γ here depends strongly on the model and on c_p^0 (±5 % ab initio uncertainty)"
                .to_string(),
        );
    }
}

/// Entropy and enthalpy offsets: h = s = 0 for the saturated liquid at T_BP = 518.14 K (thesis p. 70).
fn reference_offsets() -> (f64, f64) {
    let sat = solve::saturation(eos::T_BP).expect("T_BP is below the critical temperature");
    let liq = eos::props(eos::T_BP, sat.rho_liq);
    (liq.h_raw, liq.s_raw)
}

fn single(pr: &eos::Props, off: (f64, f64)) -> Map<String, Value> {
    let mut m = Map::new();
    m.insert("T_K".into(), json!(pr.t));
    m.insert("rho_kg_m3".into(), json!(pr.rho));
    m.insert("p_Pa".into(), json!(pr.p));
    m.insert("p_bar".into(), json!(pr.p / 1e5));
    m.insert("Z".into(), json!(pr.z));
    m.insert("c_m_s".into(), json!(pr.c));
    m.insert("cp_J_kgK".into(), json!(pr.cp));
    m.insert("cv_J_kgK".into(), json!(pr.cv));
    m.insert("cp0_J_kgK".into(), json!(eos::cp0(pr.t)));
    m.insert("s_J_kgK".into(), json!(pr.s_raw - off.1));
    m.insert("h_J_kg".into(), json!(pr.h_raw - off.0));
    m.insert("Gamma".into(), json!(pr.gamma));
    m
}

/// Phase label of a single-phase state at (T, ρ) and whether it lies inside the dome.
fn classify(t: f64, rho: f64, crit: &solve::Critical) -> (String, Option<solve::Sat>) {
    if t >= crit.t {
        return ("supercritical".into(), None);
    }
    match solve::saturation(t) {
        None => ("supercritical".into(), None),
        Some(sat) => {
            let label = if rho <= sat.rho_vap {
                "vapor"
            } else if rho >= sat.rho_liq {
                "liquid"
            } else {
                "inside_dome"
            };
            (label.into(), Some(sat))
        }
    }
}

pub(crate) fn dispatch(inputs: &Map<String, Value>) -> Result<Value, Refusal> {
    let mode = inputs.get("mode").and_then(Value::as_str).unwrap_or("t_rho").to_string();
    let mut warnings: Vec<String> = vec![];
    let crit = solve::critical();
    let mut out = Map::new();
    out.insert("mode".into(), json!(mode));
    match mode.as_str() {
        "t_rho" => {
            let t = num(inputs, "T_K", &mode)?;
            let rho = num(inputs, "rho_kg_m3", &mode)?;
            check_t(t, &mut warnings)?;
            if !(rho > 0.0) {
                return Err(refuse(format!("rho_kg_m3 = {rho} must be positive"), None));
            }
            if rho > solve::DELTA_MAX * eos::RHOC {
                return Err(refuse(format!("rho_kg_m3 = {rho} is above {:.1} kg/m^3, denser than any D6 liquid in range", solve::DELTA_MAX * eos::RHOC), None));
            }
            let pr = eos::props(t, rho);
            check_p(pr.p, "the pressure at this (T, rho)")?;
            let (phase, sat) = classify(t, rho, &crit);
            if phase == "inside_dome" {
                let s = sat.unwrap();
                let metastable = rho < s.spin.d_vap * eos::RHOC || rho > s.spin.d_liq * eos::RHOC;
                if !metastable {
                    return Err(refuse(
                        format!(
                            "(T, rho) = ({t} K, {rho} kg/m^3) lies between the vapour and liquid spinodals, where the EoS has no physical single-phase state (saturated densities at this T are {:.6} and {:.6} kg/m^3)",
                            s.rho_vap, s.rho_liq
                        ),
                        Some("the equilibrium state is a two-phase mixture; use mode sat_t"),
                    ));
                }
                warnings.push(format!(
                    "metastable: rho lies between the saturated vapour ({:.6} kg/m^3) and liquid ({:.6} kg/m^3) densities at this T; the equilibrium state is two-phase and these are single-phase continuation values",
                    s.rho_vap, s.rho_liq
                ));
            }
            critical_warning(t, rho, &crit, &mut warnings);
            out.insert("phase".into(), json!(phase));
            out.extend(single(&pr, reference_offsets()));
            if let Some(s) = sat {
                out.insert("p_sat_Pa".into(), json!(s.p));
            }
        }
        "t_p" => {
            let t = num(inputs, "T_K", &mode)?;
            let p = num(inputs, "p_bar", &mode)? * 1e5;
            check_t(t, &mut warnings)?;
            check_p(p, "p_bar")?;
            let want = inputs.get("phase").and_then(Value::as_str).unwrap_or("auto").to_string();
            if !matches!(want.as_str(), "auto" | "vapor" | "liquid") {
                return Err(refuse(format!("phase = `{want}` is not one of auto, vapor, liquid"), None));
            }
            let (rho, phase) = if t >= crit.t {
                let top = eos::pressure(t, solve::DELTA_MAX * eos::RHOC);
                if p > top {
                    return Err(refuse(format!("p_bar = {} needs a density above {:.1} kg/m^3", p / 1e5, solve::DELTA_MAX * eos::RHOC), None));
                }
                let d = solve::bisect(1e-15, solve::DELTA_MAX, |x| eos::pressure(t, x * eos::RHOC) - p);
                (d * eos::RHOC, "supercritical".to_string())
            } else {
                let sat = solve::saturation(t).ok_or_else(|| refuse(format!("no phase equilibrium found at T_K = {t}, just below the EoS critical temperature {:.6} K", crit.t), None))?;
                out.insert("p_sat_Pa".into(), json!(sat.p));
                let rel = (p - sat.p) / sat.p;
                let branch = match want.as_str() {
                    "vapor" => "vapor",
                    "liquid" => "liquid",
                    _ => {
                        if libm::fabs(rel) <= 1e-9 {
                            return Err(refuse(
                                format!("p_bar = {} equals the saturation pressure at T = {t} K ({:.9} bar) to 1e-9: vapour and liquid coexist and (T, p) does not fix the state", p / 1e5, sat.p / 1e5),
                                Some("give phase = vapor or liquid, or use mode sat_t"),
                            ));
                        }
                        if rel < 0.0 {
                            "vapor"
                        } else {
                            "liquid"
                        }
                    }
                };
                if branch == "vapor" {
                    if p >= sat.spin.p_vap {
                        return Err(refuse(format!("p_bar = {} is above the vapour spinodal pressure at this T ({:.6} bar): no vapour state exists", p / 1e5, sat.spin.p_vap / 1e5), None));
                    }
                    if rel > 0.0 {
                        warnings.push(format!("metastable supersaturated vapour: p is {:.4} % above p_sat at this T", 100.0 * rel));
                    }
                    (solve::rho_vapour(t, p, sat.spin.d_vap), "vapor".to_string())
                } else {
                    if p <= sat.spin.p_liq {
                        return Err(refuse(format!("p_bar = {} is below the liquid spinodal pressure at this T ({:.6} bar): no liquid state exists", p / 1e5, sat.spin.p_liq / 1e5), None));
                    }
                    if rel < 0.0 {
                        warnings.push(format!("metastable superheated liquid: p is {:.4} % below p_sat at this T", -100.0 * rel));
                    }
                    (solve::rho_liquid(t, p, sat.spin.d_liq), "liquid".to_string())
                }
            };
            if want == "auto" && t < crit.t {
                let sat_p = out["p_sat_Pa"].as_f64().unwrap();
                let rel = (p - sat_p) / sat_p;
                if libm::fabs(rel) < 0.01 {
                    warnings.push(format!("p is within {:.4} % of p_sat at this T: the phase chosen ({phase}) flips with a small change of T or p", 100.0 * libm::fabs(rel)));
                }
            }
            let pr = eos::props(t, rho);
            critical_warning(t, rho, &crit, &mut warnings);
            out.insert("phase".into(), json!(phase));
            out.extend(single(&pr, reference_offsets()));
        }
        "sat_t" => {
            let t = num(inputs, "T_K", &mode)?;
            check_t(t, &mut warnings)?;
            if t >= crit.t {
                return Err(refuse(
                    format!("T_K = {t} K is at or above the critical temperature of this EoS, {:.6} K (its own, not the stated 645.78 K): there is no phase equilibrium", crit.t),
                    None,
                ));
            }
            let sat = solve::saturation(t).ok_or_else(|| refuse(format!("no phase equilibrium found at T_K = {t}"), None))?;
            let off = reference_offsets();
            let v = eos::props(t, sat.rho_vap);
            let l = eos::props(t, sat.rho_liq);
            critical_warning(t, sat.rho_vap, &crit, &mut warnings);
            out.insert("phase".into(), json!("saturation"));
            out.insert("T_K".into(), json!(t));
            out.insert("p_sat_Pa".into(), json!(sat.p));
            out.insert("p_sat_bar".into(), json!(sat.p / 1e5));
            out.insert("rho_liq_kg_m3".into(), json!(sat.rho_liq));
            out.insert("rho_vap_kg_m3".into(), json!(sat.rho_vap));
            out.insert("Z_vap".into(), json!(v.z));
            out.insert("Z_liq".into(), json!(l.z));
            out.insert("c_vap_m_s".into(), json!(v.c));
            out.insert("c_liq_m_s".into(), json!(l.c));
            out.insert("Gamma_vap".into(), json!(v.gamma));
            out.insert("Gamma_liq".into(), json!(l.gamma));
            out.insert("h_vap_J_kg".into(), json!(v.h_raw - off.0));
            out.insert("h_liq_J_kg".into(), json!(l.h_raw - off.0));
            out.insert("s_vap_J_kgK".into(), json!(v.s_raw - off.1));
            out.insert("s_liq_J_kgK".into(), json!(l.s_raw - off.1));
        }
        "critical" => {
            out.insert("phase".into(), json!("critical_point"));
            out.insert("T_c_K".into(), json!(crit.t));
            out.insert("p_c_Pa".into(), json!(crit.p));
            out.insert("p_c_bar".into(), json!(crit.p / 1e5));
            out.insert("rho_c_kg_m3".into(), json!(crit.rho));
            out.insert("Z_c".into(), json!(crit.p / (crit.rho * eos::R * crit.t)));
            out.insert("T_reducing_K".into(), json!(eos::TC));
            out.insert("rho_reducing_kg_m3".into(), json!(eos::RHOC));
            out.insert("p_c_stated_Pa".into(), json!(eos::PC_STATED));
            out.insert("molar_mass_kg_mol".into(), json!(eos::MOLAR_MASS));
            out.insert("R_J_kgK".into(), json!(eos::R));
            out.insert("T_bp_stated_K".into(), json!(eos::T_BP));
            out.insert("omega_stated".into(), json!(eos::OMEGA));
        }
        "dew_gamma_min" => {
            let g = |t: f64| -> f64 {
                match solve::saturation(t) {
                    Some(s) => eos::props(t, s.rho_vap).gamma,
                    None => f64::NAN,
                }
            };
            let t_lo = 0.85 * crit.t;
            let t_hi = crit.t - 0.01;
            let n = 150;
            let step = (t_hi - t_lo) / n as f64;
            let grid: Vec<(f64, f64)> = (0..=n).map(|k| {
                let t = t_lo + step * k as f64;
                (t, g(t))
            }).collect();
            if grid.iter().any(|x| !x.1.is_finite()) {
                return Err(refuse("phase equilibrium could not be found at every temperature of the dew-line scan", None));
            }
            let k = (0..=n).fold(0, |b, i| if grid[i].1 < grid[b].1 { i } else { b });
            let a = if k == 0 { t_lo } else { grid[k - 1].0 };
            let b = if k == n { t_hi } else { grid[k + 1].0 };
            let tm = solve::golden_min(a, b, g);
            let s = solve::saturation(tm).ok_or_else(|| refuse(format!("no phase equilibrium found at T = {tm} K"), None))?;
            let gm = eos::props(tm, s.rho_vap).gamma;
            out.insert("phase".into(), json!("saturated_vapor"));
            out.insert("scan_T_K".into(), json!([t_lo, t_hi]));
            out.insert("Gamma_min".into(), json!(gm));
            out.insert("T_at_Gamma_min_K".into(), json!(tm));
            out.insert("p_sat_at_Gamma_min_bar".into(), json!(s.p / 1e5));
            out.insert("rho_vap_at_Gamma_min_kg_m3".into(), json!(s.rho_vap));
            // Where the dew line enters and leaves Γ < 0 (first and last sign change on the grid).
            let neg: Vec<usize> = (0..=n).filter(|&i| grid[i].1 < 0.0).collect();
            if let (Some(&i0), Some(&i1)) = (neg.first(), neg.last()) {
                let enter = if i0 == 0 { None } else { Some(solve::bisect(grid[i0 - 1].0, grid[i0].0, g)) };
                let leave = if i1 == n { None } else { Some(solve::bisect(grid[i1].0, grid[i1 + 1].0, g)) };
                out.insert("T_Gamma0_low_K".into(), json!(enter));
                out.insert("T_Gamma0_high_K".into(), json!(leave));
            } else {
                out.insert("T_Gamma0_low_K".into(), Value::Null);
                out.insert("T_Gamma0_high_K".into(), Value::Null);
            }
        }
        other => {
            return Err(refuse(format!("unknown mode `{other}`"), Some("one of t_rho, t_p, sat_t, critical, dew_gamma_min")));
        }
    }
    out.insert("warnings".into(), json!(warnings));
    Ok(Value::Object(out))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call(v: Value) -> Result<Value, Refusal> {
        dispatch(v.as_object().unwrap())
    }

    fn ok(v: Value) -> Value {
        match call(v) {
            Ok(x) => x,
            Err(e) => panic!("unexpected refusal: {}", e.error),
        }
    }

    /// Γ from the analytic expression against a finite-difference (ρ/c)(∂c/∂ρ)_s along the
    /// isentrope (T found by bisection on s at each density).
    #[test]
    fn gamma_analytic_matches_finite_difference() {
        for &(t, rho) in &[(642.34, 186.11), (637.2, 127.54), (600.0, 20.0), (500.0, 800.0), (650.0, 250.0)] {
            let p0 = eos::props(t, rho);
            let c_on_isentrope = |r: f64| {
                let tt = solve::bisect(t - 20.0, t + 20.0, |x| eos::props(x, r).s_raw - p0.s_raw);
                eos::props(tt, r).c
            };
            let h = rho * 1e-5;
            let dc = (c_on_isentrope(rho + h) - c_on_isentrope(rho - h)) / (2.0 * h);
            let g_fd = 1.0 + rho / p0.c * dc;
            assert!((g_fd - p0.gamma).abs() < 1e-5, "T={t} rho={rho}: analytic {} fd {}", p0.gamma, g_fd);
        }
    }

    /// cv, cp and p against finite differences of the Helmholtz energy pieces.
    #[test]
    fn derivatives_consistent() {
        let (t, rho) = (630.0, 150.0);
        let pr = eos::props(t, rho);
        let ht = 1e-4;
        let s_p = eos::props(t + ht, rho).s_raw;
        let s_m = eos::props(t - ht, rho).s_raw;
        let cv_fd = t * (s_p - s_m) / (2.0 * ht);
        assert!((cv_fd - pr.cv).abs() / pr.cv < 1e-7, "cv {} vs {}", pr.cv, cv_fd);
        let hr = 1e-4;
        let dp = (eos::pressure(t, rho + hr) - eos::pressure(t, rho - hr)) / (2.0 * hr);
        let pr_an = eos::p_and_derivs(t, rho).1;
        assert!((dp - pr_an).abs() / pr_an < 1e-7);
    }

    #[test]
    fn saturation_is_phase_equilibrium() {
        for &t in &[270.2, 300.0, 450.0, 600.0, 640.0, 645.7] {
            let s = solve::saturation(t).unwrap();
            let pl = eos::pressure(t, s.rho_liq);
            let pv = eos::pressure(t, s.rho_vap);
            // The liquid branch is so steep that one ulp of ρ moves p by more than p_sat at low T:
            // hold the liquid to its density resolution, the vapour to p.
            let (_, dpdr, _) = eos::p_and_derivs(t, s.rho_liq);
            assert!((pl - s.p).abs() <= 1e-9 * s.p + 8.0 * f64::EPSILON * s.rho_liq * dpdr, "T={t}: liquid p {pl} vs {}", s.p);
            assert!((pv - s.p).abs() / s.p < 1e-9, "T={t}: vapour p {pv} vs {}", s.p);
            assert!(s.p < s.spin.p_vap && s.rho_vap < s.spin.d_vap * eos::RHOC && s.rho_liq > s.spin.d_liq * eos::RHOC, "T={t}");
            let dg = eos::g_part(t, s.rho_liq) - eos::g_part(t, s.rho_vap);
            assert!(dg.abs() < 1e-9, "T={t} dg={dg}");
            assert!(s.rho_liq > s.rho_vap);
        }
    }

    #[test]
    fn critical_point_is_stationary() {
        let c = solve::critical();
        let (_, pr, prr) = eos::p_and_derivs(c.t, c.rho);
        assert!(pr.abs() < 1e-6 * eos::R * c.t, "p_rho {pr}");
        assert!(prr.abs() * c.rho < 1e-3 * eos::R * c.t, "p_rhorho {prr}");
    }

    #[test]
    fn t_p_round_trip_both_phases() {
        for &(t, rho) in &[(600.0, 15.0), (600.0, 600.0), (660.0, 200.0), (300.0, 970.0), (450.0, 850.0)] {
            let p = eos::pressure(t, rho);
            let v = ok(json!({"mode": "t_p", "T_K": t, "p_bar": p / 1e5}));
            let got = v["rho_kg_m3"].as_f64().unwrap();
            assert!((got - rho).abs() / rho < 1e-10, "T={t}: {got} vs {rho}");
        }
    }

    #[test]
    fn refusals_name_input_and_limit() {
        let e = call(json!({"mode": "t_rho", "T_K": 700.0, "rho_kg_m3": 10.0})).err().unwrap();
        assert!(e.error.contains("T_K") && e.error.contains("673"));
        let e = call(json!({"mode": "t_rho", "T_K": 260.0, "rho_kg_m3": 10.0})).err().unwrap();
        assert!(e.error.contains("T_K") && e.error.contains("270.15"));
        let e = call(json!({"mode": "t_p", "T_K": 400.0, "p_bar": 400.0})).err().unwrap();
        assert!(e.error.contains("p_bar") && e.error.contains("30 MPa"));
        let e = call(json!({"mode": "sat_t", "T_K": 646.0})).err().unwrap();
        assert!(e.error.contains("critical temperature"));
        // Exactly on the saturation line: refused unless a phase is given.
        let s = solve::saturation(600.0).unwrap();
        let e = call(json!({"mode": "t_p", "T_K": 600.0, "p_bar": s.p / 1e5})).err().unwrap();
        assert!(e.error.contains("saturation pressure"));
        let v = ok(json!({"mode": "t_p", "T_K": 600.0, "p_bar": s.p / 1e5, "phase": "vapor"}));
        assert!((v["rho_kg_m3"].as_f64().unwrap() - s.rho_vap).abs() / s.rho_vap < 1e-9);
        // Between the spinodals.
        let e = call(json!({"mode": "t_rho", "T_K": 600.0, "rho_kg_m3": 300.0})).err().unwrap();
        assert!(e.error.contains("spinodals"));
        // Below the cp0 range: warns.
        let v = ok(json!({"mode": "t_rho", "T_K": 271.0, "rho_kg_m3": 1e-6}));
        assert!(v["warnings"].as_array().unwrap().iter().any(|w| w.as_str().unwrap().contains("273 K")));
    }

    #[test]
    fn reference_state_zero_at_nbp() {
        let v = ok(json!({"mode": "sat_t", "T_K": eos::T_BP}));
        assert!(v["h_liq_J_kg"].as_f64().unwrap().abs() < 1e-6);
        assert!(v["s_liq_J_kgK"].as_f64().unwrap().abs() < 1e-9);
    }
}
