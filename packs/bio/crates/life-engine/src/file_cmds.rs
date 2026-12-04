//! Documents: new, open, save, close, activate (spec §5.3).

use base64::Engine as _;
use bench_core::{Record, Topology};
use bench_formats::{Format, MAX_INPUT_BYTES};
use serde_json::{Value as J, json};

use crate::args::{need_whole, text};
use crate::commands::{CommandSpec, always, bad};
use crate::document::{DocId, Document, format_name};
use crate::{EngineError, Result, Session, cmd};

/// Longest document name
const MAX_NAME: usize = 1000;

pub(crate) fn specs() -> Vec<CommandSpec> {
    #[cfg_attr(target_arch = "wasm32", allow(unused_mut))]
    let mut v = vec![
        cmd!(
            "file.new",
            "New",
            [],
            None,
            "{name?: \"Untitled\", topology?: \"linear\"|\"circular\", seq?: bases} → {doc, warnings}. warnings counts ambiguous (N, R, Y, ...) and other non-base letters in seq",
            always,
            new
        ),
        cmd!(
            "file.open_bytes",
            "Open bytes",
            [],
            None,
            "{name: file name (format hint), base64: file bytes} → {docs: [id], notices, warnings}. warnings holds the notices and, per record, a count of ambiguous (N, R, Y, ...) and other non-base letters. The documents have no save path. An .ab1 Sanger read is verified against the active document instead (the sanger.verify result)",
            always,
            open_bytes
        ),
        cmd!("file.close", "Close", [], None, "{doc?} → {closed, active}. Unsaved changes are dropped: programmatic calls never ask", always, close),
        cmd!("doc.activate", "Activate document", [], None, "{doc} → {active}", always, activate),
    ];
    #[cfg(not(target_arch = "wasm32"))]
    v.extend([
        cmd!(
            "file.open",
            "Open",
            [],
            None,
            "{path} → {docs: [id], notices, warnings}. warnings holds the notices and, per record, a count of ambiguous (N, R, Y, ...) and other non-base letters. A file with one GenBank or FASTA record keeps its path for file.save; records from multi-record and .dna files have none. An .ab1 Sanger read is never a document: it is verified against the active document (the sanger.verify result), or refused when none is open",
            always,
            native::open
        ),
        cmd!("file.save", "Save", [], None, "{doc?} → {path, format, notices, warnings, dirty, copy} (warnings repeats the notices). Writes the document's own path; none (new, multi-record, .dna) is an error naming file.save_as. A FASTA path is refused when FASTA can't hold the document (features, circular, header blocks, the file's ; comment lines)", always, native::save),
        cmd!(
            "file.save_as",
            "Save As",
            [],
            None,
            "{doc?, path, format?: \"genbank\"|\"fasta\"} → {path, format, notices, warnings, dirty, copy} (warnings repeats the notices). The document then saves to this path and is clean, except when FASTA drops something (notices list it): then the file is a copy (copy: true) and the document keeps its path and unsaved changes",
            always,
            native::save_as
        ),
    ]);
    v
}

fn new(s: &mut Session, p: &J) -> Result<J> {
    const CMD: &str = "file.new";
    let name = text(CMD, p, "name")?.map(str::trim).filter(|n| !n.is_empty()).unwrap_or("Untitled");
    if name.chars().count() > MAX_NAME || name.chars().any(char::is_control) {
        return Err(bad(CMD, format!("`name` must be at most {MAX_NAME} characters, with no control characters")));
    }
    let topology = match text(CMD, p, "topology")? {
        None | Some("linear") => Topology::Linear,
        Some("circular") => Topology::Circular,
        Some(t) => return Err(bad(CMD, format!("`topology` must be \"linear\" or \"circular\", not {t:?}"))),
    };
    let seq = match text(CMD, p, "seq")? {
        Some(_) => crate::args::bases(CMD, p, "seq")?,
        None => Vec::new(),
    };
    if seq.len() > MAX_INPUT_BYTES {
        return Err(bad(CMD, format!("`seq` is {} bases; the most is {MAX_INPUT_BYTES}", seq.len())));
    }
    let mut record = Record { name: name.to_string(), topology, ..Record::default() };
    record.header.locus_name = name.split_whitespace().collect::<Vec<_>>().join("_");
    record.header.locus_rest = "DNA".into();
    bench_core::edit::insert(&mut record, 0, &seq).map_err(|e| bad(CMD, e.to_string()))?;
    let id = s.add(record, Format::GenBank)?;
    if let Some(d) = s.get_mut(id) {
        d.dirty = !seq.is_empty();
    }
    s.log(format!("New document {name}"));
    let warnings: Vec<String> = bench_bio::letters_warning(name, &seq).into_iter().collect();
    for w in &warnings {
        s.log(format!("{}{w}", crate::WARNING_PREFIX));
    }
    Ok(json!({"doc": id.0, "warnings": warnings}))
}

fn open_bytes(s: &mut Session, p: &J) -> Result<J> {
    const CMD: &str = "file.open_bytes";
    let name = text(CMD, p, "name")?.unwrap_or("");
    let b64 = text(CMD, p, "base64")?.ok_or_else(|| bad(CMD, "`base64` is required"))?;
    if b64.len() > MAX_INPUT_BYTES.saturating_div(3).saturating_mul(4).saturating_add(4) {
        return Err(bad(CMD, format!("the file is larger than {MAX_INPUT_BYTES} bytes")));
    }
    let bytes = base64::engine::general_purpose::STANDARD.decode(b64.trim()).map_err(|e| bad(CMD, format!("`base64` is not base64: {e}")))?;
    // an .ab1 is a Sanger read, never a document (§3.1)
    if bench_formats::detect(&bytes, name) == Some(Format::Abif) {
        return crate::sanger_cmds::open_read(s, CMD, name, &bytes);
    }
    let loaded = bench_formats::read(&bytes, name)?;
    opened(s, loaded, None, name)
}

/// Add a read file's documents and report them
pub(crate) fn opened(s: &mut Session, loaded: bench_formats::Loaded, path: Option<&str>, name: &str) -> Result<J> {
    let notices = loaded.notices.clone();
    let ids = s.open_loaded(loaded, path)?;
    s.log(format!("Opened {name} ({} record{})", ids.len(), if ids.len() == 1 { "" } else { "s" }));
    // what the reader dropped or changed (the notices), then each record's odd letters: both are
    // `warnings`, so a run log keeps them (input sanity, ROUND-1 §3 item 3)
    let mut warnings: Vec<String> = notices.clone();
    for id in &ids {
        if let Some(w) = s.get(*id).and_then(|d| bench_bio::letters_warning(&d.record.name, &d.record.seq)) {
            warnings.push(w);
        }
    }
    for w in warnings.iter().skip(notices.len()) {
        s.log(format!("{}{w}", crate::WARNING_PREFIX));
    }
    Ok(json!({"docs": ids.iter().map(|d| d.0).collect::<Vec<_>>(), "notices": notices, "warnings": warnings}))
}

fn close(s: &mut Session, p: &J) -> Result<J> {
    let id = s.doc_id(p)?;
    s.close(id)?;
    Ok(json!({"closed": id.0, "active": s.active.map(|d| d.0)}))
}

fn activate(s: &mut Session, p: &J) -> Result<J> {
    const CMD: &str = "doc.activate";
    if p.get("doc").is_none_or(J::is_null) {
        need_whole(CMD, p, "doc")?;
    }
    let id: DocId = s.doc_id(p)?;
    s.active = Some(id);
    Ok(json!({"active": id.0}))
}

/// One thing a FASTA file can't hold: `short` names it in a refusal, `notice` says it was dropped
struct Loss {
    short: String,
    notice: String,
}

fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// What a FASTA file can't hold of `rec`: its features, a circular topology, and header blocks
/// other than the description (DEFINITION; the FEATURES and ORIGIN entries are position marks).
fn record_losses(rec: &Record) -> Vec<Loss> {
    let mut lost = Vec::new();
    let n = rec.features.len();
    if n > 0 {
        lost.push(Loss {
            short: plural(n, "feature", "features"),
            notice: format!("FASTA holds only the sequence: {n} feature{} not saved", if n == 1 { " was" } else { "s were" }),
        });
    }
    if rec.topology == Topology::Circular {
        lost.push(Loss { short: "circular topology".into(), notice: "circular is not saved: FASTA has no topology, so the file opens as linear".into() });
    }
    let mut blocks: Vec<&str> = Vec::new();
    for (k, _) in &rec.header.blocks {
        if !matches!(k.as_str(), "DEFINITION" | "FEATURES" | "ORIGIN") && !blocks.contains(&k.as_str()) {
            blocks.push(k);
        }
    }
    if !blocks.is_empty() {
        let list = blocks.join(", ");
        lost.push(Loss {
            short: format!("{list} header {}", if blocks.len() == 1 { "block" } else { "blocks" }),
            notice: format!("FASTA has no header blocks: {list} {} not saved", if blocks.len() == 1 { "was" } else { "were" }),
        });
    }
    lost
}

/// What writing `doc` as FASTA would drop: [`record_losses`], and the `;` comment lines of the
/// FASTA file it came from
fn doc_losses(doc: &Document) -> Vec<Loss> {
    let mut lost = record_losses(&doc.record);
    let n = doc.comment_lines;
    if n > 0 {
        lost.push(Loss {
            short: plural(n, "comment line", "comment lines"),
            notice: format!("{} (;) from the FASTA file {} not saved", plural(n, "comment line", "comment lines"), if n == 1 { "was" } else { "were" }),
        });
    }
    lost
}

/// The file text for a record in a format LifeCraft writes, and what the format can't hold (for
/// GenBank, a LOCUS name too long for its columns: see `genbank::locus_notice`)
pub fn render(rec: &Record, format: Format) -> Result<(Vec<u8>, Vec<String>)> {
    match format {
        Format::GenBank => Ok((bench_formats::genbank::write(rec).into_bytes(), bench_formats::genbank::locus_notice(rec).into_iter().collect())),
        Format::Fasta => Ok((bench_formats::fasta::write(rec).into_bytes(), record_losses(rec).into_iter().map(|l| l.notice).collect())),
        Format::SnapGene => Err(EngineError::Other("LifeCraft does not write SnapGene files; save as GenBank".into())),
        Format::Abif => Err(EngineError::Other("an .ab1 is a Sanger read, not a document; it cannot be written as a sequence file".into())),
    }
}

/// A document's file text in `format`, and every notice for the write: what the format drops now
/// (for FASTA, the `;` comment lines of its file too) or, for GenBank, what readers will not take
/// from the LOCUS line, after what its SnapGene file held that
/// LifeCraft did not import (said when it opened, said again now). The second value is whether
/// anything is dropped now.
pub fn render_doc(doc: &Document, format: Format) -> Result<(Vec<u8>, Vec<String>, bool)> {
    let (bytes, said) = render(&doc.record, format)?;
    let lost: Vec<String> = if format == Format::Fasta { doc_losses(doc).into_iter().map(|l| l.notice).collect() } else { Vec::new() };
    let lossy = !lost.is_empty();
    let mut notices = if doc.format == Format::SnapGene { doc.notices.clone() } else { Vec::new() };
    notices.extend(lost);
    if format == Format::GenBank {
        // GenBank keeps everything; what it says is how readers will take the LOCUS line
        notices.extend(said);
    }
    Ok((bytes, notices, lossy))
}

/// Save a document with the writing supplied by the caller: `id` is `file.save` (the document's own
/// path) or `file.save_as` (`{path, format?}`). `write(path, bytes)` is the only thing that touches
/// storage; the document changes (path, format, clean) only after it succeeds. The native commands
/// pass an atomic host-file write; the automation sandbox passes a write below its write root.
///
/// FASTA never drops anything silently. A plain save to a FASTA path refuses when FASTA can't hold
/// the document (features, circular topology, header blocks, the file's `;` comment lines). Save As
/// FASTA of such a document writes the file as a copy: the notices say what it dropped, and the
/// document keeps its path, format and unsaved state (`copy: true`).
pub fn save_via(s: &mut Session, id: &str, p: &J, write: &mut dyn FnMut(&str, &[u8]) -> Result<()>) -> Result<J> {
    if !matches!(id, "file.save" | "file.save_as") {
        return Err(EngineError::Other(format!("save_via runs file.save or file.save_as, not {id}")));
    }
    let (path, format) = if id == "file.save_as" {
        const CMD: &str = "file.save_as";
        s.doc_id(p)?;
        let path = crate::args::need_text(CMD, p, "path")?.to_string();
        if path.trim().is_empty() {
            return Err(bad(CMD, "`path` is empty"));
        }
        let format = match text(CMD, p, "format")? {
            None | Some("genbank") => Format::GenBank,
            Some("fasta") => Format::Fasta,
            Some(f) => return Err(bad(CMD, format!("`format` must be \"genbank\" or \"fasta\", not {f:?}"))),
        };
        (path, format)
    } else {
        let doc = s.doc(p)?;
        let path = doc.path.clone().ok_or_else(|| EngineError::Other("no save path; use file.save_as".into()))?;
        let format = doc.format;
        if format == Format::Fasta {
            let lost: Vec<String> = doc_losses(doc).into_iter().map(|l| l.short).collect();
            if !lost.is_empty() {
                return Err(EngineError::Other(format!(
                    "{path} is FASTA, which can't hold this document's {}; use file.save_as with format genbank to keep them (format fasta writes a copy without them)",
                    lost.join(", ")
                )));
            }
        }
        (path, format)
    };
    let doc = s.doc(p)?;
    let (bytes, notices, copy) = render_doc(doc, format)?;
    write(&path, &bytes)?;
    let doc = s.doc_mut(p)?;
    if !copy {
        doc.path = Some(path.clone());
        doc.format = format;
        doc.dirty = false;
        // the document now saves elsewhere (a FASTA file with comments would have been a copy)
        doc.comment_lines = 0;
    }
    let dirty = doc.dirty;
    let own = doc.path.clone();
    if copy {
        s.log(format!("Saved a copy without what FASTA can't hold to {path}; the document still saves to {}", own.as_deref().unwrap_or("nowhere yet")));
    } else {
        s.log(format!("Saved {path}"));
    }
    // what the file could not hold is a warning too, so a run log keeps it
    Ok(json!({"path": path, "format": format_name(format), "notices": notices, "warnings": notices, "dirty": dirty, "copy": copy}))
}

#[cfg(not(target_arch = "wasm32"))]
mod native {
    use super::*;
    use crate::args::need_text;

    pub(super) fn open(s: &mut Session, p: &J) -> Result<J> {
        const CMD: &str = "file.open";
        let path = need_text(CMD, p, "path")?;
        let meta = std::fs::metadata(path).map_err(|e| EngineError::Other(format!("cannot open {path}: {e}")))?;
        if !meta.is_file() {
            return Err(EngineError::Other(format!("cannot open {path}: not a file")));
        }
        if meta.len() > MAX_INPUT_BYTES as u64 {
            return Err(EngineError::Other(format!("cannot open {path}: it is {} bytes; the most LifeCraft reads is {MAX_INPUT_BYTES}", meta.len())));
        }
        let bytes = std::fs::read(path).map_err(|e| EngineError::Other(format!("cannot open {path}: {e}")))?;
        let name = std::path::Path::new(path).file_name().and_then(|n| n.to_str()).unwrap_or(path);
        // an .ab1 is a Sanger read, never a document (§3.1)
        if bench_formats::detect(&bytes, name) == Some(Format::Abif) {
            return crate::sanger_cmds::open_read(s, CMD, name, &bytes);
        }
        let loaded = bench_formats::read(&bytes, name)?;
        opened(s, loaded, Some(path), name)
    }

    fn host_write(path: &str, bytes: &[u8]) -> Result<()> {
        bench_formats::write_atomic(std::path::Path::new(path), bytes)?;
        Ok(())
    }

    pub(super) fn save(s: &mut Session, p: &J) -> Result<J> {
        save_via(s, "file.save", p, &mut host_write)
    }

    pub(super) fn save_as(s: &mut Session, p: &J) -> Result<J> {
        save_via(s, "file.save_as", p, &mut host_write)
    }
}
