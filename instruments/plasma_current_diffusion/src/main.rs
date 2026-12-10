//! Invntr instrument: Spitzer resistivity of a plasma, the resistive current-diffusion time of a
//! tokamak-like column, the number of those times in a pulse, and the loop voltage and
//! volt-seconds an inductive (transformer) drive would need.
//!
//! Sources (pages in NOTES.md):
//! - η⊥ = m_e/(n e^2 τ_e) with τ_e from the NRL Plasma Formulary 2019 p. 36 (p. 29 prints
//!   1.03e-2 Z lnΛ T^-3/2 Ω cm); η∥ = 0.51 η⊥ (p. 37, Z = 1); linear in Z_eff for impurities
//!   (Wesson, Tokamaks 3rd ed. p. 72, via the MIT MFE Formulary 2014 Sec. 5.6.1).
//! - Electron-ion Coulomb logarithm, NRL Plasma Formulary 2019 p. 34.
//! - τ_R = μ0 a^2/η, Fitzpatrick, Nucl. Fusion 66, 016012 (2026) Eq. (14) (journal numbering).
//! - Neoclassical factor 1/(1 - (r/R0)^1/2)^2 and its volume average 1/(1 - 1.31 ε^1/2 + 0.46 ε),
//!   Freidberg, Plasma Physics and Fusion Energy pp. 538-539, via the MIT MFE Formulary Sec. 10.7.
//! - Plasma inductance μ0 R0 (ln(8 R0/a) - 2 + l_i/2), Freidberg p. 281, via MFE Formulary Sec. 10.3.

use serde_json::{json, Map, Value};
use std::fs;
use std::process;

/// CODATA 2018 / SI 2019.
const E: f64 = 1.602176634e-19;
const ME: f64 = 9.1093837015e-31;
const EPS0: f64 = 8.8541878128e-12;
const MU0: f64 = 1.25663706212e-6;
/// Parallel/perpendicular Spitzer ratio for Z = 1 (NRL Formulary 2019 p. 37; Wesson p. 71).
const PAR: f64 = 0.51;

struct Refusal {
    error: String,
    hint: Option<String>,
}

/// Largest r/R0 at which the local neoclassical factor is offered (Freidberg p. 538 is a
/// large-aspect-ratio estimate; at 0.5 the factor is already 11.7, and it diverges at 1).
const LOCAL_RR0_MAX: f64 = 0.5;

fn refuse(error: impl Into<String>, hint: &str) -> Refusal {
    Refusal { error: error.into(), hint: if hint.is_empty() { None } else { Some(hint.to_string()) } }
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
    match compute(inputs) {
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

fn num_req(inp: &Map<String, Value>, key: &str, hint: &str) -> Result<f64, Refusal> {
    match inp.get(key).and_then(Value::as_f64) {
        Some(x) if x.is_finite() => Ok(x),
        _ => Err(refuse(format!("`{key}` is required (a finite number)"), hint)),
    }
}

fn num_opt(inp: &Map<String, Value>, key: &str) -> Result<Option<f64>, Refusal> {
    match inp.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => match v.as_f64() {
            Some(x) if x.is_finite() => Ok(Some(x)),
            _ => Err(refuse(format!("`{key}` must be a finite number"), "")),
        },
    }
}

fn in_range(x: f64, key: &str, lo: f64, hi: f64, hint: &str) -> Result<f64, Refusal> {
    if !(lo..=hi).contains(&x) {
        return Err(refuse(format!("{key} = {x} is outside {lo}-{hi}"), hint));
    }
    Ok(x)
}

fn positive(x: Option<f64>, key: &str) -> Result<Option<f64>, Refusal> {
    match x {
        Some(v) if !(v > 0.0) => Err(refuse(format!("{key} = {v} must be above 0"), "")),
        _ => Ok(x),
    }
}

/// Electron-ion Coulomb logarithm, NRL Plasma Formulary 2019 p. 34 (n_e in cm^-3, T_e in eV).
/// Valid for T_e above T_i m_e/m_i (the third NRL branch, for very cold electrons, is not used).
fn coulomb_log(te_ev: f64, ne_m3: f64, z: f64) -> f64 {
    let n_cm = ne_m3 * 1e-6;
    if te_ev < 10.0 * z * z {
        23.0 - libm::log(libm::sqrt(n_cm) * z * libm::pow(te_ev, -1.5))
    } else {
        24.0 - libm::log(libm::sqrt(n_cm) / te_ev)
    }
}

/// η⊥ = m_e/(n e^2 τ_e) = Z e^2 m_e^1/2 lnΛ / (6 √2 π^3/2 ε0^2 T^3/2), with τ_e of NRL p. 36 in SI
/// and the linear Z_eff of Wesson p. 72.
fn eta_perp(te_ev: f64, z: f64, ln_l: f64) -> f64 {
    let t = te_ev * E;
    let pi32 = libm::pow(std::f64::consts::PI, 1.5);
    z * E * E * libm::sqrt(ME) * ln_l / (6.0 * libm::sqrt(2.0) * pi32 * EPS0 * EPS0 * libm::pow(t, 1.5))
}

fn compute(inp: &Map<String, Value>) -> Result<Map<String, Value>, Refusal> {
    let mut warnings: Vec<String> = vec![];
    let te_kev = num_req(inp, "electron_temperature_keV", "electron temperature in keV")?;
    let te_kev = in_range(te_kev, "electron_temperature_keV", 0.001, 100.0, "use 0.001-100 keV (1 eV-100 keV)")?;
    let ne = num_req(inp, "electron_density_m3", "electron density in m^-3 (it enters only the Coulomb logarithm)")?;
    let ne = in_range(ne, "electron_density_m3", 1e14, 1e26, "use 1e14-1e26 m^-3")?;
    let z = in_range(num_opt(inp, "Z_eff")?.unwrap_or(1.0), "Z_eff", 1.0, 10.0, "Z_eff = 1 is pure hydrogen; tokamak cores are typically 1.2-2.5")?;
    let te_ev = te_kev * 1000.0;

    let (ln_l, ln_given) = match num_opt(inp, "coulomb_logarithm")? {
        Some(l) => (in_range(l, "coulomb_logarithm", 2.0, 40.0, "typical plasmas have 10-20")?, true),
        None => (coulomb_log(te_ev, ne, z), false),
    };
    if !ln_given && ln_l < 2.0 {
        return Err(refuse(
            format!("the Coulomb logarithm here is {ln_l:.3}: the plasma is too cold or too dense for Spitzer theory (NRL Formulary p. 34: it fails when lnΛ ~ 1)"),
            "raise the temperature or lower the density",
        ));
    }
    if ln_l < 10.0 {
        warnings.push(format!("Coulomb logarithm {ln_l:.3} is below 10: corrections are O(1/lnΛ), so the resistivity is good only to about 10 % or worse (NRL Formulary p. 34)"));
    }

    let a = positive(num_opt(inp, "minor_radius_m")?, "minor_radius_m")?;
    if let Some(a) = a {
        in_range(a, "minor_radius_m", 1e-3, 20.0, "")?;
    }
    let kappa = in_range(num_opt(inp, "elongation")?.unwrap_or(1.0), "elongation", 1.0, 3.0, "1 is a circular cross-section; tokamaks use 1-2.2")?;
    let r0 = positive(num_opt(inp, "major_radius_m")?, "major_radius_m")?;
    if let (Some(r0), Some(a)) = (r0, a) {
        if r0 <= a {
            return Err(refuse(format!("major_radius_m = {r0} must exceed minor_radius_m = {a}"), ""));
        }
    }
    let neo = inp.get("neoclassical").and_then(Value::as_str).unwrap_or("none");
    let neo_factor = match neo {
        "none" => 1.0,
        "local" => {
            let Some(r0) = r0 else {
                return Err(refuse("neoclassical = local needs major_radius_m", ""));
            };
            let Some(r) = positive(num_opt(inp, "neoclassical_radius_m")?, "neoclassical_radius_m")? else {
                return Err(refuse("neoclassical = local needs neoclassical_radius_m, the minor radius r where the resistivity is evaluated", ""));
            };
            if let Some(a) = a {
                if r > a {
                    return Err(refuse(format!("neoclassical_radius_m = {r} is outside the plasma (minor_radius_m = {a})"), ""));
                }
            }
            if r / r0 > LOCAL_RR0_MAX {
                return Err(refuse(
                    format!("neoclassical = local at r/R0 = {:.4} is refused: Freidberg's factor 1/(1 - (r/R0)^1/2)^2 (p. 538) is a large-aspect-ratio estimate and grows without bound as r/R0 approaches 1 (it is {:.3e} here); this instrument offers it up to r/R0 = {LOCAL_RR0_MAX} (factor 11.7)", r / r0, 1.0 / libm::pow(1.0 - libm::sqrt(r / r0), 2.0)),
                    "use neoclassical = volume_average, or evaluate the local factor at a smaller r/R0",
                ));
            }
            1.0 / libm::pow(1.0 - libm::sqrt(r / r0), 2.0)
        }
        "volume_average" => {
            let (Some(r0), Some(a)) = (r0, a) else {
                return Err(refuse("neoclassical = volume_average needs major_radius_m and minor_radius_m", ""));
            };
            let eps = a / r0;
            if eps > 0.5 {
                warnings.push(format!("a/R0 = {eps:.3} is beyond the large-aspect-ratio range of the averaged neoclassical factor (Freidberg p. 539): only indicative"));
            }
            1.0 / (1.0 - 1.31 * libm::sqrt(eps) + 0.46 * eps)
        }
        other => return Err(refuse(format!("unknown neoclassical option `{other}`"), "use none, local or volume_average")),
    };

    let ep = eta_perp(te_ev, z, ln_l);
    let epar = PAR * ep;
    let eta = epar * neo_factor;

    let mut m = Map::new();
    m.insert("electron_temperature_keV".into(), json!(te_kev));
    m.insert("electron_density_m3".into(), json!(ne));
    m.insert("Z_eff".into(), json!(z));
    m.insert("coulomb_logarithm".into(), json!(ln_l));
    m.insert("coulomb_logarithm_source".into(), json!(if ln_given { "input" } else if te_ev < 10.0 * z * z { "NRL p. 34, T_e < 10 Z^2 eV" } else { "NRL p. 34, T_e > 10 Z^2 eV" }));
    m.insert("eta_perp_spitzer_ohm_m".into(), json!(ep));
    m.insert("eta_parallel_spitzer_ohm_m".into(), json!(epar));
    m.insert("neoclassical".into(), json!(neo));
    m.insert("neoclassical_factor".into(), json!(neo_factor));
    m.insert("eta_ohm_m".into(), json!(eta));

    let pulse = positive(num_opt(inp, "pulse_length_s")?, "pulse_length_s")?;
    if let Some(a) = a {
        let tau = MU0 * a * a / eta;
        let tau_k = MU0 * kappa * a * a / eta;
        m.insert("minor_radius_m".into(), json!(a));
        m.insert("elongation".into(), json!(kappa));
        m.insert("tau_R_s".into(), json!(tau));
        m.insert("tau_R_elongated_s".into(), json!(tau_k));
        if let Some(p) = pulse {
            m.insert("pulse_length_s".into(), json!(p));
            m.insert("n_tau_R_in_pulse".into(), json!(p / tau));
            m.insert("n_tau_R_elongated_in_pulse".into(), json!(p / tau_k));
        }
    } else if pulse.is_some() {
        warnings.push("pulse_length_s needs minor_radius_m to count diffusion times; none counted".to_string());
    }

    let current = positive(num_opt(inp, "plasma_current_MA")?, "plasma_current_MA")?;
    if let Some(i) = current {
        in_range(i, "plasma_current_MA", 1e-6, 30.0, "")?;
    }
    let li = in_range(num_opt(inp, "internal_inductance")?.unwrap_or(0.8), "internal_inductance", 0.3, 3.0, "normalised internal inductance l_i, typically 0.7-1.2")?;
    let flux_avail = positive(num_opt(inp, "available_flux_Vs")?, "available_flux_Vs")?;
    match (r0, a) {
        (Some(r0), Some(a)) => {
            let rp = eta * 2.0 * r0 / (a * a * kappa);
            let le = MU0 * r0 * (libm::log(8.0 * r0 / a) - 2.0);
            let lint = MU0 * r0 * li / 2.0;
            m.insert("major_radius_m".into(), json!(r0));
            m.insert("internal_inductance".into(), json!(li));
            m.insert("plasma_resistance_ohm".into(), json!(rp));
            m.insert("L_external_H".into(), json!(le));
            m.insert("L_internal_H".into(), json!(lint));
            m.insert("L_plasma_H".into(), json!(le + lint));
            if a / r0 > 0.5 {
                warnings.push(format!("a/R0 = {:.3}: the inductance formula is for large aspect ratio (Freidberg p. 281); treat it as an estimate", a / r0));
            }
            if let Some(i_ma) = current {
                let i = i_ma * 1e6;
                let v = rp * i;
                let flux_ind = (le + lint) * i;
                m.insert("plasma_current_MA".into(), json!(i_ma));
                m.insert("loop_voltage_V".into(), json!(v));
                m.insert("ohmic_power_W".into(), json!(v * i));
                m.insert("flux_inductive_Vs".into(), json!(flux_ind));
                if let Some(p) = pulse {
                    m.insert("flux_resistive_Vs".into(), json!(v * p));
                    m.insert("flux_total_Vs".into(), json!(v * p + flux_ind));
                }
                if let Some(f) = flux_avail {
                    m.insert("available_flux_Vs".into(), json!(f));
                    let left = f - flux_ind;
                    if left > 0.0 {
                        m.insert("inductive_flat_top_limit_s".into(), json!(left / v));
                    } else {
                        m.insert("inductive_flat_top_limit_s".into(), json!(0.0));
                        warnings.push(format!("available_flux_Vs = {f} V s does not even cover the inductive flux L_p I = {flux_ind:.4} V s needed to set up the current"));
                    }
                    if let Some(p) = pulse {
                        m.insert("flux_fraction_of_available".into(), json!((v * p + flux_ind) / f));
                    }
                }
            }
        }
        _ => {
            if current.is_some() || flux_avail.is_some() {
                warnings.push("loop voltage and volt-seconds need major_radius_m and minor_radius_m; none computed".to_string());
            }
        }
    }
    m.insert(
        "model".into(),
        json!(format!(
            "Spitzer parallel resistivity 0.51 m_e/(n_e e^2 tau_e), linear in Z_eff, flat T_e; tau_R = mu0 a^2/eta (Fitzpatrick 2026, Nucl. Fusion 66 016012, Eq. 14) and tau_R_elongated = mu0 kappa a^2/eta (area-equivalent radius a sqrt(kappa), an approximation of this instrument); neoclassical: {neo} (the options are Freidberg's collisionless, banana-regime estimates; at higher collisionality the true factor is smaller); resistance 2 eta R0/(a^2 kappa) with uniform current; loop voltage and volt-seconds assume ALL current is driven inductively (bootstrap and wave-driven current, not modelled, lower what a transformer must supply); inductance mu0 R0 (ln(8R0/a) - 2 + l_i/2), circular, no ramp-up (Ejima) loss"
        )),
    );
    m.insert("all_ok".into(), json!(warnings.is_empty()));
    m.insert("warnings".into(), json!(warnings));
    Ok(m)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_neoclassical_refused_near_the_axis_limit() {
        let m = |rr: f64| serde_json::json!({"electron_temperature_keV": 1.0, "electron_density_m3": 1e19, "minor_radius_m": 0.999, "major_radius_m": 1.0, "neoclassical": "local", "neoclassical_radius_m": rr}).as_object().unwrap().clone();
        assert!(compute(&m(0.999)).err().expect("r/R0 = 0.999 must be refused").error.contains("r/R0"));
        assert!(compute(&m(0.6)).is_err());
        let ok = compute(&m(0.5)).ok().expect("r/R0 = 0.5 is offered");
        assert!((ok["neoclassical_factor"].as_f64().unwrap() - 1.0 / (1.0 - 0.5f64.sqrt()).powi(2)).abs() < 1e-9);
    }

    #[test]
    fn nrl_perp_coefficient() {
        // NRL p. 29: 1.03e-2 Ω cm = 1.03e-4 Ω m at Z = 1, lnΛ = 1, T = 1 eV.
        let x = eta_perp(1.0, 1.0, 1.0);
        assert!((x / 1.03e-4 - 1.0).abs() < 2e-3, "{x}");
    }

    #[test]
    fn coulomb_log_branches_meet_near_threshold() {
        // At T = 10 Z^2 eV the two NRL branches differ by 1 - ln(10^1/2) = -0.151.
        let lo = 23.0 - libm::log(libm::sqrt(1e13) * libm::pow(10.0, -1.5));
        let hi = 24.0 - libm::log(libm::sqrt(1e13) / 10.0);
        assert!((hi - lo - (1.0 - 0.5 * libm::log(10.0))).abs() < 1e-12);
    }
}
