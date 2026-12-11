//! Following the journal live (`bench-view --follow`): while an AI drives the Bench, the window
//! shows each record as it lands. Here is the part with no drawing in it, so it can be tested:
//! which record to show, pausing while a person uses the window, the study filter, the ticker's
//! lines, the words for claims, reviews and refusals, and a running sweep put together from the
//! members already journalled.
//!
//! Nothing here invents a number: every line and every dot is read from a journalled record (a
//! running sweep's histogram is drawn from its members' own readings; the kernel writes the
//! sweep's record, with its statistics, only when the sweep ends).

use crate::present;
use crate::render::Camera;
use serde_json::{Map, Value, json};
use std::collections::HashMap;

// ---------------------------------------------------------------------------------------------
// Which record to show

/// What following shows for a new record.
#[derive(Clone, Debug, PartialEq)]
pub enum Target {
    /// Select this record: a run (finished, refused, invalid or failed), a finished sweep, a
    /// claim, a review, an import, a replay.
    Record(String),
    /// A sweep still running: its members so far (the id is the one its members carry).
    LiveSweep(String),
}

/// Whether a record belongs to `study`: listed in `studies.json` (a sweep member through its
/// sweep), or naming the study itself (claims, reviews; a sweep's own spec).
pub fn in_study(r: &Value, study: &str, studies: &[Value]) -> bool {
    if r["study"].as_str() == Some(study) || (r["inputs"]["study"].as_str() == Some(study) && r["kind"] == "sweep") {
        return true;
    }
    let Some(st) = studies.iter().find(|s| s["name"].as_str() == Some(study)) else { return false };
    let runs = st["runs"].as_array();
    let listed = |id: &str| runs.is_some_and(|a| a.iter().any(|x| x.as_str() == Some(id)));
    r["id"].as_str().is_some_and(listed) || r["sweep"].as_str().is_some_and(listed)
}

/// Whether following may show this record. Self-checks never take the screen (they collapse to
/// one ticker line); with a study filter, only the study's records do.
pub fn eligible(r: &Value, filter: Option<&str>, studies: &[Value]) -> bool {
    if r["kind"] == "selftest" {
        return false;
    }
    match filter {
        None => true,
        Some(s) => in_study(r, s, studies),
    }
}

/// The record to show among those that landed from index `from` on (the journal is append-only:
/// newest is last, whatever the ids say). A sweep member stands for its sweep: the finished
/// sweep when its record is in, else the sweep still running (never the member itself, so 120
/// members do not fly the camera 120 times). Returns the record's index and what to show.
pub fn pick(journal: &[Value], from: usize, studies: &[Value], filter: Option<&str>) -> Option<(usize, Target)> {
    for (i, r) in journal.iter().enumerate().skip(from).rev() {
        if let Some(sw) = r["sweep"].as_str() {
            match journal.iter().find(|x| x["id"].as_str() == Some(sw)) {
                Some(rec) if eligible(rec, filter, studies) => return Some((i, Target::Record(sw.to_string()))),
                Some(_) => continue,
                // A running sweep's study is known only when it ends: with a filter it waits.
                None if filter.is_none() => return Some((i, Target::LiveSweep(sw.to_string()))),
                None => continue,
            }
        }
        if eligible(r, filter, studies) {
            return Some((i, Target::Record(r["id"].as_str()?.to_string())));
        }
    }
    None
}

/// The follow state: on or off, the study filter, the pause a person's click or key starts.
#[derive(Clone, Debug)]
pub struct Follower {
    pub on: bool,
    pub study: Option<String>,
    /// Seconds a click or key pauses following.
    pub pause_s: f64,
    pub paused_until: f64,
    /// The first journal index not yet followed. Records before it are never shown by
    /// following again; with a study filter, records after the last one shown stay candidates
    /// (the AI adds a run to its study after the run lands).
    pub from: usize,
    pub shown: Option<Target>,
}

impl Follower {
    pub fn new(on: bool, study: Option<String>) -> Follower {
        Follower { on, study, pause_s: 6.0, paused_until: f64::NEG_INFINITY, from: 0, shown: None }
    }

    /// A person clicked or typed: hold still for `pause_s`. What following showed is forgotten
    /// (the person may have opened something else), so on resume the newest record is shown
    /// again even when it is the same target (a sweep still running).
    pub fn touch(&mut self, now: f64) {
        if self.on {
            self.paused_until = now + self.pause_s;
            self.shown = None;
        }
    }

    pub fn paused(&self, now: f64) -> bool {
        self.on && now < self.paused_until
    }

    /// Seconds until following resumes (0 when it is not paused).
    pub fn remaining(&self, now: f64) -> f64 {
        if self.paused(now) { self.paused_until - now } else { 0.0 }
    }

    /// Called on every poll (not only when the journal grew: `studies.json` changes on its own).
    /// Returns what to show when it changed. While paused nothing is consumed, so on resume the
    /// newest record that landed meanwhile is shown.
    pub fn step(&mut self, journal: &[Value], studies: &[Value], now: f64) -> Option<Target> {
        if !self.on || self.paused(now) {
            return None;
        }
        let (i, t) = pick(journal, self.from.min(journal.len()), studies, self.study.as_deref())?;
        self.from = i + 1;
        // A running sweep stays one target while its members land; its record replaces it.
        if self.shown.as_ref() == Some(&t) {
            return None;
        }
        self.shown = Some(t.clone());
        Some(t)
    }

    /// Start following from the end of the journal as it is now, showing its newest record.
    pub fn start(&mut self, journal: &[Value], studies: &[Value]) -> Option<Target> {
        let picked = pick(journal, 0, studies, self.study.as_deref());
        self.from = journal.len();
        let t = picked.map(|(_, t)| t)?;
        self.shown = Some(t.clone());
        Some(t)
    }
}

// ---------------------------------------------------------------------------------------------
// The ticker

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Ok,
    Bad,
    Plain,
    /// Under way (an admission, a running sweep).
    Busy,
}

/// One ticker line. Lines with the same key are one line updated in place (an admission's
/// self-checks, a sweep's members).
#[derive(Clone, Debug, PartialEq)]
pub struct Tick {
    pub key: String,
    pub text: String,
    pub tone: Tone,
    /// No later state will change it (an admission decided, a sweep finished).
    pub settled: bool,
}

/// What the ticker reads besides the journal.
pub struct Ctx<'a> {
    pub manifests: &'a HashMap<String, Value>,
    /// `admissions.json`: instrument name to {hash, time, cases}.
    pub admissions: &'a Value,
    /// Unix seconds now (records carry unix `time`).
    pub now_unix: f64,
}

fn clip(s: &str, n: usize) -> String {
    let s = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if s.chars().count() <= n { s } else { format!("{}…", s.chars().take(n.saturating_sub(1)).collect::<String>().trim_end()) }
}

/// The key figure a run is known by: its instrument's first `present` key figure that the run
/// has ("Short-circuit frequency 44.84 Hz"), else the window's general headline.
pub fn run_headline(r: &Value, manifest: Option<&Value>) -> String {
    let values = &r["values"];
    if let Some(keys) = manifest.and_then(|m| m["present"]["key"].as_array()) {
        for spec in keys {
            let Some(k) = spec["key"].as_str() else { continue };
            let Some(x) = present::at(values, k).filter(|x| x.is_number() || x.is_string()) else { continue };
            let unit = spec["unit"].as_str().map(|u| format!(" {u}")).unwrap_or_default();
            let label = spec["label"].as_str().unwrap_or(k);
            return format!("{label} {}{unit}", present::show(x, spec));
        }
    }
    crate::app::headline(values)
}

/// A refused, invalid or failed run in words: what happened, the kernel's own message, and the
/// fix the kernel spelled out (a unit mismatch says exactly what to write).
#[derive(Clone, Debug, PartialEq)]
pub struct Refusal {
    /// "Refused before it ran", "Failed while running".
    pub head: String,
    /// One sentence: "parts.strip.size_mm.0 is in mm, length_m wants m".
    pub what: String,
    pub fix: Option<String>,
    /// The kernel's message as it is.
    pub message: String,
    pub hint: Option<String>,
}

pub fn refusal(r: &Value) -> Refusal {
    let message = r["error"].as_str().unwrap_or("no reason recorded").to_string();
    let hint = r["hint"].as_str().map(String::from);
    let head = match r["status"].as_str() {
        Some("failed") => "Failed while running",
        Some("refused") => "Refused at the gate: nothing ran",
        _ => "Refused before it ran",
    }
    .to_string();
    // A unit mismatch: the first refused reference, in a sentence and with the kernel's fix.
    if let Some(u) = r["units"].as_array().into_iter().flatten().find(|u| u["status"] == "refused") {
        let rf = u["ref"].as_str().unwrap_or("");
        let key = rf.split_once(':').map(|(_, k)| k).unwrap_or(rf);
        let (from, to) = (u["from"]["unit"].as_str().unwrap_or("?"), u["to"]["unit"].as_str().unwrap_or("?"));
        let why = u["why"].as_str().unwrap_or("");
        let fix = why.split_once("Write \"").and_then(|(_, rest)| rest.split_once('"')).map(|(f, _)| f.to_string());
        let what = if from == "?" || to == "?" { clip(why, 160) } else { format!("{key} is in {from}, {} wants {to}", u["input"].as_str().unwrap_or("the input")) };
        return Refusal { head: "Refused before it ran: units".into(), what, fix, message, hint };
    }
    Refusal { head, what: clip(&message, 200), fix: None, message, hint }
}

/// A claim in words.
#[derive(Clone, Debug, PartialEq)]
pub struct ClaimView {
    pub text: String,
    /// Holds (true), fails (false), or not evaluated (the claim was refused).
    pub holds: Option<bool>,
    pub run: String,
    pub reading: String,
    pub value: Option<f64>,
    pub unit: String,
    /// "at least 0.9", "between 42.6 and 47.1", in the reading's unit.
    pub bound: String,
    /// The unit check: "checked", "converted", "none", "unchecked"...
    pub unit_check: String,
    pub error: Option<String>,
}

/// A number in a plain SI unit with the prefix a person would use, chosen from a typical size
/// (3e-5 W is "30 µW"); other units are left as they are.
pub fn si(x: f64, unit: &str, typical: f64, digits: usize) -> String {
    const PLAIN: [&str; 12] = ["W", "V", "A", "F", "J", "N", "Hz", "Pa", "m", "s", "C", "Ohm"];
    let shown = invntr_registry_core::typeset::unit(unit);
    let plain = |s: String| if unit.is_empty() || unit == "1" { s } else { format!("{s} {shown}") };
    let t = typical.abs();
    if !PLAIN.contains(&unit) || !(t > 0.0) || !t.is_finite() {
        return plain(present::fmt_num(x, digits));
    }
    let e = ((t.log10() / 3.0).floor() as i32).clamp(-4, 3);
    let prefix = ["p", "n", "µ", "m", "", "k", "M", "G"][(e + 4) as usize];
    format!("{} {prefix}{unit}", present::fmt_num(x / 10f64.powi(3 * e), digits))
}

pub fn claim(r: &Value) -> ClaimView {
    let v = &r["values"];
    let unit = v["unit"].as_str().filter(|u| *u != "1").unwrap_or("").to_string();
    let typical = v["value"].as_f64().unwrap_or(0.0);
    let n = |x: f64| si(x, &unit, typical, 4);
    let (lo, hi) = (v["bound"]["min"].as_f64(), v["bound"]["max"].as_f64());
    let bound = match (lo, hi) {
        (Some(a), Some(b)) => format!("between {} and {}", n(a), n(b)),
        (Some(a), None) => format!("at least {}", n(a)),
        (None, Some(b)) => format!("at most {}", n(b)),
        _ => {
            let i = &r["inputs"];
            match (i["at_least"].as_f64(), i["at_most"].as_f64()) {
                (Some(a), _) => format!("at least {a}"),
                (_, Some(b)) => format!("at most {b}"),
                _ => String::new(),
            }
        }
    };
    ClaimView {
        text: r["inputs"]["text"].as_str().unwrap_or("").to_string(),
        holds: if r["status"] == "ok" { v["holds"].as_bool() } else { None },
        run: r["inputs"]["run"].as_str().unwrap_or("").to_string(),
        reading: r["inputs"]["reading"].as_str().unwrap_or("").to_string(),
        value: v["value"].as_f64(),
        unit,
        bound,
        unit_check: v["unit_check"]["status"].as_str().unwrap_or("").to_string(),
        error: r["error"].as_str().map(String::from),
    }
}

/// A review's verdict counts in the order a person reads them, only those above zero.
pub fn review_counts(r: &Value) -> Vec<(&'static str, u64)> {
    let c = &r["values"]["counts"];
    [("survived", "survived"), ("weakened", "weakened"), ("collapsed", "collapsed"), ("not_tested", "not tested"), ("unsupported", "unsupported")]
        .into_iter()
        .filter_map(|(k, word)| c[k].as_u64().filter(|n| *n > 0).map(|n| (word, n)))
        .collect()
}

/// One claim's verdict in a review: (claim id, its text, verdict, the reviewer's summary, runs
/// the reviewer cites, whether the lab found the attack supported).
pub fn review_claims(r: &Value) -> Vec<(String, String, String, String, Vec<String>, String)> {
    r["values"]["checked"]["claims"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|c| {
            let mut runs: Vec<String> = vec![];
            for a in c["attacks"].as_array().into_iter().flatten() {
                for x in a["runs"].as_array().into_iter().flatten().filter_map(Value::as_str) {
                    if !runs.iter().any(|y| y == x) {
                        runs.push(x.to_string());
                    }
                }
            }
            (
                c["claim"].as_str().unwrap_or("").to_string(),
                c["text"].as_str().unwrap_or("").to_string(),
                c["verdict"].as_str().unwrap_or("").replace('_', " "),
                c["summary"].as_str().unwrap_or("").to_string(),
                runs,
                c["checked"].as_str().unwrap_or("").to_string(),
            )
        })
        .collect()
}

/// The kernel's selftest grading, as `run::admit` does it, for the ticker's running count only
/// (the final word is `admissions.json`'s). A reading is walked into by its dotted key.
pub fn grade(values: &Value, expect: &Value) -> bool {
    let Some(exp) = expect.as_object() else { return false };
    exp.iter().all(|(key, e)| {
        let got = key
            .split('.')
            .try_fold(values, |v, part| match part.parse::<usize>() {
                Ok(i) if v.is_array() => v.get(i),
                _ => v.get(part),
            })
            .cloned()
            .unwrap_or(Value::Null);
        if let Some(want) = e.get("equals") {
            return &got == want;
        }
        let Some(x) = got.as_f64() else { return false };
        if let Some(v) = e["value"].as_f64() {
            let tol = e["abs_tol"].as_f64().unwrap_or(0.0).max(e["rel_tol"].as_f64().unwrap_or(0.0) * v.abs());
            return (x - v).abs() <= tol;
        }
        e["min"].as_f64().is_none_or(|m| x >= m) && e["max"].as_f64().is_none_or(|m| x <= m)
    })
}

/// Whether every input a case gives is in the record's inputs (which carry defaults too).
fn case_matches(case: &Value, rec: &Value) -> bool {
    case["inputs"].as_object().is_some_and(|m| m.iter().all(|(k, v)| &rec["inputs"][k.as_str()] == v))
}

/// The admission a self-check at index `i` belongs to: the indices of its records so far
/// (consecutive self-checks of one instrument; a second admission straight after starts again).
fn admission_burst(journal: &[Value], i: usize, n_cases: usize) -> std::ops::Range<usize> {
    let inst = &journal[i]["instrument"];
    let mut s = i;
    while s > 0 && journal[s - 1]["kind"] == "selftest" && &journal[s - 1]["instrument"] == inst {
        s -= 1;
    }
    let len = i + 1 - s;
    let cur = if n_cases == 0 { len } else { (len - 1) % n_cases + 1 };
    (i + 1 - cur)..(i + 1)
}

/// `admissions.json` as the kernel last wrote it (Null when there is none). The kernel replaces
/// it whole (a temp file renamed over it), so a read never meets half a file.
pub fn read_admissions(lab_root: &std::path::Path) -> Value {
    std::fs::read_to_string(lab_root.join("admissions.json")).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok()).unwrap_or(Value::Null)
}

/// An admission the register holds, as the window reads it.
pub struct Admitted {
    /// How many known answers it passed, when the register says.
    pub cases: Option<u64>,
}

/// Whether the register holds an admission of `inst` made at or after `t0` (a second's slack:
/// the selftests' first record is written before the kernel's admission time). The window's only
/// reading of an entry. It does not compare fingerprints (it never hashes an instrument): the
/// kernel decided, and an entry is there only for files that passed. The entry's shape is the
/// kernel's (`lab::admission_entry`); `tests/fixtures/admissions.json` holds it, and a test on
/// each side reads that file, so a change on one side fails the other's test.
pub fn admitted_since(admissions: &Value, inst: &str, t0: f64) -> Option<Admitted> {
    let adm = &admissions[inst];
    adm["time"].as_f64().filter(|t| t + 1.0 >= t0).map(|_| Admitted { cases: adm["cases"].as_u64() })
}

/// "admitting transducer: 4 of 9 known answers passed", then the kernel's verdict from
/// `admissions.json` once the last case is in.
pub fn admission_tick(journal: &[Value], i: usize, ctx: &Ctx) -> Tick {
    let r = &journal[i];
    let inst = r["instrument"].as_str().unwrap_or("?");
    let cases: Vec<Value> = ctx.manifests.get(inst).and_then(|m| m["selftest"].as_array().cloned()).unwrap_or_default();
    let n = cases.len();
    let burst = admission_burst(journal, i, n);
    let first = &journal[burst.start];
    let key = format!("admit:{inst}:{}", first["id"].as_str().unwrap_or(""));
    let mut passed = 0;
    for (k, j) in burst.clone().enumerate() {
        let rec = &journal[j];
        let case = cases.get(k).filter(|c| case_matches(c, rec)).or_else(|| cases.iter().find(|c| case_matches(c, rec)));
        if rec["status"] == "ok" && case.is_some_and(|c| grade(&rec["values"], &c["expect"])) {
            passed += 1;
        }
    }
    let done = burst.len();
    let t0 = first["time"].as_f64().unwrap_or(0.0);
    if let Some(adm) = admitted_since(ctx.admissions, inst, t0).filter(|_| n > 0 && done >= n) {
        let cases_n = adm.cases.unwrap_or(n as u64);
        return Tick { key, text: format!("{inst} admitted: {cases_n} of {cases_n} known answers passed"), tone: Tone::Ok, settled: true };
    }
    let last_t = r["time"].as_f64().unwrap_or(0.0);
    if n > 0 && done >= n && ctx.now_unix - last_t > 4.0 {
        return Tick { key, text: format!("{inst} NOT admitted: {passed} of {n} known answers passed"), tone: Tone::Bad, settled: true };
    }
    let of = if n > 0 { format!(" of {n}") } else { String::new() };
    Tick { key, text: format!("admitting {inst}: {passed}{of} known answers passed"), tone: Tone::Busy, settled: false }
}

/// The ticker line for the record at index `i`.
pub fn tick(journal: &[Value], i: usize, ctx: &Ctx) -> Option<Tick> {
    let r = journal.get(i)?;
    let id = r["id"].as_str().unwrap_or("?");
    let kind = r["kind"].as_str().unwrap_or("run");
    let status = r["status"].as_str().unwrap_or("");
    let line = |key: String, text: String, tone: Tone| Some(Tick { key, text, tone, settled: true });
    match kind {
        "selftest" => return Some(admission_tick(journal, i, ctx)),
        "claim" => {
            let c = claim(r);
            return match c.holds {
                Some(true) => line(id.into(), format!("claim {id} holds: {}", clip(&c.text, 110)), Tone::Ok),
                Some(false) => line(id.into(), format!("claim {id} FAILS: {}", clip(&c.text, 110)), Tone::Bad),
                None => line(id.into(), format!("REFUSED claim {id}: {}", clip(c.error.as_deref().unwrap_or(""), 120)), Tone::Bad),
            };
        }
        "review" => {
            if status != "ok" {
                return line(id.into(), format!("review {id} failed: {}", clip(r["error"].as_str().unwrap_or(""), 120)), Tone::Bad);
            }
            let words: Vec<String> = review_counts(r).iter().map(|(w, n)| format!("{n} {w}")).collect();
            return line(id.into(), format!("review {id}: {}", if words.is_empty() { "no verdicts".into() } else { words.join(", ") }), Tone::Plain);
        }
        "sweep" => {
            let key = format!("sweep:{id}");
            let of = r["of"].as_str().unwrap_or("?");
            if status != "ok" && r["values"]["members"].is_null() {
                return line(key, format!("REFUSED sweep {id} of {of}: {}", clip(r["error"].as_str().unwrap_or(""), 120)), Tone::Bad);
            }
            let v = &r["values"];
            let mut text = format!("sweep {id} of {of}: {} of {} finished", v["completed"], v["members"]);
            if let Some(f) = v["criterion"]["fraction"].as_f64() {
                text += &format!(", {} meet the criterion", crate::sweep::pct(f));
            }
            return line(key, text, if status == "ok" { Tone::Ok } else { Tone::Bad });
        }
        "import" => return line(id.into(), format!("{id} import: {} files", r["files"].as_object().map_or(0, Map::len)), Tone::Plain),
        _ => {}
    }
    let inst = r["instrument"].as_str().unwrap_or("?");
    // A sweep member: its sweep's one line, counting.
    if let Some(sw) = r["sweep"].as_str() {
        if journal.iter().any(|x| x["id"].as_str() == Some(sw)) {
            return None;
        }
        let landed = journal[..=i].iter().filter(|x| x["sweep"].as_str() == Some(sw)).count();
        let of = r["sweep_plan"]["members"].as_u64().map(|n| format!(" of {n}")).unwrap_or_default();
        return Some(Tick { key: format!("sweep:{sw}"), text: format!("sweep {sw} of {inst}: {landed}{of} runs landed"), tone: Tone::Busy, settled: false });
    }
    if status != "ok" {
        let f = refusal(r);
        let word = if status == "failed" { "FAILED" } else { "REFUSED" };
        let fix = f.fix.map(|x| format!(". Fix: {x}")).unwrap_or_default();
        return line(id.into(), format!("{word} {id} {inst}: {}{fix}", f.what), Tone::Bad);
    }
    let m = ctx.manifests.get(inst);
    let head = run_headline(r, m);
    let verdict = m.and_then(|m| present::verdict(&m["present"], &r["values"]));
    let (tone, tail) = match verdict {
        Some((false, h, _)) => (Tone::Bad, format!(" · {}", clip(&h, 60))),
        Some((true, _, _)) => (Tone::Ok, String::new()),
        None => (Tone::Plain, String::new()),
    };
    let what = if kind == "replay" { format!("{id} replay of {}", r["parent"].as_str().unwrap_or("?")) } else { format!("{id} {inst}") };
    line(id.into(), format!("{what}: {head}{tail}"), tone)
}

/// How bright a ticker line is at `age` seconds: whole for a while, then fading to a floor.
pub fn fade(age: f64) -> f32 {
    const HOLD: f64 = 8.0;
    const GONE: f64 = 40.0;
    const FLOOR: f32 = 0.38;
    if age <= HOLD {
        1.0
    } else if age >= GONE {
        FLOOR
    } else {
        1.0 - (1.0 - FLOOR) * ((age - HOLD) / (GONE - HOLD)) as f32
    }
}

/// The ticker: newest first, a line per key.
#[derive(Clone, Debug, Default)]
pub struct Ticker {
    /// (line, unix seconds it last changed, journal index it was made from).
    pub lines: Vec<(Tick, f64, usize)>,
    pub max: usize,
}

impl Ticker {
    pub fn new(max: usize) -> Ticker {
        Ticker { lines: vec![], max }
    }

    /// Puts a line on top, or updates the line with its key in place. A line that only
    /// counts on (a sweep's members, an admission's cases) keeps its place and age when its
    /// text has not changed.
    pub fn put(&mut self, t: Tick, now: f64, index: usize) {
        if let Some(pos) = self.lines.iter().position(|(l, _, _)| l.key == t.key) {
            let (old, born, _) = self.lines.remove(pos);
            if old.text == t.text && old.tone == t.tone {
                self.lines.insert(pos, (t, born, index));
                return;
            }
            self.lines.insert(0, (t, now, index));
        } else {
            self.lines.insert(0, (t, now, index));
        }
        self.lines.truncate(self.max.max(1));
    }

    /// Lines still waiting on a verdict (an admission that is not decided yet).
    pub fn unsettled(&self) -> Vec<usize> {
        self.lines.iter().filter(|(l, _, _)| !l.settled && l.key.starts_with("admit:")).map(|(_, _, i)| *i).collect()
    }
}

// ---------------------------------------------------------------------------------------------
// A sweep still running

/// The reading a running sweep is drawn by. The kernel journals what the sweep collects only in
/// the sweep's own record, at the end; a member may one day carry the plan
/// (`"sweep_plan": {"members", "collect", "varied", "within"}`, asked of the kernel in the
/// notes). Until then: the swept instrument's first key figure that the members have, else
/// their first numeric reading.
pub fn live_reading(members: &[&Value], manifest: Option<&Value>) -> Option<String> {
    if let Some(c) = members.iter().rev().find_map(|m| m["sweep_plan"]["collect"].as_array().and_then(|a| a.first()).and_then(Value::as_str)) {
        return Some(c.to_string());
    }
    let ok: Vec<&&Value> = members.iter().filter(|m| m["status"] == "ok").collect();
    for spec in manifest.and_then(|m| m["present"]["key"].as_array()).into_iter().flatten() {
        if let Some(k) = spec["key"].as_str() {
            if ok.iter().any(|m| present::at(&m["values"], k).is_some_and(Value::is_number)) {
                return Some(k.to_string());
            }
        }
    }
    ok.first().and_then(|m| m["values"].as_object()).and_then(|o| o.iter().find(|(_, v)| v.is_number()).map(|(k, _)| k.clone()))
}

/// A running sweep as a provisional sweep record made from its members in the journal: the
/// varied inputs are the numeric inputs that differ between members. Marked `"live": true` and
/// `"status": "running"`; `values.members` is the planned count only when a member says it.
pub fn live_sweep(journal: &[Value], id: &str, manifest: Option<&Value>) -> Option<Value> {
    let members: Vec<&Value> = journal.iter().filter(|r| r["sweep"].as_str() == Some(id)).collect();
    let first = members.first()?;
    let plan = &members.last()?["sweep_plan"];
    let reading = live_reading(&members, manifest);
    let mut varied: Vec<String> = plan["varied"].as_array().into_iter().flatten().filter_map(|x| x.as_str().map(String::from)).collect();
    if varied.is_empty() {
        if let Some(inputs) = first["inputs"].as_object() {
            for (k, v) in inputs {
                if v.is_number() && members.iter().any(|m| m["inputs"][k.as_str()] != *v) && varied.len() < 4 {
                    varied.push(k.clone());
                }
            }
        }
    }
    let mut table = Map::new();
    for (n, m) in members.iter().enumerate() {
        let mut row = json!({"n": n + 1, "status": m["status"], "run": m["id"]});
        if let Some(p) = &reading {
            row[p.as_str()] = present::at(&m["values"], p).cloned().unwrap_or(Value::Null);
        }
        for v in &varied {
            row[v.as_str()] = present::at(&m["inputs"], v).cloned().unwrap_or(Value::Null);
        }
        if let Some(e) = m["error"].as_str() {
            row["error"] = json!(e);
        }
        table.insert(m["id"].as_str().unwrap_or("").to_string(), row);
    }
    let completed = members.iter().filter(|m| m["status"] == "ok").count();
    Some(json!({
        "id": id, "kind": "sweep", "live": true, "status": "running", "of": first["instrument"],
        "inputs": {"within": plan["within"]},
        "values": {"members": plan["members"], "landed": members.len(), "completed": completed, "failed": members.len() - completed,
                   "collected": reading.map(|r| vec![r]).unwrap_or_default(), "varied": varied, "table": table}
    }))
}

// ---------------------------------------------------------------------------------------------
// The camera's move onto a new scene

/// Smooth start and stop, 0 to 1.
pub fn ease(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    if t < 0.5 { 4.0 * t * t * t } else { 1.0 - (-2.0 * t + 2.0).powi(3) / 2.0 }
}

/// The camera between `a` (t = 0) and `b` (t = 1), eased; distance moves in proportion.
pub fn tween(a: &Camera, b: &Camera, t: f32) -> Camera {
    let k = ease(t);
    let lerp = |x: f32, y: f32| x + (y - x) * k;
    Camera {
        azimuth: lerp(a.azimuth, b.azimuth),
        elevation: lerp(a.elevation, b.elevation),
        distance: a.distance.max(1e-3) * (b.distance.max(1e-3) / a.distance.max(1e-3)).powf(k),
        pan: [lerp(a.pan[0], b.pan[0]), lerp(a.pan[1], b.pan[1])],
        fov_deg: lerp(a.fov_deg, b.fov_deg),
    }
}

/// Where a fly-in starts for a camera that ends at `to`: further out, turned and higher.
pub fn fly_from(to: &Camera) -> Camera {
    Camera { azimuth: to.azimuth - 45.0, elevation: (to.elevation + 14.0).min(80.0), distance: to.distance * 2.0, ..*to }
}

/// A camera fitted to the box `lo`..`hi` in a view `w` × `h` whose bottom `below` is covered
/// (the ticker): the box fills the room above and is centred there.
pub fn fit_above(cam: &Camera, lo: [f32; 3], hi: [f32; 3], w: f32, h: f32, below: f32) -> Camera {
    let h = h.max(1.0);
    let room = (h - below).clamp(h * 0.4, h);
    let half = (cam.fov_deg.to_radians() / 2.0).tan();
    // Fit with the field of view the room alone would have, then put the full one back.
    let mut c = Camera { fov_deg: 2.0 * (half * room / h).atan().to_degrees(), ..*cam };
    c.fit(lo, hi, w / room);
    c.fov_deg = cam.fov_deg;
    // Lower the target by half the covered strip: the box rises into the room's middle. Pan is
    // in scene radii; the view is 2 distance tan(fov/2) radii high at the target.
    c.pan[1] = -((h - room) / 2.0 / h) * 2.0 * c.distance * half;
    c
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(id: &str, inst: &str) -> Value {
        json!({"id": id, "kind": "run", "instrument": inst, "status": "ok", "values": {}})
    }

    #[test]
    fn newest_record_by_append_order_and_selftests_never_take_the_screen() {
        // Ids out of order on purpose: append order decides, not the id.
        let j = vec![run("r0010", "beam"), run("r0002", "beam"), json!({"id": "r0011", "kind": "selftest", "instrument": "beam", "status": "ok"})];
        assert_eq!(pick(&j, 0, &[], None), Some((1, Target::Record("r0002".into()))));
        assert_eq!(pick(&j, 2, &[], None), None);
    }

    #[test]
    fn a_refused_run_is_shown_not_skipped() {
        let j = vec![run("r0001", "solid"), json!({"id": "r0002", "kind": "run", "instrument": "transducer", "status": "invalid", "error": "units"})];
        assert_eq!(pick(&j, 0, &[], None), Some((1, Target::Record("r0002".into()))));
    }

    #[test]
    fn sweep_members_stand_for_their_sweep_running_then_finished() {
        let mut j = vec![run("r0001", "transducer")];
        for k in 3..6 {
            let mut m = run(&format!("r000{k}"), "transducer");
            m["sweep"] = json!("r0002");
            // Members write scenes of their own: they must not take the 3D view.
            m["files"] = json!({"scene.glb": "h"});
            j.push(m);
        }
        assert_eq!(pick(&j, 1, &[], None), Some((3, Target::LiveSweep("r0002".into()))));
        j.push(json!({"id": "r0002", "kind": "sweep", "of": "transducer", "status": "ok", "values": {"members": 3}}));
        assert_eq!(pick(&j, 1, &[], None), Some((4, Target::Record("r0002".into()))));
    }

    #[test]
    fn following_pauses_on_a_click_and_resumes_on_the_newest() {
        let mut f = Follower::new(true, None);
        let mut j = vec![run("r0001", "beam")];
        assert_eq!(f.start(&j, &[]), Some(Target::Record("r0001".into())));
        j.push(run("r0002", "beam"));
        assert_eq!(f.step(&j, &[], 10.0), Some(Target::Record("r0002".into())));
        f.touch(11.0);
        assert!(f.paused(12.0) && (f.remaining(12.0) - 5.0).abs() < 1e-9);
        j.push(run("r0003", "beam"));
        j.push(run("r0004", "beam"));
        assert_eq!(f.step(&j, &[], 12.0), None, "paused: the selection stays");
        // On resume, the newest of what landed meanwhile.
        assert_eq!(f.step(&j, &[], 17.5), Some(Target::Record("r0004".into())));
        assert_eq!(f.step(&j, &[], 18.0), None, "nothing new");
        // Off: nothing is followed and clicks do not pause.
        let mut off = Follower::new(false, None);
        off.touch(1.0);
        assert!(!off.paused(1.5));
        assert_eq!(off.step(&j, &[], 2.0), None);
    }

    #[test]
    fn a_running_sweep_is_one_target_while_members_land() {
        let mut f = Follower::new(true, None);
        let mut j = vec![run("r0001", "beam")];
        f.start(&j, &[]);
        let member = |id: &str| {
            let mut m = run(id, "beam");
            m["sweep"] = json!("r0002");
            m
        };
        j.push(member("r0003"));
        assert_eq!(f.step(&j, &[], 1.0), Some(Target::LiveSweep("r0002".into())));
        j.push(member("r0004"));
        assert_eq!(f.step(&j, &[], 2.0), None);
        // A click mid-sweep (on a dot: a member opens); on resume the running sweep comes back.
        f.touch(2.5);
        j.push(member("r0005"));
        assert_eq!(f.step(&j, &[], 3.0), None, "paused");
        assert_eq!(f.step(&j, &[], 9.0), Some(Target::LiveSweep("r0002".into())));
        assert_eq!(f.step(&j, &[], 9.5), None);
        j.push(json!({"id": "r0002", "kind": "sweep", "of": "beam", "status": "ok"}));
        assert_eq!(f.step(&j, &[], 10.0), Some(Target::Record("r0002".into())));
    }

    #[test]
    fn the_study_filter_waits_for_the_run_to_join_its_study() {
        let mut f = Follower::new(true, Some("Spring".into()));
        let mut j = vec![run("r0001", "beam"), run("r0002", "beam")];
        assert_eq!(f.start(&j, &[]), None);
        j.push(run("r0003", "beam"));
        assert_eq!(f.step(&j, &[], 1.0), None, "not in the study yet");
        // The AI adds it to the study a moment later: studies.json changes, the journal does not.
        let studies = vec![json!({"name": "Spring", "runs": ["r0003"]})];
        assert_eq!(f.step(&j, &studies, 2.0), Some(Target::Record("r0003".into())));
        // Claims name their study; another study's claim is not followed.
        j.push(json!({"id": "r0004", "kind": "claim", "study": "Other", "status": "ok"}));
        j.push(json!({"id": "r0005", "kind": "claim", "study": "Spring", "status": "ok"}));
        assert_eq!(f.step(&j, &studies, 3.0), Some(Target::Record("r0005".into())));
        // A running sweep's study is not known until it ends: with a filter it is not followed.
        let mut m = run("r0007", "beam");
        m["sweep"] = json!("r0006");
        j.push(m);
        assert_eq!(f.step(&j, &studies, 4.0), None);
        assert!(in_study(&json!({"id": "r0006", "kind": "sweep", "inputs": {"study": "Spring"}}), "Spring", &[]));
        let member = json!({"id": "r0007", "sweep": "r0006"});
        assert!(in_study(&member, "Spring", &[json!({"name": "Spring", "runs": ["r0006"]})]));
    }

    #[test]
    fn the_units_refusal_reads_as_a_sentence_with_the_kernels_fix() {
        // The record r0020 of the demo lab, as the kernel journalled it (status invalid).
        let r = json!({"id": "r0020", "kind": "run", "instrument": "transducer", "status": "invalid",
            "error": "input 'length_m' expects m (declared in transducer's manifest (inputs.length_m.unit)), but @r0019:parts.strip.size_mm.0 is in mm (from its name 'size_mm'). Write \"@r0019:parts.strip.size_mm.0 as m\" to pass it converted (x 0.001: 60 mm is 0.06 m)",
            "units": [{"from": {"source": "from its name 'size_mm'", "unit": "mm"}, "input": "length_m", "ref": "@r0019:parts.strip.size_mm.0", "run": "r0019", "status": "refused",
                "to": {"source": "declared", "unit": "m"},
                "why": "input 'length_m' expects m (declared in transducer's manifest (inputs.length_m.unit)), but @r0019:parts.strip.size_mm.0 is in mm (from its name 'size_mm'). Write \"@r0019:parts.strip.size_mm.0 as m\" to pass it converted (x 0.001: 60 mm is 0.06 m)"},
                {"input": "tip_mass_kg", "status": "checked"}]});
        let f = refusal(&r);
        assert_eq!(f.what, "parts.strip.size_mm.0 is in mm, length_m wants m");
        assert_eq!(f.fix.as_deref(), Some("@r0019:parts.strip.size_mm.0 as m"));
        let m = HashMap::new();
        let ctx = Ctx { manifests: &m, admissions: &Value::Null, now_unix: 0.0 };
        let t = tick(&[r], 0, &ctx).unwrap();
        assert_eq!(t.text, "REFUSED r0020 transducer: parts.strip.size_mm.0 is in mm, length_m wants m. Fix: @r0019:parts.strip.size_mm.0 as m");
        assert_eq!(t.tone, Tone::Bad);
        // A gate refusal says nothing ran.
        assert!(refusal(&json!({"status": "refused", "error": "beam has not passed its selftest"})).head.contains("nothing ran"));
    }

    #[test]
    fn selftests_collapse_to_one_line_and_end_on_the_kernels_word() {
        let manifest = json!({"selftest": [
            {"inputs": {"a": 1}, "expect": {"x": {"value": 2.0, "rel_tol": 0.01}}},
            {"inputs": {"a": 2}, "expect": {"cases.0.ok": {"equals": true}}},
            {"inputs": {"a": 3}, "expect": {"y": {"min": 0.0, "max": 1.0}}}]});
        let mut manifests = HashMap::new();
        manifests.insert("beam".to_string(), manifest);
        let st = |id: &str, a: i64, values: Value, t: f64| json!({"id": id, "kind": "selftest", "instrument": "beam", "status": "ok", "time": t, "inputs": {"a": a, "default": 5}, "values": values});
        let j = vec![
            run("r0001", "solid"),
            st("r0002", 1, json!({"x": 2.01}), 100.0),
            st("r0003", 2, json!({"cases": [{"ok": true}]}), 101.0),
            st("r0004", 3, json!({"y": 1.5}), 102.0),
        ];
        let none = Value::Null;
        let ctx = Ctx { manifests: &manifests, admissions: &none, now_unix: 103.0 };
        let t = tick(&j, 2, &ctx).unwrap();
        assert_eq!((t.key.as_str(), t.text.as_str(), t.settled), ("admit:beam:r0002", "admitting beam: 2 of 3 known answers passed", false));
        // All three in, no admission yet, just landed: still under way.
        assert_eq!(tick(&j, 3, &ctx).unwrap().text, "admitting beam: 2 of 3 known answers passed");
        // The kernel did not admit it: said once the record is a few seconds old.
        let later = Ctx { now_unix: 110.0, ..ctx };
        assert_eq!(tick(&j, 3, &later).unwrap().text, "beam NOT admitted: 2 of 3 known answers passed");
        // The kernel admitted it (admissions.json after the burst): its word is final.
        let adm = json!({"beam": {"time": 102.5, "cases": 3}});
        let ok = Ctx { manifests: &manifests, admissions: &adm, now_unix: 103.0 };
        let t = tick(&j, 3, &ok).unwrap();
        assert_eq!((t.text.as_str(), t.tone, t.settled), ("beam admitted: 3 of 3 known answers passed", Tone::Ok, true));
        // An older admission does not count for a new burst.
        let old = json!({"beam": {"time": 50.0, "cases": 3}});
        assert!(!tick(&j, 3, &Ctx { admissions: &old, ..ok }).unwrap().settled);
    }

    /// The register's shape, as the kernel writes it: the kernel's test
    /// (`lab::tests::the_windows_fixture_has_the_shape_the_kernel_writes`) checks this fixture
    /// against its writer, this one reads it the way the window does. A change on either side
    /// fails one of them.
    #[test]
    fn the_window_reads_the_register_the_kernel_writes() {
        let reg: Value = serde_json::from_str(include_str!("../tests/fixtures/admissions.json")).unwrap();
        let t = reg["beam"]["time"].as_f64().unwrap();
        let a = admitted_since(&reg, "beam", t).expect("an admission at the burst's start counts");
        assert_eq!(a.cases, Some(3));
        assert!(admitted_since(&reg, "beam", t + 0.5).is_some(), "a second's slack");
        assert!(admitted_since(&reg, "beam", t + 2.0).is_none(), "an older admission does not count for a newer burst");
        assert!(admitted_since(&reg, "other", 0.0).is_none());
        assert!(admitted_since(&Value::Null, "beam", 0.0).is_none(), "no register: nothing admitted");
        // The file as the window loads it.
        let dir = std::env::temp_dir().join(format!("bench-view-register-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(read_admissions(&dir), Value::Null);
        std::fs::write(dir.join("admissions.json"), include_str!("../tests/fixtures/admissions.json")).unwrap();
        assert_eq!(read_admissions(&dir), reg);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn grading_agrees_with_the_kernel_on_the_real_selftests() {
        // fixtures/selftests.jsonl: the 18 self-checks of solid and transducer from the demo lab
        // (all admitted by the kernel), with their manifests' cases.
        let text = include_str!("../tests/fixtures/selftests.jsonl");
        let mut lines = text.lines();
        let manifests: HashMap<String, Value> = serde_json::from_str(lines.next().unwrap()).unwrap();
        let j: Vec<Value> = lines.map(|l| serde_json::from_str(l).unwrap()).collect();
        assert_eq!(j.len(), 18);
        let adm = json!({});
        let ctx = Ctx { manifests: &manifests, admissions: &adm, now_unix: 0.0 };
        assert_eq!(tick(&j, 8, &ctx).unwrap().text, "admitting solid: 9 of 9 known answers passed");
        assert_eq!(tick(&j, 17, &ctx).unwrap().text, "admitting transducer: 9 of 9 known answers passed");
        // The fourth transducer case (index 12): four in, four passed.
        assert_eq!(tick(&j, 12, &ctx).unwrap().text, "admitting transducer: 4 of 9 known answers passed");
    }

    #[test]
    fn sweep_members_count_on_one_line_until_the_sweep_lands() {
        let m = HashMap::new();
        let ctx = Ctx { manifests: &m, admissions: &Value::Null, now_unix: 0.0 };
        let mut j = vec![];
        for k in 0..3 {
            let mut x = run(&format!("r001{k}"), "transducer");
            x["sweep"] = json!("r0009");
            j.push(x);
        }
        let t = tick(&j, 2, &ctx).unwrap();
        assert_eq!((t.key.as_str(), t.text.as_str()), ("sweep:r0009", "sweep r0009 of transducer: 3 runs landed"));
        // With the plan on the member (asked of the kernel), n of N.
        j[2]["sweep_plan"] = json!({"members": 120});
        assert_eq!(tick(&j, 2, &ctx).unwrap().text, "sweep r0009 of transducer: 3 of 120 runs landed");
        j.push(json!({"id": "r0009", "kind": "sweep", "of": "transducer", "status": "ok", "values": {"members": 3, "completed": 3, "criterion": {"fraction": 0.9667}}}));
        assert_eq!(tick(&j, 3, &ctx).unwrap().text, "sweep r0009 of transducer: 3 of 3 finished, 97 % meet the criterion");
        assert_eq!(tick(&j, 3, &ctx).unwrap().key, "sweep:r0009");
        // Members after their sweep's record (never, but) make no line.
        assert!(tick(&j, 0, &ctx).is_none());
    }

    #[test]
    fn claims_and_reviews_in_words() {
        // From the review agent's lab (r1770, r1777): HV-2's power claim and its scripted review.
        let c = json!({"id": "r1770", "kind": "claim", "status": "ok", "study": "HV-2",
            "inputs": {"at_least": 3e-05, "reading": "measures.p_store", "run": "r1688", "text": "Power reaching the store is at least 30 microwatts.", "unit": "W"},
            "values": {"bound": {"max": null, "min": 3e-05}, "holds": true, "unit": "W", "unit_check": {"status": "checked"}, "value": 0.000138}});
        let v = claim(&c);
        assert_eq!((v.holds, v.run.as_str(), v.reading.as_str(), v.bound.as_str(), v.unit_check.as_str()), (Some(true), "r1688", "measures.p_store", "at least 30 µW", "checked"));
        assert_eq!(si(0.000138, "W", 0.000138, 3), "138 µW");
        assert_eq!(si(0.9, "", 0.97, 3), "0.9");
        assert_eq!(si(44.84, "Hz", 44.84, 4), "44.84 Hz");
        let m = HashMap::new();
        let ctx = Ctx { manifests: &m, admissions: &Value::Null, now_unix: 0.0 };
        assert_eq!(tick(&[c.clone()], 0, &ctx).unwrap().text, "claim r1770 holds: Power reaching the store is at least 30 microwatts.");
        let mut bad = c.clone();
        bad["status"] = json!("invalid");
        bad["error"] = json!("r1688 has no reading 'x'");
        assert_eq!(claim(&bad).holds, None);
        assert_eq!(tick(&[bad], 0, &ctx).unwrap().text, "REFUSED claim r1770: r1688 has no reading 'x'");
        let r = json!({"id": "r1777", "kind": "review", "status": "ok", "study": "HV-2",
            "values": {"counts": {"collapsed": 2, "not_tested": 0, "survived": 3, "unsupported": 0, "weakened": 1},
                "checked": {"claims": [{"claim": "r1770", "text": "Power...", "verdict": "survived", "checked": "supported", "summary": "worst 8.0e-5",
                    "attacks": [{"runs": ["r1778"]}, {"runs": ["r1778", "r1779"]}]}]}}});
        assert_eq!(review_counts(&r), vec![("survived", 3), ("weakened", 1), ("collapsed", 2)]);
        assert_eq!(tick(&[r.clone()], 0, &ctx).unwrap().text, "review r1777: 3 survived, 1 weakened, 2 collapsed");
        let rc = review_claims(&r);
        assert_eq!((rc[0].0.as_str(), rc[0].2.as_str(), rc[0].4.clone()), ("r1770", "survived", vec!["r1778".to_string(), "r1779".to_string()]));
    }

    #[test]
    fn a_running_sweep_is_drawn_from_its_members() {
        let manifest = json!({"present": {"key": [{"key": "missing_Hz"}, {"key": "sc_frequency_Hz", "label": "Short-circuit frequency", "unit": "Hz"}]}});
        let mut j = vec![run("r0001", "transducer")];
        for (k, (t, f)) in [(0.00050, 44.8), (0.00051, 45.9), (0.00049, 43.7)].iter().enumerate() {
            let mut m = json!({"id": format!("r00{}", 10 + k), "kind": "run", "instrument": "transducer", "status": "ok", "sweep": "r0002",
                "inputs": {"beam_thickness_m": t, "beam_width_m": 0.01, "length_m": "@r0001:x as m"}, "values": {"sc_frequency_Hz": f}});
            if k == 2 {
                m["status"] = json!("failed");
                m["values"] = json!({});
                m["error"] = json!("diverged");
            }
            j.push(m);
        }
        let s = live_sweep(&j, "r0002", Some(&manifest)).unwrap();
        assert_eq!(s["live"], true);
        assert_eq!(s["values"]["collected"], json!(["sc_frequency_Hz"]));
        assert_eq!(s["values"]["varied"], json!(["beam_thickness_m"]), "only numeric inputs that differ");
        assert_eq!((s["values"]["landed"].as_u64(), s["values"]["completed"].as_u64(), s["values"]["members"].is_null()), (Some(3), Some(2), true));
        let ms = crate::sweep::members(&s);
        assert_eq!(ms.len(), 3);
        assert_eq!((ms[0].n, ms[0].readings[0].clone(), ms[0].inputs[0]), (1, vec![44.8], Some(0.0005)));
        assert!(!ms[2].ok && ms[2].error.as_deref() == Some("diverged"));
        assert!(live_sweep(&j, "r0099", None).is_none());
    }

    #[test]
    fn the_camera_flies_in_smoothly_and_lines_fade() {
        let to = Camera { azimuth: -35.0, elevation: 28.0, distance: 2.0, pan: [0.0, 0.0], fov_deg: 35.0 };
        let from = fly_from(&to);
        assert_eq!(tween(&from, &to, 0.0), from);
        assert_eq!(tween(&from, &to, 1.0), to);
        let mid = tween(&from, &to, 0.5);
        assert!(mid.distance < from.distance && mid.distance > to.distance);
        assert!((ease(0.5) - 0.5).abs() < 1e-6 && ease(0.1) < 0.1 && ease(0.9) > 0.9);
        assert_eq!(fade(1.0), 1.0);
        assert!(fade(20.0) < 1.0 && fade(20.0) > fade(30.0));
        assert_eq!(fade(100.0), 0.38);
    }

    #[test]
    fn a_part_fits_above_the_ticker() {
        let cam = Camera::default();
        let (lo, hi) = ([-1.0, -1.0, -1.0], [1.0, 1.0, 1.0]);
        let mut full = cam;
        full.fit(lo, hi, 16.0 / 9.0);
        let none = fit_above(&cam, lo, hi, 1600.0, 900.0, 0.0);
        assert!((none.distance - full.distance).abs() < 1e-4 && none.pan[1].abs() < 1e-6);
        // A third of the height covered: further away, and lifted (target lowered).
        let up = fit_above(&cam, lo, hi, 1600.0, 900.0, 300.0);
        assert!(up.distance > full.distance && up.pan[1] < 0.0 && up.fov_deg == cam.fov_deg);
    }

    #[test]
    fn the_ticker_keeps_one_line_per_key_newest_on_top() {
        let mut t = Ticker::new(3);
        let tk = |k: &str, s: &str| Tick { key: k.into(), text: s.into(), tone: Tone::Plain, settled: true };
        t.put(tk("a", "one"), 1.0, 0);
        t.put(tk("sweep:x", "1 landed"), 2.0, 1);
        t.put(tk("b", "two"), 3.0, 2);
        t.put(tk("sweep:x", "2 landed"), 4.0, 3);
        assert_eq!(t.lines.iter().map(|(l, _, _)| l.text.as_str()).collect::<Vec<_>>(), vec!["2 landed", "two", "one"]);
        t.put(tk("c", "three"), 5.0, 4);
        assert_eq!(t.lines.len(), 3);
        assert_eq!(t.lines[0].0.text, "three");
    }
}
