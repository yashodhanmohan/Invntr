//! Secret test inputs for volunteer verifiers.
//!
//! A volunteer could copy an instrument's known answers out of its manifest and claim it ran them.
//! So each verification job also carries inputs nobody has seen, made here from the instrument's
//! input schema and a seed the registry keeps until it hands out the job. Honest volunteers in
//! different households get the same readings for them; a volunteer who did not run the code
//! cannot guess them.
//!
//! A challenge is one of the instrument's own known-answer cases with its numbers nudged: each
//! top-level number moved by up to 8 %, kept inside the schema's `minimum`/`maximum`, and rounded
//! to six figures so it prints the same everywhere. Numbers that are equal in the case move by the
//! same factor (a crystal's a = b stays true), and an angle in degrees that is a whole multiple of
//! 30 stays as it is (90 and 120 are set by symmetry). Whole numbers, words, switches and nested
//! inputs stay as the case has them. So a challenge asks a question the instrument is known to be
//! able to answer, a little to one side of where the answer is published.
//!
//! A case with no number to nudge (its inputs are a sequence, a structure, a nested study) is
//! asked as it stands: not secret, but a real question, and the volunteer still has to produce
//! every reading of it, not only the few the manifest publishes.
//!
//! (Drawing every input at random from the schema, as this did at first, asks mostly nonsense of
//! an instrument with required or structured inputs: it refuses, and all the volunteers learn is
//! that they agree on the refusal.) Only an instrument with no known-answer case at all gets that
//! schema draw: numbers within `minimum`/`maximum` (or within ±20 % of the default when no bounds
//! are given), integers rounded, one of an `enum`, a boolean either way.
//!
//! An instrument that refuses a challenge input is fine: the refusal must agree across households too.

use serde_json::{json, Map, Value};

/// `count` sets of inputs for `manifest`, from `seed`. Same manifest and seed, same inputs.
pub fn inputs(manifest: &Value, seed: u64, count: usize) -> Vec<Value> {
    let mut rng = SplitMix(seed ^ 0x9e37_79b9_7f4a_7c15);
    let props = manifest["inputs"]["properties"].as_object().cloned().unwrap_or_default();
    // Seeds are the cases with readings: a refusal case's inputs sit on a limit (degenerate
    // geometry, an impossible input), and a nudge off it asks a different question.
    let cases: Vec<&Map<String, Value>> = manifest["selftest"].as_array().into_iter().flatten().filter(|c| crate::cases::expected_refusal(c).is_none()).filter_map(|c| c["inputs"].as_object()).collect();
    (0..count)
        .map(|_| {
            if !cases.is_empty() {
                let case = cases[(rng.next() % cases.len() as u64) as usize];
                return Value::Object(nudge(case, &props, &mut rng).unwrap_or_else(|| case.clone()));
            }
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

/// A known-answer case's inputs with each top-level number moved by up to 8 %. `None` when the
/// case has no number that can move.
fn nudge(case: &Map<String, Value>, props: &Map<String, Value>, rng: &mut SplitMix) -> Option<Map<String, Value>> {
    let mut out = case.clone();
    let mut moved = false;
    // Numbers that are equal in the case move by the same factor, so a constraint between them
    // (a crystal cell's a = b, two equal spans) still holds after the nudge.
    let mut factor_of: std::collections::BTreeMap<u64, f64> = std::collections::BTreeMap::new();
    for (k, v) in case {
        let schema = props.get(k).unwrap_or(&Value::Null);
        // Counts and choices stay; so does a whole number the schema does not call a real number.
        let real = schema["type"] == "number" && schema["enum"].is_null();
        let Some(x) = v.as_f64().filter(|x| real && x.is_finite() && *x != 0.0 && !v.is_boolean()) else { continue };
        // An angle that is a whole multiple of 30 degrees is set by symmetry (90, 120), not measured: it stays.
        if schema["unit"].as_str().is_some_and(|u| u == "deg" || u == "degree" || u == "degrees") && (x / 30.0).fract() == 0.0 {
            continue;
        }
        let f = *factor_of.entry(x.to_bits()).or_insert_with(|| 0.92 + 0.16 * rng.unit());
        let mut y = round_sig(x * f, 6);
        if let Some(lo) = schema["minimum"].as_f64() {
            y = y.max(lo);
        }
        if let Some(hi) = schema["maximum"].as_f64() {
            y = y.min(hi);
        }
        if y != x {
            moved = true;
        }
        out.insert(k.clone(), json!(y));
    }
    moved.then_some(out)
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
    fn a_challenge_is_a_known_case_nudged() {
        let mut m = manifest();
        m["selftest"] = json!([
            {"name": "a", "inputs": {"length": 2.0, "g": 9.81, "steps": 40, "support": "cantilever", "curve": "@r0001/c.csv", "nested": {"x": 1.5}}},
            {"name": "b", "inputs": {"length": 9.9, "steps": 7}},
            {"name": "c", "inputs": {"support": "simply_supported"}}]);
        assert_eq!(inputs(&m, 5, 4), inputs(&m, 5, 4));
        assert_ne!(inputs(&m, 5, 4), inputs(&m, 6, 4));
        let (mut from_a, mut from_b, mut as_it_stands) = (0, 0, 0);
        for seed in 0..300 {
            for set in inputs(&m, seed, 1) {
                if set == json!({"support": "simply_supported"}) {
                    // Case c has no number to move: asked as it stands, never a draw from the schema.
                    as_it_stands += 1;
                    continue;
                }
                let l = set["length"].as_f64().unwrap();
                assert!((0.1..=10.0).contains(&l), "inside the schema: {l}");
                if set["curve"] == "@r0001/c.csv" {
                    // Case a: its numbers moved by at most 8 %, everything else as the case has it.
                    from_a += 1;
                    assert!(l != 2.0 && (2.0 * 0.92..=2.0 * 1.08 + 1e-9).contains(&l), "{l}");
                    let g = set["g"].as_f64().unwrap();
                    assert!((9.81 * 0.92..=9.81 * 1.08 + 1e-9).contains(&g), "{g}");
                    assert_eq!((set["steps"].clone(), set["support"].clone(), set["nested"].clone()), (json!(40), json!("cantilever"), json!({"x": 1.5})));
                } else {
                    // Case b: 9.9 can move up only as far as the schema's maximum.
                    from_b += 1;
                    assert!(set["steps"] == 7 && set.as_object().unwrap().len() == 2, "{set}");
                    assert!(l <= 10.0 && l >= 9.9 * 0.92 - 1e-9, "{l}");
                }
            }
        }
        assert!(from_a > 50 && from_b > 50 && as_it_stands > 50, "{from_a} {from_b} {as_it_stands}");
    }

    #[test]
    fn a_refusal_case_is_never_a_seed_and_the_others_draw_as_before() {
        let mut m = manifest();
        m["selftest"] = json!([{"name": "a", "inputs": {"length": 2.0, "steps": 40}}, {"name": "b", "inputs": {"length": 9.9, "steps": 7}}]);
        let mut with = m.clone();
        with["selftest"].as_array_mut().unwrap().push(json!({"name": "too short", "inputs": {"length": 0.0, "steps": 3}, "expect_refusal": "length must be positive"}));
        for seed in 0..50 {
            assert_eq!(inputs(&with, seed, 3), inputs(&m, seed, 3), "same draws as without the refusal case");
        }
    }

    #[test]
    fn equal_numbers_move_together_and_symmetry_angles_stay() {
        let m = json!({"inputs": {"properties": {
            "a": {"type": "number", "unit": "angstrom"}, "b": {"type": "number", "unit": "angstrom"}, "c": {"type": "number", "unit": "angstrom"},
            "alpha": {"type": "number", "unit": "deg"}, "gamma": {"type": "number", "unit": "deg"}, "tilt": {"type": "number", "unit": "deg"}
        }}, "selftest": [{"name": "hexagonal", "inputs": {"a": 4.759355, "b": 4.759355, "c": 12.99231, "alpha": 90.0, "gamma": 120.0, "tilt": 37.5}}]});
        for seed in 0..100 {
            let set = &inputs(&m, seed, 1)[0];
            assert_eq!(set["a"], set["b"], "a = b still holds");
            assert_eq!((set["alpha"].as_f64(), set["gamma"].as_f64()), (Some(90.0), Some(120.0)), "symmetry angles stay");
            assert_ne!(set["tilt"].as_f64(), Some(37.5), "an angle that is not a multiple of 30 moves");
        }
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
