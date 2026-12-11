//! The lab: a content-addressed store, the journal and the admission register.
//!
//! Layout under the lab root:
//!   objects/<sha256>     every file any run produced or consumed, named by its hash
//!   journal.jsonl        one JSON record per run, append-only, failed runs included
//!   admissions.json      instrument name -> the folder hash whose selftest passed
//!   scratch/<run id>/    a run's working folder, deleted when the run ends

use anyhow::{bail, Context, Result};
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::UNIX_EPOCH;

pub struct Lab {
    pub root: PathBuf,
    pub instruments: PathBuf,
    /// The session's allowlist (`invntr mcp --allow=...`): when set, only these instruments may
    /// run, be admitted or be installed (`allow.rs`). None: every admitted instrument, as before.
    pub allow: Option<crate::allow::Allowlist>,
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct FileStamp {
    len: u64,
    mtime_secs: u64,
    mtime_nanos: u32,
    ino: u64,
}

fn file_stamp(meta: &fs::Metadata) -> FileStamp {
    let (mtime_secs, mtime_nanos) = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| (d.as_secs(), d.subsec_nanos()))
        .unwrap_or((0, 0));
    #[cfg(unix)]
    let ino = std::os::unix::fs::MetadataExt::ino(meta);
    #[cfg(not(unix))]
    let ino = 0;
    FileStamp { len: meta.len(), mtime_secs, mtime_nanos, ino }
}

/// Streaming SHA-256 of a file, cached in-process by `(path, len, mtime, inode)` so long-lived
/// MCP servers and sweeps do not re-hash hundreds of megabytes of unchanged solver binaries on
/// every request. Any edit, replace, or size/mtime change invalidates the entry immediately.
pub fn sha256_file(path: &Path) -> Result<String> {
    static CACHE: OnceLock<Mutex<HashMap<PathBuf, (FileStamp, String)>>> = OnceLock::new();
    let meta = fs::metadata(path)?;
    let stamp = file_stamp(&meta);
    let key = path.to_path_buf();
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Ok(map) = cache.lock() {
        if let Some((prev, hash)) = map.get(&key) {
            if *prev == stamp {
                return Ok(hash.clone());
            }
        }
    }
    let mut f = File::open(path)?;
    let mut h = Sha256::new();
    let mut buf = [0u8; 65536];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    let hash: String = h.finalize().iter().map(|b| format!("{b:02x}")).collect();
    if let Ok(mut map) = cache.lock() {
        map.insert(key, (stamp, hash.clone()));
    }
    Ok(hash)
}

pub fn now() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

impl Lab {
    pub fn open(root: PathBuf, instruments: PathBuf) -> Result<Lab> {
        fs::create_dir_all(root.join("objects"))
            .with_context(|| format!("cannot create the lab at {}", root.display()))?;
        fs::create_dir_all(root.join("scratch"))?;
        fs::create_dir_all(&instruments)?;
        Ok(Lab { root, instruments, allow: None })
    }

    /// May this session make `name` do `action` ("run", "be admitted", ...)? Always, without an
    /// allowlist; otherwise only an instrument on it. The error is a typed refusal
    /// (`Reason::OutsideAllowlist`), raised before anything is journalled.
    pub fn may(&self, name: &str, action: &str) -> Result<()> {
        match &self.allow {
            Some(a) if !a.permits(name) => Err(a.refusal(name, action)),
            _ => Ok(()),
        }
    }

    /// Stores bytes under their hash and returns the hash.
    pub fn put(&self, bytes: &[u8]) -> Result<String> {
        let hash = sha256_hex(bytes);
        let path = self.object(&hash);
        if !path.exists() {
            // A temp name of its own per call: sweep members on several threads (or two bench
            // processes) may store the same bytes at once.
            static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
            let n = N.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            let tmp = path.with_extension(format!("tmp.{}.{n}", std::process::id()));
            fs::write(&tmp, bytes)?;
            if let Err(e) = fs::rename(&tmp, &path) {
                let _ = fs::remove_file(&tmp);
                if !path.exists() {
                    return Err(e.into());
                }
            }
        }
        Ok(hash)
    }

    pub fn object(&self, hash: &str) -> PathBuf {
        self.root.join("objects").join(hash)
    }

    pub fn journal(&self) -> Result<Vec<Value>> {
        let path = self.root.join("journal.jsonl");
        if !path.exists() {
            return Ok(vec![]);
        }
        fs::read_to_string(&path)?
            .lines()
            .filter(|l| !l.trim().is_empty())
            .map(|l| serde_json::from_str(l).context("journal.jsonl has a broken line"))
            .collect()
    }

    /// Reserves the next run id. Creating `ids/<id>` with create_new is atomic, so two bench
    /// processes sharing a lab (a CLI run while the MCP server works) never get the same id.
    pub fn next_id(&self) -> Result<String> {
        let dir = self.root.join("ids");
        fs::create_dir_all(&dir)?;
        let mut n = fs::read_dir(&dir)?.count() + 1;
        loop {
            let id = format!("r{n:04}");
            match OpenOptions::new().write(true).create_new(true).open(dir.join(&id)) {
                Ok(_) => return Ok(id),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => n += 1,
                Err(e) => return Err(e.into()),
            }
        }
    }

    /// Appends one record as one write, under a lock, so sweep members finishing at once on
    /// several threads never interleave their lines.
    pub fn append(&self, record: &Value) -> Result<()> {
        static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let mut line = serde_json::to_string(record)?;
        line.push('\n');
        let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let mut f = OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.root.join("journal.jsonl"))?;
        f.write_all(line.as_bytes())?;
        Ok(())
    }

    pub fn find_run(&self, id: &str) -> Result<Value> {
        for r in self.journal()? {
            if r["id"] == id {
                return Ok(r);
            }
        }
        Err(crate::refusal::Refusal::new(crate::refusal::Reason::UnknownRun, id, format!("no run called {id}; invntr_journal lists the runs")))
    }

    pub fn admissions(&self) -> Result<Map<String, Value>> {
        let path = self.root.join("admissions.json");
        if !path.exists() {
            return Ok(Map::new());
        }
        match serde_json::from_str(&fs::read_to_string(path)?)? {
            Value::Object(m) => Ok(m),
            _ => bail!("admissions.json is not an object"),
        }
    }

    pub fn save_admissions(&self, m: &Map<String, Value>) -> Result<()> {
        let path = self.root.join("admissions.json");
        fs::write(path, serde_json::to_string_pretty(&Value::Object(m.clone()))?)?;
        Ok(())
    }

    /// Studies: named groups of runs (one design question and the runs that answer it), kept in
    /// `studies.json` beside the journal, which stays append-only. `{"studies": [{"name", "note",
    /// "runs": [...]}]}`, in the order they were started.
    pub fn studies(&self) -> Result<Vec<Value>> {
        let path = self.root.join("studies.json");
        if !path.exists() {
            return Ok(vec![]);
        }
        let v: Value = serde_json::from_str(&fs::read_to_string(path)?)?;
        Ok(v["studies"].as_array().cloned().unwrap_or_default())
    }

    /// Adds runs to the study `name` (made when new); a note replaces the old one when given.
    /// Every run must be in the journal.
    pub fn add_to_study(&self, name: &str, runs: &[String], note: Option<&str>) -> Result<Value> {
        let name = name.trim();
        if name.is_empty() {
            bail!("a study needs a name");
        }
        let journal = self.journal()?;
        for r in runs {
            if !journal.iter().any(|j| j["id"] == r.as_str()) {
                return Err(crate::refusal::Refusal::new(crate::refusal::Reason::UnknownRun, r.as_str(), format!("no run called {r}; invntr_journal lists the runs")));
            }
        }
        let mut studies = self.studies()?;
        let idx = match studies.iter().position(|s| s["name"] == name) {
            Some(i) => i,
            None => {
                studies.push(serde_json::json!({"name": name, "note": "", "runs": []}));
                studies.len() - 1
            }
        };
        let st = &mut studies[idx];
        if let Some(n) = note {
            st["note"] = Value::String(n.to_string());
        }
        let list = st["runs"].as_array_mut().context("studies.json: runs is not a list")?;
        for r in runs {
            if !list.iter().any(|x| x == r.as_str()) {
                list.push(Value::String(r.clone()));
            }
        }
        let out = st.clone();
        let tmp = self.root.join("studies.json.tmp");
        fs::write(&tmp, serde_json::to_string_pretty(&serde_json::json!({"studies": studies}))?)?;
        fs::rename(tmp, self.root.join("studies.json"))?;
        Ok(out)
    }

    pub fn scratch(&self, id: &str) -> PathBuf {
        self.root.join("scratch").join(id)
    }
}

/// Hash of a folder tree: every file's relative path and content, in sorted order. The algorithm
/// lives in `invntr-registry-core`, shared with the registry and every verifier.
pub fn tree_hash(dir: &Path) -> Result<String> {
    tree_hash_where(dir, |_| true)
}

/// [`tree_hash`] over the files `keep` accepts (relative paths).
pub fn tree_hash_where(dir: &Path, keep: impl Fn(&str) -> bool) -> Result<String> {
    let mut files = vec![];
    walk(dir, dir, &mut files)?;
    files.retain(|rel| keep(rel));
    let mut digests = Vec::with_capacity(files.len());
    for rel in files {
        let fh = sha256_file(&dir.join(&rel))?;
        digests.push((rel, fh));
    }
    Ok(invntr_registry_core::fingerprint::tree_hash_of_digests(digests))
}

fn walk(base: &Path, dir: &Path, out: &mut Vec<String>) -> Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().to_string();
        if invntr_registry_core::fingerprint::skipped(&name) {
            continue;
        }
        let path = entry.path();
        if path.is_dir() {
            walk(base, &path, out)?;
        } else {
            out.push(path.strip_prefix(base)?.to_string_lossy().replace('\\', "/"));
        }
    }
    Ok(())
}

/// Standard base64, used for images in MCP replies and in the viewer.
pub fn base64(bytes: &[u8]) -> String {
    const T: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut s = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for c in bytes.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        s.push(T[(n >> 18) as usize & 63] as char);
        s.push(T[(n >> 12) as usize & 63] as char);
        s.push(if c.len() > 1 { T[(n >> 6) as usize & 63] as char } else { '=' });
        s.push(if c.len() > 2 { T[n as usize & 63] as char } else { '=' });
    }
    s
}
