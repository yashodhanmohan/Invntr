//! The session: the open document, its file, the selection and snapshot undo.

use std::collections::BTreeSet;

use bench_chem::{AtomId, BondId, GraphicId, Molecule};

use crate::Document;
use serde::{Deserialize, Serialize};

use crate::Result;

/// Undo keeps this many steps.
const MAX_UNDO: usize = 200;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Selection {
    pub atoms: BTreeSet<AtomId>,
    pub bonds: BTreeSet<BondId>,
    /// Arrows, plus signs and text.
    #[serde(default)]
    pub graphics: BTreeSet<GraphicId>,
}

impl Selection {
    pub fn is_empty(&self) -> bool {
        self.atoms.is_empty() && self.bonds.is_empty() && self.graphics.is_empty()
    }

    /// Drop ids the document no longer has.
    pub fn prune(&mut self, doc: &Document) {
        self.atoms.retain(|id| doc.molecule.atom(*id).is_ok());
        self.bonds.retain(|id| doc.molecule.bond(*id).is_ok());
        self.graphics.retain(|id| doc.scheme.get(*id).is_ok());
    }
}

#[derive(Clone)]
struct Snapshot {
    label: String,
    doc: Document,
    selection: Selection,
}

pub struct Session {
    pub doc: Document,
    /// Where the document was opened from or last saved to.
    pub path: Option<String>,
    pub selection: Selection,
    pub modified: bool,
    /// What happened, newest last (errors and notes for the console and agents).
    pub log: Vec<String>,
    undo: Vec<Snapshot>,
    redo: Vec<Snapshot>,
    /// Edits with the same key fold into one undo step (a drag).
    merge_key: Option<String>,
    /// The processed NMR spectrum (see `Session::nmr_view`).
    pub(crate) nmr_cache: Option<crate::nmr::NmrView>,
    pub(crate) nmr_cache_regions: Option<crate::nmr::RegionsKey>,
}

impl Default for Session {
    fn default() -> Self {
        Session::new(Document::default())
    }
}

impl Session {
    pub fn new(doc: Document) -> Session {
        Session {
            doc,
            path: None,
            selection: Selection::default(),
            modified: false,
            log: Vec::new(),
            undo: Vec::new(),
            redo: Vec::new(),
            merge_key: None,
            nmr_cache: None,
            nmr_cache_regions: None,
        }
    }

    pub fn molecule(&self) -> &Molecule {
        &self.doc.molecule
    }

    fn snapshot(&self, label: &str) -> Snapshot {
        Snapshot { label: label.into(), doc: self.doc.clone(), selection: self.selection.clone() }
    }

    /// Run one edit atomically: on error the document and selection are put back and no undo
    /// step is recorded.
    pub fn edit<T>(&mut self, label: &str, f: impl FnOnce(&mut Session) -> Result<T>) -> Result<T> {
        self.merge_key = None;
        self.edit_inner(label, f)
    }

    /// Like [`Session::edit`], but successive edits with the same `key` make one undo step until
    /// [`Session::finish_edit`] (a drag that moves atoms every frame).
    pub fn edit_merged<T>(&mut self, key: &str, label: &str, f: impl FnOnce(&mut Session) -> Result<T>) -> Result<T> {
        if self.merge_key.as_deref() == Some(key) && !self.undo.is_empty() {
            let before = self.snapshot(label);
            return match f(self) {
                Ok(v) => {
                    self.selection.prune(&self.doc);
                    self.modified = true;
                    Ok(v)
                }
                Err(e) => {
                    self.doc = before.doc;
                    self.selection = before.selection;
                    Err(e)
                }
            };
        }
        let r = self.edit_inner(label, f);
        if r.is_ok() {
            self.merge_key = Some(key.into());
        }
        r
    }

    fn edit_inner<T>(&mut self, label: &str, f: impl FnOnce(&mut Session) -> Result<T>) -> Result<T> {
        let before = self.snapshot(label);
        match f(self) {
            Ok(v) => {
                self.selection.prune(&self.doc);
                if self.doc != before.doc {
                    self.undo.push(before);
                    if self.undo.len() > MAX_UNDO {
                        self.undo.remove(0);
                    }
                    self.redo.clear();
                    self.modified = true;
                }
                Ok(v)
            }
            Err(e) => {
                self.doc = before.doc;
                self.selection = before.selection;
                Err(e)
            }
        }
    }

    /// End a merged edit: the next edit starts a new undo step.
    pub fn finish_edit(&mut self) {
        self.merge_key = None;
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// Labels of the undo steps, oldest first.
    pub fn history(&self) -> Vec<String> {
        self.undo.iter().map(|s| s.label.clone()).collect()
    }

    pub fn undo(&mut self) -> Option<String> {
        self.merge_key = None;
        let snap = self.undo.pop()?;
        let label = snap.label.clone();
        self.redo.push(self.snapshot(&label));
        self.doc = snap.doc;
        self.selection = snap.selection;
        self.modified = true;
        Some(label)
    }

    pub fn redo(&mut self) -> Option<String> {
        self.merge_key = None;
        let snap = self.redo.pop()?;
        let label = snap.label.clone();
        self.undo.push(self.snapshot(&label));
        self.doc = snap.doc;
        self.selection = snap.selection;
        self.modified = true;
        Some(label)
    }

    /// Replace the document (new, open): history and selection start over.
    pub fn replace(&mut self, doc: Document, path: Option<String>) {
        self.doc = doc;
        self.path = path;
        self.selection = Selection::default();
        self.undo.clear();
        self.redo.clear();
        self.merge_key = None;
        self.modified = false;
    }

    pub fn log(&mut self, line: impl Into<String>) {
        self.log.push(line.into());
        if self.log.len() > 1000 {
            self.log.drain(..500);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::EngineError;
    use bench_chem::{Atom, Element};

    #[test]
    fn failed_edits_leave_no_trace() {
        let mut s = Session::default();
        let r: Result<()> = s.edit("bad", |s| {
            s.doc.molecule.add_atom(Atom::new(Element::C, [0.0, 0.0]))?;
            Err(EngineError::Io("boom".into()))
        });
        assert!(r.is_err());
        assert!(s.doc.molecule.is_empty());
        assert!(!s.can_undo());
        assert!(!s.modified);
    }

    #[test]
    fn merged_edits_undo_in_one_step() {
        let mut s = Session::default();
        s.edit("add", |s| Ok(s.doc.molecule.add_atom(Atom::new(Element::C, [0.0, 0.0]))?)).unwrap();
        for i in 1..5 {
            s.edit_merged("drag", "Move", |s| {
                s.doc.molecule.atom_mut(AtomId(0))?.pos = [f64::from(i), 0.0];
                Ok(())
            })
            .unwrap();
        }
        s.finish_edit();
        assert_eq!(s.history(), vec!["add", "Move"]);
        s.undo();
        assert_eq!(s.doc.molecule.atom(AtomId(0)).unwrap().pos, [0.0, 0.0]);
        s.redo();
        assert_eq!(s.doc.molecule.atom(AtomId(0)).unwrap().pos, [4.0, 0.0]);
    }
}
