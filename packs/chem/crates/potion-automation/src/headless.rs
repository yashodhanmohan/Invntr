//! The headless backend: a [`Session`] plus file I/O under access rules and PNG renders.
//! Synchronous and UI-free; the MCP server, the RPC server and the CLI all drive it.

use std::path::Path;

use bench_potion_engine::DOCUMENT_EXT;
use bench_potion_engine::{Session, commands, file_cmds, inspect};
use serde_json::{Value, json};

use crate::workspace::{MAX_READ_BYTES, authorize_command};
use crate::{AutomationError, bad, render_png};
pub use crate::{Filesystem, Rendered};

pub struct Headless {
    pub session: Session,
    fs: Filesystem,
}

/// Read a file under `fs`'s access rules.
fn read_file(fs: &Filesystem, path: &str) -> Result<Vec<u8>, AutomationError> {
    match fs {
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

fn with_ext(path: &str, ext: &str) -> String {
    if Path::new(path).extension().is_some() { path.to_string() } else { format!("{path}.{ext}") }
}

impl Headless {
    pub fn new(session: Session, fs: Filesystem) -> Headless {
        Headless { session, fs }
    }

    fn trusted(&self) -> bool {
        matches!(self.fs, Filesystem::TrustedLocal)
    }

    fn read(&self, path: &str) -> Result<Vec<u8>, AutomationError> {
        read_file(&self.fs, path)
    }

    fn write(&self, path: &str, bytes: &[u8]) -> Result<(), AutomationError> {
        match &self.fs {
            Filesystem::Denied => Err(bad("file access is not granted: start the server with --write-root <dir>")),
            Filesystem::TrustedLocal => {
                let tmp = format!("{path}.tmp");
                std::fs::write(&tmp, bytes).map_err(|e| AutomationError::Io(format!("cannot write {path}: {e}")))?;
                std::fs::rename(&tmp, path).map_err(|e| {
                    let _ = std::fs::remove_file(&tmp);
                    AutomationError::Io(format!("cannot write {path}: {e}"))
                })
            }
            Filesystem::Workspace(w) => w.write(path, bytes),
        }
    }

    pub fn inspect(&self) -> Value {
        inspect(&self.session)
    }

    pub fn command_list(&self, filter: Option<&str>) -> Value {
        commands::list(&self.session, filter)
    }

    /// Run an engine command. Untrusted callers cannot reach host paths through it.
    pub fn command_run(&mut self, id: &str, params: Value) -> Result<Value, AutomationError> {
        if !self.trusted() {
            authorize_command(id, &params)?;
        }
        Ok(commands::execute_request(&mut self.session, id, &params)?)
    }

    /// Run `[{id, params?}]` in order, stopping at the first error (reported with its index).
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

    /// Open a `.potion` document, or a MOL/SDF file or a drawing from another editor as a new
    /// drawing. `leftOut` lists what an imported drawing could not bring across.
    pub fn open(&mut self, path: &str) -> Result<Value, AutomationError> {
        let bytes = self.read(path)?;
        let left_out = file_cmds::open_bytes_reporting(&mut self.session, path, &bytes, Some(path.to_string()))?;
        let mut v = self.inspect();
        if let Some(o) = v.as_object_mut() {
            o.insert("leftOut".into(), json!(left_out));
            if let Some(l) = &self.session.doc.list {
                o.insert("list".into(), json!({"count": l.len(), "current": l.current}));
            }
        }
        Ok(v)
    }

    /// Open an SD file as a structure list (even with one record).
    pub fn open_list(&mut self, path: &str) -> Result<Value, AutomationError> {
        let bytes = self.read(path)?;
        let text = std::str::from_utf8(&bytes).map_err(|_| bad(format!("{path} is not a text SD file")))?;
        let name = std::path::Path::new(path).file_stem().and_then(|v| v.to_str()).unwrap_or("Untitled").to_string();
        bench_potion_engine::list_cmds::open_list_text(&mut self.session, &name, text)?;
        let mut v = self.inspect();
        if let (Some(o), Some(l)) = (v.as_object_mut(), &self.session.doc.list) {
            o.insert("list".into(), json!({"count": l.len(), "current": l.current}));
        }
        Ok(v)
    }

    /// Write the open structure list (or the records at `indices`) as an SD file.
    pub fn export_list(&mut self, path: &str, indices: Option<Vec<usize>>) -> Result<Value, AutomationError> {
        let path = with_ext(path, "sdf");
        let text = bench_potion_engine::list_cmds::sdf_text(&self.session, indices.as_deref())?;
        self.write(&path, text.as_bytes())?;
        Ok(json!({"path": path, "records": text.matches("$$$$").count()}))
    }

    /// Save to `path` (`.potion` added without an extension) or the document's own file.
    pub fn save(&mut self, path: Option<&str>) -> Result<Value, AutomationError> {
        let path = match path {
            Some(p) => with_ext(p, DOCUMENT_EXT),
            None => self.session.path.clone().ok_or_else(|| bad("the drawing has no file yet: give a `path`"))?,
        };
        let bytes = file_cmds::save_bytes(&self.session)?;
        self.write(&path, &bytes)?;
        self.session.path = Some(path.clone());
        self.session.modified = false;
        Ok(json!({"path": path, "bytes": bytes.len()}))
    }

    /// Add the structure in a MOL/SDF file to the drawing.
    pub fn import_mol(&mut self, path: &str) -> Result<Value, AutomationError> {
        let bytes = self.read(path)?;
        let text = std::str::from_utf8(&bytes).map_err(|_| bad(format!("{path} is not a text MOL file")))?;
        Ok(file_cmds::import_mol_text(&mut self.session, text)?)
    }

    /// Add a drawing from another editor (its XML or binary format) beside what is there.
    pub fn import_drawing(&mut self, path: &str) -> Result<Value, AutomationError> {
        let bytes = self.read(path)?;
        Ok(file_cmds::import_drawing_bytes(&mut self.session, path, &bytes)?)
    }

    pub fn export_svg(&mut self, path: &str, px_per_bond: Option<f64>) -> Result<Value, AutomationError> {
        let path = with_ext(path, "svg");
        let svg = file_cmds::svg_text(&self.session.doc, px_per_bond.unwrap_or(30.0).clamp(4.0, 400.0));
        self.write(&path, svg.as_bytes())?;
        Ok(json!({"path": path, "bytes": svg.len()}))
    }

    pub fn export_mol(&mut self, path: &str) -> Result<Value, AutomationError> {
        let path = with_ext(path, "mol");
        let text = file_cmds::mol_text(&self.session)?;
        self.write(&path, text.as_bytes())?;
        Ok(json!({"path": path, "bytes": text.len()}))
    }

    /// Open a spectrum beside the drawing: a JCAMP-DX file, or a Bruker experiment folder (or a
    /// file inside it), read under the same access rules as every other file.
    pub fn nmr_open(&mut self, path: &str) -> Result<Value, AutomationError> {
        if bench_potion_engine::nmr_cmds::is_jcamp(path) {
            let bytes = self.read(path)?;
            bench_potion_engine::nmr_cmds::open_jcamp_bytes(&mut self.session, path, &bytes)?;
        } else {
            let trimmed = path.trim_end_matches('/');
            let dir = if trimmed.ends_with("/fid") || trimmed.ends_with("/acqus") || trimmed == "fid" || trimmed == "acqus" {
                trimmed.rsplit_once('/').map_or(".", |(d, _)| d).to_string()
            } else {
                trimmed.to_string()
            };
            let join = |f: &str| if dir == "." || dir.is_empty() { f.to_string() } else { format!("{dir}/{f}") };
            let acqus = self.read(&join("acqus"))?;
            let fid = self.read(&join("fid"))?;
            let procs = self.read(&join("pdata/1/procs")).ok();
            let fid = bench_potion_engine::nmr_core::read_bruker_1d(&acqus, &fid, procs.as_deref()).map_err(|e| bad(format!("{path}: {e}")))?;
            let name = dir.rsplit('/').next().unwrap_or("spectrum").to_string();
            let doc = bench_potion_engine::nmr::NmrDoc::new(&name, bench_potion_engine::nmr_core::NmrData::Fid(fid));
            self.session.doc.nmr = Some(doc);
            let _ = bench_potion_engine::execute(&mut self.session, "nmr.autoIntegrate", &json!({}));
        }
        bench_potion_engine::nmr_cmds::nmr_info(&mut self.session).ok_or_else(|| bad("the spectrum could not be read"))
    }

    pub fn render(&self, px_per_bond: Option<f64>) -> Result<Rendered, AutomationError> {
        render_png(&self.session.doc, px_per_bond)
    }
}

pub fn batch_reply(results: Vec<Value>, failed: Option<(usize, &str, String)>) -> Value {
    json!({
        "completed": results.len(),
        "results": results,
        "failed": failed.map(|(index, id, error)| json!({ "index": index, "id": id, "error": error })),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn untrusted_callers_cannot_use_paths() {
        let mut h = Headless::new(Session::default(), Filesystem::Denied);
        assert!(h.command_run("file.save", json!({"path": "/tmp/x.potion"})).is_err());
        assert!(h.save(Some("x")).is_err());
        assert!(h.command_run("template.add", json!({"name": "benzene", "at": [0, 0]})).is_ok());
        let png = h.render(None).unwrap();
        assert!(png.width > 50 && png.height > 50);
        assert_eq!(&png.png[1..4], b"PNG");
    }
}
