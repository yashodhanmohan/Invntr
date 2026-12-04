//! What a pull request changes, and whether it loosens the known answers.
//!
//! Known answers can be added, never quietly loosened. A PR that removes or renames a case,
//! changes a case's inputs or expected value, widens a tolerance or drops a checked reading is
//! flagged `loosens-checks`, and only an admin can merge it (correcting a wrong known answer is
//! legitimate, and goes through that path with its source).

use crate::Files;
use serde_json::{json, Value};

pub const LOOSENS: &str = "loosens-checks";

/// The diff between a base version and a PR: `(diff, flags)`.
pub fn packages(base_files: &Files, base_manifest: &Value, new_files: &Files, new_manifest: &Value) -> (Value, Vec<String>) {
    let added: Vec<&String> = new_files.keys().filter(|k| !base_files.contains_key(*k)).collect();
    let removed: Vec<&String> = base_files.keys().filter(|k| !new_files.contains_key(*k)).collect();
    let changed: Vec<&String> = new_files.keys().filter(|k| base_files.get(*k).is_some_and(|b| b != &new_files[*k])).collect();

    let cases = |m: &Value| -> Vec<(String, Value)> {
        m["selftest"].as_array().map(|a| a.iter().map(|c| (c["name"].as_str().unwrap_or("").to_string(), c.clone())).collect()).unwrap_or_default()
    };
    let (base_cases, new_cases) = (cases(base_manifest), cases(new_manifest));
    let find = |list: &[(String, Value)], n: &str| list.iter().find(|(k, _)| k == n).map(|(_, v)| v.clone());
    let added_cases = new_cases.iter().filter(|(n, _)| find(&base_cases, n).is_none()).count();
    let mut removed_cases = vec![];
    let mut loosened = vec![];
    for (name, bc) in &base_cases {
        let Some(nc) = find(&new_cases, name) else {
            removed_cases.push(name.clone());
            continue;
        };
        if nc["inputs"] != bc["inputs"] {
            loosened.push(format!("case {name:?} changed its inputs"));
        }
        for (reading, be) in bc["expect"].as_object().into_iter().flatten() {
            let ne = &nc["expect"][reading];
            if !ne.is_object() {
                loosened.push(format!("case {name:?} no longer checks {reading}"));
                continue;
            }
            for tol in ["rel_tol", "abs_tol"] {
                if let (Some(b), Some(n)) = (be[tol].as_f64(), ne[tol].as_f64().or(Some(f64::INFINITY))) {
                    if n > b {
                        loosened.push(format!("case {name:?}: {reading} widened {tol}"));
                    }
                }
            }
            for key in ["value", "equals", "min", "max"] {
                if be.get(key).is_some() && ne.get(key) != be.get(key) {
                    loosened.push(format!("case {name:?}: {reading} changed its expected {key}"));
                }
            }
        }
    }
    if !removed_cases.is_empty() {
        loosened.insert(0, format!("removed known-answer cases: {}", removed_cases.join(", ")));
    }
    let flags = if loosened.is_empty() { vec![] } else { vec![LOOSENS.to_string()] };
    (json!({"added_files": added, "removed_files": removed, "changed_files": changed, "added_selftests": added_cases,
            "removed_selftests": removed_cases, "loosened_reasons": loosened}), flags)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(cases: Value) -> Value {
        json!({"selftest": cases})
    }
    fn case(name: &str, value: f64, tol: f64) -> Value {
        json!({"name": name, "inputs": {"a": 1}, "expect": {"x": {"value": value, "rel_tol": tol}}})
    }

    #[test]
    fn adding_cases_is_fine_loosening_is_flagged() {
        let base = m(json!([case("c1", 1.0, 1e-6)]));
        let (d, flags) = packages(&Files::new(), &base, &Files::new(), &m(json!([case("c1", 1.0, 1e-6), case("c2", 2.0, 1e-6)])));
        assert!(flags.is_empty());
        assert_eq!(d["added_selftests"], 1);
        for (new, why) in [
            (m(json!([case("c1", 1.0, 1e-3)])), "widened rel_tol"),
            (m(json!([case("c1", 1.1, 1e-6)])), "changed its expected value"),
            (m(json!([])), "removed known-answer cases"),
            (m(json!([{"name": "c1", "inputs": {"a": 2}, "expect": {"x": {"value": 1.0, "rel_tol": 1e-6}}}])), "changed its inputs"),
            (m(json!([{"name": "c1", "inputs": {"a": 1}, "expect": {"y": {"value": 1.0}}}])), "no longer checks x"),
            (m(json!([{"name": "c1", "inputs": {"a": 1}, "expect": {"x": {"value": 1.0}}}])), "widened rel_tol"),
        ] {
            let (d, flags) = packages(&Files::new(), &base, &Files::new(), &new);
            assert_eq!(flags, vec![LOOSENS], "{why}");
            assert!(d["loosened_reasons"].to_string().contains(why), "{why}: {d}");
        }
    }

    #[test]
    fn file_changes_are_listed() {
        let f = |l: &[(&str, &str)]| l.iter().map(|(a, b)| (a.to_string(), b.as_bytes().to_vec())).collect::<Files>();
        let (d, _) = packages(&f(&[("a", "1"), ("b", "2")]), &m(json!([])), &f(&[("a", "1"), ("b", "3"), ("c", "4")]), &m(json!([])));
        assert_eq!(d["added_files"], json!(["c"]));
        assert_eq!(d["changed_files"], json!(["b"]));
        assert_eq!(d["removed_files"], json!([]));
    }
}
