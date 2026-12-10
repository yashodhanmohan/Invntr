//! Invntr instrument: zero-dimensional steady-state power balance of a thermonuclear D-T plasma.
//!
//! Given the D-T reactivity <σv> (an input, so it chains from a reactivity instrument), one
//! temperature for ions and electrons, the electron density and the ENERGY CONFINEMENT TIME, it
//! gives the fusion, alpha, bremsstrahlung and conduction power densities, the plasma's own gain
//! Q, and the n·τ_E and triple product needed at that temperature for Q = 1, Q = 10, ignition and
//! an optional target Q. A `scan` mode takes a reactivity curve and finds the minima.
//!
//! Model and sources (see NOTES.md for pages and equations):
//! - Power balance P_ext + P_α = P_B + 3nT/τ_E and the required n·τ_E, Wurzel & Hsu, Phys. Plasmas
//!   29, 062103 (2022), Eqs. (6), (7), (11), (16), (22).
//! - Bremsstrahlung C_B = 5.34e-37 W m^3 keV^-1/2 (Wurzel & Hsu Eq. 7; NRL Plasma Formulary 2019
//!   p. 58 Eq. 30 gives 1.69e-32 W cm^3 eV^-1/2 = 5.344e-37 in these units); optional relativistic
//!   factor γ(Z_eff), Wurzel & Hsu Eqs. (D1)-(D2).
//! - D + T → α (3.5 MeV) + n (14.1 MeV), NRL Plasma Formulary 2019 p. 44; Wurzel & Hsu Eq. (1).
//! - Fuel dilution by one impurity species, MIT MFE Formulary 2014 Sec. 12.2.1.

use serde_json::{json, Map, Value};
use std::fs;
use std::process;

/// Joules per MeV and per keV (exact, SI 2019).
const MEV_J: f64 = 1.602176634e-13;
const KEV_J: f64 = 1.602176634e-16;
/// D-T fusion energy and alpha energy, MeV (NRL Formulary 2019 p. 44; Wurzel & Hsu Eq. 1).
const E_FUS_MEV: f64 = 17.6;
const E_ALPHA_MEV: f64 = 3.5;
/// Bremsstrahlung coefficient, W m^3 keV^-1/2 (Wurzel & Hsu Eq. 7).
const C_B: f64 = 5.34e-37;
/// Electron rest energy, keV (CODATA 2018).
const ME_C2_KEV: f64 = 510.99895;

const T_MIN: f64 = 0.1;
const T_MAX: f64 = 100.0;
const N_MIN: f64 = 1e15;
const N_MAX: f64 = 1e23;
/// Largest energy confinement time in Wurzel & Hsu Table VI is τ_E* = 0.8 s (JET 1991, shots
/// 26087/26095); τ_E* = W/P_heat is below the measured τ_E = W/(P_heat - dW/dt) while the plasma
/// heats (their Eqs. 49, 53). Warned above 1 s.
const TAU_WARN: f64 = 1.0;
/// ITER's design value is 3.7 s (ITER FDR Plant Description Document ch. 4, Table 4.3.1-1);
/// refused above 10 s.
const TAU_MAX: f64 = 10.0;
/// Highest D-T reactivity on the Bosch-Hale curve is about 8.95e-22 m^3/s near 67 keV; a larger
/// input is warned.
const SIGV_WARN: f64 = 1.0e-21;
/// Kelvin per keV, from the exact SI values of e and k_B.
const KEV_K: f64 = 1.0e3 * 1.602176634e-19 / 1.380649e-23;
/// A reactivity declared as evaluated at a temperature more than 0.1 % away from temperature_keV
/// is refused: near 1 keV a 0.1 % temperature error moves the D-T reactivity by about 0.6 %.
const PAIR_TOL: f64 = 1.0e-3;
/// Plausibility band against the Bosch-Hale Maxwellian D-T reactivity at temperature_keV: a factor
/// 10 either way is warned (a cm^3/s value typed as m^3/s is 1e6 too large; a 15 keV value paired
/// with 0.9 keV is 7.7e4 too large). Used only to warn, never in the balance.
const PLAUS_FACTOR: f64 = 10.0;
/// Bosch-Hale (1992) D-T coefficients as printed in the MIT MFE Formulary 2014, Sec. 11 (the same
/// numbers as TRITA-ALF-2003-02 and arXiv:2506.06672), valid 0.2-100 keV.
const BH_BG: f64 = 34.3827;
const BH_MRC2: f64 = 1124656.0;
const BH_C: [f64; 7] = [1.17302e-9, 1.51361e-2, 7.51886e-2, 4.60643e-3, 1.35000e-2, -1.06750e-4, 1.36600e-5];

struct Refusal {
    error: String,
    hint: Option<String>,
}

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

// ---------------------------------------------------------------------------------------------
// Input reading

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

fn bool_opt(inp: &Map<String, Value>, key: &str, default: bool) -> Result<bool, Refusal> {
    match inp.get(key) {
        None | Some(Value::Null) => Ok(default),
        Some(Value::Bool(b)) => Ok(*b),
        _ => Err(refuse(format!("`{key}` must be true or false"), "")),
    }
}

fn arr(inp: &Map<String, Value>, key: &str) -> Result<Vec<f64>, Refusal> {
    let Some(a) = inp.get(key).and_then(Value::as_array) else {
        return Err(refuse(format!("mode `scan` needs `{key}` (a list of numbers)"), "give scan_temperature_keV and scan_reactivity_m3_s as lists of the same length"));
    };
    a.iter()
        .map(|v| v.as_f64().filter(|x| x.is_finite()).ok_or_else(|| refuse(format!("`{key}` holds a value that is not a finite number"), "")))
        .collect()
}

/// Bosch-Hale Maxwellian D-T reactivity in m^3/s at t keV; None outside the fit's 0.2-100 keV.
fn bosch_hale_dt(t: f64) -> Option<f64> {
    if !(0.2..=100.0).contains(&t) {
        return None;
    }
    let [c1, c2, c3, c4, c5, c6, c7] = BH_C;
    let theta = t / (1.0 - t * (c2 + t * (c4 + t * c6)) / (1.0 + t * (c3 + t * (c5 + t * c7))));
    let xi = libm::cbrt(BH_BG * BH_BG / (4.0 * theta));
    Some(c1 * theta * libm::sqrt(xi / (BH_MRC2 * t * t * t)) * libm::exp(-3.0 * xi) * 1e-6)
}

/// The reactivity over the Bosch-Hale D-T value at t, and whether it lies within PLAUS_FACTOR of it
/// (zero is accepted: it is the deliberate no-fusion limit). (None, None) where the fit is undefined.
fn plausibility(t: f64, sigv: f64) -> (Option<f64>, Option<bool>) {
    match bosch_hale_dt(t) {
        Some(bh) => {
            let r = sigv / bh;
            (Some(r), Some(sigv == 0.0 || (r >= 1.0 / PLAUS_FACTOR && r <= PLAUS_FACTOR)))
        }
        None => (None, None),
    }
}

/// Refuses a reactivity declared as evaluated at a temperature (kelvin) that is not the plasma's.
fn check_pairing(t: f64, t_k: f64, what: &str) -> Result<f64, Refusal> {
    if !(t_k > 0.0) {
        return Err(refuse(format!("{what} = {t_k} K must be above 0"), ""));
    }
    let tr = t_k / KEV_K;
    if (tr / t - 1.0).abs() > PAIR_TOL {
        return Err(refuse(
            format!("the reactivity was evaluated at {tr:.6} keV ({what} = {t_k} K) but the plasma temperature is {t} keV: they differ by {:.3} %, more than the {} % allowed. This model uses one temperature, and the D-T reactivity changes steeply with it (about 6 % per 1 % near 1 keV), so a reactivity from another temperature gives a wrong answer, not an approximate one", 100.0 * (tr / t - 1.0), 100.0 * PAIR_TOL),
            "evaluate the reactivity at the plasma temperature (e.g. chain both from the same reactivity run: temperature from its ion temperature, reactivity_temperature_K from its ion_temperature_K)",
        ));
    }
    Ok(tr)
}

const PAIRING_LIMIT: &str = "the reactivity is an input: this instrument cannot itself tell at what temperature it was evaluated";

fn check_t(t: f64, what: &str) -> Result<(), Refusal> {
    if !(T_MIN..=T_MAX).contains(&t) {
        return Err(refuse(
            format!("{what} = {t} keV is outside {T_MIN}-{T_MAX} keV, the range this model is offered for (the Bosch-Hale D-T reactivity fit is valid 0.2-100 keV; bremsstrahlung here is the non-relativistic form unless relativistic_bremsstrahlung is set)"),
            "use a temperature between 0.1 and 100 keV",
        ));
    }
    Ok(())
}

/// Plasma composition and loss options shared by both modes.
struct Mix {
    z_eff: f64,
    impurity_charge: Option<f64>,
    tritium_fraction: f64,
    brems: bool,
    relativistic: bool,
    /// n_fuel / n_e and n_i(total) / n_e.
    fuel: f64,
    ions: f64,
}

fn read_mix(inp: &Map<String, Value>, warnings: &mut Vec<String>) -> Result<Mix, Refusal> {
    let z_eff = num_opt(inp, "Z_eff")?.unwrap_or(1.0);
    if !(1.0..=10.0).contains(&z_eff) {
        return Err(refuse(format!("Z_eff = {z_eff} is outside 1-10"), "Z_eff = 1 is a pure hydrogenic plasma; tokamak cores are typically 1.2-2.5"));
    }
    let impurity_charge = num_opt(inp, "impurity_charge")?;
    if let Some(zi) = impurity_charge {
        if zi.fract() != 0.0 || !(2.0..=92.0).contains(&zi) {
            return Err(refuse(format!("impurity_charge = {zi} must be a whole charge number from 2 to 92"), "e.g. 2 for helium ash, 4 for beryllium, 6 for carbon, 8 for oxygen, 18 for fully stripped argon"));
        }
        if z_eff > zi {
            return Err(refuse(format!("Z_eff = {z_eff} is above the impurity charge {zi}: a plasma of hydrogen and that impurity cannot reach it"), "raise impurity_charge or lower Z_eff"));
        }
    }
    let tritium_fraction = num_opt(inp, "tritium_fraction")?.unwrap_or(0.5);
    if !(tritium_fraction > 0.0 && tritium_fraction < 1.0) {
        return Err(refuse(format!("tritium_fraction = {tritium_fraction} must be between 0 and 1 (exclusive): n_T/(n_D + n_T)"), "0.5 is the 50:50 D-T mix"));
    }
    let brems = bool_opt(inp, "include_bremsstrahlung", true)?;
    let relativistic = bool_opt(inp, "relativistic_bremsstrahlung", false)?;
    if !brems && relativistic {
        return Err(refuse("relativistic_bremsstrahlung needs include_bremsstrahlung = true", ""));
    }
    let (fuel, ions) = match impurity_charge {
        Some(zi) => {
            let f_imp = (z_eff - 1.0) / (zi * (zi - 1.0));
            let fuel = (zi - z_eff) / (zi - 1.0);
            (fuel, fuel + f_imp)
        }
        None => {
            if z_eff > 1.0 {
                warnings.push(format!("Z_eff = {z_eff} raises bremsstrahlung but, with no impurity_charge given, the fuel is NOT diluted (n_D + n_T = n_e): fusion power is overestimated. Give impurity_charge to dilute the fuel consistently"));
            }
            (1.0, 1.0)
        }
    };
    if !brems {
        warnings.push("bremsstrahlung switched off: losses are conduction only (the classic Lawson/Wesson ignition estimate); real plasmas radiate".to_string());
    }
    Ok(Mix { z_eff, impurity_charge, tritium_fraction, brems, relativistic, fuel, ions })
}

/// γ(Z_eff) of Wurzel & Hsu Eq. (D2): relativistic bremsstrahlung, P_B = C_B n_e^2 T^1/2 γ.
fn gamma_rel(t_kev: f64, z: f64) -> f64 {
    let t = t_kev / ME_C2_KEV;
    z * (1.0 + 1.78 * libm::pow(t, 1.34)) + 2.12 * t * (1.0 + 1.1 * t + t * t - 1.25 * libm::pow(t, 2.5))
}

/// Per-n_e^2 coefficients at one temperature: P_fus = a n_e^2, P_B = b n_e^2, W = c n_e.
struct Coef {
    a: f64,
    b: f64,
    c: f64,
    b_rad_factor: f64,
}

fn coef(t: f64, sigv: f64, mix: &Mix) -> Coef {
    let ft = mix.tritium_fraction;
    let a = ft * (1.0 - ft) * mix.fuel * mix.fuel * sigv * E_FUS_MEV * MEV_J;
    let zfac = if mix.relativistic { gamma_rel(t, mix.z_eff) } else { mix.z_eff };
    let b = if mix.brems { C_B * zfac * libm::sqrt(t) } else { 0.0 };
    let c = 1.5 * (1.0 + mix.ions) * t * KEV_J;
    Coef { a, b, c, b_rad_factor: gamma_rel(t, mix.z_eff) / mix.z_eff }
}

/// Required n_e τ_E for gain 1/q_inv (q_inv = 0: ignition), Wurzel & Hsu Eq. (16) generalised to
/// dilution and Z_eff. None when bremsstrahlung alone outruns the heating at this temperature.
fn required(k: &Coef, q_inv: f64, with_b: bool) -> Option<f64> {
    let den = k.a * (E_ALPHA_MEV / E_FUS_MEV + q_inv) - if with_b { k.b } else { 0.0 };
    if den > 0.0 {
        Some(k.c / den)
    } else {
        None
    }
}

fn opt(x: Option<f64>) -> Value {
    match x {
        Some(v) => json!(v),
        None => Value::Null,
    }
}

fn targets(inp: &Map<String, Value>) -> Result<Vec<(String, f64)>, Refusal> {
    let mut t = vec![("Q1".to_string(), 1.0), ("Q10".to_string(), 0.1), ("ignition".to_string(), 0.0)];
    if let Some(q) = num_opt(inp, "target_Q")? {
        if !(q > 0.0) {
            return Err(refuse(format!("target_Q = {q} must be above 0"), "omit it for ignition, which is always reported"));
        }
        t.push(("target".to_string(), 1.0 / q));
    }
    Ok(t)
}

fn model_text(mix: &Mix, pairing: &str) -> String {
    format!(
        "{pairing}; zero-dimensional steady state; flat profiles; one temperature for ions and electrons; D-T with n_T/(n_D+n_T) = {}; alpha energy {} of {} MeV deposited in the plasma, neutrons escape; losses = conduction W/tau_E{}; no line or synchrotron radiation; W = (3/2)(n_e + n_i)T; Q = P_fus/P_external with all external heating absorbed; {}",
        mix.tritium_fraction,
        E_ALPHA_MEV,
        E_FUS_MEV,
        if mix.brems {
            if mix.relativistic { " + bremsstrahlung C_B Z_eff n_e^2 T^1/2 with the relativistic factor of Wurzel & Hsu Eq. D2" } else { " + non-relativistic bremsstrahlung C_B Z_eff n_e^2 T^1/2 (the relativistic factor, output brems_relativistic_factor, is left out as in the standard D-T Lawson curves)" }
        } else {
            " only (bremsstrahlung off)"
        },
        match mix.impurity_charge {
            Some(z) => format!("fuel diluted by one impurity of charge {z}"),
            None => "no fuel dilution".to_string(),
        }
    )
}

fn dispatch(inp: &Map<String, Value>) -> Result<Map<String, Value>, Refusal> {
    let mode = inp.get("mode").and_then(Value::as_str).unwrap_or("point");
    match mode {
        "point" => point(inp),
        "scan" => scan(inp),
        other => Err(refuse(format!("unknown mode `{other}`"), "use `point` (one plasma) or `scan` (a reactivity curve)")),
    }
}

// ---------------------------------------------------------------------------------------------
// point mode

fn point(inp: &Map<String, Value>) -> Result<Map<String, Value>, Refusal> {
    let mut warnings: Vec<String> = vec![];
    let t = num_req(inp, "temperature_keV", "one temperature in keV for ions and electrons")?;
    check_t(t, "temperature_keV")?;
    let sigv = num_req(inp, "reactivity_m3_s", "the D-T reactivity <σv> at this temperature in m^3/s, e.g. chained from a Bosch-Hale reactivity instrument")?;
    if sigv < 0.0 {
        return Err(refuse(format!("reactivity_m3_s = {sigv} is negative"), "a reactivity is >= 0"));
    }
    if sigv > SIGV_WARN {
        warnings.push(format!("reactivity_m3_s = {sigv:e} is above the largest D-T reactivity (about 8.95e-22 m^3/s near 67 keV, Bosch-Hale): check the units (m^3/s, not cm^3/s)"));
    }
    let paired = match num_opt(inp, "reactivity_temperature_K")? {
        Some(tk) => Some(check_pairing(t, tk, "reactivity_temperature_K")?),
        None => None,
    };
    let (bh_ratio, plausible) = plausibility(t, sigv);
    if plausible == Some(false) {
        warnings.push(format!("reactivity_m3_s = {sigv:e} is {:.3e} times the Bosch-Hale Maxwellian D-T reactivity at {t} keV: check that it was evaluated at this temperature, for D-T, and in m^3/s (a cm^3/s value is 1e6 too large)", bh_ratio.unwrap_or(f64::NAN)));
    }
    let pairing = match paired {
        Some(tr) => format!("{PAIRING_LIMIT}; reactivity_temperature_K declares it was evaluated at {tr} keV, which matches temperature_keV within {} %", 100.0 * PAIR_TOL),
        None => format!("{PAIRING_LIMIT}, and none was declared (reactivity_temperature_K not given): the pairing is the caller's job; the reactivity is only compared with the Bosch-Hale D-T value at temperature_keV, and warned beyond a factor {PLAUS_FACTOR}"),
    };
    let n = num_req(inp, "electron_density_m3", "electron density in m^-3; tokamak cores are 1e19-1e21")?;
    if !(N_MIN..=N_MAX).contains(&n) {
        return Err(refuse(
            format!("electron_density_m3 = {n:e} is outside {N_MIN:e}-{N_MAX:e} m^-3, the range of magnetic-confinement plasmas this steady-state model is for"),
            "inertially confined plasmas (1e30 m^-3 and more) are not steady state: use the Lawson n*tau with the burn time instead",
        ));
    }
    let tau = num_req(inp, "energy_confinement_time_s", "the ENERGY confinement time tau_E = W / P_loss, typically 0.01-1 s; it is NOT the pulse length")?;
    if !(tau > 0.0) {
        return Err(refuse(format!("energy_confinement_time_s = {tau} must be above 0"), ""));
    }
    if tau > TAU_MAX {
        return Err(refuse(
            format!("energy_confinement_time_s = {tau} s is not plausible for a magnetic-confinement plasma: the energy confinement time is how long the plasma would keep its heat if heating stopped (tau_E = W / P_loss), NOT how long the discharge lasts. Published compilations top out near 1 s (Wurzel & Hsu 2022 Table VI lists tau_E* up to 0.8 s, JET 1991; the measured tau_E behind it is somewhat larger while the plasma heats) and ITER is designed for 3.7 s; this instrument refuses more than {TAU_MAX} s"),
            "if you have a pulse length (e.g. 11339 s), pass it as pulse_length_s; for tau_E use a measured value or a confinement scaling such as IPB98(y,2)",
        ));
    }
    if tau > TAU_WARN {
        warnings.push(format!("energy_confinement_time_s = {tau} s is above the values in the Wurzel & Hsu (2022) Table VI compilation (tau_E* up to 0.8 s, JET 1991) and approaches ITER's 3.7 s design. Check that this is tau_E = W/P_loss and not the pulse length"));
    }
    if let Some(p) = num_opt(inp, "pulse_length_s")? {
        if !(p > 0.0) {
            return Err(refuse(format!("pulse_length_s = {p} must be above 0"), ""));
        }
        if tau >= p {
            return Err(refuse(
                format!("energy_confinement_time_s = {tau} s is not shorter than pulse_length_s = {p} s: the energy confinement time is the heat-loss time, which in a steady discharge is much shorter than the pulse"),
                "pass the measured or scaled tau_E, not the pulse length",
            ));
        }
        if p < 10.0 * tau {
            warnings.push(format!("pulse_length_s = {p} s is less than 10 tau_E: the plasma is not in steady state and this power balance (tau >> tau_E, Wurzel & Hsu Sec. III E) does not hold; see their Eq. 13 for the pulsed case"));
        }
    }
    let vol = num_opt(inp, "plasma_volume_m3")?;
    if let Some(v) = vol {
        if !(v > 0.0) {
            return Err(refuse(format!("plasma_volume_m3 = {v} must be above 0"), ""));
        }
    }
    let mix = read_mix(inp, &mut warnings)?;
    let tg = targets(inp)?;
    let k = coef(t, sigv, &mix);
    if !mix.relativistic && mix.brems && k.b_rad_factor > 1.10 {
        warnings.push(format!(
            "at {t} keV the relativistic correction (Wurzel & Hsu Eq. D2) would raise bremsstrahlung by {:.1} %; set relativistic_bremsstrahlung = true to include it (standard D-T Lawson curves leave it out)",
            100.0 * (k.b_rad_factor - 1.0)
        ));
    }

    let p_fus = k.a * n * n;
    let p_alpha = p_fus * E_ALPHA_MEV / E_FUS_MEV;
    let p_br = k.b * n * n;
    let w = k.c * n;
    let p_cond = w / tau;
    let p_ext = p_cond + p_br - p_alpha;

    let mut m = Map::new();
    m.insert("mode".into(), json!("point"));
    m.insert("temperature_keV".into(), json!(t));
    m.insert("reactivity_m3_s".into(), json!(sigv));
    m.insert("reactivity_temperature_keV".into(), opt(paired));
    m.insert("reactivity_over_bosch_hale_DT".into(), opt(bh_ratio));
    m.insert("reactivity_plausible".into(), match plausible { Some(b) => json!(b), None => Value::Null });
    m.insert("electron_density_m3".into(), json!(n));
    m.insert("energy_confinement_time_s".into(), json!(tau));
    m.insert("Z_eff".into(), json!(mix.z_eff));
    m.insert("tritium_fraction".into(), json!(mix.tritium_fraction));
    m.insert("fuel_ion_fraction".into(), json!(mix.fuel));
    m.insert("ion_density_ratio".into(), json!(mix.ions));
    m.insert("P_fusion_W_m3".into(), json!(p_fus));
    m.insert("P_alpha_W_m3".into(), json!(p_alpha));
    m.insert("P_neutron_W_m3".into(), json!(p_fus - p_alpha));
    m.insert("P_brems_W_m3".into(), json!(p_br));
    m.insert("W_thermal_J_m3".into(), json!(w));
    m.insert("P_conduction_W_m3".into(), json!(p_cond));
    m.insert("P_external_W_m3".into(), json!(p_ext));
    m.insert("n_tauE_s_m3".into(), json!(n * tau));
    m.insert("triple_product_keV_s_m3".into(), json!(n * t * tau));
    m.insert("brems_relativistic_factor".into(), json!(k.b_rad_factor));

    // The plasma's own gain.
    let (q, ignited) = if p_fus == 0.0 {
        (Some(0.0), false)
    } else if p_ext > 0.0 {
        (Some(p_fus / p_ext), false)
    } else {
        (None, true)
    };
    m.insert("Q".into(), opt(q));
    m.insert("ignited".into(), json!(ignited));
    m.insert("Q_inverse".into(), if p_fus > 0.0 { json!(p_ext / p_fus) } else { Value::Null });
    if ignited {
        warnings.push(format!("alpha heating exceeds the losses by {:.4e} W/m^3: the plasma is ignited (Q has no finite value, reported as null); at fixed T it would heat up, so this is not a steady state without extra loss", -p_ext));
    }
    // Gain ceiling with perfect confinement (τ_E → ∞).
    let excess_rad = p_br - p_alpha;
    if p_fus > 0.0 && excess_rad > 0.0 {
        m.insert("Q_ceiling_perfect_confinement".into(), json!(p_fus / excess_rad));
        m.insert("Q_ceiling_unbounded".into(), json!(false));
    } else if p_fus > 0.0 {
        m.insert("Q_ceiling_perfect_confinement".into(), Value::Null);
        m.insert("Q_ceiling_unbounded".into(), json!(true));
    } else {
        m.insert("Q_ceiling_perfect_confinement".into(), json!(0.0));
        m.insert("Q_ceiling_unbounded".into(), json!(false));
    }

    for (lab, qi) in &tg {
        let r = required(&k, *qi, mix.brems);
        let r0 = required(&k, *qi, false);
        m.insert(format!("n_tauE_required_{lab}_s_m3"), opt(r));
        m.insert(format!("triple_required_{lab}_keV_s_m3"), opt(r.map(|x| x * t)));
        m.insert(format!("reachable_{lab}"), json!(r.is_some()));
        m.insert(format!("ratio_{lab}"), opt(r.map(|x| n * tau / x)));
        m.insert(format!("n_tauE_required_{lab}_no_radiation_s_m3"), opt(r0));
        m.insert(format!("triple_required_{lab}_no_radiation_keV_s_m3"), opt(r0.map(|x| x * t)));
    }
    if let Some(&(_, qi)) = tg.iter().find(|(l, _)| l == "target") {
        m.insert("target_Q".into(), json!(1.0 / qi));
    }
    if !m["reachable_Q1"].as_bool().unwrap_or(false) && p_fus > 0.0 {
        warnings.push(format!("at {t} keV bremsstrahlung ({p_br:.4e} W/m^3) exceeds 1.2 times the fusion power: no energy confinement time gives Q = 1 at this temperature; the best gain with perfect confinement is the reported Q_ceiling_perfect_confinement"));
    }

    if let Some(v) = vol {
        m.insert("plasma_volume_m3".into(), json!(v));
        m.insert("P_fusion_MW".into(), json!(p_fus * v / 1e6));
        m.insert("P_alpha_MW".into(), json!(p_alpha * v / 1e6));
        m.insert("P_brems_MW".into(), json!(p_br * v / 1e6));
        m.insert("P_conduction_MW".into(), json!(p_cond * v / 1e6));
        m.insert("P_external_MW".into(), json!(p_ext * v / 1e6));
        m.insert("W_thermal_MJ".into(), json!(w * v / 1e6));
    }
    m.insert("model".into(), json!(model_text(&mix, &pairing)));
    m.insert("all_ok".into(), json!(warnings.is_empty()));
    m.insert("warnings".into(), json!(warnings));
    Ok(m)
}

// ---------------------------------------------------------------------------------------------
// scan mode

/// Minimum of y over the reachable points, refined by the parabola through the grid minimum and
/// its two neighbours when both are reachable. Returns (T at minimum, minimum value, refined).
fn minimum(ts: &[f64], ys: &[Option<f64>]) -> Option<(f64, f64, bool)> {
    let (i, y) = ys.iter().enumerate().filter_map(|(i, y)| y.map(|v| (i, v))).fold(None, |best: Option<(usize, f64)>, (i, v)| match best {
        Some((_, b)) if b <= v => best,
        _ => Some((i, v)),
    })?;
    if i == 0 || i + 1 == ts.len() {
        return Some((ts[i], y, false));
    }
    let (Some(y0), Some(y2)) = (ys[i - 1], ys[i + 1]) else {
        return Some((ts[i], y, false));
    };
    let (x0, x1, x2, y1) = (ts[i - 1], ts[i], ts[i + 1], y);
    // Divided differences: p(x) = y0 + d1 (x - x0) + d2 (x - x0)(x - x1).
    let d01 = (y1 - y0) / (x1 - x0);
    let d12 = (y2 - y1) / (x2 - x1);
    let d2 = (d12 - d01) / (x2 - x0);
    if !(d2 > 0.0) {
        return Some((ts[i], y, false));
    }
    let xv = 0.5 * (x0 + x1) - d01 / (2.0 * d2);
    let yv = y0 + d01 * (xv - x0) + d2 * (xv - x0) * (xv - x1);
    Some((xv, yv, true))
}

/// Lowest temperature where the denominator turns positive (linear interpolation between grid
/// points). None if it never does; Err(T0) if it is already positive at the first point.
fn threshold(ts: &[f64], den: &[f64]) -> Result<Option<f64>, f64> {
    if den[0] > 0.0 {
        return Err(ts[0]);
    }
    for i in 1..ts.len() {
        if den[i] > 0.0 && den[i - 1] <= 0.0 {
            return Ok(Some(ts[i - 1] + (0.0 - den[i - 1]) * (ts[i] - ts[i - 1]) / (den[i] - den[i - 1])));
        }
    }
    Ok(None)
}

fn scan(inp: &Map<String, Value>) -> Result<Map<String, Value>, Refusal> {
    let mut warnings: Vec<String> = vec![];
    let ts = arr(inp, "scan_temperature_keV")?;
    let sv = arr(inp, "scan_reactivity_m3_s")?;
    if ts.len() != sv.len() {
        return Err(refuse(format!("scan_temperature_keV has {} values and scan_reactivity_m3_s {}: they must pair up", ts.len(), sv.len()), ""));
    }
    if ts.len() < 3 || ts.len() > 5000 {
        return Err(refuse(format!("a scan needs 3 to 5000 temperatures; got {}", ts.len()), ""));
    }
    let tks = match inp.get("scan_reactivity_temperature_K") {
        None | Some(Value::Null) => None,
        Some(_) => {
            let v = arr(inp, "scan_reactivity_temperature_K")?;
            if v.len() != ts.len() {
                return Err(refuse(format!("scan_reactivity_temperature_K has {} values and scan_temperature_keV {}: they must pair up", v.len(), ts.len()), ""));
            }
            Some(v)
        }
    };
    let mut first_implausible: Option<(usize, f64)> = None;
    for (i, &t) in ts.iter().enumerate() {
        check_t(t, &format!("scan_temperature_keV[{i}]"))?;
        if i > 0 && !(t > ts[i - 1]) {
            return Err(refuse(format!("scan_temperature_keV must increase strictly; entry {i} ({t}) does not"), ""));
        }
        if sv[i] < 0.0 {
            return Err(refuse(format!("scan_reactivity_m3_s[{i}] = {} is negative", sv[i]), ""));
        }
        if sv[i] > SIGV_WARN {
            warnings.push(format!("scan_reactivity_m3_s[{i}] = {:e} is above the largest D-T reactivity (about 8.95e-22 m^3/s): check the units", sv[i]));
        }
        if let Some(tk) = &tks {
            check_pairing(t, tk[i], &format!("scan_reactivity_temperature_K[{i}]"))?;
        }
        if let (Some(r), Some(false)) = plausibility(t, sv[i]) {
            first_implausible.get_or_insert((i, r));
        }
    }
    if let Some((i, r)) = first_implausible {
        warnings.push(format!("scan_reactivity_m3_s[{i}] is {r:.3e} times the Bosch-Hale Maxwellian D-T reactivity at {} keV (the first point beyond a factor {PLAUS_FACTOR}): check that each reactivity was evaluated at its scan temperature, for D-T, in m^3/s", ts[i]));
    }
    let pairing = match &tks {
        Some(_) => format!("{PAIRING_LIMIT}; scan_reactivity_temperature_K declares each was evaluated at its scan temperature, checked within {} %", 100.0 * PAIR_TOL),
        None => format!("{PAIRING_LIMIT}, and none was declared (scan_reactivity_temperature_K not given): the pairing is the caller's job; each reactivity is only compared with the Bosch-Hale D-T value at its temperature, and warned beyond a factor {PLAUS_FACTOR}"),
    };
    let mix = read_mix(inp, &mut warnings)?;
    let tg = targets(inp)?;
    let ks: Vec<Coef> = ts.iter().zip(&sv).map(|(&t, &s)| coef(t, s, &mix)).collect();

    let mut m = Map::new();
    m.insert("mode".into(), json!("scan"));
    m.insert("scan_temperature_keV".into(), json!(ts));
    m.insert("Z_eff".into(), json!(mix.z_eff));
    m.insert("tritium_fraction".into(), json!(mix.tritium_fraction));
    m.insert("fuel_ion_fraction".into(), json!(mix.fuel));
    for (lab, qi) in &tg {
        let nt: Vec<Option<f64>> = ks.iter().map(|k| required(k, *qi, mix.brems)).collect();
        let tp: Vec<Option<f64>> = nt.iter().zip(&ts).map(|(r, &t)| r.map(|x| x * t)).collect();
        m.insert(format!("scan_n_tauE_required_{lab}_s_m3"), json!(nt.iter().map(|x| opt(*x)).collect::<Vec<_>>()));
        m.insert(format!("scan_triple_required_{lab}_keV_s_m3"), json!(tp.iter().map(|x| opt(*x)).collect::<Vec<_>>()));
        for (what, ys, unit) in [("triple", &tp, "keV_s_m3"), ("n_tauE", &nt, "s_m3")] {
            match minimum(&ts, ys) {
                Some((tm, ym, refined)) => {
                    m.insert(format!("{what}_min_{lab}_{unit}"), json!(ym));
                    m.insert(format!("{what}_min_{lab}_temperature_keV"), json!(tm));
                    if !refined {
                        warnings.push(format!("{what} minimum for {lab} sits at the edge of the scan or next to an unreachable point ({tm} keV): widen the scan; the value is the grid value, not refined"));
                    }
                }
                None => {
                    m.insert(format!("{what}_min_{lab}_{unit}"), Value::Null);
                    m.insert(format!("{what}_min_{lab}_temperature_keV"), Value::Null);
                }
            }
        }
        // Lowest temperature at which this target becomes reachable at all.
        let den: Vec<f64> = ks.iter().map(|k| k.a * (E_ALPHA_MEV / E_FUS_MEV + qi) - if mix.brems { k.b } else { 0.0 }).collect();
        let key = if lab == "ignition" { "ideal_ignition_temperature_keV".to_string() } else { format!("lowest_temperature_{lab}_keV") };
        match threshold(&ts, &den) {
            Ok(x) => {
                m.insert(key, opt(x));
            }
            Err(t0) => {
                m.insert(key, Value::Null);
                warnings.push(format!("{lab} is already reachable at the lowest scanned temperature {t0} keV: start the scan lower to find where it begins"));
            }
        }
    }
    m.insert("reactivity_plausible".into(), json!(first_implausible.is_none()));
    m.insert("model".into(), json!(model_text(&mix, &pairing)));
    m.insert("all_ok".into(), json!(warnings.is_empty()));
    m.insert("warnings".into(), json!(warnings));
    Ok(m)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parabola_vertex_exact_for_quadratic() {
        let ts = [1.0, 2.0, 3.5, 5.0];
        let ys: Vec<Option<f64>> = ts.iter().map(|t| Some((t - 2.7) * (t - 2.7) + 4.0)).collect();
        let (x, y, r) = minimum(&ts, &ys).unwrap();
        assert!(r && (x - 2.7).abs() < 1e-12 && (y - 4.0).abs() < 1e-12);
    }

    fn obj(v: Value) -> Map<String, Value> {
        v.as_object().unwrap().clone()
    }

    #[test]
    fn pairing_refused_and_accepted() {
        let s15 = bosch_hale_dt(15.0).unwrap();
        let bad = obj(json!({"temperature_keV": 0.9, "reactivity_m3_s": s15, "electron_density_m3": 1e19, "energy_confinement_time_s": 0.05, "reactivity_temperature_K": 15.0 * KEV_K}));
        let e = point(&bad).err().expect("a 15 keV reactivity declared at 15 keV must be refused at 0.9 keV");
        assert!(e.error.contains("was evaluated at"));
        let s09 = bosch_hale_dt(0.9).unwrap();
        let good = obj(json!({"temperature_keV": 0.9, "reactivity_m3_s": s09, "electron_density_m3": 1e18, "energy_confinement_time_s": 0.8, "reactivity_temperature_K": 0.9 * KEV_K}));
        let m = point(&good).ok().unwrap();
        assert!((m["reactivity_temperature_keV"].as_f64().unwrap() - 0.9).abs() < 1e-12);
        assert_eq!(m["reactivity_plausible"], json!(true));
        assert!(m["model"].as_str().unwrap().contains("cannot itself tell"));
        let unpaired = obj(json!({"temperature_keV": 0.9, "reactivity_m3_s": s15, "electron_density_m3": 1e19, "energy_confinement_time_s": 0.05}));
        let m = point(&unpaired).ok().unwrap();
        assert_eq!(m["reactivity_plausible"], json!(false));
        assert_eq!(m["all_ok"], json!(false));
        assert!(m["model"].as_str().unwrap().contains("the caller's job"));
    }

    #[test]
    fn threshold_linear() {
        assert_eq!(threshold(&[1.0, 2.0, 3.0], &[-2.0, -1.0, 1.0]), Ok(Some(2.5)));
        assert_eq!(threshold(&[1.0, 2.0], &[1.0, 2.0]), Err(1.0));
        assert_eq!(threshold(&[1.0, 2.0], &[-1.0, -2.0]), Ok(None));
    }
}
