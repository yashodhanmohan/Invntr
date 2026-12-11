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
    pub version: String,
}

fn version_of(manifest: &Value) -> String {
    manifest["version"].as_str().unwrap_or("0").to_string()
}

/// Each file's digest for a tree hash. With `seen`, the top-level `instrument.json` is read whole
/// (not through the digest cache) and its bytes kept, so its version is known for exactly the
/// bytes hashed.
fn manifest_digest(mut seen: Option<&mut Option<Vec<u8>>>) -> impl FnMut(&str, &Path) -> Result<String> + '_ {
    move |rel, path| match seen.as_deref_mut() {
        Some(slot) if rel == "instrument.json" => {
            let bytes = fs::read(path)?;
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
        let text = fs::read_to_string(&path).with_context(|| format!("cannot read {}", path.display()))?;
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
    pub fn source_hash(&self) -> Result<String> {
        self.source_hash_reading(None)
    }

    fn source_hash_reading(&self, seen: Option<&mut Option<Vec<u8>>>) -> Result<String> {
        if !self.is_source_package() {
            return self.hash_reading(seen);
        }
        use invntr_registry_core::cargo::{built_output, built_program};
        let mut digests = vec![];
        for f in self.manifest["hash_files"].as_array().into_iter().flatten() {
            let f = f.as_str().unwrap_or("");
            if built_program(f).is_none() {
                digests.push(crate::lab::sha256_file(Path::new(&self.expand(f)))?);
            }
        }
        Ok(invntr_registry_core::fingerprint::combine(tree_hash_with(&self.dir, |rel| !built_output(rel), manifest_digest(seen))?, &digests))
    }

    /// Hash of the folder plus every file in `hash_files` (compiled binaries the command runs),
    /// so a rebuilt binary revokes admission just like an edited script. For a package built from
    /// source: the source fingerprint plus the programs this machine built from it.
    pub fn hash(&self) -> Result<String> {
        self.hash_reading(None)
    }

    /// The fingerprint of the files now, and the version those same files state: the version is
    /// read from the very bytes of `instrument.json` that went into the hash. A sweep or a
    /// calibration loads its instrument once; when the files are replaced while it runs, each
    /// member records the version of the files it was fingerprinted with, never the one loaded
    /// at the start. Files with no readable manifest state no version: "0", as
    /// [`Instrument::version`] says for a manifest without one.
    pub fn fingerprint(&self) -> Result<Fingerprint> {
        let mut seen = None;
        let hash = self.hash_reading(Some(&mut seen))?;
        let version = seen.as_deref().and_then(|b| serde_json::from_slice::<Value>(b).ok()).map(|m| version_of(&m)).unwrap_or_else(|| "0".into());
        Ok(Fingerprint { hash, version })
    }

    /// [`Instrument::hash`]; with `seen`, `instrument.json` is read whole and its bytes kept there.
    fn hash_reading(&self, seen: Option<&mut Option<Vec<u8>>>) -> Result<String> {
        if self.is_source_package() {
            let mut built = vec![];
            for p in self.built_programs() {
                let path = self.dir.join("bin").join(&p);
                built.push(crate::lab::sha256_file(&path).with_context(|| format!("{} is not built yet: run invntr build {} (or invntr admit {}, which builds it first)", self.name, self.name, self.name))?);
            }
            return Ok(invntr_registry_core::fingerprint::with_built(self.source_hash_reading(seen)?, &built));
        }
        let mut digests = vec![];
        for f in self.manifest["hash_files"].as_array().into_iter().flatten() {
            let path = self.expand(f.as_str().unwrap_or(""));
            let fh = crate::lab::sha256_file(Path::new(&path)).with_context(|| format!("{} is not built: {path} is missing (run its install.sh or sh packs/install.sh)", self.name))?;
            digests.push(fh);
        }
        Ok(invntr_registry_core::fingerprint::combine(tree_hash_with(&self.dir, |_| true, manifest_digest(seen))?, &digests))
    }

    /// `{dir}` is the instrument's folder; `{bench_bin}` the folder holding the bench binary,
    /// where the workspace's compiled instruments land, or `$BENCH_BIN_DIR` when set (a kernel
    /// built elsewhere using, or checking, the workspace's compiled instruments).
    pub fn expand(&self, s: &str) -> String {
        let bin = crate::setting("BIN_DIR").filter(|d| !d.is_empty()).unwrap_or_else(|| std::env::current_exe().ok().and_then(|p| p.parent().map(|d| d.to_string_lossy().to_string())).unwrap_or_default());
        s.replace("{dir}", &self.dir.to_string_lossy()).replace("{bench_bin}", &bin)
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
}
