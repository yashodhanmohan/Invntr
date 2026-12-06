//! Invntr instrument: multicomponent chemical equilibrium via NASA CEA
//! Gordon-McBride (1994) Gibbs/Helmholtz energy minimization.

mod derivatives;
mod linalg;
mod model;
mod newton;
mod solver;
mod thermo;

#[cfg(test)]
mod tests;

use serde_json::{json, Map, Value};
use std::fs;
use std::process;

use crate::model::{EquilRequest, EquilResult, ReactantInput};
use crate::newton::EquilMode;
use crate::solver::solve_equilibrium;
use crate::thermo::Catalog;

#[derive(Debug)]
pub struct Refusal {
    pub error: String,
    pub hint: Option<String>,
}

impl Refusal {
    fn new(error: impl Into<String>, hint: impl Into<String>) -> Self {
        Self {
            error: error.into(),
            hint: Some(hint.into()),
        }
    }
}

fn fail(msg: &str, hint: Option<&str>) -> ! {
    let mut obj = Map::new();
    obj.insert("error".into(), json!(msg));
    if let Some(h) = hint {
        obj.insert("hint".into(), json!(h));
    }
    let _ = fs::write(
        "result.json",
        serde_json::to_string_pretty(&Value::Object(obj)).unwrap(),
    );
    process::exit(0);
}

fn opt_f64(inputs: &Map<String, Value>, key: &str) -> Result<Option<f64>, Refusal> {
    match inputs.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => match v.as_f64() {
            Some(x) if x.is_finite() => Ok(Some(x)),
            _ => Err(Refusal::new(
                format!("input '{key}' must be a finite number"),
                format!("Supply a finite numeric value for '{key}'."),
            )),
        },
    }
}

fn opt_str_list(inputs: &Map<String, Value>, key: &str) -> Result<Option<Vec<String>>, Refusal> {
    match inputs.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Array(arr)) => {
            let mut out = Vec::with_capacity(arr.len());
            for item in arr {
                let s = item.as_str().ok_or_else(|| {
                    Refusal::new(
                        format!("all entries in '{key}' must be species name strings"),
                        format!("Pass an array of NASA-9 species names for '{key}'."),
                    )
                })?;
                out.push(s.to_string());
            }
            Ok(Some(out))
        }
        _ => Err(Refusal::new(
            format!("input '{key}' must be an array of species names"),
            format!("Pass an array of strings for '{key}'."),
        )),
    }
}

fn parse_reactants(inputs: &Map<String, Value>) -> Result<Vec<ReactantInput>, Refusal> {
    let arr = inputs
        .get("reactants")
        .and_then(Value::as_array)
        .ok_or_else(|| {
            Refusal::new(
                "input 'reactants' is required and must be a non-empty array",
                "Provide reactants as e.g. [{\"species\":\"H2\",\"moles\":2},{\"species\":\"O2\",\"moles\":1}].",
            )
        })?;
    if arr.is_empty() {
        return Err(Refusal::new(
            "input 'reactants' must contain at least one species",
            "Specify at least one reactant with positive 'moles' or 'mass'.",
        ));
    }

    let mut out = Vec::with_capacity(arr.len());
    for (idx, item) in arr.iter().enumerate() {
        let obj = item.as_object().ok_or_else(|| {
            Refusal::new(
                format!("reactants[{idx}] must be a JSON object"),
                "Each reactant entry needs 'species' and either 'moles' or 'mass'.",
            )
        })?;
        let species = obj
            .get("species")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| {
                Refusal::new(
                    format!("reactants[{idx}] missing non-empty 'species' string"),
                    "Provide a NASA-9 species name such as 'H2', 'O2', 'Air', 'CH4', 'CO', or 'H2O'.",
                )
            })?
            .to_string();
        let moles = opt_f64(obj, "moles")?;
        let mass = opt_f64(obj, "mass")?;
        let temperature = opt_f64(obj, "temperature")?;
        if let Some(t) = temperature {
            if !(15.0..=6000.0).contains(&t) {
                return Err(Refusal::new(
                    format!("reactants[{idx}].temperature ({t} K) outside valid range [15, 6000] K"),
                    "Provide reactant temperature in Kelvin between 15 K and 6000 K.",
                ));
            }
        }
        let enthalpy_molar = opt_f64(obj, "enthalpy_molar")?;
        out.push(ReactantInput {
            species,
            moles,
            mass,
            temperature,
            enthalpy_molar,
        });
    }
    Ok(out)
}

pub fn dispatch(inputs: &Map<String, Value>) -> Result<Value, Refusal> {
    let mode_str = inputs
        .get("mode")
        .and_then(Value::as_str)
        .ok_or_else(|| {
            Refusal::new(
                "input 'mode' is required",
                "Set mode to 'tp' (assigned T,P), 'hp' (assigned H,P), or 'uv' (assigned U,rho).",
            )
        })?;
    let mode = match mode_str {
        "tp" => EquilMode::Tp,
        "hp" => EquilMode::Hp,
        "uv" => EquilMode::Uv,
        other => {
            return Err(Refusal::new(
                format!("unsupported mode '{other}'"),
                "Use one of 'tp', 'hp', or 'uv'.",
            ));
        }
    };

    let reactants = parse_reactants(inputs)?;
    let pressure_bar = opt_f64(inputs, "pressure")?;
    let temperature_k = opt_f64(inputs, "temperature")?;
    let density_kg_m3 = opt_f64(inputs, "density")?;
    let assigned_enthalpy = opt_f64(inputs, "assigned_enthalpy")?;
    let assigned_internal_energy = opt_f64(inputs, "assigned_internal_energy")?;

    match mode {
        EquilMode::Tp => {
            let p = pressure_bar.ok_or_else(|| {
                Refusal::new("mode 'tp' requires 'pressure' (bar)", "Supply positive pressure in bar.")
            })?;
            let t = temperature_k.ok_or_else(|| {
                Refusal::new("mode 'tp' requires 'temperature' (K)", "Supply temperature in K (200 to 6000 K).")
            })?;
            if !(1e-6..=1e5).contains(&p) {
                return Err(Refusal::new(
                    format!("pressure ({p} bar) outside valid range [1e-6, 1e5] bar"),
                    "Supply pressure between 1e-6 bar and 1e5 bar.",
                ));
            }
            if !(200.0..=6000.0).contains(&t) {
                return Err(Refusal::new(
                    format!("temperature ({t} K) outside valid range [200, 6000] K"),
                    "Supply temperature between 200 K and 6000 K.",
                ));
            }
            if density_kg_m3.is_some() || assigned_enthalpy.is_some() || assigned_internal_energy.is_some() {
                return Err(Refusal::new(
                    "mode 'tp' does not accept 'density', 'assigned_enthalpy', or 'assigned_internal_energy'",
                    "For mode 'tp', specify only 'temperature' and 'pressure'.",
                ));
            }
        }
        EquilMode::Hp => {
            let p = pressure_bar.ok_or_else(|| {
                Refusal::new("mode 'hp' requires 'pressure' (bar)", "Supply positive pressure in bar.")
            })?;
            if !(1e-6..=1e5).contains(&p) {
                return Err(Refusal::new(
                    format!("pressure ({p} bar) outside valid range [1e-6, 1e5] bar"),
                    "Supply pressure between 1e-6 bar and 1e5 bar.",
                ));
            }
            if temperature_k.is_some() || density_kg_m3.is_some() || assigned_internal_energy.is_some() {
                return Err(Refusal::new(
                    "mode 'hp' does not accept 'temperature', 'density', or 'assigned_internal_energy'",
                    "Specify 'pressure' and either reactant temperatures or 'assigned_enthalpy'.",
                ));
            }
        }
        EquilMode::Uv => {
            let rho = density_kg_m3.ok_or_else(|| {
                Refusal::new("mode 'uv' requires 'density' (kg/m^3)", "Supply positive density in kg/m^3.")
            })?;
            if !(1e-8..=1e5).contains(&rho) {
                return Err(Refusal::new(
                    format!("density ({rho} kg/m^3) outside valid range [1e-8, 1e5] kg/m^3"),
                    "Supply density between 1e-8 and 1e5 kg/m^3.",
                ));
            }
            if temperature_k.is_some() || pressure_bar.is_some() || assigned_enthalpy.is_some() {
                return Err(Refusal::new(
                    "mode 'uv' does not accept 'temperature', 'pressure', or 'assigned_enthalpy'",
                    "Specify 'density' and either reactant temperatures or 'assigned_internal_energy'.",
                ));
            }
        }
    }

    let include_condensed = match inputs.get("include_condensed") {
        None | Some(Value::Null) => true,
        Some(Value::Bool(b)) => *b,
        _ => {
            return Err(Refusal::new(
                "input 'include_condensed' must be a boolean",
                "Set include_condensed to true or false.",
            ));
        }
    };
    let product_species = opt_str_list(inputs, "product_species")?;
    let omit_species = opt_str_list(inputs, "omit_species")?;
    let trace_threshold = opt_f64(inputs, "trace_threshold")?.unwrap_or(1e-12);
    if !(1e-30..=1e-5).contains(&trace_threshold) {
        return Err(Refusal::new(
            format!("trace_threshold ({trace_threshold:.2e}) outside [1e-30, 1e-5]"),
            "Set trace_threshold between 1e-30 and 1e-5.",
        ));
    }
    let max_iterations = match inputs.get("max_iterations") {
        None | Some(Value::Null) => 200usize,
        Some(v) => match v.as_u64() {
            Some(n) if (10..=500).contains(&n) => n as usize,
            _ => {
                return Err(Refusal::new(
                    "input 'max_iterations' must be an integer in [10, 500]",
                    "Set max_iterations between 10 and 500.",
                ));
            }
        },
    };

    let catalog = Catalog::load().map_err(|e| Refusal::new(e, "Embedded NASA-9 data error."))?;
    let req = EquilRequest {
        mode,
        reactants,
        pressure_bar,
        temperature_k,
        density_kg_m3,
        assigned_enthalpy_kj_kg: assigned_enthalpy,
        assigned_internal_energy_kj_kg: assigned_internal_energy,
        include_condensed,
        product_species,
        omit_species,
        trace_threshold,
        max_iterations,
    };

    let res = solve_equilibrium(&catalog, &req).map_err(|e| {
        Refusal::new(
            e,
            "Verify reactant names, stoichiometry, pressure/density, and energy bounds.",
        )
    })?;
    Ok(result_to_json(&res))
}

fn result_to_json(r: &EquilResult) -> Value {
    json!({
        "temperature": r.temperature,
        "pressure": r.pressure,
        "molar_mass": r.molar_mass,
        "molar_mass_total": r.molar_mass_total,
        "density": r.density,
        "h": r.h,
        "u": r.u,
        "s": r.s,
        "g": r.g,
        "cp_frozen": r.cp_frozen,
        "cp_eq": r.cp_eq,
        "cv_eq": r.cv_eq,
        "dlnv_dlnt_p": r.dlnv_dlnt_p,
        "dlnv_dlnp_t": r.dlnv_dlnp_t,
        "gamma_isentropic": r.gamma_s,
        "sonic_velocity": r.sonic_velocity,
        "gas_mole_fractions": r.gas_mole_fractions,
        "gas_moles": r.gas_moles,
        "condensed_moles": r.condensed_moles,
        "element_balance_max_residual": r.element_balance_max_residual,
        "iterations": r.iterations,
        "warnings": r.warnings
    })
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
        Err(err) => fail(&err.error, err.hint.as_deref()),
    }
}
