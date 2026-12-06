//! Invntr instrument: kinematical X-ray powder diffraction (XRD) structure-factor
//! and 1D profile synthesizer.

mod constants;
mod form_factors;
mod lattice;
mod solver;
mod symmetry;

#[cfg(test)]
mod tests;

use serde_json::{json, Map, Value};
use std::fs;
use std::process;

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

    match solver::dispatch(inputs) {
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
