#![forbid(unsafe_code)]
//! Electrochemical cell thermodynamics.
//!
//! Two half-reactions, both given as standard REDUCTION potentials, make a cell:
//!   E0 = E0(cathode) - E0(anode)
//!   E  = E0 - (R T / n F) ln Q                      (Nernst)
//!   dG = -n F E,   ln K = n F E0 / (R T)
//! Q is built in log space from `reaction_quotient`, the listed product and reactant activities
//! and, when `protons` H+ stand on the reactant side, the pH: log10 Q += protons * pH.
//! A temperature coefficient dE0/dT, when given, moves E0 linearly from the reference temperature
//! and gives dS0 = n F dE0/dT, dH0 = dG0 + T dS0 and the thermoneutral voltage -dH0/(n F).
//! Faraday's law: m = I t M eta / (z F).
//!
//! Constants are the exact SI (2019) defining values: F = e N_A, R = k N_A.

use bench_protocol::{Request, done, fail, out};
use bench_science::finite_json;
use serde_json::{Value, json};
use std::fmt::Write as _;

/// Elementary charge, C (exact, SI 2019).
const E_CHARGE: f64 = 1.602_176_634e-19;
/// Boltzmann constant, J/K (exact, SI 2019).
const K_BOLTZMANN: f64 = 1.380_649e-23;
/// Avogadro constant, 1/mol (exact, SI 2019).
const N_AVOGADRO: f64 = 6.022_140_76e23;
/// 0 degC in kelvin (exact).
const T_ZERO_C: f64 = 273.15;

fn num(req: &Request, key: &str) -> Option<f64> {
    match req.inputs.get(key) {
        None | Some(Value::Null) => None,
        Some(v) => match v.as_f64() {
            Some(x) if x.is_finite() => Some(x),
            _ => fail(&format!("input '{key}' must be a finite number, got {v}"), Some(&format!("write {key}=1.0"))),
        },
    }
}

fn list(req: &Request, key: &str) -> Vec<f64> {
    match req.inputs.get(key) {
        None | Some(Value::Null) => vec![],
        Some(Value::Array(a)) => a
            .iter()
            .map(|v| match v.as_f64() {
                Some(x) if x.is_finite() => x,
                _ => fail(&format!("input '{key}' must hold only finite numbers, got {v}"), Some(&format!("write {key}='[1.0, 0.1]'"))),
            })
            .collect(),
        Some(v) => fail(&format!("input '{key}' must be a list of numbers, got {v}"), Some(&format!("write {key}='[1.0, 0.1]'"))),
    }
}

/// sum of power * log10(activity) over one side of the reaction.
fn side_log10(req: &Request, side: &str) -> (f64, usize) {
    let a_key = format!("{side}_activities");
    let p_key = format!("{side}_powers");
    let acts = list(req, &a_key);
    let mut pows = list(req, &p_key);
    if pows.is_empty() {
        pows = vec![1.0; acts.len()];
    }
    if pows.len() != acts.len() {
        fail(
            &format!("'{p_key}' has {} entries but '{a_key}' has {}", pows.len(), acts.len()),
            Some(&format!("give one stoichiometric power per activity, or leave '{p_key}' out for powers of 1")),
        );
    }
    let mut s = 0.0;
    for (i, (&a, &p)) in acts.iter().zip(&pows).enumerate() {
        if a <= 0.0 {
            fail(
                &format!("'{a_key}' entry {i} is {a}: an activity must be greater than 0"),
                Some("use a small positive activity such as 1e-12 for a species that is nearly absent; pure solids and liquids have activity 1"),
            );
        }
        if p.abs() > 1000.0 {
            fail(&format!("'{p_key}' entry {i} is {p}: a stoichiometric power beyond 1000 is not a reaction"), Some("write the coefficient of the balanced reaction, such as 1, 2 or 0.5"));
        }
        s += p * a.log10();
    }
    (s, acts.len())
}

fn main() {
    let req = Request::read();

    let faraday = E_CHARGE * N_AVOGADRO; // C/mol
    let gas_r = K_BOLTZMANN * N_AVOGADRO; // J/(mol K)
    let ln10 = std::f64::consts::LN_10;

    // ---- inputs -------------------------------------------------------------------------------
    let e_cathode = num(&req, "e_cathode_V").unwrap_or(0.34);
    let e_anode = num(&req, "e_anode_V").unwrap_or(-0.76);
    let n = num(&req, "n_electrons").unwrap_or(2.0);
    let t_c = num(&req, "temperature_C").unwrap_or(25.0);
    let t_ref_c = num(&req, "reference_temperature_C").unwrap_or(25.0);
    let coeff_mv = num(&req, "e_temp_coeff_mV_per_K");
    let q_given = num(&req, "reaction_quotient").unwrap_or(1.0);
    let protons = num(&req, "protons").unwrap_or(0.0);
    let ph = num(&req, "ph").unwrap_or(0.0);
    let current = num(&req, "current_A").unwrap_or(1.0);
    let time_s = num(&req, "time_s").unwrap_or(3600.0);
    let molar_mass = num(&req, "molar_mass_g_per_mol").unwrap_or(63.546);
    let efficiency = num(&req, "current_efficiency").unwrap_or(1.0);
    let z_given = num(&req, "electrons_per_product");

    if n <= 0.0 || n > 1000.0 {
        fail(&format!("n_electrons is {n}: it must be greater than 0 and at most 1000"), Some("write the electrons transferred in the balanced cell reaction, such as n_electrons=2"));
    }
    if e_cathode.abs() > 10.0 || e_anode.abs() > 10.0 {
        fail("a standard reduction potential beyond +-10 V is outside chemistry", Some("give e_cathode_V and e_anode_V in volts against the standard hydrogen electrode, such as 0.34 and -0.76"));
    }
    let t_k = t_c + T_ZERO_C;
    let t_ref_k = t_ref_c + T_ZERO_C;
    if t_k <= 0.0 || t_c > 5000.0 {
        fail(&format!("temperature_C is {t_c} degC: it must be above -273.15 and at most 5000"), Some("write the cell temperature in degrees Celsius, such as temperature_C=25"));
    }
    if t_ref_k <= 0.0 || t_ref_c > 5000.0 {
        fail(&format!("reference_temperature_C is {t_ref_c} degC: it must be above -273.15 and at most 5000"), Some("write the temperature the standard potentials are tabulated at, usually reference_temperature_C=25"));
    }
    if let Some(c) = coeff_mv {
        if c.abs() > 100.0 {
            fail(&format!("e_temp_coeff_mV_per_K is {c} mV/K: beyond +-100 mV/K is not a cell"), Some("typical values are within +-2 mV/K, such as -0.846 for hydrogen and oxygen making liquid water"));
        }
    }
    if q_given <= 0.0 {
        fail(&format!("reaction_quotient is {q_given}: it must be greater than 0"), Some("write Q = product activities over reactant activities, such as reaction_quotient=100; leave it at 1 when you list activities instead"));
    }
    if protons.abs() > 100.0 {
        fail(&format!("protons is {protons}: beyond +-100 is not a reaction"), Some("write the number of H+ on the reactant side of the cell reaction (negative when H+ is produced), such as protons=2"));
    }
    if !(-5.0..=20.0).contains(&ph) {
        fail(&format!("ph is {ph}: it must lie between -5 and 20"), Some("write the pH of the solution, such as ph=7"));
    }
    if current < 0.0 || current > 1e9 {
        fail(&format!("current_A is {current} A: it must lie between 0 and 1e9"), Some("write the magnitude of the current, such as current_A=1"));
    }
    if time_s < 0.0 || time_s > 1e12 {
        fail(&format!("time_s is {time_s} s: it must lie between 0 and 1e12"), Some("write the duration in seconds, such as time_s=3600 for one hour"));
    }
    if molar_mass <= 0.0 || molar_mass > 1e6 {
        fail(&format!("molar_mass_g_per_mol is {molar_mass} g/mol: it must be greater than 0 and at most 1e6"), Some("write the molar mass of the deposited or evolved product, such as molar_mass_g_per_mol=63.546 for copper"));
    }
    if efficiency <= 0.0 || efficiency > 1.0 {
        fail(&format!("current_efficiency is {efficiency}: it must be greater than 0 and at most 1"), Some("write the fraction of the charge that makes the product, such as current_efficiency=0.95"));
    }
    let z = z_given.unwrap_or(n);
    if z <= 0.0 || z > 1000.0 {
        fail(&format!("electrons_per_product is {z}: it must be greater than 0 and at most 1000"), Some("write the electrons needed per formula unit of product, such as electrons_per_product=2 for Cu2+ to Cu"));
    }

    let mut warnings: Vec<String> = vec![];

    // ---- standard cell voltage at temperature ----------------------------------------------------
    let e0_ref = e_cathode - e_anode;
    let e0 = match coeff_mv {
        Some(c) => e0_ref + c * 1e-3 * (t_k - t_ref_k),
        None => {
            if (t_k - t_ref_k).abs() > 1e-9 {
                warnings.push(format!(
                    "temperature is {t_c} degC but the standard potentials are for {t_ref_c} degC and no e_temp_coeff_mV_per_K was given: the standard cell voltage was not moved with temperature"
                ));
            }
            e0_ref
        }
    };

    // ---- reaction quotient, in log space -----------------------------------------------------------
    let (lp, n_prod) = side_log10(&req, "product");
    let (lr, n_reac) = side_log10(&req, "reactant");
    let log10_q_no_ph = q_given.log10() + lp - lr;
    let log10_q = log10_q_no_ph + protons * ph;
    if (q_given - 1.0).abs() > 1e-12 && (n_prod + n_reac) > 0 {
        warnings.push("both reaction_quotient and activity lists were given: they were multiplied together".to_string());
    }
    if protons == 0.0 && ph != 0.0 {
        warnings.push("ph was given but protons is 0: the pH has no effect on this cell".to_string());
    }

    // ---- Nernst ----------------------------------------------------------------------------------------
    let thermal_v = gas_r * t_k / faraday; // RT/F
    let slope_v = thermal_v * ln10; // RT ln10 / F, volts per decade for one electron
    let slope_n_v = slope_v / n;
    let e_cell = e0 - slope_n_v * log10_q;
    let e_formal_ph = e0 - slope_n_v * protons * ph;
    let ph_slope_mv = -(protons / n) * slope_v * 1e3;

    let dg0_kj = -n * faraday * e0 / 1e3;
    let dg_kj = -n * faraday * e_cell / 1e3;
    let log10_k = e0 / slope_n_v;
    let ln_k = log10_k * ln10;
    let k_eq = 10f64.powf(log10_k);
    let q_val = 10f64.powf(log10_q);
    if !(k_eq.is_finite() && k_eq > 0.0) {
        warnings.push("the equilibrium constant is outside what a double holds: read log10_k instead".to_string());
    }

    let tiny = 1e-12;
    let spontaneous = e_cell > tiny;
    let direction = if e_cell > tiny {
        "forward"
    } else if e_cell < -tiny {
        "reverse"
    } else {
        "equilibrium"
    };

    // ---- entropy and enthalpy from the temperature coefficient -----------------------------------------
    let (ds0, dh0_kj, e_tn, eff_thermo) = match coeff_mv {
        Some(c) => {
            let ds = n * faraday * c * 1e-3; // J/(mol K)
            let dh = dg0_kj + t_k * ds / 1e3; // kJ/mol
            let e_tn = -dh * 1e3 / (n * faraday);
            let eff = if dh.abs() > 1e-12 { dg0_kj / dh } else { f64::NAN };
            (ds, dh, e_tn, eff)
        }
        None => (f64::NAN, f64::NAN, f64::NAN, f64::NAN),
    };

    // ---- Faraday's law ---------------------------------------------------------------------------------
    let charge_c = current * time_s;
    let charge_ah = charge_c / 3600.0;
    let electrons_mol = charge_c / faraday;
    let product_mol = electrons_mol * efficiency / z;
    let mass_g = product_mol * molar_mass;
    let capacity_mah_g = z * faraday / (3.6 * molar_mass);
    let energy_wh = e_cell.abs() * charge_ah;
    let specific_energy = e_cell.abs() * capacity_mah_g; // V * Ah/kg = Wh/kg

    // ---- curves ----------------------------------------------------------------------------------------
    let lo = (-6.0f64).min(log10_q.floor() - 2.0);
    let hi = 6.0f64.max(log10_q.ceil() + 2.0);
    let steps = 120;
    let mut csv = String::from("log10_q,e_cell_V,dg_kJ_per_mol\n");
    for i in 0..=steps {
        let lq = lo + (hi - lo) * i as f64 / steps as f64;
        let e = e0 - slope_n_v * lq;
        let _ = writeln!(csv, "{lq:.6},{e:.9},{:.6}", -n * faraday * e / 1e3);
    }
    if std::fs::write(out("nernst_curve.csv"), csv).is_err() {
        fail("cannot write out/nernst_curve.csv", Some("check that the run folder is writable"));
    }
    let mut csv = String::from("ph,e_cell_V\n");
    for i in 0..=28 {
        let p = 0.5 * i as f64;
        let e = e0 - slope_n_v * (log10_q_no_ph + protons * p);
        let _ = writeln!(csv, "{p:.1},{e:.9}");
    }
    if std::fs::write(out("ph_curve.csv"), csv).is_err() {
        fail("cannot write out/ph_curve.csv", Some("check that the run folder is writable"));
    }

    for (name, x) in [("e_cell_V", e_cell), ("e_standard_V", e0), ("log10_q", log10_q), ("log10_k", log10_k), ("mass_g", mass_g)] {
        if !x.is_finite() {
            fail(&format!("{name} is not a finite number for these inputs"), Some("bring the activities, potentials and temperature back into an ordinary range"));
        }
    }

    done(json!({
        "e_standard_V": finite_json(e0),
        "e_cell_V": finite_json(e_cell),
        "e_formal_at_ph_V": finite_json(e_formal_ph),
        "nernst_slope_mV": finite_json(slope_v * 1e3),
        "nernst_slope_per_n_mV": finite_json(slope_n_v * 1e3),
        "thermal_voltage_mV": finite_json(thermal_v * 1e3),
        "ph_slope_mV_per_pH": finite_json(ph_slope_mv),
        "log10_q": finite_json(log10_q),
        "reaction_quotient": finite_json(if q_val > 0.0 { q_val } else { f64::NAN }),
        "dg_standard_kJ_per_mol": finite_json(dg0_kj),
        "dg_kJ_per_mol": finite_json(dg_kj),
        "log10_k": finite_json(log10_k),
        "ln_k": finite_json(ln_k),
        "equilibrium_constant": finite_json(if k_eq > 0.0 { k_eq } else { f64::NAN }),
        "spontaneous": spontaneous,
        "direction": direction,
        "ds_standard_J_per_mol_K": finite_json(ds0),
        "dh_standard_kJ_per_mol": finite_json(dh0_kj),
        "thermoneutral_voltage_V": finite_json(e_tn),
        "thermodynamic_efficiency": finite_json(eff_thermo),
        "temperature_K": finite_json(t_k),
        "faraday_C_per_mol": finite_json(faraday),
        "gas_constant_J_per_mol_K": finite_json(gas_r),
        "charge_C": finite_json(charge_c),
        "charge_Ah": finite_json(charge_ah),
        "electrons_mol": finite_json(electrons_mol),
        "product_mol": finite_json(product_mol),
        "mass_g": finite_json(mass_g),
        "specific_capacity_mAh_per_g": finite_json(capacity_mah_g),
        "reversible_energy_Wh": finite_json(energy_wh),
        "specific_energy_Wh_per_kg": finite_json(specific_energy),
        "warnings": warnings,
    }))
}
