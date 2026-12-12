//! `invntr calibrate SPEC.json`: fit chosen inputs of an instrument so that its outputs match a
//! measurement. Every trial is an ordinary journalled run of the instrument that names its
//! calibration (`"calibration"`, and `"calibration_plan"`: trial, role, parameters, comparisons,
//! budget, study); the calibration itself is one record (`kind: "calibration"`) with the fitted
//! values, the misfit before and after, a band per parameter, the validation misfits (comparisons
//! evaluated with the fitted values but never fitted), a predicted-against-measured table and plot,
//! and plain warnings.
//!
//! The spec (MCP arguments; the CLI reads it from a file):
//! ```json
//! {"instrument": "dynamics", "base": {...}, "base_run": "r0026",
//!  "parameters": {
//!    "stiffness_N_per_m": {"min": 200, "max": 500, "log": true},
//!    "gap": {"paths": ["stop_upper_m", {"path": "stop_lower_m", "times": -1}], "min": 2e-4, "max": 2e-3, "comparisons": ["04 up"]},
//!    "sensor": {"scale": true, "min": 0.5, "max": 1.5, "start": 0.93, "comparisons": ["01 random"]}},
//!  "compare": [{"name": "01 random", "inputs": {"excitation": "sweep", ...},
//!               "model": {"file": "sweep.csv", "x": "frequency_Hz", "y": "swing_mm", "where": {"direction": "up"}, "scale": 1000},
//!               "measured": {"file": "@r0035/frf.csv", "x": "frequency_Hz", "y": "rel_mm_per_mps2", "x_range": [9, 18]},
//!               "metric": "rms_log", "weight": 1}],
//!  "validate": [...the same shape, never fitted...],
//!  "starts": 0, "seed": 0, "max_runs": 200, "max_iterations": 200, "ftol": 1e-3, "xtol": 1e-3,
//!  "band_factor": 1.1, "profile": ["zeta_mech"], "profile_iterations": 40, "jobs": 4, "study": "..."}
//! ```
//! A parameter is an input path (its name by default), several tied paths (`paths`, each with an
//! optional factor `times`), or a factor on the model curve of some comparisons (`scale: true`:
//! no run changes with it). `comparisons` limits a parameter to some comparisons. Model curves are
//! a CSV the trial run wrote (`file`), a table among its readings (`table`: rows as an object or a
//! list), or one reading (`reading`); a `scale` multiplies them (a number, or `"@run:key"`).
//! Measured curves are a CSV file of a run (`"@r0035/frf.csv"`), inline `points`, or one number
//! (`value`, or `reading: "@run:key"`). The model is interpolated (linearly) on the measured x;
//! measured points outside the model's x range are dropped and counted. Metrics: `rms_log` (RMS
//! of ln(model/measured)), `rms_rel` (RMS of (model - measured)/measured), `rms`, `nrms` (rms over
//! the RMS of the measured). The misfit is the weighted mean of the comparisons' metrics.
//!
//! Search: in coordinates u in [0, 1] per parameter (log-scaled where asked), bounded Nelder-Mead
//! (reflection 1, expansion 2, contraction 0.5, shrink 0.5, points clamped to the box) from the
//! base point, or from the best of `starts` seeded random points (xoshiro256**, the same seed the
//! same draws). Runs are cached by their inputs: a point that needs no new run costs nothing.
//! The kernel counts every run against `max_runs` before it starts it: a spec whose base, first
//! simplex and validation cannot fit is refused (journalled, no run made); a search that reaches
//! the budget stops there and says so.
//!
//! Bands: for each parameter a slice (the others held at the fit) at u offsets of 0.02 to 0.2 each
//! side, and for those listed in `profile` a profile (the others re-fitted at each point, those
//! searches run side by side). The band is where the misfit stays within `band_factor` times the
//! minimum, crossings interpolated linearly. A slice understates the band of a parameter that
//! trades off with another; the curvature of the misfit at the fit (finite differences in u) gives
//! the correlation of each pair and how much wider each band would be with the others free.

use crate::instrument::{self, Instrument};
use crate::lab::{now, sha256_hex, Admission, Lab};
use crate::run::{self, Plan};
use anyhow::{bail, Context, Result};
use serde_json::{json, Map, Value};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::Instant;

pub const USAGE: &str = "invntr calibrate SPEC.json|'{...}' [--jobs=N] [--max-runs=N] [--seed=S] [--study=NAME]";
const MAX_RUNS_CAP: usize = 5000;
const DEFAULT_MAX_RUNS: usize = 200;
const SLICE: [f64; 8] = [-0.2, -0.1, -0.05, -0.02, 0.02, 0.05, 0.1, 0.2];
const PROFILE: [f64; 8] = [-0.3, -0.15, -0.07, -0.03, 0.03, 0.07, 0.15, 0.3];
const H: f64 = 0.05;

/// xoshiro256** seeded through splitmix64 (as `sweep`'s draws).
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
    fn unit(&mut self) -> f64 {
        ((self.next_u64() >> 11) as f64 + 0.5) / (1u64 << 53) as f64
    }
}

#[derive(Clone, Debug)]
struct Target {
    path: String,
    times: f64,
}

#[derive(Clone, Debug)]
struct Param {
    name: String,
    targets: Vec<Target>,
    scale: bool,
    lo: f64,
    hi: f64,
    log: bool,
    before: f64,
    start: f64,
    only: Option<Vec<String>>,
}

impl Param {
    fn x(&self, u: f64) -> f64 {
        let u = u.clamp(0.0, 1.0);
        if self.log {
            (self.lo.ln() + u * (self.hi.ln() - self.lo.ln())).exp()
        } else {
            self.lo + u * (self.hi - self.lo)
        }
    }
    fn u(&self, x: f64) -> f64 {
        if self.log {
            (x.ln() - self.lo.ln()) / (self.hi.ln() - self.lo.ln())
        } else {
            (x - self.lo) / (self.hi - self.lo)
        }
    }
    fn applies(&self, cmp: &str) -> bool {
        self.only.as_ref().is_none_or(|l| l.iter().any(|c| c == cmp))
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Metric {
    RmsLog,
    RmsRel,
    Rms,
    Nrms,
}

impl Metric {
    fn parse(s: Option<&str>) -> Result<Metric> {
        Ok(match s.unwrap_or("rms_log") {
            "rms_log" => Metric::RmsLog,
            "rms_rel" => Metric::RmsRel,
            "rms" => Metric::Rms,
            "nrms" => Metric::Nrms,
            o => bail!("metric {o:?}: give rms_log, rms_rel, rms or nrms"),
        })
    }
    fn name(self) -> &'static str {
        match self {
            Metric::RmsLog => "rms_log",
            Metric::RmsRel => "rms_rel",
            Metric::Rms => "rms",
            Metric::Nrms => "nrms",
        }
    }
    fn words(self) -> &'static str {
        match self {
            Metric::RmsLog => "RMS of ln(model / measured)",
            Metric::RmsRel => "RMS of (model - measured) / measured",
            Metric::Rms => "RMS of (model - measured)",
            Metric::Nrms => "RMS of (model - measured) over the RMS of the measured",
        }
    }
    /// The misfit of predicted against measured pairs; None when a pair cannot be judged (a
    /// non-positive value under rms_log, a zero under rms_rel).
    fn eval(self, m: &[f64], y: &[f64]) -> Option<f64> {
        let n = m.len() as f64;
        if m.is_empty() {
            return None;
        }
        let s: f64 = match self {
            Metric::RmsLog => {
                let mut s = 0.0;
                for (a, b) in m.iter().zip(y) {
                    if !(*a > 0.0 && *b > 0.0) {
                        return None;
                    }
                    s += (a / b).ln().powi(2);
                }
                s
            }
            Metric::RmsRel => {
                let mut s = 0.0;
                for (a, b) in m.iter().zip(y) {
                    if *b == 0.0 {
                        return None;
                    }
                    s += ((a - b) / b).powi(2);
                }
                s
            }
            Metric::Rms | Metric::Nrms => m.iter().zip(y).map(|(a, b)| (a - b).powi(2)).sum(),
        };
        let r = (s / n).sqrt();
        if self == Metric::Nrms {
            let d = (y.iter().map(|b| b * b).sum::<f64>() / n).sqrt();
            return (d > 0.0).then(|| r / d);
        }
        Some(r)
    }
}

#[derive(Clone, Debug)]
enum ModelSrc {
    File(String),
    Table(String),
    Reading(String),
}

#[derive(Clone, Debug)]
struct Cmp {
    name: String,
    inputs: Map<String, Value>,
    src: ModelSrc,
    mx: String,
    my: String,
    mwhere: Map<String, Value>,
    mscale: f64,
    /// Measured: x and y (a scalar has one y and no x).
    x: Vec<f64>,
    y: Vec<f64>,
    scalar: bool,
    measured_run: Option<String>,
    measured_label: String,
    /// The measured curve's columns (empty for a number).
    meas_x: String,
    meas_y: String,
    dropped_range: usize,
    metric: Metric,
    weight: f64,
}

/// The rows of a small CSV: a header and comma-separated cells (quoted cells allowed).
fn csv_rows(text: &str) -> (Vec<String>, Vec<Vec<String>>) {
    fn split(line: &str) -> Vec<String> {
        let mut out = vec![];
        let mut cur = String::new();
        let mut q = false;
        let mut it = line.chars().peekable();
        while let Some(c) = it.next() {
            match c {
                '"' if q && it.peek() == Some(&'"') => {
                    cur.push('"');
                    it.next();
                }
                '"' => q = !q,
                ',' if !q => out.push(std::mem::take(&mut cur)),
                _ => cur.push(c),
            }
        }
        out.push(cur);
        out.into_iter().map(|s| s.trim().to_string()).collect()
    }
    let mut lines = text.lines().filter(|l| !l.trim().is_empty());
    let head = lines.next().map(split).unwrap_or_default();
    (head, lines.map(split).collect())
}

fn cell_matches(cell: &str, want: &Value) -> bool {
    match want {
        Value::String(s) => cell == s,
        Value::Number(n) => cell.parse::<f64>().ok().zip(n.as_f64()).is_some_and(|(a, b)| a == b),
        Value::Bool(b) => cell == if *b { "True" } else { "False" } || cell == if *b { "true" } else { "false" },
        Value::Null => cell.is_empty(),
        _ => false,
    }
}

fn value_matches(v: &Value, want: &Value) -> bool {
    match (v, want) {
        (Value::Number(a), Value::Number(b)) => a.as_f64() == b.as_f64(),
        _ => v == want,
    }
}

/// Sorted by x, points with equal x averaged.
fn tidy(mut pts: Vec<(f64, f64)>) -> Vec<(f64, f64)> {
    pts.retain(|(x, y)| x.is_finite() && y.is_finite());
    pts.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut out: Vec<(f64, f64, usize)> = vec![];
    for (x, y) in pts {
        match out.last_mut() {
            Some(l) if l.0 == x => {
                l.1 += y;
                l.2 += 1;
            }
            _ => out.push((x, y, 1)),
        }
    }
    out.into_iter().map(|(x, y, n)| (x, y / n as f64)).collect()
}

fn curve_from_csv(text: &str, xcol: &str, ycol: &str, filter: &Map<String, Value>, what: &str) -> Result<Vec<(f64, f64)>> {
    let (head, rows) = csv_rows(text);
    let col = |c: &str| head.iter().position(|h| h == c).with_context(|| format!("{what} has no column {c:?}; it has: {}", head.join(", ")));
    let (ix, iy) = (col(xcol)?, col(ycol)?);
    let fil: Vec<(usize, &Value)> = filter.iter().map(|(k, v)| Ok((col(k)?, v))).collect::<Result<_>>()?;
    let mut pts = vec![];
    for r in &rows {
        if fil.iter().all(|(i, v)| r.get(*i).is_some_and(|c| cell_matches(c, v))) {
            if let (Some(x), Some(y)) = (r.get(ix).and_then(|s| s.parse::<f64>().ok()), r.get(iy).and_then(|s| s.parse::<f64>().ok())) {
                pts.push((x, y));
            }
        }
    }
    Ok(pts)
}

fn curve_from_table(values: &Value, table: &str, xk: &str, yk: &str, filter: &Map<String, Value>) -> Result<Vec<(f64, f64)>> {
    let t = crate::claim::lookup(values, table).with_context(|| format!("the run has no reading {table:?}"))?;
    let rows: Vec<&Value> = match t {
        Value::Object(o) => o.values().collect(),
        Value::Array(a) => a.iter().collect(),
        _ => bail!("reading {table:?} is not a table (rows as an object or a list)"),
    };
    let mut pts = vec![];
    for r in rows {
        if filter.iter().all(|(k, v)| r.get(k).is_some_and(|c| value_matches(c, v))) {
            if let (Some(x), Some(y)) = (r.get(xk).and_then(Value::as_f64), r.get(yk).and_then(Value::as_f64)) {
                pts.push((x, y));
            }
        }
    }
    Ok(pts)
}

fn interp(pts: &[(f64, f64)], x: f64) -> Option<f64> {
    let n = pts.len();
    if n == 0 || x < pts[0].0 || x > pts[n - 1].0 {
        return None;
    }
    if n == 1 {
        return Some(pts[0].1);
    }
    let k = pts.partition_point(|p| p.0 < x);
    if k == 0 {
        return Some(pts[0].1);
    }
    if k >= n {
        return Some(pts[n - 1].1);
    }
    let (a, b) = (pts[k - 1], pts[k]);
    if b.0 == x {
        return Some(b.1);
    }
    Some(a.1 + (b.1 - a.1) * (x - a.0) / (b.0 - a.0))
}

/// A number given directly, or by `"@rNNNN:key"` (the journalled reading, no unit check: the
/// calibration's `refs` keep the reference).
fn number(lab: &Lab, v: &Value, what: &str) -> Result<f64> {
    if let Some(x) = v.as_f64() {
        return Ok(x);
    }
    let s = v.as_str().with_context(|| format!("{what} must be a number or \"@rNNNN:key\", got {v}"))?;
    let run = run::ref_run(s).with_context(|| format!("{what}: {s:?} is not a reference \"@rNNNN:key\""))?;
    let key = s[1 + run.len()..].strip_prefix(':').with_context(|| format!("{what}: {s:?} names a file; give \"@{run}:key\""))?;
    let rec = lab.find_run(&run)?;
    if rec["status"] != "ok" {
        bail!("{what}: {run} did not finish");
    }
    crate::claim::lookup(&rec["values"], key).and_then(Value::as_f64).with_context(|| format!("{what}: {run} has no number {key:?}"))
}

fn file_text(lab: &Lab, r: &str, what: &str) -> Result<(String, String, String)> {
    let Some((run, name)) = r.strip_prefix('@').and_then(|s| s.split_once('/')) else {
        bail!("{what}: {r:?} is not a file reference \"@rNNNN/name.csv\"");
    };
    let rec = lab.find_run(run)?;
    let hash = rec["files"].get(name).and_then(Value::as_str).with_context(|| {
        let names: Vec<String> = rec["files"].as_object().map(|m| m.keys().cloned().collect()).unwrap_or_default();
        format!("{what}: run {run} has no file {name:?}; it has: {}", names.join(", "))
    })?;
    let text = std::fs::read_to_string(lab.object(hash)).with_context(|| format!("{what}: {r} is not text"))?;
    Ok((run.to_string(), name.to_string(), text))
}

fn strings(v: &Value) -> Option<Vec<String>> {
    match v {
        Value::String(s) => Some(vec![s.clone()]),
        Value::Array(a) => Some(a.iter().filter_map(|x| x.as_str().map(String::from)).collect()),
        _ => None,
    }
}

fn parse_cmp(lab: &Lab, c: &Value, validate: bool, k: usize) -> Result<Cmp> {
    let name = c["name"].as_str().map(String::from).unwrap_or_else(|| format!("{} {}", if validate { "validate" } else { "compare" }, k + 1));
    let what = format!("comparison {name:?}");
    let inputs = match &c["inputs"] {
        Value::Null => Map::new(),
        Value::Object(o) => o.clone(),
        _ => bail!("{what}: \"inputs\" must be an object of inputs set for this comparison's runs"),
    };
    let m = &c["model"];
    let src = if let Some(f) = m["file"].as_str() {
        ModelSrc::File(f.to_string())
    } else if let Some(t) = m["table"].as_str() {
        ModelSrc::Table(t.to_string())
    } else if let Some(r) = m["reading"].as_str() {
        ModelSrc::Reading(r.to_string())
    } else {
        bail!("{what}: \"model\" needs \"file\" (a CSV the run writes), \"table\" (a table among its readings) or \"reading\" (one reading)");
    };
    let mwhere = m["where"].as_object().cloned().unwrap_or_default();
    let mscale = match m.get("scale") {
        None | Some(Value::Null) => 1.0,
        Some(v) => number(lab, v, &format!("{what}: model scale"))?,
    };
    let me = &c["measured"];
    let (x, y, scalar, measured_run, label);
    let (mut meas_x, mut meas_y) = (String::new(), String::new());
    let mut dropped_range = 0;
    if let Some(r) = me["file"].as_str() {
        let (run, fname, text) = file_text(lab, r, &what)?;
        let xc = me["x"].as_str().with_context(|| format!("{what}: measured needs \"x\" and \"y\", its columns"))?;
        let yc = me["y"].as_str().with_context(|| format!("{what}: measured needs \"x\" and \"y\", its columns"))?;
        let mut pts = curve_from_csv(&text, xc, yc, &me["where"].as_object().cloned().unwrap_or_default(), &format!("{what}: {r}"))?;
        if let Some(rg) = me["x_range"].as_array() {
            let (a, b) = (rg.first().and_then(Value::as_f64).unwrap_or(f64::NEG_INFINITY), rg.get(1).and_then(Value::as_f64).unwrap_or(f64::INFINITY));
            let before = pts.len();
            pts.retain(|p| p.0 >= a && p.0 <= b);
            dropped_range = before - pts.len();
        }
        let pts = tidy(pts);
        if pts.is_empty() {
            bail!("{what}: no measured point in {r} (check \"where\" and \"x_range\")");
        }
        x = pts.iter().map(|p| p.0).collect();
        y = pts.iter().map(|p| p.1).collect();
        scalar = false;
        measured_run = Some(run);
        label = format!("{yc} against {xc} ({fname})");
        meas_x = xc.to_string();
        meas_y = yc.to_string();
    } else if let Some(p) = me["points"].as_array() {
        let pts = tidy(p.iter().filter_map(|q| Some((q.get(0)?.as_f64()?, q.get(1)?.as_f64()?))).collect());
        if pts.is_empty() {
            bail!("{what}: measured points must be [[x, y], ...]");
        }
        x = pts.iter().map(|p| p.0).collect();
        y = pts.iter().map(|p| p.1).collect();
        scalar = false;
        measured_run = None;
        label = "points given in the spec".into();
    } else if let Some(v) = me.get("value").filter(|v| !v.is_null()).or(me.get("reading").filter(|v| !v.is_null())) {
        y = vec![number(lab, v, &format!("{what}: measured"))?];
        x = vec![];
        scalar = true;
        measured_run = v.as_str().and_then(run::ref_run);
        label = v.as_str().map(String::from).unwrap_or_else(|| "a number given in the spec".into());
    } else {
        bail!("{what}: \"measured\" needs \"file\" (\"@rNNNN/name.csv\" with \"x\" and \"y\"), \"points\", \"value\" or \"reading\" (\"@rNNNN:key\")");
    }
    if matches!(src, ModelSrc::Reading(_)) != scalar {
        bail!("{what}: a model \"reading\" is compared with a measured \"value\" or \"reading\"; a model curve (file or table) with a measured curve");
    }
    let (mx, my) = match &src {
        ModelSrc::Reading(_) => (String::new(), String::new()),
        _ => (
            m["x"].as_str().with_context(|| format!("{what}: the model curve needs \"x\" and \"y\""))?.to_string(),
            m["y"].as_str().with_context(|| format!("{what}: the model curve needs \"x\" and \"y\""))?.to_string(),
        ),
    };
    let weight = c["weight"].as_f64().unwrap_or(1.0);
    if !(weight > 0.0) {
        bail!("{what}: weight must be above 0");
    }
    Ok(Cmp { name, inputs, src, mx, my, mwhere, mscale, x, y, scalar, measured_run, measured_label: label, meas_x, meas_y, dropped_range, metric: Metric::parse(c["metric"].as_str())?, weight })
}

/// What one comparison gives for one run.
#[derive(Clone, Debug)]
struct Eval {
    misfit: Option<f64>,
    pred: Vec<Option<f64>>,
    dropped: usize,
    why: Option<String>,
}

#[derive(Clone)]
struct RunOut {
    id: String,
    ok: bool,
    error: Option<String>,
    rec: Value,
}

struct Spec {
    inst: Instrument,
    base: Value,
    params: Vec<Param>,
    cmps: Vec<Cmp>,
    vals: Vec<Cmp>,
    max_runs: usize,
    max_iter: usize,
    ftol: f64,
    xtol: f64,
    band_factor: f64,
    profile: Vec<usize>,
    profile_iter: usize,
    starts: usize,
    seed: u64,
    jobs: usize,
}

fn parse(lab: &Lab, spec: &Value) -> Result<Spec> {
    let name = spec["instrument"].as_str().context("a calibration needs \"instrument\"")?;
    let inst = instrument::find(&lab.instruments, name)?;
    let mut base = Map::new();
    if let Some(r) = spec["base_run"].as_str() {
        let rec = lab.find_run(r)?;
        if rec["instrument"] != inst.name.as_str() {
            bail!("base_run {r} is a run of {}, not {}", rec["instrument"].as_str().unwrap_or("?"), inst.name);
        }
        base = rec["inputs"].as_object().cloned().unwrap_or_default();
    }
    match &spec["base"] {
        Value::Object(b) => base.extend(b.clone()),
        Value::Null => {}
        _ => bail!("\"base\" must be an object of inputs"),
    }
    let props = inst.properties();
    let base = Value::Object(base);
    let cmps: Vec<Cmp> = spec["compare"].as_array().context("a calibration needs \"compare\": a list of comparisons")?
        .iter().enumerate().map(|(k, c)| parse_cmp(lab, c, false, k)).collect::<Result<_>>()?;
    if cmps.is_empty() {
        bail!("\"compare\" is empty: give at least one comparison to fit");
    }
    let vals: Vec<Cmp> = spec["validate"].as_array().map(|a| a.iter().enumerate().map(|(k, c)| parse_cmp(lab, c, true, k)).collect::<Result<Vec<_>>>()).transpose()?.unwrap_or_default();
    let mut seen = HashSet::new();
    for c in cmps.iter().chain(&vals) {
        if !seen.insert(c.name.clone()) {
            bail!("two comparisons are called {:?}", c.name);
        }
        for k in c.inputs.keys() {
            let top = k.split('.').next().unwrap_or("");
            if !props.contains_key(top) {
                bail!("comparison {:?}: {} has no input {top:?}", c.name, inst.name);
            }
        }
    }
    let pobj = spec["parameters"].as_object().context("a calibration needs \"parameters\": name -> {min, max, ...}")?;
    if pobj.is_empty() {
        bail!("\"parameters\" is empty: name at least one input to fit");
    }
    let mut params = vec![];
    for (pname, p) in pobj {
        let what = format!("parameter {pname:?}");
        let (lo, hi) = (p["min"].as_f64().with_context(|| format!("{what} needs \"min\" and \"max\""))?, p["max"].as_f64().with_context(|| format!("{what} needs \"min\" and \"max\""))?);
        if !(hi > lo) {
            bail!("{what}: max must be above min");
        }
        let log = p["log"].as_bool().unwrap_or(false);
        if log && !(lo > 0.0) {
            bail!("{what}: a log scale needs min above 0");
        }
        let scale = p["scale"].as_bool().unwrap_or(false);
        let mut targets = vec![];
        if !scale {
            let list: Vec<Value> = match (&p["paths"], &p["path"]) {
                (Value::Array(a), _) => a.clone(),
                (_, Value::String(s)) => vec![json!(s)],
                _ => vec![json!(pname)],
            };
            for t in list {
                let (path, times) = match &t {
                    Value::String(s) => (s.clone(), 1.0),
                    Value::Object(o) => (o.get("path").and_then(Value::as_str).with_context(|| format!("{what}: each of \"paths\" is a path or {{\"path\", \"times\"}}"))?.to_string(), o.get("times").and_then(Value::as_f64).unwrap_or(1.0)),
                    _ => bail!("{what}: each of \"paths\" is a path or {{\"path\", \"times\"}}"),
                };
                if times == 0.0 {
                    bail!("{what}: \"times\" must not be 0");
                }
                let top = path.split('.').next().unwrap_or("");
                if !props.contains_key(top) {
                    let allowed: Vec<_> = props.keys().cloned().collect();
                    bail!("{what}: {} has no input {top:?} (a factor on a model curve is \"scale\": true); it has: {}", inst.name, allowed.join(", "));
                }
                targets.push(Target { path, times });
            }
        }
        let only = match &p["comparisons"] {
            Value::Null => None,
            v => Some(strings(v).with_context(|| format!("{what}: \"comparisons\" is a list of comparison names"))?),
        };
        if let Some(l) = &only {
            for n in l {
                if !cmps.iter().chain(&vals).any(|c| &c.name == n) {
                    bail!("{what}: no comparison called {n:?}");
                }
            }
        }
        if scale && only.is_none() {
            bail!("{what}: a scale names the comparisons whose model it multiplies (\"comparisons\": [...])");
        }
        // The value at the base: the base's input (through the first path), else "start".
        let start = match p.get("start").filter(|v| !v.is_null()) {
            Some(v) => Some(number(lab, v, &format!("{what}: start"))?),
            None => None,
        };
        let from_base = targets.first().and_then(|t| crate::claim::lookup(&base, &t.path).cloned()).map(|v| number(lab, &v, &format!("{what}: its base value")).map(|x| x / targets[0].times)).transpose()?;
        let before = match (from_base, start) {
            (Some(b), _) => b,
            (None, Some(s)) => s,
            (None, None) if scale => 1.0,
            (None, None) => if log { (lo * hi).sqrt() } else { 0.5 * (lo + hi) },
        };
        let start = start.unwrap_or(before);
        params.push(Param { name: pname.clone(), targets, scale, lo, hi, log, before, start, only });
    }
    let max_runs = match spec["max_runs"].as_u64() {
        Some(m) if m as usize > MAX_RUNS_CAP => bail!("max_runs {m} is more than the {MAX_RUNS_CAP} a calibration may run"),
        Some(0) => bail!("max_runs must be at least 1"),
        Some(m) => m as usize,
        None => DEFAULT_MAX_RUNS,
    };
    let profile: Vec<usize> = strings(&spec["profile"]).unwrap_or_default().iter().map(|n| params.iter().position(|p| &p.name == n).with_context(|| format!("profile: no parameter called {n:?}"))).collect::<Result<_>>()?;
    let band_factor = spec["band_factor"].as_f64().unwrap_or(1.1);
    if !(band_factor > 1.0) {
        bail!("band_factor must be above 1 (the misfit allowed, as a multiple of the minimum)");
    }
    Ok(Spec {
        inst, base, params, cmps, vals, max_runs,
        max_iter: spec["max_iterations"].as_u64().unwrap_or(200) as usize,
        ftol: spec["ftol"].as_f64().unwrap_or(1e-3),
        xtol: spec["xtol"].as_f64().unwrap_or(1e-3),
        band_factor, profile,
        profile_iter: spec["profile_iterations"].as_u64().unwrap_or(40) as usize,
        starts: spec["starts"].as_u64().unwrap_or(0) as usize,
        seed: spec["seed"].as_u64().unwrap_or(0),
        jobs: spec["jobs"].as_u64().unwrap_or(4).clamp(1, 64) as usize,
    })
}

struct BudgetOut;

/// One evaluated point.
#[derive(Clone)]
struct Trial {
    n: usize,
    role: String,
    x: Vec<f64>,
    misfit: f64,
    by: Vec<Option<f64>>,
    runs: Vec<String>,
}

struct Ctx<'a> {
    lab: &'a Lab,
    s: &'a Spec,
    id: String,
    cache: Mutex<HashMap<String, RunOut>>,
    curves: Mutex<HashMap<(String, usize), std::result::Result<Vec<(f64, f64)>, String>>>,
    used: AtomicUsize,
    /// Runs the search may use now (the validation's share is held back until the end).
    cap: AtomicUsize,
    order: Mutex<Vec<String>>,
    trials: Mutex<Vec<Trial>>,
    progress: bool,
    /// The files the calibration was let through on (issue #11, rule 10): every trial runs them.
    pin: run::Pin,
}

impl Ctx<'_> {
    fn list(&self, validate: bool) -> &[Cmp] {
        if validate { &self.s.vals } else { &self.s.cmps }
    }

    /// The inputs of one comparison's run at the parameter values x.
    fn inputs(&self, c: &Cmp, x: &[f64]) -> Result<Value> {
        let mut v = self.s.base.clone();
        for (k, val) in &c.inputs {
            crate::sweep::set_path(&mut v, k, val.clone())?;
        }
        for (p, xi) in self.s.params.iter().zip(x) {
            if p.scale || !p.applies(&c.name) {
                continue;
            }
            for t in &p.targets {
                crate::sweep::set_path(&mut v, &t.path, json!(xi * t.times))?;
            }
        }
        Ok(v)
    }

    fn scale(&self, c: &Cmp, x: &[f64]) -> f64 {
        self.s.params.iter().zip(x).filter(|(p, _)| p.scale && p.applies(&c.name)).map(|(_, v)| *v).product::<f64>() * c.mscale
    }

    fn plan_json(&self, trial: usize, role: &str, x: &[f64], names: &[String]) -> Value {
        json!({"trial": trial, "role": role, "comparisons": names,
            "parameters": self.s.params.iter().zip(x).map(|(p, v)| (p.name.clone(), json!(v))).collect::<Map<String, Value>>(),
            "max_runs": self.s.max_runs, "instrument": self.s.inst.name})
    }

    /// Runs what the points need that the cache does not hold, `jobs` at a time, after checking
    /// the budget for all of them.
    fn ensure(&self, pts: &[(Vec<f64>, String)], validate: bool, jobs: usize, trial0: usize) -> std::result::Result<(), BudgetOut> {
        let mut need: Vec<(String, Value, Value)> = vec![];
        {
            let cache = self.cache.lock().unwrap();
            let mut seen = HashSet::new();
            for (k, (x, role)) in pts.iter().enumerate() {
                for c in self.list(validate) {
                    let Ok(inp) = self.inputs(c, x) else { continue };
                    let key = serde_json::to_string(&inp).unwrap_or_default();
                    if cache.contains_key(&key) || !seen.insert(key.clone()) {
                        continue;
                    }
                    let names: Vec<String> = self.list(validate).iter().filter(|d| self.inputs(d, x).ok().map(|i| serde_json::to_string(&i).unwrap_or_default()) == Some(key.clone())).map(|d| d.name.clone()).collect();
                    need.push((key, inp, self.plan_json(trial0 + k, role, x, &names)));
                }
            }
        }
        if need.is_empty() {
            return Ok(());
        }
        // Reserve the runs: refused as a whole when they do not all fit.
        let n = need.len();
        let mut cur = self.used.load(Ordering::SeqCst);
        loop {
            if cur + n > self.cap.load(Ordering::SeqCst) {
                return Err(BudgetOut);
            }
            match self.used.compare_exchange(cur, cur + n, Ordering::SeqCst, Ordering::SeqCst) {
                Ok(_) => break,
                Err(v) => cur = v,
            }
        }
        let next = AtomicUsize::new(0);
        std::thread::scope(|sc| {
            for _ in 0..jobs.clamp(1, n) {
                sc.spawn(|| loop {
                    let i = next.fetch_add(1, Ordering::SeqCst);
                    if i >= n {
                        break;
                    }
                    let (key, inp, plan) = &need[i];
                    let p = Plan { calibration: Some(self.id.clone()), calibration_plan: Some(plan.clone()), pin: Some(&self.pin), ..Default::default() };
                    let out = match run::execute(self.lab, &self.s.inst, inp, p) {
                        Ok(rec) => RunOut { id: rec["id"].as_str().unwrap_or("").to_string(), ok: rec["status"] == "ok", error: rec["error"].as_str().map(String::from), rec },
                        Err(e) => RunOut { id: String::new(), ok: false, error: Some(format!("{e:#}")), rec: Value::Null },
                    };
                    if !out.id.is_empty() {
                        self.order.lock().unwrap().push(out.id.clone());
                    }
                    self.cache.lock().unwrap().entry(key.clone()).or_insert(out);
                });
            }
        });
        let now_used = self.used.load(Ordering::SeqCst);
        if self.progress && (now_used / 10 != (now_used - n) / 10 || n > 1) {
            eprintln!("calibrate {}: {} of {} runs used", self.id, now_used, self.s.max_runs);
        }
        Ok(())
    }

    fn run_for(&self, c: &Cmp, x: &[f64]) -> Option<RunOut> {
        let key = serde_json::to_string(&self.inputs(c, x).ok()?).ok()?;
        self.cache.lock().unwrap().get(&key).cloned()
    }

    /// The model curve (unscaled) a run gives for comparison `k` of a list.
    fn model(&self, r: &RunOut, c: &Cmp, k: usize, validate: bool) -> std::result::Result<Vec<(f64, f64)>, String> {
        let key = (r.id.clone(), k + if validate { 10_000 } else { 0 });
        if let Some(v) = self.curves.lock().unwrap().get(&key) {
            return v.clone();
        }
        let got = (|| -> Result<Vec<(f64, f64)>> {
            Ok(match &c.src {
                ModelSrc::File(f) => {
                    let h = r.rec["files"].get(f).and_then(Value::as_str).with_context(|| format!("run {} wrote no file {f:?}", r.id))?;
                    let text = std::fs::read_to_string(self.lab.object(h))?;
                    tidy(curve_from_csv(&text, &c.mx, &c.my, &c.mwhere, &format!("{}/{f}", r.id))?)
                }
                ModelSrc::Table(t) => tidy(curve_from_table(&r.rec["values"], t, &c.mx, &c.my, &c.mwhere)?),
                ModelSrc::Reading(k) => vec![(0.0, crate::claim::lookup(&r.rec["values"], k).and_then(Value::as_f64).with_context(|| format!("run {} has no number {k:?}", r.id))?)],
            })
        })()
        .map_err(|e| format!("{e:#}"));
        self.curves.lock().unwrap().insert(key, got.clone());
        got
    }

    fn eval_cmp(&self, c: &Cmp, k: usize, validate: bool, x: &[f64]) -> (Eval, Option<String>) {
        let bad = |why: String, id: Option<String>| (Eval { misfit: None, pred: vec![None; c.y.len()], dropped: c.y.len(), why: Some(why) }, id);
        let Some(r) = self.run_for(c, x) else { return bad("not run".into(), None) };
        if !r.ok {
            return bad(format!("run {} did not finish: {}", r.id, r.error.clone().unwrap_or_default()), Some(r.id.clone()));
        }
        let pts = match self.model(&r, c, k, validate) {
            Ok(p) => p,
            Err(e) => return bad(e, Some(r.id.clone())),
        };
        let s = self.scale(c, x);
        let pred: Vec<Option<f64>> = if c.scalar { vec![pts.first().map(|p| p.1 * s)] } else { c.x.iter().map(|xx| interp(&pts, *xx).map(|v| v * s)).collect() };
        let (mut m, mut y) = (vec![], vec![]);
        for (p, yy) in pred.iter().zip(&c.y) {
            if let Some(p) = p {
                m.push(*p);
                y.push(*yy);
            }
        }
        let dropped = c.y.len() - m.len();
        if m.len() < if c.scalar { 1 } else { 2 } {
            return (Eval { misfit: None, pred, dropped, why: Some(format!("the model's x range does not cover the measured points (run {})", r.id)) }, Some(r.id.clone()));
        }
        let mis = c.metric.eval(&m, &y);
        let why = mis.is_none().then(|| format!("{} cannot judge a non-positive (or zero measured) value (run {})", c.metric.name(), r.id));
        (Eval { misfit: mis, pred, dropped, why }, Some(r.id.clone()))
    }

    /// The weighted misfit at x (infinite when a comparison cannot be judged), its parts and runs.
    fn misfit(&self, x: &[f64], validate: bool) -> (f64, Vec<Option<f64>>, Vec<String>) {
        let list = self.list(validate);
        let (mut sw, mut s) = (0.0, 0.0);
        let mut by = vec![];
        let mut runs = vec![];
        let mut inf = false;
        for (k, c) in list.iter().enumerate() {
            let (e, id) = self.eval_cmp(c, k, validate, x);
            if let Some(id) = id {
                if !runs.contains(&id) {
                    runs.push(id);
                }
            }
            match e.misfit {
                Some(m) => {
                    s += c.weight * m;
                    sw += c.weight;
                }
                None => inf = true,
            }
            by.push(e.misfit);
        }
        (if inf || sw == 0.0 { f64::INFINITY } else { s / sw }, by, runs)
    }

    /// Evaluates points (natural values), running what they need; logs each as a trial.
    fn batch(&self, pts: &[(Vec<f64>, String)], jobs: usize) -> std::result::Result<Vec<f64>, BudgetOut> {
        let trial0 = self.trials.lock().unwrap().len() + 1;
        self.ensure(pts, false, jobs, trial0)?;
        let mut out = vec![];
        let mut tr = self.trials.lock().unwrap();
        for (x, role) in pts {
            let (j, by, runs) = self.misfit(x, false);
            let n = tr.len() + 1;
            tr.push(Trial { n, role: role.clone(), x: x.clone(), misfit: j, by, runs });
            out.push(j);
        }
        Ok(out)
    }

    fn xs(&self, u: &[f64]) -> Vec<f64> {
        self.s.params.iter().zip(u).map(|(p, v)| p.x(*v)).collect()
    }
}

struct NmOut {
    u: Vec<f64>,
    f: f64,
    iterations: usize,
    stopped: &'static str,
}

/// Bounded Nelder-Mead in u (clamped to [0, 1]); `fixed[i]` holds a coordinate (profiles).
fn nelder_mead(cx: &Ctx, u0: &[f64], f0: Option<f64>, fixed: &[bool], max_iter: usize, role: &str, jobs: usize) -> NmOut {
    let free: Vec<usize> = (0..u0.len()).filter(|i| !fixed[*i]).collect();
    let n = free.len();
    let clamp = |v: Vec<f64>| -> Vec<f64> { v.into_iter().map(|x| x.clamp(0.0, 1.0)).collect() };
    let eval = |us: Vec<Vec<f64>>| -> std::result::Result<Vec<f64>, BudgetOut> {
        let pts: Vec<(Vec<f64>, String)> = us.iter().map(|u| (cx.xs(u), role.to_string())).collect();
        cx.batch(&pts, jobs)
    };
    let mut simplex: Vec<(Vec<f64>, f64)> = vec![];
    let start = clamp(u0.to_vec());
    let mut init = vec![];
    if f0.is_none() {
        init.push(start.clone());
    }
    for &i in &free {
        let mut v = start.clone();
        v[i] = if v[i] + 0.15 <= 1.0 { v[i] + 0.15 } else { v[i] - 0.15 };
        init.push(v);
    }
    match eval(init.clone()) {
        Ok(fs) => {
            if let Some(f) = f0 {
                simplex.push((start.clone(), f));
            }
            simplex.extend(init.into_iter().zip(fs));
        }
        Err(_) => return NmOut { u: start, f: f0.unwrap_or(f64::INFINITY), iterations: 0, stopped: "budget" },
    }
    if n == 0 {
        let (u, f) = simplex[0].clone();
        return NmOut { u, f, iterations: 0, stopped: "converged" };
    }
    let mut it = 0;
    let stopped;
    loop {
        simplex.sort_by(|a, b| a.1.total_cmp(&b.1));
        let (fb, fw) = (simplex[0].1, simplex[n].1);
        let size = simplex[1..].iter().map(|(v, _)| free.iter().map(|&i| (v[i] - simplex[0].0[i]).abs()).fold(0.0, f64::max)).fold(0.0, f64::max);
        if fb.is_finite() && (fw - fb).abs() <= cx.s.ftol * fb.abs().max(1e-12) && size <= cx.s.xtol.max(1e-9) * 10.0
            || size <= cx.s.xtol
        {
            stopped = "converged";
            break;
        }
        if it >= max_iter {
            stopped = "iterations";
            break;
        }
        it += 1;
        let mut c = simplex[0].0.clone();
        for &i in &free {
            c[i] = simplex[..n].iter().map(|(v, _)| v[i]).sum::<f64>() / n as f64;
        }
        let w = simplex[n].0.clone();
        let along = |t: f64| -> Vec<f64> {
            let mut v = c.clone();
            for &i in &free {
                v[i] = c[i] + t * (c[i] - w[i]);
            }
            clamp(v)
        };
        let xr = along(1.0);
        let Ok(fr) = eval(vec![xr.clone()]).map(|v| v[0]) else { stopped = "budget"; break };
        if fr < simplex[0].1 {
            let xe = along(2.0);
            let Ok(fe) = eval(vec![xe.clone()]).map(|v| v[0]) else { simplex[n] = (xr, fr); stopped = "budget"; break };
            simplex[n] = if fe < fr { (xe, fe) } else { (xr, fr) };
        } else if fr < simplex[n - 1].1 {
            simplex[n] = (xr, fr);
        } else {
            let xc = if fr < simplex[n].1 { along(0.5) } else { along(-0.5) };
            let Ok(fc) = eval(vec![xc.clone()]).map(|v| v[0]) else { stopped = "budget"; break };
            if fc < fr.min(simplex[n].1) {
                simplex[n] = (xc, fc);
            } else {
                let best = simplex[0].0.clone();
                let shrunk: Vec<Vec<f64>> = simplex[1..].iter().map(|(v, _)| {
                    let mut s = v.clone();
                    for &i in &free {
                        s[i] = best[i] + 0.5 * (v[i] - best[i]);
                    }
                    s
                }).collect();
                let Ok(fs) = eval(shrunk.clone()) else { stopped = "budget"; break };
                for (k, (v, f)) in shrunk.into_iter().zip(fs).enumerate() {
                    simplex[k + 1] = (v, f);
                }
            }
        }
    }
    simplex.sort_by(|a, b| a.1.total_cmp(&b.1));
    NmOut { u: simplex[0].0.clone(), f: simplex[0].1, iterations: it, stopped }
}

/// A band from (offset, misfit) points either side of the minimum: where the misfit crosses
/// `limit`, linear between the points; open when it never does.
fn band(points: &[(f64, f64)], u0: f64, f0: f64, limit: f64) -> ((f64, bool), (f64, bool)) {
    let side = |sign: f64| -> (f64, bool) {
        let mut pts: Vec<(f64, f64)> = points.iter().filter(|(d, _)| d * sign > 0.0).map(|(d, f)| (u0 + d, *f)).collect();
        pts.sort_by(|a, b| ((a.0 - u0).abs()).total_cmp(&(b.0 - u0).abs()));
        let (mut pu, mut pf) = (u0, f0);
        for (u, f) in pts {
            if f > limit {
                let t = if f.is_finite() && f > pf { (limit - pf) / (f - pf) } else { 0.0 };
                return (pu + t.clamp(0.0, 1.0) * (u - pu), true);
            }
            pu = u;
            pf = f;
        }
        (pu, false)
    };
    (side(-1.0), side(1.0))
}

/// Solves A x = b by Gaussian elimination with partial pivoting; None when singular.
fn solve(mut a: Vec<Vec<f64>>, mut b: Vec<f64>) -> Option<Vec<f64>> {
    let n = b.len();
    for k in 0..n {
        let p = (k..n).max_by(|i, j| a[*i][k].abs().total_cmp(&a[*j][k].abs()))?;
        if a[p][k].abs() < 1e-300 {
            return None;
        }
        a.swap(k, p);
        b.swap(k, p);
        for i in k + 1..n {
            let f = a[i][k] / a[k][k];
            for j in k..n {
                a[i][j] -= f * a[k][j];
            }
            b[i] -= f * b[k];
        }
    }
    let mut x = vec![0.0; n];
    for k in (0..n).rev() {
        x[k] = (b[k] - (k + 1..n).map(|j| a[k][j] * x[j]).sum::<f64>()) / a[k][k];
    }
    Some(x)
}

fn refuse(lab: &Lab, id: &str, name: &str, spec: &Value, status: &str, error: String, hint: &str) -> Result<Value> {
    refuse_as(lab, id, name, spec, status, error, hint, None)
}

/// [`refuse`], with the record's `"refusal"` when the instrument's folder is not closed (issue #42).
#[allow(clippy::too_many_arguments)]
fn refuse_as(lab: &Lab, id: &str, name: &str, spec: &Value, status: &str, error: String, hint: &str, refusal: Option<&str>) -> Result<Value> {
    let mut rec = json!({"id": id, "kind": "calibration", "time": now(), "instrument": "calibrate", "of": name, "version": env!("CARGO_PKG_VERSION"),
        "inputs": spec, "refs": run::references(spec), "status": status, "error": error, "hint": hint});
    if let Some(r) = refusal {
        rec["refusal"] = json!(r);
    }
    lab.append(&rec)?;
    Ok(rec)
}

/// Runs a calibration. `progress` prints lines to stderr (the CLI; never MCP).
pub fn calibrate(lab: &Lab, spec: &Value, progress: bool) -> Result<Value> {
    let name = spec["instrument"].as_str().context("a calibration needs \"instrument\"")?.to_string();
    lab.may(&name, "be calibrated")?;
    let inst = instrument::find(&lab.instruments, &name)?;
    let id = lab.next_id()?;
    let started = Instant::now();
    // The calibration's record keeps the fingerprint it was let through on, with that read's version.
    // Not closed (issue #42): one refused calibration, recorded, as for the gate below.
    let fp = match inst.fingerprint() {
        Ok(fp) => fp,
        Err(e) => match instrument::unclosed_code(&e) {
            Some(code) => {
                return refuse_as(lab, &id, &name, spec, "refused", format!("{e:#}"), crate::run::UNCLOSED_HINT, Some(code));
            }
            None => return Err(e),
        },
    };
    let (hash, version) = (fp.hash, fp.version);
    let why = match lab.register()?.judge(&inst.name, Ok(&hash)) {
        Admission::Admitted => None,
        Admission::NotAdmitted => Some("has not passed its selftest"),
        Admission::Changed { .. } | Admission::Unhashable(_) => Some("changed since it passed its selftest"),
    };
    if let Some(why) = why {
        return refuse(lab, &id, &name, spec, "refused", format!("{name} {why}"), &format!("run invntr_selftest with instrument \"{name}\""));
    }
    let s = match parse(lab, spec) {
        Ok(s) => s,
        Err(e) => return refuse(lab, &id, &name, spec, "invalid", format!("{e:#}"), "fix the calibration's spec (invntr calibrate prints its usage; the spec is documented in src/calibrate.rs)"),
    };
    let cx = Ctx { lab, s: &s, id: id.clone(), cache: Mutex::new(HashMap::new()), curves: Mutex::new(HashMap::new()), used: AtomicUsize::new(0), cap: AtomicUsize::new(s.max_runs), order: Mutex::new(vec![]), trials: Mutex::new(vec![]), progress,
        pin: run::Pin { of: "calibration", hash: hash.clone(), version: version.clone() } };
    let np = s.params.len();
    let before: Vec<f64> = s.params.iter().map(|p| p.before).collect();
    let u_start: Vec<f64> = s.params.iter().map(|p| p.u(p.start).clamp(0.0, 1.0)).collect();
    // The start as given when it lies in its bounds (no round trip through u: the base point and
    // the start share their runs when they are the same).
    let x_start: Vec<f64> = s.params.iter().zip(&u_start).map(|(p, u)| if p.start >= p.lo && p.start <= p.hi { p.start } else { p.x(*u) }).collect();

    // The minimum a calibration needs: the base point, the starting point and its first simplex,
    // and the validation before and after. Counted exactly (the cache's sharing included).
    let key_set = |pts: &[Vec<f64>], list: &[Cmp]| -> HashSet<String> {
        pts.iter().flat_map(|x| list.iter().filter_map(|c| cx.inputs(c, x).ok().map(|v| serde_json::to_string(&v).unwrap_or_default())).collect::<Vec<_>>()).collect()
    };
    // The seeded random starts, drawn now (the same seed, the same draws) so the minimum counts them.
    let mut rng = Rng::new(s.seed);
    let start_us: Vec<Vec<f64>> = (0..s.starts).map(|_| (0..np).map(|_| rng.unit()).collect()).collect();
    let mut first = vec![before.clone(), x_start.clone()];
    first.extend(start_us.iter().map(|u| cx.xs(u)));
    for i in 0..np {
        let mut u = u_start.clone();
        u[i] = if u[i] + 0.15 <= 1.0 { u[i] + 0.15 } else { u[i] - 0.15 };
        first.push(cx.xs(&u));
    }
    let need_fit = key_set(&first, &s.cmps).len();
    let need_val = key_set(&[before.clone()], &s.vals).len() * 2;
    if need_fit + need_val > s.max_runs {
        return refuse(lab, &id, &name, spec, "invalid",
            format!("max_runs {} cannot cover the minimum: {need_fit} runs for the base point, the starts and the first simplex, and {need_val} for the validation before and after ({} in all)", s.max_runs, need_fit + need_val),
            "raise max_runs, or fit fewer parameters or use fewer starts");
    }
    let reserve = need_val;

    // Validation before: the base point.
    let mut warnings: Vec<String> = vec![];
    let vbefore = if s.vals.is_empty() { None } else {
        let p = vec![(before.clone(), "validate-before".to_string())];
        if cx.ensure(&p, true, s.jobs, 0).is_err() { warnings.push("the validation at the base point was not run: no budget".into()); None } else { Some(cx.misfit(&before, true)) }
    };

    // The search leaves room for the validation after.
    cx.cap.store(s.max_runs - reserve / 2, Ordering::SeqCst);

    // Base point and seeded random starts, together.
    let mut pts: Vec<(Vec<f64>, String)> = vec![(before.clone(), "base".into())];
    if x_start != before {
        pts.push((x_start.clone(), "start".into()));
    }
    for u in &start_us {
        pts.push((cx.xs(u), "random start".into()));
    }
    let fs = match cx.batch(&pts, s.jobs) {
        Ok(f) => f,
        Err(_) => {
            return refuse(lab, &id, &name, spec, "invalid", format!("max_runs {} cannot cover the base point and the starts", s.max_runs), "raise max_runs or use fewer starts");
        }
    };
    let j_before = fs[0];
    // Where the search starts: the best of the start point and the random starts.
    let mut cands: Vec<(Vec<f64>, f64)> = vec![];
    let off = if x_start != before { 1 } else { 0 };
    cands.push((u_start.clone(), if off == 1 { fs[1] } else { fs[0] }));
    for (k, u) in start_us.iter().enumerate() {
        cands.push((u.clone(), fs[1 + off + k]));
    }
    cands.sort_by(|a, b| a.1.total_cmp(&b.1));
    let (u0, f0) = cands[0].clone();
    let nm = nelder_mead(&cx, &u0, Some(f0), &vec![false; np], s.max_iter, "search", s.jobs);
    let mut u_best = nm.u.clone();
    let mut j_best = nm.f;
    // The best point seen anywhere (a slice can find a lower one).
    let best_seen = |cx: &Ctx| -> Option<(Vec<f64>, f64)> {
        cx.trials.lock().unwrap().iter().filter(|t| t.misfit.is_finite() && t.role != "validate").min_by(|a, b| a.misfit.total_cmp(&b.misfit)).map(|t| (t.x.clone(), t.misfit))
    };
    if !j_best.is_finite() {
        // Every point failed.
        let trials = cx.trials.lock().unwrap().clone();
        // Trials refused because the files changed (rule 10) say why the rest were not run.
        let (other, first_err) = {
            let cache = cx.cache.lock().unwrap();
            let other = cache.values().filter(|r| r.rec["refusal"] == run::OTHER_VERSION).min_by(|a, b| a.id.cmp(&b.id)).and_then(|r| r.error.clone());
            (other, cache.values().find_map(|r| r.error.clone()).unwrap_or_default())
        };
        let (error, hint) = match other {
            Some(e) => (format!("no point could be judged ({} trials); trials were refused because the instrument's files changed: {e}", trials.len()), cx.pin.hint()),
            None => (format!("no point could be judged ({} trials); first error: {first_err}", trials.len()),
                     "run the base inputs with invntr run to see the instrument's error, and check each comparison's model and measured columns".to_string()),
        };
        let members = cx.order.lock().unwrap().clone();
        let rec = json!({"id": id, "kind": "calibration", "time": now(), "instrument": "calibrate", "of": name, "version": env!("CARGO_PKG_VERSION"),
            "calibrated_version": version, "calibrated_instrument_hash": hash, "inputs": spec, "refs": run::references(spec), "members": members,
            "status": "failed", "error": error, "hint": hint,
            "duration_s": (started.elapsed().as_secs_f64() * 1000.0).round() / 1000.0});
        lab.append(&rec)?;
        return Ok(rec);
    }

    // Slices: each parameter moved alone from the fit; and the cross points for the curvature.
    let mut slices: Vec<Vec<(f64, f64)>> = vec![vec![]; np];
    let mut cross: HashMap<(usize, usize), f64> = HashMap::new();
    {
        let mut pts = vec![];
        let mut idx = vec![];
        for i in 0..np {
            for d in SLICE {
                let mut u = u_best.clone();
                let t = (u[i] + d).clamp(0.0, 1.0);
                if (t - u[i]).abs() < 1e-12 {
                    continue;
                }
                u[i] = t;
                pts.push((cx.xs(&u), "slice".to_string()));
                idx.push((i, t - u_best[i], None::<usize>));
            }
        }
        for i in 0..np {
            for j in i + 1..np {
                if u_best[i] + H <= 1.0 && u_best[j] + H <= 1.0 {
                    let mut u = u_best.clone();
                    u[i] += H;
                    u[j] += H;
                    pts.push((cx.xs(&u), "curvature".to_string()));
                    idx.push((i, 0.0, Some(j)));
                }
            }
        }
        match cx.batch(&pts, s.jobs) {
            Ok(fs) => {
                for ((i, d, j), f) in idx.into_iter().zip(fs) {
                    match j {
                        None => slices[i].push((d, f)),
                        Some(j) => {
                            cross.insert((i, j), f);
                        }
                    }
                }
            }
            Err(_) => warnings.push("the slices for the bands were not run: the run budget is spent (the bands are not known)".into()),
        }
    }
    if let Some((x, f)) = best_seen(&cx) {
        if f < j_best * (1.0 - 1e-9) {
            warnings.push(format!("a slice found a lower misfit ({}) than the search ({}): the search stopped short; that point is taken as the fit", crate::present::fmt_num(f, 6), crate::present::fmt_num(j_best, 6)));
            u_best = s.params.iter().zip(&x).map(|(p, v)| p.u(*v)).collect();
            j_best = f;
        }
    }
    let x_best = cx.xs(&u_best);

    // Profiles: the others re-fitted at each point, the points side by side.
    let mut profiles: HashMap<usize, Vec<(f64, f64, Vec<f64>, &'static str)>> = HashMap::new();
    for &i in &s.profile {
        let offs: Vec<f64> = PROFILE.iter().map(|d| (u_best[i] + d).clamp(0.0, 1.0) - u_best[i]).filter(|d| d.abs() > 1e-12).collect();
        let res: Mutex<Vec<(f64, f64, Vec<f64>, &'static str)>> = Mutex::new(vec![]);
        let next = AtomicUsize::new(0);
        std::thread::scope(|sc| {
            for _ in 0..s.jobs.min(offs.len()).max(1) {
                sc.spawn(|| loop {
                    let k = next.fetch_add(1, Ordering::SeqCst);
                    if k >= offs.len() {
                        break;
                    }
                    let mut u = u_best.clone();
                    u[i] += offs[k];
                    let mut fixed = vec![false; np];
                    fixed[i] = true;
                    let o = nelder_mead(&cx, &u, None, &fixed, s.profile_iter, &format!("profile {}", s.params[i].name), 1);
                    res.lock().unwrap().push((offs[k], o.f, cx.xs(&o.u), o.stopped));
                });
            }
        });
        let mut r = res.into_inner().unwrap();
        r.sort_by(|a, b| a.0.total_cmp(&b.0));
        if r.iter().any(|p| !p.1.is_finite()) {
            warnings.push(format!("the profile of {} ran out of budget or failed at some points", s.params[i].name));
        }
        let short: Vec<&str> = r.iter().filter(|p| p.3 != "converged").map(|p| p.3).collect();
        if !short.is_empty() {
            warnings.push(format!("the profile of {}: {} of its {} points stopped before their re-fit converged ({}): their misfits are upper bounds, so its band may be narrower than the true profile's", s.params[i].name, short.len(), r.len(),
                if short.contains(&"budget") { "the run budget was spent" } else { "the iteration limit" }));
        }
        profiles.insert(i, r);
    }
    if let Some((x, f)) = best_seen(&cx) {
        if f < j_best * (1.0 - 1e-9) {
            warnings.push(format!("a profile found a lower misfit ({}) than the fit ({}): the search stopped short; that point is taken as the fit (the slices are around the earlier one)", crate::present::fmt_num(f, 6), crate::present::fmt_num(j_best, 6)));
            u_best = s.params.iter().zip(&x).map(|(p, v)| p.u(*v)).collect();
            j_best = f;
        }
    }
    let x_best = if cx.xs(&u_best) != x_best { cx.xs(&u_best) } else { x_best };

    // Validation after, at the fit, with the budget kept for it.
    cx.cap.store(s.max_runs, Ordering::SeqCst);
    let vafter = if s.vals.is_empty() { None } else {
        let p = vec![(x_best.clone(), "validate-after".to_string())];
        let n0 = cx.trials.lock().unwrap().len() + 1;
        if cx.ensure(&p, true, s.jobs, n0).is_err() { warnings.push("the validation at the fit was not run: no budget".into()); None } else { Some(cx.misfit(&x_best, true)) }
    };

    // ---------------------------------------------------------------------------------------------
    // The record.
    let limit = j_best * s.band_factor;
    let mut pvals = Map::new();
    let mut fitted = Map::new();
    let mut hd = vec![f64::NAN; np];
    let mut at_bound = vec![false; np];
    for (i, p) in s.params.iter().enumerate() {
        let ub = u_best[i];
        at_bound[i] = ub <= 0.01 || ub >= 0.99;
        let sl = &slices[i];
        let fm = sl.iter().find(|(d, _)| (d + H).abs() < 1e-9).map(|x| x.1);
        let fp = sl.iter().find(|(d, _)| (d - H).abs() < 1e-9).map(|x| x.1);
        if let (Some(a), Some(b)) = (fm, fp) {
            hd[i] = (a - 2.0 * j_best + b) / (H * H);
        }
        let ((sl_lo, sl_lo_closed), (sl_hi, sl_hi_closed)) = band(sl, ub, j_best, limit);
        let mut v = json!({
            "value": x_best[i], "before": before[i], "min": p.lo, "max": p.hi, "log": p.log,
            "kind": if p.scale { "scale" } else { "input" },
            "paths": p.targets.iter().map(|t| json!({"path": t.path, "times": t.times})).collect::<Vec<_>>(),
            "comparisons": p.only, "u": ub, "at_bound": at_bound[i],
            "slice_band": [p.x(sl_lo), p.x(sl_hi)], "slice_band_closed": [sl_lo_closed, sl_hi_closed],
            "slice": sl.iter().map(|(d, f)| json!([p.x(ub + d), if f.is_finite() { json!(f) } else { Value::Null }])).collect::<Vec<_>>(),
        });
        let (mut blo, mut bhi, mut closed, mut from) = (p.x(sl_lo), p.x(sl_hi), [sl_lo_closed, sl_hi_closed], "slice");
        if let Some(pr) = profiles.get(&i) {
            let pts: Vec<(f64, f64)> = pr.iter().map(|(d, f, _, _)| (*d, *f)).collect();
            let ((lo, lc), (hi, hc)) = band(&pts, ub, j_best, limit);
            v["profile_band"] = json!([p.x(lo), p.x(hi)]);
            v["profile_band_closed"] = json!([lc, hc]);
            v["profile"] = json!(pr.iter().map(|(d, f, xs, st)| json!({"value": p.x(ub + d), "misfit": if f.is_finite() { json!(f) } else { Value::Null }, "refit": st,
                "others": s.params.iter().zip(xs).enumerate().filter(|(k, _)| *k != i).map(|(_, (q, x))| (q.name.clone(), json!(x))).collect::<Map<String, Value>>()})).collect::<Vec<_>>());
            (blo, bhi, closed, from) = (p.x(lo), p.x(hi), [lc, hc], "profile");
        }
        v["band"] = json!([blo, bhi]);
        v["band_from"] = json!(from);
        v["band_closed"] = json!(closed);
        if at_bound[i] {
            warnings.push(format!("{} sits at {} bound ({}): the best fit may lie beyond it; widen the bound, or the model lacks something", p.name, if ub <= 0.01 { "its lower" } else { "its upper" }, crate::present::fmt_num(x_best[i], 4)));
        }
        if !closed[0] && !closed[1] {
            warnings.push(format!("{} is not pinned: the misfit stays within {} times its minimum over the whole range tried ({} to {}, by {from})", p.name, s.band_factor, crate::present::fmt_num(blo, 4), crate::present::fmt_num(bhi, 4)));
        } else if !closed[0] || !closed[1] {
            warnings.push(format!("{}'s band is open on the {} side (the misfit stays within {} times its minimum out to {}, by {from})", p.name, if !closed[0] { "low" } else { "high" }, s.band_factor, crate::present::fmt_num(if !closed[0] { blo } else { bhi }, 4)));
        }
        pvals.insert(p.name.clone(), v);
        fitted.insert(p.name.clone(), json!(x_best[i]));
    }
    // Curvature: correlations and how much wider each band is with the others free.
    let mut correlations = vec![];
    let ok_idx: Vec<usize> = (0..np).filter(|&i| hd[i].is_finite() && hd[i] > 0.0).collect();
    if ok_idx.len() >= 2 {
        let m = ok_idx.len();
        let mut hm = vec![vec![0.0; m]; m];
        let mut complete = true;
        for (a, &i) in ok_idx.iter().enumerate() {
            hm[a][a] = hd[i];
            for (b, &j) in ok_idx.iter().enumerate().skip(a + 1) {
                let (fi, fj) = (slices[i].iter().find(|(d, _)| (d - H).abs() < 1e-9).map(|x| x.1), slices[j].iter().find(|(d, _)| (d - H).abs() < 1e-9).map(|x| x.1));
                match (cross.get(&(i.min(j), i.max(j))), fi, fj) {
                    (Some(fij), Some(fi), Some(fj)) if fij.is_finite() => {
                        let h = (fij - fi - fj + j_best) / (H * H);
                        hm[a][b] = h;
                        hm[b][a] = h;
                    }
                    _ => complete = false,
                }
            }
        }
        if complete {
            // The inverse, column by column.
            let mut inv = vec![vec![0.0; m]; m];
            let mut ok = true;
            for c in 0..m {
                let mut e = vec![0.0; m];
                e[c] = 1.0;
                match solve(hm.clone(), e) {
                    Some(col) => (0..m).for_each(|r| inv[r][c] = col[r]),
                    None => ok = false,
                }
            }
            // A bowl in every direction: the curvature must be positive definite (positive
            // diagonal entries of the inverse are not enough; an indefinite one gives |rho| > 1).
            if ok && positive_definite(&hm) {
                for (a, &i) in ok_idx.iter().enumerate() {
                    let wide = (hm[a][a] * inv[a][a]).sqrt();
                    pvals[&s.params[i].name]["widening"] = json!(wide);
                    for (b, &j) in ok_idx.iter().enumerate().skip(a + 1) {
                        let rho = inv[a][b] / (inv[a][a] * inv[b][b]).sqrt();
                        correlations.push(json!({"a": s.params[i].name, "b": s.params[j].name, "rho": rho}));
                        if rho.abs() > 0.8 {
                            warnings.push(format!("{} and {} trade off (correlation {:.2} from the misfit's curvature at the fit): the data pin a combination of them better than each one", s.params[i].name, s.params[j].name, rho));
                        }
                    }
                    if wide > 1.5 && !s.profile.contains(&i) {
                        warnings.push(format!("{}'s band is a slice (the others held at the fit); with the others free to re-adjust it would be about {:.1} times wider (from the curvature): profile it to know", s.params[i].name, wide));
                    }
                }
            } else {
                warnings.push("the misfit is not bowl-shaped at the fit in every direction (a bound, a flat valley, or noise in the runs): no correlations".into());
            }
        }
    }
    for &i in &s.profile {
        if let (Some(pb), Some(sb)) = (pvals[&s.params[i].name]["profile_band"].as_array(), pvals[&s.params[i].name]["slice_band"].as_array()) {
            let w = |b: &Vec<Value>| { let (a, c) = (b[0].as_f64().unwrap_or(0.0), b[1].as_f64().unwrap_or(0.0)); if s.params[i].log { (c / a).abs().ln() } else { (c - a).abs() } };
            if w(sb) > 0.0 && w(pb) / w(sb) > 1.5 {
                warnings.push(format!("{}'s profile band is {:.1} times its slice band: it trades off with the others (see its profile: the others' values move along it)", s.params[i].name, w(pb) / w(sb)));
            }
        }
    }

    // Per comparison: misfit before and after, the predicted curves, the runs.
    let mut by_cmp = Map::new();
    let mut curves = Map::new();
    let mut table = String::from("comparison,role,x,measured,before,after\n");
    let mut best_runs = Map::new();
    let mut base_runs = Map::new();
    let mut svg_panels = vec![];
    for (validate, list) in [(false, &s.cmps), (true, &s.vals)] {
        for (k, c) in list.iter().enumerate() {
            let (eb, rb) = cx.eval_cmp(c, k, validate, &before);
            let (ea, ra) = cx.eval_cmp(c, k, validate, &x_best);
            let pts_of = |x: &[f64]| -> Vec<Value> {
                let Some(r) = cx.run_for(c, x).filter(|r| r.ok) else { return vec![] };
                let Ok(p) = cx.model(&r, c, k, validate) else { return vec![] };
                let sc = cx.scale(c, x);
                let step = (p.len() / 400).max(1);
                p.iter().step_by(step).map(|(a, b)| json!([a, b * sc])).collect()
            };
            let entry = json!({"metric": c.metric.name(), "metric_words": c.metric.words(), "weight": c.weight, "before": eb.misfit, "after": ea.misfit,
                "points": c.y.len() - ea.dropped, "dropped_outside_model": ea.dropped, "dropped_by_x_range": c.dropped_range,
                "why_before": eb.why, "why_after": ea.why, "before_run": rb, "after_run": ra, "measured_run": c.measured_run, "measured": c.measured_label});
            if validate { } else { by_cmp.insert(c.name.clone(), entry.clone()); }
            if let Some(r) = &ra { if !validate { best_runs.insert(c.name.clone(), json!(r)); } }
            if let Some(r) = &rb { if !validate { base_runs.insert(c.name.clone(), json!(r)); } }
            let step = (c.y.len() / 400).max(1);
            let meas: Vec<Value> = if c.scalar { vec![json!(c.y[0])] } else { c.x.iter().zip(&c.y).step_by(step).map(|(a, b)| json!([a, b])).collect() };
            curves.insert(c.name.clone(), json!({
                "role": if validate { "validate" } else { "fit" }, "scalar": c.scalar, "metric": c.metric.name(), "log_y": c.metric == Metric::RmsLog,
                "x_label": if c.meas_x.is_empty() { &c.mx } else { &c.meas_x }, "y_label": if c.meas_y.is_empty() { &c.my } else { &c.meas_y },
                "model_x": c.mx, "model_y": c.my, "measured_label": c.measured_label, "measured_run": c.measured_run,
                "measured": meas, "before": if c.scalar { json!(eb.pred.first().cloned().flatten()) } else { json!(pts_of(&before)) },
                "after": if c.scalar { json!(ea.pred.first().cloned().flatten()) } else { json!(pts_of(&x_best)) },
                "before_run": rb, "after_run": ra, "misfit_before": eb.misfit, "misfit_after": ea.misfit}));
            let role = if validate { "validate" } else { "fit" };
            let f = |v: Option<f64>| v.map(|x| format!("{x}")).unwrap_or_default();
            let q = |s: &str| if s.contains([',', '"']) { format!("\"{}\"", s.replace('"', "\"\"")) } else { s.to_string() };
            if c.scalar {
                table += &format!("{},{role},,{},{},{}\n", q(&c.name), c.y[0], f(eb.pred[0]), f(ea.pred[0]));
            } else {
                for i in 0..c.y.len() {
                    table += &format!("{},{role},{},{},{},{}\n", q(&c.name), c.x[i], c.y[i], f(eb.pred[i]), f(ea.pred[i]));
                }
            }
            svg_panels.push((c.name.clone(), role, c.clone(), eb, ea, pts_of(&before), pts_of(&x_best)));
        }
    }
    let mut validation = Map::new();
    for (k, c) in s.vals.iter().enumerate() {
        let b = vbefore.as_ref().and_then(|v| v.1[k]);
        let a = vafter.as_ref().and_then(|v| v.1[k]);
        let e = &curves[&c.name];
        validation.insert(c.name.clone(), json!({"metric": c.metric.name(), "before": b, "after": a, "before_run": e["before_run"], "after_run": e["after_run"], "measured_run": c.measured_run, "fitted": false}));
    }
    let trials = cx.trials.lock().unwrap().clone();
    let members = cx.order.lock().unwrap().clone();
    let used = cx.used.load(Ordering::SeqCst);
    let mut tcsv = format!("n,role,misfit,{},{},runs\n", s.params.iter().map(|p| p.name.clone()).collect::<Vec<_>>().join(","), s.cmps.iter().map(|c| format!("misfit {}", c.name).replace(',', " ")).collect::<Vec<_>>().join(","));
    for t in &trials {
        tcsv += &format!("{},{},{},{},{},{}\n", t.n, t.role, if t.misfit.is_finite() { t.misfit.to_string() } else { String::new() },
            t.x.iter().map(|v| v.to_string()).collect::<Vec<_>>().join(","), t.by.iter().map(|v| v.map(|x| x.to_string()).unwrap_or_default()).collect::<Vec<_>>().join(","), t.runs.join(" "));
    }
    if nm.stopped == "budget" {
        warnings.push(format!("the search stopped at the run budget ({} runs): the fit is the best point found, not a converged minimum", s.max_runs));
    } else if nm.stopped == "iterations" {
        warnings.push(format!("the search stopped after {} iterations without converging", nm.iterations));
    }
    for (name, e) in &by_cmp {
        if e["dropped_outside_model"].as_u64().unwrap_or(0) > 0 {
            warnings.push(format!("{name}: {} measured points lie outside the model's x range and are not compared", e["dropped_outside_model"]));
        }
    }
    // Runs whose instrument files changed while they ran (issue #38) kept no readings, so the
    // search took their points as points that could not be judged and steered away from them.
    let mut moved: Vec<String> = cx.cache.lock().unwrap().values().filter(|r| r.rec["error_source"] == run::FILES_CHANGED).map(|r| r.id.clone()).collect();
    if !moved.is_empty() {
        moved.sort();
        warnings.push(format!("{} of its runs failed because the instrument's files changed while they ran (first: {}); the search could not judge those points, so the fit may be off: run the calibration again once the files stop changing", moved.len(), moved[0]));
    }
    // Trials refused because the files are not the ones the calibration started on (rule 10).
    let mut other: Vec<(String, String, String)> = cx.cache.lock().unwrap().values().filter(|r| r.rec["refusal"] == run::OTHER_VERSION)
        .map(|r| (r.id.clone(), r.rec["version"].as_str().unwrap_or("?").to_string(), r.rec["instrument_hash"].as_str().unwrap_or("").to_string())).collect();
    if !other.is_empty() {
        other.sort();
        let (first, v, h) = &other[0];
        warnings.push(format!("{} of its trials {} refused because the instrument's files changed during the calibration (first: {first}): {}. A calibration runs one version: the fit uses only trials on the files it started on; run the calibration again to fit the new files", other.len(), if other.len() == 1 { "was" } else { "were" }, cx.pin.moved(&name, v, h)));
    }
    let improvement = if j_best > 0.0 { j_before / j_best } else { f64::INFINITY };
    let num = |x: f64| if x.is_finite() { json!(x) } else { Value::Null };
    let mut values = json!({
        "fitted": fitted, "parameters": pvals,
        "misfit": {"before": num(j_before), "after": num(j_best), "improvement": num(improvement), "by_comparison": by_cmp,
            "how": "the weighted mean of the comparisons' metrics; a band is where it stays within band_factor times its minimum"},
        "validation": validation,
        "validation_misfit": {"before": vbefore.as_ref().map(|v| num(v.0)), "after": vafter.as_ref().map(|v| num(v.0))},
        "band_factor": s.band_factor, "correlations": correlations,
        "best_runs": best_runs, "base_runs": base_runs,
        "search": {"iterations": nm.iterations, "stopped": nm.stopped, "converged": nm.stopped == "converged", "starts": s.starts, "seed": s.seed, "method": "bounded Nelder-Mead in [0,1] coordinates (log where asked)"},
        "trials": trials.len(), "runs": members.len(), "max_runs": s.max_runs, "runs_used": used,
        "curves": curves,
        "warnings": warnings,
    });
    values["ok"] = json!(values["warnings"].as_array().is_some_and(|w| w.is_empty()));
    let mut files = Map::new();
    files.insert("predicted_vs_measured.csv".into(), json!(lab.put(table.as_bytes())?));
    files.insert("trials.csv".into(), json!(lab.put(tcsv.as_bytes())?));
    files.insert("plot.svg".into(), json!(lab.put(svg(&svg_panels).as_bytes())?));
    let mut inputs = spec.clone();
    inputs["base"] = s.base.clone();
    inputs["max_runs"] = json!(s.max_runs);
    inputs["jobs"] = json!(s.jobs);
    inputs["seed"] = json!(s.seed);
    inputs["band_factor"] = json!(s.band_factor);
    let canonical = serde_json::to_string(&json!({"values": values, "files": files}))?;
    let rec = json!({
        "id": id, "kind": "calibration", "time": now(), "instrument": "calibrate", "of": name, "version": env!("CARGO_PKG_VERSION"),
        "calibrated_version": version, "calibrated_instrument_hash": hash, "inputs": inputs,
        "refs": run::references(spec), "units": run::references(spec).into_iter().map(|mut r| {
            r["status"] = json!("unchecked");
            r["why"] = json!(if r["ref"].as_str().is_some_and(|x| x.contains('/')) { "a measured file: the kernel does not check the units of a file's columns" } else { "passed on to the trials, which check its unit against their inputs (see a trial's units); a number read for a start or a scale is taken as it is" });
            r
        }).collect::<Vec<_>>(), "members": members, "values": values, "files": files, "input_files": {},
        "output_hash": sha256_hex(canonical.as_bytes()), "status": "ok",
        "duration_s": (started.elapsed().as_secs_f64() * 1000.0).round() / 1000.0,
    });
    lab.append(&rec)?;
    if let Some(study) = spec["study"].as_str() {
        let mut ids = vec![id.clone()];
        ids.extend(rec["members"].as_array().into_iter().flatten().filter_map(|x| x.as_str().map(String::from)));
        lab.add_to_study(study, &ids, None)?;
    }
    Ok(rec)
}

// ---------------------------------------------------------------------------------------------
// The plot: one panel per comparison, measured as dots, the model before (dashed) and after.

fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

fn ticks(lo: f64, hi: f64, log: bool) -> Vec<f64> {
    if log {
        let (a, b) = (lo.log10().floor() as i32, hi.log10().ceil() as i32);
        let mut t = vec![];
        for e in a..=b {
            for m in [1.0, 2.0, 5.0] {
                let v = m * 10f64.powi(e);
                if v >= lo && v <= hi {
                    t.push(v);
                }
            }
        }
        return t;
    }
    let span = hi - lo;
    if !(span > 0.0) {
        return vec![lo];
    }
    let raw = span / 5.0;
    let mag = 10f64.powf(raw.log10().floor());
    let step = [1.0, 2.0, 2.5, 5.0, 10.0].iter().map(|m| m * mag).find(|s| span / s <= 6.0).unwrap_or(mag * 10.0);
    let mut t = vec![];
    let mut v = (lo / step).ceil() * step;
    while v <= hi + 1e-12 * step {
        t.push(v);
        v += step;
    }
    t
}

type Panel = (String, &'static str, Cmp, Eval, Eval, Vec<Value>, Vec<Value>);

fn svg(panels: &[Panel]) -> String {
    let (w, h, ml, mr, mt, mb) = (640.0, 240.0, 64.0, 16.0, 30.0, 40.0);
    let total = h * panels.len().max(1) as f64;
    let mut s = format!("<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{w}\" height=\"{total}\" viewBox=\"0 0 {w} {total}\" font-family=\"sans-serif\" font-size=\"11\">\n<rect width=\"100%\" height=\"100%\" fill=\"white\"/>\n");
    for (k, (name, role, c, eb, ea, pb, pa)) in panels.iter().enumerate() {
        let y0 = k as f64 * h;
        let fmt = |v: Option<f64>| v.map(|x| crate::present::fmt_num(x, 3)).unwrap_or_else(|| "-".into());
        s += &format!("<text x=\"{ml}\" y=\"{}\" font-weight=\"bold\">{} ({role}): {} {} before, {} after</text>\n", y0 + 18.0, esc(name), c.metric.name(), fmt(eb.misfit), fmt(ea.misfit));
        if c.scalar {
            let vals = [("measured", Some(c.y[0]), "#222"), ("before", eb.pred[0], "#c0392b"), ("after", ea.pred[0], "#1f6fb4")];
            let hi = vals.iter().filter_map(|v| v.1).fold(0.0f64, |a, b| a.max(b.abs())) * 1.15;
            for (i, (lab, v, col)) in vals.iter().enumerate() {
                let bx = ml + 40.0 + i as f64 * 150.0;
                if let Some(v) = v {
                    let bh = if hi > 0.0 { v.abs() / hi * (h - mt - mb) } else { 0.0 };
                    s += &format!("<rect x=\"{bx}\" y=\"{}\" width=\"60\" height=\"{bh}\" fill=\"{col}\" opacity=\"0.8\"/>\n", y0 + h - mb - bh);
                    s += &format!("<text x=\"{}\" y=\"{}\" text-anchor=\"middle\">{}</text>\n", bx + 30.0, y0 + h - mb - bh - 4.0, crate::present::fmt_num(*v, 4));
                }
                s += &format!("<text x=\"{}\" y=\"{}\" text-anchor=\"middle\">{lab}</text>\n", bx + 30.0, y0 + h - mb + 14.0);
            }
            continue;
        }
        let xy = |v: &Vec<Value>| -> Vec<(f64, f64)> { v.iter().filter_map(|p| Some((p.get(0)?.as_f64()?, p.get(1)?.as_f64()?))).collect() };
        let (mb_pts, ma_pts) = (xy(pb), xy(pa));
        let meas: Vec<(f64, f64)> = c.x.iter().cloned().zip(c.y.iter().cloned()).collect();
        let log = c.metric == Metric::RmsLog;
        let all: Vec<(f64, f64)> = meas.iter().chain(&mb_pts).chain(&ma_pts).cloned().filter(|p| !log || p.1 > 0.0).collect();
        if all.is_empty() {
            continue;
        }
        let (mut x0, mut x1) = (c.x.first().cloned().unwrap_or(0.0), c.x.last().cloned().unwrap_or(1.0));
        if !(x1 > x0) {
            x0 = all.iter().map(|p| p.0).fold(f64::INFINITY, f64::min);
            x1 = all.iter().map(|p| p.0).fold(f64::NEG_INFINITY, f64::max);
        }
        let inx: Vec<f64> = all.iter().filter(|p| p.0 >= x0 && p.0 <= x1).map(|p| p.1).collect();
        let (mut ylo, mut yhi) = (inx.iter().cloned().fold(f64::INFINITY, f64::min), inx.iter().cloned().fold(f64::NEG_INFINITY, f64::max));
        if !(yhi > ylo) {
            yhi = ylo + 1.0;
        }
        if log {
            ylo /= 1.2;
            yhi *= 1.2;
        } else {
            let pad = 0.06 * (yhi - ylo);
            ylo -= pad;
            yhi += pad;
        }
        let sx = |x: f64| ml + (x - x0) / (x1 - x0) * (w - ml - mr);
        let sy = |y: f64| {
            let t = if log { (y.max(1e-300).ln() - ylo.ln()) / (yhi.ln() - ylo.ln()) } else { (y - ylo) / (yhi - ylo) };
            y0 + h - mb - t * (h - mt - mb)
        };
        s += &format!("<rect x=\"{ml}\" y=\"{}\" width=\"{}\" height=\"{}\" fill=\"none\" stroke=\"#bbb\"/>\n", y0 + mt, w - ml - mr, h - mt - mb);
        for t in ticks(x0, x1, false) {
            s += &format!("<line x1=\"{0}\" x2=\"{0}\" y1=\"{1}\" y2=\"{2}\" stroke=\"#eee\"/><text x=\"{0}\" y=\"{3}\" text-anchor=\"middle\">{4}</text>\n", sx(t), y0 + mt, y0 + h - mb, y0 + h - mb + 14.0, crate::present::fmt_num(t, 4));
        }
        for t in ticks(ylo, yhi, log) {
            s += &format!("<line x1=\"{ml}\" x2=\"{}\" y1=\"{1}\" y2=\"{1}\" stroke=\"#eee\"/><text x=\"{2}\" y=\"{3}\" text-anchor=\"end\">{4}</text>\n", w - mr, sy(t), ml - 4.0, sy(t) + 4.0, crate::present::fmt_num(t, 3));
        }
        s += &format!("<text x=\"{}\" y=\"{}\" text-anchor=\"middle\">{}</text>\n", (ml + w - mr) / 2.0, y0 + h - 6.0, esc(&c.mx));
        s += &format!("<text x=\"12\" y=\"{0}\" transform=\"rotate(-90 12 {0})\" text-anchor=\"middle\">{1}</text>\n", y0 + (mt + h - mb) / 2.0, esc(&c.my));
        let line = |pts: &[(f64, f64)], col: &str, dash: &str| -> String {
            let p: Vec<String> = pts.iter().filter(|p| p.0 >= x0 && p.0 <= x1 && (!log || p.1 > 0.0)).map(|p| format!("{:.2},{:.2}", sx(p.0), sy(p.1))).collect();
            format!("<polyline points=\"{}\" fill=\"none\" stroke=\"{col}\" stroke-width=\"1.6\" stroke-dasharray=\"{dash}\"/>\n", p.join(" "))
        };
        let step = (meas.len() / 400).max(1);
        for (x, y) in meas.iter().step_by(step) {
            if !log || *y > 0.0 {
                s += &format!("<circle cx=\"{:.2}\" cy=\"{:.2}\" r=\"1.8\" fill=\"#222\"/>\n", sx(*x), sy(*y));
            }
        }
        s += &line(&mb_pts, "#c0392b", "5 4");
        s += &line(&ma_pts, "#1f6fb4", "");
        s += &format!("<text x=\"{}\" y=\"{}\" text-anchor=\"end\"><tspan fill=\"#222\">● measured</tspan>  <tspan fill=\"#c0392b\">- - before</tspan>  <tspan fill=\"#1f6fb4\">— after</tspan></text>\n", w - mr - 4.0, y0 + mt + 14.0);
    }
    s + "</svg>\n"
}

/// What MCP and the CLI print: the record without the trials' and curves' bulk.
pub fn summary(rec: &Value) -> Value {
    let mut s = json!({"run": rec["id"], "kind": "calibration", "of": rec["of"], "status": rec["status"]});
    for k in ["error", "hint", "duration_s", "refusal"] {
        if !rec[k].is_null() {
            s[k] = rec[k].clone();
        }
    }
    if let Some(v) = rec["values"].as_object() {
        let mut v = v.clone();
        v.remove("curves");
        if let Some(p) = v.get_mut("parameters").and_then(Value::as_object_mut) {
            for (_, x) in p.iter_mut() {
                if let Some(o) = x.as_object_mut() {
                    o.remove("slice");
                    o.remove("profile");
                }
            }
        }
        s["values"] = Value::Object(v);
        let m = rec["members"].as_array().cloned().unwrap_or_default();
        s["members"] = if m.len() > 4 { json!(format!("{} ... {} ({} runs)", m[0].as_str().unwrap_or(""), m[m.len() - 1].as_str().unwrap_or(""), m.len())) } else { json!(m) };
        s["files"] = json!(["predicted_vs_measured.csv", "trials.csv", "plot.svg"]);
    }
    s
}

/// The CLI: a spec file (or inline JSON), flags on top.
pub fn spec_from_args(args: &[String]) -> Result<Value> {
    let first = args.first().context(USAGE)?;
    let text = if first.trim_start().starts_with('{') { first.clone() } else { std::fs::read_to_string(first).with_context(|| format!("{first}: not JSON and not a file\n{USAGE}"))? };
    let mut spec: Value = serde_json::from_str(&text).with_context(|| format!("{first} is not a JSON object"))?;
    if !spec.is_object() {
        bail!("the spec must be a JSON object\n{USAGE}");
    }
    for a in &args[1..] {
        if let Some(x) = a.strip_prefix("--jobs=") {
            spec["jobs"] = json!(x.parse::<u64>().context("--jobs=N")?);
        } else if let Some(x) = a.strip_prefix("--max-runs=") {
            spec["max_runs"] = json!(x.parse::<u64>().context("--max-runs=N")?);
        } else if let Some(x) = a.strip_prefix("--seed=") {
            spec["seed"] = json!(x.parse::<u64>().context("--seed=S")?);
        } else if let Some(x) = a.strip_prefix("--study=") {
            spec["study"] = json!(x);
        } else {
            bail!("unknown option {a}\n{USAGE}");
        }
    }
    Ok(spec)
}

/// Whether a symmetric matrix is positive definite (Cholesky succeeds with positive pivots).
fn positive_definite(a: &[Vec<f64>]) -> bool {
    let n = a.len();
    let mut l = vec![vec![0.0; n]; n];
    for i in 0..n {
        for j in 0..=i {
            let s: f64 = (0..j).map(|k| l[i][k] * l[j][k]).sum();
            if i == j {
                let d = a[i][i] - s;
                if !(d > 0.0 && d.is_finite()) {
                    return false;
                }
                l[i][i] = d.sqrt();
            } else {
                l[i][j] = (a[i][j] - s) / l[j][j];
            }
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interpolation_and_tidy() {
        let p = tidy(vec![(2.0, 4.0), (1.0, 1.0), (2.0, 6.0), (3.0, 9.0)]);
        assert_eq!(p, vec![(1.0, 1.0), (2.0, 5.0), (3.0, 9.0)]);
        assert_eq!(interp(&p, 1.5), Some(3.0));
        assert_eq!(interp(&p, 0.5), None);
        assert_eq!(interp(&p, 3.0), Some(9.0));
    }

    #[test]
    fn metrics() {
        assert!((Metric::RmsLog.eval(&[2.0, 0.5], &[1.0, 1.0]).unwrap() - 2f64.ln()).abs() < 1e-12);
        assert!(Metric::RmsLog.eval(&[0.0], &[1.0]).is_none());
        assert!((Metric::Nrms.eval(&[2.0], &[1.0]).unwrap() - 1.0).abs() < 1e-12);
    }

    #[test]
    fn bands_cross_linearly() {
        let pts = vec![(-0.2, 3.0), (-0.1, 1.5), (0.1, 1.05), (0.2, 1.05)];
        let ((lo, lc), (hi, hc)) = band(&pts, 0.5, 1.0, 1.2);
        assert!((lo - (0.5 - 0.1 * 0.2 / 0.5)).abs() < 1e-12 && lc);
        assert!((hi - 0.7).abs() < 1e-12 && !hc);
    }

    #[test]
    fn csv_quoted() {
        let (h, r) = csv_rows("a,b\n\"x, y\",2\n");
        assert_eq!(h, vec!["a", "b"]);
        assert_eq!(r[0], vec!["x, y", "2"]);
    }

    #[test]
    fn bowl_or_not() {
        assert!(positive_definite(&[vec![2.0, 1.0], vec![1.0, 3.0]]));
        // Positive diagonal, indefinite (a saddle): no correlations may be read from it.
        assert!(!positive_definite(&[vec![1.0, 2.0], vec![2.0, 1.0]]));
        // Positive diagonal, eigenvalues 3.2, -0.1, -0.1: indefinite.
        assert!(!positive_definite(&[vec![1.0, 1.1, 1.1], vec![1.1, 1.0, 1.1], vec![1.1, 1.1, 1.0]]));
    }

    #[test]
    fn solves() {
        let x = solve(vec![vec![2.0, 1.0], vec![1.0, 3.0]], vec![3.0, 5.0]).unwrap();
        assert!((x[0] - 0.8).abs() < 1e-12 && (x[1] - 1.4).abs() < 1e-12);
    }
}
