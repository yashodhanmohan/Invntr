//! Recipes: a study as one file that any lab can run again.
//!
//! A journal stays in the lab that made it, so its run ids mean nothing anywhere else. A recipe is
//! what travels: the study's steps in order, each with the inputs as they were written, the
//! references between steps kept as references (`"@cantilever:dynamics.mass_kg"`; an input that
//! names a whole run, such as a sweep's `base_run`, is written `{"$run": "cantilever"}`), and the
//! readings the author's lab got. Another lab runs the steps with its own admitted instruments, every one
//! an ordinary journalled run, and is told which readings agree and which do not.
//!
//! ```json
//! {"format": "invntr-recipe-1", "name": "HV-2 harvester", "note": "the question the study asks",
//!  "made": {"kernel": "0.1.0", "platform": "macos-aarch64", "date": "2026-12-05"},
//!  "instruments": {"transducer": "0.1.1", "dynamics": "0.1.1"},
//!  "steps": [
//!    {"id": "cantilever", "title": "Piezo cantilever", "instrument": "transducer", "inputs": {...},
//!     "readings": {"sc_frequency_Hz": {"value": 24.584, "rel_tol": 1e-9}, "/dynamics/mass_kg": {"value": 0.017646, "rel_tol": 1e-9}}},
//!    {"id": "healthy_motor", "instrument": "dynamics",
//!     "inputs": {"mass_kg": "@cantilever:dynamics.mass_kg", "frequency_Hz": 24.667}, "readings": {...}},
//!    {"id": "tolerances", "sweep": {"instrument": "transducer", "base_run": {"$run": "cantilever"}, "random": {...}, "count": 200, "seed": 1},
//!     "readings": {...}},
//!    {"id": "model", "import": {"files": ["model.json"], "note": "the solid model"}}]}
//! ```
//!
//! `invntr recipe save <study> <file>` writes one from a study of this lab (runs the study's runs
//! depend on are pulled in before them; a sweep is one step, its members are made again by running
//! it; imported files are copied to `<file stem>.files/` beside the recipe). `invntr recipe run
//! <file>` runs one here. A step whose instrument is not admitted in this lab is skipped with the
//! reason, and so is every step that needs it; nothing is admitted behind the caller's back
//! unless they pass `--admit`.

use crate::instrument;
use crate::lab::{Admission, Lab};
use crate::run::{self, Plan};
use crate::sweep;
use anyhow::{bail, Context, Result};
use invntr_registry_core::agreement::Rule;
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

pub const FORMAT: &str = "invntr-recipe-1";
/// At most this many readings are kept per step: top-level ones first, then nested, by name.
const MAX_READINGS: usize = 80;

// ---------------------------------------------------------------- saving

/// Write the study `name` of this lab as a recipe at `file`.
pub fn save(lab: &Lab, name: &str, file: &Path) -> Result<Value> {
    let studies = lab.studies()?;
    let study = studies.iter().find(|s| s["name"] == name).with_context(|| format!("no study called {name:?}; invntr studies lists them"))?;
    let journal = lab.journal()?;
    let by_id: BTreeMap<&str, &Value> = journal.iter().filter_map(|r| r["id"].as_str().map(|i| (i, r))).collect();

    // The study's runs in order, each preceded by the runs it reads from that are not in the study.
    let mut order: Vec<&str> = vec![];
    let mut skipped: Vec<Value> = vec![];
    fn take<'a>(id: &'a str, by_id: &BTreeMap<&'a str, &'a Value>, order: &mut Vec<&'a str>, skipped: &mut Vec<Value>, wanted: bool) -> Result<()> {
        if order.contains(&id) {
            return Ok(());
        }
        let Some(rec) = by_id.get(id) else { bail!("run {id} is not in the journal") };
        let kind = rec["kind"].as_str().unwrap_or("");
        let why = if !rec["sweep"].is_null() {
            Some("a sweep's member: the sweep step makes it again")
        } else if !rec["calibration"].is_null() {
            Some("a calibration's trial")
        } else if !matches!(kind, "run" | "sweep" | "import") {
            Some("not a run, a sweep or an import")
        } else if rec["status"] != "ok" {
            Some("it did not finish ok")
        } else {
            None
        };
        if let Some(why) = why {
            if !wanted {
                bail!("a step reads from run {id}, which cannot go in a recipe: {why}");
            }
            skipped.push(json!({"run": id, "why": why}));
            return Ok(());
        }
        let written = as_written(rec);
        for dep in deps(&written) {
            if let Some((dep_id, _)) = by_id.get_key_value(dep.as_str()) {
                take(*dep_id, by_id, order, skipped, false).with_context(|| format!("run {id}"))?;
            } else if written.to_string().contains(&format!("\"@{dep}")) {
                bail!("run {id} reads from {dep}, which is not in the journal");
            }
            // Otherwise it was a word that only looks like a run id.
        }
        order.push(id);
        Ok(())
    }
    for id in study["runs"].as_array().into_iter().flatten().filter_map(|r| r.as_str()) {
        let Some((id, _)) = by_id.get_key_value(id) else { bail!("run {id} of the study is not in the journal") };
        take(*id, &by_id, &mut order, &mut skipped, true)?;
    }
    if order.is_empty() {
        bail!("study {name:?} has no finished run, sweep or import to put in a recipe");
    }

    // Step ids: the instrument's name, numbered when it runs more than once.
    let mut ids: BTreeMap<&str, String> = BTreeMap::new();
    let mut seen: BTreeMap<String, usize> = BTreeMap::new();
    for id in &order {
        let rec = by_id[id];
        let base = match rec["kind"].as_str().unwrap_or("") {
            "sweep" => format!("sweep_{}", rec["of"].as_str().unwrap_or("runs")),
            "import" => "files".to_string(),
            _ => rec["instrument"].as_str().unwrap_or("step").to_string(),
        };
        let k = seen.entry(base.clone()).or_insert(0);
        *k += 1;
        ids.insert(id, if *k == 1 { base } else { format!("{base}_{k}") });
    }
    let renames: BTreeMap<String, String> = ids.iter().map(|(run, step)| (run.to_string(), step.clone())).collect();

    let files_dir = sibling(file);
    let mut steps = vec![];
    let mut versions = Map::new();
    for id in &order {
        let rec = by_id[id];
        let mut step = json!({"id": ids[id]});
        if let Some(t) = rec["present"]["title"].as_str().filter(|t| !t.is_empty()) {
            step["title"] = json!(t);
        }
        match rec["kind"].as_str().unwrap_or("") {
            "import" => {
                let mut names = vec![];
                for (fname, hash) in rec["files"].as_object().into_iter().flatten() {
                    fs::create_dir_all(&files_dir)?;
                    fs::copy(lab.object(hash.as_str().unwrap_or("")), files_dir.join(fname)).with_context(|| format!("the lab no longer holds {fname} of {id}"))?;
                    names.push(fname.clone());
                }
                step["import"] = json!({"files": names, "note": rec["inputs"]["note"]});
            }
            "sweep" => {
                let mut spec = to_steps(&as_written(rec), &renames);
                if let Some(o) = spec.as_object_mut() {
                    // Where the runs go and how many at once are this lab's business, not the recipe's.
                    o.remove("study");
                    o.remove("jobs");
                }
                versions.insert(rec["of"].as_str().unwrap_or("").to_string(), version_of(lab, rec["of"].as_str().unwrap_or("")));
                step["sweep"] = spec;
                // A sweep's statistics are held to the swept instrument's tolerance; its bands name
                // the instrument's own readings, not statistics of them.
                let swept = instrument::find(&lab.instruments, rec["of"].as_str().unwrap_or("")).map(|i| Rule::plain(Rule::of(&i.manifest).rel_tol)).unwrap_or_else(|_| Rule::plain(0.0));
                step["readings"] = readings(&rec["values"], &swept);
            }
            _ => {
                let inst = rec["instrument"].as_str().unwrap_or("");
                versions.insert(inst.to_string(), rec["version"].clone());
                step["instrument"] = json!(inst);
                step["inputs"] = to_steps(&as_written(rec), &renames);
                let rule = instrument::find(&lab.instruments, inst).map(|i| Rule::of(&i.manifest)).unwrap_or_else(|_| Rule::plain(0.0));
                step["readings"] = readings(&rec["values"], &rule);
            }
        }
        steps.push(step);
    }
    let recipe = json!({
        "format": FORMAT, "name": name, "note": study["note"],
        "made": {"kernel": env!("CARGO_PKG_VERSION"), "platform": format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH), "date": date(crate::lab::now())},
        "instruments": versions, "steps": steps,
    });
    if let Some(dir) = file.parent().filter(|d| !d.as_os_str().is_empty()) {
        fs::create_dir_all(dir)?;
    }
    fs::write(file, serde_json::to_string_pretty(&recipe)? + "\n").with_context(|| format!("cannot write {}", file.display()))?;
    // What stayed behind, by reason: a study's sweep members alone can be hundreds of runs.
    let mut left: Vec<(String, usize)> = vec![];
    for sk in &skipped {
        let why = sk["why"].as_str().unwrap_or("").to_string();
        match left.iter_mut().find(|(w, _)| *w == why) {
            Some(x) => x.1 += 1,
            None => left.push((why, 1)),
        }
    }
    let skipped: Vec<Value> = left.into_iter().map(|(why, runs)| json!({"runs": runs, "why": why})).collect();
    Ok(json!({"saved": file.to_string_lossy(), "study": name, "steps": steps.len(), "left_out": skipped,
              "files": if files_dir.is_dir() { json!(files_dir.to_string_lossy()) } else { Value::Null }}))
}

/// A run's inputs as its author wrote them. The journal keeps the numbers a reference resolved
/// to in `inputs` and the reference itself in `refs`; a recipe wants the reference back, so that
/// another lab's step reads from that lab's own earlier step.
fn as_written(rec: &Value) -> Value {
    let mut inputs = rec["inputs"].clone();
    for r in rec["refs"].as_array().into_iter().flatten() {
        if let (Some(path), Some(reference)) = (r["input"].as_str(), r["ref"].as_str()) {
            let _ = sweep::set_path(&mut inputs, path.trim_start_matches('.'), json!(reference));
        }
    }
    inputs
}

/// `harvester.json` -> `harvester.files`, where a recipe's imported files live.
fn sibling(file: &Path) -> PathBuf {
    let stem = file.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "recipe".into());
    file.with_file_name(format!("{stem}.files"))
}

fn version_of(lab: &Lab, inst: &str) -> Value {
    instrument::find(&lab.instruments, inst).map(|i| json!(i.version())).unwrap_or(Value::Null)
}

/// `2026-12-05` from Unix seconds.
fn date(t: f64) -> String {
    let z = (t as i64).div_euclid(86400) + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let (d, m) = (doy - (153 * mp + 2) / 5 + 1, if mp < 10 { mp + 3 } else { mp - 9 });
    format!("{:04}-{m:02}-{d:02}", yoe + era * 400 + if m <= 2 { 1 } else { 0 })
}

/// The runs (or steps) a value reads from: `"@r0003:x"`, `"@r0003/file.csv"`, an input that is
/// exactly a run id of the journal (a sweep's `"base_run"`, a drawing's `"source_run"`), and, in
/// a recipe, `{"$run": "step"}`.
fn deps(v: &Value) -> Vec<String> {
    let mut out = vec![];
    fn walk(v: &Value, out: &mut Vec<String>) {
        let name = match v {
            Value::String(s) => match s.strip_prefix('@') {
                Some(rest) => Some(rest.split([':', '/', ' ']).next().unwrap_or("").to_string()),
                None if is_run_id(s) => Some(s.clone()),
                None => None,
            },
            Value::Object(o) if o.len() == 1 && o.get("$run").is_some_and(|x| x.is_string()) => o["$run"].as_str().map(String::from),
            Value::Array(a) => {
                a.iter().for_each(|x| walk(x, out));
                None
            }
            Value::Object(o) => {
                o.values().for_each(|x| walk(x, out));
                None
            }
            _ => None,
        };
        if let Some(n) = name.filter(|n| !n.is_empty()) {
            if !out.contains(&n) {
                out.push(n);
            }
        }
    }
    walk(v, &mut out);
    out
}

/// `r0001`, `r12345`: what the lab calls a run.
fn is_run_id(s: &str) -> bool {
    s.len() >= 5 && s.starts_with('r') && s[1..].bytes().all(|b| b.is_ascii_digit())
}

/// Saving: every reference to a run of the recipe becomes a reference to its step. `"@r0003:x"`
/// becomes `"@cantilever:x"`; an input that is exactly a run id becomes `{"$run": "cantilever"}`.
fn to_steps(v: &Value, steps: &BTreeMap<String, String>) -> Value {
    match v {
        Value::String(s) => match s.strip_prefix('@') {
            Some(rest) => {
                let end = rest.find([':', '/', ' ']).unwrap_or(rest.len());
                match steps.get(&rest[..end]) {
                    Some(to) => json!(format!("@{to}{}", &rest[end..])),
                    None => v.clone(),
                }
            }
            None => match steps.get(s.as_str()).filter(|_| is_run_id(s)) {
                Some(step) => json!({"$run": step}),
                None => v.clone(),
            },
        },
        Value::Array(a) => Value::Array(a.iter().map(|x| to_steps(x, steps)).collect()),
        Value::Object(o) => Value::Object(o.iter().map(|(k, x)| (k.clone(), to_steps(x, steps))).collect()),
        _ => v.clone(),
    }
}

/// Running: every reference to a step becomes a reference to the run this lab just made for it.
fn to_runs(v: &Value, runs: &BTreeMap<String, String>) -> Value {
    match v {
        Value::String(s) => match s.strip_prefix('@') {
            Some(rest) => {
                let end = rest.find([':', '/', ' ']).unwrap_or(rest.len());
                match runs.get(&rest[..end]) {
                    Some(to) => json!(format!("@{to}{}", &rest[end..])),
                    None => v.clone(),
                }
            }
            None => v.clone(),
        },
        Value::Object(o) if o.len() == 1 && o.get("$run").is_some_and(|x| x.is_string()) => match runs.get(o["$run"].as_str().unwrap_or("")) {
            Some(run) => json!(run),
            None => v.clone(),
        },
        Value::Array(a) => Value::Array(a.iter().map(|x| to_runs(x, runs)).collect()),
        Value::Object(o) => Value::Object(o.iter().map(|(k, x)| (k.clone(), to_runs(x, runs))).collect()),
        _ => v.clone(),
    }
}

/// What another lab is asked to reproduce: every number up to three levels into the values, and
/// top-level words and yes/no answers, each held to the instrument's own agreement rule (the one
/// the registry holds households to): within its relative tolerance, or, for a reading its
/// author declared near zero, within that band of zero. A top-level reading is named by its key
/// (`power_uW`); a nested one by a JSON pointer (`/dynamics/mass_kg`,
/// `/stats/measures.p_store/max`), so a key with a dot in it stays one key. Anything listed under
/// a run id (a sweep's table of members) is left out: another lab's runs have other ids.
fn readings(values: &Value, rule: &Rule) -> Value {
    let mut found: Vec<(usize, String, Value)> = vec![];
    fn walk(v: &Value, path: &[&str], rule: &Rule, out: &mut Vec<(usize, String, Value)>) {
        let depth = path.len();
        let name = || if depth == 1 { path[0].to_string() } else { path.iter().map(|p| format!("/{}", p.replace('~', "~0").replace('/', "~1"))).collect() };
        match v {
            Value::Number(n) => {
                if let Some(x) = n.as_f64().filter(|x| x.is_finite()) {
                    let e = match (rule.band(path).filter(|b| x.abs() <= *b), rule.abs_tol(path)) {
                        (Some(band), _) => json!({"min": -band, "max": band}),
                        (None, Some(tol)) => json!({"value": n, "rel_tol": rule.tolerance(path), "abs_tol": tol}),
                        (None, None) => json!({"value": n, "rel_tol": rule.tolerance(path)}),
                    };
                    out.push((depth, name(), e));
                }
            }
            Value::Bool(_) if depth == 1 => out.push((depth, name(), json!({"equals": v}))),
            Value::String(s) if depth == 1 && s.len() <= 40 && !is_run_id(s) => out.push((depth, name(), json!({"equals": v}))),
            // An object that names a run (a drawing's "source": which run it was made from, and
            // when) describes that run in this lab; it holds nothing another lab could reproduce.
            Value::Object(o) if depth >= 1 && o.values().any(|x| x.as_str().is_some_and(is_run_id)) => {}
            Value::Object(o) if depth < 3 => {
                for (k, x) in o {
                    if !is_run_id(k) && !(depth == 0 && k.starts_with('/')) {
                        let mut deeper = path.to_vec();
                        deeper.push(k);
                        walk(x, &deeper, rule, out);
                    }
                }
            }
            _ => {}
        }
    }
    walk(values, &[], rule, &mut found);
    found.sort_by(|a, b| (a.0, &a.1).cmp(&(b.0, &b.1)));
    found.truncate(MAX_READINGS);
    Value::Object(found.into_iter().map(|(_, k, e)| (k, e)).collect())
}

/// A reading by its name in a recipe: a top-level key, or a JSON pointer when it starts with `/`.
fn reading<'a>(values: &'a Value, name: &str) -> Option<&'a Value> {
    if name.starts_with('/') { values.pointer(name) } else { values.get(name) }
}

// ---------------------------------------------------------------- running

pub struct Options {
    /// The study the runs go into (default: the recipe's name).
    pub study: Option<String>,
    /// Admit the instruments the recipe needs that are not admitted here, before running.
    pub admit: bool,
}

/// Run a recipe in this lab. Every step is an ordinary journalled run; the answer says, step by
/// step, which readings agree with the recipe's and which differ.
pub fn run(lab: &Lab, recipe: &Value, files_dir: &Path, opt: &Options) -> Result<Value> {
    if recipe["format"] != FORMAT {
        bail!("this is not a recipe this Invntr reads: its \"format\" is {}, not {FORMAT:?}", recipe["format"]);
    }
    let steps = recipe["steps"].as_array().filter(|s| !s.is_empty()).context("the recipe has no steps")?;
    let step_ids: Vec<&str> = steps.iter().map(|s| s["id"].as_str().unwrap_or("")).collect();
    for (k, id) in step_ids.iter().enumerate() {
        if id.is_empty() || step_ids[..k].contains(id) {
            bail!("step {}: every step needs its own \"id\"", k + 1);
        }
    }
    // Every instrument a step names, under either key: a step carrying both "instrument" and
    // "sweep" runs the sweep's, and the allowlist must see that name too.
    let needed: Vec<String> = steps.iter().flat_map(|s| [s["instrument"].as_str(), s["sweep"]["instrument"].as_str()]).flatten().map(String::from).fold(vec![], |mut v, n| {
        if !v.contains(&n) {
            v.push(n);
        }
        v
    });
    // The session's allowlist: a recipe runs whole or not at all, so a step outside it stops the
    // recipe before its first step, not halfway through.
    for name in &needed {
        lab.may(name, "run in a recipe step")?;
    }
    let mut admitted_now = vec![];
    if opt.admit {
        for name in &needed {
            let _ = crate::shelf::materialize_if_missing(lab, name)?;
            if let Ok(inst) = instrument::find(&lab.instruments, name) {
                if usable(lab, &inst).is_err() {
                    let r = run::admit(lab, &inst).unwrap_or_else(|e| json!({"instrument": name, "admitted": false, "error": format!("{e:#}")}));
                    admitted_now.push(json!({"instrument": name, "admitted": r["admitted"], "error": r["error"]}));
                }
            }
        }
    }

    let study = opt.study.clone().unwrap_or_else(|| recipe["name"].as_str().unwrap_or("recipe").to_string());
    let mut runs: BTreeMap<String, String> = BTreeMap::new();
    let mut unavailable: BTreeMap<String, String> = BTreeMap::new();
    let mut out = vec![];
    let (mut agree, mut differ, mut skipped, mut failed) = (0, 0, 0, 0);
    for step in steps {
        let id = step["id"].as_str().unwrap_or("");
        let mut rep = json!({"id": id});
        if let Some(t) = step["title"].as_str() {
            rep["title"] = json!(t);
        }
        let reads = if step["sweep"].is_object() { &step["sweep"] } else { &step["inputs"] };
        if let Some(dep) = deps(reads).into_iter().find(|d| unavailable.contains_key(d)) {
            let why = format!("it needs step {dep}, which did not run here");
            unavailable.insert(id.into(), why.clone());
            rep["status"] = json!("skipped");
            rep["why"] = json!(why);
            skipped += 1;
            out.push(rep);
            continue;
        }
        let rec = if step["import"].is_object() {
            let names: Vec<&str> = step["import"]["files"].as_array().into_iter().flatten().filter_map(|f| f.as_str()).collect();
            // The recipe names files inside its own folder: a plain relative name, no `..`, no root.
            // (Only the names are checked: the folder itself may be given as `../x/recipe.files`.)
            let outside = |f: &str| Path::new(f).components().any(|c| !matches!(c, std::path::Component::Normal(_)));
            let paths: Vec<PathBuf> = names.iter().map(|f| files_dir.join(f)).collect();
            match names.iter().zip(&paths).find(|(f, p)| outside(f) || !p.is_file()) {
                Some((f, p)) if outside(f) => Err(format!("the recipe names a file outside its folder: {f} ({})", p.display())),
                Some((_, p)) => Err(format!("the recipe's file {} is not beside it", p.display())),
                None => run::import(lab, &paths, step["import"]["note"].as_str().unwrap_or("")).map_err(|e| format!("{e:#}")),
            }
        } else {
            let name = if step["sweep"].is_object() { step["sweep"]["instrument"].as_str() } else { step["instrument"].as_str() }.unwrap_or("");
            match instrument::find(&lab.instruments, name) {
                Err(_) => Err(format!("this lab has no instrument called {name}")),
                Ok(inst) => usable(lab, &inst).and_then(|()| {
                    if step["sweep"].is_object() {
                        sweep::sweep(lab, &to_runs(&step["sweep"], &runs), false).map_err(|e| format!("{e:#}"))
                    } else {
                        run::execute(lab, &inst, &to_runs(&step["inputs"], &runs), Plan::default()).map_err(|e| format!("{e:#}"))
                    }
                }),
            }
        };
        let rec = match rec {
            Ok(r) => r,
            Err(why) => {
                unavailable.insert(id.into(), why.clone());
                rep["status"] = json!("skipped");
                rep["why"] = json!(why);
                skipped += 1;
                out.push(rep);
                continue;
            }
        };
        let run_id = rec["id"].as_str().unwrap_or("").to_string();
        rep["run"] = json!(run_id);
        lab.add_to_study(&study, &[run_id.clone()], recipe["note"].as_str().filter(|n| !n.is_empty()))?;
        if rec["status"] != "ok" {
            unavailable.insert(id.into(), "it did not finish".into());
            rep["status"] = json!("failed");
            rep["error"] = rec["error"].clone();
            rep["hint"] = rec["hint"].clone();
            failed += 1;
            out.push(rep);
            continue;
        }
        runs.insert(id.into(), run_id);
        let mut differences = vec![];
        let mut checked = 0;
        for (key, expect) in step["readings"].as_object().into_iter().flatten() {
            checked += 1;
            let got = reading(&rec["values"], key).cloned().unwrap_or(Value::Null);
            if !run::check(&got, expect) {
                differences.push(json!({"reading": key, "here": got, "recipe": expect.get("value").or(expect.get("equals"))}));
            }
        }
        rep["readings_checked"] = json!(checked);
        if differences.is_empty() {
            rep["status"] = json!("agrees");
            agree += 1;
        } else {
            rep["status"] = json!("differs");
            rep["differences"] = json!(differences);
            differ += 1;
        }
        let name = step["instrument"].as_str().or(step["sweep"]["instrument"].as_str()).unwrap_or("");
        let (made_with, here) = (&recipe["instruments"][name], version_of(lab, name));
        if !made_with.is_null() && made_with != &here {
            rep["version_note"] = json!(format!("the recipe was made with {name} {}; this lab has {}", made_with.as_str().unwrap_or("?"), here.as_str().unwrap_or("?")));
        }
        out.push(rep);
    }
    let verdict = match (differ, failed, skipped) {
        (0, 0, 0) => "every step ran here and every reading agrees with the recipe".to_string(),
        (0, 0, s) => format!("every step that ran here agrees with the recipe; {s} did not run (see why)"),
        (d, f, _) => format!("{d} step{} differ{} from the recipe and {f} failed", if d == 1 { "" } else { "s" }, if d == 1 { "s" } else { "" }),
    };
    let mut answer = json!({"recipe": recipe["name"], "study": study, "steps": out, "verdict": verdict,
        "summary": {"steps": steps.len(), "agree": agree, "differ": differ, "failed": failed, "skipped": skipped}});
    if !admitted_now.is_empty() {
        answer["admitted_first"] = json!(admitted_now);
    }
    Ok(answer)
}

/// Run the recipe in `file`.
pub fn run_file(lab: &Lab, file: &Path, opt: &Options) -> Result<Value> {
    let text = fs::read_to_string(file).with_context(|| format!("cannot read {}", file.display()))?;
    let recipe: Value = serde_json::from_str(&text).with_context(|| format!("{} is not JSON", file.display()))?;
    run(lab, &recipe, &sibling(file), opt)
}

/// Whether this lab may run the instrument now; if not, why (never admitted, changed since, or
/// its program is not built on this machine).
fn usable(lab: &Lab, inst: &instrument::Instrument) -> std::result::Result<(), String> {
    let name = &inst.name;
    // Unbuilt first: its error says how to build it, whatever the register holds.
    let hash = inst.hash().map_err(|e| format!("{e:#}"))?;
    match lab.register().map_err(|e| format!("{e:#}"))?.judge(name, Ok(&hash)) {
        Admission::Admitted => Ok(()),
        Admission::Changed { .. } | Admission::Unhashable(_) => Err(format!("{name} changed since it was admitted in this lab (invntr admit {name})")),
        Admission::NotAdmitted => Err(format!("{name} is not admitted in this lab (invntr admit {name})")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn references_are_renamed_both_ways_and_nothing_else() {
        let steps: BTreeMap<String, String> = [("r0003".to_string(), "cantilever".to_string())].into();
        let v = json!({"mass_kg": "@r0003:dynamics.mass_kg", "curve": "@r0003/curve.csv", "x": "@r0003:x as m", "other": "@r0009:y", "base_run": "r0003",
                       "word": "cantilever", "n": 3, "list": ["@r0003:a"], "unknown_run": "r0777"});
        let w = to_steps(&v, &steps);
        assert_eq!(w, json!({"mass_kg": "@cantilever:dynamics.mass_kg", "curve": "@cantilever/curve.csv", "x": "@cantilever:x as m", "other": "@r0009:y",
                             "base_run": {"$run": "cantilever"}, "word": "cantilever", "n": 3, "list": ["@cantilever:a"], "unknown_run": "r0777"}));
        let runs: BTreeMap<String, String> = [("cantilever".to_string(), "r0041".to_string())].into();
        let back = to_runs(&w, &runs);
        assert_eq!(back["mass_kg"], "@r0041:dynamics.mass_kg");
        assert_eq!(back["base_run"], "r0041");
        // A word that happens to be a step's name is an ordinary input, never a reference.
        assert_eq!(back["word"], "cantilever");
        assert_eq!(deps(&v), vec!["r0003", "r0009", "r0777"]);
        assert_eq!(deps(&w), vec!["cantilever", "r0009", "r0777"]);
    }

    #[test]
    fn a_runs_references_come_back_as_written() {
        let rec = json!({"inputs": {"mass_kg": 0.0176, "params": {"Cp": 1e-8, "f": 24.667}, "list": [1.0, 2.0], "file": "@r0002/m.json"},
                         "refs": [{"input": "mass_kg", "ref": "@r0003:dynamics.mass_kg", "run": "r0003"}, {"input": "params.Cp", "ref": "@r0003:capacitance_F", "run": "r0003"},
                                  {"input": "list.1", "ref": "@r0004:x as m", "run": "r0004"}, {"input": "file", "ref": "@r0002/m.json", "run": "r0002"}]});
        assert_eq!(as_written(&rec), json!({"mass_kg": "@r0003:dynamics.mass_kg", "params": {"Cp": "@r0003:capacitance_F", "f": 24.667}, "list": [1.0, "@r0004:x as m"], "file": "@r0002/m.json"}));
    }

    #[test]
    fn readings_are_numbers_to_three_levels_and_top_level_words() {
        let v = json!({"power_uW": 222.3, "ok": true, "shape": "mode", "zero": 0.0, "dynamics": {"mass_kg": 0.0176, "deep": {"a": {"too_deep": 1.0}, "b": 2.0}},
                       "long": "x".repeat(50), "list": [1, 2, 3], "nested": {"word": "skipped"}, "base": "r0041",
                       "stats": {"measures.p_store": {"max": 1.38e-4}}, "table": {"r0269": {"n": 1}, "r0270": {"n": 2}},
                       "source": {"run": "r0302", "time": 1796458366.2, "sheets": 9}});
        let r = readings(&v, &Rule::of(&json!({"replay_rel_tol": 1e-6, "agreement": {"near_zero": {"zero": 1e-9, "dynamics.mass_kg": 1e-9}}})));
        assert_eq!(r["power_uW"], json!({"value": 222.3, "rel_tol": 1e-6}));
        // A reading its author declared near zero is asked to be within that band, not to match digits;
        // a declared reading that is not near zero here is held to the relative rule like any other.
        assert_eq!(r["zero"], json!({"min": -1e-9, "max": 1e-9}));
        assert_eq!(r["/dynamics/mass_kg"], json!({"value": 0.0176, "rel_tol": 1e-6}));
        assert_eq!(r["ok"], json!({"equals": true}));
        assert_eq!(r["shape"], json!({"equals": "mode"}));
        assert_eq!(r["/dynamics/mass_kg"]["value"], 0.0176);
        assert_eq!(r["/dynamics/deep/b"]["value"], 2.0);
        // A key with a dot in it is one key, and the reading is found again by its name.
        assert_eq!(r["/stats/measures.p_store/max"]["value"], 1.38e-4);
        assert_eq!(reading(&v, "/stats/measures.p_store/max"), Some(&json!(1.38e-4)));
        assert_eq!(reading(&v, "power_uW"), Some(&json!(222.3)));
        // Nothing listed under a run id, no run id as a word: another lab's runs have other ids.
        assert!(r.as_object().unwrap().keys().all(|k| !k.contains("r0269") && !k.contains("r0270")), "{r}");
        for absent in ["/dynamics/deep/a/too_deep", "long", "list", "/nested/word", "base", "/source/time", "/source/sheets"] {
            assert!(r.get(absent).is_none(), "{absent}");
        }
    }
}
