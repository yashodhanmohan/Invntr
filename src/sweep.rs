//! Sweeps: one instrument run many times from a base set of inputs, over a grid or seeded random
//! draws, every member an ordinary journalled run; the sweep itself one journalled record
//! (`kind: "sweep"`) with its members, a table of varied inputs and collected readings, the
//! statistics of each reading, and the fraction that meets a criterion.
//!
//! The spec (MCP arguments; the CLI builds the same object):
//! ```json
//! {"instrument": "strip",
//!  "base": {...}, "base_run": "r0550",           // base inputs: a run's, then these on top
//!  "grid": {"alpha_deg": [5.7, 6.3], "thickness_m": {"from": 7.7e-5, "to": 8.3e-5, "n": 3}},
//!  "random": {"thickness_m": {"normal": [8e-5, 1e-6]}, "precompressions.0": {"uniform": [0.009, 0.011]}},
//!  "count": 400, "seed": 1,                        // draws per grid point; same seed, same draws
//!  "collect": ["cases.*.natural_frequency_Hz"],    // dotted paths, * is one segment
//!  "within": [{"path": "cases.*.natural_frequency_Hz", "min": 24.18, "max": 25.16}],
//!  "jobs": 8, "study": "HV-1 tolerances"}
//! ```
//! Paths are dotted into nested inputs and lists (`study.thickness`, `precompressions.0`). Grid
//! combinations run with the first path (in sorted order) outermost; random draws are taken in
//! member order, paths in sorted order, all before any member starts, so the jobs count never
//! changes a draw.

use crate::instrument::{self, Fingerprint, Instrument};
use crate::lab::{now, sha256_hex, Admission, Lab};
use crate::run::{self, Plan};
use anyhow::{bail, Context, Result};
use serde_json::{json, Map, Value};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::Instant;

const MAX_MEMBERS: usize = 20_000;

/// xoshiro256** seeded through splitmix64: small, fast, and the same on every machine.
struct Rng([u64; 4]);

impl Rng {
    fn new(seed: u64) -> Rng {
        let mut z = seed;
        let mut next = || {
            z = z.wrapping_add(0x9E37_79B9_7F4A_7C15);
            let mut x = z;
            x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            x ^ (x >> 31)
        };
        Rng([next(), next(), next(), next()])
    }
    fn next_u64(&mut self) -> u64 {
        let s = &mut self.0;
        let out = s[1].wrapping_mul(5).rotate_left(7).wrapping_mul(9);
        let t = s[1] << 17;
        s[2] ^= s[0];
        s[3] ^= s[1];
        s[1] ^= s[2];
        s[0] ^= s[3];
        s[2] ^= t;
        s[3] = s[3].rotate_left(45);
        out
    }
    /// Uniform on (0, 1), never 0 or 1.
    fn unit(&mut self) -> f64 {
        ((self.next_u64() >> 11) as f64 + 0.5) / (1u64 << 53) as f64
    }
    /// Standard normal by Box-Muller (one of the pair; the other is dropped, so each draw takes
    /// exactly two uniforms and the sequence is easy to reproduce elsewhere).
    fn normal(&mut self) -> f64 {
        let (u1, u2) = (self.unit(), self.unit());
        (-2.0 * u1.ln()).sqrt() * (2.0 * std::f64::consts::PI * u2).cos()
    }
}

enum Dist {
    Uniform(f64, f64),
    Normal(f64, f64),
}

impl Dist {
    fn parse(path: &str, v: &Value) -> Result<Dist> {
        let pair = |k: &str| -> Option<(f64, f64)> {
            let a = v.get(k)?.as_array()?;
            Some((a.first()?.as_f64()?, a.get(1)?.as_f64()?))
        };
        if let Some((lo, hi)) = pair("uniform") {
            if !(hi > lo) {
                bail!("random '{path}': uniform needs [low, high] with high > low, got [{lo}, {hi}]");
            }
            return Ok(Dist::Uniform(lo, hi));
        }
        if let Some((m, sd)) = pair("normal") {
            if !(sd > 0.0) {
                bail!("random '{path}': normal needs [mean, standard deviation] with sd > 0, got [{m}, {sd}]");
            }
            return Ok(Dist::Normal(m, sd));
        }
        bail!("random '{path}': give {{\"uniform\": [low, high]}} or {{\"normal\": [mean, sd]}}, got {v}")
    }
    fn draw(&self, rng: &mut Rng) -> f64 {
        match *self {
            Dist::Uniform(lo, hi) => lo + (hi - lo) * rng.unit(),
            Dist::Normal(m, sd) => m + sd * rng.normal(),
        }
    }
}

fn grid_values(path: &str, v: &Value) -> Result<Vec<Value>> {
    if let Some(a) = v.as_array() {
        if a.is_empty() {
            bail!("grid '{path}' has no values");
        }
        return Ok(a.clone());
    }
    let (Some(a), Some(b), Some(n)) = (v["from"].as_f64(), v["to"].as_f64(), v["n"].as_u64()) else {
        bail!("grid '{path}': give a list of values or {{\"from\": a, \"to\": b, \"n\": count}}, got {v}");
    };
    if n < 1 {
        bail!("grid '{path}': n must be at least 1");
    }
    Ok((0..n).map(|i| json!(if n == 1 { a } else { a + (b - a) * i as f64 / (n - 1) as f64 })).collect())
}

/// Sets the value at a dotted path. Intermediate objects and list items must exist; the last
/// segment may add a key to an object but must index inside a list.
pub fn set_path(v: &mut Value, path: &str, x: Value) -> Result<()> {
    let parts: Vec<&str> = path.split('.').collect();
    let mut cur = v;
    for (n, part) in parts.iter().enumerate() {
        let last = n + 1 == parts.len();
        let here = parts[..n].join(".");
        cur = match cur {
            Value::Array(a) => {
                let i: usize = part.parse().with_context(|| format!("'{path}': {here} is a list; '{part}' is not an index"))?;
                let len = a.len();
                a.get_mut(i).with_context(|| format!("'{path}': {here} has {len} items; index {i} is past the end"))?
            }
            Value::Object(o) => {
                if last {
                    o.insert(part.to_string(), x);
                    return Ok(());
                }
                o.get_mut(*part).with_context(|| format!("'{path}': the base inputs have no '{}'", parts[..=n].join(".")))?
            }
            _ => bail!("'{path}': {here} is a single value, not a list or an object"),
        };
        if last {
            *cur = x;
            return Ok(());
        }
    }
    Ok(())
}

/// Every value at a dotted path, `*` standing for each key of an object or item of a list.
/// A key holding dots is tried whole first.
pub fn get_all<'a>(v: &'a Value, path: &str) -> Vec<&'a Value> {
    if !path.contains('*') {
        if let Some(x) = crate::present::at(v, path) {
            return vec![x];
        }
        return vec![];
    }
    let mut cur = vec![v];
    for part in path.split('.') {
        let mut next = vec![];
        for c in cur {
            if part == "*" {
                match c {
                    Value::Object(o) => next.extend(o.values()),
                    Value::Array(a) => next.extend(a.iter()),
                    _ => {}
                }
            } else if let Some(x) = match part.parse::<usize>() {
                Ok(i) if c.is_array() => c.get(i),
                _ => c.get(part),
            } {
                next.push(x);
            }
        }
        cur = next;
    }
    cur
}

/// Count, min, max, mean, standard deviation (n - 1), and the 5th, 50th and 95th percentiles by
/// linear interpolation between order statistics (numpy's default, Hyndman-Fan type 7).
pub fn stats(xs: &[f64]) -> Value {
    let n = xs.len();
    if n == 0 {
        return json!({"count": 0});
    }
    let mut s = xs.to_vec();
    s.sort_by(|a, b| a.total_cmp(b));
    let mean = s.iter().sum::<f64>() / n as f64;
    let sd = if n > 1 { (s.iter().map(|x| (x - mean).powi(2)).sum::<f64>() / (n - 1) as f64).sqrt() } else { 0.0 };
    let q = |p: f64| {
        let h = (n - 1) as f64 * p;
        let lo = h.floor() as usize;
        let hi = (lo + 1).min(n - 1);
        s[lo] + (h - lo as f64) * (s[hi] - s[lo])
    };
    json!({"count": n, "min": s[0], "max": s[n - 1], "mean": mean, "sd": sd, "p5": q(0.05), "p50": q(0.5), "p95": q(0.95)})
}

/// Wilson score interval (95 %) for k successes in n trials.
fn wilson(k: usize, n: usize) -> (f64, f64) {
    if n == 0 {
        return (0.0, 1.0);
    }
    let (z, nf) = (1.959_963_984_540_054_f64, n as f64);
    let p = k as f64 / nf;
    let d = 1.0 + z * z / nf;
    let c = (p + z * z / (2.0 * nf)) / d;
    let h = z * (p * (1.0 - p) / nf + z * z / (4.0 * nf * nf)).sqrt() / d;
    ((c - h).max(0.0), (c + h).min(1.0))
}

fn strings(v: &Value) -> Vec<String> {
    match v {
        Value::String(s) => vec![s.clone()],
        Value::Array(a) => a.iter().filter_map(|x| x.as_str().map(String::from)).collect(),
        _ => vec![],
    }
}

fn criteria(v: &Value) -> Result<Vec<(String, Option<f64>, Option<f64>)>> {
    let list: Vec<Value> = match v {
        Value::Null => vec![],
        Value::Array(a) => a.clone(),
        o @ Value::Object(_) => vec![o.clone()],
        _ => bail!("\"within\" is {{\"path\", \"min\", \"max\"}} or a list of them"),
    };
    list.iter()
        .map(|c| {
            let p = c["path"].as_str().context("each \"within\" criterion needs a \"path\"")?.to_string();
            let (lo, hi) = (c["min"].as_f64(), c["max"].as_f64());
            if lo.is_none() && hi.is_none() {
                bail!("criterion on '{p}' needs \"min\", \"max\" or both");
            }
            Ok((p, lo, hi))
        })
        .collect()
}

/// A failed sweep that ran no member: journalled like any refused or invalid run.
fn refuse(lab: &Lab, id: &str, name: &str, spec: &Value, status: &str, error: String, hint: &str) -> Result<Value> {
    refuse_as(lab, id, name, spec, status, error, hint, None)
}

/// [`refuse`], with the record's `"refusal"` when the instrument's folder is not closed (issue #42).
#[allow(clippy::too_many_arguments)]
fn refuse_as(lab: &Lab, id: &str, name: &str, spec: &Value, status: &str, error: String, hint: &str, refusal: Option<&str>) -> Result<Value> {
    let mut rec = json!({"id": id, "kind": "sweep", "time": now(), "instrument": "sweep", "of": name, "version": env!("CARGO_PKG_VERSION"),
        "inputs": spec, "status": status, "error": error, "hint": hint});
    if let Some(r) = refusal {
        rec["refusal"] = json!(r);
    }
    lab.append(&rec)?;
    Ok(rec)
}

/// Runs the sweep. `progress` prints a line to stderr as members finish (the CLI; never MCP).
pub fn sweep(lab: &Lab, spec: &Value, progress: bool) -> Result<Value> {
    let name = spec["instrument"].as_str().context("a sweep needs \"instrument\"")?;
    lab.may(name, "be swept")?;
    let inst = instrument::find(&lab.instruments, name)?;
    let id = lab.next_id()?;
    let started = Instant::now();

    // The gate, once: an un-admitted instrument is one refused sweep, not N refused runs.
    // The sweep's record keeps the fingerprint it was let through on, with that read's version.
    // Not closed (issue #42): one refused sweep, recorded, as for the gate below.
    let fp = match inst.fingerprint() {
        Ok(fp) => fp,
        Err(e) => match instrument::unclosed_code(&e) {
            Some(code) => {
                return refuse_as(lab, &id, name, spec, "refused", format!("{e:#}"), crate::run::UNCLOSED_HINT, Some(code));
            }
            None => return Err(e),
        },
    };
    let why = match lab.register()?.judge(&inst.name, Ok(&fp.hash)) {
        Admission::Admitted => None,
        Admission::NotAdmitted => Some("has not passed its selftest"),
        Admission::Changed { .. } | Admission::Unhashable(_) => Some("changed since it passed its selftest"),
    };
    if let Some(why) = why {
        return refuse(lab, &id, name, spec, "refused", format!("{name} {why}"), &format!("run invntr_selftest with instrument \"{name}\""));
    }
    match plan(lab, &inst, spec) {
        Ok(p) => run_members(lab, &inst, spec, &id, &fp, p, started, progress),
        Err(e) => refuse(lab, &id, name, spec, "invalid", format!("{e:#}"), "fix the sweep's spec; paths are dotted into the inputs (study.thickness, precompressions.0)"),
    }
}

struct SweepPlan {
    base: Value,
    varied: Vec<String>,
    members: Vec<Value>,
    draws: Vec<Map<String, Value>>,
    collect: Vec<String>,
    within: Vec<(String, Option<f64>, Option<f64>)>,
    jobs: usize,
    seed: u64,
    count: usize,
    /// The unit check of the base's references (each member also records its own).
    base_units: Vec<Value>,
}

fn plan(lab: &Lab, inst: &Instrument, spec: &Value) -> Result<SweepPlan> {
    // Base: a run's inputs (in this lab), then the given base on top, then schema defaults.
    let mut base = Map::new();
    if let Some(r) = spec["base_run"].as_str() {
        let rec = lab.find_run(r)?;
        if rec["instrument"] != inst.name.as_str() {
            bail!("base_run {r} is a run of {}, not {}", rec["instrument"].as_str().unwrap_or("?"), inst.name);
        }
        base = rec["inputs"].as_object().cloned().unwrap_or_default();
    }
    if let Some(b) = spec["base"].as_object() {
        base.extend(b.clone());
    } else if !spec["base"].is_null() {
        bail!("\"base\" must be an object of inputs");
    }
    let props = inst.properties();
    for (k, s) in &props {
        if !base.contains_key(k) {
            if let Some(d) = s.get("default") {
                base.insert(k.clone(), d.clone());
            }
        }
    }
    let base = Value::Object(base);
    let mut base_units = vec![];
    // References in the base are resolved by every member; a unit mismatch would fail them all,
    // so it stops the sweep before any member runs.
    if run::references(&base).iter().any(|r| r["ref"].as_str().is_some_and(|s| s.contains(':'))) {
        let (_, units, mismatches) = run::check_refs(lab, inst, &base)?;
        if !mismatches.is_empty() {
            bail!("{}. {}", mismatches.join("; "), run::UNITS_HINT);
        }
        base_units = units;
    }

    let empty = Map::new();
    let grid = spec["grid"].as_object().unwrap_or(&empty);
    let random = spec["random"].as_object().unwrap_or(&empty);
    if grid.is_empty() && random.is_empty() {
        bail!("nothing to vary: give \"grid\" or \"random\"");
    }
    let mut varied = vec![];
    for path in grid.keys().chain(random.keys()) {
        let top = path.split('.').next().unwrap_or("");
        if !props.contains_key(top) {
            let allowed: Vec<_> = props.keys().cloned().collect();
            bail!("'{path}': {} has no input '{top}'; it has: {}", inst.name, allowed.join(", "));
        }
        if grid.contains_key(path) && random.contains_key(path) {
            bail!("'{path}' is in both grid and random");
        }
        set_path(&mut base.clone(), path, Value::Null)?;
        varied.push(path.clone());
    }
    let axes: Vec<(String, Vec<Value>)> = grid.iter().map(|(p, v)| Ok((p.clone(), grid_values(p, v)?))).collect::<Result<_>>()?;
    let dists: Vec<(String, Dist)> = random.iter().map(|(p, v)| Ok((p.clone(), Dist::parse(p, v)?))).collect::<Result<_>>()?;
    let count = match spec["count"].as_u64() {
        Some(c) if c >= 1 => c as usize,
        Some(_) => bail!("\"count\" must be at least 1"),
        None if dists.is_empty() => 1,
        None => bail!("random draws need \"count\" (how many) and, to reproduce them, \"seed\""),
    };
    let seed = spec["seed"].as_u64().unwrap_or(0);
    let combos: usize = axes.iter().map(|(_, v)| v.len()).product();
    let total = combos * count;
    if total > MAX_MEMBERS {
        bail!("{total} members is more than the {MAX_MEMBERS} a sweep may run; use a coarser grid or fewer draws");
    }
    let mut rng = Rng::new(seed);
    let mut members = vec![];
    let mut draws = vec![];
    for c in 0..combos {
        // Mixed radix, first axis outermost.
        let mut point = Map::new();
        let mut rem = c;
        let mut idx = vec![0; axes.len()];
        for (k, (_, vals)) in axes.iter().enumerate().rev() {
            idx[k] = rem % vals.len();
            rem /= vals.len();
        }
        for (k, (p, vals)) in axes.iter().enumerate() {
            point.insert(p.clone(), vals[idx[k]].clone());
        }
        for _ in 0..count {
            let mut d = point.clone();
            for (p, dist) in &dists {
                d.insert(p.clone(), json!(dist.draw(&mut rng)));
            }
            let mut inputs = base.clone();
            for (p, x) in &d {
                set_path(&mut inputs, p, x.clone())?;
            }
            members.push(inputs);
            draws.push(d);
        }
    }
    let collect = strings(&spec["collect"]);
    let within = criteria(&spec["within"])?;
    let jobs = spec["jobs"].as_u64().unwrap_or(1).clamp(1, 64) as usize;
    Ok(SweepPlan { base, varied, members, draws, collect, within, jobs, seed, count, base_units })
}

#[allow(clippy::too_many_arguments)]
fn run_members(lab: &Lab, inst: &Instrument, spec: &Value, id: &str, fp: &Fingerprint, p: SweepPlan, started: Instant, progress: bool) -> Result<Value> {
    let n = p.members.len();
    let results: Mutex<Vec<Option<std::result::Result<Value, String>>>> = Mutex::new((0..n).map(|_| None).collect());
    let member_plan = json!({
        "members": n, "collect": p.collect, "varied": p.varied,
        "within": p.within.iter().map(|(path, lo, hi)| json!({"path": path, "min": lo, "max": hi})).collect::<Vec<_>>(),
        "study": spec["study"],
    });
    // One version (issue #11, rule 10): every member runs the files the sweep was let through on.
    let pin = run::Pin { of: "sweep", hash: fp.hash.clone(), version: fp.version.clone() };
    let next = AtomicUsize::new(0);
    let done = AtomicUsize::new(0);
    std::thread::scope(|s| {
        for _ in 0..p.jobs.min(n) {
            s.spawn(|| loop {
                let i = next.fetch_add(1, Ordering::SeqCst);
                if i >= n {
                    break;
                }
                let r = run::execute(lab, inst, &p.members[i], Plan { sweep: Some(id.to_string()), sweep_plan: Some(member_plan.clone()), pin: Some(&pin), ..Default::default() }).map_err(|e| format!("{e:#}"));
                results.lock().unwrap()[i] = Some(r);
                let d = done.fetch_add(1, Ordering::SeqCst) + 1;
                if progress && (d == n || d % 10 == 0) {
                    eprintln!("sweep {id}: {d}/{n} members done");
                }
            });
        }
    });
    let results: Vec<std::result::Result<Value, String>> = results.into_inner().unwrap().into_iter().map(|r| r.unwrap_or_else(|| Err("never ran".into()))).collect();

    let mut member_ids = vec![];
    let mut table = Map::new();
    let mut csv_rows = vec![];
    let mut readings: Vec<Vec<f64>> = vec![vec![]; p.collect.len()];
    let mut missing = vec![0usize; p.collect.len()];
    let mut inputs_seen: Vec<Vec<f64>> = vec![vec![]; p.varied.len()];
    let (mut ok, mut by_status, mut errors) = (0usize, Map::new(), Vec::<Value>::new());
    let mut judged = 0usize;
    let mut meeting = 0usize;
    for (i, r) in results.iter().enumerate() {
        let (rid, status, values, err) = match r {
            Ok(rec) => (rec["id"].as_str().unwrap_or("").to_string(), rec["status"].as_str().unwrap_or("").to_string(), rec["values"].clone(), rec["error"].as_str().map(String::from)),
            Err(e) => (String::new(), "error".to_string(), Value::Null, Some(e.clone())),
        };
        if !rid.is_empty() {
            member_ids.push(json!(rid));
        }
        let mut row = Map::new();
        row.insert("n".into(), json!(i + 1));
        row.insert("status".into(), json!(status));
        for (k, path) in p.varied.iter().enumerate() {
            let x = p.draws[i].get(path).cloned().unwrap_or(Value::Null);
            if let Some(f) = x.as_f64() {
                inputs_seen[k].push(f);
            }
            row.insert(path.clone(), x);
        }
        if status == "ok" {
            ok += 1;
            for (k, pat) in p.collect.iter().enumerate() {
                let got = get_all(&values, pat);
                let nums: Vec<f64> = got.iter().filter_map(|x| x.as_f64()).collect();
                if nums.is_empty() {
                    missing[k] += 1;
                }
                readings[k].extend(&nums);
                row.insert(pat.clone(), match got.len() {
                    0 => Value::Null,
                    1 => got[0].clone(),
                    _ => json!(got),
                });
            }
            if !p.within.is_empty() {
                judged += 1;
                let meets = p.within.iter().all(|(path, lo, hi)| {
                    let got = get_all(&values, path);
                    !got.is_empty() && got.iter().all(|x| x.as_f64().is_some_and(|f| lo.is_none_or(|l| f >= l) && hi.is_none_or(|h| f <= h)))
                });
                if meets {
                    meeting += 1;
                }
                row.insert("meets".into(), json!(meets));
            }
        } else {
            *by_status.entry(status.clone()).or_insert(json!(0)) = json!(by_status.get(&status).and_then(Value::as_u64).unwrap_or(0) + 1);
            if let Some(e) = &err {
                if errors.len() < 10 && !errors.iter().any(|x| x["error"] == e.as_str()) {
                    errors.push(json!({"run": rid, "error": e}));
                }
                row.insert("error".into(), json!(e));
            }
        }
        csv_rows.push((rid.clone(), row.clone()));
        let key = if rid.is_empty() { format!("member_{}", i + 1) } else { rid };
        table.insert(key, Value::Object(row));
    }
    let failed = n - ok;

    let mut st = Map::new();
    for (k, pat) in p.collect.iter().enumerate() {
        let mut s = stats(&readings[k]);
        s["missing"] = json!(missing[k]);
        st.insert(pat.clone(), s);
    }
    let mut ist = Map::new();
    for (k, path) in p.varied.iter().enumerate() {
        ist.insert(path.clone(), stats(&inputs_seen[k]));
    }
    let mut warnings = vec![];
    if failed > 0 {
        warnings.push(json!(format!("{failed} of {n} members did not finish ({}); they are counted, not dropped", by_status.iter().map(|(k, v)| format!("{v} {k}")).collect::<Vec<_>>().join(", "))));
    }
    // Members refused because the files changed (rule 10): the first one's files say what to.
    let other: Vec<&Value> = results.iter().filter_map(|r| r.as_ref().ok()).filter(|r| r["refusal"] == run::OTHER_VERSION).collect();
    if let Some(first) = other.first() {
        let now = pin.moved(&inst.name, first["version"].as_str().unwrap_or("?"), first["instrument_hash"].as_str().unwrap_or(""));
        let (were, kept) = (if other.len() == 1 { "was" } else { "were" }, if ok == 1 { "member is" } else { "members are" });
        warnings.push(json!(format!("{} of {n} members {were} refused because the instrument's files changed during the sweep: {now}. A sweep runs one version: its {ok} finished {kept} kept; run the sweep again for the rest", other.len())));
    }
    for (k, pat) in p.collect.iter().enumerate() {
        if missing[k] > 0 {
            warnings.push(json!(format!("{} finished members have no reading '{pat}'", missing[k])));
        }
    }
    let mut values = json!({
        "members": n, "completed": ok, "failed": failed, "failed_by_status": by_status,
        "varied": p.varied, "collected": p.collect, "stats": st, "input_stats": ist,
        "table": table, "warnings": warnings,
    });
    if !errors.is_empty() {
        values["errors"] = json!(errors);
    }
    if !p.within.is_empty() {
        let (lo, hi) = wilson(meeting, judged);
        values["criterion"] = json!({
            "within": p.within.iter().map(|(path, lo, hi)| json!({"path": path, "min": lo, "max": hi})).collect::<Vec<_>>(),
            "meeting": meeting, "judged": judged,
            "fraction": if judged > 0 { json!(meeting as f64 / judged as f64) } else { Value::Null },
            "fraction_of_all": meeting as f64 / n as f64,
            "fraction_ci95": [lo, hi],
            "denominator": "fraction: of the members that finished; fraction_of_all: of every member, unfinished ones counted as not meeting; ci95: Wilson score interval on fraction",
        });
    }

    // The table as CSV, in member order: what a person opens in a spreadsheet.
    let mut cols: Vec<String> = vec!["n".into(), "run".into(), "status".into()];
    cols.extend(p.varied.iter().cloned());
    cols.extend(p.collect.iter().cloned());
    if !p.within.is_empty() {
        cols.push("meets".into());
    }
    cols.push("error".into());
    let cell = |v: &Value| -> String {
        let s = match v {
            Value::Null => String::new(),
            Value::String(s) => s.clone(),
            other => other.to_string(),
        };
        if s.contains([',', '"', '\n']) { format!("\"{}\"", s.replace('"', "\"\"")) } else { s }
    };
    let mut csv = cols.iter().map(|c| cell(&json!(c))).collect::<Vec<_>>().join(",") + "\n";
    for (rid, row) in &csv_rows {
        let line: Vec<String> = cols.iter().map(|c| if c == "run" { cell(&json!(rid)) } else { cell(row.get(c).unwrap_or(&Value::Null)) }).collect();
        csv += &(line.join(",") + "\n");
    }
    let mut files = Map::new();
    files.insert("table.csv".into(), json!(lab.put(csv.as_bytes())?));

    let mut inputs = spec.clone();
    inputs["base"] = p.base.clone();
    inputs["seed"] = json!(p.seed);
    inputs["count"] = json!(p.count);
    inputs["jobs"] = json!(p.jobs);
    let canonical = serde_json::to_string(&json!({"values": values, "files": files}))?;
    let mut rec = json!({
        "id": id, "kind": "sweep", "time": now(), "instrument": "sweep", "of": inst.name, "version": env!("CARGO_PKG_VERSION"),
        "swept_version": fp.version, "swept_instrument_hash": fp.hash, "inputs": inputs,
        "members": member_ids, "values": values, "files": files, "input_files": {},
        "output_hash": sha256_hex(canonical.as_bytes()),
        "duration_s": (started.elapsed().as_secs_f64() * 1000.0).round() / 1000.0,
    });
    rec["refs"] = json!(run::references(&p.base));
    rec["units"] = json!(p.base_units);
    if ok == 0 {
        rec["status"] = json!("failed");
        rec["error"] = json!(format!("every one of the {n} members failed; first: {}", errors.first().map(|e| e["error"].as_str().unwrap_or("")).unwrap_or("")));
        // Refused for another version (rule 10): the instrument is fine; the sweep is run again.
        rec["hint"] = json!(if other.is_empty() { "run one member's inputs with invntr run to see the instrument's error".to_string() } else { pin.hint() });
    } else {
        rec["status"] = json!("ok");
    }
    lab.append(&rec)?;
    if let Some(study) = spec["study"].as_str() {
        let mut ids = vec![id.to_string()];
        ids.extend(member_ids.iter().filter_map(|x| x.as_str().map(String::from)));
        lab.add_to_study(study, &ids, None)?;
    }
    Ok(rec)
}

/// What MCP and the CLI print: the record without the per-member table (it is in the record
/// and in table.csv).
pub fn summary(rec: &Value) -> Value {
    let mut s = json!({"run": rec["id"], "kind": "sweep", "of": rec["of"], "status": rec["status"]});
    for k in ["error", "hint", "duration_s", "refusal"] {
        if !rec[k].is_null() {
            s[k] = rec[k].clone();
        }
    }
    if let Some(v) = rec["values"].as_object() {
        let mut v = v.clone();
        v.remove("table");
        s["values"] = Value::Object(v);
        let m = rec["members"].as_array().cloned().unwrap_or_default();
        s["members"] = if m.len() > 4 { json!(format!("{} ... {} ({} runs)", m[0].as_str().unwrap_or(""), m[m.len() - 1].as_str().unwrap_or(""), m.len())) } else { json!(m) };
        s["files"] = json!(["table.csv"]);
    }
    s
}

/// The CLI's arguments as a sweep spec.
///   invntr sweep <instrument> [k=v ...] [--base=@rNNNN|FILE.json|{json}] [--grid=path=v1,v2|lo:hi:n]
///     [--uniform=path=lo:hi] [--normal=path=mean:sd] [--count=N] [--seed=S] [--collect=path]
///     [--within=path=lo:hi] [--jobs=N] [--study=NAME]
pub fn spec_from_args(args: &[String]) -> Result<Value> {
    let name = args.first().context(USAGE)?;
    let mut spec = json!({"instrument": name, "base": {}, "grid": {}, "random": {}, "collect": [], "within": []});
    let num = |s: &str, what: &str| -> Result<f64> { s.trim().parse::<f64>().with_context(|| format!("{what}: {s:?} is not a number")) };
    let split_eq = |s: &str, flag: &str| -> Result<(String, String)> {
        s.split_once('=').map(|(a, b)| (a.to_string(), b.to_string())).with_context(|| format!("--{flag}={s}: write --{flag}=path=..."))
    };
    for a in &args[1..] {
        if let Some(b) = a.strip_prefix("--base=") {
            if let Some(r) = b.strip_prefix('@') {
                spec["base_run"] = json!(r);
            } else {
                let text = if b.trim_start().starts_with('{') { b.to_string() } else { std::fs::read_to_string(b).with_context(|| format!("--base={b}: not JSON and not a file"))? };
                let v: Value = serde_json::from_str(&text).with_context(|| format!("--base={b} is not a JSON object"))?;
                // A whole run record (invntr show rNNNN > base.json) gives its inputs.
                let v = if v["inputs"].is_object() && v["id"].is_string() { v["inputs"].clone() } else { v };
                for (k, x) in v.as_object().context("--base must be a JSON object")? {
                    spec["base"].as_object_mut().unwrap().entry(k.clone()).or_insert(x.clone());
                }
            }
        } else if let Some(g) = a.strip_prefix("--grid=") {
            let (path, vals) = split_eq(g, "grid")?;
            let parts: Vec<&str> = vals.split(':').collect();
            let v = if vals.trim_start().starts_with('[') {
                serde_json::from_str(&vals).with_context(|| format!("--grid={g}: not a JSON list"))?
            } else if parts.len() == 3 {
                json!({"from": num(parts[0], "grid")?, "to": num(parts[1], "grid")?, "n": num(parts[2], "grid")? as u64})
            } else {
                json!(vals.split(',').map(|x| serde_json::from_str(x.trim()).unwrap_or_else(|_| json!(x.trim()))).collect::<Vec<Value>>())
            };
            spec["grid"][path] = v;
        } else if let Some(u) = a.strip_prefix("--uniform=") {
            let (path, r) = split_eq(u, "uniform")?;
            let (lo, hi) = r.split_once(':').context("--uniform=path=low:high")?;
            spec["random"][path] = json!({"uniform": [num(lo, "uniform")?, num(hi, "uniform")?]});
        } else if let Some(u) = a.strip_prefix("--normal=") {
            let (path, r) = split_eq(u, "normal")?;
            let (m, sd) = r.split_once(':').context("--normal=path=mean:sd")?;
            spec["random"][path] = json!({"normal": [num(m, "normal")?, num(sd, "normal")?]});
        } else if let Some(c) = a.strip_prefix("--collect=") {
            spec["collect"].as_array_mut().unwrap().push(json!(c));
        } else if let Some(w) = a.strip_prefix("--within=") {
            let (path, r) = split_eq(w, "within")?;
            let (lo, hi) = r.split_once(':').context("--within=path=low:high (leave one side empty for no limit)")?;
            let lim = |s: &str| -> Result<Value> { Ok(if s.trim().is_empty() { Value::Null } else { json!(num(s, "within")?) }) };
            spec["within"].as_array_mut().unwrap().push(json!({"path": path, "min": lim(lo)?, "max": lim(hi)?}));
        } else if let Some(x) = a.strip_prefix("--count=") {
            spec["count"] = json!(x.parse::<u64>().context("--count=N")?);
        } else if let Some(x) = a.strip_prefix("--seed=") {
            spec["seed"] = json!(x.parse::<u64>().context("--seed=S (a whole number)")?);
        } else if let Some(x) = a.strip_prefix("--jobs=") {
            spec["jobs"] = json!(x.parse::<u64>().context("--jobs=N")?);
        } else if let Some(x) = a.strip_prefix("--study=") {
            spec["study"] = json!(x);
        } else if a.starts_with("--") {
            bail!("unknown option {a}\n{USAGE}");
        } else {
            let (k, v) = a.split_once('=').with_context(|| format!("{a:?} is not key=value"))?;
            spec["base"][k] = serde_json::from_str(v).unwrap_or_else(|_| json!(v));
        }
    }
    Ok(spec)
}

pub const USAGE: &str = "invntr sweep <instrument> [k=v ...] [--base=@rNNNN|FILE.json|{json}] [--grid=path=v1,v2,...|low:high:n]... [--uniform=path=low:high]... [--normal=path=mean:sd]... [--count=N --seed=S] [--collect=path]... [--within=path=low:high]... [--jobs=N] [--study=NAME]";
