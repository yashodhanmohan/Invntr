mod cascade;
mod circles;
mod complex;
mod convert;
mod matching;
mod stability;
#[cfg(test)]
mod tests;

use serde_json::{json, Value};
use std::fs;
use std::path::Path;

fn dispatch(inputs: &Value) -> Result<(Value, Vec<String>), String> {
    let mode = inputs
        .get("mode")
        .and_then(Value::as_str)
        .ok_or_else(|| {
            "missing required string field 'mode' (expected convert, cascade, stability_gain, or match)".to_string()
        })?;
    match mode {
        "convert" => convert::run_convert(inputs),
        "cascade" => cascade::run_cascade(inputs),
        "stability_gain" => stability::run_stability_gain(inputs),
        "match" => matching::run_match(inputs),
        other => Err(format!(
            "unsupported mode '{other}'; expected convert, cascade, stability_gain, or match"
        )),
    }
}

fn write_result(path: &Path, payload: &Value) -> Result<(), String> {
    let text = serde_json::to_string_pretty(payload)
        .map_err(|e| format!("failed to serialize result.json: {e}"))?;
    fs::write(path, text).map_err(|e| format!("failed to write result.json: {e}"))
}

fn main() {
    let req_path = Path::new("request.json");
    let res_path = Path::new("result.json");

    let req_text = match fs::read_to_string(req_path) {
        Ok(t) => t,
        Err(e) => {
            let _ = write_result(
                res_path,
                &json!({
                    "error": format!("failed to read request.json: {e}"),
                    "hint": "invoke the instrument via invntr run inside a scratch directory containing request.json",
                }),
            );
            return;
        }
    };

    let req: Value = match serde_json::from_str(&req_text) {
        Ok(v) => v,
        Err(e) => {
            let _ = write_result(
                res_path,
                &json!({
                    "error": format!("invalid JSON in request.json: {e}"),
                    "hint": "ensure request.json contains a valid JSON object with an 'inputs' field",
                }),
            );
            return;
        }
    };

    let inputs = req.get("inputs").unwrap_or(&req);
    match dispatch(inputs) {
        Ok((mut values, warnings)) => {
            if let Some(obj) = values.as_object_mut() {
                obj.insert("warnings".to_string(), json!(warnings));
            }
            if let Err(e) = write_result(res_path, &json!({ "values": values })) {
                eprintln!("{e}");
                std::process::exit(1);
            }
        }
        Err(msg) => {
            let _ = write_result(
                res_path,
                &json!({
                    "error": msg,
                    "hint": "check mode-specific parameters, reference impedances (Re(Z0) > 0), passive termination bounds (|Gamma| < 1), and matching feasibility",
                }),
            );
        }
    }
}
