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

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct FileStamp {
    /// The disk the file is on: a file moved in from another disk keeps nothing else the same.
    dev: u64,
    len: u64,
    mtime_secs: u64,
    mtime_nanos: u32,
    ino: u64,
    /// When the file's inode last changed. Unlike the modification time, a program cannot set
    /// it back: an edit in place that keeps the size and restores the modification time still
    /// moves it.
    ctime_secs: i64,
    ctime_nanos: i64,
}

fn file_stamp(meta: &fs::Metadata) -> FileStamp {
    let (mtime_secs, mtime_nanos) = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| (d.as_secs(), d.subsec_nanos()))
        .unwrap_or((0, 0));
    #[cfg(unix)]
    let (dev, ino, ctime_secs, ctime_nanos) = {
        use std::os::unix::fs::MetadataExt;
        (meta.dev(), meta.ino(), meta.ctime(), meta.ctime_nsec())
    };
    #[cfg(not(unix))]
    let (dev, ino, ctime_secs, ctime_nanos) = (0, 0, 0, 0);
    FileStamp { dev, len: meta.len(), mtime_secs, mtime_nanos, ino, ctime_secs, ctime_nanos }
}

/// Streaming SHA-256 of a file, cached in-process by `(path, len, mtime, inode, ctime)` so
/// long-lived MCP servers and sweeps do not re-hash hundreds of megabytes of unchanged solver
/// binaries on every request. Any edit or replacement invalidates the entry, including an edit in
/// place that keeps the size and sets the modification time back (the change time still moves).
pub fn sha256_file(path: &Path) -> Result<String> {
    static CACHE: OnceLock<Mutex<HashMap<PathBuf, (FileStamp, String)>>> = OnceLock::new();
    // The times are read from the open file, not from the path again: a file swapped between a
    // look at the path and the open could otherwise put one file's times beside another's hash.
    let mut f = open_regular(path)?;
    let stamp = file_stamp(&f.metadata()?);
    let key = path.to_path_buf();
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Ok(map) = cache.lock() {
        if let Some((prev, hash)) = map.get(&key) {
            if *prev == stamp {
                return Ok(hash.clone());
            }
        }
    }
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
    // Remembered only when the file did not change while it was read.
    if file_stamp(&f.metadata()?) != stamp {
        return Ok(hash);
    }
    if let Ok(mut map) = cache.lock() {
        map.insert(key, (stamp, hash.clone()));
    }
    Ok(hash)
}

/// Opens `path` for reading only if it is a regular file (issue #42). It does not wait on a named
/// pipe (the open does not block, so a pipe with no writer cannot hang a listing), does not follow
/// a link at the last step, and reads the kind from the open file, not from the path, so a file
/// swapped for a pipe, a socket, a device or a link between a look at the path and the open is
/// refused too: a pipe can hand each reader different bytes, so the fingerprint could read one
/// program and Python run another. The error of a failed open is the system's own, unchanged.
pub fn open_regular(path: &Path) -> Result<File> {
    let mut o = OpenOptions::new();
    o.read(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::custom_flags(&mut o, libc::O_NONBLOCK | libc::O_NOFOLLOW);
    let f = o.open(path)?;
    let m = f.metadata()?;
    if !m.is_file() {
        anyhow::bail!("{} is {}, not a regular file", path.display(), kind_of(&m.file_type()));
    }
    Ok(f)
}

/// What a file system entry is, in words.
pub fn kind_of(t: &fs::FileType) -> &'static str {
    #[cfg(unix)]
    {
        use std::os::unix::fs::FileTypeExt;
        if t.is_fifo() {
            return "a named pipe";
        }
        if t.is_socket() {
            return "a socket";
        }
        if t.is_block_device() || t.is_char_device() {
            return "a device";
        }
    }
    if t.is_symlink() {
        "a symbolic link"
    } else if t.is_dir() {
        "a folder"
    } else if t.is_file() {
        "a regular file"
    } else {
        "something other than a file or a folder"
    }
}

/// The whole of a regular file ([`open_regular`]).
pub fn read_regular(path: &Path) -> Result<Vec<u8>> {
    let mut f = open_regular(path)?;
    let mut v = vec![];
    f.read_to_end(&mut v)?;
    Ok(v)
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

    /// The admission register as it is on disk. It is only ever replaced whole (temp file and
    /// rename, [`Lab::update_admissions`]), so a reader sees the old register or the new one.
    pub fn register(&self) -> Result<Register> {
        Ok(Register(self.admissions()?))
    }

    /// The one rule for "may this instrument run here?": its admission, judged against the
    /// fingerprint of its files now. Every reader in the kernel goes through [`Register::judge`].
    pub fn admission(&self, inst: &crate::instrument::Instrument) -> Result<Admission> {
        Ok(self.register()?.judge(&inst.name, inst.hash().as_deref().map_err(|e| format!("{e:#}"))))
    }

    fn admissions(&self) -> Result<Map<String, Value>> {
        let path = self.root.join("admissions.json");
        if !path.exists() {
            return Ok(Map::new());
        }
        match serde_json::from_str(&fs::read_to_string(path)?)? {
            Value::Object(m) => Ok(m),
            _ => bail!("admissions.json is not an object"),
        }
    }

    /// Reads, changes and writes the register as one step: under an advisory lock on
    /// `admissions.lock` (the operating system drops it when the process ends, so a crash leaves
    /// nothing held), written to a temp file in the lab and renamed over `admissions.json`. Two
    /// admissions at once, from threads or processes, both land; a reader never sees half a file.
    /// The lock is held for this step only, never while an instrument runs.
    pub fn update_admissions<T>(&self, change: impl FnOnce(&mut Map<String, Value>) -> T) -> Result<T> {
        // Each call opens its own handle, so two threads of one process exclude each other as
        // two processes do (the lock belongs to the open file, not to the process).
        let lock = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(self.root.join("admissions.lock"))
            .context("cannot open the lab's admissions.lock")?;
        if let Err(e) = lock.lock() {
            // A filesystem with no advisory locks (some network drives): carry on as the kernel did
            // before this lock existed. The rename below still keeps a reader from seeing half a
            // file. Two admissions at the same instant can then lose one entry; that instrument's
            // next call says it is not admitted, and a selftest puts it back.
            if !no_locks_here(&e) {
                return Err(e).context("cannot lock the lab's admissions.lock");
            }
        }
        let mut m = self.admissions()?;
        let out = change(&mut m);
        self.replace_file("admissions.json", serde_json::to_string_pretty(&Value::Object(m))?.as_bytes())?;
        drop(lock);
        Ok(out)
    }

    /// Writes `name` in the lab root whole: a temp file of its own beside it, then a rename.
    /// Two things stay as they were when the file was written in place: a file the person made
    /// read-only is not written (a rename would have replaced it regardless of its mode), and a
    /// file that is a link is written through to its target (a rename would have replaced the link).
    fn replace_file(&self, name: &str, bytes: &[u8]) -> Result<()> {
        static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let n = N.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let dest = self.root.join(name);
        let real = fs::canonicalize(&dest).unwrap_or(dest);
        if fs::metadata(&real).is_ok_and(|m| m.permissions().readonly()) {
            return Err(std::io::Error::from(std::io::ErrorKind::PermissionDenied)).with_context(|| format!("cannot write the lab's {name}: it is read-only"));
        }
        let tmp = real.with_file_name(format!("{name}.tmp.{}.{n}", std::process::id()));
        let write = (|| -> Result<()> {
            let mut f = File::create(&tmp)?;
            f.write_all(bytes)?;
            f.sync_all()?;
            fs::rename(&tmp, &real)?;
            Ok(())
        })();
        if write.is_err() {
            let _ = fs::remove_file(&tmp);
        }
        write.with_context(|| format!("cannot write the lab's {name}"))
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

/// The admission register (`admissions.json`): instrument name to the fingerprint whose known
/// answers passed, with its version, time and case count.
#[derive(Default)]
pub struct Register(Map<String, Value>);

/// What the register says about an instrument's files now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Admission {
    /// Admitted for exactly these files.
    Admitted,
    /// No admission in this lab (never admitted, or a selftest of the admitted files failed).
    /// Whatever the files are, even when they cannot be fingerprinted: there is nothing to
    /// compare them with. A failed selftest of other files leaves the admission as it was.
    NotAdmitted,
    /// Admitted for other files: `was` is the fingerprint that passed.
    Changed { was: String },
    /// Admitted once, but these files cannot be fingerprinted now (a program not built on this
    /// machine, a missing file): the error. A missing admission and a failed hash never compare
    /// equal, so this is never "admitted".
    Unhashable(String),
}

impl Register {
    /// The rule. `hash` is the fingerprint of the files now, or why it could not be taken.
    pub fn judge(&self, name: &str, hash: std::result::Result<&str, String>) -> Admission {
        judge_entry(self.0.get(name), hash)
    }

    /// The register's entry for `name` (hash, version, time, cases), for readers that show it.
    pub fn entry(&self, name: &str) -> Option<&Value> {
        self.0.get(name)
    }
}

/// [`Register::judge`] on one entry of the register, for a writer that holds the register's map
/// under its lock ([`Lab::update_admissions`]): the same rule, not a second one.
pub fn judge_entry(entry: Option<&Value>, hash: std::result::Result<&str, String>) -> Admission {
    let Some(was) = entry.and_then(|a| a["hash"].as_str()) else {
        return Admission::NotAdmitted;
    };
    match hash {
        Err(e) => Admission::Unhashable(e),
        Ok(h) if h == was => Admission::Admitted,
        Ok(_) => Admission::Changed { was: was.to_string() },
    }
}

/// The entry an admission writes: the shape `crates/view` reads (`time`, `cases`); its test
/// fixture `crates/view/tests/fixtures/admissions.json` is checked against this.
pub fn admission_entry(hash: &str, version: &str, time: f64, cases: usize) -> Value {
    serde_json::json!({"hash": hash, "version": version, "time": time, "cases": cases})
}

/// Hash of a folder tree: every file's relative path and content, in sorted order, over the files
/// `keep` accepts (relative paths). The algorithm lives in `invntr-registry-core`, shared with
/// the registry and every verifier. Each file's digest is taken by `digest(relative path, path)`
/// ([`sha256_file`] as a rule): a caller that must know exactly what one file held when it was
/// hashed reads it there.
pub fn tree_hash_with(dir: &Path, keep: impl Fn(&str) -> bool, mut digest: impl FnMut(&str, &Path) -> Result<String>) -> Result<String> {
    let mut files = vec![];
    walk(dir, dir, &mut files, None)?;
    files.retain(|rel| keep(rel));
    let mut digests = Vec::with_capacity(files.len());
    for rel in files {
        let fh = digest(&rel, &dir.join(&rel))?;
        digests.push((rel, fh));
    }
    Ok(invntr_registry_core::fingerprint::tree_hash_of_digests(digests))
}

/// The stamp ([`FileStamp`]: disk, inode, size, modification and change times) of an instrument's
/// files and of the path to them:
///
/// - every file and folder in the folder, as the fingerprint's walk lists them (the folder's own
///   entry is read through the path, so a link to it gives the folder it points at);
/// - each `extra` path with the folder it sits in;
/// - the path to the folder: the folder and each folder above it, up to and including `top` (the
///   lab's instruments folder), each read without following a link, with the link's target when
///   it is one; and the folder's fully resolved path.
///
/// Two stamps are equal only if nothing was written, replaced, added, removed or renamed in
/// between, even when the same bytes were put back: a file swapped in and back out has another
/// inode or change time, and its folder's times move. A link on the path re-pointed and put back
/// is a new link, and a folder on the path renamed away and back has a new change time. Not
/// covered: a link or folder above `top`, swapped and put back (the resolved path is then the
/// same before and after).
#[derive(PartialEq, Eq, Debug)]
pub struct TreeStamp {
    files: Vec<(String, FileStamp)>,
    path: Vec<(PathBuf, FileStamp, Option<PathBuf>)>,
    resolved: PathBuf,
}

pub fn tree_stamp(dir: &Path, extra: &[PathBuf], top: &Path) -> Result<TreeStamp> {
    let (mut names, mut dirs) = (vec![], vec![String::new()]);
    walk(dir, dir, &mut names, Some(&mut dirs))?;
    let mut files = vec![];
    for rel in dirs.iter().chain(names.iter()) {
        files.push((rel.clone(), file_stamp(&fs::symlink_metadata(dir.join(rel))?)));
    }
    for p in extra {
        for q in [Some(p.as_path()), p.parent()].into_iter().flatten() {
            files.push((q.to_string_lossy().into_owned(), file_stamp(&fs::symlink_metadata(q)?)));
        }
    }
    // The folder, then each folder above it, as written (no trailing slash, so a link is read as
    // a link), up to `top`. A folder not under `top` is stamped up to the root of its path.
    let mut path = vec![];
    for p in dir.ancestors().filter(|p| !p.as_os_str().is_empty()) {
        let meta = fs::symlink_metadata(p)?;
        let target = if meta.file_type().is_symlink() { Some(fs::read_link(p)?) } else { None };
        path.push((p.to_path_buf(), file_stamp(&meta), target));
        if p == top {
            break;
        }
    }
    Ok(TreeStamp { files, path, resolved: fs::canonicalize(dir)? })
}

/// The folder's files, as relative paths, in the order listed; with `dirs`, its folders too.
fn walk(base: &Path, dir: &Path, out: &mut Vec<String>, mut dirs: Option<&mut Vec<String>>) -> Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().to_string();
        if invntr_registry_core::fingerprint::skipped(&name) {
            continue;
        }
        let path = entry.path();
        // The kind from the listing, which does not follow links (issue #42): a link swapped in
        // after the closed-folder check looked is not hashed through. Files are opened only as
        // regular files ([`open_regular`]).
        let kind = entry.file_type()?;
        if kind.is_symlink() {
            anyhow::bail!("{} is a symbolic link; an instrument's folder holds no links", path.display());
        } else if kind.is_dir() {
            if let Some(d) = dirs.as_deref_mut() {
                d.push(path.strip_prefix(base)?.to_string_lossy().replace('\\', "/"));
            }
            walk(base, &path, out, dirs.as_deref_mut())?;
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

/// Whether a failed lock means "this filesystem has no advisory locks" (some network drives),
/// not "the lock is broken". Rust maps only some of those codes to `Unsupported`: on macOS
/// ENOTSUP, and ENOLCK everywhere, come back uncategorised, so the codes are read as well.
fn no_locks_here(e: &std::io::Error) -> bool {
    if e.kind() == std::io::ErrorKind::Unsupported {
        return true;
    }
    #[cfg(unix)]
    if let Some(code) = e.raw_os_error() {
        return [libc::ENOLCK, libc::ENOTSUP, libc::EOPNOTSUPP, libc::ENOSYS].contains(&code);
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::instrument::Instrument;
    use serde_json::json;

    fn temp_dir(tag: &str) -> PathBuf {
        static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let n = N.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let d = std::env::temp_dir().join(format!("invntr-lab-test-{tag}-{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    fn temp_lab(tag: &str) -> Lab {
        let d = temp_dir(tag);
        Lab::open(d.join("lab"), d.join("instruments")).unwrap()
    }

    /// A small instrument folder: `extra` adds manifest fields.
    fn instrument(lab: &Lab, name: &str, version: &str, extra: Value) -> Instrument {
        let dir = lab.instruments.join(name);
        fs::create_dir_all(&dir).unwrap();
        let mut m = json!({"name": name, "version": version, "command": ["python3", "{dir}/run.py"], "inputs": {"type": "object", "properties": {}}});
        for (k, v) in extra.as_object().into_iter().flatten() {
            m[k] = v.clone();
        }
        fs::write(dir.join("instrument.json"), m.to_string()).unwrap();
        fs::write(dir.join("run.py"), "print(1)\n").unwrap();
        Instrument::load(&dir).unwrap()
    }

    fn admit_as(lab: &Lab, name: &str, hash: &str) {
        lab.update_admissions(|m| {
            m.insert(name.to_string(), admission_entry(hash, "1", now(), 1));
        })
        .unwrap();
    }

    // One test per variant, through `Lab::admission` (real files, the real register).

    #[test]
    fn admission_is_not_admitted_without_an_entry() {
        let lab = temp_lab("not");
        let inst = instrument(&lab, "beam", "1", json!({}));
        assert_eq!(lab.admission(&inst).unwrap(), Admission::NotAdmitted);
        // Another instrument's admission says nothing about this one.
        admit_as(&lab, "other", &inst.hash().unwrap());
        assert_eq!(lab.admission(&inst).unwrap(), Admission::NotAdmitted);
        // Nor does a hash that cannot be computed turn a missing admission into anything else.
        let unbuilt = instrument(&lab, "unbuilt", "1", json!({"hash_files": ["{dir}/bin/prog"]}));
        assert!(unbuilt.hash().is_err());
        assert_eq!(lab.admission(&unbuilt).unwrap(), Admission::NotAdmitted);
        let _ = fs::remove_dir_all(lab.root.parent().unwrap());
    }

    #[test]
    fn admission_is_admitted_for_exactly_the_files_that_passed() {
        let lab = temp_lab("admitted");
        let inst = instrument(&lab, "beam", "1", json!({}));
        admit_as(&lab, "beam", &inst.hash().unwrap());
        assert_eq!(lab.admission(&inst).unwrap(), Admission::Admitted);
        let _ = fs::remove_dir_all(lab.root.parent().unwrap());
    }

    #[test]
    fn admission_is_changed_when_the_files_differ() {
        let lab = temp_lab("changed");
        let inst = instrument(&lab, "beam", "1", json!({}));
        let was = inst.hash().unwrap();
        admit_as(&lab, "beam", &was);
        fs::write(inst.dir.join("run.py"), "print(2)  # edited\n").unwrap();
        assert_eq!(lab.admission(&inst).unwrap(), Admission::Changed { was });
        let _ = fs::remove_dir_all(lab.root.parent().unwrap());
    }

    #[test]
    fn admission_is_unhashable_when_an_admitted_instrument_cannot_be_fingerprinted() {
        let lab = temp_lab("unhashable");
        let inst = instrument(&lab, "beam", "1", json!({"hash_files": ["{dir}/bin/prog"]}));
        fs::create_dir_all(inst.dir.join("bin")).unwrap();
        fs::write(inst.dir.join("bin/prog"), "built").unwrap();
        admit_as(&lab, "beam", &inst.hash().unwrap());
        assert_eq!(lab.admission(&inst).unwrap(), Admission::Admitted);
        fs::remove_file(inst.dir.join("bin/prog")).unwrap();
        match lab.admission(&inst).unwrap() {
            Admission::Unhashable(e) => assert!(e.contains("beam is not built"), "{e}"),
            other => panic!("expected Unhashable, got {other:?}"),
        }
        let _ = fs::remove_dir_all(lab.root.parent().unwrap());
    }

    /// The rule itself, on the register alone: a missing admission is never equal to anything.
    #[test]
    fn the_rule_never_lets_a_missing_admission_equal_a_failed_hash() {
        let r = Register(json!({"a": {"hash": "h1"}, "broken": {"no_hash": true}}).as_object().unwrap().clone());
        assert_eq!(r.judge("a", Ok("h1")), Admission::Admitted);
        assert_eq!(r.judge("a", Ok("h2")), Admission::Changed { was: "h1".into() });
        assert_eq!(r.judge("a", Err("not built".into())), Admission::Unhashable("not built".into()));
        assert_eq!(r.judge("b", Ok("h1")), Admission::NotAdmitted);
        assert_eq!(r.judge("b", Err("not built".into())), Admission::NotAdmitted);
        // An entry without a hash admits nothing.
        assert_eq!(r.judge("broken", Ok("h1")), Admission::NotAdmitted);
    }

    /// The window (`crates/view`, its own workspace, which cannot link the kernel) reads entries
    /// of this register. Its test reads `tests/fixtures/admissions.json`; this one checks that the
    /// fixture has the shape the kernel writes, so neither side can change it alone.
    #[test]
    fn the_windows_fixture_has_the_shape_the_kernel_writes() {
        let fixture: Value = serde_json::from_str(include_str!("../crates/view/tests/fixtures/admissions.json")).unwrap();
        let lab = temp_lab("shape");
        admit_as(&lab, "beam", "5d0a");
        let written: Value = serde_json::from_str(&fs::read_to_string(lab.root.join("admissions.json")).unwrap()).unwrap();
        let kind = |v: &Value| match v {
            Value::String(_) => "string",
            Value::Number(n) if n.is_u64() => "count",
            Value::Number(_) => "number",
            _ => "other",
        };
        let shape = |e: &Value| -> Vec<(String, &'static str)> { e.as_object().unwrap().iter().map(|(k, v)| (k.clone(), kind(v))).collect() };
        let ours = shape(&written["beam"]);
        for (name, e) in fixture.as_object().unwrap() {
            assert_eq!(shape(e), ours, "fixture entry {name} differs from what Lab::update_admissions writes");
        }
        let _ = fs::remove_dir_all(lab.root.parent().unwrap());
    }

    /// Admissions from many threads and processes at once all land, and a reader never meets a
    /// file it cannot parse. Without the lock and the rename, entries are lost and readers fail.
    #[test]
    fn admissions_from_threads_and_processes_at_once_all_land() {
        const THREADS: usize = 8;
        const PROCS: usize = 4;
        const EACH: usize = 50;
        let lab = temp_lab("lock");
        let stop = std::sync::atomic::AtomicBool::new(false);
        // Nothing in the scope panics before `stop` is set, or the reader would spin for ever:
        // failures are counted and asserted after.
        let (bad_reads, reads, bad_writes, bad_children) = std::thread::scope(|sc| {
            let reader = sc.spawn(|| {
                let (mut bad, mut n) = (0, 0);
                while !stop.load(std::sync::atomic::Ordering::SeqCst) {
                    n += 1;
                    if lab.register().is_err() {
                        bad += 1;
                    }
                }
                (bad, n)
            });
            let exe = std::env::current_exe().unwrap();
            let children: Vec<_> = (0..PROCS)
                .map(|p| {
                    std::process::Command::new(&exe)
                        .args(["lab::tests::admissions_child", "--exact", "--test-threads=1", "--nocapture"])
                        .env("INVNTR_TEST_ADMISSIONS_LAB", &lab.root)
                        .env("INVNTR_TEST_ADMISSIONS_TAG", format!("p{p}"))
                        .env("INVNTR_TEST_ADMISSIONS_EACH", EACH.to_string())
                        .stdout(std::process::Stdio::null())
                        .stderr(std::process::Stdio::null())
                        .spawn()
                })
                .collect();
            let writers: Vec<_> = (0..THREADS).map(|t| sc.spawn({
                let lab = &lab;
                move || insert_many(lab, &format!("t{t}"), EACH)
            })).collect();
            let bad_writes: usize = writers.into_iter().map(|w| w.join().unwrap_or(EACH)).sum();
            let bad_children = children.into_iter().map(|c| c.and_then(|mut c| c.wait()).is_ok_and(|s| s.success())).filter(|ok| !ok).count();
            stop.store(true, std::sync::atomic::Ordering::SeqCst);
            let (bad, n) = reader.join().unwrap_or((usize::MAX, 0));
            (bad, n, bad_writes, bad_children)
        });
        let m = lab.register().map(|r| r.0.len()).unwrap_or(0);
        let want = (THREADS + PROCS) * EACH;
        assert_eq!((m, bad_reads, bad_writes, bad_children), (want, 0, 0, 0),
            "{m} of {want} admissions kept; {bad_reads} of {reads} reads could not parse the register; {bad_writes} writes failed; {bad_children} child processes failed");
        let _ = fs::remove_dir_all(lab.root.parent().unwrap());
    }

    /// Inserts `each` admissions one at a time; returns how many failed.
        fn insert_many(lab: &Lab, tag: &str, each: usize) -> usize {
        (0..each)
            .filter(|i| {
                lab.update_admissions(|m| {
                    m.insert(format!("{tag}_{i}"), admission_entry("h", "1", now(), 1));
                })
                .is_err()
            })
            .count()
    }

    /// The other processes of the test above (does nothing when run on its own).
    #[test]
    fn admissions_child() {
        let (Ok(root), Ok(tag), Ok(each)) = (std::env::var("INVNTR_TEST_ADMISSIONS_LAB"), std::env::var("INVNTR_TEST_ADMISSIONS_TAG"), std::env::var("INVNTR_TEST_ADMISSIONS_EACH")) else {
            return;
        };
        let lab = Lab { root: PathBuf::from(root), instruments: PathBuf::new(), allow: None };
        assert_eq!(insert_many(&lab, &tag, each.parse().unwrap()), 0, "writes failed in {tag}");
    }

    /// The lock belongs to the open file: a second open file waits while the first holds it, and
    /// gets it when the first is closed. The system closes a dead process's files, so a crash does
    /// not leave the lab locked (a lock file made with create-new would). This test closes the
    /// file; it does not kill a process.
    #[test]
    fn the_lock_is_freed_when_its_holder_closes_the_file() {
        let lab = temp_lab("dead");
        let lock = OpenOptions::new().create(true).truncate(false).write(true).open(lab.root.join("admissions.lock")).unwrap();
        lock.lock().unwrap();
        // Another open file of the same lock waits while this one holds it...
        let other = OpenOptions::new().write(true).open(lab.root.join("admissions.lock")).unwrap();
        assert!(matches!(other.try_lock(), Err(std::fs::TryLockError::WouldBlock)));
        // ...and gets it once the holder's file is closed, as the system closes a dead process's files.
        // A blocking `lock`, not `try_lock`: a program another test is starting at that moment can
        // hold a copy of this file's handle for an instant (made before close-on-exec), and the
        // lock is freed when that copy closes too. The point is that the lock is freed, not when.
        drop(lock);
        other.lock().unwrap();
        drop(other);
        admit_as(&lab, "beam", "h");
        assert!(lab.register().unwrap().entry("beam").is_some());
        let _ = fs::remove_dir_all(lab.root.parent().unwrap());
    }

    /// Writing by rename must not change two things a person may have set up: a register made
    /// read-only stays unwritten (the admission fails, as it did when the file was written in
    /// place), and a register that is a link is written through to its target.
    #[cfg(unix)]
    #[test]
    fn a_read_only_register_is_not_written_and_a_linked_one_is_written_through() {
        use std::os::unix::fs::PermissionsExt;
        let lab = temp_lab("readonly");
        admit_as(&lab, "beam", "h1");
        let reg = lab.root.join("admissions.json");
        let before = fs::read(&reg).unwrap();
        fs::set_permissions(&reg, fs::Permissions::from_mode(0o444)).unwrap();
        let e = lab.update_admissions(|m| m.insert("other".into(), json!({"hash": "h2"}))).unwrap_err();
        assert!(format!("{e:#}").contains("read-only"), "{e:#}");
        assert_eq!(fs::read(&reg).unwrap(), before, "the read-only register is untouched");
        assert_eq!(fs::metadata(&reg).unwrap().permissions().mode() & 0o777, 0o444, "and still read-only");
        assert!(!fs::read_dir(&lab.root).unwrap().flatten().any(|f| f.file_name().to_string_lossy().contains(".tmp.")), "no temp file is left");
        fs::set_permissions(&reg, fs::Permissions::from_mode(0o644)).unwrap();

        let elsewhere = lab.root.parent().unwrap().join("kept-elsewhere.json");
        fs::rename(&reg, &elsewhere).unwrap();
        std::os::unix::fs::symlink(&elsewhere, &reg).unwrap();
        admit_as(&lab, "pendulum", "h3");
        assert!(fs::symlink_metadata(&reg).unwrap().file_type().is_symlink(), "the register is still a link");
        let target: Value = serde_json::from_slice(&fs::read(&elsewhere).unwrap()).unwrap();
        assert!(target.get("beam").is_some() && target.get("pendulum").is_some(), "the link's target holds both admissions: {target}");
        assert!(lab.register().unwrap().entry("pendulum").is_some());
        let _ = fs::remove_dir_all(lab.root.parent().unwrap());
    }

    /// The file-hash cache must not hide an edit in place: same path, same size, same inode, and
    /// the modification time set back to what it was. The change time gives it away.
    #[cfg(unix)]
    #[test]
    fn an_edit_in_place_with_the_modification_time_restored_is_still_seen() {
        use std::os::unix::fs::MetadataExt;
        let dir = std::env::temp_dir().join(format!("invntr-lab-test-ctime-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let f = dir.join("prog");
        fs::write(&f, b"y = 3 x").unwrap();
        let before = sha256_file(&f).unwrap();
        let (mtime, ino) = (fs::metadata(&f).unwrap().modified().unwrap(), fs::metadata(&f).unwrap().ino());
        // The change time has a coarse clock on some filesystems: make sure it can move.
        std::thread::sleep(std::time::Duration::from_millis(1100));
        let mut h = OpenOptions::new().write(true).open(&f).unwrap();
        h.write_all(b"y = 7 x").unwrap();
        h.set_modified(mtime).unwrap();
        drop(h);
        let meta = fs::metadata(&f).unwrap();
        assert_eq!((meta.len(), meta.modified().unwrap(), meta.ino()), (7, mtime, ino), "the test's edit keeps size, modification time and inode");
        assert_eq!(sha256_file(&f).unwrap(), sha256_hex(b"y = 7 x"));
        assert_ne!(sha256_file(&f).unwrap(), before, "the cache must not return the old hash");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn only_a_missing_lock_service_counts_as_no_locks() {
        assert!(no_locks_here(&std::io::Error::from(std::io::ErrorKind::Unsupported)));
        #[cfg(unix)]
        for code in [libc::ENOLCK, libc::ENOTSUP, libc::EOPNOTSUPP, libc::ENOSYS] {
            assert!(no_locks_here(&std::io::Error::from_raw_os_error(code)), "errno {code}");
        }
        #[cfg(unix)]
        for code in [libc::EACCES, libc::EBADF, libc::EINTR, libc::EIO] {
            assert!(!no_locks_here(&std::io::Error::from_raw_os_error(code)), "errno {code} is a real failure");
        }
    }
}
