//! Shared pure-Rust scientific primitives for the Bench science pack.
#![forbid(unsafe_code)]

pub mod bio;
pub mod iupac;
pub mod linalg;
pub mod pdb;
pub mod smiles;

use serde_json::Value;

/// Sanitize a floating-point number for JSON (no NaN or Inf).
pub fn finite_json(x: f64) -> Value {
    if x.is_finite() {
        serde_json::json!(x)
    } else {
        Value::Null
    }
}

/// Round to `digits` decimal places if finite, else return the value unchanged.
pub fn round_n(x: f64, digits: i32) -> f64 {
    if !x.is_finite() {
        return x;
    }
    let f = 10_f64.powi(digits);
    (x * f).round() / f
}

/// Read text either from an inline string input or a staged bench-file input under `inputs/`.
pub fn read_text_or_file(
    req: &bench_protocol::Request,
    text_key: &str,
    file_key: &str,
) -> Result<String, String> {
    if let Some(s) = req.str(text_key) {
        if !s.trim().is_empty() {
            return Ok(s.to_string());
        }
    }
    if let Some(path) = req.str(file_key) {
        if !path.trim().is_empty() {
            return std::fs::read_to_string(path)
                .map_err(|e| format!("cannot read staged file '{path}': {e}"));
        }
    }
    Err(format!(
        "provide either '{text_key}' (inline text) or '{file_key}' (staged file)"
    ))
}
