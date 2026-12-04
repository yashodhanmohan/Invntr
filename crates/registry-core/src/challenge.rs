//! Secret test inputs for volunteer verifiers.
//!
//! A volunteer could copy an instrument's known answers out of its manifest and claim it ran them.
//! So each verification job also carries inputs nobody has seen, made here from the instrument's
//! input schema and a seed the registry keeps until it hands out the job. Honest volunteers in
//! different households get the same readings for them; a volunteer who did not run the code
//! cannot guess them.
//!
//! The inputs stay inside what the schema allows: numbers within `minimum`/`maximum` (or within
//! ±20 % of the default when no bounds are given), integers rounded, one of an `enum`, a boolean
//! either way. Inputs without a usable default or bounds keep their default (or are left out).
//! An instrument that refuses a challenge input is fine: the refusal must agree across households too.

use serde_json::{json, Map, Value};

/// `count` sets of inputs for `manifest`, from `seed`. Same manifest and seed, same inputs.
pub fn inputs(manifest: &Value, seed: u64, count: usize) -> Vec<Value> {
    let mut rng = SplitMix(seed ^ 0x9e37_79b9_7f4a_7c15);
    let props = manifest["inputs"]["properties"].as_object().cloned().unwrap_or_default();
    (0..count)
        .map(|_| {
            let mut out = Map::new();
            for (k, schema) in &props {
                if let Some(v) = draw(schema, &mut rng) {
                    out.insert(k.clone(), v);
                }
            }
            Value::Object(out)
        })
        .collect()
}

fn draw(s: &Value, rng: &mut SplitMix) -> Option<Value> {
    if let Some(choices) = s["enum"].as_array().filter(|a| !a.is_empty()) {
        return Some(choices[(rng.next() % choices.len() as u64) as usize].clone());
    }
    let ty = s["type"].as_str().unwrap_or("");
    match ty {
        "number" | "integer" => {
            let def = s["default"].as_f64();
            let (lo, hi) = match (s["minimum"].as_f64(), s["maximum"].as_f64(), def) {
                (Some(lo), Some(hi), _) if hi > lo => (lo, hi),
                (Some(lo), None, Some(d)) => (lo.max(d * 0.8), (d * 1.2).max(lo)),
                (None, Some(hi), Some(d)) => ((d * 0.8).min(hi), hi.min(d * 1.2)),
                (None, None, Some(d)) if d != 0.0 => (d.min(d * 0.8).min(d * 1.2), d.max(d * 0.8).max(d * 1.2)),
                _ => return def.map(|d| json!(d)),
            };
            let x = lo + rng.unit() * (hi - lo);
            Some(if ty == "integer" { json!(x.round() as i64) } else { json!(round_sig(x, 6)) })
        }
        "boolean" => Some(json!(rng.next() & 1 == 1)),
        _ => s.get("default").filter(|d| !d.is_null()).cloned(),
    }
}

/// Six significant figures: inputs a person can read, and that print the same everywhere.
fn round_sig(x: f64, sig: i32) -> f64 {
    if x == 0.0 || !x.is_finite() {
        return x;
    }
    let p = 10f64.powi(sig - 1 - x.abs().log10().floor() as i32);
    (x * p).round() / p
}

/// SplitMix64: small, fast, the same on every platform.
struct SplitMix(u64);

impl SplitMix {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }
    fn unit(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn manifest() -> Value {
        json!({"inputs": {"properties": {
            "length": {"type": "number", "minimum": 0.1, "maximum": 10.0, "default": 1.0},
            "g": {"type": "number", "default": 9.81},
            "steps": {"type": "integer", "minimum": 1, "maximum": 100},
            "support": {"enum": ["cantilever", "simply_supported"]},
            "verbose": {"type": "boolean"},
            "label": {"type": "string", "default": "run"},
            "curve": {"type": "string"}
        }}})
    }

    #[test]
    fn same_seed_same_inputs_different_seed_different_inputs() {
        let a = inputs(&manifest(), 42, 3);
        assert_eq!(a, inputs(&manifest(), 42, 3));
        assert_ne!(a, inputs(&manifest(), 43, 3));
        assert_ne!(a[0], a[1], "the sets within one job differ");
    }

    #[test]
    fn inputs_stay_inside_the_schema() {
        for seed in 0..200 {
            for set in inputs(&manifest(), seed, 2) {
                let l = set["length"].as_f64().unwrap();
                assert!((0.1..=10.0).contains(&l), "{l}");
                let g = set["g"].as_f64().unwrap();
                assert!((9.81 * 0.8..=9.81 * 1.2 + 1e-9).contains(&g), "{g}");
                let s = set["steps"].as_i64().unwrap();
                assert!((1..=100).contains(&s));
                assert!(["cantilever", "simply_supported"].contains(&set["support"].as_str().unwrap()));
                assert!(set["verbose"].is_boolean());
                assert_eq!(set["label"], "run");
                assert!(set.get("curve").is_none(), "no default, no bounds: left out");
            }
        }
    }
}
