//! Bench instrument `potion`: runs a batch of PotionCraft engine commands (draw.smiles, mol
//! info, reaction tables, NMR processing, ...) on one document: new, a SMILES, or a staged file.
//! Files are read from the run's folder and written only there; saves under out/ become outputs.

use bench_potion_automation::{Filesystem, Headless};
use bench_potion_engine::Session;
use bench_protocol::{Request, done, fail, out};
use serde_json::{Value, json};

fn confined(v: &Value) {
    match v {
        Value::Object(m) => {
            for (k, x) in m {
                if let (true, Some(p)) = (k == "path" || k == "save" || k == "open", x.as_str()) {
                    if p.starts_with('/') || p.starts_with('~') || p.contains("..") || p.contains(':') {
                        fail(&format!("path {p:?} leaves the run's folder"), Some("use relative paths: inputs/<file> to read, out/<file> to write"));
                    }
                }
                confined(x);
            }
        }
        Value::Array(a) => a.iter().for_each(confined),
        _ => {}
    }
}

fn main() {
    let req = Request::read();
    let here = std::env::current_dir().unwrap();
    let _ = std::fs::create_dir_all(here.join("out"));
    // Trusted mode, as the CLI runs, so table and file exports work; every path in the request
    // is checked first to stay inside the run's folder (relative, no "..").
    confined(&Value::Object(req.inputs.clone()));
    let mut h = Headless::new(Session::default(), Filesystem::TrustedLocal);
    if let Some(filter) = req.str("commands") {
        done(json!({"commands": h.command_list(if filter.is_empty() { None } else { Some(filter) })}));
    }
    if let Some(smiles) = req.str("smiles") {
        if let Err(e) = h.command_run("draw.smiles", json!({"text": smiles})) {
            fail(&format!("smiles: {e}"), None);
        }
    } else if let Some(path) = req.str("open") {
        if let Err(e) = h.open(path) {
            fail(&format!("open {path}: {e}"), Some("open takes a staged file, e.g. open=\"@r0003/route.mol\""));
        }
    }
    let steps = req.inputs.get("steps").and_then(Value::as_array).cloned().unwrap_or_default();
    let reply = h.batch(&steps);
    let text = serde_json::to_string_pretty(&reply).unwrap();
    std::fs::write(out("batch.json"), &text).unwrap();
    if !reply["failed"].is_null() {
        let at = &reply["failed"];
        fail(&format!("the batch stopped at step {} ({}): {}", if at["step"].is_null() { &at["index"] } else { &at["step"] }, at["id"], at["error"]), Some("see out/batch.json for the steps that ran; commands=\"<filter>\" lists parameters"));
    }
    if let Some(path) = req.str("save") {
        if let Err(e) = h.save(Some(path)) {
            fail(&format!("save {path}: {e}"), Some("save under out/, e.g. out/route.potion"));
        }
    }
    if text.len() <= 60_000 {
        done(reply)
    }
    done(json!({"completed": reply["completed"], "note": "reply too large for readings; it is in batch.json"}))
}
