//! `invntr publish <study> <out.html>`: one self-contained page of a study, for people who will
//! never open the lab. Every number on it is read from the journal and opens a **receipt**: the run
//! that made it, the runs that fed it (followed through `refs`, sweep membership, a sweep's
//! `base_run` and replays), the unit check of every hop (the record's `units`), the known-answer
//! cases its instrument passed (the journalled selftest runs for the instrument hash the run was
//! made with, graded again here against the installed manifest when that hash is still installed),
//! the sandbox the record names, replays of it, and whether it is stale.
//!
//! The page has no network requests at all: data, scenes (deflated, base64), styles and scripts are
//! inline; a Content-Security-Policy `<meta>` forbids anything else. Scenes are the Bench's GLB
//! subset, drawn by a small WebGL2 viewer in the page (`publish/viewer.js`) in the window's hologram
//! or studio look. The hero scene is always embedded; other scenes are added smallest first (the
//! study's own runs before sweep members) while the page stays under `--max-mb`; the page lists
//! the ones left out. Nothing is quantised: a scene is embedded byte for byte or not at all.
//!
//! Reads the lab only, except `--replay`, which replays the cited runs first through `run::replay`
//! (journalled as usual), so the page can show fresh comparisons.

use crate::instrument;
use crate::lab::{base64, Admission, Lab, Register};
use crate::present::{self, show};
use crate::run;
use crate::stale::{self, State, Verdict};
use crate::units;
use anyhow::{bail, Context, Result};
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};

const CSS: &str = include_str!("publish/page.css");
const VIEWER_JS: &str = include_str!("publish/viewer.js");
const PAGE_JS: &str = include_str!("publish/page.js");

pub const USAGE: &str = "invntr publish <study> <out.html> [--narrative=FILE.md] [--hero=rNNNN] [--max-mb=15] [--replay[=all]] [--jobs=N]";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ReplayMode {
    Off,
    /// The ok runs of the study, sweep members excepted.
    Cited,
    /// Every ok run of the study, sweep members included.
    All,
}

pub struct Options {
    pub narrative: Option<PathBuf>,
    pub hero: Option<String>,
    pub max_mb: f64,
    pub replay: ReplayMode,
    pub jobs: usize,
}

impl Default for Options {
    fn default() -> Self {
        Options { narrative: None, hero: None, max_mb: 15.0, replay: ReplayMode::Off, jobs: 4 }
    }
}

/// `invntr publish <study> <out.html> [flags]` from the command line.
pub fn from_args(args: &[String]) -> Result<(String, PathBuf, Options)> {
    let mut o = Options::default();
    let mut pos = vec![];
    let mut i = 0;
    while i < args.len() {
        let a = &args[i];
        let (flag, val) = match a.split_once('=') {
            Some((f, v)) if f.starts_with("--") => (f, Some(v.to_string())),
            _ => (a.as_str(), None),
        };
        // A flag that takes a value may have it as the next word (`--narrative FILE.md`).
        let mut take = |name: &str| -> Result<String> {
            if let Some(v) = &val {
                return Ok(v.clone());
            }
            i += 1;
            args.get(i).cloned().with_context(|| format!("{name} needs a value: {USAGE}"))
        };
        match flag {
            "--narrative" => o.narrative = Some(PathBuf::from(take("--narrative")?)),
            "--hero" => o.hero = Some(take("--hero")?),
            "--max-mb" => o.max_mb = take("--max-mb")?.parse().context("--max-mb=<megabytes>, a number")?,
            "--jobs" => o.jobs = take("--jobs")?.parse().context("--jobs=N")?,
            "--replay" => {
                o.replay = match val.as_deref() {
                    None | Some("") | Some("cited") => ReplayMode::Cited,
                    Some("all") => ReplayMode::All,
                    Some(x) => bail!("--replay or --replay=all, not --replay={x}"),
                }
            }
            f if f.starts_with("--") => bail!("unknown flag {f}: {USAGE}"),
            _ => pos.push(a.clone()),
        }
        i += 1;
    }
    let [study, out] = <[String; 2]>::try_from(pos).map_err(|_| anyhow::anyhow!(USAGE))?;
    Ok((study, PathBuf::from(out), o))
}

/// The same from MCP arguments.
pub fn from_mcp(args: &Value) -> Result<(String, PathBuf, Options)> {
    let study = args["study"].as_str().context("pass \"study\"")?.to_string();
    let out = PathBuf::from(args["out"].as_str().context("pass \"out\": the page's path (.html)")?);
    let mut o = Options::default();
    o.narrative = args["narrative"].as_str().map(PathBuf::from);
    o.hero = args["hero"].as_str().map(String::from);
    if let Some(m) = args["max_mb"].as_f64() {
        o.max_mb = m;
    }
    if let Some(j) = args["jobs"].as_u64() {
        o.jobs = j as usize;
    }
    o.replay = match &args["replay"] {
        Value::Bool(true) => ReplayMode::Cited,
        Value::String(s) if s == "all" => ReplayMode::All,
        Value::String(s) if s == "cited" || s.is_empty() => ReplayMode::Cited,
        Value::Null | Value::Bool(false) => ReplayMode::Off,
        v => bail!("replay: true, \"cited\" or \"all\", not {v}"),
    };
    Ok((study, out, o))
}

// ---------------------------------------------------------------------------------------------
// Small helpers shared in spirit with report.rs (kept here: report.rs is not this package's).

fn title_of(r: &Value, manifests: &HashMap<String, Value>) -> String {
    if r["kind"] == "sweep" {
        return format!("Sweep of {}: {}", r["of"].as_str().unwrap_or("?"), sweep_shape(&r["inputs"]));
    }
    if r["kind"] == "import" {
        return "Files brought into the lab".into();
    }
    if r["kind"] == "calibration" {
        let np = r["inputs"]["parameters"].as_object().map(Map::len).unwrap_or(0);
        let nc = r["inputs"]["compare"].as_array().map(Vec::len).unwrap_or(0);
        return format!("Calibration of {}: {np} input{} fitted to {nc} comparison{}", r["of"].as_str().unwrap_or("?"), if np == 1 { "" } else { "s" }, if nc == 1 { "" } else { "s" });
    }
    let name = r["instrument"].as_str().unwrap_or("");
    manifests.get(name).and_then(|m| m["present"]["title"].as_str()).unwrap_or(name).to_string()
}

fn sweep_shape(spec: &Value) -> String {
    let dims: Vec<String> = spec["grid"].as_object().into_iter().flatten().map(|(_, g)| g.as_array().map(Vec::len).or(g["n"].as_u64().map(|n| n as usize)).unwrap_or(0).to_string()).collect();
    let random = spec["random"].as_object().is_some_and(|m| !m.is_empty());
    let count = spec["count"].as_u64().unwrap_or(1);
    match (dims.is_empty(), random) {
        (false, true) => format!("grid {}, {count} random draws each", dims.join(" × ")),
        (false, false) => format!("grid {}", dims.join(" × ")),
        _ => format!("{count} random draws"),
    }
}

/// A short name the run was given in its inputs ("HV-2 patch, BAS70 bridge ..."), if any.
fn subtitle_of(r: &Value) -> Option<String> {
    let i = &r["inputs"];
    for p in ["title", "name", "label", "note"] {
        if let Some(s) = present::at(i, p).and_then(Value::as_str).filter(|s| !s.trim().is_empty()) {
            return Some(s.chars().take(160).collect());
        }
    }
    None
}

fn one_line(r: &Value, manifests: &HashMap<String, Value>) -> String {
    if r["status"] != "ok" {
        return format!("did not finish: {}", r["error"].as_str().unwrap_or(r["status"].as_str().unwrap_or("")));
    }
    if r["kind"] == "sweep" {
        let v = &r["values"];
        let mut s = format!("{} of {} finished", v["completed"], v["members"]);
        if let Some(f) = v["criterion"]["fraction"].as_f64() {
            s += &format!(", {} % meet the criterion", present::fmt_num(100.0 * f, 3));
        }
        return s;
    }
    if r["kind"] == "calibration" {
        let m = &r["values"]["misfit"];
        let f = |x: &Value| x.as_f64().map(|v| present::fmt_num(v, 3)).unwrap_or_else(|| "-".into());
        let nv = r["values"]["validation"].as_object().map(Map::len).unwrap_or(0);
        return format!("misfit {} before, {} after ({} runs){}", f(&m["before"]), f(&m["after"]), r["values"]["runs"], if nv > 0 { format!("; {nv} held-out comparison{} reported, not fitted", if nv == 1 { "" } else { "s" }) } else { String::new() });
    }
    let name = r["instrument"].as_str().unwrap_or("");
    manifests.get(name).map(|m| &m["present"]).filter(|p| p.is_object()).and_then(|p| present::journal_line(p, &r["values"])).map(|l| ts(&l)).unwrap_or_default()
}

/// The kernel's selftest grading (`run::check`, private there), copied so a receipt can grade the
/// journalled selftest readings again exactly as `admit` did.
fn check(got: &Value, e: &Value) -> bool {
    if let Some(want) = e.get("equals") {
        return got == want;
    }
    let Some(x) = got.as_f64() else { return false };
    if let Some(v) = e["value"].as_f64() {
        let tol = e["abs_tol"].as_f64().unwrap_or(0.0).max(e["rel_tol"].as_f64().unwrap_or(0.0) * v.abs());
        return (x - v).abs() <= tol;
    }
    e["min"].as_f64().is_none_or(|m| x >= m) && e["max"].as_f64().is_none_or(|m| x <= m)
}

/// Same value, numbers compared as numbers (an integer and its float are equal).
fn same(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => x.as_f64() == y.as_f64(),
        (Value::Array(x), Value::Array(y)) => x.len() == y.len() && x.iter().zip(y).all(|(p, q)| same(p, q)),
        (Value::Object(x), Value::Object(y)) => x.len() == y.len() && x.iter().all(|(k, v)| y.get(k).is_some_and(|w| same(v, w))),
        _ => a == b,
    }
}

fn dig<'a>(v: &'a Value, key: &str) -> Option<&'a Value> {
    key.split('.').try_fold(v, |v, part| match part.parse::<usize>() {
        Ok(i) if v.is_array() => v.get(i),
        _ => v.get(part),
    })
}

fn short(h: &str) -> String {
    h.chars().take(12).collect()
}

fn ids_in_text(text: &str) -> Vec<String> {
    let b = text.as_bytes();
    let mut out = vec![];
    let mut i = 0;
    while i < b.len() {
        let boundary = i == 0 || !(b[i - 1].is_ascii_alphanumeric() || b[i - 1] == b'_');
        if b[i] == b'r' && boundary {
            let mut j = i + 1;
            while j < b.len() && b[j].is_ascii_digit() {
                j += 1;
            }
            let end_ok = j == b.len() || !(b[j].is_ascii_alphanumeric() || b[j] == b'_');
            if j - i - 1 >= 4 && end_ok {
                out.push(text[i..j].to_string());
            }
            i = j.max(i + 1);
        } else {
            i += 1;
        }
    }
    out
}

// ---------------------------------------------------------------------------------------------
// Provenance: the edges into a record.

fn kind_of_ref(s: &str) -> &'static str {
    let rest = s.strip_prefix('@').unwrap_or(s);
    let id: String = rest.chars().take_while(|c| c.is_ascii_alphanumeric()).collect();
    if rest[id.len()..].starts_with('/') { "file" } else { "value" }
}

/// Every edge into `r`: the references it was written with (with their unit check), the sweep it
/// is a member of, the base run a sweep took its inputs from, the run a replay repeats. Records
/// without `refs` (made before the kernel kept them) give the file references still visible in
/// their inputs.
fn edges_into(r: &Value, by_id: &HashMap<&str, &Value>) -> Vec<Value> {
    let id = r["id"].as_str().unwrap_or("");
    let mut out: Vec<Value> = vec![];
    let units = r["units"].as_array();
    match r["refs"].as_array() {
        Some(refs) => {
            for f in refs {
                let (Some(from), Some(reference)) = (f["run"].as_str(), f["ref"].as_str()) else { continue };
                let input = f["input"].as_str().unwrap_or("");
                let mut unit = units.and_then(|us| us.iter().find(|u| u["input"] == input && u["ref"] == reference)).cloned().unwrap_or(Value::Null);
                if unit.is_null() && r["kind"] == "calibration" {
                    // A calibration checks no unit itself: its trials do, against their inputs. A
                    // calibration made before `invntr calibrate` wrote these notes into its record
                    // (an empty `units`) gets the same words here, and says so.
                    let why = if kind_of_ref(reference) == "file" { "a measured file: the kernel does not check the units of a file's columns" } else { "passed on to the calibration's trials, which check its unit against their inputs (see a trial's receipt)" };
                    let why = if units.is_some_and(|u| u.is_empty()) { format!("{why}. This calibration was made before invntr calibrate wrote this note into its record: the page supplies it") } else { why.to_string() };
                    unit = json!({"status": "unchecked", "why": why});
                }
                out.push(json!({"from": from, "to": id, "kind": kind_of_ref(reference), "input": input, "ref": reference, "unit": unit,
                    "units_recorded": r.get("units").is_some()}));
            }
        }
        None => {
            for f in stale::fed_by(r) {
                out.push(json!({"from": f, "to": id, "kind": "file", "legacy": true,
                    "detail": "this run was made before the kernel kept the references it was written with: only file references still in its inputs are known"}));
            }
        }
    }
    if let Some(sw) = r["sweep"].as_str() {
        let mut e = json!({"from": sw, "to": id, "kind": "member"});
        if let Some(srec) = by_id.get(sw) {
            if let Some(row) = srec["values"]["table"].get(id) {
                let varied: Map<String, Value> = srec["values"]["varied"].as_array().into_iter().flatten().filter_map(Value::as_str).map(|p| (p.to_string(), row[p].clone())).collect();
                e["varied"] = Value::Object(varied);
                e["n"] = row["n"].clone();
            }
            e["of"] = srec["values"]["members"].clone();
        }
        out.push(e);
    }
    if let Some(cal) = r["calibration"].as_str() {
        let p = &r["calibration_plan"];
        let mut e = json!({"from": cal, "to": id, "kind": "trial", "trial": p["trial"], "role": p["role"], "parameters": p["parameters"], "comparisons": p["comparisons"]});
        if let Some(crec) = by_id.get(cal) {
            e["of"] = json!(crec["members"].as_array().map(Vec::len).unwrap_or(0));
        }
        out.push(e);
    }
    if matches!(r["kind"].as_str(), Some("sweep") | Some("calibration")) {
        if let Some(b) = r["inputs"]["base_run"].as_str() {
            out.push(json!({"from": b, "to": id, "kind": "base",
                "detail": format!("the {}'s base inputs are {b}'s inputs as journalled (references already resolved there; their unit checks are {b}'s)", r["kind"].as_str().unwrap_or("sweep"))}));
        }
    }
    if r["kind"] == "replay" {
        if let Some(p) = r["parent"].as_str() {
            out.push(json!({"from": p, "to": id, "kind": "replay"}));
        }
    }
    let mut seen = HashSet::new();
    out.retain(|e| seen.insert((e["from"].to_string(), e["kind"].to_string(), e["input"].to_string())));
    out
}

// ---------------------------------------------------------------------------------------------
// Trust: the selftest runs behind an instrument hash.

struct Installed {
    manifest: Value,
    hash: std::result::Result<String, String>,
    inst: instrument::Instrument,
}

fn trust(name: &str, hash: &str, journal: &[Value], installed: &HashMap<String, Installed>, register: &Register) -> Value {
    let tests: Vec<&Value> = journal.iter().filter(|r| r["kind"] == "selftest" && r["instrument"] == name && r["instrument_hash"] == hash).collect();
    let mut v = json!({"instrument": name, "hash": hash, "selftest_runs": tests.len(),
        "selftest_ids": tests.iter().map(|r| r["id"].clone()).collect::<Vec<_>>()});
    // Whether the lab's admission now is for exactly the hash the runs were made with.
    let admitted_now = register.judge(name, Ok(hash)) == Admission::Admitted;
    v["admitted_now"] = json!(admitted_now);
    if let Some(a) = register.entry(name).filter(|_| admitted_now) {
        v["admitted_time"] = a["time"].clone();
        v["admitted_cases"] = a["cases"].clone();
    }
    match installed.get(name) {
        Some(ins) if ins.hash.as_deref() == Ok(hash) => {
            v["installed"] = json!("same");
            v["version"] = ins.manifest["version"].clone();
            v["summary"] = ins.manifest["summary"].clone();
            let mut cases = vec![];
            for (k, case) in ins.manifest["selftest"].as_array().into_iter().flatten().enumerate() {
                let cname = case["name"].as_str().map(String::from).unwrap_or_else(|| format!("case {}", k + 1));
                // The record keeps the inputs after defaults: the case's inputs validated the same way.
                let want = ins.inst.validate(&case["inputs"]).ok();
                let rec = want.as_ref().and_then(|w| tests.iter().rev().find(|r| same(&r["inputs"], w)));
                let Some(rec) = rec else {
                    cases.push(json!({"name": cname, "found": false}));
                    continue;
                };
                // A refusal case: graded by the kernel's own rule (the instrument refused, with the reason).
                if invntr_registry_core::cases::expected_refusal(case).is_some() {
                    let (pass, checks) = crate::run::grade(case, rec);
                    cases.push(json!({"name": cname, "found": true, "run": rec["id"], "pass": pass, "checks": checks, "worst_of_tolerance": null}));
                    continue;
                }
                let mut checks = vec![];
                let mut pass = rec["status"] == "ok";
                let mut worst: Option<f64> = None;
                for (key, e) in case["expect"].as_object().into_iter().flatten() {
                    let got = dig(&rec["values"], key).cloned().unwrap_or(Value::Null);
                    let ok = rec["status"] == "ok" && check(&got, e);
                    pass &= ok;
                    let mut c = json!({"value": key, "got": got, "expect": e, "pass": ok});
                    if let (Some(x), Some(want)) = (got.as_f64(), e["value"].as_f64()) {
                        let tol = e["abs_tol"].as_f64().unwrap_or(0.0).max(e["rel_tol"].as_f64().unwrap_or(0.0) * want.abs());
                        c["error"] = json!((x - want).abs());
                        c["tolerance"] = json!(tol);
                        if tol > 0.0 {
                            let ratio = (x - want).abs() / tol;
                            c["of_tolerance"] = json!(ratio);
                            worst = Some(worst.map_or(ratio, |w: f64| w.max(ratio)));
                        }
                    }
                    checks.push(c);
                }
                cases.push(json!({"name": cname, "found": true, "run": rec["id"], "pass": pass, "checks": checks, "worst_of_tolerance": worst}));
            }
            let passed = cases.iter().filter(|c| c["pass"] == true).count();
            v["graded"] = json!(true);
            v["cases"] = json!(cases);
            v["passed"] = json!(passed);
        }
        Some(ins) => {
            v["installed"] = json!(match &ins.hash {
                Ok(_) => "changed",
                Err(_) => "unhashable",
            });
            v["graded"] = json!(false);
            v["why_not_graded"] = json!(match &ins.hash {
                Ok(now) => format!("{name} has changed since this run (now {}): the cases it was admitted on are not on disk any more, so its {} selftest runs are listed without grades", short(now), tests.len()),
                Err(e) => format!("{name} cannot be hashed here ({e}), so its cases cannot be matched to this run's version"),
            });
        }
        None => {
            v["installed"] = json!("missing");
            v["graded"] = json!(false);
            v["why_not_graded"] = json!(format!("{name} is not installed here, so its cases cannot be read"));
        }
    }
    v
}

// ---------------------------------------------------------------------------------------------
// Display: what a person sees of a run (the window's present block, as report.rs reads it).

fn table_rows<'a>(t: &Value, values: &'a Value) -> Option<Vec<(String, String, &'a Map<String, Value>)>> {
    let key = t["key"].as_str()?;
    Some(match present::at(values, key)? {
        Value::Object(o) => o.iter().filter_map(|(k, r)| r.as_object().map(|m| (format!("{key}.{k}"), present::row_name(k, m), m))).collect(),
        Value::Array(a) => a.iter().enumerate().filter_map(|(i, r)| r.as_object().map(|m| (format!("{key}.{i}"), present::row_name(&(i + 1).to_string(), m), m))).collect(),
        _ => return None,
    })
}

fn display(r: &Value, manifest: Option<&Value>) -> Value {
    let values = &r["values"];
    let Some(p) = manifest.map(|m| &m["present"]).filter(|p| p.is_object()) else {
        return json!({});
    };
    let mut d = Map::new();
    if let Some((ok, head, warnings)) = present::verdict(p, values) {
        d.insert("verdict".into(), json!({"ok": ok, "head": head, "warnings": warnings}));
    }
    let keys: Vec<Value> = p["key"].as_array().into_iter().flatten().filter_map(|spec| {
        let k = spec["key"].as_str()?;
        let x = present::at(values, k)?;
        if x.is_null() {
            return None;
        }
        Some(json!({"label": ts(spec["label"].as_str().unwrap_or(k)), "text": show(x, spec), "unit": unit_v(&spec["unit"]), "path": k, "num": x.is_number()}))
    }).collect();
    d.insert("keys".into(), json!(keys));
    let mut tables = vec![];
    for t in p["tables"].as_array().into_iter().flatten() {
        let Some(rows) = table_rows(t, values) else { continue };
        let cols: Vec<&Value> = t["columns"].as_array().into_iter().flatten().filter(|c| rows.iter().any(|(_, _, row)| c["key"].as_str().and_then(|k| row.get(k)).is_some())).collect();
        if rows.is_empty() || cols.is_empty() {
            continue;
        }
        let flag = t["flag"].as_str();
        let rows: Vec<Value> = rows.iter().take(200).map(|(path, name, row)| {
            let bad = flag.is_some_and(|f| row.get(f) == Some(&Value::Bool(false)));
            let cells: Vec<Value> = cols.iter().map(|c| {
                let k = c["key"].as_str().unwrap_or("");
                let x = row.get(k).unwrap_or(&Value::Null);
                if x.is_number() { json!([show(x, c), format!("{path}.{k}")]) } else { json!([show(x, c)]) }
            }).collect();
            json!({"name": name, "bad": bad, "cells": cells})
        }).collect();
        tables.push(json!({"title": t["title"], "row": t["row"], "columns": cols.iter().map(|c| present::label_unit(c)).collect::<Vec<_>>(), "rows": rows}));
    }
    d.insert("tables".into(), json!(tables));
    let levers: Vec<Value> = p["levers"].as_array().into_iter().flatten().filter_map(|l| {
        let k = l["key"].as_str()?;
        let x = present::at(&r["inputs"], k)?;
        Some(json!({"label": ts(l["label"].as_str().unwrap_or(k)), "text": show(x, &json!({"digits": 6})), "unit": unit_v(&l["unit"])}))
    }).collect();
    d.insert("levers".into(), json!(levers));
    d.insert("notes".into(), p["notes"].clone());
    Value::Object(d)
}

/// Every number in a run's readings, by dotted path, with the unit the kernel reads for it.
/// Lists of more than 6 numbers are one entry (their length and range).
fn readings(r: &Value, manifest: Option<&Value>, limit: usize, table: &mut Interner) -> Vec<Value> {
    fn walk(v: &Value, path: &mut Vec<String>, out: &mut Vec<(Vec<String>, Value)>, limit: usize) {
        if out.len() >= limit {
            return;
        }
        match v {
            Value::Number(_) => out.push((path.clone(), Value::Null)),
            Value::Array(a) if a.len() > 6 && a.iter().all(Value::is_number) => {
                let xs: Vec<f64> = a.iter().filter_map(Value::as_f64).collect();
                let lo = xs.iter().cloned().fold(f64::INFINITY, f64::min);
                let hi = xs.iter().cloned().fold(f64::NEG_INFINITY, f64::max);
                out.push((path.clone(), json!({"n": a.len(), "min": lo, "max": hi})));
            }
            Value::Array(a) => {
                for (i, x) in a.iter().enumerate().take(64) {
                    path.push(i.to_string());
                    walk(x, path, out, limit);
                    path.pop();
                }
            }
            Value::Object(o) => {
                for (k, x) in o {
                    path.push(k.clone());
                    walk(x, path, out, limit);
                    path.pop();
                }
            }
            _ => {}
        }
    }
    let mut out = vec![];
    let mut values = r["values"].clone();
    if r["kind"] == "sweep" {
        if let Some(o) = values.as_object_mut() {
            o.remove("table");
        }
    }
    if r["kind"] == "calibration" {
        if let Some(o) = values.as_object_mut() {
            o.remove("curves");
            if let Some(ps) = o.get_mut("parameters").and_then(Value::as_object_mut) {
                for (_, p) in ps.iter_mut() {
                    if let Some(q) = p.as_object_mut() {
                        q.remove("slice");
                        q.remove("profile");
                    }
                }
            }
        }
    }
    walk(&values, &mut vec![], &mut out, limit);
    let inst = r["instrument"].as_str().unwrap_or("");
    out.into_iter().map(|(segs, list)| {
        let refs: Vec<&str> = segs.iter().map(String::as_str).collect();
        let side = units::reading_unit(inst, manifest, &r["inputs"], &refs);
        let k = table.id(json!([side.unit, side.source, side.warning]));
        // [path, unit (index into the page's unit table), list summary]
        if list.is_null() { json!([segs.join("."), k]) } else { json!([segs.join("."), k, list]) }
    }).collect()
}

/// Repeated values stored once in the page (a unit and where it was read from, per reading).
#[derive(Default)]
struct Interner {
    list: Vec<Value>,
    index: HashMap<String, usize>,
}

impl Interner {
    fn id(&mut self, v: Value) -> usize {
        let key = v.to_string();
        if let Some(&k) = self.index.get(&key) {
            return k;
        }
        self.list.push(v);
        self.index.insert(key, self.list.len() - 1);
        self.list.len() - 1
    }
}

// ---------------------------------------------------------------------------------------------
// Replays of a run, compared here from the two records (the kernel's comparison is only in the
// report `invntr replay` returns).

fn replay_view(orig: &Value, rep: &Value, manifest: Option<&Value>) -> Value {
    let mut v = json!({"id": rep["id"], "time": rep["time"], "status": rep["status"], "sandbox": rep["sandbox"],
        "output_hash": rep["output_hash"], "instrument_hash": rep["instrument_hash"],
        "instrument_changed": rep["instrument_hash"] != orig["instrument_hash"]});
    if rep["status"] != "ok" {
        v["error"] = rep["error"].clone();
        return v;
    }
    let identical = rep["output_hash"] == orig["output_hash"] && rep["output_hash"].is_string();
    v["identical"] = json!(identical);
    if !identical {
        let tol = manifest.and_then(|m| m["replay_rel_tol"].as_f64()).unwrap_or(0.0);
        let mut diffs = vec![];
        let (a, b) = (orig["values"].as_object().cloned().unwrap_or_default(), rep["values"].as_object().cloned().unwrap_or_default());
        for (k, va) in &a {
            let vb = b.get(k).cloned().unwrap_or(Value::Null);
            let same = match (va.as_f64(), vb.as_f64()) {
                (Some(x), Some(y)) => (x - y).abs() <= tol * x.abs().max(y.abs()),
                _ => *va == vb,
            };
            if !same {
                let mut d = json!({"value": k});
                if va.is_number() || vb.is_number() {
                    d["original"] = va.clone();
                    d["replay"] = vb;
                }
                diffs.push(d);
            }
        }
        for (k, h) in orig["files"].as_object().into_iter().flatten() {
            if rep["files"].get(k) != Some(h) {
                diffs.push(json!({"file": k}));
            }
        }
        v["within_tolerance"] = json!(diffs.is_empty());
        v["replay_rel_tol"] = json!(tol);
        v["differences"] = json!(diffs);
    }
    v
}

// ---------------------------------------------------------------------------------------------

fn verdict_json(v: Option<&Verdict>) -> Value {
    match v {
        None => Value::Null,
        Some(v) => json!({"state": match v.state { State::Current => "current", State::Stale => "stale", State::Unknown => "unknown" }, "reasons": v.reasons}),
    }
}

/// The parts of a record a receipt shows (no logs; files by name, hash and size).
fn compact(r: &Value, lab: &Lab) -> Value {
    let mut o = Map::new();
    for k in ["id", "kind", "instrument", "of", "version", "swept_version", "time", "duration_s", "status", "error", "hint", "errors", "inputs", "refs", "units",
        "values", "members", "sweep", "parent", "sandbox", "output_hash", "instrument_hash", "swept_instrument_hash", "input_files",
        "calibration", "calibration_plan", "calibrated_version", "calibrated_instrument_hash", "build"] {
        if let Some(v) = r.get(k).filter(|v| !v.is_null()) {
            o.insert(k.into(), v.clone());
        }
    }
    if let Some(f) = r["files"].as_object() {
        let files: Map<String, Value> = f.iter().map(|(n, h)| {
            let hs = h.as_str().unwrap_or("");
            let bytes = std::fs::metadata(lab.object(hs)).map(|m| m.len()).ok();
            (n.clone(), json!({"hash": hs, "bytes": bytes}))
        }).collect();
        o.insert("files".into(), Value::Object(files));
    }
    Value::Object(o)
}

/// Text for people: math written as plain text shown as people write it (x^2 → x², lambda → λ),
/// the same rules as the websites and the viewer. The journal keeps the plain text.
fn ts(s: &str) -> String {
    invntr_registry_core::typeset::plain(s)
}

fn unit_v(v: &Value) -> Value {
    v.as_str().map(|s| Value::String(invntr_registry_core::typeset::unit(s))).unwrap_or_else(|| v.clone())
}

fn ts_v(v: &Value) -> Value {
    v.as_str().map(|s| Value::String(ts(s))).unwrap_or_else(|| v.clone())
}

fn html_escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// JSON safe inside `<script>`: no `<` at all (only possible inside strings in JSON, where
/// `\u003c` means the same), and the line separators JavaScript once disliked.
fn script_json(v: &Value) -> Result<String> {
    Ok(serde_json::to_string(v)?.replace('<', "\\u003c").replace('\u{2028}', "\\u2028").replace('\u{2029}', "\\u2029"))
}

fn mime_of(path: &Path) -> Option<&'static str> {
    match path.extension()?.to_str()?.to_ascii_lowercase().as_str() {
        "png" => Some("image/png"),
        "jpg" | "jpeg" => Some("image/jpeg"),
        "gif" => Some("image/gif"),
        "webp" => Some("image/webp"),
        "svg" => Some("image/svg+xml"),
        _ => None,
    }
}

/// The relative image paths a Markdown text shows (`![alt](path)`), as written.
fn md_images(text: &str) -> Vec<String> {
    let mut out = vec![];
    let mut rest = text;
    while let Some(i) = rest.find("![") {
        rest = &rest[i + 2..];
        let Some(j) = rest.find("](") else { break };
        let after = &rest[j + 2..];
        let Some(k) = after.find(')') else { break };
        let inner = after[..k].trim();
        // `![a](<with space.png>)`, or `![a](path "title")`.
        let target = match inner.strip_prefix('<') {
            Some(t) => t.split('>').next().unwrap_or(""),
            None => inner.split_whitespace().next().unwrap_or(""),
        };
        if !target.is_empty() && !target.contains("://") && !target.starts_with("data:") {
            out.push(target.to_string());
        }
        rest = &after[k..];
    }
    out
}

struct Scene {
    hash: String,
    runs: Vec<String>,
    raw_bytes: usize,
    tier: u8,
    b64: Option<String>,
}

pub fn write(lab: &Lab, study: &str, out: &Path, opt: &Options) -> Result<Value> {
    let studies = lab.studies()?;
    let Some(st) = studies.iter().find(|s| s["name"] == study).cloned() else {
        let names: Vec<String> = studies.iter().filter_map(|s| s["name"].as_str().map(|n| format!("{n:?}"))).collect();
        bail!("no study called {study:?}; the studies are: {}", names.join(", "));
    };
    if !(opt.max_mb > 0.0) {
        bail!("--max-mb must be above 0");
    }
    // Never over the lab's own files.
    let out_abs = std::path::absolute(out)?;
    if out_abs.parent().is_some_and(|p| p.canonicalize().ok() == lab.root.join("objects").canonicalize().ok())
        || (out_abs.parent().and_then(|p| p.canonicalize().ok()) == lab.root.canonicalize().ok()
            && matches!(out_abs.file_name().and_then(|f| f.to_str()), Some("journal.jsonl" | "studies.json" | "admissions.json")))
    {
        bail!("write the page outside the lab's own files ({})", out.display());
    }
    let listed: Vec<String> = st["runs"].as_array().into_iter().flatten().filter_map(|x| x.as_str().map(String::from)).collect();

    // --replay first: the page then reads the journal with the new replay records in it.
    let mut warnings: Vec<String> = vec![];
    let mut replay_report = Value::Null;
    if opt.replay != ReplayMode::Off {
        replay_report = replay_cited(lab, &listed, opt)?;
    }

    let journal = lab.journal()?;
    let by_id: HashMap<&str, &Value> = journal.iter().filter_map(|r| r["id"].as_str().map(|i| (i, r))).collect();
    let verdicts = stale::compute(lab, &journal);
    let (good, _) = instrument::scan(&lab.instruments);
    let manifests: HashMap<String, Value> = good.iter().map(|i| (i.name.clone(), i.manifest.clone())).collect();
    let installed: HashMap<String, Installed> = good.into_iter().map(|i| (i.name.clone(), Installed { manifest: i.manifest.clone(), hash: i.hash().map_err(|e| format!("{e:#}")), inst: i })).collect();
    let register = lab.register()?;

    // Claims and reviews of the study (records that carry `study`, never listed as runs).
    let claim_recs = crate::claim::of_study(&journal, study);
    let review_recs = crate::review::of_study(&journal, study);
    let studies_now = lab.studies()?;
    let mut review_runs: Vec<String> = vec![];
    for rv in &review_recs {
        if let Some(name) = rv["review_study"].as_str() {
            if let Some(s) = studies_now.iter().find(|s| s["name"] == name) {
                review_runs.extend(s["runs"].as_array().into_iter().flatten().filter_map(|x| x.as_str().map(String::from)));
            }
        }
        // Runs the report cites that the journal has (from either study): their receipts too.
        for c in rv["values"]["checked"]["claims"].as_array().into_iter().flatten() {
            for a in c["attacks"].as_array().into_iter().flatten() {
                review_runs.extend(a["runs"].as_array().into_iter().flatten().filter_map(|x| x.as_str().map(String::from)).filter(|x| by_id.contains_key(x.as_str())));
            }
        }
        for c in rv["values"]["checked"]["concerns"].as_array().into_iter().flatten() {
            review_runs.extend(c["runs"].as_array().into_iter().flatten().filter_map(|x| x.as_str().map(String::from)).filter(|x| by_id.contains_key(x.as_str())));
        }
    }
    let claim_runs: Vec<String> = claim_recs.iter().filter_map(|c| c["inputs"]["run"].as_str().map(String::from)).filter(|x| by_id.contains_key(x.as_str())).collect();

    let missing: Vec<&String> = listed.iter().filter(|id| !by_id.contains_key(id.as_str())).collect();
    let in_sweep: HashSet<String> = listed.iter().filter_map(|id| by_id.get(id.as_str())).filter(|r| matches!(r["kind"].as_str(), Some("sweep") | Some("calibration")))
        .flat_map(|r| r["members"].as_array().cloned().unwrap_or_default()).filter_map(|x| x.as_str().map(String::from)).collect();
    let top: Vec<String> = listed.iter().filter(|id| !in_sweep.contains(*id) && by_id.contains_key(id.as_str())).cloned().collect();

    // The narrative, and the run ids it names that the journal has.
    let mut narrative = Value::Null;
    let mut narrative_ids: Vec<String> = vec![];
    if let Some(p) = &opt.narrative {
        let text = std::fs::read_to_string(p).with_context(|| format!("cannot read the narrative {}", p.display()))?;
        let dir = p.parent().map(Path::to_path_buf).unwrap_or_default();
        let mut images = Map::new();
        for rel in md_images(&text) {
            let path = dir.join(&rel);
            let Some(mime) = mime_of(&path) else { continue };
            match std::fs::read(&path) {
                Ok(b) if b.len() <= 4_000_000 => {
                    images.insert(rel, json!(format!("data:{mime};base64,{}", base64(&b))));
                }
                Ok(b) => warnings.push(format!("the narrative's image {rel} is {} MB: not embedded", b.len() / 1_000_000)),
                Err(_) => warnings.push(format!("the narrative's image {rel} was not found next to it")),
            }
        }
        for id in ids_in_text(&text) {
            if by_id.contains_key(id.as_str()) && !narrative_ids.contains(&id) {
                narrative_ids.push(id);
            }
        }
        narrative = json!({"file": p.file_name().map(|f| f.to_string_lossy().to_string()), "text": text, "images": images});
    }

    // Hero: --hero, else the last solid run with a scene, else the last run with one.
    let scene_of = |r: &Value| -> Option<String> {
        let f = r["files"].as_object()?;
        f.get("scene.glb").or_else(|| f.iter().find(|(n, _)| n.ends_with(".glb")).map(|(_, h)| h)).and_then(Value::as_str).map(String::from)
    };
    let hero = match &opt.hero {
        Some(h) => {
            let r = by_id.get(h.as_str()).with_context(|| format!("--hero={h}: no run called {h}"))?;
            if scene_of(r).is_none() {
                bail!("--hero={h}: {h} has no scene (.glb)");
            }
            Some(h.clone())
        }
        None => {
            let with_scene = |r: &&Value| r["status"] == "ok" && scene_of(r).is_some();
            let rs: Vec<&Value> = listed.iter().filter_map(|i| by_id.get(i.as_str()).copied()).collect();
            rs.iter().rev().find(|r| with_scene(r) && r["instrument"] == "solid").or_else(|| rs.iter().rev().find(|r| with_scene(r))).and_then(|r| r["id"].as_str().map(String::from))
        }
    };

    // Everything a receipt can reach: the study's runs, the narrative's, the hero, and every run
    // upstream of them.
    // A calibration's trials are many and each carries its instrument's whole output: the page
    // carries in full the ones its Calibration section cites (base, best and validation runs) and
    // names the others (a stub each, with the trial's role and parameters).
    let mut slim: HashSet<String> = HashSet::new();
    for id in &listed {
        let Some(r) = by_id.get(id.as_str()).filter(|r| r["kind"] == "calibration") else { continue };
        let v = &r["values"];
        let mut keep: HashSet<String> = HashSet::new();
        for k in ["best_runs", "base_runs"] {
            keep.extend(v[k].as_object().into_iter().flatten().filter_map(|(_, x)| x.as_str().map(String::from)));
        }
        for (_, c) in v["curves"].as_object().into_iter().flatten() {
            keep.extend(["before_run", "after_run"].iter().filter_map(|k| c[*k].as_str().map(String::from)));
        }
        slim.extend(r["members"].as_array().into_iter().flatten().filter_map(|x| x.as_str().map(String::from)).filter(|m| !keep.contains(m)));
    }
    for id in narrative_ids.iter().chain(hero.iter()).chain(claim_runs.iter()).chain(review_runs.iter()) {
        slim.remove(id);
    }
    let mut embed: Vec<String> = vec![];
    let mut seen: HashSet<String> = HashSet::new();
    let mut queue: VecDeque<String> = listed.iter().chain(narrative_ids.iter()).chain(hero.iter()).chain(claim_runs.iter()).chain(review_runs.iter()).cloned().collect();
    let mut edges_of: HashMap<String, Vec<Value>> = HashMap::new();
    while let Some(id) = queue.pop_front() {
        if !seen.insert(id.clone()) {
            continue;
        }
        let Some(r) = by_id.get(id.as_str()) else { continue };
        if slim.contains(&id) {
            continue;
        }
        embed.push(id.clone());
        let es = edges_into(r, &by_id);
        for e in &es {
            if let Some(f) = e["from"].as_str() {
                if !seen.contains(f) {
                    queue.push_back(f.to_string());
                }
            }
        }
        edges_of.insert(id, es);
    }
    let embedded: HashSet<&str> = embed.iter().map(String::as_str).collect();

    // Downstream: every record in the journal fed by an embedded run (replays listed apart).
    let mut down: HashMap<String, Vec<Value>> = HashMap::new();
    let mut replays: HashMap<String, Vec<&Value>> = HashMap::new();
    for r in &journal {
        let rid = r["id"].as_str().unwrap_or("");
        if matches!(r["kind"].as_str(), Some("selftest") | Some("claim") | Some("review")) {
            // Claims and reviews are shown in their own section, not as runs a run fed.
            continue;
        }
        if r["kind"] == "replay" {
            if let Some(p) = r["parent"].as_str() {
                replays.entry(p.to_string()).or_default().push(r);
            }
            continue;
        }
        let es = match edges_of.get(rid) {
            Some(es) => es.clone(),
            None => edges_into(r, &by_id),
        };
        for e in es {
            let Some(f) = e["from"].as_str() else { continue };
            if embedded.contains(f) {
                let list = down.entry(f.to_string()).or_default();
                if !list.iter().any(|x| x["run"] == rid) {
                    list.push(json!({"run": rid, "kind": e["kind"]}));
                }
            }
        }
    }

    // Scenes of the study's runs, by object hash.
    let mut scenes: Vec<Scene> = vec![];
    let mut scene_idx: HashMap<String, usize> = HashMap::new();
    for id in listed.iter().chain(hero.iter()) {
        let Some(r) = by_id.get(id.as_str()) else { continue };
        if r["status"] != "ok" {
            continue;
        }
        let Some(h) = scene_of(r) else { continue };
        let tier = if Some(id) == hero.as_ref() { 0 } else if in_sweep.contains(id) { 2 } else { 1 };
        match scene_idx.get(&h) {
            Some(&k) => {
                if !scenes[k].runs.contains(id) {
                    scenes[k].runs.push(id.clone());
                }
                scenes[k].tier = scenes[k].tier.min(tier);
            }
            None => {
                let raw = std::fs::metadata(lab.object(&h)).map(|m| m.len() as usize).unwrap_or(0);
                scene_idx.insert(h.clone(), scenes.len());
                scenes.push(Scene { hash: h, runs: vec![id.clone()], raw_bytes: raw, tier, b64: None });
            }
        }
    }

    // The records, with what a person sees of each.
    let mut trusts: BTreeMap<String, Value> = BTreeMap::new();
    let mut unit_table = Interner::default();
    let mut runs = Map::new();
    for id in &embed {
        let r = by_id[id.as_str()];
        let inst = if matches!(r["kind"].as_str(), Some("sweep") | Some("calibration")) { r["of"].as_str().unwrap_or("") } else { r["instrument"].as_str().unwrap_or("") };
        let manifest = manifests.get(inst);
        let mut v = compact(r, lab);
        v["title"] = json!(ts(&title_of(r, &manifests)));
        if let Some(s) = subtitle_of(r).map(|s| ts(&s)) {
            v["subtitle"] = json!(s);
        }
        v["line"] = json!(one_line(r, &manifests));
        v["in_study"] = json!(listed.contains(id));
        v["upstream"] = json!(edges_of.get(id).cloned().unwrap_or_default());
        v["downstream"] = json!(down.get(id).cloned().unwrap_or_default());
        v["stale"] = verdict_json(verdicts.get(id));
        if r["status"] == "ok" && r["kind"] != "import" {
            if !matches!(r["kind"].as_str(), Some("sweep") | Some("calibration")) {
                v["display"] = display(r, manifest);
            }
            v["readings"] = json!(readings(r, if matches!(r["kind"].as_str(), Some("sweep") | Some("calibration")) { None } else { manifest }, 400, &mut unit_table));
        }
        if let Some(h) = scene_of(r) {
            v["scene"] = json!(h);
        }
        let reps: Vec<Value> = replays.get(id).into_iter().flatten().map(|rep| replay_view(r, rep, manifest)).collect();
        if !reps.is_empty() {
            v["replays"] = json!(reps);
        }
        let (tname, thash) = match r["kind"].as_str() {
            Some("sweep") => (r["of"].as_str(), r["swept_instrument_hash"].as_str()),
            Some("calibration") => (r["of"].as_str(), r["calibrated_instrument_hash"].as_str()),
            _ => (r["instrument"].as_str(), r["instrument_hash"].as_str()),
        };
        if let (Some(n), Some(h)) = (tname, thash) {
            if r["kind"] != "import" {
                let key = format!("{n}@{}", short(h));
                trusts.entry(key.clone()).or_insert_with(|| trust(n, h, &journal, &installed, &register));
                v["trust"] = json!(key);
            }
        }
        runs.insert(id.clone(), v);
    }
    // Runs fed by these that the page does not carry: a stub each, so a click says what they are.
    let mut stubs = Map::new();
    for list in down.values() {
        for d in list {
            let Some(rid) = d["run"].as_str() else { continue };
            if embedded.contains(rid) || stubs.contains_key(rid) {
                continue;
            }
            if let Some(r) = by_id.get(rid) {
                let mut st = json!({"id": rid, "kind": r["kind"], "instrument": r["instrument"], "of": r["of"], "status": r["status"], "time": r["time"], "title": ts(&title_of(r, &manifests)), "stub": true});
                if let Some(c) = r["calibration"].as_str() {
                    st["calibration"] = json!(c);
                    st["calibration_plan"] = json!({"trial": r["calibration_plan"]["trial"], "role": r["calibration_plan"]["role"], "parameters": r["calibration_plan"]["parameters"], "comparisons": r["calibration_plan"]["comparisons"]});
                    st["in_study"] = json!(listed.contains(&rid.to_string()));
                }
                stubs.insert(rid.to_string(), st);
            }
        }
    }

    // The summary strip, counted the way `invntr report` counts: the study's runs, sweep members
    // folded under their sweep (a sweep's own `units` speak for the base its members share).
    let top_recs: Vec<&Value> = top.iter().map(|i| by_id[i.as_str()]).collect();
    let all_recs: Vec<&Value> = listed.iter().filter_map(|i| by_id.get(i.as_str()).copied()).collect();
    let mut tally: BTreeMap<String, usize> = BTreeMap::new();
    let mut predate = 0;
    let mut converted_input_unknown = 0;
    for r in &top_recs {
        if r.get("units").is_some() {
            for u in r["units"].as_array().into_iter().flatten() {
                *tally.entry(u["status"].as_str().unwrap_or("?").to_string()).or_default() += 1;
                if u["status"] == "converted" && u["why"].as_str().is_some_and(|w| w.contains("could not be checked")) {
                    converted_input_unknown += 1;
                }
            }
        } else if r["refs"].as_array().is_some_and(|a| !a.is_empty()) && r["status"] == "ok" && r["kind"] != "sweep" {
            predate += 1;
        }
    }
    let ok_top: Vec<&&Value> = top_recs.iter().filter(|r| r["status"] == "ok" && matches!(r["kind"].as_str(), Some("run") | Some("replay"))).collect();
    let mut sandbox: BTreeMap<String, usize> = BTreeMap::new();
    for r in &ok_top {
        *sandbox.entry(r["sandbox"].as_str().unwrap_or("not recorded").to_string()).or_default() += 1;
    }
    let (mut rep_ident, mut rep_tol, mut rep_diff, mut rep_fail, mut rep_any) = (0, 0, 0, 0, 0);
    for r in &ok_top {
        let id = r["id"].as_str().unwrap_or("");
        let Some(views) = runs.get(id).and_then(|v| v["replays"].as_array()) else { continue };
        rep_any += 1;
        // The latest replay speaks for the run.
        let last = views.last().unwrap();
        if last["status"] != "ok" {
            rep_fail += 1;
        } else if last["identical"] == true {
            rep_ident += 1;
        } else if last["within_tolerance"] == true {
            rep_tol += 1;
        } else {
            rep_diff += 1;
        }
    }
    let verdict_of = |id: &str| verdicts.get(id).map(|v| v.state);
    let n_stale = top.iter().filter(|i| verdict_of(i) == Some(State::Stale)).count();
    let n_unknown = top.iter().filter(|i| verdict_of(i) == Some(State::Unknown)).count();
    let n_stale_members = in_sweep.iter().filter(|i| verdict_of(i) == Some(State::Stale)).count();
    let mut instruments: Vec<String> = all_recs.iter().filter(|r| r["kind"] != "import").filter_map(|r| if matches!(r["kind"].as_str(), Some("sweep") | Some("calibration")) { r["of"].as_str() } else { r["instrument"].as_str() }).map(String::from).collect();
    instruments.sort();
    instruments.dedup();
    let times: Vec<f64> = all_recs.iter().filter_map(|r| r["time"].as_f64()).collect();
    let by_status = |s: &str| top_recs.iter().filter(|r| r["status"] == s).count();
    let summary = json!({
        "runs": top.len(), "members": listed.iter().filter(|i| in_sweep.contains(*i)).count(), "listed": listed.len(),
        "ok": by_status("ok"), "refused": by_status("refused"), "invalid": by_status("invalid"), "failed": by_status("failed"),
        "sweeps": top_recs.iter().filter(|r| r["kind"] == "sweep").count(),
        "calibrations": top_recs.iter().filter(|r| r["kind"] == "calibration").count(),
        "instruments": instruments,
        "units": tally, "units_predate": predate, "converted_input_unknown": converted_input_unknown,
        "sandbox": sandbox, "sandbox_of": ok_top.len(),
        "replay": {"runs": ok_top.len(), "replayed": rep_any, "identical": rep_ident, "within_tolerance": rep_tol, "differ": rep_diff, "failed": rep_fail},
        "stale": n_stale, "unknown": n_unknown, "stale_members": n_stale_members,
        "from": times.iter().cloned().fold(f64::INFINITY, f64::min), "to": times.iter().cloned().fold(f64::NEG_INFINITY, f64::max),
        "missing": missing,
    });

    // Scenes into the page, within the budget.
    let budget = (opt.max_mb * 1_000_000.0) as usize;
    scenes.sort_by_key(|s| (s.tier, s.raw_bytes));
    for s in scenes.iter_mut() {
        // Deflate (zlib), lossless: the page inflates it with the browser's DecompressionStream.
        let bytes = std::fs::read(lab.object(&s.hash))?;
        if s.tier == 0 {
            s.b64 = Some(base64(&miniz_oxide::deflate::compress_to_vec_zlib(&bytes, 7)));
        }
    }
    let data = json!({
        "format": "bench-publish 1", "kernel": env!("CARGO_PKG_VERSION"), "generated": crate::rfc3339(crate::lab::now()),
        "study": {"name": st["name"], "note": st["note"], "runs": listed, "top": top},
        "calibrations": top.iter().filter(|i| by_id.get(i.as_str()).is_some_and(|r| r["kind"] == "calibration" && r["status"] == "ok")).cloned().collect::<Vec<_>>(),
        "summary": summary, "hero": hero, "runs": runs, "stubs": stubs, "trust": trusts, "narrative": narrative, "unit_table": unit_table.list,
        "claims": claim_recs.iter().map(claim_view).collect::<Vec<_>>(), "reviews": review_recs.iter().map(review_view).collect::<Vec<_>>(),
        "manifests": manifests.iter().filter(|(n, _)| instruments.contains(n) || runs_use(&embed, &by_id, n)).map(|(n, m)| (n.clone(), json!({"version": m["version"], "summary": m["summary"], "title": m["present"]["title"]}))).collect::<Map<String, Value>>(),
    });
    let home = std::env::var("HOME").ok().filter(|h| h.len() > 1);
    let build = |data: &Value, scenes: &[Scene]| -> Result<String> {
        let mut d = data.clone();
        d["scenes"] = Value::Object(scenes.iter().map(|s| (s.hash.clone(), json!({"runs": s.runs, "bytes": s.raw_bytes, "embedded": s.b64.is_some(), "tier": s.tier}))).collect());
        let mut js = script_json(&d)?;
        if let Some(h) = &home {
            // Paths in records name the owner's home folder: a page meant for posting says "~".
            js = js.replace(h.as_str(), "~");
        }
        Ok(page(&st["name"].as_str().unwrap_or(study).to_string(), &js, scenes))
    };
    let mut html = build(&data, &scenes)?;
    // Add the others smallest first (the study's own runs before sweep members) while they fit.
    let mut size = html.len();
    for k in 0..scenes.len() {
        if scenes[k].b64.is_some() {
            continue;
        }
        let bytes = std::fs::read(lab.object(&scenes[k].hash))?;
        let b = base64(&miniz_oxide::deflate::compress_to_vec_zlib(&bytes, 7));
        let extra = b.len() + scene_tag(&scenes[k].hash).len() + "</script>\n".len() + 8;
        if size + extra > budget {
            continue;
        }
        size += extra;
        scenes[k].b64 = Some(b);
    }
    loop {
        html = build(&data, &scenes)?;
        if html.len() <= budget {
            break;
        }
        // An estimate ran over (the data's scene list grew): drop the last scene added.
        let Some(k) = scenes.iter().enumerate().rev().find(|(_, s)| s.b64.is_some() && s.tier > 0).map(|(k, _)| k) else { break };
        scenes[k].b64 = None;
    }
    if html.len() > budget {
        warnings.push(format!("the page is {:.2} MB, over the {} MB budget: the hero scene and the records alone do not fit", html.len() as f64 / 1e6, opt.max_mb));
    }
    let left_out: Vec<Value> = scenes.iter().filter(|s| s.b64.is_none()).map(|s| json!({"hash": s.hash, "runs": s.runs, "bytes": s.raw_bytes})).collect();
    if let Some(dir) = out.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir).with_context(|| format!("cannot create {}", dir.display()))?;
    }
    std::fs::write(out, &html).with_context(|| format!("cannot write {}", out.display()))?;
    Ok(json!({
        "page": out, "bytes": html.len(), "budget_bytes": budget, "study": study,
        "runs": top.len(), "members": summary["members"], "embedded_runs": embed.len(), "stubs": stubs_len(&data),
        "hero": hero, "scenes": {"total": scenes.len(), "embedded": scenes.iter().filter(|s| s.b64.is_some()).count(), "left_out": left_out},
        "units": summary["units"], "stale": n_stale, "unknown": n_unknown, "sandbox": summary["sandbox"], "replay": replay_report,
        "replays_shown": summary["replay"], "warnings": warnings,
    }))
}

/// A claim as the page shows it: what it says, the run and reading it is tied to, its bound and
/// unit check, and whether it holds on the record.
fn claim_view(c: &Value) -> Value {
    let v = &c["values"];
    json!({"id": c["id"], "time": c["time"], "status": c["status"], "error": c["error"], "text": ts_v(&c["inputs"]["text"]), "run": c["inputs"]["run"], "reading": c["inputs"]["reading"],
        "value": v["value"], "holds": v["holds"], "bound": v["bound"], "unit": unit_v(&v["unit"]), "margin_rel": v["margin_rel"],
        "unit_check": {"status": v["unit_check"]["status"], "why": v["unit_check"]["why"], "to": v["unit_check"]["to"], "factor": v["unit_check"]["factor"], "from": v["unit_check"]["from"]},
        "as_given": {"at_least": c["inputs"]["at_least"], "at_most": c["inputs"]["at_most"], "unit": c["inputs"]["unit"]}})
}

/// A review as the page shows it: the checked report (the reviewer's words with the lab's marks),
/// never its raw output (stdout and stderr stay in the lab).
fn review_view(r: &Value) -> Value {
    let v = &r["values"];
    let s = &v["reviewer_session"];
    json!({"id": r["id"], "time": r["time"], "status": r["status"], "error": r["error"], "hint": r["hint"], "review_study": r["review_study"],
        "reviewer": r["inputs"]["reviewer"], "model": r["inputs"]["model"], "models_used": s["models_used"], "command": r["inputs"]["command"],
        "tools": s["tools"], "turns": s["num_turns"], "cost_usd": s["total_cost_usd"],
        "duration_s": r["duration_s"], "packet_hash": r["packet_hash"], "budget": v["budget"], "instruments": r["inputs"]["instruments"],
        "counts": v["counts"], "headline": ts_v(&v["headline"]), "checked": v["checked"]})
}

fn stubs_len(data: &Value) -> usize {
    data["stubs"].as_object().map(Map::len).unwrap_or(0)
}

fn runs_use(embed: &[String], by_id: &HashMap<&str, &Value>, name: &str) -> bool {
    embed.iter().any(|i| by_id.get(i.as_str()).is_some_and(|r| r["instrument"] == name || r["of"] == name))
}

fn scene_tag(hash: &str) -> String {
    format!("<script type=\"application/octet-stream\" class=\"bench-scene\" data-hash=\"{hash}\" data-encoding=\"deflate-base64\">")
}

/// The page: a skeleton, the styles, the data, the scenes and the scripts, all inline.
fn page(title: &str, data_json: &str, scenes: &[Scene]) -> String {
    let mut s = String::with_capacity(data_json.len() + 400_000);
    s += "<!doctype html>\n<html lang=\"en\" data-theme=\"dark\">\n<head>\n<meta charset=\"utf-8\">\n";
    s += "<meta name=\"viewport\" content=\"width=device-width, initial-scale=1, viewport-fit=cover\">\n";
    // Nothing leaves the page: no fetch, no external script, style, font or image.
    s += "<meta http-equiv=\"Content-Security-Policy\" content=\"default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; img-src data: blob:; worker-src blob:\">\n";
    s += "<meta name=\"generator\" content=\"invntr publish\">\n";
    s += &format!("<title>{} · Invntr</title>\n<style>\n{CSS}\n</style>\n</head>\n<body>\n", html_escape(title));
    s += "<div id=\"app\"><noscript>This page draws itself with JavaScript: every number on it is in the data below, as JSON.</noscript></div>\n";
    s += "<script type=\"application/json\" id=\"bench-data\">";
    s += data_json;
    s += "</script>\n";
    for sc in scenes {
        if let Some(b) = &sc.b64 {
            s += &scene_tag(&sc.hash);
            s += b;
            s += "</script>\n";
        }
    }
    s += "<script>\n";
    s += VIEWER_JS;
    s += "\n</script>\n<script>\n";
    s += PAGE_JS;
    s += "\n</script>\n</body>\n</html>\n";
    s
}

/// `--replay`: the study's cited runs replayed through `run::replay`, `jobs` at a time. Errors
/// are kept per run; one that cannot replay never stops the page.
fn replay_cited(lab: &Lab, listed: &[String], opt: &Options) -> Result<Value> {
    let journal = lab.journal()?;
    let by_id: HashMap<&str, &Value> = journal.iter().filter_map(|r| r["id"].as_str().map(|i| (i, r))).collect();
    let in_sweep: HashSet<String> = listed.iter().filter_map(|id| by_id.get(id.as_str())).filter(|r| matches!(r["kind"].as_str(), Some("sweep") | Some("calibration")))
        .flat_map(|r| r["members"].as_array().cloned().unwrap_or_default()).filter_map(|x| x.as_str().map(String::from)).collect();
    let ids: Vec<String> = listed.iter().filter(|id| by_id.get(id.as_str()).is_some_and(|r| r["status"] == "ok" && r["kind"] == "run"))
        .filter(|id| opt.replay == ReplayMode::All || !in_sweep.contains(*id)).cloned().collect();
    // The session's allowlist: every instrument a replay would run, before the first replay.
    for id in &ids {
        if let Some(name) = by_id.get(id.as_str()).and_then(|r| r["instrument"].as_str()) {
            lab.may(name, "be replayed for the page")?;
        }
    }
    let n = ids.len();
    let results: std::sync::Mutex<Vec<Option<Value>>> = std::sync::Mutex::new(vec![None; n]);
    let next = std::sync::atomic::AtomicUsize::new(0);
    let done = std::sync::atomic::AtomicUsize::new(0);
    std::thread::scope(|s| {
        for _ in 0..opt.jobs.clamp(1, 32).min(n.max(1)) {
            s.spawn(|| loop {
                let i = next.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                if i >= n {
                    break;
                }
                let r = match run::replay(lab, &ids[i]) {
                    Ok(v) => v,
                    Err(e) => json!({"original": ids[i], "status": "error", "error": format!("{e:#}")}),
                };
                results.lock().unwrap()[i] = Some(r);
                let d = done.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
                if d % 10 == 0 || d == n {
                    eprintln!("publish: replayed {d}/{n}");
                }
            });
        }
    });
    let reports: Vec<Value> = results.into_inner().unwrap().into_iter().flatten().collect();
    let count = |f: &dyn Fn(&Value) -> bool| reports.iter().filter(|r| f(r)).count();
    Ok(json!({
        "asked": n, "identical": count(&|r| r["identical"] == true), "within_tolerance": count(&|r| r["identical"] == false && r["within_tolerance"] == true),
        "differ": reports.iter().filter(|r| r["status"] == "ok" && r["identical"] == false && r["within_tolerance"] != true)
            .map(|r| json!({"run": r["original"], "replay": r["replay"], "differences": r["differences"], "instrument_changed": r["instrument_changed"]})).collect::<Vec<_>>(),
        "failed": reports.iter().filter(|r| r["status"] != "ok").map(|r| json!({"run": r["original"], "replay": r["replay"], "status": r["status"], "error": r["error"]})).collect::<Vec<_>>(),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn run_ids_are_found_as_words() {
        assert_eq!(ids_in_text("runs r1071-r1735 and (r0856), not xr1234 or r12 or r12345a"), vec!["r1071", "r1735", "r0856"]);
    }

    #[test]
    fn images_are_read_from_markdown() {
        assert_eq!(md_images("![a](x.png) text ![b](<y z.png>) ![c](https://e/x.png)"), vec!["x.png".to_string(), "y z.png".to_string()]);
    }

    #[test]
    fn json_in_a_script_has_no_angle_bracket() {
        let s = script_json(&json!({"a": "</script><b>"})).unwrap();
        assert!(!s.contains('<'));
        assert_eq!(serde_json::from_str::<Value>(&s).unwrap()["a"], "</script><b>");
    }
}
