//! Replay a run log (`lifecraft-cli run --log <file>`): each line's `command` and `params` run again
//! on a fresh [`Headless`], in the file's order (one process's lines are in `seq` order there; a
//! log several processes appended to replays as one session, in the order the lines were written).
//!
//! Honest, not clever: the replayed `ok` is compared with the logged one for every line. The
//! result summaries are compared only where they are deterministic: not for file commands (their
//! results name paths) and not when either summary holds a key about time, dates or paths.

use serde_json::{Value, json};

use crate::Headless;
use crate::run_log::summary;

/// Commands whose results depend on where and when they ran
const PATH_COMMANDS: &[&str] = &["file.open", "file.open_bytes", "file.save", "file.save_as", "sanger.read", "sanger.read_bytes", "sanger.export"];
/// Key words that mark a result as not deterministic (a key's `_`-separated words are matched)
const VOLATILE_KEYS: &[&str] = &["time", "timestamp", "date", "path", "paths", "elapsed", "ms", "dir", "tmp", "temp", "t"];

/// What a replay found
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Tally {
    /// Lines run again
    pub replayed: usize,
    /// Of those, how many gave the logged `ok`
    pub ok_matches: usize,
    /// Results compared (deterministic ones)
    pub results_compared: usize,
    /// Of those, how many gave the logged summary
    pub result_matches: usize,
    /// Lines that are not v1 LifeCraft log lines
    pub unreadable: usize,
}

impl Tally {
    /// Every line replayed, every `ok` and every compared result the same
    pub fn all_match(&self) -> bool {
        self.unreadable == 0 && self.ok_matches == self.replayed && self.result_matches == self.results_compared
    }

    pub fn to_json(&self) -> Value {
        json!({
            "replayed": self.replayed,
            "ok_matches": self.ok_matches,
            "ok_mismatches": self.replayed.saturating_sub(self.ok_matches),
            "results_compared": self.results_compared,
            "result_matches": self.result_matches,
            "unreadable": self.unreadable,
        })
    }
}

/// Replay every line of `text` on `h`; `out` gets one JSON object per line
pub fn replay(text: &str, h: &mut Headless, mut out: impl FnMut(Value)) -> Tally {
    let mut t = Tally::default();
    for (i, raw) in text.lines().enumerate() {
        let line_no = i.saturating_add(1);
        if raw.trim().is_empty() {
            continue;
        }
        let entry = match parse(raw) {
            Ok(e) => e,
            Err(why) => {
                t.unreadable = t.unreadable.saturating_add(1);
                out(json!({"line": line_no, "error": why}));
                continue;
            }
        };
        t.replayed = t.replayed.saturating_add(1);
        let r = h.command_run(&entry.command, entry.params.clone());
        let ok = r.is_ok();
        let ok_match = ok == entry.ok;
        if ok_match {
            t.ok_matches = t.ok_matches.saturating_add(1);
        }
        let mut o = json!({"line": line_no, "seq": entry.seq, "command": entry.command, "ok": ok, "logged_ok": entry.ok, "ok_match": ok_match});
        let mut result_match = Value::Null;
        match &r {
            Ok(v) => {
                // through text, as the logged summary came, so a float compares digit for digit
                let now = summary(v);
                let now = serde_json::from_str(&now.to_string()).unwrap_or(now);
                if let Some(logged) = entry.result.as_ref().filter(|l| deterministic(&entry.command, l) && deterministic(&entry.command, &now)) {
                    t.results_compared = t.results_compared.saturating_add(1);
                    let same = *logged == now;
                    if same {
                        t.result_matches = t.result_matches.saturating_add(1);
                    }
                    result_match = json!(same);
                }
                o["result"] = now;
            }
            Err(e) => o["error"] = json!(e.to_string()),
        }
        o["result_match"] = result_match;
        out(o);
    }
    t
}

struct Entry {
    seq: Value,
    command: String,
    params: Value,
    ok: bool,
    result: Option<Value>,
}

fn parse(raw: &str) -> Result<Entry, String> {
    let v: Value = serde_json::from_str(raw).map_err(|e| format!("not JSON: {e}"))?;
    if v.get("v").and_then(Value::as_u64) != Some(1) {
        return Err("not a v1 run-log line (`v` must be 1)".into());
    }
    match v.get("app").and_then(Value::as_str) {
        Some("lifecraft") => {}
        other => return Err(format!("a line of app {}, not lifecraft", other.map_or_else(|| "?".to_string(), |a| format!("`{a}`")))),
    }
    let command = v.get("command").and_then(Value::as_str).filter(|c| !c.is_empty()).ok_or("`command` is missing")?.to_string();
    let ok = v.get("ok").and_then(Value::as_bool).ok_or("`ok` is missing")?;
    Ok(Entry {
        seq: v.get("seq").cloned().unwrap_or(Value::Null),
        command,
        params: v.get("params").cloned().unwrap_or(Value::Null),
        ok,
        result: v.get("result").cloned(),
    })
}

/// Whether a result summary can be compared between two runs
fn deterministic(command: &str, v: &Value) -> bool {
    !PATH_COMMANDS.contains(&command) && !has_volatile_key(v, 0)
}

fn has_volatile_key(v: &Value, depth: usize) -> bool {
    if depth > 64 {
        return true;
    }
    match v {
        Value::Object(o) => o.iter().any(|(k, x)| {
            let k = k.to_ascii_lowercase();
            k.split(|c: char| !c.is_ascii_alphanumeric()).any(|w| VOLATILE_KEYS.contains(&w)) || has_volatile_key(x, depth.saturating_add(1))
        }),
        Value::Array(a) => a.iter().any(|x| has_volatile_key(x, depth.saturating_add(1))),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::run_log::{RunLog, Via};
    use crate::{Filesystem, Headless};

    #[test]
    fn a_logged_session_replays_with_the_same_ok_flags_and_results() {
        let dir = std::env::temp_dir().join(format!("lc-replay-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut h = Headless::new(Headless::default_session(), Filesystem::Denied).with_run_log(Some(RunLog::new(&dir, Via::Mcp, "v")));
        h.command_run("file.new", json!({"name": "x", "seq": "GAATTCAAAGGATCC"})).unwrap();
        h.command_run("enzyme.sites", json!({})).unwrap();
        h.command_run("seq.info", json!({"doc": 7})).unwrap_err();
        let text = std::fs::read_to_string(dir.join("run.jsonl")).unwrap();
        let mut lines = Vec::new();
        let t = replay(&text, &mut Headless::new(Headless::default_session(), Filesystem::Denied), |v| lines.push(v));
        assert_eq!((t.replayed, t.ok_matches, t.unreadable), (3, 3, 0), "{lines:?}");
        assert!(t.results_compared >= 1 && t.all_match(), "{t:?} {lines:?}");
        assert_eq!(lines[2]["ok"], false);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A custom enzyme lives for the session, and the run log is what carries it: the
    /// `enzyme.define` call is logged like any other, so a replay defines the enzyme again before
    /// the commands that use it (`docs/control-protocol.md`, "Enzymes a session defines").
    #[test]
    fn a_run_log_replays_the_enzymes_a_session_defined() {
        let dir = std::env::temp_dir().join(format!("lc-replay-custom-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut h = Headless::new(Headless::default_session(), Filesystem::Denied).with_run_log(Some(RunLog::new(&dir, Via::Mcp, "v")));
        h.command_run("file.new", json!({"name": "cassette", "seq": "CCCCTAGGGATAACAGGGTAATGGGGGGGGGGTAGGGATAACAGGGTAATAAAA"})).unwrap();
        h.command_run("enzyme.define", json!({"name": "I-SceI", "site": "TAGGG_ATAA^CAGGGTAAT"})).unwrap();
        h.command_run("enzyme.choose", json!({"filter": "names", "names": ["I-SceI"]})).unwrap();
        let sites = h.command_run("enzyme.sites", json!({})).unwrap();
        assert_eq!(sites.as_array().map(Vec::len), Some(2), "{sites}");
        let text = std::fs::read_to_string(dir.join("run.jsonl")).unwrap();
        let mut lines = Vec::new();
        let t = replay(&text, &mut Headless::new(Headless::default_session(), Filesystem::Denied), |v| lines.push(v));
        assert_eq!((t.replayed, t.ok_matches, t.unreadable), (4, 4, 0), "{lines:?}");
        assert!(t.results_compared >= 2 && t.all_match(), "the sites are found again: {t:?} {lines:?}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn bad_lines_and_changed_outcomes_are_reported() {
        let text = concat!(
            "not json\n",
            r#"{"v":1,"app":"potioncraft","command":"reaction.table","ok":true}"#,
            "\n\n",
            r#"{"v":1,"app":"lifecraft","seq":1,"command":"seq.info","params":{},"ok":true,"result":{}}"#,
            "\n",
            r#"{"v":1,"app":"lifecraft","seq":2,"command":"app.about","params":{},"ok":true,"result":{"name":"Other"}}"#,
            "\n",
        );
        let mut lines = Vec::new();
        let t = replay(text, &mut Headless::new(Headless::default_session(), Filesystem::Denied), |v| lines.push(v));
        assert_eq!(t, Tally { replayed: 2, ok_matches: 1, results_compared: 1, result_matches: 0, unreadable: 2 });
        assert!(!t.all_match());
        assert_eq!(lines[2]["ok_match"], false, "no document is open on replay: {}", lines[2]);
        assert_eq!(lines[3]["result_match"], false);
    }

    #[test]
    fn results_naming_paths_or_times_are_not_compared() {
        assert!(!deterministic("file.save_as", &json!({})));
        assert!(!deterministic("x", &json!({"a": [{"elapsed_ms": 3}]})));
        assert!(!deterministic("x", &json!({"save_path": "/tmp/a"})));
        assert!(deterministic("enzyme.sites", &json!({"sites": [{"name": "EcoRI", "cut": 1}], "items": 2, "params": {}})));
    }
}
