//! What a pull request changes, and whether it loosens the known answers.
//!
//! Known answers can be added, never quietly loosened. A PR that removes a case, changes a
//! case's inputs or expected value, widens a tolerance or drops a checked reading is flagged
//! `loosens-checks`, and only an admin can merge it (correcting a wrong known answer is
//! legitimate, and goes through that path with its source).
//!
//! The rule by which labs agree on its readings ([`crate::agreement`]) is a check too: a wider
//! `replay_rel_tol`, a new band around zero or a wider one is flagged the same way.
//!
//! Renaming a case is not loosening: a base case whose name is gone but whose inputs and
//! expectations are found, unchanged, under another name is the same check with a new label. The
//! diff lists it under `renamed_selftests`.

use crate::Files;
use serde_json::{json, Value};

pub const LOOSENS: &str = "loosens-checks";

/// The same check: the same readings expected, or the same refusal (`crate::cases`).
fn same_check(a: &Value, b: &Value) -> bool {
    match (crate::cases::expected_refusal(a), crate::cases::expected_refusal(b)) {
        (Some(x), Some(y)) => x == y && a["expect"] == b["expect"],
        (None, None) => a["expect"] == b["expect"] && b["expect"].is_object(),
        _ => false,
    }
}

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
    // A base case whose name is gone: the same check under a new name (identical inputs and
    // expectations, a new case not already matched by name or by another rename), or removed.
    let mut renamed: Vec<(String, String)> = vec![];
    let mut removed_cases = vec![];
    for (name, bc) in &base_cases {
        if find(&new_cases, name).is_some() {
            continue;
        }
        let twin = new_cases.iter().find(|(n, nc)| {
            find(&base_cases, n).is_none() && !renamed.iter().any(|(_, to)| to == n) && nc["inputs"] == bc["inputs"] && same_check(nc, bc)
        });
        match twin {
            Some((n, _)) => renamed.push((name.clone(), n.clone())),
            None => removed_cases.push(name.clone()),
        }
    }
    let added_cases = new_cases.iter().filter(|(n, _)| find(&base_cases, n).is_none() && !renamed.iter().any(|(_, to)| to == n)).count();
    let mut loosened = vec![];
    for (name, bc) in &base_cases {
        let Some(nc) = find(&new_cases, name) else {
            continue;
        };
        if nc["inputs"] != bc["inputs"] {
            loosened.push(format!("case {name:?} changed its inputs"));
        }
        // A refusal case (crate::cases): its expected reason may not change or go.
        if let Some(br) = crate::cases::expected_refusal(bc) {
            match crate::cases::expected_refusal(&nc) {
                Some(nr) if nr == br => {}
                Some(_) => loosened.push(format!("case {name:?} changed its expected refusal")),
                None => loosened.push(format!("case {name:?} no longer expects a refusal")),
            }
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
    // How closely two labs must agree.
    let (was, now) = (crate::agreement::Rule::of(base_manifest), crate::agreement::Rule::of(new_manifest));
    if now.rel_tol > was.rel_tol {
        loosened.push(format!("labs may differ more: replay_rel_tol widened from {:e} to {:e}", was.rel_tol, now.rel_tol));
    }
    for (path, tol) in &now.wider {
        match was.wider.iter().find(|(p, _)| p == path) {
            None => loosened.push(format!("labs may differ more on {}: its own tolerance, {tol:e}", path.join("."))),
            Some((_, old)) if tol > old => loosened.push(format!("{}: its tolerance widened from {old:e} to {tol:e}", path.join("."))),
            _ => {}
        }
    }
    for (path, tol) in &now.within {
        match was.within.iter().find(|(p, _)| p == path) {
            None => loosened.push(format!("labs may differ on {} by {tol:e}: declared an absolute tolerance", path.join("."))),
            Some((_, old)) if tol > old => loosened.push(format!("{}: its absolute tolerance widened from {old:e} to {tol:e}", path.join("."))),
            _ => {}
        }
    }
    for (path, band) in &now.near_zero {
        match was.near_zero.iter().find(|(p, _)| p == path) {
            None => loosened.push(format!("labs no longer compare the digits of {}: declared near zero (within {band:e})", path.join("."))),
            Some((_, old)) if band > old => loosened.push(format!("{}: its band around zero widened from {old:e} to {band:e}", path.join("."))),
            _ => {}
        }
    }
    let flags = if loosened.is_empty() { vec![] } else { vec![LOOSENS.to_string()] };
    (json!({"added_files": added, "removed_files": removed, "changed_files": changed, "added_selftests": added_cases,
            "removed_selftests": removed_cases, "loosened_reasons": loosened,
            "renamed_selftests": renamed.iter().map(|(from, to)| json!({"from": from, "to": to})).collect::<Vec<_>>()}), flags)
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
    fn a_refusal_case_changed_or_dropped_is_loosening_and_a_renamed_one_is_not() {
        let refusal = |name: &str, text: &str| json!({"name": name, "inputs": {"a": -1}, "expect_refusal": text});
        let base = m(json!([case("c1", 1.0, 1e-6), refusal("neg", "a must be positive")]));
        let f = Files::new();
        let (d, flags) = packages(&f, &base, &f, &m(json!([case("c1", 1.0, 1e-6), refusal("neg", "a must be positive")])));
        assert!(flags.is_empty(), "{d}");
        for (new, why) in [
            (refusal("neg", "positive"), "changed its expected refusal"),
            (json!({"name": "neg", "inputs": {"a": -1}, "expect": {"x": {"value": 0.0}}}), "no longer expects a refusal"),
            (refusal("neg2", "a must be negative"), "removed known-answer cases: neg"),
        ] {
            let (d, flags) = packages(&f, &base, &f, &m(json!([case("c1", 1.0, 1e-6), new])));
            assert_eq!(flags, vec![LOOSENS.to_string()], "{why}: {d}");
            assert!(d["loosened_reasons"].to_string().contains(why), "{why}: {d}");
        }
        let (d, flags) = packages(&f, &base, &f, &m(json!([case("c1", 1.0, 1e-6), refusal("a negative $a$ is refused", "a must be positive")])));
        assert!(flags.is_empty() && d["renamed_selftests"][0]["to"] == "a negative $a$ is refused", "{d}");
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
    fn a_renamed_case_is_the_same_check() {
        let base = m(json!([case("old name", 1.0, 1e-6), case("kept", 2.0, 1e-6)]));
        // The same inputs and expectations under a new name: listed as a rename, not flagged.
        let (d, flags) = packages(&Files::new(), &base, &Files::new(), &m(json!([case("new $name$", 1.0, 1e-6), case("kept", 2.0, 1e-6)])));
        assert!(flags.is_empty(), "{d}");
        assert_eq!(d["renamed_selftests"], json!([{"from": "old name", "to": "new $name$"}]));
        assert_eq!(d["added_selftests"], 0);
        assert_eq!(d["removed_selftests"], json!([]));
        // A new name with a wider tolerance, a changed value or changed inputs is a removal: flagged.
        for new in [case("new", 1.0, 1e-3), case("new", 1.5, 1e-6), json!({"name": "new", "inputs": {"a": 2}, "expect": {"x": {"value": 1.0, "rel_tol": 1e-6}}})] {
            let (d, flags) = packages(&Files::new(), &base, &Files::new(), &m(json!([new, case("kept", 2.0, 1e-6)])));
            assert_eq!(flags, vec![LOOSENS], "{d}");
            assert_eq!(d["removed_selftests"], json!(["old name"]));
        }
        // One new case cannot stand in for two removed ones.
        let two = m(json!([case("a", 1.0, 1e-6), case("b", 1.0, 1e-6)]));
        let (d, flags) = packages(&Files::new(), &two, &Files::new(), &m(json!([case("c", 1.0, 1e-6)])));
        assert_eq!(flags, vec![LOOSENS], "{d}");
        assert_eq!(d["removed_selftests"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn loosening_how_labs_agree_is_flagged_too() {
        let cases = json!([case("c1", 1.0, 1e-6)]);
        let base = json!({"selftest": cases, "replay_rel_tol": 1e-9, "agreement": {"near_zero": {"residual": 1e-9}}});
        let same = packages(&Files::new(), &base, &Files::new(), &base);
        assert!(same.1.is_empty());
        for (new, why) in [
            (json!({"selftest": cases, "replay_rel_tol": 1e-6, "agreement": {"near_zero": {"residual": 1e-9}}}), "replay_rel_tol widened"),
            (json!({"selftest": cases, "replay_rel_tol": 1e-9, "agreement": {"near_zero": {"residual": 1e-9, "offset": 1e-6}}}), "declared near zero"),
            (json!({"selftest": cases, "replay_rel_tol": 1e-9, "agreement": {"near_zero": {"residual": 1e-3}}}), "band around zero widened"),
            (json!({"selftest": cases, "replay_rel_tol": 1e-9, "agreement": {"near_zero": {"residual": 1e-9}, "rel_tol": {"depth_mm": 1e-6}}}), "its own tolerance"),
        ] {
            let (d, flags) = packages(&Files::new(), &base, &Files::new(), &new);
            assert_eq!(flags, vec![LOOSENS], "{why}");
            assert!(d["loosened_reasons"].to_string().contains(why), "{why}: {d}");
        }
        // Tightening is fine.
        let tighter = json!({"selftest": cases, "replay_rel_tol": 1e-9, "agreement": {"near_zero": {"residual": 1e-12}}});
        assert!(packages(&Files::new(), &base, &Files::new(), &tighter).1.is_empty());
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
