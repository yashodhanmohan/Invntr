//! The Bench instrument protocol for Rust instruments. The kernel starts the instrument in a
//! fresh folder holding `request.json`; the instrument writes `result.json` and files under `out/`.
//!
//! Linking this crate also gives the instrument the same transcendental functions on every
//! machine (`bench-portable-math`), which is what lets two labs agree on its readings to the
//! last digits.

use serde_json::{Map, Value, json};
use std::path::PathBuf;

/// The inputs, already checked against the manifest schema and with defaults filled.
pub struct Request {
    pub inputs: Map<String, Value>,
}

impl Request {
    pub fn read() -> Request {
        let text = std::fs::read_to_string("request.json").unwrap_or_else(|e| fail(&format!("cannot read request.json: {e}"), None));
        let v: Value = serde_json::from_str(&text).unwrap_or_else(|e| fail(&format!("request.json is not JSON: {e}"), None));
        Request { inputs: v["inputs"].as_object().cloned().unwrap_or_default() }
    }
    pub fn str(&self, k: &str) -> Option<&str> {
        self.inputs.get(k).and_then(Value::as_str)
    }
    pub fn f64(&self, k: &str) -> Option<f64> {
        self.inputs.get(k).and_then(Value::as_f64)
    }
    pub fn bool(&self, k: &str) -> Option<bool> {
        self.inputs.get(k).and_then(Value::as_bool)
    }
}

/// Path of an output file under `out/`, creating the folder.
pub fn out(name: &str) -> PathBuf {
    let _ = std::fs::create_dir_all("out");
    PathBuf::from("out").join(name)
}

/// Writes the readings and exits.
pub fn done(values: Value) -> ! {
    write(&json!({"values": values}));
    std::process::exit(0)
}

/// Writes an error the caller can act on, and exits. The kernel journals it as a failed run.
pub fn fail(error: &str, hint: Option<&str>) -> ! {
    write(&json!({"error": error, "hint": hint}));
    std::process::exit(0)
}

fn write(v: &Value) {
    // Every instrument ends here, so every instrument carries the portable maths library: its
    // sin, exp, pow and the rest give the same bits on every machine (see bench-portable-math).
    std::hint::black_box(bench_portable_math::anchor());
    std::fs::write("result.json", serde_json::to_string_pretty(v).unwrap()).expect("cannot write result.json");
}
