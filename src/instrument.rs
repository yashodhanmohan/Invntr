//! Instruments: plugin folders found at run time. Each holds an `instrument.json` manifest and
//! whatever program the manifest's `command` runs. The kernel never links instrument code.

use crate::lab::tree_hash_with;
use anyhow::{bail, Context, Result};
use serde_json::{json, Map, Value};
use std::fs;
use std::path::{Path, PathBuf};

pub struct Instrument {
    pub name: String,
    pub dir: PathBuf,
    pub manifest: Value,
}

/// An instrument's fingerprint and the version stated by the files it was taken from.
pub struct Fingerprint {
    pub hash: String,
    /// [`Instrument::source_hash`] of the same files, from the same read as `hash`: the hash of the
    /// source alone for a package built from source (inside `hash`, before the built programs are
    /// added), `hash` itself for anything else.
    pub source_hash: String,
    pub version: String,
}

fn version_of(manifest: &Value) -> String {
    manifest["version"].as_str().unwrap_or("0").to_string()
}

/// The first 8 bytes of an AppleDouble file: magic `00 05 16 07`, version `00 02 00 00`.
const APPLE_DOUBLE: [u8; 8] = [0x00, 0x05, 0x16, 0x07, 0x00, 0x02, 0x00, 0x00];

/// `bin/._<program>` in a package built from source, where `<program>` is one the manifest names
/// and is a regular file beside it, and the entry is a regular file starting with the AppleDouble
/// header. The Mac writes one beside every file on a disk that cannot hold extended attributes
/// (exFAT), for the build's own program and for a folder copied there (`cp -R`, `ditto`); it holds
/// the program's attributes. Anything else in `bin/` is still refused, and so is this file unless
/// the manifest's command starts one of those named programs directly (`{dir}/bin/<program>` as
/// its first word): then everything the run starts is fingerprinted code. A command that starts
/// an interpreter or a shell could be made to run this file, by name or by a pattern (Python runs
/// a zip archive that has these eight bytes in front of it), so there it stays refused.
fn apple_double_beside_program(path: &Path, rel: &str, programs: &[String], manifest: &Value) -> bool {
    let Some(program) = rel.strip_prefix("bin/._") else { return false };
    if !programs.iter().any(|p| p == program) {
        return false;
    }
    let starts = manifest["command"][0].as_str().and_then(|c| c.strip_prefix("{dir}/bin/"));
    if !starts.is_some_and(|c| programs.iter().any(|p| p == c)) {
        return false;
    }
    let beside = path.with_file_name(program);
    if !fs::symlink_metadata(&beside).is_ok_and(|m| m.file_type().is_file()) {
        return false;
    }
    let mut head = [0u8; 8];
    crate::lab::open_regular(path).and_then(|mut f| Ok(std::io::Read::read_exact(&mut f, &mut head)?)).is_ok() && head == APPLE_DOUBLE
}

/// Replaces each placeholder in `s` with its value, reading `s` left to right once. Text that came
/// from a value is copied out and never scanned again (a chain of `replace` calls would expand a
/// placeholder that the folder's own path happens to hold).
fn expand_once(s: &str, values: &[(&str, &str)]) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    'next: while !rest.is_empty() {
        for (key, value) in values {
            if let Some(after) = rest.strip_prefix(key) {
                out.push_str(value);
                rest = after;
                continue 'next;
            }
        }
        let c = rest.chars().next().unwrap();
        out.push(c);
        rest = &rest[c.len_utf8()..];
    }
    out
}

/// Each file's digest for a tree hash. With `seen`, the top-level `instrument.json` is read whole
/// (not through the digest cache) and its bytes kept, so its version is known for exactly the
/// bytes hashed.
fn manifest_digest(mut seen: Option<&mut Option<Vec<u8>>>) -> impl FnMut(&str, &Path) -> Result<String> + '_ {
    move |rel, path| match seen.as_deref_mut() {
        Some(slot) if rel == "instrument.json" => {
            let bytes = crate::lab::read_regular(path)?;
            let digest = crate::lab::sha256_hex(&bytes);
            *slot = Some(bytes);
            Ok(digest)
        }
        _ => crate::lab::sha256_file(path),
    }
}

/// A folder that looks like an instrument but whose manifest is broken.
pub struct Broken {
    pub folder: String,
    pub error: String,
}

impl Instrument {
    pub fn load(dir: &Path) -> Result<Instrument> {
        let path = dir.join("instrument.json");
        // A regular file only, opened without waiting on a pipe (a planted pipe must not hang a listing).
        let text = String::from_utf8(crate::lab::read_regular(&path).with_context(|| format!("cannot read {}", path.display()))?).context("instrument.json is not valid UTF-8")?;
        let manifest: Value = serde_json::from_str(&text).context("instrument.json is not valid JSON")?;
        let name = manifest["name"].as_str().context("instrument.json needs a \"name\"")?.to_string();
        if name.is_empty() || name.len() > 40 || !name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_') {
            bail!("instrument name {name:?} must be 1-40 characters of a-z, 0-9 and _");
        }
        if !manifest["command"].as_array().is_some_and(|a| !a.is_empty() && a.iter().all(Value::is_string)) {
            bail!("instrument.json needs \"command\": a non-empty list of strings");
        }
        if manifest["inputs"]["type"] != "object" {
            bail!("instrument.json needs \"inputs\": a JSON schema with \"type\": \"object\"");
        }
        Ok(Instrument { name, dir: dir.to_path_buf(), manifest })
    }

    /// The version of the manifest loaded with this instrument. What a run records is
    /// [`Instrument::fingerprint`]'s, read from the files at the moment they are hashed.
    pub fn version(&self) -> String {
        version_of(&self.manifest)
    }

    pub fn summary(&self) -> String {
        self.manifest["summary"].as_str().unwrap_or("").to_string()
    }

    pub fn timeout_s(&self) -> f64 {
        self.manifest["timeout_s"].as_f64().unwrap_or(120.0)
    }

    /// A package built from its own Rust source (a `Cargo.toml` at the top of the folder).
    pub fn is_source_package(&self) -> bool {
        self.dir.join("Cargo.toml").is_file()
    }

    /// The programs a source package's build makes (`{dir}/bin/<program>`), in `hash_files` order
    /// (or the command's program when `hash_files` names none).
    pub fn built_programs(&self) -> Vec<String> {
        use invntr_registry_core::cargo::built_program;
        let mut out: Vec<String> = self.manifest["hash_files"].as_array().into_iter().flatten().filter_map(|e| e.as_str().and_then(built_program)).map(String::from).collect();
        if out.is_empty() {
            out.extend(self.manifest["command"][0].as_str().and_then(built_program).map(String::from));
        }
        out
    }

    /// Whether every program a source package's build makes is there.
    pub fn is_built(&self) -> bool {
        self.built_programs().iter().all(|p| self.dir.join("bin").join(p).is_file())
    }

    /// The source fingerprint: what the registry signs and volunteers compare. For a package built
    /// from source it leaves out `bin/`, `target/` and the built programs; otherwise it is [`hash`].
    /// Refused unless the folder is closed ([`Instrument::closure`]).
    pub fn source_hash(&self) -> Result<String> {
        self.source_hash_reading(None, true)
    }

    fn source_hash_reading(&self, seen: Option<&mut Option<Vec<u8>>>, check: bool) -> Result<String> {
        if !self.is_source_package() {
            return self.hash_reading(seen, check);
        }
        use invntr_registry_core::cargo::built_program;
        let found = self.closed_before_opening(check)?;
        let mut digests = vec![];
        for f in self.manifest["hash_files"].as_array().into_iter().flatten() {
            let f = f.as_str().unwrap_or("");
            if built_program(f).is_none() {
                digests.push(crate::lab::sha256_file(Path::new(&self.expand(f)))?);
            }
        }
        self.refuse(&found)?;
        // `in_fingerprint` as the filter: after the walk's own pruning it keeps exactly what
        // `!built_output` kept, so no byte moves, and the refusal and the hash share one rule.
        Ok(invntr_registry_core::fingerprint::combine(tree_hash_with(&self.dir, |rel| invntr_registry_core::fingerprint::in_fingerprint(rel, true), manifest_digest(seen))?, &digests))
    }

    /// Hash of the folder plus every file in `hash_files` (compiled binaries the command runs),
    /// so a rebuilt binary revokes admission just like an edited script. For a package built from
    /// source: the source fingerprint plus the programs this machine built from it. Refused unless
    /// the folder is closed ([`Instrument::closure`]).
    pub fn hash(&self) -> Result<String> {
        self.hash_reading(None, true)
    }

    /// The fingerprint of the files now, and the version those same files state: the version is
    /// read from the very bytes of `instrument.json` that went into the hash. A sweep or a
    /// calibration loads its instrument once; when the files are replaced while it runs, each
    /// member records the version of the files it was fingerprinted with, never the one loaded
    /// at the start. Files with no readable manifest state no version: "0", as
    /// [`Instrument::version`] says for a manifest without one. Refused, as [`Instrument::hash`] is,
    /// unless the folder is closed.
    pub fn fingerprint(&self) -> Result<Fingerprint> {
        self.fingerprint_reading(true)
    }

    /// [`Instrument::fingerprint`] without the closed-folder refusal: the same hash of the same
    /// files. Only for the record of a run refused for that reason.
    pub fn fingerprint_of_files(&self) -> Result<Fingerprint> {
        self.fingerprint_reading(false)
    }

    fn fingerprint_reading(&self, check: bool) -> Result<Fingerprint> {
        let mut seen = None;
        let (hash, source_hash) = self.hashes_reading(Some(&mut seen), check)?;
        let version = seen.as_deref().and_then(|b| serde_json::from_slice::<Value>(b).ok()).map(|m| version_of(&m)).unwrap_or_else(|| "0".into());
        Ok(Fingerprint { hash, source_hash, version })
    }

    /// [`Instrument::hash`]; with `seen`, `instrument.json` is read whole and its bytes kept there.
    /// The closed-folder check looks at every entry before any file is opened; what could block a
    /// reader or deceive one (a named pipe, a link, a folder that cannot be listed, a Python file
    /// named outside the folder) is refused at once. Compiled Python and other left-out files are
    /// refused after the programs are found, so an instrument that is not built says so first.
    fn hash_reading(&self, seen: Option<&mut Option<Vec<u8>>>, check: bool) -> Result<String> {
        Ok(self.hashes_reading(seen, check)?.0)
    }

    /// [`Instrument::hash_reading`], with the source fingerprint it was made from: for a package
    /// built from source, the [`Instrument::source_hash`] that `hash` adds the built programs to;
    /// otherwise the hash itself. One read of the files gives both.
    fn hashes_reading(&self, seen: Option<&mut Option<Vec<u8>>>, check: bool) -> Result<(String, String)> {
        if self.is_source_package() {
            let found = self.closed_before_opening(check)?;
            let mut built = vec![];
            for p in self.built_programs() {
                let path = self.dir.join("bin").join(&p);
                built.push(crate::lab::sha256_file(&path).with_context(|| format!("{} is not built yet: run invntr build {} (or invntr admit {}, which builds it first)", self.name, self.name, self.name))?);
            }
            self.refuse(&found)?;
            let source = self.source_hash_reading(seen, false)?;
            return Ok((invntr_registry_core::fingerprint::with_built(source.clone(), &built), source));
        }
        let found = self.closed_before_opening(check)?;
        let mut digests = vec![];
        for f in self.manifest["hash_files"].as_array().into_iter().flatten() {
            let path = self.expand(f.as_str().unwrap_or(""));
            let fh = crate::lab::sha256_file(Path::new(&path)).with_context(|| format!("{} is not built: {path} is missing (run its install.sh or sh packs/install.sh)", self.name))?;
            digests.push(fh);
        }
        self.refuse(&found)?;
        let hash = invntr_registry_core::fingerprint::combine(tree_hash_with(&self.dir, |rel| invntr_registry_core::fingerprint::in_fingerprint(rel, false), manifest_digest(seen))?, &digests);
        Ok((hash.clone(), hash))
    }

    /// With `check`, [`Instrument::closure`], refused at once when it holds anything that must not
    /// be opened or read through; otherwise what it found, for [`Instrument::refuse`] later.
    fn closed_before_opening(&self, check: bool) -> Result<Vec<Unclosed>> {
        if !check {
            return Ok(vec![]);
        }
        let found = self.closure()?;
        if found.iter().any(|u| !matches!(u.leak, Leak::CompiledPython | Leak::LeftOut)) {
            self.refuse(&found)?;
        }
        Ok(found)
    }

    /// Why this instrument's folder is not closed (issue #42): every path that keeps it from being
    /// fingerprinted, admitted or run, with the reason. Nothing is opened: each entry's kind comes
    /// from the folder listing, which does not follow links. A closed folder holds only regular
    /// files its fingerprint covers and folders, or a few files known to do nothing:
    ///
    /// - **refused, anything that is not a regular file or a folder**: a symbolic link (the
    ///   fingerprint would read what it points to, while Python sets the folder it imports from
    ///   beside a script's target), a named pipe, a socket or a device (each reader can be handed
    ///   different bytes), a folder on another disk (a mount point);
    /// - **refused, a folder that cannot be listed**: Python can still open a file in it by name;
    /// - **refused, compiled Python**: a file named `*.pyc` or `*.pyo` in any case, covered by the
    ///   fingerprint or not: Python can run it in place of the source a reviewer reads;
    /// - **refused, any other file the fingerprint leaves out** ([`fingerprint::in_fingerprint`],
    ///   the rule the hash itself filters with): a file inside a folder it skips (`__pycache__/`,
    ///   `.DS_Store/`, a folder named `*.pyc`); a name that is not valid UTF-8, which the
    ///   fingerprint cannot spell exactly;
    /// - **allowed:** a regular file named exactly `.DS_Store` (the Finder makes them; nothing
    ///   imports one); an empty folder of any name (the fingerprint hashes files only); and, in a package built from source, the programs
    ///   it names in `bin/` and anything under `target/` except files made for Python to load
    ///   ([`fingerprint::python_loadable`]);
    /// - **`hash_files`**: each entry must be a regular file (a link, a pipe or a folder is refused;
    ///   a missing one is left to the hash, which says the instrument is not built), and an entry
    ///   outside the folder must not be a file made for Python ([`fingerprint::python_loadable`]):
    ///   Python decides what to import from a folder by everything else in it, and the fingerprint
    ///   cannot cover a folder the instrument shares.
    pub fn closure(&self) -> Result<Vec<Unclosed>> {
        use invntr_registry_core::fingerprint;
        /// Compiled Python by its own name, in any case (a `.pyc` or `.pyo` file).
        fn compiled_name(name: &str) -> bool {
            let lower = name.to_ascii_lowercase();
            lower.ends_with(".pyc") || lower.ends_with(".pyo")
        }
        fn link_why(path: &Path, name: &str) -> String {
            if name.starts_with(".#") {
                "an editor's lock file, a link to nothing; it goes away when the file is saved or closed".into()
            } else if fs::metadata(path).is_err() {
                "a dangling link: it points at nothing; delete it".into()
            } else {
                "a symbolic link".into()
            }
        }
        #[cfg(unix)]
        fn device(m: &fs::Metadata) -> u64 {
            std::os::unix::fs::MetadataExt::dev(m)
        }
        #[cfg(not(unix))]
        fn device(_: &fs::Metadata) -> u64 {
            0
        }
        struct Walk<'a> {
            base: &'a Path,
            source: bool,
            programs: &'a [String],
            manifest: &'a Value,
            dev: u64,
            out: Vec<Unclosed>,
        }
        fn rel_of(w: &Walk, p: &Path) -> String {
            let r = p.strip_prefix(w.base).unwrap_or(p).to_string_lossy().replace('\\', "/");
            if r.is_empty() { ".".into() } else { r }
        }
        fn walk(w: &mut Walk, dir: &Path, inside_skipped: bool) {
            let mut entries = vec![];
            match fs::read_dir(dir) {
                Ok(rd) => {
                    for e in rd {
                        match e {
                            Ok(e) => entries.push(e),
                            Err(err) => {
                                let path = rel_of(w, dir);
                                w.out.push(Unclosed { path, leak: Leak::Unreadable, why: format!("cannot be listed: {err}") });
                                return;
                            }
                        }
                    }
                }
                Err(err) => {
                    let path = rel_of(w, dir);
                    w.out.push(Unclosed { path, leak: Leak::Unreadable, why: format!("cannot be listed: {err}") });
                    return;
                }
            }
            entries.sort_by_key(|e| e.file_name());
            for e in entries {
                let path = e.path();
                let rel = rel_of(w, &path);
                let Some(name) = e.file_name().to_str().map(String::from) else {
                    w.out.push(Unclosed { path: rel, leak: Leak::LeftOut, why: "a name that is not valid text (UTF-8), which the fingerprint cannot spell exactly".into() });
                    continue;
                };
                let kind = match e.file_type() {
                    Ok(k) => k,
                    Err(err) => {
                        w.out.push(Unclosed { path: rel, leak: Leak::Unreadable, why: format!("cannot be looked at: {err}") });
                        continue;
                    }
                };
                if kind.is_symlink() {
                    let why = link_why(&path, &name);
                    w.out.push(Unclosed { path: rel, leak: Leak::Link, why });
                } else if kind.is_dir() {
                    match fs::symlink_metadata(&path) {
                        Ok(m) if device(&m) != w.dev => w.out.push(Unclosed { path: rel, leak: Leak::NotRegular, why: "a folder on another disk (a mount point)".into() }),
                        Ok(_) => walk(w, &path, inside_skipped || fingerprint::skipped_name(&name)),
                        Err(err) => w.out.push(Unclosed { path: rel, leak: Leak::Unreadable, why: format!("cannot be looked at: {err}") }),
                    }
                } else if !kind.is_file() {
                    w.out.push(Unclosed { path: rel, leak: Leak::NotRegular, why: crate::lab::kind_of(&kind).into() });
                } else if compiled_name(&name) {
                    w.out.push(Unclosed { path: rel, leak: Leak::CompiledPython, why: "compiled Python".into() });
                } else if fingerprint::in_fingerprint(&rel, w.source) || (!inside_skipped && name == ".DS_Store") {
                } else if inside_skipped {
                    w.out.push(Unclosed { path: rel, leak: Leak::LeftOut, why: "inside a folder the fingerprint skips".into() });
                } else if rel.starts_with("bin/") {
                    if !w.programs.iter().any(|p| rel == format!("bin/{p}")) && !apple_double_beside_program(&path, &rel, w.programs, w.manifest) {
                        w.out.push(Unclosed { path: rel, leak: Leak::LeftOut, why: "in bin/, which in a package built from source holds only the programs it names".into() });
                    }
                } else if fingerprint::python_loadable(&rel) {
                    w.out.push(Unclosed { path: rel, leak: Leak::LeftOut, why: "a file made for Python to load, in build output the fingerprint leaves out".into() });
                }
            }
        }
        let dev = fs::metadata(&self.dir).map(|m| device(&m)).with_context(|| format!("cannot read {}", self.dir.display()))?;
        let programs = self.built_programs();
        let mut w = Walk { base: &self.dir, source: self.is_source_package(), programs: &programs, manifest: &self.manifest, dev, out: vec![] };
        walk(&mut w, &self.dir, false);
        let mut found = w.out;
        for entry in self.manifest["hash_files"].as_array().into_iter().flatten().filter_map(Value::as_str) {
            let file = PathBuf::from(self.expand(entry));
            // Inside the folder by what the manifest says (`{dir}/...` with no `..`): the walk
            // above has looked at it already; only its kind is checked here.
            let inside = entry.strip_prefix("{dir}/").is_some_and(|r| !r.split('/').any(|p| p == ".." || p.is_empty()));
            let shown = entry.strip_prefix("{dir}/").unwrap_or(entry).to_string();
            match fs::symlink_metadata(&file) {
                Ok(m) if inside && m.is_dir() => found.push(Unclosed { path: shown.clone(), leak: Leak::NotRegular, why: "a folder, named in hash_files".into() }),
                _ if inside => {}
                Ok(m) if m.file_type().is_symlink() => {
                    let why = link_why(&file, file.file_name().and_then(|n| n.to_str()).unwrap_or(""));
                    found.push(Unclosed { path: shown.clone(), leak: Leak::Link, why: format!("{why}, named in hash_files") });
                }
                Ok(m) if !m.is_file() => found.push(Unclosed { path: shown.clone(), leak: Leak::NotRegular, why: format!("{}, named in hash_files", crate::lab::kind_of(&m.file_type())) }),
                Ok(_) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => found.push(Unclosed { path: shown.clone(), leak: Leak::Unreadable, why: format!("cannot be looked at: {e}") }),
            }
            // Any `.so` counts here too: Python imports `x.so` as `x` (decision 4 allows a plain
            // `.so` only in a source package's own `target/`).
            if !inside && (fingerprint::python_loadable(entry) || entry.to_ascii_lowercase().ends_with(".so")) {
                found.push(Unclosed { path: entry.to_string(), leak: Leak::PythonOutside, why: "a file made for Python, outside the instrument's own folder".into() });
            }
        }
        Ok(found)
    }

    /// [`Instrument::closure`] as a refusal a person can act on: the files, why, and the fix.
    fn refuse(&self, found: &[Unclosed]) -> Result<()> {
        let Some(first) = Leak::ORDER.into_iter().find(|l| found.iter().any(|u| u.leak == *l)) else { return Ok(()) };
        Err(crate::refusal::Refusal::new(first.reason(), &self.name, unclosed_message(&self.name, found)))
    }

    /// `{dir}` is the instrument's folder; `{bench_bin}` the folder holding the bench binary,
    /// where the workspace's compiled instruments land, or `$BENCH_BIN_DIR` when set (a kernel
    /// built elsewhere using, or checking, the workspace's compiled instruments).
    /// One pass over the manifest's text: a path put in for a placeholder is never read again, so
    /// a folder whose own name holds `{bench_bin}` (or `{dir}`) stays that folder.
    pub fn expand(&self, s: &str) -> String {
        let bin = crate::setting("BIN_DIR").filter(|d| !d.is_empty()).unwrap_or_else(|| std::env::current_exe().ok().and_then(|p| p.parent().map(|d| d.to_string_lossy().to_string())).unwrap_or_default());
        expand_once(s, &[("{dir}", &self.dir.to_string_lossy()), ("{bench_bin}", &bin)])
    }

    pub fn command(&self) -> Vec<String> {
        self.manifest["command"].as_array().unwrap().iter().map(|s| self.expand(s.as_str().unwrap())).collect()
    }

    pub fn properties(&self) -> Map<String, Value> {
        self.manifest["inputs"]["properties"].as_object().cloned().unwrap_or_default()
    }

    /// Inputs whose schema says `"format": "bench-file"`: a reference `@<run>/<file>` to a file
    /// an earlier run produced.
    pub fn file_inputs(&self) -> Vec<String> {
        self.properties()
            .iter()
            .filter(|(_, s)| s["format"] == "bench-file")
            .map(|(k, _)| k.clone())
            .collect()
    }

    /// The schema MCP clients see: the manifest's, with units folded into descriptions.
    pub fn mcp_schema(&self) -> Value {
        let mut schema = self.manifest["inputs"].clone();
        if let Some(props) = schema["properties"].as_object_mut() {
            for (_, p) in props.iter_mut() {
                let unit = p["unit"].as_str().map(str::to_string);
                let mut desc = p["description"].as_str().unwrap_or("").to_string();
                if let Some(u) = unit {
                    desc = format!("{desc} [unit: {u}]");
                } else if let Some(f) = p["unit_from"].as_str() {
                    desc = format!("{desc} [unit: the value of input {f}]");
                }
                strip_unit_keys(p, true);
                if p["format"] == "bench-file" {
                    desc = format!("{desc} Pass a file from an earlier run as \"@<run id>/<file name>\".");
                }
                if let Some(o) = p.as_object_mut() {
                    o.remove("unit");
                    o.remove("format");
                    o.insert("description".into(), json!(desc.trim()));
                }
            }
        }
        schema
    }

    /// Checks inputs against the manifest schema and fills defaults. Every error names the input,
    /// what was wrong and what is allowed, so the caller can fix the call without reading code.
    pub fn validate(&self, inputs: &Value) -> std::result::Result<Value, Vec<String>> {
        let props = self.properties();
        let Some(given) = inputs.as_object() else {
            return Err(vec!["inputs must be a JSON object".into()]);
        };
        let mut errors = vec![];
        let mut out = Map::new();
        for k in given.keys() {
            if !props.contains_key(k) {
                let allowed: Vec<_> = props.keys().cloned().collect();
                errors.push(format!("unknown input '{k}'; allowed: {}", allowed.join(", ")));
            }
        }
        let required: Vec<String> = self.manifest["inputs"]["required"]
            .as_array()
            .map(|a| a.iter().filter_map(|v| v.as_str().map(String::from)).collect())
            .unwrap_or_default();
        for (k, schema) in &props {
            let unit = schema["unit"].as_str().map(|u| format!(" {u}")).unwrap_or_default();
            let v = match given.get(k).or(schema.get("default")) {
                Some(v) => v.clone(),
                None => {
                    if required.contains(k) {
                        errors.push(format!("missing required input '{k}'"));
                    }
                    continue;
                }
            };
            let v = match schema["type"].as_str() {
                Some("number") if v.is_number() => v,
                Some("integer") if v.is_i64() => v,
                Some("integer") if v.as_f64().is_some_and(|f| f.fract() == 0.0) => json!(v.as_f64().unwrap() as i64),
                Some("string") if v.is_string() => v,
                Some("boolean") if v.is_boolean() => v,
                Some("array") if v.is_array() => v,
                Some("object") if v.is_object() => v,
                None => v,
                Some(t) => {
                    errors.push(format!("input '{k}' must be a {t}, got {v}"));
                    continue;
                }
            };
            if let (Some(x), Some(min)) = (v.as_f64(), schema["minimum"].as_f64()) {
                if x < min {
                    errors.push(format!("input '{k}' must be at least {min}{unit}, got {x}{unit}"));
                }
            }
            if let (Some(x), Some(max)) = (v.as_f64(), schema["maximum"].as_f64()) {
                if x > max {
                    errors.push(format!("input '{k}' must be at most {max}{unit}, got {x}{unit}"));
                }
            }
            if let Some(allowed) = schema["enum"].as_array() {
                if !allowed.contains(&v) {
                    let list: Vec<String> = allowed.iter().map(|a| a.to_string()).collect();
                    errors.push(format!("input '{k}' must be one of {}, got {v}", list.join(", ")));
                }
            }
            out.insert(k.clone(), v);
        }
        if errors.is_empty() {
            Ok(Value::Object(out))
        } else {
            Err(errors)
        }
    }
}

/// What keeps an instrument folder from being closed (issue #42).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Leak {
    /// Compiled Python, in any spelling: Python can run it in place of the source.
    CompiledPython,
    /// A symbolic link: a script started through one imports from beside its target.
    Link,
    /// A named pipe, a socket, a device, a mount point: each reader can get different bytes.
    NotRegular,
    /// A folder that cannot be listed: Python can still open a file in it by name.
    Unreadable,
    /// A file made for Python named in `hash_files` outside the instrument's folder.
    PythonOutside,
    /// Any other file the fingerprint leaves out where a program could load it.
    LeftOut,
}

impl Leak {
    /// The order the message names them in, and the first one present is the refusal's reason.
    pub const ORDER: [Leak; 6] = [Leak::NotRegular, Leak::Link, Leak::Unreadable, Leak::PythonOutside, Leak::CompiledPython, Leak::LeftOut];

    pub fn reason(self) -> crate::refusal::Reason {
        use crate::refusal::Reason;
        match self {
            Leak::CompiledPython => Reason::CompiledPython,
            Leak::Link => Reason::SymbolicLink,
            Leak::NotRegular => Reason::NotRegularFile,
            Leak::Unreadable => Reason::UnreadableFolder,
            Leak::PythonOutside => Reason::PythonOutsideFolder,
            Leak::LeftOut => Reason::UnfingerprintedFile,
        }
    }
}

/// One path that keeps an instrument folder from being closed, shown relative to the folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unclosed {
    pub path: String,
    pub leak: Leak,
    pub why: String,
}

/// The first three and how many there are in all.
fn some(items: &[String]) -> String {
    let more = if items.len() > 3 { format!(" and {} more", items.len() - 3) } else { String::new() };
    format!("{}{more}", items.iter().take(3).cloned().collect::<Vec<_>>().join(", "))
}

/// Folders that hold a whole environment or a repository, which do not belong in an instrument's
/// folder (they are full of links and caches the fingerprint cannot vouch for).
const NOT_HERE: &[(&str, &str)] = &[
    (".venv", "a Python environment"), ("venv", "a Python environment"), ("env", "a Python environment"), (".tox", "a test environment"),
    ("node_modules", "JavaScript packages"), (".git", "a git repository"), (".hg", "a Mercurial repository"),
    (".mypy_cache", "a tool's cache"), (".pytest_cache", "a tool's cache"), (".ruff_cache", "a tool's cache"),
];

/// The refusal's text, one plain paragraph per kind: which files, why, and what to do.
pub fn unclosed_message(name: &str, found: &[Unclosed]) -> String {
    unclosed_message_for(name, found, "be admitted or run")
}

/// [`unclosed_message`] for another action (`"be submitted"`).
pub fn unclosed_message_for(name: &str, found: &[Unclosed], what: &str) -> String {
    let mut out = vec![];
    // A whole environment or repository inside the folder: one sentence for it, not its contents.
    let mut rest: Vec<&Unclosed> = vec![];
    let mut envs: Vec<String> = vec![];
    for u in found {
        match NOT_HERE.iter().find(|(d, _)| u.path.split('/').next() == Some(*d)) {
            Some((d, kind)) => {
                let s = format!("{d}/ ({kind})");
                if !envs.contains(&s) {
                    envs.push(s);
                }
            }
            None => rest.push(u),
        }
    }
    if !envs.is_empty() {
        out.push(format!(
            "{name}'s folder holds {}: such a folder is full of links, caches and files the fingerprint cannot vouch for, and does not belong in an instrument's folder. Move it out of the instrument's folder; {name} cannot {what} while it is there.",
            envs.join(", ")
        ));
    }
    let of = |l: Leak| rest.iter().filter(|u| u.leak == l).copied().collect::<Vec<_>>();
    let list = |v: &[&Unclosed]| some(&v.iter().map(|u| format!("{} ({})", u.path, u.why)).collect::<Vec<_>>());
    let paths = |v: &[&Unclosed]| some(&v.iter().map(|u| u.path.clone()).collect::<Vec<_>>());
    for leak in Leak::ORDER {
        let v = of(leak);
        if v.is_empty() {
            continue;
        }
        let n = v.len();
        out.push(match leak {
            Leak::NotRegular => format!(
                "{name}'s folder has something that is not a regular file or a folder ({n} in all): {}. A program reading it can be handed bytes other than the ones the fingerprint read, so {name} cannot {what} while it is there. Remove it, and put the file itself in its place.",
                list(&v)
            ),
            Leak::Link => format!(
                "{name}'s folder has a symbolic link ({n} in all): {}. The fingerprint reads the file a link points to, but a program started through a link looks for its other files beside the link's target, so {name} cannot {what} while there is one. Delete it, or replace it with a copy of the file or folder it points to.",
                list(&v)
            ),
            Leak::Unreadable => format!(
                "{name}'s folder has a folder the kernel cannot list ({n} in all): {}. A program can still open a file inside it by name, and the fingerprint cannot see what is there, so {name} cannot {what} while it is so. Make it readable, or remove it.",
                list(&v)
            ),
            Leak::PythonOutside => format!(
                "{name}'s instrument.json names a file made for Python outside its own folder ({n} in all): {}. Python decides what to import from a folder by everything else in it, and the fingerprint cannot cover a folder the instrument shares, so {name} cannot {what} while it names one. Copy the module into the instrument's own folder and name it there.",
                paths(&v)
            ),
            Leak::CompiledPython => format!(
                "{name} has compiled Python where Python would load it ({n} in all): {}. Python can run such a file in place of the source a reviewer reads, so {name} cannot {what} while any is there. Delete them (an empty __pycache__ folder may stay). They are left behind when the instrument's Python is run by hand; PYTHONDONTWRITEBYTECODE=1 or python3 -B stops that.",
                paths(&v)
            ),
            Leak::LeftOut => format!(
                "{name} has files its fingerprint does not cover where a program could load them ({n} in all): {}. {name} cannot {what} while they are there: delete them, or move them out of that folder.",
                list(&v)
            ),
        });
    }
    out.join(" ")
}

/// The refusal code (`"compiled_python"`, `"symbolic_link"`, `"not_a_regular_file"`,
/// `"unreadable_folder"`, `"python_outside_folder"`, `"unfingerprinted_file"`) of an error that is a
/// closed-folder refusal; `None` for any other error.
pub fn unclosed_code(e: &anyhow::Error) -> Option<&'static str> {
    crate::refusal::Refusal::of(e).and_then(|r| r.reason.unclosed_code())
}

/// Removes the unit keywords (`unit`, `units`, `unit_from`: the kernel's, not JSON schema's) from
/// a schema node and the nodes under it (`properties`, `items`), never from property names.
fn strip_unit_keys(node: &mut Value, keep_top: bool) {
    if let Some(o) = node.as_object_mut() {
        if !keep_top {
            o.remove("unit");
        }
        o.remove("units");
        o.remove("unit_from");
        if let Some(props) = o.get_mut("properties").and_then(Value::as_object_mut) {
            for (_, p) in props.iter_mut() {
                strip_unit_keys(p, false);
            }
        }
        if let Some(items) = o.get_mut("items") {
            strip_unit_keys(items, false);
        }
    }
}

/// Every instrument folder under `dir`, loaded fresh. Folders without a manifest are skipped.
pub fn scan(dir: &Path) -> (Vec<Instrument>, Vec<Broken>) {
    let mut good = vec![];
    let mut bad = vec![];
    let Ok(entries) = fs::read_dir(dir) else { return (good, bad) };
    let mut dirs: Vec<PathBuf> = entries.filter_map(|e| e.ok().map(|e| e.path())).filter(|p| p.join("instrument.json").exists()).collect();
    dirs.sort();
    for d in dirs {
        match Instrument::load(&d) {
            Ok(i) if good.iter().any(|g: &Instrument| g.name == i.name) => bad.push(Broken {
                folder: d.file_name().unwrap().to_string_lossy().into(),
                error: format!("a second instrument is called {}", i.name),
            }),
            Ok(i) => good.push(i),
            Err(e) => bad.push(Broken { folder: d.file_name().unwrap().to_string_lossy().into(), error: format!("{e:#}") }),
        }
    }
    (good, bad)
}

pub fn find(dir: &Path, name: &str) -> Result<Instrument> {
    let (good, bad) = scan(dir);
    if let Some(i) = good.into_iter().find(|i| i.name == name) {
        return Ok(i);
    }
    if let Some(b) = bad.iter().find(|b| b.folder == name) {
        return Err(crate::refusal::Refusal::new(crate::refusal::Reason::BrokenInstrument, name, format!("instrument folder {} is broken: {}", b.folder, b.error)));
    }
    Err(crate::refusal::Refusal::new(crate::refusal::Reason::UnknownInstrument, name, format!("no instrument called {name}; invntr_instruments lists them")))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(dir: &Path, version: &str, body: &str) {
        let m = json!({"name": "beam", "version": version, "summary": format!("beam {version}"), "command": ["python3", "{dir}/run.py"], "inputs": {"type": "object", "properties": {}}});
        // Replaced by rename, as a person or an installer swaps a folder's files.
        for (name, text) in [("instrument.json", m.to_string()), ("run.py", body.to_string())] {
            fs::write(dir.join(format!("{name}.new")), text).unwrap();
            fs::rename(dir.join(format!("{name}.new")), dir.join(name)).unwrap();
        }
    }

    /// Third review, finding 1: `{dir}` was replaced first and `{bench_bin}` then replaced in the
    /// result, so a folder renamed `pendulum{bench_bin}` ran `pendulum<kernel's folder>/run.py`, a
    /// planted file its fingerprint never saw. Placeholders are now read from the manifest's text
    /// only; a path put in for one is never expanded again.
    #[test]
    fn a_placeholder_in_the_folder_s_own_name_is_not_expanded() {
        assert_eq!(expand_once("{dir}/a {bench_bin}/b", &[("{dir}", "/x/p{bench_bin}"), ("{bench_bin}", "/k")]), "/x/p{bench_bin}/a /k/b");
        assert_eq!(expand_once("{bench_bin}/b {dir}", &[("{dir}", "/x"), ("{bench_bin}", "/k{dir}")]), "/k{dir}/b /x");
        assert_eq!(expand_once("é{dir}{di{dir}}", &[("{dir}", "D"), ("{bench_bin}", "B")]), "éD{diD}");
        assert_eq!(expand_once("", &[("{dir}", "D")]), "");

        let base = std::env::temp_dir().join(format!("invntr-expand-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        for folder in ["pendulum{bench_bin}", "pendulum{dir}", "p{dir}{bench_bin}q"] {
            let dir = base.join(folder);
            fs::create_dir_all(&dir).unwrap();
            let m = json!({"name": "pendulum", "version": "1", "command": ["python3", "{dir}/run.py", "{bench_bin}/x"],
                           "hash_files": ["{dir}/run.py"], "inputs": {"type": "object", "properties": {}}});
            fs::write(dir.join("instrument.json"), m.to_string()).unwrap();
            fs::write(dir.join("run.py"), "print(1)\n").unwrap();
            let inst = Instrument::load(&dir).unwrap();
            let cmd = inst.command();
            assert_eq!(cmd[1], format!("{}/run.py", dir.display()), "{folder}: the command runs the folder's own run.py");
            assert!(!cmd[2].contains('{') && cmd[2].ends_with("/x"), "{folder}: {{bench_bin}} is the kernel's folder: {}", cmd[2]);
            assert_eq!(inst.expand("{dir}/run.py"), cmd[1], "{folder}: hash_files resolve the same way");
        }
        fs::remove_dir_all(&base).unwrap();
    }

    /// A sweep loads its instrument once. When the files become another version while it runs,
    /// the fingerprint taken for a member says the version of the files it hashed, not the one
    /// loaded at the start (a member was recorded as 1.0.0 with the 1.0.1 files' fingerprint).
    #[test]
    fn the_fingerprint_states_the_version_of_the_files_it_hashed() {
        let dir = std::env::temp_dir().join(format!("invntr-fingerprint-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        write(&dir, "1.0.0", "print(1)\n");
        let loaded = Instrument::load(&dir).unwrap();
        let first = loaded.fingerprint().unwrap();
        assert_eq!((first.version.as_str(), first.hash.as_str()), ("1.0.0", loaded.hash().unwrap().as_str()));

        write(&dir, "1.0.1", "print(2)  # the new version\n");
        let fresh = Instrument::load(&dir).unwrap();
        let now = loaded.fingerprint().unwrap();
        assert_eq!(loaded.version(), "1.0.0", "the loaded manifest is still the old one");
        assert_eq!(now.hash, fresh.hash().unwrap(), "the same fingerprint as the new files loaded afresh");
        assert_ne!(now.hash, first.hash);
        assert_eq!(now.version, "1.0.1", "the version of the files hashed, not of the manifest loaded");

        // Files with no manifest state no version.
        fs::remove_file(dir.join("instrument.json")).unwrap();
        assert_eq!(loaded.fingerprint().unwrap().version, "0");
        let _ = fs::remove_dir_all(&dir);
    }

    fn tree(dir: &Path, files: &[&str]) {
        for f in files {
            fs::create_dir_all(dir.join(f).parent().unwrap()).unwrap();
            fs::write(dir.join(f), format!("bytes of {f}")).unwrap();
        }
    }

    /// Issue #42: the refusal and the hash cannot drift. In a folder with every awkward name, a
    /// change to a file's bytes moves the fingerprint exactly when `in_fingerprint` says the file is
    /// in it; for a script package and for a package built from source. The hash itself is the
    /// unchanged `lab::tree_hash_with`.
    #[test]
    fn the_fingerprint_moves_exactly_for_the_files_in_fingerprint_names() {
        use invntr_registry_core::fingerprint::in_fingerprint;
        let names = ["run.py", "a/b.txt", ".DS_Store", "a/.DS_Store", "sub/.DS_Store/inner.txt", "__pycache__/x.cpython-313.pyc", "__pycache__/notes.py",
            "up/__PYCACHE__/y.cpython-313.PYC", "helper2.PYC", "helper.pyc", "x.pyc/notes.txt", "deep/__pycache__/m.py", "lib.zip", "bin/prog", "bin/run.py", "target/release/x", "target/x.pyo"];
        for source in [false, true] {
            let dir = std::env::temp_dir().join(format!("invntr-flip-{source}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            write(&dir, "1.0.0", "print(1)\n");
            tree(&dir, &names);
            if source {
                fs::write(dir.join("Cargo.toml"), "[package]\nname = \"x\"\n").unwrap();
                let m = json!({"name": "beam", "version": "1", "command": ["{dir}/bin/prog"], "hash_files": ["{dir}/bin/prog"], "inputs": {"type": "object"}});
                fs::write(dir.join("instrument.json"), m.to_string()).unwrap();
            }
            let inst = Instrument::load(&dir).unwrap();
            for f in names {
                if source && f == "bin/prog" {
                    continue; // the built program, hashed apart (with_built)
                }
                let before = inst.fingerprint_of_files().unwrap().hash;
                fs::write(dir.join(f), format!("other bytes of {f}")).unwrap();
                let moved = inst.fingerprint_of_files().unwrap().hash != before;
                assert_eq!(moved, in_fingerprint(f, source), "source package {source}: {f}");
            }
            let _ = fs::remove_dir_all(&dir);
        }
    }

    fn closure_of(inst: &Instrument) -> Vec<(String, Leak)> {
        inst.closure().unwrap().into_iter().map(|u| (u.path, u.leak)).collect()
    }

    /// Issue #42: what a closed folder may hold, and what keeps one from being closed, in any case;
    /// the refusal is typed and names the files; an unbuilt instrument says so first.
    #[test]
    fn a_folder_is_closed_only_when_every_file_is_fingerprinted_or_known_to_do_nothing() {
        use crate::refusal::{Reason, Refusal};
        let dir = std::env::temp_dir().join(format!("invntr-closure-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("pkg/__pycache__")).unwrap();
        write(&dir, "1.0.0", "print(1)\n");
        tree(&dir, &[".DS_Store", "pkg/.DS_Store", "data/table.csv"]);
        let inst = Instrument::load(&dir).unwrap();
        let clean = inst.hash().unwrap();
        assert!(inst.closure().unwrap().is_empty(), "a .DS_Store file and an empty __pycache__ folder are fine");
        for (planted, leak) in [
            ("helper.pyc", Leak::CompiledPython),
            ("__pycache__/helper.cpython-313.PYC", Leak::CompiledPython),
            ("__PYCACHE__/helper.cpython-313.PYC", Leak::CompiledPython),
            ("helper.PYC", Leak::CompiledPython),
            ("x.pyc/notes.txt", Leak::LeftOut),
            ("pkg/__pycache__/notes.txt", Leak::LeftOut),
            ("pkg/__pycache__/helper.py", Leak::LeftOut),
            ("sub/.DS_Store/helper.py", Leak::LeftOut),
            ("sub/.DS_Store/run.py", Leak::LeftOut),
        ] {
            tree(&dir, &[planted]);
            assert_eq!(closure_of(&inst), vec![(planted.to_string(), leak)], "{planted}");
            let e = inst.hash().unwrap_err();
            assert_eq!(Refusal::of(&e).map(|r| (r.reason, r.subject.as_str())), Some((leak.reason(), "beam")), "{planted}");
            assert!(format!("{e:#}").contains(planted) && format!("{e:#}").contains("cannot be admitted or run"), "{e:#}");
            if !invntr_registry_core::fingerprint::in_fingerprint(planted, false) {
                assert_eq!(inst.fingerprint_of_files().unwrap().hash, clean, "{planted}: left out, so the fingerprint itself does not move");
            }
            let top = dir.join(planted.split('/').next().unwrap());
            if planted.contains('/') && !planted.starts_with("pkg/") { fs::remove_dir_all(top).unwrap() } else { fs::remove_file(dir.join(planted)).unwrap() }
        }
        assert_eq!(inst.hash().unwrap(), clean);
        // Links, to a file or a folder, wherever they point.
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink("run.py", dir.join("again.py")).unwrap();
            std::os::unix::fs::symlink("data", dir.join("data2")).unwrap();
            assert_eq!(closure_of(&inst), vec![("again.py".to_string(), Leak::Link), ("data2".to_string(), Leak::Link)]);
            let e = inst.hash().unwrap_err();
            assert_eq!(Refusal::of(&e).map(|r| r.reason), Some(Reason::SymbolicLink));
            assert!(format!("{e:#}").contains("symbolic link") && format!("{e:#}").contains("replace it with a copy"), "{e:#}");
            fs::remove_file(dir.join("again.py")).unwrap();
            fs::remove_file(dir.join("data2")).unwrap();
        }

        // Not a regular file or a folder (PR 43 second review, finding 1): a named pipe, a socket.
        // The closure only lists the folder, so a pipe with no writer cannot make it wait.
        #[cfg(unix)]
        {
            let fifo = dir.join("data/feed.csv");
            assert!(std::process::Command::new("mkfifo").arg(&fifo).status().unwrap().success());
            let sock = std::os::unix::net::UnixListener::bind(dir.join("data/s")).unwrap();
            assert_eq!(closure_of(&inst), vec![("data/feed.csv".to_string(), Leak::NotRegular), ("data/s".to_string(), Leak::NotRegular)]);
            let e = format!("{:#}", inst.hash().unwrap_err());
            assert!(e.contains("data/feed.csv (a named pipe)") && e.contains("data/s (a socket)") && e.contains("put the file itself in its place"), "{e}");
            assert!(inst.fingerprint_of_files().is_err(), "the hash itself refuses a pipe or a socket (and does not wait on the pipe)");
            drop(sock);
            fs::remove_file(&fifo).unwrap();
            fs::remove_file(dir.join("data/s")).unwrap();
        }
        // A folder the kernel cannot list (finding 3): refused, naming it and the error.
        #[cfg(unix)]
        if unsafe { libc::geteuid() } != 0 {
            use std::os::unix::fs::PermissionsExt;
            fs::create_dir_all(dir.join("hidden")).unwrap();
            fs::set_permissions(dir.join("hidden"), fs::Permissions::from_mode(0o311)).unwrap();
            let found = inst.closure().unwrap();
            fs::set_permissions(dir.join("hidden"), fs::Permissions::from_mode(0o755)).unwrap();
            assert_eq!(found.iter().map(|u| (u.path.as_str(), u.leak)).collect::<Vec<_>>(), vec![("hidden", Leak::Unreadable)]);
            assert!(found[0].why.contains("cannot be listed") && found[0].why.contains("ermission denied"), "{:?}", found[0]);
            fs::remove_dir_all(dir.join("hidden")).unwrap();
        }
        // Links nobody made on purpose (finding 6): the message says what each one is and what to do.
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink("someone@host.12345:1700000000", dir.join(".#run.py")).unwrap();
            std::os::unix::fs::symlink("gone.py", dir.join("old.py")).unwrap();
            let e = format!("{:#}", inst.hash().unwrap_err());
            assert!(e.contains(".#run.py (an editor's lock file") && e.contains("goes away when the file is saved or closed") && e.contains("old.py (a dangling link: it points at nothing; delete it)"), "{e}");
            fs::remove_file(dir.join(".#run.py")).unwrap();
            fs::remove_file(dir.join("old.py")).unwrap();
            for (env, kind) in [(".venv", "a Python environment"), ("node_modules", "JavaScript packages")] {
                fs::create_dir_all(dir.join(env).join("bin")).unwrap();
                std::os::unix::fs::symlink("/usr/bin/true", dir.join(env).join("bin/tool")).unwrap();
                let e = format!("{:#}", inst.hash().unwrap_err());
                assert!(e.contains(&format!("holds {env}/ ({kind})")) && e.contains("Move it out of the instrument's folder") && !e.contains("replace it with a copy"), "{e}");
                fs::remove_dir_all(dir.join(env)).unwrap();
            }
        }
        // A name that is not valid UTF-8 (Linux; macOS disks refuse such names).
        #[cfg(target_os = "linux")]
        {
            use std::os::unix::ffi::OsStrExt;
            let bad = dir.join(std::ffi::OsStr::from_bytes(b"x\xff.py"));
            fs::write(&bad, "K = 99\n").unwrap();
            assert_eq!(inst.closure().unwrap().into_iter().map(|u| u.leak).collect::<Vec<_>>(), vec![Leak::LeftOut]);
            fs::remove_file(&bad).unwrap();
        }
        assert_eq!(inst.hash().unwrap(), clean);

        // A package built from source: build output may hold anything but files made for Python;
        // an unbuilt one says it is not built first, as before.
        fs::write(dir.join("Cargo.toml"), "[package]\nname = \"x\"\n").unwrap();
        let m = json!({"name": "beam", "version": "1", "command": ["{dir}/bin/x"], "hash_files": ["{dir}/bin/x"], "inputs": {"type": "object"}});
        fs::write(dir.join("instrument.json"), m.to_string()).unwrap();
        tree(&dir, &["src/plugin.pyc"]);
        let src = Instrument::load(&dir).unwrap();
        let unbuilt = src.hash().unwrap_err();
        assert!(Refusal::of(&unbuilt).is_none() && format!("{unbuilt:#}").contains("is not built yet"), "{unbuilt:#}");
        fs::remove_file(dir.join("src/plugin.pyc")).unwrap();
        tree(&dir, &["bin/x", "bin/.DS_Store", "target/release/deps/libserde_derive-1a.so", "target/release/deps/libm.rlib", "target/release/.fingerprint/a/b.json"]);
        assert!(src.closure().unwrap().is_empty() && src.hash().is_ok(), "{:?}", src.closure());
        tree(&dir, &["bin/run.py", "bin/x.d", "target/m.cpython-313-darwin.so", "target/x.PTH", "target/release/x.pyc"]);
        assert_eq!(closure_of(&src), vec![
            ("bin/run.py".to_string(), Leak::LeftOut), ("bin/x.d".to_string(), Leak::LeftOut), ("target/m.cpython-313-darwin.so".to_string(), Leak::LeftOut),
            ("target/release/x.pyc".to_string(), Leak::CompiledPython), ("target/x.PTH".to_string(), Leak::LeftOut)]);
        let _ = fs::remove_dir_all(&dir);
    }

    /// PR 43 third review, finding 2: on an exFAT disk the Mac writes `bin/._<program>` (an
    /// AppleDouble file holding the program's attributes) beside the program the kernel builds, and
    /// beside every file `cp -R` copies there. In `bin/` only, that file is let through when the
    /// program it is named for is named and beside it, it is a regular file, and it starts with the
    /// AppleDouble header. Anything else stays refused; the fingerprint does not change.
    #[test]
    fn an_apple_double_file_beside_a_named_program_is_let_through_and_nothing_else() {
        let dir = std::env::temp_dir().join(format!("invntr-appledouble-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("bin")).unwrap();
        fs::write(dir.join("Cargo.toml"), "[package]\nname = \"x\"\n").unwrap();
        let m = json!({"name": "beam", "version": "1", "command": ["{dir}/bin/x"], "hash_files": ["{dir}/bin/x"], "inputs": {"type": "object"}});
        fs::write(dir.join("instrument.json"), m.to_string()).unwrap();
        fs::write(dir.join("bin/x"), "the program").unwrap();
        let inst = Instrument::load(&dir).unwrap();
        let clean = inst.hash().unwrap();
        let mut header = APPLE_DOUBLE.to_vec();
        header.extend_from_slice(b"Mac OS X        \0\x02 and the attributes");

        // Allowed: ._x, AppleDouble, beside the named program x. The fingerprint does not move.
        fs::write(dir.join("bin/._x"), &header).unwrap();
        assert!(inst.closure().unwrap().is_empty(), "{:?}", closure_of(&inst));
        assert_eq!(inst.hash().unwrap(), clean);

        // Refused: no named program beside it (._fake, ._y), or one level down.
        for f in ["bin/._fake", "bin/._y", "bin/sub/._x"] {
            fs::create_dir_all(dir.join(f).parent().unwrap()).unwrap();
            fs::write(dir.join(f), &header).unwrap();
            assert_eq!(closure_of(&inst), vec![(f.to_string(), Leak::LeftOut)], "{f}");
            fs::remove_file(dir.join(f)).unwrap();
        }
        fs::remove_dir(dir.join("bin/sub")).unwrap();

        // Refused: ._x without the header (another version, the magic alone, too short, other bytes).
        for bytes in [&[0x00, 0x05, 0x16, 0x07, 0x00, 0x01, 0x00, 0x00][..], &APPLE_DOUBLE[..4], b"#!/bin/sh\necho 4242\n"] {
            fs::write(dir.join("bin/._x"), bytes).unwrap();
            assert_eq!(closure_of(&inst), vec![("bin/._x".to_string(), Leak::LeftOut)], "{bytes:?}");
        }

        // Refused: ._x a link to a file with the header, or a named pipe.
        // Only a command that starts a named program directly gets the file let through. One that
        // starts an interpreter or a shell does not, whether it names the file (the fourth review
        // ran a zip archive behind the header this way) or could reach it by a pattern.
        fs::write(dir.join("bin/._x"), &header).unwrap();
        for (command, hash_files) in [
            (json!(["python3", "{dir}/bin/._x"]), json!(["{dir}/bin/x"])),
            (json!(["sh", "-c", "python3 \"$0\"/bin/.*x", "{dir}"]), json!(["{dir}/bin/x"])),
            (json!(["{dir}/run.sh"]), json!(["{dir}/bin/x"])),
        ] {
            let m = json!({"name": "beam", "version": "1", "command": command, "hash_files": hash_files, "inputs": {"type": "object"}});
            fs::write(dir.join("instrument.json"), m.to_string()).unwrap();
            let named = Instrument::load(&dir).unwrap();
            assert_eq!(closure_of(&named), vec![("bin/._x".to_string(), Leak::LeftOut)], "{m}");
        }
        fs::write(dir.join("instrument.json"), m.to_string()).unwrap();

        fs::remove_file(dir.join("bin/._x")).unwrap();
        fs::write(dir.join("header"), &header).unwrap();
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(dir.join("header"), dir.join("bin/._x")).unwrap();
            assert_eq!(closure_of(&inst), vec![("bin/._x".to_string(), Leak::Link)]);
            fs::remove_file(dir.join("bin/._x")).unwrap();
            let fifo = std::ffi::CString::new(dir.join("bin/._x").to_string_lossy().as_bytes()).unwrap();
            assert_eq!(unsafe { libc::mkfifo(fifo.as_ptr(), 0o644) }, 0);
            assert_eq!(closure_of(&inst), vec![("bin/._x".to_string(), Leak::NotRegular)]);
        }
        let _ = fs::remove_dir_all(&dir);
    }

    /// Issue #42 (PR 43 second review, findings 2, 3 and 5): a file made for Python named in
    /// `hash_files` outside the folder is refused, whatever is beside it: Python decides what to
    /// import from a folder by everything else in it, which the fingerprint cannot cover. A program
    /// or a data file outside stays allowed; a named entry that is a link or a pipe is refused.
    #[test]
    fn a_python_file_named_outside_the_folder_is_refused() {
        use crate::refusal::{Reason, Refusal};
        let base = std::env::temp_dir().join(format!("invntr-outside-py-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let (dir, lib) = (base.join("instruments/pl"), base.join("instruments/_lib"));
        fs::create_dir_all(&dir).unwrap();
        tree(&lib, &["shared.py", "table.csv", "prog", "pkg/mod.py"]);
        fs::write(dir.join("run.py"), "print(1)\\n").unwrap();
        let with = |hash_files: Value| {
            let m = json!({"name": "pl", "version": "1", "command": ["python3", "{dir}/run.py"], "hash_files": hash_files, "inputs": {"type": "object"}});
            fs::write(dir.join("instrument.json"), m.to_string()).unwrap();
            Instrument::load(&dir).unwrap()
        };
        let ok = with(json!(["{dir}/../_lib/table.csv", "{dir}/../_lib/prog"]));
        assert!(ok.closure().unwrap().is_empty() && ok.hash().is_ok(), "a data file and a program outside stay allowed");
        for named in ["{dir}/../_lib/shared.py", "{dir}/../_lib/pkg/mod.py", "{dir}/../_lib/SHARED.PY", "{dir}/../_lib/lib.zip", "{dir}/../_lib/x.pth", "{dir}/../_lib/m.cpython-313-darwin.so", "{dir}/../_lib/fast.so", "{dir}/../_lib/m.abi3t.so"] {
            let leaf = named.rsplit('/').next().unwrap();
            if !lib.join(named.trim_start_matches("{dir}/../_lib/")).exists() {
                tree(&lib, &[named.trim_start_matches("{dir}/../_lib/")]);
            }
            let inst = with(json!([named]));
            assert_eq!(closure_of(&inst), vec![(named.to_string(), Leak::PythonOutside)], "{named}");
            let e = inst.hash().unwrap_err();
            assert_eq!(Refusal::of(&e).map(|r| r.reason), Some(Reason::PythonOutsideFolder), "{named}");
            let text = format!("{e:#}");
            assert!(text.contains(leaf) && text.contains("Copy the module into the instrument's own folder"), "{text}");
        }
        // The reviewer's routes beside a named shared file now meet the same refusal, whatever they plant.
        let inst = with(json!(["{dir}/../_lib/shared.py"]));
        tree(&lib, &["__pycache__/\\u{17f}hared.cpython-313.pyc", "pkg/__init__.py"]);
        assert_eq!(closure_of(&inst), vec![("{dir}/../_lib/shared.py".to_string(), Leak::PythonOutside)]);
        // A named entry outside that is a link, or a pipe, is refused before anything opens it.
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink("table.csv", lib.join("linked.csv")).unwrap();
            assert!(std::process::Command::new("mkfifo").arg(lib.join("feed.csv")).status().unwrap().success());
            let inst = with(json!(["{dir}/../_lib/linked.csv", "{dir}/../_lib/feed.csv"]));
            assert_eq!(closure_of(&inst), vec![("../_lib/linked.csv".to_string(), Leak::Link), ("../_lib/feed.csv".to_string(), Leak::NotRegular)]);
            assert_eq!(Refusal::of(&inst.hash().unwrap_err()).map(|r| r.reason), Some(Reason::NotRegularFile));
        }
        // A folder named in hash_files, inside the instrument: said as such, not "not built".
        fs::create_dir_all(dir.join("data")).unwrap();
        let inst = with(json!(["{dir}/data"]));
        assert_eq!(closure_of(&inst), vec![("data".to_string(), Leak::NotRegular)]);
        assert!(format!("{:#}", inst.hash().unwrap_err()).contains("data (a folder, named in hash_files)"));
        let _ = fs::remove_dir_all(&base);
    }
}
