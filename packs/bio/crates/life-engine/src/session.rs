//! The session: the open documents, which one is active, and the log (spec §5.3).
//!
//! Every document command takes an optional `doc` id and otherwise works on the active document.
//! Changes go through [`Session::edit`], which snapshots the record first and puts it back when
//! the change is refused, so a command either happens completely or not at all; each change is one
//! undo step.

use std::cmp::Ordering;

use bench_bio::{DEFAULT_MIN3, Enzyme, History, Step, StepKind, TmConditions, table_with};
use bench_core::edit::{EditWarning, WarningKind};
use bench_core::{Record, Topology};
use bench_formats::{Format, Loaded};
use serde_json::{Value as J, json};

use crate::document::{DocId, Document};
use crate::history_cmds::{ENDS, Ends, UNKNOWN, recorded_ends};
use crate::undo::MAX_BYTES;
use crate::{EngineError, Result};

/// The prefix of warning lines in [`Session::log`].
pub const WARNING_PREFIX: &str = "Warning: ";

/// Most log lines kept.
const MAX_LOG: usize = 1000;
/// Most warning lines one change adds to the log (the command result has them all)
const MAX_LOGGED_WARNINGS: usize = 20;
/// Most documents open at once
pub const MAX_DOCS: usize = 1000;
/// Most enzymes one session may define itself (`enzyme.define`). Each one is searched on both
/// strands in every analysis, so this is the cap on that work as much as on the list.
pub const MAX_CUSTOM_ENZYMES: usize = 100;

#[derive(Debug, Clone)]
pub struct Session {
    pub docs: Vec<Document>,
    pub active: Option<DocId>,
    /// Status and warning lines, oldest first (the Console shows them).
    pub log: Vec<String>,
    /// The last document id handed out; ids start at 1, so a fresh session holds 0
    last_id: u32,
    /// Orders undo snapshots across documents, so the session-wide byte cap drops the oldest
    clock: u64,
    /// The conditions every primer Tm is computed with (`primer.conditions`; the UI's
    /// preferences push into it). Per session, not per file.
    pub tm_conditions: TmConditions,
    /// The 3′ exact match a primer needs to bind, nt: 10 to 30 (`primer.conditions {min3}`)
    pub primer_min3: usize,
    /// The enzymes this session defined itself (`enzyme.define`), in the order they were defined.
    /// They live for the session: nothing writes them to a file, and the run log
    /// (`INVNTR_RUN_DIR`) records the `enzyme.define` calls, so a replay defines them again.
    pub custom_enzymes: Vec<Enzyme>,
}

impl Default for Session {
    fn default() -> Session {
        Session {
            docs: Vec::new(),
            active: None,
            log: Vec::new(),
            last_id: 0,
            clock: 0,
            tm_conditions: TmConditions::default(),
            primer_min3: DEFAULT_MIN3,
            custom_enzymes: Vec::new(),
        }
    }
}

impl Session {
    /// An empty session: no documents.
    pub fn new() -> Session {
        Session::default()
    }

    /// The enzyme table this session's enzyme indices mean: the built-in table followed by the
    /// enzymes the session defined. Borrowed, with no copy, while the session defined none.
    pub fn enzyme_table(&self) -> std::borrow::Cow<'static, [Enzyme]> {
        table_with(&self.custom_enzymes)
    }

    /// Append a line to the log, dropping the oldest past the cap.
    pub fn log(&mut self, line: impl Into<String>) {
        self.log.push(line.into());
        if self.log.len() > MAX_LOG {
            let excess = self.log.len() - MAX_LOG;
            self.log.drain(..excess);
        }
    }

    /// The document a command's params name: `p["doc"]` when present, otherwise the active one
    pub fn doc_id(&self, p: &J) -> Result<DocId> {
        let id = match p.get("doc").filter(|v| !v.is_null()) {
            Some(v) => {
                let n = v.as_u64().and_then(|n| u32::try_from(n).ok()).ok_or_else(|| EngineError::Other(format!("`doc` must be a document id, not {v}")))?;
                DocId(n)
            }
            None => self.active.ok_or_else(|| EngineError::Other("no document is open".into()))?,
        };
        if self.docs.iter().any(|d| d.id == id) { Ok(id) } else { Err(EngineError::Other(format!("no document {} is open", id.0))) }
    }

    pub fn doc(&self, p: &J) -> Result<&Document> {
        let id = self.doc_id(p)?;
        self.get(id).ok_or_else(|| EngineError::Other(format!("no document {} is open", id.0)))
    }

    pub fn doc_mut(&mut self, p: &J) -> Result<&mut Document> {
        let id = self.doc_id(p)?;
        self.get_mut(id).ok_or_else(|| EngineError::Other(format!("no document {} is open", id.0)))
    }

    pub fn get(&self, id: DocId) -> Option<&Document> {
        self.docs.iter().find(|d| d.id == id)
    }

    pub fn get_mut(&mut self, id: DocId) -> Option<&mut Document> {
        self.docs.iter_mut().find(|d| d.id == id)
    }

    /// The active document, if any
    pub fn active_doc(&self) -> Option<&Document> {
        self.active.and_then(|id| self.get(id))
    }

    /// Add a document and make it active
    pub fn add(&mut self, record: Record, format: Format) -> Result<DocId> {
        if self.docs.len() >= MAX_DOCS {
            return Err(EngineError::Other(format!("{MAX_DOCS} documents are open; close some first")));
        }
        let next = self.last_id.checked_add(1).ok_or_else(|| EngineError::Other("too many documents opened in this session".into()))?;
        self.last_id = next;
        let id = DocId(next);
        self.docs.push(Document::new(id, record, format));
        self.active = Some(id);
        Ok(id)
    }

    /// Open a file's bytes (any format `bench_formats::read` knows): one document per record,
    /// the first made active. None of them has a save path.
    pub fn open_bytes(&mut self, name: &str, bytes: &[u8]) -> Result<Vec<DocId>> {
        let loaded = bench_formats::read(bytes, name)?;
        self.open_loaded(loaded, None)
    }

    /// Add the documents of a read file. `path` becomes the save path only when the file holds one
    /// record in a format LifeCraft writes (GenBank, FASTA): a multi-record file or a `.dna` file is
    /// never written over (§5.3).
    pub(crate) fn open_loaded(&mut self, loaded: Loaded, path: Option<&str>) -> Result<Vec<DocId>> {
        let Loaded { records, notices, format, comment_lines } = loaded;
        if self.docs.len().saturating_add(records.len()) > MAX_DOCS {
            return Err(EngineError::Other(format!("the file holds {} records; at most {MAX_DOCS} documents can be open", records.len())));
        }
        let savable = records.len() == 1 && matches!(format, Format::GenBank | Format::Fasta);
        let mut ids = Vec::with_capacity(records.len());
        for record in records {
            let id = self.add(record, format)?;
            if let Some(d) = self.get_mut(id) {
                d.notices = notices.clone();
                d.comment_lines = comment_lines;
                d.path = path.filter(|_| savable).map(str::to_string);
            }
            ids.push(id);
        }
        if let Some(first) = ids.first() {
            self.active = Some(*first);
        }
        Ok(ids)
    }

    /// Close a document; the next one (or the one before) becomes active
    pub fn close(&mut self, id: DocId) -> Result<()> {
        let i = self.docs.iter().position(|d| d.id == id).ok_or_else(|| EngineError::Other(format!("no document {} is open", id.0)))?;
        self.docs.remove(i);
        if self.active == Some(id) {
            self.active = self.docs.get(i).or_else(|| i.checked_sub(1).and_then(|j| self.docs.get(j))).map(|d| d.id);
        }
        Ok(())
    }

    /// Change the record of the document `p` names. `f` either changes it and returns the edit's
    /// warnings, or refuses; a refused change leaves the record exactly as it was. A change that
    /// alters the record is one undo step, bumps the revision and marks the document dirty; the
    /// warnings go to the log too. Returns `{warnings, revision}`.
    pub(crate) fn edit<F>(&mut self, p: &J, f: F) -> Result<J>
    where
        F: FnOnce(&mut Record) -> Result<Vec<EditWarning>>,
    {
        let id = self.doc_id(p)?;
        self.clock = self.clock.saturating_add(1);
        let clock = self.clock;
        let doc = self.get_mut(id).ok_or_else(|| EngineError::Other(format!("no document {} is open", id.0)))?;
        let before = doc.record.clone();
        let warnings = match f(&mut doc.record) {
            Ok(w) => w,
            Err(e) => {
                doc.record = before;
                return Err(e);
            }
        };
        let mut lost_history = None;
        if doc.record != before {
            // a construct that was edited is no longer only what the assembly made, so it says so
            // (§3.6). A file LifeCraft did not make has no history block and never gets one here.
            if History::has_block(&doc.record)
                && let Some(step) = edit_step(&before, &doc.record)
            {
                let mut history = History::of_record(&doc.record);
                history.push(step);
                // the edit itself stands either way: refusing a change because its history line
                // would not fit a GenBank header would be the worse answer
                if let Err(e) = history.write_to(&mut doc.record) {
                    lost_history = Some(e.to_string());
                }
            }
            doc.undo.push(before, clock);
            doc.revision = doc.revision.saturating_add(1);
            doc.dirty = true;
            doc.fix_selection();
        }
        let revision = doc.revision;
        let name = doc.record.name.clone();
        self.log_warnings(&name, &warnings);
        let mut out: Vec<J> = warnings.iter().map(warning_json).collect();
        if let Some(why) = lost_history {
            let message = format!("{name}: the edit was made but not recorded in the construct history: {why}");
            self.log(format!("{WARNING_PREFIX}{message}"));
            // the result says it too, so a run log keeps it (it went only to the session log before)
            out.push(json!({"feature": J::Null, "kind": "history_not_recorded", "message": message}));
        }
        self.enforce_undo_cap();
        Ok(json!({"warnings": out, "revision": revision}))
    }

    /// Undo (`redo == false`) or redo one step of the document `p` names
    pub(crate) fn step(&mut self, p: &J, redo: bool) -> Result<J> {
        let id = self.doc_id(p)?;
        self.clock = self.clock.saturating_add(1);
        let clock = self.clock;
        let doc = self.get_mut(id).ok_or_else(|| EngineError::Other(format!("no document {} is open", id.0)))?;
        if !(if redo { doc.can_redo() } else { doc.can_undo() }) {
            return Err(EngineError::Other(if redo { "nothing to redo".into() } else { "nothing to undo".into() }));
        }
        let current = std::mem::take(&mut doc.record);
        let restored = if redo { doc.undo.redo(current, clock) } else { doc.undo.undo(current, clock) };
        doc.record = restored.unwrap_or_default();
        doc.revision = doc.revision.saturating_add(1);
        doc.dirty = true;
        doc.fix_selection();
        let revision = doc.revision;
        self.enforce_undo_cap();
        Ok(json!({"revision": revision}))
    }

    /// Bytes held by undo and redo snapshots across every document
    pub fn undo_bytes(&self) -> usize {
        self.docs.iter().fold(0usize, |n, d| n.saturating_add(d.undo_bytes()))
    }

    /// Keep the session's snapshots under [`MAX_BYTES`]: drop the oldest undo step of any
    /// document first; only when no undo steps are left, the redo steps furthest from now.
    fn enforce_undo_cap(&mut self) {
        while self.undo_bytes() > MAX_BYTES {
            let oldest = self.docs.iter_mut().filter_map(|d| d.undo.oldest_clock().map(|c| (c, d))).min_by_key(|(c, _)| *c).map(|(_, d)| d);
            if let Some(d) = oldest {
                d.undo.drop_oldest();
                continue;
            }
            let Some(d) = self.docs.iter_mut().filter(|d| d.can_redo()).max_by_key(|d| d.undo_bytes()) else { return };
            d.undo.drop_furthest_redo();
        }
    }

    pub(crate) fn log_warnings(&mut self, name: &str, warnings: &[EditWarning]) {
        for w in warnings.iter().take(MAX_LOGGED_WARNINGS) {
            // some messages (primer_changed) already lead with the feature's name
            if w.message.starts_with(&format!("{}:", w.feature)) {
                self.log(format!("{WARNING_PREFIX}{name}: {}", w.message));
            } else {
                self.log(format!("{WARNING_PREFIX}{name}: {}: {}", w.feature, w.message));
            }
        }
        if warnings.len() > MAX_LOGGED_WARNINGS {
            self.log(format!("{WARNING_PREFIX}{name}: {} more feature changes", warnings.len() - MAX_LOGGED_WARNINGS));
        }
    }
}

/// What an edit did, as a history step (§3.6: `edit at=1234 kind=insert len=6`).
///
/// It is worked out from the record before and after, never from the command that ran, so one rule
/// covers every edit and no command can forget to say what it did. `at` is the first base that is
/// not the same in both, 1-based, as a researcher reads it. `None` only when nothing changed.
///
/// An edit that **changed bases** on a document whose history recorded its two ends also records
/// `ends=unknown`: the overhang may have been among the bases that moved, and nobody can say which
/// end the molecule now has. An edit that changed no base — a label, the topology — says nothing
/// about the ends, so the lookup walks past it and the ends stand.
fn edit_step(before: &Record, after: &Record) -> Option<Step> {
    let (a, b) = (&before.seq, &after.seq);
    let key = |k: &str, v: String| (k.to_string(), v);
    let keys = if a != b {
        let front = a.iter().zip(b.iter()).take_while(|(x, y)| x == y).count();
        let (kind, len) = match b.len().cmp(&a.len()) {
            Ordering::Greater => ("insert", b.len().saturating_sub(a.len())),
            Ordering::Less => ("delete", a.len().saturating_sub(b.len())),
            Ordering::Equal => {
                let tail = a.len().saturating_sub(front);
                let back = a.iter().rev().zip(b.iter().rev()).take_while(|(x, y)| x == y).count().min(tail);
                ("replace", tail.saturating_sub(back))
            }
        };
        let mut keys = vec![key("at", front.saturating_add(1).to_string()), key("kind", kind.to_string()), key("len", len.to_string())];
        if matches!(recorded_ends(before), Ends::Known(_, _)) {
            keys.push(key(ENDS, UNKNOWN.to_string()));
        }
        keys
    } else if before.topology != after.topology {
        vec![key("kind", "topology".to_string()), key("to", if after.topology == Topology::Circular { "circular" } else { "linear" }.to_string())]
    } else if before.features != after.features {
        vec![key("kind", "features".to_string()), key("count", after.features.len().to_string())]
    } else {
        return None;
    };
    Some(Step { kind: StepKind::Edit, keys, refs: Vec::new() })
}

/// A warning's kind as JSON results name it (snake case)
pub fn kind_name(k: WarningKind) -> &'static str {
    match k {
        WarningKind::Grown => "grown",
        WarningKind::Trimmed => "trimmed",
        WarningKind::Removed => "removed",
        WarningKind::PartRemoved => "part_removed",
        WarningKind::FrameShift => "frame_shift",
        WarningKind::LocationNotUpdated => "location_not_updated",
        WarningKind::PartReversed => "part_reversed",
        WarningKind::PrimerChanged => "primer_changed",
    }
}

pub fn warning_json(w: &EditWarning) -> J {
    json!({"feature": w.feature, "kind": kind_name(w.kind), "message": w.message})
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_log_is_capped() {
        let mut s = Session::new();
        for i in 0..MAX_LOG + 5 {
            s.log(format!("line {i}"));
        }
        assert_eq!(s.log.len(), MAX_LOG);
        assert_eq!(s.log[0], "line 5");
    }

    #[test]
    fn closing_moves_the_active_document() {
        let mut s = Session::new();
        let a = s.add(Record::default(), Format::GenBank).unwrap();
        let b = s.add(Record::default(), Format::GenBank).unwrap();
        let c = s.add(Record::default(), Format::GenBank).unwrap();
        assert_eq!(s.active, Some(c));
        assert!(s.close(c).is_ok());
        assert_eq!(s.active, Some(b));
        s.active = Some(a);
        assert!(s.close(a).is_ok());
        assert_eq!(s.active, Some(b));
        assert!(s.close(b).is_ok());
        assert_eq!(s.active, None);
        assert!(s.close(b).is_err());
    }

    #[test]
    fn a_refused_edit_leaves_the_record_and_revision_alone() {
        let mut s = Session::new();
        let rec = Record { seq: b"ACGT".to_vec(), ..Record::default() };
        let id = s.add(rec, Format::GenBank);
        assert!(id.is_ok());
        let r = s.edit(&J::Null, |r| {
            r.seq.clear();
            Err(EngineError::Other("no".into()))
        });
        assert!(r.is_err());
        let d = s.active_doc();
        assert_eq!(d.map(|d| (d.record.seq.as_slice(), d.revision, d.dirty, d.can_undo())), Some((b"ACGT".as_slice(), 0, false, false)));
    }

    #[test]
    fn the_byte_cap_drops_the_oldest_step_across_documents() {
        let mut s = Session::new();
        let big = || Record { seq: vec![b'A'; 40 << 20], ..Record::default() };
        let _ = s.add(big(), Format::GenBank);
        let _ = s.add(big(), Format::GenBank);
        let (a, b) = (DocId(1), DocId(2));
        for id in [a, b, a, b, a, b, a] {
            let r = s.edit(&json!({"doc": id.0}), |r| {
                r.seq.push(b'C');
                Ok(Vec::new())
            });
            assert!(r.is_ok());
        }
        assert!(s.undo_bytes() <= MAX_BYTES);
        let steps = |id| s.get(id).map(|d| d.undo.steps().0);
        // 7 snapshots of 40 MiB don't fit in 256 MiB; the first one taken (doc a's) went first
        assert_eq!((steps(a), steps(b)), (Some(3), Some(3)));
    }
}
