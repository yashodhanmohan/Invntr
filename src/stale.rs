//! Stale runs: results that can no longer be taken at face value. A run is
//!   - **stale** when the instrument that made it has changed since (the journal keeps the
//!     instrument's hash with every run), or when a run it was fed by is stale;
//!   - **unknown** when that cannot be checked: the instrument is no longer installed, its files
//!     cannot be hashed (a compiled instrument not built beside this kernel), or a run it was fed
//!     by is unknown or missing;
//!   - **current** otherwise.
//!
//! "Fed by" is every `@rNNNN:key` and `@rNNNN/file` the run's inputs were written with: the
//! `refs` field (kept since the design engine), plus file references still visible in `inputs`
//! (older records keep those; their value references were resolved and are lost). A replay is fed
//! by what fed its original; a sweep is stale when any member is. Only finished runs are judged
//! (kinds run, replay, sweep); imports are files and never stale. Reads only: nothing is written.

use crate::instrument;
use crate::lab::Lab;
use crate::run::ref_run;
use anyhow::Result;
use serde_json::{json, Value};
use std::collections::HashMap;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum State {
    Current,
    Unknown,
    Stale,
}

#[derive(Clone, Debug)]
pub struct Verdict {
    pub state: State,
    pub reasons: Vec<String>,
}

/// The runs a record was fed by, without repeats, in the order written.
pub fn fed_by(rec: &Value) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    let mut add = |id: String| {
        if !out.contains(&id) {
            out.push(id);
        }
    };
    for r in rec["refs"].as_array().into_iter().flatten() {
        if let Some(id) = r["run"].as_str() {
            add(id.to_string());
        }
    }
    fn walk(v: &Value, add: &mut dyn FnMut(String)) {
        match v {
            Value::String(s) => {
                if let Some(id) = ref_run(s) {
                    add(id);
                }
            }
            Value::Array(a) => a.iter().for_each(|x| walk(x, add)),
            Value::Object(o) => o.values().for_each(|x| walk(x, add)),
            _ => {}
        }
    }
    walk(&rec["inputs"], &mut add);
    out
}

/// Every finished run's verdict, by run id.
pub fn compute(lab: &Lab, journal: &[Value]) -> HashMap<String, Verdict> {
    let (good, _) = instrument::scan(&lab.instruments);
    let mut now: HashMap<String, std::result::Result<String, String>> = HashMap::new();
    for i in &good {
        now.insert(i.name.clone(), i.hash().map_err(|e| format!("{e:#}")));
    }
    let by_id: HashMap<&str, &Value> = journal.iter().filter_map(|r| r["id"].as_str().map(|i| (i, r))).collect();
    let mut memo: HashMap<String, Verdict> = HashMap::new();
    for r in journal {
        if let Some(id) = r["id"].as_str() {
            judge(id, &by_id, &now, &mut memo, 0);
        }
    }
    memo.retain(|id, _| by_id.get(id.as_str()).is_some_and(|r| judged(r)));
    memo
}

fn judged(r: &Value) -> bool {
    r["status"] == "ok" && matches!(r["kind"].as_str(), Some("run") | Some("replay") | Some("sweep"))
}

fn judge(id: &str, by_id: &HashMap<&str, &Value>, now: &HashMap<String, std::result::Result<String, String>>, memo: &mut HashMap<String, Verdict>, depth: usize) -> Verdict {
    if let Some(v) = memo.get(id) {
        return v.clone();
    }
    let Some(r) = by_id.get(id) else {
        return Verdict { state: State::Unknown, reasons: vec![format!("{id} is not in the journal")] };
    };
    if depth > 200 {
        return Verdict { state: State::Unknown, reasons: vec!["the chain of runs is too deep to follow".into()] };
    }
    let mut state = State::Current;
    let mut reasons = vec![];
    let kind = r["kind"].as_str().unwrap_or("");
    if kind == "import" {
        let v = Verdict { state, reasons };
        memo.insert(id.to_string(), v.clone());
        return v;
    }
    if kind == "sweep" {
        let members: Vec<String> = r["members"].as_array().into_iter().flatten().filter_map(|x| x.as_str().map(String::from)).collect();
        let (mut st, mut un) = (0, 0);
        for m in &members {
            match judge(m, by_id, now, memo, depth + 1).state {
                State::Stale => st += 1,
                State::Unknown => un += 1,
                State::Current => {}
            }
        }
        if st > 0 {
            state = State::Stale;
            reasons.push(format!("{st} of its {} members are stale", members.len()));
        } else if un > 0 {
            state = State::Unknown;
            reasons.push(format!("{un} of its {} members cannot be checked", members.len()));
        }
    } else if judged(r) {
        let name = r["instrument"].as_str().unwrap_or("");
        let made = r["instrument_hash"].as_str().unwrap_or("");
        match now.get(name) {
            None => {
                state = State::Unknown;
                reasons.push(format!("{name} is no longer installed, so its files cannot be compared"));
            }
            Some(Err(e)) => {
                state = State::Unknown;
                reasons.push(format!("{name} cannot be checked: {e}"));
            }
            Some(Ok(h)) if h != made => {
                state = State::Stale;
                reasons.push(format!("{name} has changed since this run (made with {}, now {})", &made[..made.len().min(12)], &h[..h.len().min(12)]));
            }
            Some(Ok(_)) => {}
        }
    }
    let mut feeders = fed_by(r);
    if kind == "replay" {
        if let Some(orig) = r["parent"].as_str().and_then(|p| by_id.get(p)) {
            for f in fed_by(orig) {
                if !feeders.contains(&f) {
                    feeders.push(f);
                }
            }
        }
    }
    for f in feeders {
        let fr = by_id.get(f.as_str());
        if fr.is_some_and(|x| x["kind"] == "import") {
            continue;
        }
        let v = match fr {
            None => Verdict { state: State::Unknown, reasons: vec![] },
            Some(x) if x["status"] != "ok" => Verdict { state: State::Unknown, reasons: vec![] },
            Some(_) => judge(&f, by_id, now, memo, depth + 1),
        };
        match v.state {
            State::Stale => reasons.push(format!("fed by {f}, which is stale")),
            State::Unknown if fr.is_none() => reasons.push(format!("fed by {f}, which is not in the journal")),
            State::Unknown => reasons.push(format!("fed by {f}, which cannot be checked")),
            State::Current => {}
        }
        state = state.max(v.state);
    }
    let v = Verdict { state, reasons };
    memo.insert(id.to_string(), v.clone());
    v
}

/// The stale and unknown runs (all, or only `only`), and how many are current.
pub fn report(lab: &Lab, only: Option<&[String]>) -> Result<Value> {
    let journal = lab.journal()?;
    if let Some(o) = only {
        for id in o {
            if !journal.iter().any(|r| r["id"] == id.as_str()) {
                anyhow::bail!("no run called {id}; invntr_journal lists the runs");
            }
        }
    }
    let all = compute(lab, &journal);
    let mut partial = 0;
    let mut stale = vec![];
    let mut unknown = vec![];
    let mut current = 0;
    let mut checked = 0;
    for r in &journal {
        let Some(id) = r["id"].as_str() else { continue };
        if only.is_some_and(|o| !o.iter().any(|x| x == id)) {
            continue;
        }
        let Some(v) = all.get(id) else { continue };
        checked += 1;
        if r.get("refs").is_none() && r["kind"] != "sweep" {
            partial += 1;
        }
        let item = json!({"run": id, "instrument": if r["kind"] == "sweep" { r["of"].clone() } else { r["instrument"].clone() }, "kind": r["kind"], "reasons": v.reasons});
        match v.state {
            State::Stale => stale.push(item),
            State::Unknown => unknown.push(item),
            State::Current => current += 1,
        }
    }
    let (good, _) = instrument::scan(&lab.instruments);
    let insts: serde_json::Map<String, Value> = good.iter().map(|i| (i.name.clone(), match i.hash() {
        Ok(h) => json!(h),
        Err(e) => json!(format!("cannot hash: {e:#}")),
    })).collect();
    Ok(json!({"checked": checked, "current": current, "stale": stale, "unknown": unknown, "instruments_now": insts,
        "lineage_not_recorded": partial,
        "note": "only finished runs are judged. lineage_not_recorded counts runs made before the kernel kept \"refs\": a reading they took from another run (@run:key) was copied in as a number and is not followed, so 'current' means only that their own instrument is unchanged and no file they took in is stale"}))
}
