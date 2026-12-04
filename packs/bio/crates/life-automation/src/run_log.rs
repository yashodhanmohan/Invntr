//! The run log, format v1: when `INVNTR_RUN_DIR`
//! is set, every command run through the CLI, MCP, the control channel or the app's own UI appends
//! one JSON object to `$INVNTR_RUN_DIR/run.jsonl`. Unset (or empty), nothing is written.
//!
//! Each line is built in one buffer and written with one append-mode write, so several processes
//! can share the file. Secrets never reach it: keys that name a token, password, secret or
//! authorization are stripped from `params` and `result`. `result` is a summary: long strings are
//! cut to [`MAX_STR_CHARS`] characters, arrays to their first [`MAX_ITEMS`] items plus a count.
//! Logging never fails a command; a write error is said once on stderr.

use std::ffi::OsString;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, PoisonError};

use serde_json::{Map, Value, json};

/// The environment variable naming the run folder
pub const RUN_DIR_VAR: &str = "INVNTR_RUN_DIR";
/// The log's file name inside the run folder
pub const FILE_NAME: &str = "run.jsonl";
/// A `command.run` request field: `true` when the caller (`lifecraft-cli mcp --bridge`) logs the
/// command itself, so the app's control channel does not log it twice
pub const RUN_LOGGED: &str = "run_logged";
/// Format version
pub const FORMAT_VERSION: u64 = 1;
/// Longest string kept in a result summary, in characters
pub const MAX_STR_CHARS: usize = 200;
/// Most array items kept in a result summary
pub const MAX_ITEMS: usize = 20;
/// Deepest nesting kept in a result summary
pub const MAX_DEPTH: usize = 8;

/// Deepest nesting kept in `params` (serde_json's own parse limit)
const MAX_PARAM_DEPTH: usize = 128;

/// Key fragments that mark a secret (matched case-insensitively)
const SECRET_KEYS: &[&str] = &["token", "password", "secret", "authorization"];

/// The route a command came in by
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Via {
    Cli,
    Mcp,
    Control,
    Ui,
}

impl Via {
    pub fn as_str(self) -> &'static str {
        match self {
            Via::Cli => "cli",
            Via::Mcp => "mcp",
            Via::Control => "control",
            Via::Ui => "ui",
        }
    }
}

/// Whether a command reads or writes the file it names
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Access {
    Read,
    Write,
}

/// One process's writer of the run log
pub struct RunLog {
    path: PathBuf,
    via: Via,
    version: String,
    /// The last `seq` given; held while a line is written so `seq` follows the file order
    seq: Mutex<u64>,
    warned: AtomicBool,
}

impl RunLog {
    /// A log at `<dir>/run.jsonl` (tests give the folder; the binaries use [`RunLog::from_env`])
    pub fn new(dir: &Path, via: Via, version: impl Into<String>) -> RunLog {
        RunLog { path: dir.join(FILE_NAME), via, version: version.into(), seq: Mutex::new(0), warned: AtomicBool::new(false) }
    }

    /// The log `INVNTR_RUN_DIR` asks for, or `None` when it is unset or empty
    pub fn from_env(via: Via, version: impl Into<String>) -> Option<RunLog> {
        RunLog::from_dir_var(std::env::var_os(RUN_DIR_VAR), via, version)
    }

    /// [`RunLog::from_env`] for a given value of the variable
    pub fn from_dir_var(dir: Option<OsString>, via: Via, version: impl Into<String>) -> Option<RunLog> {
        let dir = dir.filter(|d| !d.is_empty())?;
        Some(RunLog::new(Path::new(&dir), via, version))
    }

    /// The file lines go to
    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn via(&self) -> Via {
        self.via
    }

    /// Log one command by this log's route
    pub fn record(&self, command: &str, params: &Value, outcome: Result<&Value, &str>, files: Vec<String>) {
        self.record_as(self.via, command, params, outcome, files);
    }

    /// Log one command by `via` (the app logs its UI and its control channel to one log)
    pub fn record_as(&self, via: Via, command: &str, params: &Value, outcome: Result<&Value, &str>, files: Vec<String>) {
        let mut seq = self.seq.lock().unwrap_or_else(PoisonError::into_inner);
        let next = seq.saturating_add(1);
        let line = entry(&self.version, via, next, &now_rfc3339(), command, params, outcome, files);
        match append(&self.path, &line) {
            Ok(()) => *seq = next,
            Err(e) => {
                if !self.warned.swap(true, Ordering::Relaxed) {
                    eprintln!("lifecraft: cannot write the run log {}: {e}", self.path.display());
                }
            }
        }
    }
}

/// One log line as JSON
#[allow(clippy::too_many_arguments)]
pub fn entry(version: &str, via: Via, seq: u64, t: &str, command: &str, params: &Value, outcome: Result<&Value, &str>, files: Vec<String>) -> Value {
    let params = match strip_secrets(params) {
        Value::Null => json!({}),
        p => p,
    };
    let mut o = Map::new();
    o.insert("v".into(), json!(FORMAT_VERSION));
    o.insert("t".into(), json!(t));
    o.insert("app".into(), json!("lifecraft"));
    o.insert("version".into(), json!(version));
    o.insert("via".into(), json!(via.as_str()));
    o.insert("seq".into(), json!(seq));
    o.insert("command".into(), json!(command));
    o.insert("params".into(), params);
    match outcome {
        Ok(result) => {
            o.insert("ok".into(), json!(true));
            o.insert("result".into(), summary(result));
            o.insert("warnings".into(), json!(warnings_of(result)));
        }
        Err(error) => {
            o.insert("ok".into(), json!(false));
            o.insert("error".into(), json!(error));
            o.insert("warnings".into(), json!([]));
        }
    }
    o.insert("files".into(), json!(files));
    Value::Object(o)
}

/// Append `line` and a newline to `path` in one write (the folder is made if missing)
fn append(path: &Path, line: &Value) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut buf = serde_json::to_vec(line).map_err(std::io::Error::other)?;
    buf.push(b'\n');
    let mut f = std::fs::OpenOptions::new().create(true).append(true).open(path)?;
    f.write_all(&buf)
}

/// `<version>+<short sha>`, or `<version>+nogit` when the build knew no commit
pub fn version_string(version: &str, sha: &str) -> String {
    let short = sha.get(..7).unwrap_or(sha);
    if short.is_empty() { format!("{version}+nogit") } else { format!("{version}+{short}") }
}

/// `v` without any key naming a secret, at any depth. Nesting deeper than JSON parsing allows
/// (128 levels) is cut to `null`, so the recursion is bounded
pub fn strip_secrets(v: &Value) -> Value {
    strip_at(v, 0)
}

fn strip_at(v: &Value, depth: usize) -> Value {
    match v {
        Value::Array(_) | Value::Object(_) if depth >= MAX_PARAM_DEPTH => Value::Null,
        Value::Object(o) => Value::Object(o.iter().filter(|(k, _)| !is_secret(k)).map(|(k, v)| (k.clone(), strip_at(v, depth.saturating_add(1)))).collect()),
        Value::Array(a) => Value::Array(a.iter().map(|x| strip_at(x, depth.saturating_add(1))).collect()),
        other => other.clone(),
    }
}

fn is_secret(key: &str) -> bool {
    let k = key.to_ascii_lowercase();
    SECRET_KEYS.iter().any(|s| k.contains(s))
}

/// A result as a small object: numbers, counts, ids and short strings (see the module doc). A
/// result that is not an object is `{"value": ...}`
pub fn summary(result: &Value) -> Value {
    match summarize(&strip_secrets(result), 0) {
        o @ Value::Object(_) => o,
        other => json!({ "value": other }),
    }
}

fn summarize(v: &Value, depth: usize) -> Value {
    match v {
        Value::String(s) => json!(short(s)),
        Value::Array(_) | Value::Object(_) if depth >= MAX_DEPTH => json!("..."),
        Value::Array(a) => {
            let items: Vec<Value> = a.iter().take(MAX_ITEMS).map(|x| summarize(x, depth.saturating_add(1))).collect();
            if a.len() > MAX_ITEMS { json!({"first": items, "count": a.len()}) } else { Value::Array(items) }
        }
        Value::Object(o) => Value::Object(o.iter().map(|(k, x)| (k.clone(), summarize(x, depth.saturating_add(1)))).collect()),
        other => other.clone(),
    }
}

/// `s` cut to [`MAX_STR_CHARS`] characters (never inside a character), with its length said
fn short(s: &str) -> String {
    let n = s.chars().count();
    if n <= MAX_STR_CHARS {
        return s.to_string();
    }
    let head: String = s.chars().take(MAX_STR_CHARS).collect();
    format!("{head}... ({n} chars)")
}

/// The messages of a result's `warnings`
pub fn warnings_of(result: &Value) -> Vec<String> {
    let Some(list) = result.get("warnings").and_then(Value::as_array) else { return Vec::new() };
    list.iter()
        .map(|w| match w {
            Value::String(s) => short(s),
            w => short(w.get("message").and_then(Value::as_str).map_or_else(|| w.to_string(), str::to_string).as_str()),
        })
        .collect()
}

/// The files a command read or wrote, as given (relative or absolute), with how it used them:
/// `path` of `file.open`, `sanger.read` and `sanger.verify` (read), of `file.save_as` and
/// `sanger.export` (written), and the `path` a `file.save` result names
pub fn named_files(command: &str, params: &Value, result: Option<&Value>) -> Vec<(Access, String)> {
    let param = || params.get("path").and_then(Value::as_str).filter(|p| !p.is_empty()).map(str::to_string);
    let named = match command {
        "file.open" | "sanger.read" | "sanger.verify" => param().map(|p| (Access::Read, p)),
        "file.save_as" | "sanger.export" => param().map(|p| (Access::Write, p)),
        "file.save" => result.and_then(|r| r.get("path")).and_then(Value::as_str).map(|p| (Access::Write, p.to_string())),
        _ => None,
    };
    named.into_iter().collect()
}

/// [`named_files`] for host paths: made absolute against the working folder
pub fn host_files(command: &str, params: &Value, result: Option<&Value>) -> Vec<String> {
    named_files(command, params, result).into_iter().filter_map(|(_, p)| std::path::absolute(&p).ok()).map(|p| p.display().to_string()).collect()
}

/// Now, UTC, RFC 3339 with milliseconds
pub fn now_rfc3339() -> String {
    let ms = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
    rfc3339(u64::try_from(ms).unwrap_or(u64::MAX))
}

/// Milliseconds since 1970 as `YYYY-MM-DDTHH:MM:SS.mmmZ`
pub fn rfc3339(ms: u64) -> String {
    let (secs, milli) = (ms / 1000, ms % 1000);
    let (days, rem) = (secs / 86_400, secs % 86_400);
    let (h, m, s) = (rem / 3600, rem % 3600 / 60, rem % 60);
    // days since 1970-01-01 to a civil date (Howard Hinnant's algorithm)
    let z = i64::try_from(days).unwrap_or(0).saturating_add(719_468);
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe.saturating_add(era.saturating_mul(400)).saturating_add(i64::from(month <= 2));
    format!("{year:04}-{month:02}-{day:02}T{h:02}:{m:02}:{s:02}.{milli:03}Z")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("lc-runlog-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    fn lines(log: &RunLog) -> Vec<Value> {
        std::fs::read_to_string(log.path()).unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect()
    }

    #[test]
    fn unset_or_empty_variable_means_no_log() {
        assert!(RunLog::from_dir_var(None, Via::Cli, "0+x").is_none());
        assert!(RunLog::from_dir_var(Some(OsString::new()), Via::Cli, "0+x").is_none());
        let log = RunLog::from_dir_var(Some("/runs/a".into()), Via::Cli, "0+x").unwrap();
        assert_eq!(log.path(), Path::new("/runs/a/run.jsonl"));
    }

    #[test]
    fn each_command_is_one_line_with_every_field() {
        let d = dir("fields");
        let log = RunLog::new(&d, Via::Mcp, "0.1.0+abcdef1");
        log.record("app.about", &Value::Null, Ok(&json!({"name": "LifeCraft"})), vec![]);
        log.record("seq.info", &json!({"doc": 9}), Err("no document 9"), vec!["/a/b.gb".into()]);
        let l = lines(&log);
        assert_eq!(l.len(), 2);
        for (i, line) in l.iter().enumerate() {
            for k in ["v", "t", "app", "version", "via", "seq", "command", "params", "ok", "files", "warnings"] {
                assert!(line.get(k).is_some(), "{k} missing: {line}");
            }
            assert_eq!(line["seq"], i as u64 + 1);
            assert_eq!((line["v"].as_u64(), line["app"].as_str(), line["via"].as_str()), (Some(1), Some("lifecraft"), Some("mcp")));
            assert_eq!(line["t"].as_str().unwrap().len(), "2026-11-12T10:15:02.113Z".len());
        }
        assert_eq!(l[0]["params"], json!({}));
        assert_eq!(l[0]["result"]["name"], "LifeCraft");
        assert_eq!((l[1]["ok"].as_bool(), l[1]["error"].as_str()), (Some(false), Some("no document 9")));
        assert_eq!(l[1]["files"], json!(["/a/b.gb"]));
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn secrets_are_stripped_at_any_depth() {
        let p = json!({"token": "t", "Password": "p", "api_secret": "s", "Authorization": "a", "keep": 1, "inner": [{"access_token": "x", "id": 2}]});
        assert_eq!(strip_secrets(&p), json!({"keep": 1, "inner": [{"id": 2}]}));
        let e = entry("v", Via::Control, 1, "2026-11-12T10:15:02.113Z", "auth", &p, Ok(&json!({"session_token": "z", "n": 1})), vec![]);
        let text = e.to_string();
        for s in ["\"token\"", "Password", "api_secret", "Authorization", "access_token", "session_token"] {
            assert!(!text.contains(s), "{s} leaked: {text}");
        }
        assert_eq!(e["result"], json!({"n": 1}));
    }

    #[test]
    fn results_are_summaries_not_bulk_data() {
        let long = "é".repeat(5000);
        let big: Vec<u64> = (0..1000).collect();
        let s = summary(&json!({"base64": long, "sites": big, "count": 1000, "id": 3}));
        let text = s["base64"].as_str().unwrap();
        assert!(text.starts_with(&"é".repeat(MAX_STR_CHARS)) && text.ends_with("(5000 chars)"), "{text}");
        assert_eq!(s["sites"]["count"], 1000);
        assert_eq!(s["sites"]["first"].as_array().unwrap().len(), MAX_ITEMS);
        assert_eq!((s["count"].as_u64(), s["id"].as_u64()), (Some(1000), Some(3)));
        assert_eq!(summary(&json!("pong")), json!({"value": "pong"}));
        assert_eq!(summary(&json!([1, 2])), json!({"value": [1, 2]}));
        // deep nesting is cut, not recursed without bound
        let mut deep = json!(1);
        for _ in 0..1000 {
            deep = json!([deep]);
        }
        assert!(summary(&deep).to_string().contains("..."));
        assert!(!strip_secrets(&deep).to_string().contains('1'), "params nesting is bounded too");
    }

    #[test]
    fn warnings_are_messages() {
        let r = json!({"warnings": [{"feature": "lacZ", "kind": "trimmed", "message": "lacZ: trimmed"}, "plain", {"x": 1}]});
        assert_eq!(warnings_of(&r), vec!["lacZ: trimmed".to_string(), "plain".into(), "{\"x\":1}".into()]);
        assert!(warnings_of(&json!({})).is_empty());
    }

    #[test]
    fn file_commands_name_their_files() {
        assert_eq!(named_files("file.open", &json!({"path": "a.gb"}), None), vec![(Access::Read, "a.gb".to_string())]);
        assert_eq!(named_files("sanger.export", &json!({"path": "r.tsv"}), None), vec![(Access::Write, "r.tsv".to_string())]);
        assert_eq!(named_files("file.save", &json!({}), Some(&json!({"path": "/x/b.gb"}))), vec![(Access::Write, "/x/b.gb".to_string())]);
        assert!(named_files("seq.info", &json!({"path": "a"}), None).is_empty());
        let abs = host_files("file.open", &json!({"path": "a.gb"}), None);
        assert!(Path::new(&abs[0]).is_absolute(), "{abs:?}");
    }

    #[test]
    fn versions_and_times_have_the_v1_shape() {
        assert_eq!(version_string("0.2.0", "6f4b2e1aa"), "0.2.0+6f4b2e1");
        assert_eq!(version_string("0.2.0", ""), "0.2.0+nogit");
        assert_eq!(rfc3339(0), "1970-01-01T00:00:00.000Z");
        assert_eq!(rfc3339(1_762_942_502_113), "2025-11-12T10:15:02.113Z");
        assert_eq!(rfc3339(951_782_400_000), "2000-02-29T00:00:00.000Z");
    }

    #[test]
    fn a_log_that_cannot_be_written_does_not_fail_the_caller() {
        let d = dir("blocked");
        std::fs::create_dir_all(d.parent().unwrap()).unwrap();
        std::fs::write(&d, b"a file, not a folder").unwrap();
        let log = RunLog::new(&d, Via::Cli, "v");
        log.record("app.about", &json!({}), Ok(&json!({})), vec![]);
        log.record("app.about", &json!({}), Ok(&json!({})), vec![]);
        std::fs::remove_file(&d).unwrap();
    }
}
