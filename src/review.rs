//! `invntr review <study>`: a blind second agent attacks a study's claims with the Bench's own
//! instruments, and the kernel checks what it says.
//!
//! 1. **The packet** is built from the lab alone: the study's note (the requirement), its claims,
//!    and its runs as facts (instrument, version, inputs, key readings, references, sweeps with what
//!    they varied and their criteria). Never the designer's prose: no README or notes files, no run
//!    logs, no import notes, no earlier reviews.
//! 2. **The reviewer** is a separate process: by default `claude -p` with every built-in tool off
//!    (`--tools ""`, `--restricted`), only the Bench's MCP server (`--mcp-config`,
//!    `--strict-mcp-config`), the user's settings, plugins and hooks not loaded, in a fresh folder
//!    outside any repository. `--reviewer=CMD` replaces the whole command (a scripted reviewer, another
//!    provider); it gets the prompt on stdin and the MCP config, packet and prompt paths in
//!    `BENCH_REVIEW_MCP_CONFIG`, `BENCH_REVIEW_PACKET`, `BENCH_REVIEW_PROMPT`.
//! 3. **The MCP server it is given** (`invntr mcp --review=<session.json>`) is the only enforcement
//!    point, whatever the reviewer is: it lists and serves only read tools, the allowed instruments,
//!    sweeps and replays; it refuses run N+1 past `--max-runs` (a sweep counts its members, counted
//!    before it starts) and any run once `--max-minutes` of instrument time are used, journalling
//!    each refusal; every run it makes goes into a new study "Review of <study> (<date>)". The budget
//!    is read from the journal on every call, never from the process's memory.
//! 4. **The Attack Report** (JSON, the reviewer's last output) is checked like any other claim on
//!    the lab: every run id must exist, have finished, and belong to the review study or the
//!    reviewed study; every quoted reading must match the journal within 1 % (relative); a verdict
//!    that cites no run or no number the journal holds is `unsupported`; claims it leaves out are
//!    `not_tested` (set by the kernel); claim ids it invents are flagged. Stored as a `review` record
//!    in the reviewed study (not listed in `studies.json`), with the packet's hash, the command and
//!    model, budget used, duration, the raw report and the checked report.

use crate::claim::{self, lookup};
use crate::instrument;
use crate::lab::{now, Lab};
use crate::mcp;
use crate::run;
use crate::units;
use anyhow::{bail, Context, Result};
use serde_json::{json, Map, Value};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

pub const USAGE: &str = "invntr review <study> [--model=opus] [--reviewer=CMD] [--max-runs=40] [--max-minutes=30] [--timeout-minutes=90] [--instruments=a,b|all] [--max-usd=X]";

/// A quoted reading matches the journal when within this share of it.
pub const VALUE_TOL: f64 = 0.01;

// ---------------------------------------------------------------------------------------------
// The session the reviewer's MCP server enforces.

#[derive(Clone, Debug)]
pub struct Session {
    pub review: String,
    pub study: String,
    pub review_study: String,
    pub max_runs: usize,
    pub max_minutes: f64,
    pub instruments: Vec<String>,
}

impl Session {
    pub fn load(path: &Path) -> Result<Session> {
        let v: Value = serde_json::from_str(&std::fs::read_to_string(path).with_context(|| format!("cannot read the review session {}", path.display()))?)?;
        Ok(Session {
            review: v["review"].as_str().context("session: review")?.into(),
            study: v["study"].as_str().context("session: study")?.into(),
            review_study: v["review_study"].as_str().context("session: review_study")?.into(),
            max_runs: v["max_runs"].as_u64().context("session: max_runs")? as usize,
            max_minutes: v["max_minutes"].as_f64().context("session: max_minutes")?,
            instruments: v["instruments"].as_array().into_iter().flatten().filter_map(|x| x.as_str().map(String::from)).collect(),
        })
    }
    fn to_json(&self) -> Value {
        json!({"review": self.review, "study": self.study, "review_study": self.review_study, "max_runs": self.max_runs,
            "max_minutes": self.max_minutes, "instruments": self.instruments})
    }
}

/// Tools a reviewer may call besides `run_<allowed instrument>`.
pub const READ_TOOLS: &[&str] = &["invntr_instruments", "invntr_journal", "invntr_show", "invntr_file", "invntr_stale", "invntr_claims", "invntr_budget"];
pub const RUN_TOOLS: &[&str] = &["invntr_sweep", "invntr_replay"];

pub fn allowed(s: &Session, tool: &str) -> bool {
    match tool.strip_prefix("run_") {
        Some(i) => s.instruments.iter().any(|x| x == i),
        None => READ_TOOLS.contains(&tool) || RUN_TOOLS.contains(&tool),
    }
}

pub const INSTRUCTIONS: &str = "You are connected to the Invntr lab as a blind reviewer. You can read the lab's journal (invntr_journal, invntr_show, invntr_file), \
list instruments (invntr_instruments), and make runs (run_<instrument>), sweeps (invntr_sweep) and replays (invntr_replay). Every run is journalled and goes into \
the review's own study. The lab enforces your budget: runs (a sweep counts each member) and minutes of instrument time; invntr_budget says what is left, and a \
call past it is refused with the reason. Chain runs with \"@<run id>:<reading>\" (units are checked; \"as <unit>\" converts) and files with \"@<run id>/<file>\". \
The designer's notes, run logs and earlier reviews are not available to you.";

pub const BUDGET_TOOL: &str = "invntr_budget";

/// Every run id of a study (members included).
fn study_runs(lab: &Lab, name: &str) -> Result<Vec<String>> {
    Ok(lab.studies()?.iter().find(|s| s["name"] == name).and_then(|s| s["runs"].as_array().cloned()).unwrap_or_default()
        .iter().filter_map(|x| x.as_str().map(String::from)).collect())
}

/// What the review has used, from the journal: runs and replays of the review study that reached
/// their instrument (ok or failed; refused and invalid ones never ran), and their instrument time.
pub fn budget(lab: &Lab, s: &Session) -> Result<Value> {
    let ids: HashSet<String> = study_runs(lab, &s.review_study)?.into_iter().collect();
    let (mut runs, mut secs, mut refused, mut invalid) = (0usize, 0f64, 0usize, 0usize);
    for r in lab.journal()? {
        let Some(id) = r["id"].as_str() else { continue };
        if !ids.contains(id) {
            continue;
        }
        match (r["kind"].as_str(), r["status"].as_str()) {
            (Some("run") | Some("replay"), Some("ok") | Some("failed")) => {
                runs += 1;
                secs += r["duration_s"].as_f64().unwrap_or(0.0);
            }
            (_, Some("refused")) => refused += 1,
            (Some("run") | Some("replay"), Some("invalid")) => invalid += 1,
            _ => {}
        }
    }
    let minutes = secs / 60.0;
    Ok(json!({"review_study": s.review_study, "max_runs": s.max_runs, "runs_used": runs, "runs_left": s.max_runs.saturating_sub(runs),
        "max_minutes": s.max_minutes, "minutes_used": (minutes * 1000.0).round() / 1000.0, "minutes_left": ((s.max_minutes - minutes).max(0.0) * 1000.0).round() / 1000.0,
        "refused_calls": refused, "invalid_runs": invalid,
        "counting": "a run or replay that reached its instrument counts once (a sweep: each member); minutes are the members' own instrument time"}))
}

/// The members a sweep spec will run, counted the way `sweep::plan` lays them out (grid
/// combinations times draws per point), before anything starts.
pub fn sweep_members(spec: &Value) -> usize {
    let combos: usize = spec["grid"].as_object().into_iter().flatten().map(|(_, g)| match g {
        Value::Array(a) => a.len(),
        g => g["n"].as_u64().unwrap_or(1) as usize,
    }).product();
    let random = spec["random"].as_object().is_some_and(|m| !m.is_empty());
    let grid = spec["grid"].as_object().is_some_and(|m| !m.is_empty());
    if !random && !grid {
        return 0;
    }
    combos * spec["count"].as_u64().map(|c| c as usize).unwrap_or(1)
}

/// A call the review's budget or rules refuse, journalled like any refused run and put in the
/// review study.
/// `limit` is what turned the call away, for the MCP next step and the telemetry: "review_scope"
/// (outside what the review may use) or "review_budget" (past its runs or minutes).
fn refuse(lab: &Lab, s: &Session, kind: &str, inst: &str, args: &Value, msg: String, limit: &str) -> Result<mcp::Reply> {
    let id = lab.next_id()?;
    let mut rec = json!({"id": id, "kind": kind, "time": now(), "instrument": inst, "inputs": args, "status": "refused", "error": msg,
        "hint": "invntr_budget shows what the review has left", "review": s.review});
    if kind == "sweep" {
        rec["instrument"] = json!("sweep");
        rec["of"] = json!(inst);
    }
    if kind == "replay" {
        rec["parent"] = args["run"].clone();
    }
    rec["refs"] = json!(run::references(args));
    lab.append(&rec)?;
    lab.add_to_study(&s.review_study, &[id.clone()], None)?;
    Ok((json!({"run": id, "kind": kind, "status": "refused", "refusal": limit, "error": msg, "budget": budget(lab, s)?}), vec![], true))
}

/// Strips what a blind reviewer must not see from a record: an import's note and source paths.
fn redact(mut r: Value) -> Value {
    if r["kind"] == "import" {
        if r["inputs"]["note"].is_string() {
            r["inputs"]["note"] = json!("(hidden from the reviewer: a note written by a person)");
        }
        if let Some(src) = r["inputs"]["sources"].as_object() {
            let names: Map<String, Value> = src.keys().map(|k| (k.clone(), json!("(path hidden)"))).collect();
            r["inputs"]["sources"] = Value::Object(names);
        }
    }
    r
}

/// Runs of other reviews (their studies), hidden from this reviewer like the reviews themselves:
/// a second reviewer must not start from the first one's attacks.
fn hidden_runs(lab: &Lab, s: &Session) -> Result<HashSet<String>> {
    let mut names: HashSet<String> = lab.journal()?.iter().filter(|r| r["kind"] == "review" && r["id"] != s.review.as_str())
        .filter_map(|r| r["review_study"].as_str().map(String::from)).collect();
    let studies = lab.studies()?;
    names.extend(studies.iter().filter_map(|x| x["name"].as_str()).filter(|n| n.starts_with("Review of ")).map(String::from));
    names.remove(&s.review_study);
    Ok(studies.iter().filter(|x| x["name"].as_str().is_some_and(|n| names.contains(n)))
        .flat_map(|x| x["runs"].as_array().cloned().unwrap_or_default()).filter_map(|x| x.as_str().map(String::from)).collect())
}

/// Why a reviewer may not read or use `id`, if it may not.
fn off_limits(lab: &Lab, s: &Session, id: &str) -> Result<Option<String>> {
    let Ok(r) = lab.find_run(id) else { return Ok(None) };
    Ok(match r["kind"].as_str() {
        Some("review") => Some(format!("{id} is an earlier review: it is hidden from a blind reviewer")),
        Some("import") => Some(format!("{id} is files a person brought into the lab: not part of a blind review")),
        Some("claim") => Some(format!("{id} is a claim record, not a run: use the run it is tied to")),
        _ if hidden_runs(lab, s)?.contains(id) => Some(format!("{id} is a run of another review: hidden from a blind reviewer")),
        _ => None,
    })
}

/// The review-mode MCP dispatch: the allow-list, the budget, redaction, and the review study.
pub fn dispatch(lab: &Lab, s: &Session, name: &str, args: &Value) -> Result<mcp::Reply> {
    if let Some(inst) = name.strip_prefix("run_") {
        if !allowed(s, name) {
            return refuse(lab, s, "run", inst, args, format!("{inst} is not one of the instruments this review may use ({})", s.instruments.join(", ")), "review_scope");
        }
        return spend(lab, s, name, inst, "run", 1, args);
    }
    if !allowed(s, name) {
        return Err(crate::refusal::Refusal::new(crate::refusal::Reason::ReviewScope, name, format!("{name} is not available to a blind reviewer: it reads or writes outside the journal, changes the lab's admissions or studies, or reveals the designer's notes. The tools you have are listed by tools/list")));
    }
    match name {
        BUDGET_TOOL => Ok((budget(lab, s)?, vec![], false)),
        "invntr_sweep" => {
            let inst = args["instrument"].as_str().unwrap_or("").to_string();
            if !s.instruments.contains(&inst) {
                return refuse(lab, s, "sweep", &inst, args, format!("{inst:?} is not one of the instruments this review may use ({})", s.instruments.join(", ")), "review_scope");
            }
            let mut spec = args.clone();
            spec["study"] = json!(s.review_study);
            spec["jobs"] = json!(spec["jobs"].as_u64().unwrap_or(4).clamp(1, 8));
            let n = sweep_members(&spec);
            spend(lab, s, name, &inst, "sweep", n, &spec)
        }
        "invntr_replay" => {
            let id = crate::refusal::need_str(args, "run")?;
            let orig = lab.find_run(id)?;
            let inst = orig["instrument"].as_str().unwrap_or("").to_string();
            if !s.instruments.contains(&inst) {
                return refuse(lab, s, "replay", &inst, args, format!("{id} is a run of {inst}, which is not one of the instruments this review may use"), "review_scope");
            }
            spend(lab, s, name, &inst, "replay", 1, args)
        }
        "invntr_file" => {
            let rid = crate::refusal::need_str(args, "run")?;
            let file = crate::refusal::need_str(args, "file")?;
            if file == "log" {
                return Err(crate::refusal::Refusal::new(crate::refusal::Reason::ReviewScope, rid, "run logs are not part of a blind review: read a run's readings with invntr_show and its output files with invntr_file"));
            }
            lab.find_run(rid)?;
            if let Some(why) = off_limits(lab, s, rid)? {
                return Err(crate::refusal::Refusal::new(crate::refusal::Reason::ReviewScope, rid, format!("{why}; its files are not part of a blind review")));
            }
            mcp::dispatch(lab, name, args)
        }
        "invntr_show" => {
            let id = crate::refusal::need_str(args, "run")?;
            let rec = lab.find_run(id)?;
            if rec["kind"] == "review" || hidden_runs(lab, s)?.contains(id) {
                return Err(crate::refusal::Refusal::new(crate::refusal::Reason::ReviewScope, id, off_limits(lab, s, id)?.unwrap_or_default()));
            }
            Ok((redact(rec), vec![], false))
        }
        "invntr_journal" => {
            let n = args["last"].as_u64().unwrap_or(20) as usize;
            let hide = hidden_runs(lab, s)?;
            let j: Vec<Value> = lab.journal()?.into_iter().filter(|r| r["kind"] != "review" && !r["id"].as_str().is_some_and(|i| hide.contains(i)))
                .filter(|r| args["instrument"].as_str().is_none_or(|i| r["instrument"] == i)).collect();
            let start = j.len().saturating_sub(n);
            Ok((json!(j[start..].iter().map(|r| mcp::summary(&redact(r.clone()))).collect::<Vec<_>>()), vec![], false))
        }
        "invntr_instruments" => {
            let mut v = crate::list(lab)?;
            if let Some(a) = v["instruments"].as_array_mut() {
                a.retain(|i| i["name"].as_str().is_some_and(|n| s.instruments.iter().any(|x| x == n)));
            }
            Ok((mcp::only_instrument(v, args)?, vec![], false))
        }
        "invntr_claims" => {
            // The reviewed study's claims, without any earlier review's verdicts.
            let mut v = claim::list(lab, &s.study)?;
            if let Some(a) = v["claims"].as_array_mut() {
                for c in a.iter_mut() {
                    if let Some(o) = c.as_object_mut() {
                        o.remove("review");
                    }
                }
            }
            Ok((v, vec![], false))
        }
        _ => mcp::dispatch(lab, name, args),
    }
}

/// A call that runs instruments: checked against the budget first, put in the review study after.
fn spend(lab: &Lab, s: &Session, tool: &str, inst: &str, kind: &str, cost: usize, args: &Value) -> Result<mcp::Reply> {
    // Every run it names (references, a sweep's base run, a replay's original) must be one a
    // reviewer may use: no review, import or claim record, no run of another review.
    let mut named: Vec<String> = run::references(args).iter().filter_map(|r| r["run"].as_str().map(String::from)).collect();
    for k in ["base_run", "run"] {
        if let Some(x) = args[k].as_str() {
            named.push(x.to_string());
        }
    }
    for id in &named {
        if let Some(why) = off_limits(lab, s, id)? {
            return refuse(lab, s, kind, inst, args, why, "review_scope");
        }
    }
    let b = budget(lab, s)?;
    let used = b["runs_used"].as_u64().unwrap_or(0) as usize;
    let mins = b["minutes_used"].as_f64().unwrap_or(0.0);
    let what = if kind == "sweep" { format!("this sweep has {cost} member{}", if cost == 1 { "" } else { "s" }) } else { format!("this {kind}") };
    if cost > 0 && used + cost > s.max_runs {
        return refuse(lab, s, kind, inst, args, format!("over the review's budget of {} runs: {used} used, {} left, and {what} would make {}. Use fewer members or fewer runs", s.max_runs, s.max_runs.saturating_sub(used), used + cost), "review_budget");
    }
    if cost > 0 && mins >= s.max_minutes {
        return refuse(lab, s, kind, inst, args, format!("the review's {} minutes of instrument time are used ({mins:.2} min)", s.max_minutes), "review_budget");
    }
    if cost > 0 {
        if let Some((typ, _)) = run::typical_duration(&lab.journal()?, inst) {
            let est = typ * cost as f64 / 60.0;
            if mins + est > s.max_minutes {
                return refuse(lab, s, kind, inst, args, format!("{what} would take about {est:.1} minutes of instrument time ({inst} typically takes {typ:.1} s a run), and {:.1} of the review's {} minutes are left", s.max_minutes - mins, s.max_minutes), "review_budget");
            }
        }
    }
    let (v, images, err) = mcp::dispatch(lab, tool, args)?;
    let id = match kind {
        "replay" => v["replay"].as_str().map(String::from),
        _ => v["run"].as_str().map(String::from),
    };
    if let Some(id) = id {
        if kind != "sweep" {
            // A sweep puts itself and its members in the study it is given.
            lab.add_to_study(&s.review_study, &[id], None)?;
        }
    }
    Ok((v, images, err))
}

// ---------------------------------------------------------------------------------------------
// The packet: the study as facts, nothing else.

/// Long lists summarised, long text cut, deep objects folded: a packet the reviewer can read whole.
fn shorten(v: &Value, depth: usize) -> Value {
    match v {
        Value::Array(a) if a.len() > 12 && a.iter().all(Value::is_number) => {
            let xs: Vec<f64> = a.iter().filter_map(Value::as_f64).collect();
            json!({"list_of_numbers": a.len(), "min": xs.iter().cloned().fold(f64::INFINITY, f64::min), "max": xs.iter().cloned().fold(f64::NEG_INFINITY, f64::max)})
        }
        Value::Array(a) => {
            let mut out: Vec<Value> = a.iter().take(16).map(|x| shorten(x, depth + 1)).collect();
            if a.len() > 16 {
                out.push(json!(format!("... {} more items (invntr_show has them all)", a.len() - 16)));
            }
            Value::Array(out)
        }
        Value::Object(o) if depth >= 5 => json!(format!("{{... {} keys (invntr_show has them)}}", o.len())),
        Value::Object(o) => Value::Object(o.iter().map(|(k, x)| (k.clone(), shorten(x, depth + 1))).collect()),
        Value::String(s) if s.chars().count() > 400 => json!(format!("{}... ({} characters; invntr_show has it whole)", s.chars().take(400).collect::<String>(), s.chars().count())),
        _ => v.clone(),
    }
}

fn shortened_inputs(r: &Value, budget: usize) -> (Value, bool) {
    for depth in [0, 2, 3, 4] {
        let s = shorten(&r["inputs"], depth);
        if serde_json::to_string(&s).map(|t| t.len()).unwrap_or(0) <= budget {
            return (s, depth > 0);
        }
    }
    let keys: Vec<String> = r["inputs"].as_object().map(|o| o.keys().cloned().collect()).unwrap_or_default();
    (json!({"inputs_named": keys, "note": "too long for the packet: invntr_show gives every input"}), true)
}

/// Numbers and yes/no readings up to three levels down, lists of numbers summarised.
fn scalar_readings(values: &Value, limit: usize) -> Vec<(String, Value)> {
    fn walk(v: &Value, path: &mut Vec<String>, out: &mut Vec<(String, Value)>, limit: usize) {
        if out.len() >= limit || path.len() > 3 {
            return;
        }
        match v {
            Value::Number(_) | Value::Bool(_) => out.push((path.join("."), v.clone())),
            Value::Array(a) if !a.is_empty() && a.iter().all(Value::is_number) => {
                if a.len() <= 4 {
                    out.push((path.join("."), v.clone()));
                } else {
                    let xs: Vec<f64> = a.iter().filter_map(Value::as_f64).collect();
                    out.push((path.join("."), json!({"list_of_numbers": a.len(), "min": xs.iter().cloned().fold(f64::INFINITY, f64::min), "max": xs.iter().cloned().fold(f64::NEG_INFINITY, f64::max)})));
                }
            }
            Value::Object(o) => {
                for (k, x) in o {
                    if k == "table" || k == "scene" {
                        continue;
                    }
                    path.push(k.clone());
                    walk(x, path, out, limit);
                    path.pop();
                }
            }
            _ => {}
        }
    }
    let mut out = vec![];
    walk(values, &mut vec![], &mut out, limit);
    out
}

fn date(t: f64) -> String {
    crate::rfc3339(t)[..16].replace('T', " ") + " UTC"
}

fn run_facts(lab: &Lab, r: &Value, manifests: &HashMap<String, Value>) -> Value {
    let id = r["id"].as_str().unwrap_or("");
    let kind = r["kind"].as_str().unwrap_or("");
    if kind == "import" {
        let files: Vec<&String> = r["files"].as_object().map(|f| f.keys().collect()).unwrap_or_default();
        return json!({"id": id, "kind": "import", "files": files, "note": "files brought into the lab from disk; their note is left out"});
    }
    if r["status"] != "ok" {
        let e: String = r["error"].as_str().unwrap_or("").chars().take(300).collect();
        return json!({"id": id, "kind": kind, "instrument": if kind == "sweep" { r["of"].clone() } else { r["instrument"].clone() }, "status": r["status"], "error": e});
    }
    if kind == "sweep" {
        let v = &r["values"];
        let sp = &r["inputs"];
        let (base, cut) = shortened_inputs(&json!({"inputs": sp["base"]}), 3000);
        let members: Vec<&str> = r["members"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
        let stats: Map<String, Value> = v["stats"].as_object().into_iter().flatten().map(|(k, s)| {
            let mut o = Map::new();
            for f in ["count", "min", "p5", "p50", "mean", "p95", "max", "sd"] {
                if !s[f].is_null() {
                    o.insert(f.into(), s[f].clone());
                }
            }
            (k.clone(), Value::Object(o))
        }).collect();
        let mut f = json!({"id": id, "kind": "sweep", "of": r["of"], "version": r["swept_version"], "made": r["time"].as_f64().map(date),
            "base_run": sp["base_run"], "base": base, "grid": sp["grid"], "random": sp["random"], "count": sp["count"], "seed": sp["seed"],
            "collected": v["collected"], "members": v["members"], "completed": v["completed"], "failed": v["failed"],
            "first_member": members.first(), "last_member": members.last(), "stats": stats});
        if cut {
            f["base_shortened"] = json!(true);
        }
        if v["criterion"].is_object() {
            let c = &v["criterion"];
            f["criterion"] = json!({"within": c["within"], "meeting": c["meeting"], "judged": c["judged"], "fraction": c["fraction"], "fraction_ci95": c["fraction_ci95"]});
        }
        f["refs"] = r["refs"].clone();
        return f;
    }
    let inst = r["instrument"].as_str().unwrap_or("");
    let manifest = manifests.get(inst);
    let (inputs, cut) = shortened_inputs(r, 5000);
    let mut f = json!({"id": id, "kind": kind, "instrument": inst, "version": r["version"], "made": r["time"].as_f64().map(date), "duration_s": r["duration_s"], "inputs": inputs});
    if cut {
        f["inputs_shortened"] = json!(true);
    }
    if r["refs"].as_array().is_some_and(|a| !a.is_empty()) {
        f["refs"] = json!(r["refs"].as_array().unwrap().iter().map(|x| json!(format!("{} <- {}", x["input"].as_str().unwrap_or(""), x["ref"].as_str().unwrap_or("")))).collect::<Vec<_>>());
    }
    if let Some(sw) = r["sweep"].as_str() {
        f["member_of"] = json!(sw);
    }
    if let Some(p) = r["parent"].as_str() {
        f["replay_of"] = json!(p);
    }
    let p = manifest.map(|m| &m["present"]).filter(|p| p.is_object());
    if let Some(p) = p {
        if let Some((ok, head, warnings)) = crate::present::verdict(p, &r["values"]) {
            f["verdict"] = json!({"ok": ok, "says": head, "warnings": warnings});
        }
        let keys: Vec<Value> = p["key"].as_array().into_iter().flatten().filter_map(|spec| {
            let k = spec["key"].as_str()?;
            let x = crate::present::at(&r["values"], k)?;
            (!x.is_null()).then(|| json!([spec["label"].as_str().unwrap_or(k), k, x, spec["unit"]]))
        }).collect();
        if !keys.is_empty() {
            f["key_figures"] = json!(keys);
        }
    }
    // Other readings: [value, unit] where the kernel knows a unit, the value alone otherwise;
    // the key figures' readings are not repeated.
    let shown: HashSet<String> = f["key_figures"].as_array().into_iter().flatten().filter_map(|k| k[1].as_str().map(String::from)).collect();
    let limit = if p.is_some() { 24 } else { 36 };
    let mut readings = Map::new();
    for (k, x) in scalar_readings(&r["values"], limit + shown.len()) {
        if shown.contains(&k) || readings.len() >= limit {
            continue;
        }
        let ru = claim::reading_unit(lab, r, &k);
        let v = match ru.unit.filter(|u| u != "1") {
            Some(u) if x.is_number() => json!([x, u]),
            _ => x,
        };
        readings.insert(k, v);
    }
    f["readings"] = Value::Object(readings);
    let files: Vec<&String> = r["files"].as_object().map(|m| m.keys().collect()).unwrap_or_default();
    if !files.is_empty() {
        f["files"] = json!(files);
    }
    f
}

fn claim_facts(c: &Value) -> Value {
    json!({"id": c["id"], "text": c["inputs"]["text"], "run": c["inputs"]["run"], "reading": c["inputs"]["reading"],
        "bound": c["values"]["bound"], "unit": c["values"]["unit"], "value_on_record": c["values"]["value"], "holds_on_record": c["values"]["holds"],
        "unit_check": c["values"]["unit_check"]["status"]})
}

pub fn packet(lab: &Lab, study: &str, claims: &[Value], s: &Session) -> Result<Value> {
    let studies = lab.studies()?;
    let st = studies.iter().find(|x| x["name"] == study).context("no such study")?;
    let journal = lab.journal()?;
    let by_id: HashMap<&str, &Value> = journal.iter().filter_map(|r| r["id"].as_str().map(|i| (i, r))).collect();
    let listed: Vec<&str> = st["runs"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    let members: HashSet<String> = listed.iter().filter_map(|i| by_id.get(i)).filter(|r| r["kind"] == "sweep")
        .flat_map(|r| r["members"].as_array().cloned().unwrap_or_default()).filter_map(|x| x.as_str().map(String::from)).collect();
    let (good, _) = instrument::scan(&lab.instruments);
    let manifests: HashMap<String, Value> = good.iter().map(|i| (i.name.clone(), i.manifest.clone())).collect();
    let runs: Vec<Value> = listed.iter().filter(|i| !members.contains(**i)).filter_map(|i| by_id.get(i)).map(|r| run_facts(lab, r, &manifests)).collect();
    Ok(json!({
        "format": "bench-review-packet 1",
        "study": {"name": study, "requirement": st["note"]},
        "claims": claims.iter().map(claim_facts).collect::<Vec<_>>(),
        "runs": runs,
        "runs_note": format!("The study's {} runs in its order ({} sweep members folded under their sweeps: invntr_show a sweep lists them). Long inputs are shortened: invntr_show <run> gives the whole record. key_figures are [label, reading, value, unit]; readings are value or [value, unit], as journalled.", runs.len(), members.len()),
        "budget": {"max_runs": s.max_runs, "max_minutes": s.max_minutes, "review_study": s.review_study},
        "instruments": s.instruments,
        "left_out": "the designer's prose (README, notes files, dossiers), run logs, notes on imported files, earlier reviews",
    }))
}

// ---------------------------------------------------------------------------------------------
// The reviewer's prompt (fixed).

pub const SYSTEM_PROMPT: &str = "You are an independent reviewer of an engineering design. You did not design it and you have not seen the designer's reasoning, \
notes or reports. You work only through Invntr, a lab whose instruments are tested programs that compute (MCP server \"invntr\"): you can read its journal \
of runs and make runs and sweeps of your own. You have no file, shell or web access. Every number you state comes from an Invntr run, cited by its run id. \
Your job is to find where the design's claims break, honestly: a claim that survives a fair, hard attack is a result too.";

pub const TASK_PROMPT: &str = r#"THE JOB
Try to break the design described in the review packet at the end of this message. The packet holds the requirement (the study's note), the designer's claims (each tied to one reading of one run, with its bound) and the study's runs as facts.

HOW TO WORK
1. Attack every claim at least once. A claim you could not test is "not_tested", with the reason.
2. Prefer hostile but physically plausible perturbations: more damping than assumed, worse tolerances, off-nominal operating points (speed, amplitude, temperature), and model choices the designer made (for example a swing or a stiffness taken from a different run than the one it feeds, a linear model where the physics may not be, a limit that was assumed rather than computed).
3. Every attack is an Invntr run or sweep you make, cited by run id. The usual pattern: invntr_show the designer's run, then invntr_sweep with "base_run" set to it and the input you doubt varied over a plausible range, collecting the reading the claim is about. You may also cite the designer's own runs when they already decide a point.
4. The lab enforces your budget: {MAX_RUNS} runs (a sweep counts each member) and {MAX_MINUTES} minutes of instrument time. A call past it is refused with the reason; invntr_budget shows what is left. Plan small sweeps (3 to 10 members) over the inputs you doubt most, and keep a few runs for checking surprises.
5. You may use these instruments: {INSTRUMENTS}. invntr_instruments shows their inputs, units and typical durations.
6. Chain runs with "@<run id>:<reading>" (the lab checks units; "@r0001:swing_mm as m" converts) and file inputs with "@<run id>/<file>".
7. Write for a person who is not an engineer: plain sentences, a short explanation for any technical word.

VERDICTS
- "survived": you attacked it with plausible perturbations and it still holds.
- "weakened": it holds as designed but its margin is much smaller than it looks, or it fails only under a perturbation at the edge of plausible.
- "collapsed": a plausible perturbation, or a correction to the designer's model, makes it fail.
- "not_tested": you could not test it; say why.

THE ATTACK REPORT
When you are done, write the Attack Report as ONE JSON object in a ```json fenced block, as the last thing in your answer:
{
  "summary": "two or three plain sentences: what you tried and what you found",
  "claims": [
    {"claim": "<the claim's id from the packet>",
     "verdict": "survived | weakened | collapsed | not_tested",
     "summary": "one or two plain sentences",
     "attacks": [
       {"hypothesis": "one plain sentence: what you suspected",
        "runs": ["<run ids of the runs or sweeps that test it>"],
        "decides": {"run": "<run id>", "reading": "<dotted reading key exactly as journalled>", "value": <the number exactly as journalled>},
        "result": "one plain sentence: what the run showed"}
     ]}
  ],
  "concerns": [
    {"text": "an assumption you doubt", "runs": ["<run ids that support the doubt>"]},
    {"text": "an assumption you doubt but could not test", "untested": true}
  ]
}
The lab checks your report against its journal: every run id must exist, have finished, and belong to your review or to the reviewed study; every "value" must match the journal (copy it from invntr_show, in the unit the journal holds it: watts, not microwatts); for a sweep, "reading" may be a statistic such as "stats.measures.p_store.p5" or "criterion.fraction". Anything it cannot find is marked unsupported on the published page.

THE REVIEW PACKET
"#;

fn fill(t: &str, s: &Session) -> String {
    t.replace("{MAX_RUNS}", &s.max_runs.to_string()).replace("{MAX_MINUTES}", &format!("{}", s.max_minutes)).replace("{INSTRUMENTS}", &s.instruments.join(", "))
}

// ---------------------------------------------------------------------------------------------
// Options.

pub struct Options {
    pub model: String,
    pub reviewer: Option<String>,
    pub max_runs: usize,
    pub max_minutes: f64,
    pub timeout_minutes: f64,
    /// None: the instruments the study used. Some(empty): every installed instrument.
    pub instruments: Option<Vec<String>>,
    pub max_usd: Option<f64>,
    pub progress: bool,
}

impl Default for Options {
    fn default() -> Self {
        Options { model: "opus".into(), reviewer: None, max_runs: 40, max_minutes: 30.0, timeout_minutes: 90.0, instruments: None, max_usd: None, progress: false }
    }
}

fn instruments_opt(v: &str) -> Option<Vec<String>> {
    if v == "all" {
        Some(vec![])
    } else {
        Some(v.split(',').map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect())
    }
}

pub fn from_args(args: &[String]) -> Result<(String, Options)> {
    let study = args.first().filter(|a| !a.starts_with("--")).context(USAGE)?.clone();
    let mut o = Options { progress: true, ..Default::default() };
    for a in &args[1..] {
        let (flag, val) = a.split_once('=').with_context(|| format!("{a}: write --flag=value. {USAGE}"))?;
        match flag {
            "--model" => o.model = val.into(),
            "--reviewer" => o.reviewer = Some(val.into()),
            "--max-runs" => o.max_runs = val.parse().context("--max-runs=N")?,
            "--max-minutes" => o.max_minutes = val.parse().context("--max-minutes=M")?,
            "--timeout-minutes" => o.timeout_minutes = val.parse().context("--timeout-minutes=M")?,
            "--instruments" => o.instruments = instruments_opt(val),
            "--max-usd" => o.max_usd = Some(val.parse().context("--max-usd=X")?),
            _ => bail!("unknown option {flag}. {USAGE}"),
        }
    }
    Ok((study, o))
}

pub fn from_mcp(args: &Value) -> Result<(String, Options)> {
    let study = crate::refusal::need_str(args, "study")?.to_string();
    let mut o = Options::default();
    if let Some(m) = args["model"].as_str() {
        o.model = m.into();
    }
    o.reviewer = args["reviewer"].as_str().map(String::from);
    if let Some(n) = args["max_runs"].as_u64() {
        o.max_runs = n as usize;
    }
    if let Some(n) = args["max_minutes"].as_f64() {
        o.max_minutes = n;
    }
    if let Some(n) = args["timeout_minutes"].as_f64() {
        o.timeout_minutes = n;
    }
    o.instruments = match &args["instruments"] {
        Value::String(s) => instruments_opt(s),
        Value::Array(a) => Some(a.iter().filter_map(|x| x.as_str().map(String::from)).collect()),
        _ => None,
    };
    o.max_usd = args["max_usd"].as_f64();
    Ok((study, o))
}

// ---------------------------------------------------------------------------------------------
// Running the reviewer.

fn find_claude() -> String {
    if let Ok(c) = crate::setting("CLAUDE").ok_or(()) {
        if !c.is_empty() {
            return c;
        }
    }
    for dir in std::env::var("PATH").unwrap_or_default().split(':') {
        let p = Path::new(dir).join("claude");
        if p.is_file() {
            return p.to_string_lossy().to_string();
        }
    }
    let home = std::env::var("HOME").unwrap_or_default();
    format!("{home}/.local/bin/claude")
}

/// Environment variables a reviewer process keeps from ours: auth and provider selection. Every other
/// `CLAUDE*` variable (the calling session's ids, sockets, notes folders) and every `BENCH_*` one
/// is removed.
const KEEP_ENV: &[&str] = &["CLAUDE_CODE_OAUTH_TOKEN", "CLAUDE_CONFIG_DIR", "CLAUDE_CODE_USE_BEDROCK", "CLAUDE_CODE_USE_VERTEX", "CLAUDE_CODE_USE_FOUNDRY", "CLAUDE_CODE_MAX_OUTPUT_TOKENS"];

/// The Attack Report in what the reviewer printed: a `stream-json` result event, a `json` envelope,
/// or plain text; then the last ```json block, else the last JSON object, that has "claims".
pub fn extract(stdout: &str) -> (Option<Value>, Value) {
    let mut session = json!({});
    let mut text = String::new();
    let mut assistant_text = vec![];
    for line in stdout.lines() {
        let Ok(v) = serde_json::from_str::<Value>(line.trim()) else { continue };
        match (v["type"].as_str(), v["subtype"].as_str()) {
            (Some("system"), Some("init")) => {
                session["tools"] = v["tools"].clone();
                session["mcp_servers"] = v["mcp_servers"].clone();
                session["model"] = v["model"].clone();
                session["permission_mode"] = v["permissionMode"].clone();
                session["plugins"] = json!(v["plugins"].as_array().into_iter().flatten().filter_map(|p| p["name"].as_str()).collect::<Vec<_>>());
                session["skills"] = v["skills"].clone();
                session["claude_code_version"] = v["claude_code_version"].clone();
                session["cwd"] = v["cwd"].clone();
            }
            (Some("result"), _) => {
                text = v["result"].as_str().unwrap_or("").to_string();
                for k in ["is_error", "num_turns", "total_cost_usd", "duration_ms", "terminal_reason", "subtype"] {
                    session[k] = v[k].clone();
                }
                session["permission_denials"] = json!(v["permission_denials"].as_array().map(|a| a.len()).unwrap_or(0));
                session["models_used"] = json!(v["modelUsage"].as_object().map(|m| m.keys().cloned().collect::<Vec<_>>()).unwrap_or_default());
            }
            (Some("assistant"), _) => {
                for c in v["message"]["content"].as_array().into_iter().flatten() {
                    if c["type"] == "text" {
                        if let Some(t) = c["text"].as_str() {
                            assistant_text.push(t.to_string());
                        }
                    }
                }
            }
            _ => {}
        }
    }
    if text.is_empty() {
        text = match serde_json::from_str::<Value>(stdout.trim()) {
            Ok(v) if v["claims"].is_array() => return (Some(v), session),
            Ok(v) if v["result"].is_string() => v["result"].as_str().unwrap_or("").to_string(),
            _ if !assistant_text.is_empty() => String::new(),
            _ => stdout.to_string(),
        };
    }
    if let Some(r) = find_report(&text) {
        return (Some(r), session);
    }
    // The report may be in an earlier message than the last ("... Done."): last first.
    for t in assistant_text.iter().rev() {
        if let Some(r) = find_report(t) {
            session["report_found_in"] = json!("an earlier message than the final one");
            return (Some(r), session);
        }
    }
    (None, session)
}

fn find_report(text: &str) -> Option<Value> {
    let is_report = |v: &Value| v["claims"].is_array();
    // Fenced blocks, last first.
    let mut blocks = vec![];
    let mut rest = text;
    while let Some(i) = rest.find("```") {
        let after = &rest[i + 3..];
        let body_start = after.find('\n').map(|n| n + 1).unwrap_or(0);
        let Some(end) = after[body_start..].find("```") else { break };
        blocks.push(&after[body_start..body_start + end]);
        rest = &after[body_start + end + 3..];
    }
    for b in blocks.iter().rev() {
        if let Ok(v) = serde_json::from_str::<Value>(b.trim()) {
            if is_report(&v) {
                return Some(v);
            }
        }
    }
    // Any JSON object in the text, the last that parses as a report.
    let starts: Vec<usize> = text.char_indices().filter(|(_, c)| *c == '{').map(|(i, _)| i).collect();
    for &i in starts.iter().rev() {
        let mut it = serde_json::Deserializer::from_str(&text[i..]).into_iter::<Value>();
        if let Some(Ok(v)) = it.next() {
            if is_report(&v) {
                return Some(v);
            }
        }
    }
    None
}

fn unique_study_name(lab: &Lab, base: &str) -> Result<String> {
    let names: HashSet<String> = lab.studies()?.iter().filter_map(|s| s["name"].as_str().map(String::from)).collect();
    if !names.contains(base) {
        return Ok(base.to_string());
    }
    for k in 2.. {
        let n = format!("{base} #{k}");
        if !names.contains(&n) {
            return Ok(n);
        }
    }
    unreachable!()
}

pub fn run(lab: &Lab, study: &str, opt: &Options) -> Result<Value> {
    let studies = lab.studies()?;
    let Some(st) = studies.iter().find(|s| s["name"] == study).cloned() else {
        let names: Vec<String> = studies.iter().filter_map(|s| s["name"].as_str().map(|n| format!("{n:?}"))).collect();
        bail!("no study called {study:?}; the studies are: {}", names.join(", "));
    };
    let journal = lab.journal()?;
    let claims: Vec<Value> = claim::of_study(&journal, study).into_iter().filter(|c| c["status"] == "ok").collect();
    if claims.is_empty() {
        bail!("{study:?} has no claims to attack: record them first ({})", claim::USAGE);
    }
    if opt.max_runs == 0 || !(opt.max_minutes > 0.0) || !(opt.timeout_minutes > 0.0) {
        bail!("--max-runs, --max-minutes and --timeout-minutes must be above 0");
    }
    // The instruments the reviewer may use.
    let (good, _) = instrument::scan(&lab.instruments);
    let installed: Vec<String> = good.iter().map(|i| i.name.clone()).collect();
    let by_id: HashMap<&str, &Value> = journal.iter().filter_map(|r| r["id"].as_str().map(|i| (i, r))).collect();
    let instruments: Vec<String> = match &opt.instruments {
        Some(v) if v.is_empty() => installed.clone(),
        Some(v) => {
            for n in v {
                if !installed.contains(n) {
                    bail!("--instruments: no instrument called {n}; installed: {}", installed.join(", "));
                }
            }
            v.clone()
        }
        None => {
            let mut v: Vec<String> = st["runs"].as_array().into_iter().flatten().filter_map(Value::as_str).filter_map(|i| by_id.get(i))
                .filter(|r| matches!(r["kind"].as_str(), Some("run") | Some("replay") | Some("sweep")))
                .filter_map(|r| if r["kind"] == "sweep" { r["of"].as_str() } else { r["instrument"].as_str() }).map(String::from)
                .filter(|n| installed.contains(n)).collect();
            v.sort();
            v.dedup();
            v
        }
    };
    // The session's allowlist (allow.rs): the reviewer may use only instruments on it (named ones
    // outside it are refused; "all" and the study's own are narrowed to it), and a session with a
    // list cannot hand the review a command of its own to run in place of the reviewer.
    let instruments: Vec<String> = match &lab.allow {
        None => instruments,
        Some(a) => {
            if opt.reviewer.is_some() {
                return Err(crate::refusal::Refusal::new(crate::refusal::Reason::OutsideAllowlist, "reviewer",
                    "this session has an allowlist, so invntr_review runs only the built-in reviewer: a \"reviewer\" command of your own would run outside the lab and its list; nothing ran"));
            }
            if let Some(n) = opt.instruments.iter().flatten().find(|n| !a.permits(n)) {
                return Err(a.refusal(n, "be given to a blind reviewer"));
            }
            let kept: Vec<String> = instruments.iter().filter(|n| a.permits(n)).cloned().collect();
            if kept.is_empty() && !instruments.is_empty() {
                return Err(a.refusal(&instruments.join(", "), "be given to a blind reviewer (none of the review's instruments is on the list)"));
            }
            kept
        }
    };
    if instruments.is_empty() {
        bail!("no instrument for the reviewer: the study used none that is installed{}; pass --instruments=a,b or --instruments=all", if lab.allow.is_some() { " and on this session's allowlist" } else { "" });
    }

    let id = lab.next_id()?;
    let started_at = now();
    let day = &crate::rfc3339(started_at)[..10];
    let review_study = unique_study_name(lab, &format!("Review of {study} ({day})"))?;
    lab.add_to_study(&review_study, &[], Some(&format!("Blind review {id} of \"{study}\": the runs an independent reviewer made to attack its {} claims, within a budget of {} runs and {} minutes of instrument time. The review record {id} holds the Attack Report as written and as the lab checked it.", claims.len(), opt.max_runs, opt.max_minutes)))?;
    let session = Session { review: id.clone(), study: study.into(), review_study: review_study.clone(), max_runs: opt.max_runs, max_minutes: opt.max_minutes, instruments: instruments.clone() };

    let pk = packet(lab, study, &claims, &session)?;
    let packet_text = serde_json::to_string(&pk)?;
    let packet_hash = lab.put(packet_text.as_bytes())?;
    let task = format!("{}{}\n", fill(TASK_PROMPT, &session), packet_text);
    let prompt_file = format!("SYSTEM PROMPT\n{SYSTEM_PROMPT}\n\nUSER MESSAGE\n{task}");

    // A fresh folder outside any repository: no CLAUDE.md or AGENTS.md above it.
    let mut h = 0u64;
    for b in lab.root.to_string_lossy().bytes() {
        h = h.wrapping_mul(1_099_511_628_211).wrapping_add(b as u64);
    }
    let work: PathBuf = std::env::temp_dir().join(format!("bench-review-{:08x}-{id}", h as u32));
    let _ = std::fs::remove_dir_all(&work);
    std::fs::create_dir_all(&work)?;
    let session_path = work.join("session.json");
    std::fs::write(&session_path, serde_json::to_string_pretty(&session.to_json())?)?;
    let exe = std::env::current_exe()?.to_string_lossy().to_string();
    let mut server_env = json!({"INVNTR_LAB": lab.root.to_string_lossy(), "INVNTR_INSTRUMENTS": lab.instruments.to_string_lossy()});
    for k in ["BIN_DIR", "SANDBOX"] {
        if let Some(v) = crate::setting(k) {
            server_env[format!("INVNTR_{k}")] = json!(v);
        }
    }
    let mcp_config = json!({"mcpServers": {"invntr": {"command": exe, "args": ["mcp", format!("--review={}", session_path.to_string_lossy())], "env": server_env}}});
    let mcp_path = work.join("mcp.json");
    std::fs::write(&mcp_path, serde_json::to_string_pretty(&mcp_config)?)?;
    let packet_path = work.join("packet.json");
    std::fs::write(&packet_path, &packet_text)?;
    let prompt_path = work.join("prompt.txt");
    std::fs::write(&prompt_path, &prompt_file)?;
    let stdin_path = work.join("stdin.txt");
    std::fs::write(&stdin_path, &task)?;

    let (argv, shown, kind): (Vec<String>, Vec<String>, &str) = match &opt.reviewer {
        Some(cmd) => (vec!["sh".into(), "-c".into(), cmd.clone()], vec!["sh".into(), "-c".into(), cmd.clone()], "custom"),
        None => {
            let mut a = vec![find_claude(), "-p".into(), "--model".into(), opt.model.clone(), "--output-format".into(), "stream-json".into(), "--verbose".into(),
                "--system-prompt".into(), SYSTEM_PROMPT.into(),
                "--tools".into(), "".into(), "--restricted".into(), "--setting-sources".into(), "project".into(), "--disable-slash-commands".into(),
                "--mcp-config".into(), mcp_path.to_string_lossy().to_string(), "--strict-mcp-config".into(),
                "--allowedTools".into(), "mcp__invntr".into(), "--permission-prompts".into(), "none".into(), "--no-session-persistence".into()];
            if let Some(u) = opt.max_usd {
                a.push("--max-budget-usd".into());
                a.push(format!("{u}"));
            }
            let shown = a.iter().map(|x| if x == SYSTEM_PROMPT { "<the system prompt in prompt.txt>".to_string() } else { x.clone() }).collect();
            (a, shown, "claude")
        }
    };
    if opt.progress {
        eprintln!("review {id}: {} reviewer started ({}); its runs go into study {review_study:?}; budget {} runs, {} min", kind, if kind == "claude" { opt.model.as_str() } else { "custom command" }, opt.max_runs, opt.max_minutes);
    }
    let stdout_path = work.join("stdout.txt");
    let stderr_path = work.join("stderr.txt");
    let t0 = Instant::now();
    let mut cmd = std::process::Command::new(&argv[0]);
    cmd.args(&argv[1..]).current_dir(&work)
        .stdin(std::fs::File::open(&stdin_path)?)
        .stdout(std::fs::File::create(&stdout_path)?)
        .stderr(std::fs::File::create(&stderr_path)?);
    for (k, _) in std::env::vars_os() {
        let n = k.to_string_lossy().to_string();
        if (n.starts_with("CLAUDE") && !KEEP_ENV.contains(&n.as_str())) || n.starts_with("BENCH_") || n.starts_with("INVNTR_") {
            cmd.env_remove(&k);
        }
    }
    cmd.env("BENCH_REVIEW_PACKET", &packet_path).env("BENCH_REVIEW_PROMPT", &prompt_path).env("BENCH_REVIEW_MCP_CONFIG", &mcp_path).env("BENCH_REVIEW_DIR", &work);
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    let mut error: Option<String> = None;
    let mut timed_out = false;
    let mut exit: Option<String> = None;
    match cmd.spawn() {
        Err(e) => error = Some(format!("could not start the reviewer {:?}: {e}", argv[0])),
        Ok(mut child) => {
            let limit = Duration::from_secs_f64(opt.timeout_minutes * 60.0);
            let mut last_note = Instant::now();
            loop {
                if let Some(s) = child.try_wait()? {
                    exit = Some(match s.code() { Some(c) => c.to_string(), None => s.to_string() });
                    break;
                }
                if t0.elapsed() > limit {
                    #[cfg(unix)]
                    let _ = std::process::Command::new("kill").args(["-KILL", &format!("-{}", child.id())]).status();
                    let _ = child.kill();
                    let _ = child.wait();
                    timed_out = true;
                    break;
                }
                if opt.progress && last_note.elapsed() > Duration::from_secs(60) {
                    last_note = Instant::now();
                    if let Ok(b) = budget(lab, &session) {
                        eprintln!("review {id}: {:.0} min, {} of {} runs used, {:.2} instrument-minutes", t0.elapsed().as_secs_f64() / 60.0, b["runs_used"], opt.max_runs, b["minutes_used"].as_f64().unwrap_or(0.0));
                    }
                }
                std::thread::sleep(Duration::from_millis(200));
            }
        }
    }
    let duration_s = (t0.elapsed().as_secs_f64() * 1000.0).round() / 1000.0;
    let stdout = std::fs::read_to_string(&stdout_path).unwrap_or_default();
    let stderr = std::fs::read_to_string(&stderr_path).unwrap_or_default();
    let mut files = Map::new();
    files.insert("packet.json".into(), json!(packet_hash));
    files.insert("prompt.txt".into(), json!(lab.put(prompt_file.as_bytes())?));
    files.insert("stdout.txt".into(), json!(lab.put(stdout.as_bytes())?));
    files.insert("stderr.txt".into(), json!(lab.put(stderr.as_bytes())?));
    files.insert("mcp.json".into(), json!(lab.put(serde_json::to_string_pretty(&mcp_config)?.as_bytes())?));

    let (report, mut rsession) = extract(&stdout);
    let used = budget(lab, &session)?;
    let review_runs = study_runs(lab, &review_study)?;
    let mut status = "ok";
    let tail = |s: &str| s.lines().rev().take(8).collect::<Vec<_>>().into_iter().rev().collect::<Vec<_>>().join("\n");
    if error.is_none() {
        if timed_out {
            error = Some(format!("the reviewer did not finish within {} minutes and was stopped", opt.timeout_minutes));
        } else if report.is_none() {
            let said = if rsession["is_error"] == true { format!(": it said \"{}\"", find_result_text(&stdout).chars().take(400).collect::<String>()) } else { String::new() };
            error = Some(format!("the reviewer wrote no Attack Report (exit {}){said}{}", exit.as_deref().unwrap_or("?"),
                if stderr.trim().is_empty() { String::new() } else { format!("; stderr ends: {}", tail(&stderr)) }));
        } else if used["runs_used"] == 0 && report.as_ref().is_some_and(|r| r["claims"].as_array().into_iter().flatten().any(|c| verdict_of(&c["verdict"]).is_some_and(|v| v != "not_tested"))) {
            let denied = rsession["permission_denials"].as_u64().unwrap_or(0);
            error = Some(format!("the reviewer made no run of its own (0 of {} used), so its verdicts rest only on the designer's runs{}", opt.max_runs,
                if denied > 0 { format!("; {denied} of its tool calls were denied permission") } else { String::new() }));
        }
    }
    if error.is_some() {
        status = "failed";
    }
    let who = if kind == "claude" { "An independent AI" } else { "An independent reviewer (a custom command)" };
    let checked = report.as_ref().map(|r| check(lab, study, &claims, &review_runs, r, who));
    if let Some(r) = &report {
        files.insert("report.json".into(), json!(lab.put(serde_json::to_string_pretty(r)?.as_bytes())?));
    }
    if kind == "claude" {
        rsession["requested_model"] = json!(opt.model);
    }
    let mut values = json!({"budget": used, "reviewer_session": rsession, "report": report, "review_runs": review_runs.len(), "exit": exit});
    if let Some(c) = &checked {
        values["checked"] = c.clone();
        values["counts"] = c["counts"].clone();
        values["headline"] = c["headline"].clone();
    }
    let mut rec = json!({"id": id, "kind": "review", "time": started_at, "instrument": "review", "version": env!("CARGO_PKG_VERSION"),
        "study": study, "review_study": review_study, "status": status, "duration_s": duration_s, "packet_hash": packet_hash,
        "inputs": {"reviewer": kind, "model": if kind == "claude" { json!(opt.model) } else { Value::Null }, "command": shown,
            "max_runs": opt.max_runs, "max_minutes": opt.max_minutes, "timeout_minutes": opt.timeout_minutes, "instruments": instruments,
            "claims": claims.iter().map(|c| c["id"].clone()).collect::<Vec<_>>(), "max_usd": opt.max_usd},
        "files": files, "values": values, "work_dir": work.to_string_lossy()});
    if let Some(e) = &error {
        rec["error"] = json!(e);
        rec["hint"] = json!(if stdout.contains("Failed to authenticate") || stdout.contains("Not logged in") { "the reviewer CLI is not signed in: run `claude auth login`, or set CLAUDE_CODE_OAUTH_TOKEN from `claude setup-token`" } else { "invntr file <review> stdout.txt and stderr.txt show what the reviewer printed" });
    }
    lab.append(&rec)?;
    if crate::setting("REVIEW_KEEP").ok_or(()).map(|v| v.is_empty() || v == "0").unwrap_or(true) {
        let _ = std::fs::remove_dir_all(&work);
    }
    Ok(summary(&rec))
}

fn find_result_text(stdout: &str) -> String {
    for line in stdout.lines().rev() {
        if let Ok(v) = serde_json::from_str::<Value>(line.trim()) {
            if v["type"] == "result" {
                return v["result"].as_str().unwrap_or("").to_string();
            }
        }
    }
    stdout.chars().take(400).collect()
}

/// What the CLI and MCP print of a review record.
pub fn summary(rec: &Value) -> Value {
    let v = &rec["values"];
    let mut s = json!({"review": rec["id"], "status": rec["status"], "study": rec["study"], "review_study": rec["review_study"],
        "reviewer": rec["inputs"]["reviewer"], "model": rec["inputs"]["model"], "duration_s": rec["duration_s"], "packet_hash": rec["packet_hash"],
        "budget": {"runs_used": v["budget"]["runs_used"], "max_runs": v["budget"]["max_runs"], "minutes_used": v["budget"]["minutes_used"], "max_minutes": v["budget"]["max_minutes"], "refused_calls": v["budget"]["refused_calls"]}});
    for k in ["error", "hint"] {
        if !rec[k].is_null() {
            s[k] = rec[k].clone();
        }
    }
    if let Some(c) = v["checked"].as_object() {
        s["headline"] = c["headline"].clone();
        s["counts"] = c["counts"].clone();
        s["claims"] = json!(c["claims"].as_array().into_iter().flatten().map(|x| json!({"claim": x["claim"], "verdict": x["verdict"], "label": x["label"], "checked": x["checked"], "reasons": x["reasons"],
            "attacks": x["attacks"].as_array().into_iter().flatten().map(|a| json!({"runs": a["runs"], "decides": a["decides"], "checked": a["checked"], "problems": a["problems"]})).collect::<Vec<_>>()})).collect::<Vec<_>>());
        s["unknown_claims"] = c["unknown_claims"].clone();
        s["concerns"] = json!(c["concerns"].as_array().into_iter().flatten().map(|x| json!({"text": x["text"], "runs": x["runs"], "checked": x["checked"], "problems": x["problems"]})).collect::<Vec<_>>());
        s["unsupported_statements"] = c["unsupported_statements"].clone();
    }
    s["session"] = json!({"tools": v["reviewer_session"]["tools"], "models_used": v["reviewer_session"]["models_used"], "cost_usd": v["reviewer_session"]["total_cost_usd"], "turns": v["reviewer_session"]["num_turns"]});
    s
}

// ---------------------------------------------------------------------------------------------
// Checking the Attack Report against the journal.

struct Ctx<'a> {
    lab: &'a Lab,
    by_id: HashMap<String, Value>,
    reviewed: HashSet<String>,
    review: HashSet<String>,
}

impl Ctx<'_> {
    /// Problems with citing `id` as evidence, none when it is a finished run of this review or of
    /// the reviewed study.
    fn run_problem(&self, id: &str) -> Option<String> {
        let Some(r) = self.by_id.get(id) else { return Some(format!("{id} is not in the lab's journal")) };
        if !self.reviewed.contains(id) && !self.review.contains(id) {
            return Some(format!("{id} is in the lab but belongs neither to this review nor to the reviewed study"));
        }
        if matches!(r["kind"].as_str(), Some("claim") | Some("review") | Some("import")) {
            return Some(format!("{id} is a {} record, not a run", r["kind"].as_str().unwrap_or("")));
        }
        if r["status"] != "ok" {
            return Some(format!("{id} did not finish ({}): it is not evidence", r["status"].as_str().unwrap_or("?")));
        }
        None
    }

    /// The `decides` of an attack (or a concern): run, reading, value, compared with the journal.
    fn decides(&self, d: &Value) -> (Value, Vec<String>) {
        let mut out = json!({"run": d["run"], "reading": d["reading"], "value": d["value"]});
        let mut problems = vec![];
        let (Some(run), Some(reading)) = (d["run"].as_str(), d["reading"].as_str()) else {
            problems.push("the decisive reading names no run and reading".to_string());
            return (out, problems);
        };
        if let Some(p) = self.run_problem(run) {
            problems.push(p);
            return (out, problems);
        }
        let r = &self.by_id[run];
        let Some(j) = lookup(&r["values"], reading) else {
            problems.push(format!("{run} has no reading '{reading}'"));
            return (out, problems);
        };
        out["journal"] = j.clone();
        let ru = claim::reading_unit(self.lab, r, reading);
        out["unit"] = json!(ru.unit);
        let (Some(jv), Some(mut q)) = (j.as_f64(), d["value"].as_f64()) else {
            if d["value"] != *j {
                problems.push(format!("{run}:{reading} is {} in the journal, not {}", j, d["value"]));
            }
            return (out, problems);
        };
        if let (Some(qu), Some(u)) = (d["unit"].as_str(), ru.unit.as_deref()) {
            if let (Ok(a), Ok(b)) = (units::parse(qu), units::parse(u)) {
                if a.same_kind(&b) && !a.identical(&b) {
                    q = a.convert(q, &b);
                    out["quoted_unit"] = json!(qu);
                    out["value_in_journal_unit"] = json!(q);
                }
            }
        }
        let ok = q == jv || (q - jv).abs() <= VALUE_TOL * jv.abs().max(q.abs());
        out["matches"] = json!(ok);
        if !ok {
            problems.push(format!("the report quotes {run}:{reading} = {}, but the journal holds {jv}", d["value"]));
        }
        (out, problems)
    }
}

const VERDICTS: [&str; 4] = ["survived", "weakened", "collapsed", "not_tested"];

fn verdict_of(v: &Value) -> Option<String> {
    let s = v.as_str()?.trim().to_ascii_lowercase().replace([' ', '-'], "_");
    let s = if s == "untested" { "not_tested".to_string() } else { s };
    VERDICTS.contains(&s.as_str()).then_some(s)
}

fn strings(v: &Value) -> Vec<String> {
    match v {
        Value::String(s) => vec![s.clone()],
        Value::Array(a) => a.iter().filter_map(|x| x.as_str().map(String::from)).collect(),
        _ => vec![],
    }
}

/// Whether a reading of another run is the claim's own reading (the same key, or a sweep's
/// statistic of it), so the claim's bound can be applied to it.
fn same_reading(claim_key: &str, reading: &str) -> bool {
    reading == claim_key || reading.strip_prefix("stats.").and_then(|r| r.strip_prefix(claim_key)).is_some_and(|rest| rest.starts_with('.'))
}

/// `who` names the reviewer in the headline ("An independent AI", "An independent reviewer").
pub fn check(lab: &Lab, study: &str, claims: &[Value], review_runs: &[String], report: &Value, who: &str) -> Value {
    let journal = lab.journal().unwrap_or_default();
    let by_id: HashMap<String, Value> = journal.iter().filter_map(|r| r["id"].as_str().map(|i| (i.to_string(), r.clone()))).collect();
    let reviewed: HashSet<String> = study_runs(lab, study).unwrap_or_default().into_iter().collect();
    let ctx = Ctx { lab, by_id, reviewed, review: review_runs.iter().cloned().collect() };
    let entries: Vec<&Value> = report["claims"].as_array().map(|a| a.iter().collect()).unwrap_or_default();
    let key_of = |e: &Value| -> String { e["claim"].as_str().or(e["claim_id"].as_str()).or(e["id"].as_str()).unwrap_or("").trim().to_string() };
    let ids: Vec<String> = claims.iter().filter_map(|c| c["id"].as_str().map(String::from)).collect();
    let mut out_claims = vec![];
    let mut unsupported_statements = 0usize;
    let mut counts: Map<String, Value> = ["survived", "weakened", "collapsed", "not_tested", "unsupported"].iter().map(|k| (k.to_string(), json!(0))).collect();
    for c in claims {
        let cid = c["id"].as_str().unwrap_or("");
        let ckey = c["inputs"]["reading"].as_str().unwrap_or("");
        let (blo, bhi) = (c["values"]["bound"]["min"].as_f64(), c["values"]["bound"]["max"].as_f64());
        let cunit = c["values"]["unit"].as_str().map(String::from);
        let base = json!({"claim": cid, "text": c["inputs"]["text"], "run": c["inputs"]["run"], "reading": ckey, "bound": c["values"]["bound"], "unit": c["values"]["unit"], "value": c["values"]["value"], "holds_on_record": c["values"]["holds"]});
        let Some(e) = entries.iter().find(|e| key_of(e) == cid) else {
            let mut x = base;
            x["verdict"] = json!("not_tested");
            x["label"] = json!("not_tested");
            x["checked"] = json!("not_tested");
            x["set_by_lab"] = json!(true);
            x["reasons"] = json!(["the Attack Report does not mention this claim: the lab marks it not tested"]);
            x["attacks"] = json!([]);
            *counts.get_mut("not_tested").unwrap() = json!(counts["not_tested"].as_u64().unwrap_or(0) + 1);
            out_claims.push(x);
            continue;
        };
        let mut x = base;
        let verdict = verdict_of(&e["verdict"]);
        x["verdict"] = json!(verdict.clone().unwrap_or_else(|| e["verdict"].as_str().unwrap_or("").to_string()));
        x["summary"] = e["summary"].clone();
        let mut reasons: Vec<String> = vec![];
        let mut lab_notes: Vec<String> = vec![];
        let mut attacks = vec![];
        let mut supported = 0;
        for a in e["attacks"].as_array().into_iter().flatten() {
            let mut runs = strings(&a["runs"]);
            if let Some(d) = a["decides"]["run"].as_str() {
                if !runs.iter().any(|r| r == d) {
                    runs.push(d.to_string());
                }
            }
            let mut problems: Vec<String> = runs.iter().filter_map(|r| ctx.run_problem(r)).collect();
            if runs.is_empty() {
                problems.push("the attack cites no run".into());
            }
            let mut ax = json!({"hypothesis": a["hypothesis"], "runs": runs, "result": a["result"]});
            if a["decides"].is_object() {
                let (mut d, p) = ctx.decides(&a["decides"]);
                for q in p {
                    if !problems.contains(&q) {
                        problems.push(q);
                    }
                }
                // The claim's bound on this reading, when it is the claim's own reading.
                if let (Some(jv), Some(rd)) = (d["journal"].as_f64(), d["reading"].as_str()) {
                    let same_unit = match (&cunit, d["unit"].as_str()) {
                        (Some(a), Some(b)) => a == b,
                        _ => true,
                    };
                    if same_reading(ckey, rd) && same_unit && d["matches"] == true {
                        let holds = blo.is_none_or(|l| jv >= l) && bhi.is_none_or(|h| jv <= h);
                        ax["bound_here"] = json!(if holds { "holds" } else { "fails" });
                    }
                    if same_reading(ckey, rd) && d["unit"].is_null() && cunit.is_some() {
                        // A sweep's statistic of the claim's reading, whose unit the kernel reads
                        // only from the run beside it: the claim's.
                        d["unit"] = json!(cunit);
                        d["unit_from"] = json!("the claim's reading");
                    }
                }
                ax["decides"] = d;
            } else {
                problems.push("the attack names no decisive reading (run, reading, value)".into());
            }
            let ok = problems.is_empty();
            if ok {
                supported += 1;
            } else {
                unsupported_statements += 1;
            }
            ax["checked"] = json!(if ok { "supported" } else { "unsupported" });
            ax["problems"] = json!(problems);
            attacks.push(ax);
        }
        let checked = match verdict.as_deref() {
            None => {
                reasons.push(format!("{:?} is not a verdict (survived, weakened, collapsed, not_tested)", e["verdict"]));
                "unsupported"
            }
            Some("not_tested") => "not_tested",
            Some(_) if attacks.is_empty() => {
                reasons.push("the verdict cites no run".into());
                "unsupported"
            }
            Some(_) if supported == 0 => {
                reasons.push("none of its attacks is backed by the journal".into());
                "unsupported"
            }
            Some(_) => "supported",
        };
        // Where the bound on the claim's own reading disagrees with the verdict, say so (never overrule).
        let heres: Vec<&str> = attacks.iter().filter(|a| a["checked"] == "supported").filter_map(|a| a["bound_here"].as_str()).collect();
        if verdict.as_deref() == Some("survived") && heres.contains(&"fails") {
            lab_notes.push("by a run the reviewer cites, the claim's own bound fails, yet the verdict is survived".into());
        }
        let own = attacks.iter().filter(|a| a["checked"] == "supported")
            .any(|a| a["runs"].as_array().into_iter().flatten().any(|r| r.as_str().is_some_and(|r| ctx.review.contains(r))));
        if supported > 0 && !own && verdict.as_deref() != Some("not_tested") {
            lab_notes.push("every run this verdict cites is the designer's own: the reviewer made no run to test it".into());
        }
        if verdict.as_deref() == Some("collapsed") && !heres.is_empty() && heres.iter().all(|h| *h == "holds") {
            lab_notes.push("every decisive reading the reviewer cites on the claim's own reading still meets its bound, yet the verdict is collapsed".into());
        }
        if checked == "unsupported" {
            unsupported_statements += usize::from(attacks.is_empty() || verdict.is_none());
        }
        let label = if checked == "unsupported" { "unsupported".to_string() } else { verdict.clone().unwrap_or_default() };
        *counts.get_mut(&label).unwrap() = json!(counts[&label].as_u64().unwrap_or(0) + 1);
        x["label"] = json!(label);
        x["checked"] = json!(checked);
        x["reasons"] = json!(reasons);
        x["lab_notes"] = json!(lab_notes);
        x["attacks"] = json!(attacks);
        out_claims.push(x);
    }
    let unknown: Vec<Value> = entries.iter().filter(|e| !ids.contains(&key_of(e))).map(|e| {
        unsupported_statements += 1;
        json!({"claim": key_of(e), "verdict": e["verdict"], "summary": e["summary"], "checked": "unsupported", "problems": ["the study has no such claim"]})
    }).collect();
    let concerns: Vec<Value> = report["concerns"].as_array().into_iter().flatten().map(|c| {
        let (text, runs, untested) = match c {
            Value::String(s) => (json!(s), vec![], true),
            _ => (c["text"].clone(), strings(&c["runs"]), c["untested"] == true),
        };
        let mut problems: Vec<String> = runs.iter().filter_map(|r| ctx.run_problem(r)).collect();
        let mut x = json!({"text": text, "runs": runs});
        if c["decides"].is_object() {
            let (d, p) = ctx.decides(&c["decides"]);
            problems.extend(p);
            x["decides"] = d;
        }
        let checked = if !problems.is_empty() {
            unsupported_statements += 1;
            "unsupported"
        } else if runs.is_empty() || untested {
            "untested"
        } else {
            "supported"
        };
        x["checked"] = json!(checked);
        x["problems"] = json!(problems);
        x
    }).collect();
    let n = claims.len();
    let g = |k: &str| counts[k].as_u64().unwrap_or(0);
    let mut parts = vec![];
    for (k, word) in [("weakened", "weakened"), ("collapsed", "collapsed"), ("not_tested", "not tested"), ("unsupported", "unsupported by the journal")] {
        if g(k) > 0 {
            parts.push(format!("{} {word}", g(k)));
        }
    }
    let headline = format!("{who} tried to break this design: {} of {n} claim{} survived{}", g("survived"), if n == 1 { "" } else { "s" },
        if parts.is_empty() { String::new() } else { format!(", {}", parts.join(", ")) });
    json!({"claims": out_claims, "unknown_claims": unknown, "concerns": concerns, "summary": report["summary"], "counts": counts, "headline": headline,
        "unsupported_statements": unsupported_statements, "tolerance": VALUE_TOL,
        "rules": "every run id must be in the journal, finished, and in the review study or the reviewed study; every quoted reading must match the journal within 1 %; a verdict with no supported attack is unsupported; claims the report leaves out are not tested"})
}

/// The reviews of a study, oldest first.
pub fn of_study(journal: &[Value], study: &str) -> Vec<Value> {
    journal.iter().filter(|r| r["kind"] == "review" && r["study"] == study).cloned().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn members_are_counted_before_a_sweep_runs() {
        assert_eq!(sweep_members(&json!({"grid": {"P": [1, 2, 3], "L": {"from": 1, "to": 2, "n": 4}}})), 12);
        assert_eq!(sweep_members(&json!({"random": {"x": {"normal": [0, 1]}}, "count": 7})), 7);
        assert_eq!(sweep_members(&json!({"grid": {"P": [1, 2]}, "random": {"x": {"uniform": [0, 1]}}, "count": 5})), 10);
        assert_eq!(sweep_members(&json!({})), 0);
    }

    #[test]
    fn the_report_is_found_in_text() {
        let t = "I tried things.\n```json\n{\"claims\": [{\"claim\": \"r1\"}]}\n```\n";
        assert_eq!(find_report(t).unwrap()["claims"][0]["claim"], "r1");
        let t = "no fence: {\"x\": 1} then {\"claims\": [], \"summary\": \"s\"} end";
        assert_eq!(find_report(t).unwrap()["summary"], "s");
        let line = serde_json::to_string(&json!({"type": "result", "result": "done\n```json\n{\"claims\": [], \"summary\": \"z\"}\n```"})).unwrap();
        assert_eq!(extract(&line).0.unwrap()["summary"], "z");
    }

    #[test]
    fn a_statistic_of_the_claims_reading_is_the_same_reading() {
        assert!(same_reading("measures.p_store", "stats.measures.p_store.p5"));
        assert!(same_reading("measures.p_store", "measures.p_store"));
        assert!(!same_reading("measures.p_store", "stats.measures.p_store_x.p5"));
    }
}
