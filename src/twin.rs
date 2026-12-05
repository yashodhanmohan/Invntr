//! Two machines, one instrument: do they agree?
//!
//! The registry counts a version as checked when three households' readings agree, and those
//! households rarely share a machine. An author can find out before submitting:
//!
//! - `invntr challenge <name>|--all [--seed=S] [--count=N]` runs the instrument on inputs drawn
//!   from its schema with a seed, the same way the registry draws the inputs volunteers are
//!   tested with. Same seed, same inputs, on every machine.
//! - `invntr agree <other lab's journal.jsonl> [name ...]` pairs this lab's finished runs with
//!   another lab's runs of the same instrument on the same inputs, and compares the readings by
//!   each instrument's own agreement rule (`invntr_registry_core::agreement`): numbers within its
//!   tolerance, readings declared near zero within their band, everything else the same.
//!
//! A reading two honest machines disagree on is a defect to fix before anyone else finds it: by
//! tightening the computation, by declaring a residual near zero, or by not reporting a reading
//! that depends on rounding.

use crate::instrument;
use crate::lab::Lab;
use crate::run::{self, Plan};
use anyhow::{Context, Result};
use invntr_registry_core::agreement::Rule;
use invntr_registry_core::challenge;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::Path;

/// Run `count` seeded challenge inputs on each named instrument (admitted ones only).
pub fn challenges(lab: &Lab, names: &[String], seed: u64, count: usize) -> Result<Value> {
    let (good, _) = instrument::scan(&lab.instruments);
    let admissions = lab.admissions()?;
    let mut out = vec![];
    for inst in good.iter().filter(|i| names.is_empty() || names.contains(&i.name)) {
        let usable = inst.hash().ok().is_some_and(|h| admissions.get(&inst.name).and_then(|a| a["hash"].as_str()) == Some(h.as_str()));
        if !usable {
            out.push(json!({"instrument": inst.name, "skipped": "not admitted in this lab"}));
            continue;
        }
        let mut runs = vec![];
        for inputs in challenge::inputs(&inst.manifest, seed, count) {
            let rec = run::execute(lab, inst, &inputs, Plan::default())?;
            runs.push(json!({"run": rec["id"], "status": rec["status"]}));
        }
        out.push(json!({"instrument": inst.name, "runs": runs}));
    }
    Ok(json!({"seed": seed, "count": count, "instruments": out}))
}

/// Compare this lab's journal with another lab's.
pub fn agree(lab: &Lab, other: &Path, names: &[String]) -> Result<Value> {
    let theirs: Vec<Value> = std::fs::read_to_string(other).with_context(|| format!("cannot read {}", other.display()))?.lines().filter_map(|l| serde_json::from_str(l).ok()).collect();
    let ours = lab.journal()?;
    // A run is the same question in both labs when instrument, version and inputs as resolved are the same.
    let key = |r: &Value| -> Option<(String, String)> {
        let kind = r["kind"].as_str()?;
        if !matches!(kind, "run" | "selftest" | "replay") || !r["sweep"].is_null() && r["sweep"].as_str().is_none() {
            return None;
        }
        Some((r["instrument"].as_str()?.to_string(), format!("{}|{}", r["version"].as_str().unwrap_or(""), r["inputs"])))
    };
    let mut theirs_by: BTreeMap<(String, String), &Value> = BTreeMap::new();
    for r in &theirs {
        if let Some(k) = key(r) {
            theirs_by.insert(k, r);
        }
    }
    let mut per: BTreeMap<String, (usize, usize, Vec<Value>)> = BTreeMap::new();
    let mut seen: Vec<(String, String)> = vec![];
    for r in ours.iter().rev() {
        let Some(k) = key(r) else { continue };
        if seen.contains(&k) || (!names.is_empty() && !names.contains(&k.0)) {
            continue;
        }
        let Some(t) = theirs_by.get(&k) else { continue };
        seen.push(k.clone());
        let rule = instrument::find(&lab.instruments, &k.0).map(|i| Rule::of(&i.manifest)).unwrap_or_else(|_| Rule::plain(0.0));
        let e = per.entry(k.0.clone()).or_insert((0, 0, vec![]));
        e.0 += 1;
        let mut diffs: Vec<Value> = if r["status"] != t["status"] {
            vec![json!({"reading": "(status)", "a": r["status"], "b": t["status"]})]
        } else {
            rule.differences(&r["values"], &t["values"], 6)
        };
        if !diffs.is_empty() {
            e.1 += 1;
            if e.2.len() < 8 {
                for d in diffs.iter_mut() {
                    d["here"] = d["a"].take();
                    d["there"] = d["b"].take();
                    d.as_object_mut().map(|o| { o.remove("a"); o.remove("b"); });
                }
                e.2.push(json!({"run_here": r["id"], "run_there": t["id"], "kind": r["kind"], "differences": diffs}));
            }
        }
    }
    let disagree: Vec<&String> = per.iter().filter(|(_, v)| v.1 > 0).map(|(k, _)| k).collect();
    let instruments: Vec<Value> = per.iter().map(|(name, (n, bad, ex))| json!({"instrument": name, "runs_compared": n, "runs_that_differ": bad, "examples": ex})).filter(|v| v["runs_that_differ"] != 0).collect();
    Ok(json!({
        "compared": {"instruments": per.len(), "runs": per.values().map(|v| v.0).sum::<usize>()},
        "agree": per.len() - disagree.len(), "disagree": disagree,
        "verdict": if per.is_empty() { "no run of this lab has a twin in the other journal: run the same known answers and challenges on both".to_string() }
                   else if disagree.is_empty() { "the two labs agree on every run they both made".to_string() }
                   else { format!("{} instrument{} would be disputed between these two labs", disagree.len(), if disagree.len() == 1 { "" } else { "s" }) },
        "instruments": instruments,
    }))
}
