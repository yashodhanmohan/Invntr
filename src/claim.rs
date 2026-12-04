//! Claims: what a designer asserts about a study, tied to one reading of one run, and evaluated by
//! the kernel on the spot.
//!
//!   invntr claim <study> --run=rNNNN --reading=<dotted key> (--at-least=X | --at-most=X | --within=lo:hi)
//!         [--unit=U] --text="..."
//!   invntr claims <study>
//!
//! A claim is a journal record (`kind: "claim"`, `study: <name>`), never listed in `studies.json`'s
//! runs (reports and pages treat every listed id as a run). Its `refs` name the run and reading
//! (`@r1688:measures.p_store`), so `invntr stale` and receipts can follow it. The bound is compared
//! with the journalled number: `--unit` is checked against the unit the kernel reads for that
//! reading (the manifest, else the name, else the unit the run states beside it, marked as such);
//! a bound in another unit of the same kind is converted into the reading's unit, a unit of another
//! kind is refused and journalled as `invalid`.

use crate::instrument;
use crate::lab::{now, sha256_hex, Lab};
use crate::stale::{self, State};
use crate::units;
use anyhow::{bail, Context, Result};
use serde_json::{json, Map, Value};

pub const USAGE: &str = "invntr claim <study> --run=rNNNN --reading=<dotted key> (--at-least=X | --at-most=X | --within=lo:hi) [--unit=U] --text=\"...\"";

/// A value at a dotted path where keys may hold dots themselves (a sweep's `stats` are keyed by the
/// collect pattern, `"measures.p_store"`): the whole path first, then at each level the longest
/// key that exists. List items by index. The same lookup the published page uses.
pub fn lookup<'a>(v: &'a Value, path: &str) -> Option<&'a Value> {
    match v {
        Value::Object(o) => {
            if let Some(x) = o.get(path) {
                return Some(x);
            }
        }
        Value::Array(a) => {
            if let Ok(i) = path.parse::<usize>() {
                return a.get(i);
            }
        }
        _ => return None,
    }
    let parts: Vec<&str> = path.split('.').collect();
    for i in (1..parts.len()).rev() {
        let head = parts[..i].join(".");
        let child = match v {
            Value::Object(o) => o.get(&head),
            Value::Array(a) => head.parse::<usize>().ok().and_then(|k| a.get(k)),
            _ => None,
        };
        if let Some(c) = child {
            if let Some(x) = lookup(c, &parts[i..].join(".")) {
                return Some(x);
            }
        }
    }
    None
}

/// The unit of a reading of a record, and where it was read from. `stated` is true when neither
/// the manifest nor the name gives one and the run states it beside the number itself
/// (`values.<x>_units.<name>` or `values.<group>.<name>.unit`): weaker than a declaration.
pub struct ReadingUnit {
    pub unit: Option<String>,
    pub source: String,
    pub stated: bool,
}

const STATS: [&str; 9] = ["count", "min", "max", "mean", "sd", "p5", "p50", "p95", "missing"];

pub fn reading_unit(lab: &Lab, rec: &Value, key: &str) -> ReadingUnit {
    let manifest_of = |name: &str| instrument::find(&lab.instruments, name).ok().map(|i| i.manifest);
    if rec["kind"] == "sweep" {
        // stats.<pattern>.<statistic>: the unit of the swept reading (count and missing are counts).
        if let Some(rest) = key.strip_prefix("stats.") {
            if let Some((pat, stat)) = rest.rsplit_once('.') {
                if STATS.contains(&stat) {
                    if stat == "count" || stat == "missing" {
                        return ReadingUnit { unit: Some("1".into()), source: format!("a count of the sweep's {pat} readings"), stated: false };
                    }
                    let of = rec["of"].as_str().unwrap_or("");
                    let m = manifest_of(of);
                    let segs: Vec<&str> = pat.split('.').collect();
                    let side = units::reading_unit(of, m.as_ref(), &rec["inputs"]["base"], &segs);
                    if side.unit.is_some() {
                        return ReadingUnit { unit: side.unit, source: format!("{} (the swept reading {pat})", side.source), stated: false };
                    }
                    return ReadingUnit { unit: None, source: format!("the swept reading {pat}: {}", side.source), stated: false };
                }
            }
        }
        if key.starts_with("criterion.fraction") {
            return ReadingUnit { unit: Some("1".into()), source: "a fraction of the sweep's members".into(), stated: false };
        }
        let segs: Vec<&str> = key.split('.').collect();
        let side = units::reading_unit("sweep", None, &rec["inputs"], &segs);
        return ReadingUnit { unit: side.unit, source: side.source, stated: false };
    }
    let inst = rec["instrument"].as_str().unwrap_or("");
    let m = manifest_of(inst);
    let segs: Vec<&str> = key.split('.').collect();
    let side = units::reading_unit(inst, m.as_ref(), &rec["inputs"], &segs);
    if side.unit.is_some() {
        return ReadingUnit { unit: side.unit, source: side.source, stated: false };
    }
    if let Some((u, at)) = stated_unit(&rec["values"], key) {
        return ReadingUnit { unit: Some(u), source: format!("stated by the run beside the number ({at}); {inst}'s manifest declares no unit for it", ), stated: true };
    }
    ReadingUnit { unit: None, source: side.source, stated: false }
}

/// A unit the run states itself beside a reading: `values.<x>_units.<name>` or
/// `values.<group>.<name>.unit`, `name` the last segment of the key.
fn stated_unit(values: &Value, key: &str) -> Option<(String, String)> {
    let name = key.rsplit('.').next()?;
    for (k, g) in values.as_object()? {
        let Some(g) = g.as_object() else { continue };
        if let Some(u) = g.get(name).and_then(|x| x.get("unit")).and_then(Value::as_str).filter(|u| !u.is_empty()) {
            return Some((u.to_string(), format!("values.{k}.{name}.unit")));
        }
        if k.ends_with("_units") {
            if let Some(u) = g.get(name).and_then(Value::as_str).filter(|u| !u.is_empty()) {
                return Some((u.to_string(), format!("values.{k}.{name}")));
            }
        }
    }
    None
}

/// The claim as given (CLI flags or MCP arguments, same object).
pub fn spec_from_args(args: &[String]) -> Result<Value> {
    let study = args.first().filter(|a| !a.starts_with("--")).context(USAGE)?;
    let mut spec = json!({"study": study});
    let num = |s: &str, what: &str| -> Result<f64> { s.trim().parse::<f64>().with_context(|| format!("{what}: {s:?} is not a number")) };
    for a in &args[1..] {
        let (flag, val) = a.split_once('=').with_context(|| format!("{a}: write --flag=value. {USAGE}"))?;
        match flag {
            "--run" => spec["run"] = json!(val),
            "--reading" => spec["reading"] = json!(val),
            "--at-least" => spec["at_least"] = json!(num(val, "--at-least")?),
            "--at-most" => spec["at_most"] = json!(num(val, "--at-most")?),
            "--within" => spec["within"] = json!(val),
            "--unit" => spec["unit"] = json!(val),
            "--text" => spec["text"] = json!(val),
            _ => bail!("unknown option {flag}. {USAGE}"),
        }
    }
    Ok(spec)
}

/// (low, high) from `at_least`, `at_most` or `within` ("lo:hi" or [lo, hi], either side empty or null).
fn bounds(spec: &Value) -> Result<(Option<f64>, Option<f64>)> {
    let given = ["at_least", "at_most", "within"].iter().filter(|k| !spec[**k].is_null()).count();
    if given != 1 {
        bail!("give exactly one of --at-least, --at-most or --within ({given} given). {USAGE}");
    }
    let side = |v: Option<&Value>| -> Result<Option<f64>> {
        match v {
            None | Some(Value::Null) => Ok(None),
            Some(Value::Number(n)) => Ok(n.as_f64()),
            Some(Value::String(s)) if s.trim().is_empty() => Ok(None),
            Some(Value::String(s)) => s.trim().parse::<f64>().map(Some).with_context(|| format!("--within: {s:?} is not a number")),
            Some(x) => bail!("--within: {x} is not a number"),
        }
    };
    if let Some(x) = spec["at_least"].as_f64() {
        return Ok((Some(x), None));
    }
    if let Some(x) = spec["at_most"].as_f64() {
        return Ok((None, Some(x)));
    }
    let (lo, hi) = match &spec["within"] {
        Value::String(s) => {
            let (a, b) = s.split_once(':').context("--within=low:high (leave one side empty for no limit)")?;
            (side(Some(&json!(a)))?, side(Some(&json!(b)))?)
        }
        Value::Array(a) if a.len() == 2 => (side(a.first())?, side(a.get(1))?),
        v => bail!("within: \"low:high\" or [low, high], not {v}"),
    };
    if lo.is_none() && hi.is_none() {
        bail!("--within needs a low side, a high side or both");
    }
    if let (Some(a), Some(b)) = (lo, hi) {
        if !(b >= a) {
            bail!("--within={a}:{b}: the high side is below the low side");
        }
    }
    Ok((lo, hi))
}

/// Records a claim and evaluates it. Usage errors (no study, no bound, no text) are errors; what
/// the lab refuses (no such run, a run that did not finish, no such reading, a unit of another
/// kind) is journalled as an `invalid` claim, as a refused run is.
pub fn record(lab: &Lab, spec: &Value) -> Result<Value> {
    let study = spec["study"].as_str().context("a claim needs \"study\"")?.trim().to_string();
    let studies = lab.studies()?;
    let Some(st) = studies.iter().find(|s| s["name"] == study.as_str()) else {
        let names: Vec<String> = studies.iter().filter_map(|s| s["name"].as_str().map(|n| format!("{n:?}"))).collect();
        bail!("no study called {study:?}; the studies are: {}", names.join(", "));
    };
    let run = spec["run"].as_str().context("a claim needs --run=rNNNN: the run it is tied to")?.trim().to_string();
    let reading = spec["reading"].as_str().context("a claim needs --reading=<dotted key>: the reading of the run it is about")?.trim().to_string();
    let text = spec["text"].as_str().map(str::trim).filter(|t| !t.is_empty()).context("a claim needs --text=\"...\": what is asserted, in words")?.to_string();
    let (lo, hi) = bounds(spec)?;
    let unit = spec["unit"].as_str().map(str::trim).filter(|u| !u.is_empty()).map(String::from);

    let id = lab.next_id()?;
    let mut inputs = json!({"run": run, "reading": reading, "text": text});
    if let Some(x) = lo {
        inputs["at_least"] = json!(x);
    }
    if let Some(x) = hi {
        inputs["at_most"] = json!(x);
    }
    if let Some(u) = &unit {
        inputs["unit"] = json!(u);
    }
    let mut rec = json!({"id": id, "kind": "claim", "time": now(), "instrument": "claim", "version": env!("CARGO_PKG_VERSION"),
        "study": study, "inputs": inputs, "refs": [{"input": "run", "ref": format!("@{run}:{reading}"), "run": run}]});
    let finish = |mut rec: Value, status: &str, error: Option<String>, hint: Option<&str>| -> Result<Value> {
        rec["status"] = json!(status);
        if let Some(e) = error {
            rec["error"] = json!(e);
        }
        if let Some(h) = hint {
            rec["hint"] = json!(h);
        }
        if status == "ok" {
            rec["output_hash"] = json!(sha256_hex(serde_json::to_string(&rec["values"])?.as_bytes()));
        }
        lab.append(&rec)?;
        Ok(rec)
    };
    let r = match lab.find_run(&run) {
        Ok(r) => r,
        Err(e) => return finish(rec, "invalid", Some(format!("{e:#}")), Some("invntr_journal lists the runs")),
    };
    if r["status"] != "ok" {
        return finish(rec, "invalid", Some(format!("{run} did not finish ({}): a claim is tied to a run that did", r["status"].as_str().unwrap_or("?"))), None);
    }
    if matches!(r["kind"].as_str(), Some("claim") | Some("review") | Some("import")) {
        return finish(rec, "invalid", Some(format!("{run} is a {} record, not a run: tie the claim to the run that made the number", r["kind"].as_str().unwrap_or(""))), None);
    }
    let Some(v) = lookup(&r["values"], &reading) else {
        let keys: Vec<String> = r["values"].as_object().map(|m| m.keys().take(40).cloned().collect()).unwrap_or_default();
        return finish(rec, "invalid", Some(format!("{run} has no reading '{reading}'; its readings start: {}", keys.join(", "))), Some("dotted keys reach inside a reading (measures.p_store, stats.measures.p_store.p5)"));
    };
    let Some(x) = v.as_f64() else {
        return finish(rec, "invalid", Some(format!("{run}:{reading} is {}, not a number: name one number inside it", match v { Value::Array(_) => "a list", Value::Object(_) => "a group of readings", Value::Bool(_) => "yes/no", Value::String(_) => "text", _ => "empty" })), None);
    };
    let ru = reading_unit(lab, &r, &reading);
    let from = json!({"unit": ru.unit, "source": ru.source, "stated_by_run": ru.stated});
    let mut check = json!({"from": from});
    let (mut blo, mut bhi) = (lo, hi);
    match &unit {
        None => {
            check["status"] = json!("none");
            check["why"] = json!(match &ru.unit {
                Some(u) if u == "1" => "the claim gives no unit, and the reading is a plain number (no unit): the bound is compared with it as it is".to_string(),
                Some(u) => format!("the claim gives no unit: its bound is compared with the journalled number as it is, which is in {u}"),
                None => "the claim gives no unit and the reading's unit is not known: the bound is compared with the journalled number as it is".into(),
            });
        }
        Some(cu) => {
            let parsed = match units::parse(cu) {
                Ok(p) => p,
                Err(e) => return finish(rec, "invalid", Some(format!("--unit={cu}: {e}")), Some("units: SI and mm, MPa, µW (or uW), %, ... with prefixes; invntr units parse <unit>")),
            };
            match ru.unit.as_deref().map(|u| (u, units::parse(u))) {
                None => {
                    check["status"] = json!("unchecked");
                    check["why"] = json!(format!("the reading's unit is not known ({}): the bound in {cu} is compared with the journalled number as it is", ru.source));
                }
                Some((u, Err(e))) => {
                    check["status"] = json!("unchecked");
                    check["why"] = json!(format!("the reading's unit '{u}' is not understood ({e}): the bound is compared as it is"));
                }
                Some((u, Ok(rp))) => {
                    if parsed.identical(&rp) {
                        check["status"] = json!("checked");
                    } else if parsed.same_kind(&rp) {
                        let k = parsed.factor(&rp);
                        blo = lo.map(|b| parsed.convert(b, &rp));
                        bhi = hi.map(|b| parsed.convert(b, &rp));
                        check["status"] = json!("converted");
                        check["factor"] = json!(k);
                        check["why"] = json!(format!("the bound in {cu} is converted into the reading's {u} (x {k})"));
                    } else {
                        let msg = format!("--unit={cu} is {} but {run}:{reading} is {} in {u} ({}): no conversion turns one into the other; check that this is the reading you meant",
                            units::kind(&parsed.dims), units::kind(&rp.dims), ru.source);
                        rec["values"] = json!({"value": x, "unit_check": {"status": "refused", "from": from, "to": cu, "why": msg}});
                        return finish(rec, "invalid", Some(msg), Some("give the bound in the reading's unit, or name the reading the claim is about"));
                    }
                    if ru.stated {
                        check["why"] = json!(format!("{}checked against the unit the run states beside the number (its manifest declares none)", check["why"].as_str().map(|w| format!("{w}; ")).unwrap_or_default()));
                    }
                }
            }
            check["to"] = json!(cu);
        }
    }
    let holds = blo.is_none_or(|l| x >= l) && bhi.is_none_or(|h| x <= h);
    let rel = |num: f64, den: f64| if den.abs() > 0.0 { num / den.abs() } else { num };
    let margins: Vec<f64> = [blo.map(|l| rel(x - l, l)), bhi.map(|h| rel(h - x, h))].into_iter().flatten().collect();
    let margin = margins.iter().cloned().fold(f64::INFINITY, f64::min);
    let in_study = st["runs"].as_array().is_some_and(|a| a.iter().any(|y| y == run.as_str()));
    let mut values = json!({"value": x, "holds": holds, "bound": {"min": blo, "max": bhi}, "unit": ru.unit, "unit_check": check,
        "margin_rel": margin, "run_kind": r["kind"], "run_instrument": if r["kind"] == "sweep" { r["of"].clone() } else { r["instrument"].clone() },
        "run_in_study": in_study});
    if !in_study {
        values["warning"] = json!(format!("{run} is not one of the study's runs"));
    }
    rec["values"] = values;
    finish(rec, "ok", None, None)
}

/// The claims of a study, newest last, from the journal.
pub fn of_study(journal: &[Value], study: &str) -> Vec<Value> {
    journal.iter().filter(|r| r["kind"] == "claim" && r["study"] == study).cloned().collect()
}

/// `invntr claims <study>`: each claim with its evaluation, the bound run's stale state, and the
/// verdict of the latest review that checked it.
pub fn list(lab: &Lab, study: &str) -> Result<Value> {
    if !lab.studies()?.iter().any(|s| s["name"] == study) {
        bail!("no study called {study:?}");
    }
    let journal = lab.journal()?;
    let verdicts = stale::compute(lab, &journal);
    let review = journal.iter().rev().find(|r| r["kind"] == "review" && r["study"] == study && r["status"] == "ok");
    let mut out = vec![];
    for c in of_study(&journal, study) {
        let id = c["id"].as_str().unwrap_or("");
        let run = c["inputs"]["run"].as_str().unwrap_or("");
        let mut v = json!({"claim": id, "status": c["status"], "text": c["inputs"]["text"], "run": run, "reading": c["inputs"]["reading"]});
        if c["status"] == "ok" {
            let x = &c["values"];
            v["value"] = x["value"].clone();
            v["unit"] = x["unit"].clone();
            v["bound"] = x["bound"].clone();
            v["holds"] = x["holds"].clone();
            v["unit_check"] = x["unit_check"]["status"].clone();
            v["run_state"] = json!(match verdicts.get(run).map(|s| s.state) {
                Some(State::Stale) => "stale",
                Some(State::Unknown) => "cannot check",
                Some(State::Current) => "current",
                None => "not judged",
            });
        } else {
            v["error"] = c["error"].clone();
        }
        if let Some(rv) = review {
            if let Some(e) = rv["values"]["checked"]["claims"].as_array().and_then(|a| a.iter().find(|e| e["claim"] == id)) {
                v["review"] = json!({"review": rv["id"], "verdict": e["verdict"], "checked": e["checked"]});
            }
        }
        out.push(v);
    }
    let n = |f: &dyn Fn(&Value) -> bool| out.iter().filter(|c| f(c)).count();
    Ok(json!({"study": study, "claims": out.clone(), "ok": n(&|c| c["status"] == "ok"), "holding": n(&|c| c["holds"] == true), "failing": n(&|c| c["holds"] == false), "invalid": n(&|c| c["status"] != "ok")}))
}

/// The claim as the MCP tool takes it (the same object `spec_from_args` builds).
pub fn spec_from_mcp(args: &Value) -> Value {
    let mut spec = Map::new();
    for k in ["study", "run", "reading", "at_least", "at_most", "within", "unit", "text"] {
        if let Some(v) = args.get(k).filter(|v| !v.is_null()) {
            spec.insert(k.into(), v.clone());
        }
    }
    Value::Object(spec)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lookup_takes_keys_with_dots() {
        let v = json!({"stats": {"measures.p_store": {"p5": 1.5}}, "a": {"b": [10, {"c": 3}]}, "x.y": 4});
        assert_eq!(lookup(&v, "stats.measures.p_store.p5"), Some(&json!(1.5)));
        assert_eq!(lookup(&v, "a.b.1.c"), Some(&json!(3)));
        assert_eq!(lookup(&v, "a.b.0"), Some(&json!(10)));
        assert_eq!(lookup(&v, "x.y"), Some(&json!(4)));
        assert_eq!(lookup(&v, "a.nope"), None);
    }

    #[test]
    fn bounds_parse() {
        assert_eq!(bounds(&json!({"at_least": 3.0})).unwrap(), (Some(3.0), None));
        assert_eq!(bounds(&json!({"within": "1:"})).unwrap(), (Some(1.0), None));
        assert_eq!(bounds(&json!({"within": [null, 2]})).unwrap(), (None, Some(2.0)));
        assert!(bounds(&json!({"within": "3:1"})).is_err());
        assert!(bounds(&json!({"at_least": 1, "at_most": 2})).is_err());
    }
}
