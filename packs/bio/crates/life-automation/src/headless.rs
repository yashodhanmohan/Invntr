//! The headless backend: a [`Session`] plus file access under the caller's rules. Synchronous and UI-free; the MCP server, the RPC server and the CLI all drive it

use std::path::Path;

use base64::Engine as _;
use bench_life_engine::{Session, commands};
use serde_json::{Value, json};

pub use crate::Filesystem;
use crate::run_log::{self, RunLog};
use crate::workspace::{MAX_READ_BYTES, authorize_command};
use crate::{AutomationError, bad};

pub struct Headless {
    pub session: Session,
    fs: Filesystem,
    log: Option<RunLog>,
}

impl Headless {
    pub fn new(session: Session, fs: Filesystem) -> Headless {
        Headless { session, fs, log: None }
    }

    /// Log every command this backend runs (see [`crate::run_log`])
    pub fn with_run_log(mut self, log: Option<RunLog>) -> Headless {
        self.log = log;
        self
    }

    pub fn run_log(&self) -> Option<&RunLog> {
        self.log.as_ref()
    }

    /// The session a fresh server starts with: empty
    pub fn default_session() -> Session {
        Session::new()
    }

    fn trusted(&self) -> bool {
        matches!(self.fs, Filesystem::TrustedLocal)
    }

    /// Read a file under this backend's access rules
    pub fn read(&self, path: &str) -> Result<Vec<u8>, AutomationError> {
        match &self.fs {
            Filesystem::Denied => Err(bad("file access is not granted: start the server with --read-root <dir>")),
            Filesystem::TrustedLocal => {
                let len = std::fs::metadata(path).map_err(|e| AutomationError::Io(format!("cannot read {path}: {e}")))?.len();
                if len > MAX_READ_BYTES {
                    return Err(bad(format!("{path} is {len} bytes (limit {MAX_READ_BYTES})")));
                }
                std::fs::read(path).map_err(|e| AutomationError::Io(format!("cannot read {path}: {e}")))
            }
            Filesystem::Workspace(w) => w.read(path),
        }
    }

    /// Write a file under this backend's access rules (atomically)
    pub fn write(&self, path: &str, bytes: &[u8]) -> Result<(), AutomationError> {
        write_to(&self.fs, path, bytes)
    }

    /// The session as JSON
    pub fn inspect(&self) -> Value {
        bench_life_engine::inspect(&self.session)
    }

    pub fn command_list(&self, filter: Option<&str>) -> Value {
        commands::list(&self.session, filter)
    }

    /// Run an engine command. Untrusted callers reach files only through the roots:
    ///
    /// | command | rule |
    /// |---|---|
    /// | `file.open` | `path` is read below the read root |
    /// | `file.save_as` | `path` is written below the write root |
    /// | `file.save` | the document's own path is written below the write root |
    /// | `file.open_bytes`, `file.close`, `file.new`, `doc.activate` | no path involved: allowed |
    /// | `sanger.read`, `sanger.verify` | `path` is read below the read root (and passed on as bytes) |
    /// | `sanger.export` | `path` is written below the write root |
    /// | anything else | refused when it carries a `path` or `dir` |
    ///
    /// Every call is one line of the run log, when there is one: this is the choke point the CLI,
    /// `serve` and the headless MCP server share.
    pub fn command_run(&mut self, id: &str, params: Value) -> Result<Value, AutomationError> {
        if self.log.is_none() {
            return self.command_run_unlogged(id, params);
        }
        let r = self.command_run_unlogged(id, params.clone());
        if let Some(log) = &self.log {
            match &r {
                Ok(v) => log.record(id, &params, Ok(v), self.files_of(id, &params, v)),
                Err(e) => log.record(id, &params, Err(&e.to_string()), Vec::new()),
            }
        }
        r
    }

    /// The absolute paths of the files a command used, for the run log
    fn files_of(&self, id: &str, params: &Value, result: &Value) -> Vec<String> {
        match &self.fs {
            Filesystem::Denied => Vec::new(),
            Filesystem::TrustedLocal => run_log::host_files(id, params, Some(result)),
            Filesystem::Workspace(w) => run_log::named_files(id, params, Some(result))
                .into_iter()
                .filter_map(|(access, p)| w.host_path(access, &p))
                .map(|p| p.display().to_string())
                .collect(),
        }
    }

    /// [`command_run`](Self::command_run) without the run log (a caller that logs it itself)
    pub(crate) fn command_run_unlogged(&mut self, id: &str, params: Value) -> Result<Value, AutomationError> {
        if !self.trusted() {
            match id {
                "file.open" => return self.open_sandboxed(&params),
                "file.save" | "file.save_as" => return self.save_sandboxed(id, &params),
                "sanger.read" | "sanger.verify" if params.get("path").is_some_and(|v| !v.is_null()) => return self.read_sanger_sandboxed(id, params),
                "sanger.export" => return self.export_sandboxed(&params),
                _ => authorize_command(id, &params)?,
            }
        }
        Ok(commands::execute_request(&mut self.session, id, &params)?)
    }

    /// `sanger.read` / `sanger.verify` with a `path` below the read root: the bytes are read through
    /// the sandbox and passed on as `base64` with the file's `name` (`sanger.read` becomes
    /// `sanger.read_bytes`)
    fn read_sanger_sandboxed(&mut self, id: &str, mut params: Value) -> Result<Value, AutomationError> {
        let path = params.get("path").and_then(Value::as_str).ok_or_else(|| bad(format!("{id}: `path` must be a path below the read root")))?.to_string();
        if params.get("base64").is_some_and(|v| !v.is_null()) {
            return Err(bad(format!("{id}: give `path` or `base64`, not both")));
        }
        let bytes = self.read(&path)?;
        let Some(o) = params.as_object_mut() else { return Err(bad(format!("{id}: params must be an object"))) };
        o.remove("path");
        o.insert("name".into(), json!(path.rsplit('/').next().unwrap_or(&path)));
        o.insert("base64".into(), json!(base64::engine::general_purpose::STANDARD.encode(bytes)));
        let id = if id == "sanger.read" { "sanger.read_bytes" } else { id };
        Ok(commands::execute_request(&mut self.session, id, &params)?)
    }

    /// `sanger.export` below the write root; nothing is written if it is refused
    fn export_sandboxed(&mut self, params: &Value) -> Result<Value, AutomationError> {
        let fs = &self.fs;
        let mut write = |path: &str, bytes: &[u8]| write_to(fs, path, bytes).map_err(|e| bench_life_engine::EngineError::Other(e.to_string()));
        Ok(bench_life_engine::export_via(&mut self.session, params, &mut write)?)
    }

    /// `file.open` below the read root: the bytes are read through the sandbox and opened as `file.open_bytes`. The document has no save path
    fn open_sandboxed(&mut self, params: &Value) -> Result<Value, AutomationError> {
        let path = params.get("path").and_then(Value::as_str).ok_or_else(|| bad("file.open: `path` is required (a path below the read root)"))?;
        let bytes = self.read(path)?;
        let name = path.rsplit('/').next().unwrap_or(path);
        let open = json!({"name": name, "base64": base64::engine::general_purpose::STANDARD.encode(bytes)});
        Ok(commands::execute_request(&mut self.session, "file.open_bytes", &open)?)
    }

    /// `file.save` and `file.save_as` below the write root. The document's path is the one given (relative to the write root); nothing is written if it is refused
    fn save_sandboxed(&mut self, id: &str, params: &Value) -> Result<Value, AutomationError> {
        let fs = &self.fs;
        let mut write = |path: &str, bytes: &[u8]| write_to(fs, path, bytes).map_err(|e| bench_life_engine::EngineError::Other(e.to_string()));
        Ok(bench_life_engine::save_via(&mut self.session, id, params, &mut write)?)
    }

    /// Run `[{id, params?}]` in order, stopping at the first error (reported with its index)
    pub fn batch(&mut self, steps: &[Value]) -> Value {
        let mut results = Vec::new();
        for (i, step) in steps.iter().enumerate() {
            let id = step.get("id").and_then(Value::as_str).unwrap_or_default();
            match self.command_run(id, step.get("params").cloned().unwrap_or(Value::Null)) {
                Ok(v) => results.push(v),
                Err(e) => return batch_reply(results, Some((i, id, e.to_string()))),
            }
        }
        batch_reply(results, None)
    }
}

fn write_to(fs: &Filesystem, path: &str, bytes: &[u8]) -> Result<(), AutomationError> {
    match fs {
        Filesystem::Denied => Err(bad("file access is not granted: start the server with --write-root <dir>")),
        Filesystem::TrustedLocal => bench_life_engine::formats::write_atomic(Path::new(path), bytes).map_err(|e| AutomationError::Io(e.to_string())),
        Filesystem::Workspace(w) => w.write(path, bytes),
    }
}

pub fn batch_reply(results: Vec<Value>, failed: Option<(usize, &str, String)>) -> Value {
    json!({
        "completed": results.len(),
        "results": results,
        "failed": failed.map(|(index, id, error)| json!({ "step": index.saturating_add(1), "id": id, "error": error })),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_access_follows_the_filesystem_rules() {
        let denied = Headless::new(Session::new(), Filesystem::Denied);
        assert!(denied.read("x.gb").unwrap_err().to_string().contains("not granted"));
        assert!(denied.write("x.gb", b"x").unwrap_err().to_string().contains("not granted"));

        let dir = std::env::temp_dir().join(format!("lc-headless-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let ws = crate::AuthorizedWorkspace::new(Some(&dir), Some(&dir)).unwrap();
        let h = Headless::new(Session::new(), Filesystem::Workspace(ws));
        h.write("a.gb", b"LOCUS").unwrap();
        assert_eq!(h.read("a.gb").unwrap(), b"LOCUS");
        assert!(h.read("../a.gb").is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn untrusted_callers_cannot_pass_host_paths() {
        let mut h = Headless::new(Session::new(), Filesystem::Denied);
        assert!(h.command_run("app.about", json!({"path": "/etc/passwd"})).is_err());
        assert_eq!(h.command_run("app.about", json!({})).unwrap()["name"], "LifeCraft");
    }

    /// A temp dir holding a copy of pUC19, as read root, and an empty write root
    fn sandbox(name: &str) -> (std::path::PathBuf, std::path::PathBuf, Headless) {
        let base = std::env::temp_dir().join(format!("lc-auth-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let (r, w) = (base.join("read"), base.join("write"));
        std::fs::create_dir_all(&r).unwrap();
        std::fs::create_dir_all(&w).unwrap();
        let corpus = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/corpus/L09137.gb");
        std::fs::copy(corpus, r.join("puc19.gb")).unwrap();
        let ws = crate::AuthorizedWorkspace::new(Some(&r), Some(&w)).unwrap();
        (r, w, Headless::new(Session::new(), Filesystem::Workspace(ws)))
    }

    #[test]
    fn file_open_reads_only_below_the_read_root() {
        let (r, w, mut h) = sandbox("open");
        let opened = h.command_run("file.open", json!({"path": "puc19.gb"})).unwrap();
        assert_eq!(opened["docs"], json!([1]));
        assert_eq!(h.session.docs.len(), 1);
        assert_eq!(h.session.docs[0].path, None, "a sandboxed document has no host path");
        // the write root is not readable, and nothing escapes
        std::fs::write(w.join("w.gb"), b"x").unwrap();
        let outside = r.parent().unwrap().join("secret.gb");
        std::fs::write(&outside, b"x").unwrap();
        for p in ["w.gb", "../write/w.gb", "../../../../etc/passwd", "/etc/passwd", outside.to_str().unwrap(), "nope.gb"] {
            assert!(h.command_run("file.open", json!({"path": p})).is_err(), "{p}");
        }
        for bad in [json!({}), json!({"path": 3}), json!({"path": null})] {
            assert!(h.command_run("file.open", bad).is_err());
        }
        assert_eq!(h.session.docs.len(), 1);
    }

    #[cfg(unix)]
    #[test]
    fn file_open_refuses_a_symlink_out_of_the_read_root() {
        let (r, _, mut h) = sandbox("link");
        let secret = r.parent().unwrap().join("secret.gb");
        std::fs::copy(r.join("puc19.gb"), &secret).unwrap();
        std::os::unix::fs::symlink(&secret, r.join("leak.gb")).unwrap();
        std::os::unix::fs::symlink(r.parent().unwrap(), r.join("up")).unwrap();
        assert!(h.command_run("file.open", json!({"path": "leak.gb"})).is_err());
        assert!(h.command_run("file.open", json!({"path": "up/secret.gb"})).is_err());
    }

    #[test]
    fn file_save_as_writes_only_below_the_write_root() {
        let (r, w, mut h) = sandbox("saveas");
        h.command_run("file.open", json!({"path": "puc19.gb"})).unwrap();
        let saved = h.command_run("file.save_as", json!({"path": "out.gb"})).unwrap();
        assert_eq!(saved["path"], "out.gb");
        assert!(w.join("out.gb").is_file());
        assert!(!r.join("out.gb").exists(), "the read root is never written");
        let doc = &h.session.docs[0];
        assert_eq!((doc.path.as_deref(), doc.dirty), (Some("out.gb"), false));
        for p in ["../out.gb", "/tmp/lc-escape.gb", "a/../../b.gb", "nodir/x.gb", ""] {
            assert!(h.command_run("file.save_as", json!({"path": p})).is_err(), "{p}");
        }
        assert!(!std::path::Path::new("/tmp/lc-escape.gb").exists());
        assert_eq!(h.session.docs[0].path.as_deref(), Some("out.gb"), "a refused save changes nothing");
        assert!(h.command_run("file.save_as", json!({})).is_err());
        assert!(h.command_run("file.save_as", json!({"path": "x.gb", "format": "snapgene"})).is_err());
    }

    #[test]
    fn file_save_needs_a_path_under_the_write_root() {
        let (_, w, mut h) = sandbox("save");
        h.command_run("file.open", json!({"path": "puc19.gb"})).unwrap();
        let err = h.command_run("file.save", json!({})).unwrap_err().to_string();
        assert!(err.contains("file.save_as"), "{err}");
        // a stray path param does not redirect the write
        assert!(h.command_run("file.save", json!({"path": "elsewhere.gb"})).is_err());
        h.command_run("file.save_as", json!({"path": "one.gb"})).unwrap();
        h.command_run("seq.insert", json!({"at": 1, "bases": "G"})).unwrap();
        let before = std::fs::metadata(w.join("one.gb")).unwrap().len();
        h.command_run("file.save", json!({})).unwrap();
        assert_eq!(std::fs::metadata(w.join("one.gb")).unwrap().len(), before + 1);
        // a document path outside the write root is refused
        for p in ["/tmp/lc-escape.gb", "../up.gb"] {
            h.session.docs[0].path = Some(p.into());
            assert!(h.command_run("file.save", json!({})).is_err(), "{p}");
        }
        assert!(!std::path::Path::new("/tmp/lc-escape.gb").exists());
    }

    #[test]
    fn path_free_file_commands_work_for_sandboxed_callers() {
        use base64::Engine as _;
        let (_, _, mut h) = sandbox("free");
        let b64 = base64::engine::general_purpose::STANDARD.encode(b">x\nACGT\n");
        let opened = h.command_run("file.open_bytes", json!({"name": "x.fa", "base64": b64})).unwrap();
        assert_eq!(opened["docs"], json!([1]));
        let made = h.command_run("file.new", json!({"name": "n", "seq": "AC"})).unwrap();
        assert_eq!(made["doc"], 2);
        assert_eq!(h.command_run("doc.activate", json!({"doc": 1})).unwrap()["active"], 1);
        assert!(h.command_run("doc.activate", json!({"doc": 0})).is_err(), "ids start at 1");
        assert_eq!(h.command_run("file.close", json!({"doc": 1})).unwrap()["closed"], 1);
        assert_eq!(h.session.docs.len(), 1);
        // a path riding along is still refused
        assert!(h.command_run("file.open_bytes", json!({"name": "x", "base64": "", "path": "/etc/passwd"})).is_err());
        assert!(h.command_run("file.close", json!({"path": "/etc/passwd"})).is_err());
    }

    /// A read root holding the 27F read and a reference built around its trimmed bases
    fn sanger_sandbox(name: &str) -> (std::path::PathBuf, Headless) {
        let (r, w, mut h) = sandbox(name);
        let corpus = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/corpus/sanger/Sample_3_27F.ab1");
        std::fs::copy(&corpus, r.join("read.ab1")).unwrap();
        let t = bench_life_engine::formats::read_trace(&std::fs::read(&corpus).unwrap(), "read.ab1").unwrap();
        let seq = format!("{}{}{}", "ACGT".repeat(50), String::from_utf8_lossy(&t.bases[t.trim(0.05)]), "TTGCA".repeat(40));
        h.command_run("file.new", json!({"name": "ref", "seq": seq})).unwrap();
        (w, h)
    }

    #[test]
    fn sanger_paths_stay_below_the_roots() {
        let (w, mut h) = sanger_sandbox("sanger");
        let read = h.command_run("sanger.read", json!({"path": "read.ab1"})).unwrap();
        assert_eq!(read["name"], "read.ab1");
        let v = h.command_run("sanger.verify", json!({"path": "read.ab1"})).unwrap();
        assert_eq!((v["verdict"].as_str(), v["index"].as_u64()), (Some("one"), Some(1)), "{v}");
        // file.open of a read below the root is the verify flow too
        let o = h.command_run("file.open", json!({"path": "read.ab1"})).unwrap();
        assert_eq!(o["index"], 2, "{o}");
        assert_eq!(h.session.docs.len(), 1);
        for p in ["../read.ab1", "/etc/passwd", "../../../../etc/passwd", "nope.ab1"] {
            assert!(h.command_run("sanger.read", json!({"path": p})).is_err(), "{p}");
            assert!(h.command_run("sanger.verify", json!({"path": p})).is_err(), "{p}");
        }
        assert!(h.command_run("sanger.verify", json!({"path": "read.ab1", "base64": "AAAA"})).is_err());
        let out = h.command_run("sanger.export", json!({"index": 1, "path": "report.tsv"})).unwrap();
        assert_eq!(out["path"], "report.tsv");
        assert!(std::fs::read_to_string(w.join("report.tsv")).unwrap().starts_with("# LifeCraft Sanger verification"));
        for p in ["../report.tsv", "/tmp/lc-escape.tsv", "a/../../b.tsv", ""] {
            assert!(h.command_run("sanger.export", json!({"index": 1, "path": p})).is_err(), "{p}");
        }
        assert!(!std::path::Path::new("/tmp/lc-escape.tsv").exists());
        // never over the document's own save file in the write root
        h.command_run("file.save_as", json!({"path": "ref.gb"})).unwrap();
        let before = std::fs::read(w.join("ref.gb")).unwrap();
        for p in ["ref.gb", "./ref.gb"] {
            let e = h.command_run("sanger.export", json!({"index": 1, "path": p})).unwrap_err().to_string();
            assert!(e.contains("saves"), "{p}: {e}");
        }
        assert_eq!(std::fs::read(w.join("ref.gb")).unwrap(), before);
    }

    #[test]
    fn sanger_host_paths_are_refused_without_roots() {
        let mut h = Headless::new(Session::new(), Filesystem::Denied);
        h.command_run("file.new", json!({"seq": "ACGT"})).unwrap();
        let host = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/corpus/sanger/Sample_3_27F.ab1");
        for id in ["sanger.read", "sanger.verify"] {
            assert!(h.command_run(id, json!({"path": host.display().to_string()})).unwrap_err().to_string().contains("not granted"), "{id}");
        }
        assert!(h.command_run("sanger.export", json!({"index": 1, "path": "/tmp/x.tsv"})).is_err());
        // the bridge refuses any path outright
        for id in ["sanger.read", "sanger.verify", "sanger.export"] {
            assert!(authorize_command(id, &json!({"path": "x.ab1"})).is_err(), "{id}");
        }
        assert!(authorize_command("sanger.verify", &json!({"base64": "AAAA", "name": "x.ab1"})).is_ok());
    }

    #[test]
    fn without_roots_file_commands_are_refused_but_pathless_ones_work() {
        let mut h = Headless::new(Session::new(), Filesystem::Denied);
        assert!(h.command_run("file.open", json!({"path": "puc19.gb"})).is_err());
        h.command_run("file.new", json!({"seq": "ACGT"})).unwrap();
        assert!(h.command_run("file.save_as", json!({"path": "x.gb"})).unwrap_err().to_string().contains("not granted"));
        assert_eq!(h.session.docs[0].path, None);
        assert!(h.session.docs[0].dirty, "a refused save leaves the document dirty");
    }
}
