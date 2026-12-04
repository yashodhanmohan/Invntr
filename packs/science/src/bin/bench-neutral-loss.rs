#![forbid(unsafe_code)]

use bench_protocol::{Request, done, fail};
use serde_json::{Value, json};

struct NeutralLoss {
    formula: &'static str,
    name: &'static str,
    mass: f64,
}

const LOSSES: &[NeutralLoss] = &[
    NeutralLoss { formula: "CH4", name: "methane", mass: 16.031300 },
    NeutralLoss { formula: "NH3", name: "ammonia", mass: 17.026549 },
    NeutralLoss { formula: "H2O", name: "water", mass: 18.010565 },
    NeutralLoss { formula: "HF", name: "hydrogen fluoride", mass: 20.006228 },
    NeutralLoss { formula: "HCN", name: "hydrogen cyanide", mass: 27.010899 },
    NeutralLoss { formula: "CO", name: "carbon monoxide", mass: 27.994915 },
    NeutralLoss { formula: "C2H4", name: "ethylene", mass: 28.031300 },
    NeutralLoss { formula: "CH2O", name: "formaldehyde", mass: 30.010565 },
    NeutralLoss { formula: "CH3NH2", name: "methylamine", mass: 31.042199 },
    NeutralLoss { formula: "CH3OH", name: "methanol", mass: 32.026215 },
    NeutralLoss { formula: "H2S", name: "hydrogen sulfide", mass: 33.987721 },
    NeutralLoss { formula: "HCl", name: "hydrogen chloride", mass: 35.976678 },
    NeutralLoss { formula: "C2H2O", name: "ketene / acetyl", mass: 42.010565 },
    NeutralLoss { formula: "C3H6", name: "propene", mass: 42.046950 },
    NeutralLoss { formula: "CHNO", name: "isocyanic acid", mass: 43.005814 },
    NeutralLoss { formula: "CO2", name: "carbon dioxide", mass: 43.989829 },
    NeutralLoss { formula: "C2H4O", name: "acetaldehyde", mass: 44.026215 },
    NeutralLoss { formula: "HCOOH", name: "formic acid", mass: 46.005479 },
    NeutralLoss { formula: "C2H5OH", name: "ethanol", mass: 46.041865 },
    NeutralLoss { formula: "CH3COOH", name: "acetic acid", mass: 60.021129 },
    NeutralLoss { formula: "SO2", name: "sulfur dioxide", mass: 63.961900 },
    NeutralLoss { formula: "SO3", name: "sulfate (SO3)", mass: 79.956815 },
    NeutralLoss { formula: "HPO3", name: "metaphosphate", mass: 79.966331 },
    NeutralLoss { formula: "H3PO4", name: "phosphoric acid", mass: 97.976895 },
    NeutralLoss { formula: "C5H8O4", name: "pentose", mass: 132.042259 },
    NeutralLoss { formula: "C6H10O4", name: "deoxyhexose", mass: 146.057909 },
    NeutralLoss { formula: "C6H10O5", name: "hexose", mass: 162.052823 },
    NeutralLoss { formula: "C6H8O6", name: "glucuronide", mass: 176.032088 },
];

fn main() {
    let req = Request::read();
    let precursor_mz = req.f64("precursor_mz").unwrap_or_else(|| {
        fail("missing required input 'precursor_mz'", Some("provide the singly charged precursor m/z"))
    });
    let tol_da = req.f64("tol_da").unwrap_or(0.01);
    let arr = req
        .inputs
        .get("peaks")
        .and_then(Value::as_array)
        .unwrap_or_else(|| fail("missing required input 'peaks'", Some("provide [[mz, intensity], ...]")));

    let mut matches = Vec::new();
    for item in arr {
        let pair = match item.as_array() {
            Some(p) if p.len() == 2 => p,
            _ => continue,
        };
        let mz = match pair[0].as_f64() { Some(v) => v, None => continue };
        let inten = match pair[1].as_f64() { Some(v) => v, None => continue };
        let obs_loss = precursor_mz - mz;
        if obs_loss <= 0.5 {
            continue;
        }
        for nl in LOSSES {
            let err = obs_loss - nl.mass;
            if err.abs() <= tol_da {
                matches.push(json!({
                    "fragment_mz": mz,
                    "intensity": inten,
                    "observed_loss_Da": obs_loss,
                    "formula": nl.formula,
                    "name": nl.name,
                    "exact_loss_Da": nl.mass,
                    "error_mDa": err * 1000.0,
                }));
            }
        }
    }

    let top_formula = matches
        .iter()
        .max_by(|a, b| {
            a["intensity"]
                .as_f64()
                .unwrap_or(0.0)
                .total_cmp(&b["intensity"].as_f64().unwrap_or(0.0))
        })
        .and_then(|m| m["formula"].as_str())
        .map(String::from);

    done(json!({
        "precursor_mz": precursor_mz,
        "match_count": matches.len(),
        "top_loss_formula": top_formula,
        "matches": matches,
    }));
}
