//! When two labs' readings of the same instrument on the same inputs agree. One rule, used by the
//! registry's quorum, by a rating's or a vote's evidence, by `invntr replay` and by recipes.
//!
//! Instruments are deterministic, but two machines do not round alike. So:
//!
//! - **Two numbers agree** when they are equal, or differ by at most the relative tolerance: the
//!   manifest's `replay_rel_tol`, never tighter than `1e-9`.
//! - **A reading that should be zero** (a residual, an energy balance error, a mean offset) holds
//!   nothing but rounding noise, and its digits differ freely between machines. The instrument's
//!   author names such readings and how far from zero noise can reach:
//!   `"agreement": {"near_zero": {"mean_offset_mm": 1e-6, "cases.*.energy_difference": 1e-9}}`.
//!   Two labs agree on such a reading when **both** values lie within that band of zero. A band
//!   never excuses a gap between two real values: 75.9 against 40.8 disagrees whatever is declared.
//! - **A reading that is only so sharp by nature** (where a flat maximum sits, how many steps an
//!   adaptive integrator took) can be given its own, wider relative tolerance, at most `1e-3`:
//!   `"agreement": {"rel_tol": {"max_shear_depth_mm": 1e-6}}`.
//! - **A reading that is a small difference of large numbers** (how much a result changed between
//!   two meshes, the difference of two close frequencies) has few digits of its own, however many
//!   the numbers it came from had. Its author states how far apart two labs may be, in the
//!   reading's own unit: `"agreement": {"abs_tol": {"frequency_difference_pct": 1e-9}}`.
//! - Everything else (words, yes/no, the shape of lists and objects) must be the same.
//!
//! There is no way to leave a reading out of the comparison. A reading two honest machines cannot
//! agree on is a defect in the instrument: fix it, or stop reporting it.
//!
//! Paths are dotted, as in a known-answer case's `expect` (`cases.0.energy_difference`); `*`
//! stands for any one key or position. A wider tolerance or a new band loosens the check between
//! labs, and a pull request that does so is flagged like any other loosening ([`crate::diff`]).

use serde_json::{json, Value};

/// The tightest relative tolerance two machines are ever held to.
pub const FLOOR: f64 = 1e-9;
/// The widest relative tolerance an instrument may declare, for all its readings or for one.
pub const WIDEST: f64 = 1e-3;

/// An instrument's agreement rule, read from its manifest.
#[derive(Debug, Clone, PartialEq)]
pub struct Rule {
    pub rel_tol: f64,
    /// Readings that should be zero: path pattern, and the band around zero.
    pub near_zero: Vec<(Vec<String>, f64)>,
    /// Readings with their own, wider relative tolerance: path pattern, and the tolerance.
    pub wider: Vec<(Vec<String>, f64)>,
    /// Readings two labs may differ on by an absolute amount: path pattern, and the amount.
    pub within: Vec<(Vec<String>, f64)>,
}

fn patterns(v: &Value, keep: impl Fn(f64) -> bool) -> Vec<(Vec<String>, f64)> {
    let mut out: Vec<(Vec<String>, f64)> = v.as_object().into_iter().flatten().filter_map(|(path, x)| x.as_f64().filter(|x| x.is_finite() && keep(*x)).map(|x| (path.split('.').map(String::from).collect(), x))).collect();
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

fn matching(list: &[(Vec<String>, f64)], path: &[&str]) -> Option<f64> {
    list.iter()
        .filter(|(pattern, _)| pattern.len() == path.len() && pattern.iter().zip(path).all(|(p, s)| p == "*" || p == s))
        .map(|(_, x)| *x)
        .fold(None, |best: Option<f64>, x| Some(best.map_or(x, |b| b.max(x))))
}

impl Rule {
    pub fn of(manifest: &Value) -> Rule {
        let rel_tol = manifest["replay_rel_tol"].as_f64().unwrap_or(0.0).max(FLOOR);
        Rule {
            rel_tol,
            near_zero: patterns(&manifest["agreement"]["near_zero"], |b| b > 0.0),
            wider: patterns(&manifest["agreement"]["rel_tol"], |t| t > rel_tol && t <= WIDEST),
            within: patterns(&manifest["agreement"]["abs_tol"], |t| t > 0.0),
        }
    }

    /// The plain rule: numbers within `rel_tol` (never tighter than the floor), nothing declared.
    pub fn plain(rel_tol: f64) -> Rule {
        Rule { rel_tol: rel_tol.max(FLOOR), near_zero: vec![], wider: vec![], within: vec![] }
    }

    /// The band around zero declared for the reading at `path`, if any (the widest that matches).
    pub fn band(&self, path: &[&str]) -> Option<f64> {
        matching(&self.near_zero, path)
    }

    /// The absolute difference allowed for the reading at `path`, if its author declared one.
    pub fn abs_tol(&self, path: &[&str]) -> Option<f64> {
        matching(&self.within, path)
    }

    /// The relative tolerance the reading at `path` is held to.
    pub fn tolerance(&self, path: &[&str]) -> f64 {
        matching(&self.wider, path).unwrap_or(self.rel_tol).max(self.rel_tol)
    }

    /// Whether two numbers read at `path` agree.
    pub fn numbers(&self, path: &[&str], x: f64, y: f64) -> bool {
        x == y
            || (x - y).abs() <= self.tolerance(path) * x.abs().max(y.abs())
            || self.band(path).is_some_and(|b| x.abs() <= b && y.abs() <= b)
            || self.abs_tol(path).is_some_and(|t| (x - y).abs() <= t)
    }

    /// Whether two sets of readings (any JSON) agree.
    pub fn agree(&self, a: &Value, b: &Value) -> bool {
        self.differences(a, b, 1).is_empty()
    }

    /// The readings two sets disagree on, at most `limit`: `{"reading", "a", "b"}` each.
    pub fn differences(&self, a: &Value, b: &Value, limit: usize) -> Vec<Value> {
        let mut out = vec![];
        self.walk(&mut vec![], a, b, limit, &mut out);
        out
    }

    fn walk(&self, path: &mut Vec<String>, a: &Value, b: &Value, limit: usize, out: &mut Vec<Value>) {
        if out.len() >= limit {
            return;
        }
        match (a, b) {
            (Value::Number(x), Value::Number(y)) => {
                let at: Vec<&str> = path.iter().map(String::as_str).collect();
                if !self.numbers(&at, x.as_f64().unwrap_or(f64::NAN), y.as_f64().unwrap_or(f64::NAN)) {
                    out.push(json!({"reading": path.join("."), "a": a, "b": b}));
                }
            }
            (Value::Array(x), Value::Array(y)) if x.len() == y.len() => {
                for (i, (p, q)) in x.iter().zip(y).enumerate() {
                    path.push(i.to_string());
                    self.walk(path, p, q, limit, out);
                    path.pop();
                }
            }
            (Value::Object(x), Value::Object(y)) if x.len() == y.len() && x.keys().all(|k| y.contains_key(k)) => {
                for (k, p) in x {
                    path.push(k.clone());
                    self.walk(path, p, &y[k], limit, out);
                    path.pop();
                }
            }
            _ if a == b => {}
            _ => out.push(json!({"reading": path.join("."), "a": shape(a), "b": shape(b)})),
        }
    }

    /// The rule in words, for a page: `["numbers within 1e-9 relative", "mean_offset_mm: both within 1e-6 of zero"]`.
    pub fn describe(&self) -> Vec<String> {
        let mut out = vec![format!("numbers within {:e} of each other, relative", self.rel_tol)];
        out.extend(self.wider.iter().map(|(p, t)| format!("{}: within {t:e}, relative", p.join("."))));
        out.extend(self.within.iter().map(|(p, t)| format!("{}: within {t:e} of each other", p.join("."))));
        out.extend(self.near_zero.iter().map(|(p, b)| format!("{}: both within {b:e} of zero", p.join("."))));
        out
    }
}

/// A short stand-in for a reading that differs in kind or shape, so a report stays small.
fn shape(v: &Value) -> Value {
    match v {
        Value::Array(a) => json!(format!("a list of {}", a.len())),
        Value::Object(o) => json!(format!("an object with {} keys", o.len())),
        other => other.clone(),
    }
}

/// The package rule for a manifest's `agreement` block and tolerance.
pub fn check(manifest: &Value) -> crate::Result<()> {
    if let Some(t) = manifest.get("replay_rel_tol") {
        if !t.as_f64().is_some_and(|t| t.is_finite() && (0.0..=WIDEST).contains(&t)) {
            return Err(crate::Refusal::new("replay_rel_tol must be a number from 0 to 0.001").hint("it is how closely two machines must reproduce every reading; a looser instrument is not deterministic enough to share"));
        }
    }
    let Some(a) = manifest.get("agreement") else { return Ok(()) };
    let Some(o) = a.as_object() else { return Err(crate::Refusal::new("agreement must be an object: {\"near_zero\": {\"<reading>\": <band>}, \"rel_tol\": {\"<reading>\": <tolerance>}}")) };
    if let Some(k) = o.keys().find(|k| !["near_zero", "rel_tol", "abs_tol"].contains(&k.as_str())) {
        return Err(crate::Refusal::new(format!("agreement.{k} is not known; only near_zero, rel_tol and abs_tol are")).hint("a reading cannot be left out of the comparison between labs: fix it or stop reporting it"));
    }
    for (key, list) in o {
        let Some(entries) = list.as_object() else { return Err(crate::Refusal::new(format!("agreement.{key} must be an object of reading: number"))) };
        for (path, x) in entries {
            if path.is_empty() || path.split('.').any(|s| s.is_empty()) {
                return Err(crate::Refusal::new(format!("agreement.{key}: {path:?} is not a reading's path")).hint("use dotted paths as in a known-answer case's expect, with * for any one key or position"));
            }
            if path.split('.').all(|s| s == "*") {
                return Err(crate::Refusal::new(format!("agreement.{key}: {path:?} names every reading")).hint("name the readings it is for; replay_rel_tol is the tolerance for all of them"));
            }
            let ok = match key.as_str() {
                "rel_tol" => x.as_f64().is_some_and(|t| t.is_finite() && t > FLOOR && t <= WIDEST),
                _ => x.as_f64().is_some_and(|b| b.is_finite() && b > 0.0),
            };
            if !ok {
                return Err(crate::Refusal::new(match key.as_str() {
                    "rel_tol" => format!("agreement.rel_tol.{path}: a relative tolerance above {FLOOR:e} and at most {WIDEST:e}"),
                    _ => format!("agreement.{key}.{path}: must be a positive number, in the reading's own unit"),
                }));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_agree_relatively_and_shape_must_match() {
        let r = Rule::plain(0.0);
        assert_eq!(r.rel_tol, FLOOR);
        assert!(r.agree(&json!({"a": [1.0, 2.0], "w": "mode"}), &json!({"a": [1.0, 2.000000000001], "w": "mode"})));
        assert!(!r.agree(&json!({"a": 1.0}), &json!({"a": 1.001})));
        assert!(!r.agree(&json!({"a": [1.0]}), &json!({"a": [1.0, 2.0]})));
        assert!(!r.agree(&json!({"a": 1.0}), &json!({"b": 1.0})));
        assert!(!r.agree(&json!({"a": "x"}), &json!({"a": "y"})));
        // Zero against rounding noise disagrees unless the author declared the reading a residual.
        assert!(!r.agree(&json!({"residual": 0.0}), &json!({"residual": 2e-15})));
        let d = r.differences(&json!({"a": {"b": [1.0, 5.0]}, "c": 1}), &json!({"a": {"b": [1.0, 6.0]}, "c": 2}), 10);
        assert_eq!(d, vec![json!({"reading": "a.b.1", "a": 5.0, "b": 6.0}), json!({"reading": "c", "a": 1, "b": 2})]);
        assert_eq!(r.differences(&json!({"a": 1, "b": 2, "c": 3}), &json!({"a": 9, "b": 9, "c": 9}), 2).len(), 2);
    }

    #[test]
    fn a_band_covers_noise_around_zero_and_nothing_else() {
        let m = json!({"replay_rel_tol": 1e-8, "agreement": {"near_zero": {"mean_offset_mm": 1e-6, "cases.*.energy_difference": 1e-12, "trap.equilibrium_mm.*": 1e-9}}});
        let r = Rule::of(&m);
        assert_eq!(r.rel_tol, 1e-8);
        // Both within the band of zero: agree, whatever their digits or signs.
        assert!(r.agree(&json!({"mean_offset_mm": 2.97e-11}), &json!({"mean_offset_mm": -2.98e-11})));
        assert!(r.agree(&json!({"cases": {"a": {"energy_difference": -2.2e-15}}}), &json!({"cases": {"a": {"energy_difference": 2.2e-15}}})));
        assert!(r.agree(&json!({"trap": {"equilibrium_mm": [0.0, 1.5, 2.6e-14]}}), &json!({"trap": {"equilibrium_mm": [0.0, 1.5, -9.8e-15]}})));
        // One of the two outside the band: the band does not apply, and they differ.
        assert!(!r.agree(&json!({"mean_offset_mm": 2e-11}), &json!({"mean_offset_mm": 0.5})));
        assert!(!r.agree(&json!({"mean_offset_mm": 0.4}), &json!({"mean_offset_mm": 0.5})));
        // A reading nobody declared is held to the relative rule.
        assert!(!r.agree(&json!({"other": 2e-15}), &json!({"other": -2e-15})));
        // The pattern's length must match: a band on a.* is not a band on a.b.c.
        assert_eq!(r.band(&["cases", "a", "energy_difference"]), Some(1e-12));
        assert_eq!(r.band(&["cases", "a", "deeper", "energy_difference"]), None);
        assert_eq!(r.describe().len(), 4);
    }

    #[test]
    fn a_small_difference_of_large_numbers_is_compared_absolutely() {
        let r = Rule::of(&json!({"agreement": {"abs_tol": {"points.*.change": 1e-7}}}));
        assert!(r.agree(&json!({"points": [{"change": 1.65904e-5}]}), &json!({"points": [{"change": 1.66038e-5}]})));
        assert!(!r.agree(&json!({"points": [{"change": 1.6e-5}]}), &json!({"points": [{"change": 2.6e-5}]})));
        assert!(!r.agree(&json!({"other": 1.65904e-5}), &json!({"other": 1.66038e-5})));
        assert_eq!(r.describe().len(), 2);
    }

    #[test]
    fn one_reading_can_have_its_own_wider_tolerance() {
        let r = Rule::of(&json!({"agreement": {"rel_tol": {"integrator.evaluations": 1e-3, "bodies.*.max_shear_depth_mm": 1e-6}}}));
        assert!(r.agree(&json!({"integrator": {"evaluations": 19207}, "power_uW": 222.3}), &json!({"integrator": {"evaluations": 19201}, "power_uW": 222.3})));
        assert!(r.agree(&json!({"bodies": {"body_1": {"max_shear_depth_mm": 0.13189906750}}}), &json!({"bodies": {"body_1": {"max_shear_depth_mm": 0.13189906955}}})));
        // Every other reading stays at the instrument's tolerance.
        assert!(!r.agree(&json!({"power_uW": 222.3}), &json!({"power_uW": 222.3001})));
        assert_eq!(r.tolerance(&["integrator", "evaluations"]), 1e-3);
        assert_eq!(r.tolerance(&["power_uW"]), FLOOR);
    }

    #[test]
    fn the_block_is_checked_and_nothing_can_be_left_out() {
        assert!(check(&json!({})).is_ok());
        assert!(check(&json!({"replay_rel_tol": 1e-6, "agreement": {"near_zero": {"mean_offset_mm": 1e-6}}})).is_ok());
        for (m, why) in [
            (json!({"replay_rel_tol": 0.5}), "from 0 to 0.001"),
            (json!({"agreement": {"ignore": ["phase_deg"]}}), "only near_zero, rel_tol and abs_tol are"),
            (json!({"agreement": {"abs_tol": {"change": -1.0}}}), "must be a positive number"),
            (json!({"agreement": {"rel_tol": {"depth_mm": 0.5}}}), "at most"),
            (json!({"agreement": {"near_zero": {"*": 1.0}}}), "names every reading"),
            (json!({"agreement": {"near_zero": {"a..b": 1.0}}}), "not a reading's path"),
            (json!({"agreement": {"near_zero": {"a": 0}}}), "must be a positive number"),
            (json!({"agreement": []}), "must be an object"),
        ] {
            let e = check(&m).unwrap_err();
            assert!(e.error.contains(why), "{why}: {}", e.error);
        }
    }
}
