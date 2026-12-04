//! Stale runs in the window. The verdicts are the kernel's: the window runs `bench stale` (JSON:
//! `stale` and `unknown`, each a list of `{run, instrument, kind, reasons}`; see the kernel's
//! `src/stale.rs`) off the UI thread and again when the journal grows. A run in neither list is
//! not marked at all: the kernel cannot trace every older run's inputs, so "not flagged" is not
//! shown as "current".

use serde_json::Value;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mark {
    /// Made by an instrument that changed since, or fed by such a run.
    Stale,
    /// The kernel could not check it.
    Unknown,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Verdict {
    pub mark: Mark,
    pub reasons: Vec<String>,
}

/// The verdicts in `bench stale`'s output, by run id.
pub fn parse(v: &Value) -> Result<HashMap<String, Verdict>, String> {
    if v["stale"].is_null() && v["unknown"].is_null() {
        return Err(v["error"].as_str().map(String::from).unwrap_or_else(|| "bench stale gave no verdicts".into()));
    }
    let mut out = HashMap::new();
    for (key, mark) in [("unknown", Mark::Unknown), ("stale", Mark::Stale)] {
        for item in v[key].as_array().into_iter().flatten() {
            let Some(id) = item["run"].as_str() else { continue };
            let reasons = item["reasons"].as_array().into_iter().flatten().filter_map(|x| x.as_str().map(String::from)).collect();
            out.insert(id.to_string(), Verdict { mark, reasons });
        }
    }
    Ok(out)
}

/// A reason without the instrument hashes (those are for the AI: they stay under Details).
pub fn plain(reason: &str) -> String {
    match reason.find(" (made with ") {
        Some(i) if reason.ends_with(')') => reason[..i].to_string(),
        _ => reason.to_string(),
    }
}

/// What a person reads about a stale or unchecked run: a headline, then one line per reason.
/// `now`: the instrument's version today, if known ("strip is now 0.3.0").
pub fn explain(r: &Value, v: &Verdict, now: Option<&str>) -> (String, Vec<String>) {
    let name = if r["kind"] == "sweep" { r["of"].as_str() } else { r["instrument"].as_str() }.unwrap_or("its instrument");
    let version = if r["kind"] == "sweep" { r["swept_version"].as_str() } else { r["version"].as_str() };
    let made = match version {
        Some(ver) => format!("{name} {ver}"),
        None => name.to_string(),
    };
    let mut lines = vec![];
    for reason in &v.reasons {
        let p = plain(reason);
        if p == format!("{name} has changed since this run") {
            let now = now.filter(|n| Some(*n) != version).map(|n| format!(" (it is {n} now)")).unwrap_or_default();
            lines.push(format!("Made by {made}; {name} has changed since{now}."));
        } else {
            let mut c = p.chars();
            lines.push(c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default() + ".");
        }
    }
    let head = match v.mark {
        Mark::Stale => "Stale: replay it before relying on these numbers".to_string(),
        Mark::Unknown => "Not checked: whether this run is still current cannot be told".to_string(),
    };
    (head, lines)
}

/// The `bench` program the window calls: `--bench`, `$BENCH_BIN`, else beside the window.
pub fn bench_program(flag: Option<&str>) -> PathBuf {
    if let Some(f) = flag {
        return PathBuf::from(f);
    }
    if let Some(b) = std::env::var_os("INVNTR_BIN").or_else(|| std::env::var_os("BENCH_BIN")) {
        return PathBuf::from(b);
    }
    std::env::current_exe().ok().and_then(|p| p.parent().map(|d| d.join("bench"))).unwrap_or_else(|| PathBuf::from("bench"))
}

/// One `bench stale` call at a time, in the background.
#[derive(Default)]
pub struct Checker {
    pub verdicts: HashMap<String, Verdict>,
    /// Why the last check failed, if it did.
    pub error: Option<String>,
    /// A check has come back at least once.
    pub ready: bool,
    running: bool,
    /// The journal grew while a check ran: check again when it returns.
    again: bool,
    slot: Arc<Mutex<Option<Result<HashMap<String, Verdict>, String>>>>,
}

impl Checker {
    /// Starts a check (or queues one if a check is running).
    pub fn request(&mut self, bench: &PathBuf, lab: &PathBuf, instruments: &PathBuf) {
        if self.running {
            self.again = true;
            return;
        }
        self.running = true;
        self.again = false;
        let (bench, lab, inst, slot) = (bench.clone(), lab.clone(), instruments.clone(), self.slot.clone());
        std::thread::spawn(move || {
            let out = std::process::Command::new(&bench).arg("stale").env("BENCH_LAB", &lab).env("BENCH_INSTRUMENTS", &inst).output();
            let res = match out {
                Ok(o) if o.status.success() => serde_json::from_slice::<Value>(&o.stdout).map_err(|e| format!("bench stale: {e}")).and_then(|v| parse(&v)),
                Ok(o) => Err(format!("bench stale failed: {}", String::from_utf8_lossy(&o.stderr).lines().last().unwrap_or(""))),
                Err(e) => Err(format!("could not start {}: {e}", bench.display())),
            };
            if let Ok(mut g) = slot.lock() {
                *g = Some(res);
            }
        });
    }

    /// Takes a finished check's verdicts. True when it asks for another check.
    pub fn poll(&mut self) -> bool {
        let got = self.slot.lock().ok().and_then(|mut g| g.take());
        if let Some(res) = got {
            self.running = false;
            self.ready = true;
            match res {
                Ok(v) => {
                    self.verdicts = v;
                    self.error = None;
                }
                Err(e) => {
                    // A failed check shows nothing rather than old marks that may be wrong.
                    self.verdicts.clear();
                    self.error = Some(e);
                }
            }
            return self.again;
        }
        false
    }

    pub fn running(&self) -> bool {
        self.running
    }

    pub fn get(&self, id: &str) -> Option<&Verdict> {
        self.verdicts.get(id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn verdicts_come_from_the_kernels_lists_and_nothing_is_called_current() {
        let out = json!({"checked": 3, "current": 1,
            "stale": [{"run": "r0538", "instrument": "strip", "kind": "run", "reasons": ["strip has changed since this run (made with 34890aeb12ab, now 58b24e82cdef)"]}],
            "unknown": [{"run": "r0600", "instrument": "fea2d", "kind": "run", "reasons": ["fea2d cannot be checked: no binary"]}]});
        let v = parse(&out).unwrap();
        assert_eq!(v["r0538"].mark, Mark::Stale);
        assert_eq!(v["r0600"].mark, Mark::Unknown);
        assert!(!v.contains_key("r0001"));
        assert!(parse(&json!({"error": "no lab"})).is_err());
    }

    #[test]
    fn a_stale_run_is_explained_in_words_without_hashes() {
        let r = json!({"id": "r0538", "kind": "run", "instrument": "strip", "version": "0.1.0"});
        let v = Verdict { mark: Mark::Stale, reasons: vec!["strip has changed since this run (made with 34890aeb12ab, now 58b24e82cdef)".into(), "fed by r0550, which is stale".into()] };
        let (head, lines) = explain(&r, &v, Some("0.3.0"));
        assert!(head.starts_with("Stale: replay"));
        assert_eq!(lines, vec!["Made by strip 0.1.0; strip has changed since (it is 0.3.0 now).", "Fed by r0550, which is stale."]);
        let sweep = json!({"kind": "sweep", "instrument": "sweep", "of": "strip", "swept_version": "0.1.0"});
        let (_, l) = explain(&sweep, &Verdict { mark: Mark::Stale, reasons: vec!["200 of its 200 members are stale".into()] }, None);
        assert_eq!(l, vec!["200 of its 200 members are stale."]);
    }
}
