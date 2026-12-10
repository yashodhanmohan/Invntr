//! Invntr instrument: thermal fusion reactivity ⟨σv⟩ of D-T, D-D (both branches) and D-³He as a
//! function of ion temperature, from the Bosch-Hale (1992) parameterisation, with the energy per
//! reaction and the share carried by charged particles.

mod bosch_hale;
mod energetics;

use bosch_hale::{Reaction, ALL};
use serde_json::{json, Map, Value};
use std::fs;
use std::process;

/// 1 keV in kelvin: 1e3 · e / k_B, both exact in SI 2019.
const KEV_K: f64 = 1.0e3 * 1.602176634e-19 / 1.380649e-23;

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

fn range_text(r: Reaction) -> String {
    let k = r.coef();
    format!("{} to {} keV", k.t_min, k.t_max)
}

fn in_range(r: Reaction, t: f64) -> bool {
    let k = r.coef();
    t >= k.t_min && t <= k.t_max
}

/// Energetics and range of one reaction (valid at any temperature).
fn fixed(r: Reaction, out: &mut Map<String, Value>) {
    let s = r.key();
    let k = r.coef();
    let en = energetics::of(r);
    out.insert(format!("valid_T_min_keV_{s}"), json!(k.t_min));
    out.insert(format!("valid_T_max_keV_{s}"), json!(k.t_max));
    out.insert(format!("Q_MeV_{s}"), json!(en.q_mev));
    out.insert(format!("Q_J_{s}"), json!(en.q_mev * energetics::MEV_J));
    for p in &en.products {
        out.insert(format!("E_{}_MeV_{s}", p.name), json!(p.energy_mev));
    }
    out.insert(format!("charged_energy_MeV_{s}"), json!(en.charged_mev));
    out.insert(format!("neutron_energy_MeV_{s}"), json!(en.neutron_mev));
    out.insert(format!("charged_fraction_{s}"), json!(en.charged_mev / en.q_mev));
}

/// ⟨σv⟩ and derived readings of one reaction at T (null when T is outside its range).
fn at(r: Reaction, t: f64, out: &mut Map<String, Value>) -> Option<f64> {
    let s = r.key();
    let ok = in_range(r, t);
    out.insert(format!("in_range_{s}"), json!(ok));
    let keys = ["sigmav_m3_s", "sigmav_cm3_s", "dln_sigmav_dln_T", "sigmav_Q_W_m3", "sigmav_Qcharged_W_m3"];
    if !ok {
        for k in keys {
            out.insert(format!("{k}_{s}"), Value::Null);
        }
        return None;
    }
    let p = bosch_hale::eval(r, t);
    let en = energetics::of(r);
    let m3 = p.sigmav_cm3_s * 1e-6;
    out.insert(format!("sigmav_m3_s_{s}"), json!(m3));
    out.insert(format!("sigmav_cm3_s_{s}"), json!(p.sigmav_cm3_s));
    out.insert(format!("dln_sigmav_dln_T_{s}"), json!(p.slope));
    out.insert(format!("sigmav_Q_W_m3_{s}"), json!(m3 * en.q_mev * energetics::MEV_J));
    out.insert(format!("sigmav_Qcharged_W_m3_{s}"), json!(m3 * en.charged_mev * energetics::MEV_J));
    Some(m3)
}

fn temperature(inputs: &Map<String, Value>) -> Result<f64, Refusal> {
    for wrong in ["electron_temperature_keV", "Te_keV", "T_e_keV"] {
        if inputs.contains_key(wrong) {
            return Err(refuse(
                format!("`{wrong}` was given: fusion reactivity depends on the ION temperature, which in many plasmas differs from the electron temperature (often by a factor of 2 or more)"),
                Some("give the ion temperature as `ion_temperature_keV`"),
            ));
        }
    }
    for wrong in ["T_keV", "temperature_keV", "T"] {
        if inputs.contains_key(wrong) {
            return Err(refuse(
                format!("`{wrong}` is ambiguous: this instrument takes the ion temperature as `ion_temperature_keV` (Maxwellian ions, kT in keV)"),
                Some("rename the input to `ion_temperature_keV`; make sure it is the ion, not the electron, temperature"),
            ));
        }
    }
    match inputs.get("ion_temperature_keV").and_then(Value::as_f64) {
        Some(t) if t.is_finite() && t > 0.0 => Ok(t),
        Some(t) => Err(refuse(format!("ion_temperature_keV = {t} must be a positive finite number"), None)),
        None => Err(refuse("`ion_temperature_keV` (a number, the ion temperature kT in keV) is required", None)),
    }
}

pub(crate) fn dispatch(inputs: &Map<String, Value>) -> Result<Value, Refusal> {
    let mode = inputs.get("mode").and_then(Value::as_str).unwrap_or("reactivity").to_string();
    let rname = inputs.get("reaction").and_then(Value::as_str).unwrap_or("DT").to_string();
    let reactions: Vec<Reaction> = if rname == "all" {
        ALL.to_vec()
    } else {
        match Reaction::from_key(&rname) {
            Some(r) => vec![r],
            None => {
                return Err(refuse(
                    format!("reaction `{rname}` is not known"),
                    Some("use DT, DD_nHe3, DD_pT, DHe3 or all"),
                ))
            }
        }
    };
    let mut out = Map::new();
    let mut warnings: Vec<String> = vec![];
    out.insert("mode".into(), json!(mode));
    out.insert("reaction".into(), json!(rname));
    match mode.as_str() {
        "reactivity" => {
            let t = temperature(inputs)?;
            if reactions.len() == 1 && !in_range(reactions[0], t) {
                let r = reactions[0];
                return Err(refuse(
                    format!(
                        "ion_temperature_keV = {t} keV is outside the stated validity range of the Bosch-Hale reactivity fit for {}: {} (Bosch & Hale 1992; UWFDM-1268 Table 7). The fit was made and checked only inside it and must not be extrapolated (the D(d,n)3He form even has a pole near 1 MeV)",
                        r.label(),
                        range_text(r)
                    ),
                    Some("use a temperature inside the range, or another source for this temperature"),
                ));
            }
            if reactions.len() > 1 && !reactions.iter().any(|&r| in_range(r, t)) {
                return Err(refuse(
                    format!("ion_temperature_keV = {t} keV is outside every reaction's validity range (D-T and both D-D branches 0.2 to 100 keV, D-3He 0.5 to 190 keV)"),
                    None,
                ));
            }
            out.insert("ion_temperature_keV".into(), json!(t));
            out.insert("ion_temperature_K".into(), json!(t * KEV_K));
            let mut sv = [None; 4];
            for (i, &r) in reactions.iter().enumerate() {
                fixed(r, &mut out);
                sv[i] = at(r, t, &mut out);
                if sv[i].is_none() {
                    warnings.push(format!(
                        "{} is outside its validity range at {t} keV ({}); its reactivity readings are null",
                        r.label(),
                        range_text(r)
                    ));
                }
            }
            if reactions.len() == 4 {
                let dd = match (sv[1], sv[2]) {
                    (Some(a), Some(b)) => Some(a + b),
                    _ => None,
                };
                out.insert("sigmav_m3_s_DD_total".into(), json!(dd));
                out.insert("ratio_DT_to_DD_total".into(), json!(sv[0].zip(dd).map(|(a, b)| a / b)));
                out.insert("ratio_DT_to_DHe3".into(), json!(sv[0].zip(sv[3]).map(|(a, b)| a / b)));
            }
        }
        "peak" => {
            if reactions.len() != 1 {
                return Err(refuse("mode `peak` takes one reaction, not `all`", Some("use reaction DT")));
            }
            let r = reactions[0];
            let Some(tp) = bosch_hale::peak(r) else {
                return Err(refuse(
                    format!("⟨σv⟩ of {} has no maximum inside the fit's validity range ({}): it still rises at the upper limit", r.label(), range_text(r)),
                    Some("only D-T peaks inside its range; for the others the maximum lies above the range the fit covers"),
                ));
            };
            let s = r.key();
            fixed(r, &mut out);
            out.insert(format!("peak_T_keV_{s}"), json!(tp));
            out.insert(format!("peak_sigmav_m3_s_{s}"), json!(bosch_hale::eval(r, tp).sigmav_cm3_s * 1e-6));
        }
        _ => return Err(refuse(format!("mode `{mode}` is not known"), Some("use reactivity or peak"))),
    }
    out.insert("all_in_range".into(), json!(warnings.is_empty()));
    out.insert("warnings".into(), json!(warnings));
    Ok(Value::Object(out))
}
