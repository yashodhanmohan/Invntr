//! What a pull request changes, and whether it loosens the known answers.
//!
//! Known answers can be added, never quietly loosened. A PR that makes a known answer weaker, or
//! makes a case ask a different question, is flagged `loosens-checks`, and only an admin can merge
//! it (correcting a wrong known answer is legitimate, and goes through that path with its source).
//! The rule, one row per kind of change, is `docs/loosens-checks.md`; each row has a test below.
//!
//! The rule follows how a case is graded, not which keys it happens to share with the old one:
//!
//! - A reading is graded by the kernel's `run::check`: `equals` first; else, when `value` is a
//!   number, within the wider of `abs_tol` and `rel_tol × |value|`; else `min`/`max`. A key added
//!   that moves the reading to another of those branches, or a tolerance added that widens the
//!   allowed gap, is loosening ([`Check`] mirrors the grader).
//! - A case asks its inputs *after* the schema's defaults are filled in (the kernel's
//!   `Instrument::validate`), so a changed default the case relies on changes its question.
//! - A refusal case ([`crate::cases`]) may not change its expected reason or go.
//! - The rule by which labs agree on its readings ([`crate::agreement`]) is a check too: a wider
//!   `replay_rel_tol`, a new band around zero or a wider one is flagged the same way.
//! - Code that leaves the fingerprint escapes admission: a `command` entry outside the package and
//!   not in `hash_files`, or a `hash_files` entry dropped that the package's own files do not cover.
//!
//! Changes to what runs or what the kernel accepts that do not change what a case checks (another
//! `command`, `timeout_s`, an input's limits, a unit) are listed under `other_changes`, unflagged.
//!
//! Renaming a case is not loosening: a base case whose name is gone but whose inputs and
//! expectations are found, unchanged, under another name is the same check with a new label. The
//! diff lists it under `renamed_selftests`.
//!
//! The rule reads only the two manifests, so the registry's re-judge endpoint, which passes no
//! files, gets the same answer as a submit.

use crate::Files;
use serde_json::{json, Map, Value};

pub const LOOSENS: &str = "loosens-checks";

/// The same check: the same readings expected, or the same refusal (`crate::cases`).
fn same_check(a: &Value, b: &Value) -> bool {
    match (crate::cases::expected_refusal(a), crate::cases::expected_refusal(b)) {
        (Some(x), Some(y)) => x == y && a["expect"] == b["expect"],
        (None, None) => a["expect"] == b["expect"] && b["expect"].is_object(),
        _ => false,
    }
}

/// The branch of the kernel's grader (`run::check` in `src/run.rs`) that decides one expected
/// reading. Keep in step with it.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Check {
    /// `equals` is present: the reading must be exactly that JSON value; nothing else counts.
    Equals,
    /// `value` is a number: the reading must lie within `gap` of it.
    Value { value: f64, gap: f64 },
    /// Otherwise `min` and `max` bound the reading (neither given: any number passes).
    Bounds,
}

impl Check {
    fn of(e: &Value) -> Check {
        if e.get("equals").is_some() {
            return Check::Equals;
        }
        match e["value"].as_f64() {
            Some(value) => Check::Value { value, gap: e["abs_tol"].as_f64().unwrap_or(0.0).max(e["rel_tol"].as_f64().unwrap_or(0.0) * value.abs()) },
            None => Check::Bounds,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Check::Equals => "equals",
            Check::Value { .. } => "value",
            Check::Bounds => "min/max",
        }
    }
}

/// A case's inputs as its program gets them (the kernel's `Instrument::validate`): each top-level
/// input the case leaves out filled from the schema's `default`, and an integer input written as a
/// whole float read as the integer.
fn filled(inputs: &Value, manifest: &Value) -> Map<String, Value> {
    let mut out = inputs.as_object().cloned().unwrap_or_default();
    for (k, schema) in manifest["inputs"]["properties"].as_object().into_iter().flatten() {
        if !out.contains_key(k) {
            if let Some(d) = schema.get("default") {
                out.insert(k.clone(), d.clone());
            }
        }
        if schema["type"] == "integer" {
            if let Some(v) = out.get_mut(k) {
                if let Some(f) = v.as_f64().filter(|f| !v.is_i64() && f.fract() == 0.0) {
                    *v = json!(f as i64);
                }
            }
        }
    }
    out
}

/// A path in `command` or `hash_files` that names a file inside the package: under `{dir}/`, with
/// no `..` step out of it.
fn inside(path: &str) -> bool {
    path.strip_prefix("{dir}/").is_some_and(|rel| !rel.split('/').any(|s| s == ".."))
}

/// A file of the package's own source, in the fingerprint whatever `hash_files` says: inside the
/// package and not under `bin/` or `target/`, which a source package's fingerprint leaves out (a
/// built program there counts only when `hash_files` names it).
fn own_source(path: &str) -> bool {
    inside(path) && !path.starts_with("{dir}/bin/") && !path.starts_with("{dir}/target/")
}

fn strings(v: &Value) -> Vec<&str> {
    v.as_array().into_iter().flatten().filter_map(Value::as_str).collect()
}

/// The `command` entries that run code outside the fingerprint: not the package's own source and
/// not in `hash_files`. The interpreter a script runs under (`python3`, `uv`) is not counted; a
/// program path anywhere else is, a script named without `{dir}/` (`run.py`) is, and so is
/// `python3 -m <module>` (code from the machine's own Python). The command's own program under
/// `{dir}/bin/` is covered when `hash_files` names no built program: the kernel then hashes it
/// (`Instrument::built_programs`).
fn outside_code(m: &Value) -> Vec<String> {
    let hashed = strings(&m["hash_files"]);
    let cmd = strings(&m["command"]);
    let built_listed = hashed.iter().any(|h| h.starts_with("{dir}/bin/"));
    let mut out = vec![];
    for (i, c) in cmd.iter().enumerate() {
        let code = if i == 0 {
            !crate::manifest::SCRIPT_RUNNERS.contains(c)
        } else {
            c.contains('/') || c.starts_with('{') || c.ends_with(".py") || c.ends_with(".sh") || cmd[i - 1] == "-m"
        };
        let covered = own_source(c) || hashed.contains(c) || (i == 0 && c.starts_with("{dir}/bin/") && !built_listed);
        if code && !covered {
            out.push(c.to_string());
        }
    }
    out
}

fn shown(v: Option<&Value>) -> String {
    v.map_or("none".into(), |v| v.to_string())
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
    // Each base case with its successor: by name, then by rename.
    let mut pairs: Vec<(String, Value, Value)> = vec![];
    for (name, bc) in &base_cases {
        if let Some(nc) = find(&new_cases, name) {
            pairs.push((format!("{name:?}"), bc.clone(), nc));
        } else if let Some((_, to)) = renamed.iter().find(|(from, _)| from == name) {
            pairs.push((format!("{to:?} (renamed from {name:?})"), bc.clone(), find(&new_cases, to).unwrap_or_default()));
        }
    }
    let mut loosened = vec![];
    let mut other = vec![];
    let mut new_inputs: std::collections::BTreeMap<(String, String), usize> = Default::default();
    for (name, bc, nc) in &pairs {
        if nc["inputs"] != bc["inputs"] {
            loosened.push(format!("case {name} changed its inputs"));
        } else {
            // The same inputs as written; the program may still get others, from the defaults.
            let (was, now) = (filled(&bc["inputs"], base_manifest), filled(&nc["inputs"], new_manifest));
            for k in was.keys().chain(now.keys().filter(|k| !was.contains_key(*k))) {
                match (was.get(k), now.get(k)) {
                    (Some(a), Some(b)) if a != b => loosened.push(format!("case {name}: input {k} now defaults to {b} (was {a}); the case leaves it out, so it asks a different question")),
                    // A new input with a default: every old case now gets it. Not a loosening by
                    // itself (each case must still give the same known answer, within the same
                    // gap), so it is listed, once per input, not once per case.
                    (None, Some(b)) => *new_inputs.entry((k.clone(), b.to_string())).or_default() += 1,
                    (Some(a), None) => loosened.push(format!("case {name} no longer runs with input {k} = {a}, which it got by default")),
                    _ => {}
                }
            }
        }
        // A refusal case (crate::cases): its expected reason may not change or go.
        if let Some(br) = crate::cases::expected_refusal(bc) {
            match crate::cases::expected_refusal(nc) {
                Some(nr) if nr == br => {}
                Some(_) => loosened.push(format!("case {name} changed its expected refusal")),
                None => loosened.push(format!("case {name} no longer expects a refusal")),
            }
        }
        for (reading, be) in bc["expect"].as_object().into_iter().flatten() {
            let ne = &nc["expect"][reading];
            if !ne.is_object() {
                loosened.push(format!("case {name} no longer checks {reading}"));
                continue;
            }
            let mut tol_reason = false;
            for tol in ["rel_tol", "abs_tol"] {
                if let (Some(b), Some(n)) = (be[tol].as_f64(), ne[tol].as_f64().or(Some(f64::INFINITY))) {
                    if n > b {
                        loosened.push(format!("case {name}: {reading} widened {tol}"));
                        tol_reason = true;
                    }
                }
            }
            for key in ["value", "equals", "min", "max"] {
                if be.get(key).is_some() && ne.get(key) != be.get(key) {
                    loosened.push(format!("case {name}: {reading} changed its expected {key}"));
                }
            }
            // What the grader does with it: another branch, or the same branch with a wider gap.
            match (Check::of(be), Check::of(ne)) {
                (b, n) if std::mem::discriminant(&b) != std::mem::discriminant(&n) => {
                    loosened.push(format!("case {name}: {reading}: now checked by {} instead of {}; the grader reads {} first, so the old check no longer runs", n.name(), b.name(), n.name()))
                }
                (Check::Value { value: bv, gap: bg }, Check::Value { value: nv, gap: ng }) if bv == nv && ng > bg && !tol_reason => {
                    loosened.push(format!("case {name}: {reading}: its allowed gap grew from {bg:e} to {ng:e} (a tolerance was added; the grader takes the wider of abs_tol and rel_tol × |value|)"))
                }
                _ => {}
            }
        }
    }
    for ((k, b), n) in &new_inputs {
        other.push(format!("{n} case{} now also run{} with input {k} = {b}, a new input's default", if *n == 1 { "" } else { "s" }, if *n == 1 { "s" } else { "" }));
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
    // The code that runs: what leaves the fingerprint escapes admission.
    let was_outside = outside_code(base_manifest);
    for c in outside_code(new_manifest).into_iter().filter(|c| !was_outside.contains(c)) {
        loosened.push(format!("command runs {c}, which is outside the fingerprint (not under {{dir}} and not in hash_files): that code can change without revoking admission"));
    }
    let (was_hashed, now_hashed) = (strings(&base_manifest["hash_files"]), strings(&new_manifest["hash_files"]));
    for e in was_hashed.iter().filter(|e| !now_hashed.contains(e)) {
        if own_source(e) {
            other.push(format!("hash_files no longer lists {e}, a file of the package (in the fingerprint anyway)"));
        } else {
            loosened.push(format!("hash_files no longer lists {e}: it is no longer part of the fingerprint, so a change to it no longer revokes admission"));
        }
    }
    for e in now_hashed.iter().filter(|e| !was_hashed.contains(e)) {
        other.push(format!("hash_files now also lists {e}"));
    }
    if base_manifest["command"] != new_manifest["command"] {
        other.push(format!("command changed from {} to {}", base_manifest["command"], new_manifest["command"]));
    }
    // What the kernel accepts and how long it waits: changes, not loosening.
    let timeout = |m: &Value| m["timeout_s"].as_f64().unwrap_or(120.0);
    let (ta, tb) = (timeout(base_manifest), timeout(new_manifest));
    if ta != tb {
        other.push(format!("timeout_s {} from {ta} to {tb}", if tb > ta { "raised" } else { "lowered" }));
    }
    let (bp, np) = (&base_manifest["inputs"]["properties"], &new_manifest["inputs"]["properties"]);
    let required = |m: &Value, k: &str| m["inputs"]["required"].as_array().is_some_and(|r| r.iter().any(|x| x == k));
    let keys = |p: &Value| p.as_object().map(|o| o.keys().cloned().collect::<Vec<_>>()).unwrap_or_default();
    let (bk, nk) = (keys(bp), keys(np));
    for k in bk.iter().filter(|k| !nk.contains(k)) {
        other.push(format!("input {k} removed"));
    }
    for k in nk.iter().filter(|k| !bk.contains(k)) {
        other.push(format!("input {k} added"));
    }
    for k in bk.iter().filter(|k| nk.contains(k)) {
        for key in ["type", "minimum", "maximum", "exclusiveMinimum", "exclusiveMaximum", "enum", "unit", "default"] {
            let (a, b) = (bp[k].get(key), np[k].get(key));
            if a != b {
                other.push(format!("input {k}: {key} from {} to {}", shown(a), shown(b)));
            }
        }
        match (required(base_manifest, k), required(new_manifest, k)) {
            (false, true) => other.push(format!("input {k}: now required")),
            (true, false) => other.push(format!("input {k}: no longer required")),
            _ => {}
        }
    }
    for (k, o) in new_manifest["outputs"].as_object().into_iter().flatten() {
        let a = base_manifest["outputs"][k].get("unit");
        if base_manifest["outputs"][k].is_object() && a != o.get("unit") {
            other.push(format!("output {k}: unit from {} to {}", shown(a), shown(o.get("unit"))));
        }
    }
    let flags = if loosened.is_empty() { vec![] } else { vec![LOOSENS.to_string()] };
    (json!({"added_files": added, "removed_files": removed, "changed_files": changed, "added_selftests": added_cases,
            "removed_selftests": removed_cases, "loosened_reasons": loosened, "other_changes": other,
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

    // ---- One test per row of docs/loosens-checks.md. ----

    fn judge(base: &Value, new: &Value) -> (Value, Vec<String>) {
        packages(&Files::new(), base, &Files::new(), new)
    }
    fn flagged(base: &Value, new: &Value, why: &str) {
        let (d, flags) = judge(base, new);
        assert_eq!(flags, vec![LOOSENS.to_string()], "{why}: {d}");
        assert!(d["loosened_reasons"].to_string().contains(why), "{why}: {d}");
    }
    fn clean(base: &Value, new: &Value) -> Value {
        let (d, flags) = judge(base, new);
        assert!(flags.is_empty(), "{d}");
        d
    }
    fn listed(base: &Value, new: &Value, what: &str) {
        let d = clean(base, new);
        assert!(d["other_changes"].to_string().contains(what), "{what}: {d}");
    }
    /// A manifest with one case reading `y` for `x = 3`.
    fn reading(e: Value) -> Value {
        m(json!([{"name": "c", "inputs": {"x": 3}, "expect": {"y": e}}]))
    }
    /// A manifest with an input schema and one case.
    fn with_schema(props: Value, inputs: Value) -> Value {
        json!({"inputs": {"type": "object", "properties": props}, "selftest": [{"name": "c", "inputs": inputs, "expect": {"y": {"value": 6.0, "rel_tol": 1e-9}}}]})
    }

    #[test]
    fn a_widened_tolerance_is_flagged() {
        flagged(&reading(json!({"value": 6, "rel_tol": 1e-9})), &reading(json!({"value": 6, "rel_tol": 1e-3})), "widened rel_tol");
        flagged(&reading(json!({"value": 6, "abs_tol": 1e-9})), &reading(json!({"value": 6, "abs_tol": 1.0})), "widened abs_tol");
    }

    #[test]
    fn an_added_tolerance_that_widens_the_gap_is_flagged() {
        // Measured (docs/designs/planned-upgrades.md, case F): a program giving 9 is admitted.
        flagged(&reading(json!({"value": 6, "rel_tol": 1e-9})), &reading(json!({"value": 6, "rel_tol": 1e-9, "abs_tol": 1e9})), "y: its allowed gap grew");
        // rel_tol × |0| is 0: any abs_tol widens a check on zero.
        flagged(&reading(json!({"value": 0, "rel_tol": 1e-9})), &reading(json!({"value": 0, "rel_tol": 1e-9, "abs_tol": 1e-6})), "y: its allowed gap grew");
        flagged(&reading(json!({"value": 6, "abs_tol": 1e-9})), &reading(json!({"value": 6, "abs_tol": 1e-9, "rel_tol": 1e-3})), "y: its allowed gap grew");
    }

    #[test]
    fn an_added_tolerance_that_does_not_widen_the_gap_is_not_flagged() {
        clean(&reading(json!({"value": 6, "rel_tol": 1e-9})), &reading(json!({"value": 6, "rel_tol": 1e-9, "abs_tol": 1e-12})));
        clean(&reading(json!({"value": 0, "abs_tol": 1e-9})), &reading(json!({"value": 0, "abs_tol": 1e-9, "rel_tol": 1e-3})));
    }

    #[test]
    fn a_tolerance_changed_in_kind_or_dropped_is_flagged() {
        // The same gap (6 × 1e-9 = 6e-9), held as abs_tol: flagged, as before.
        flagged(&reading(json!({"value": 6, "rel_tol": 1e-9})), &reading(json!({"value": 6, "abs_tol": 6e-9})), "widened rel_tol");
        flagged(&reading(json!({"value": 6, "rel_tol": 1e-9})), &reading(json!({"value": 6})), "widened rel_tol");
    }

    #[test]
    fn a_smaller_tolerance_is_not_flagged() {
        clean(&reading(json!({"value": 6, "rel_tol": 1e-6, "abs_tol": 1e-6})), &reading(json!({"value": 6, "rel_tol": 1e-9, "abs_tol": 1e-12})));
    }

    #[test]
    fn a_changed_or_removed_expected_number_is_flagged() {
        flagged(&reading(json!({"value": 6, "rel_tol": 1e-9})), &reading(json!({"value": 6.5, "rel_tol": 1e-9})), "changed its expected value");
        flagged(&reading(json!({"equals": 6})), &reading(json!({"equals": 9})), "changed its expected equals");
        flagged(&reading(json!({"min": 0, "max": 10})), &reading(json!({"min": 1, "max": 10})), "changed its expected min");
        flagged(&reading(json!({"min": 0, "max": 10})), &reading(json!({"min": 0})), "changed its expected max");
    }

    #[test]
    fn equals_added_beside_value_or_bounds_is_flagged() {
        // Measured (case F): `equals` is read first, so the value check no longer runs.
        flagged(&reading(json!({"value": 6, "rel_tol": 1e-9})), &reading(json!({"value": 6, "rel_tol": 1e-9, "equals": 9})), "y: now checked by equals");
        flagged(&reading(json!({"min": 0, "max": 10})), &reading(json!({"min": 0, "max": 10, "equals": 99})), "y: now checked by equals");
    }

    #[test]
    fn value_added_beside_bounds_is_flagged() {
        flagged(&reading(json!({"min": 0, "max": 10})), &reading(json!({"min": 0, "max": 10, "value": 50, "abs_tol": 1})), "y: now checked by value");
    }

    #[test]
    fn a_bound_added_to_a_bounded_reading_is_not_flagged() {
        clean(&reading(json!({"min": 0})), &reading(json!({"min": 0, "max": 10})));
    }

    #[test]
    fn a_bound_added_beside_value_or_equals_is_not_flagged() {
        clean(&reading(json!({"value": 6, "rel_tol": 1e-9})), &reading(json!({"value": 6, "rel_tol": 1e-9, "min": 0})));
        clean(&reading(json!({"equals": 6})), &reading(json!({"equals": 6, "max": 1e9})));
    }

    #[test]
    fn a_dropped_reading_is_flagged() {
        let two = m(json!([{"name": "c", "inputs": {"x": 3}, "expect": {"y": {"value": 6}, "z": {"value": 1}}}]));
        flagged(&two, &reading(json!({"value": 6})), "no longer checks z");
    }

    #[test]
    fn an_added_reading_is_not_flagged() {
        let two = m(json!([{"name": "c", "inputs": {"x": 3}, "expect": {"y": {"value": 6}, "z": {"value": 1}}}]));
        clean(&reading(json!({"value": 6})), &two);
    }

    #[test]
    fn a_removed_case_is_flagged() {
        let two = m(json!([case("c1", 1.0, 1e-6), case("c2", 2.0, 1e-6)]));
        flagged(&two, &m(json!([case("c1", 1.0, 1e-6)])), "removed known-answer cases: c2");
    }

    #[test]
    fn inputs_changed_as_written_are_flagged_even_when_they_write_out_a_default() {
        let props = json!({"x": {"type": "number"}, "k": {"type": "number", "default": 2}});
        flagged(&with_schema(props.clone(), json!({"x": 3})), &with_schema(props.clone(), json!({"x": 4})), "changed its inputs");
        flagged(&with_schema(props.clone(), json!({"x": 3})), &with_schema(props, json!({"x": 3, "k": 2})), "changed its inputs");
    }

    #[test]
    fn a_changed_default_the_case_relies_on_is_flagged() {
        let base = with_schema(json!({"x": {"type": "number"}, "k": {"type": "number", "default": 2}}), json!({"x": 3}));
        let new = with_schema(json!({"x": {"type": "number"}, "k": {"type": "number", "default": 5}}), json!({"x": 3}));
        flagged(&base, &new, "input k now defaults to 5 (was 2)");
    }

    /// A new input with a default is listed, not flagged: the old cases must still give the same
    /// known answers. Flagging it would flag every version that adds an option.
    #[test]
    fn a_new_input_whose_default_a_case_now_gets_is_listed_once_not_flagged() {
        let base = with_schema(json!({"x": {"type": "number"}}), json!({"x": 3}));
        let new = with_schema(json!({"x": {"type": "number"}, "mode": {"type": "string", "default": "fast"}}), json!({"x": 3}));
        listed(&base, &new, "1 case now also runs with input mode = \\\"fast\\\", a new input's default");
    }

    #[test]
    fn an_input_a_case_got_by_default_removed_from_the_schema_is_flagged() {
        let base = with_schema(json!({"x": {"type": "number"}, "k": {"type": "number", "default": 2}}), json!({"x": 3}));
        let new = with_schema(json!({"x": {"type": "number"}}), json!({"x": 3}));
        flagged(&base, &new, "no longer runs with input k = 2");
    }

    #[test]
    fn a_default_written_the_same_way_is_not_a_change() {
        // An integer input: 2 and 2.0 reach the program as the same number (Instrument::validate).
        let base = with_schema(json!({"n": {"type": "integer", "default": 2}}), json!({}));
        let new = with_schema(json!({"n": {"type": "integer", "default": 2.0}}), json!({}));
        let (d, flags) = judge(&base, &new);
        assert!(flags.is_empty(), "{d}");
    }

    #[test]
    fn a_renamed_case_whose_filled_in_inputs_changed_is_flagged() {
        let base = with_schema(json!({"x": {"type": "number"}, "k": {"type": "number", "default": 2}}), json!({"x": 3}));
        let mut new = with_schema(json!({"x": {"type": "number"}, "k": {"type": "number", "default": 5}}), json!({"x": 3}));
        new["selftest"][0]["name"] = json!("c, renamed");
        let (d, flags) = judge(&base, &new);
        assert_eq!(flags, vec![LOOSENS.to_string()], "{d}");
    }

    #[test]
    fn a_refusal_case_changed_or_turned_into_a_reading_case_is_flagged() {
        let refusal = |text: &str| json!({"name": "neg", "inputs": {"x": -1}, "expect_refusal": text});
        let base = m(json!([case("c1", 1.0, 1e-6), refusal("x must be positive")]));
        flagged(&base, &m(json!([case("c1", 1.0, 1e-6), refusal("x must be positive, got -1")])), "changed its expected refusal");
        flagged(&base, &m(json!([case("c1", 1.0, 1e-6), {"name": "neg", "inputs": {"x": -1}, "expect": {"y": {"min": 0}}}])), "no longer expects a refusal");
        flagged(&m(json!([case("c1", 1.0, 1e-6)])), &m(json!([{"name": "c1", "inputs": {"a": 1}, "expect_refusal": "a must be positive"}])), "no longer checks x");
    }

    fn native(command: Value, hash_files: Value) -> Value {
        json!({"command": command, "hash_files": hash_files, "selftest": [case("c1", 1.0, 1e-6)]})
    }

    #[test]
    fn a_dropped_hash_files_program_is_flagged() {
        let base = native(json!(["{dir}/bin/bench-x"]), json!(["{dir}/bin/bench-x", "{dir}/bin/ngspice", "{dir}/../_lib/scene.py"]));
        flagged(&base, &native(json!(["{dir}/bin/bench-x"]), json!(["{dir}/bin/bench-x", "{dir}/../_lib/scene.py"])), "hash_files no longer lists {dir}/bin/ngspice");
        flagged(&base, &native(json!(["{dir}/bin/bench-x"]), json!(["{dir}/bin/bench-x", "{dir}/bin/ngspice"])), "hash_files no longer lists {dir}/../_lib/scene.py");
    }

    #[test]
    fn a_dropped_hash_files_source_file_is_listed_not_flagged() {
        let base = native(json!(["python3", "{dir}/run.py"]), json!(["{dir}/run.py"]));
        listed(&base, &native(json!(["python3", "{dir}/run.py"]), json!([])), "hash_files");
    }

    #[test]
    fn a_command_that_runs_code_outside_the_fingerprint_is_flagged() {
        let base = native(json!(["python3", "{dir}/run.py"]), json!([]));
        for (cmd, what) in [
            (json!(["python3", "{dir}/../_lib/run.py"]), "{dir}/../_lib/run.py"),
            (json!(["python3", "/usr/local/lib/run.py"]), "/usr/local/lib/run.py"),
            (json!(["python3", "-m", "numpy.f2py"]), "numpy.f2py"),
            (json!(["{bench_bin}/bench-x"]), "{bench_bin}/bench-x"),
            (json!(["python3", "run.py"]), "run.py"),
            (json!(["{dir}/bin/bench-x", "{dir}/bin/helper"]), "{dir}/bin/helper"),
        ] {
            flagged(&base, &native(cmd, json!([])), &format!("command runs {what}"));
        }
        // Listed in hash_files, it is inside the fingerprint.
        let lib = native(json!(["python3", "{dir}/../_lib/run.py"]), json!(["{dir}/../_lib/run.py"]));
        clean(&base, &lib);
        // A built program the kernel hashes: listed, or the command's own when none is listed.
        clean(&base, &native(json!(["{dir}/bin/bench-x"]), json!([])));
        clean(&base, &native(json!(["{dir}/bin/bench-x", "{dir}/bin/helper"]), json!(["{dir}/bin/bench-x", "{dir}/bin/helper"])));
    }

    #[test]
    fn another_command_change_is_listed_not_flagged() {
        let base = native(json!(["{dir}/bin/bench-x"]), json!(["{dir}/bin/bench-x"]));
        listed(&base, &native(json!(["{dir}/bin/bench-x", "--fast"]), json!(["{dir}/bin/bench-x"])), "command changed");
        listed(&base, &native(json!(["{dir}/bin/bench-x"]), json!(["{dir}/bin/bench-x", "{dir}/bin/helper"])), "hash_files");
    }

    #[test]
    fn a_changed_timeout_is_listed_not_flagged() {
        let mut base = reading(json!({"value": 6}));
        base["timeout_s"] = json!(60);
        let mut new = base.clone();
        new["timeout_s"] = json!(600);
        listed(&base, &new, "timeout_s raised from 60 to 600");
    }

    #[test]
    fn changed_input_limits_are_listed_not_flagged() {
        let base = with_schema(json!({"x": {"type": "number", "minimum": 0, "maximum": 10}}), json!({"x": 3}));
        listed(&base, &with_schema(json!({"x": {"type": "number", "minimum": -10, "maximum": 10}}), json!({"x": 3})), "input x: minimum");
        listed(&base, &with_schema(json!({"x": {"type": "number", "minimum": 0}}), json!({"x": 3})), "input x: maximum");
        listed(&base, &with_schema(json!({"x": {"type": "integer", "minimum": 0, "maximum": 10}}), json!({"x": 3})), "input x: type");
        listed(&base, &with_schema(json!({"x": {"type": "number", "minimum": 0, "maximum": 10}, "w": {"type": "number"}}), json!({"x": 3})), "input w added");
    }

    #[test]
    fn a_changed_default_no_case_relies_on_is_listed_not_flagged() {
        let base = with_schema(json!({"x": {"type": "number", "default": 1}}), json!({"x": 3}));
        listed(&base, &with_schema(json!({"x": {"type": "number", "default": 2}}), json!({"x": 3})), "input x: default");
    }

    #[test]
    fn a_changed_unit_is_listed_not_flagged() {
        let mut base = with_schema(json!({"x": {"type": "number", "unit": "mm"}}), json!({"x": 3}));
        base["outputs"] = json!({"y": {"unit": "mm"}});
        let mut new = with_schema(json!({"x": {"type": "number", "unit": "m"}}), json!({"x": 3}));
        new["outputs"] = json!({"y": {"unit": "mm"}});
        listed(&base, &new, "input x: unit");
        new["outputs"] = json!({"y": {"unit": "m"}});
        listed(&base, &new.clone(), "output y: unit");
    }
}
