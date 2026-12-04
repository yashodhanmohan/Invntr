//! One open sequence: its record, where it came from, its selection and its undo history (spec §5.3).

use bench_bio::{EnzymeFilter, Verification};
use bench_core::Record;
use bench_core::edit::Range;
use bench_formats::Format;
use serde_json::{Value as J, json};

use crate::undo::Undo;

/// A document's id: unique for the life of the session, never reused. The first is 1.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct DocId(pub u32);

/// What is selected. Positions and feature or site numbers are 0-based like the model; commands and
/// JSON show them 1-based.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Selection {
    #[default]
    None,
    /// A caret before base `n` (0-based; `n == len` is after the last base)
    Caret(usize),
    /// A stretch, 0-based half-open; on a circular sequence `start > end` runs across the origin
    Range(Range),
    /// A feature, by index into `record.features`
    Feature(usize),
    /// A cut site, by index into the last `enzyme.sites` list
    Site(usize),
}

impl Selection {
    /// As command results show it: 1-based inclusive coordinates
    pub fn to_json(&self) -> J {
        match *self {
            Selection::None => json!({"kind": "none"}),
            Selection::Caret(at) => json!({"kind": "caret", "at": at.saturating_add(1)}),
            Selection::Range(r) => json!({"kind": "range", "start": r.start.saturating_add(1), "end": r.end}),
            Selection::Feature(i) => json!({"kind": "feature", "index": i.saturating_add(1)}),
            Selection::Site(i) => json!({"kind": "site", "index": i.saturating_add(1)}),
        }
    }
}

/// Where a document's notices come from and which formats it can be written as
pub fn format_name(f: Format) -> &'static str {
    match f {
        Format::GenBank => "genbank",
        Format::Fasta => "fasta",
        Format::SnapGene => "snapgene",
        // an .ab1 never becomes a document (read refuses it); named for completeness
        Format::Abif => "abif",
    }
}

/// A Sanger read's verification attached to a document (design §3.1, §3.6): session-only, never
/// saved, and stale once the document's `revision` moves past the one it carries.
#[derive(Debug, Clone, PartialEq)]
pub struct Attached {
    pub verification: Verification,
    /// Its place among the members of the verdict that attached it, 1-based (1 for a single
    /// placement)
    pub rank: usize,
    /// How many members that verdict had (1 for a single placement)
    pub of: usize,
    /// That verdict's list was cut (ruling S4-R50): the read fits at least `of` places, maybe more
    pub cut: bool,
}

impl Attached {
    /// The reference changed since this was computed: its coordinates are no longer true
    pub fn stale(&self, revision: u64) -> bool {
        self.verification.revision != revision
    }
}

#[derive(Debug, Clone)]
pub struct Document {
    pub id: DocId,
    pub record: Record,
    /// Where `file.save` writes. `None` for new documents, for records from multi-record files and
    /// for `.dna` files: saving never writes over data it didn't load (§5.3)
    pub path: Option<String>,
    /// The format it was read as (new documents: GenBank)
    pub format: Format,
    pub dirty: bool,
    /// Goes up on every change to the record (edits, undo, redo). Analyses are cached by it.
    pub revision: u64,
    pub selection: Selection,
    /// What the reader said when the file opened (not imported, kept as text, ...)
    pub notices: Vec<String>,
    /// FASTA `;` comment lines the file it was read from holds. LifeCraft does not keep them, so a
    /// FASTA write over that file would drop them; 0 once a save puts the document elsewhere.
    pub comment_lines: usize,
    pub enzymes: EnzymeFilter,
    pub show_orfs: bool,
    pub orf_min_aa: usize,
    /// Sanger reads verified against this document (`sanger.verify`), 0-based here and numbered
    /// from 1 by the commands. Session-only: not in the record, not in undo, not saved.
    pub verifications: Vec<Attached>,
    pub(crate) undo: Undo,
}

impl Document {
    pub fn new(id: DocId, record: Record, format: Format) -> Document {
        Document {
            id,
            record,
            path: None,
            format,
            dirty: false,
            revision: 0,
            selection: Selection::None,
            notices: Vec::new(),
            comment_lines: 0,
            enzymes: EnzymeFilter::Unique,
            show_orfs: false,
            orf_min_aa: 75,
            verifications: Vec::new(),
            undo: Undo::default(),
        }
    }

    /// Bytes held by this document's undo and redo snapshots
    pub fn undo_bytes(&self) -> usize {
        self.undo.bytes()
    }

    pub fn can_undo(&self) -> bool {
        self.undo.can_undo()
    }

    pub fn can_redo(&self) -> bool {
        self.undo.can_redo()
    }

    /// Drop a selection the changed record no longer has room for (after an edit, undo or redo)
    pub(crate) fn fix_selection(&mut self) {
        let len = self.record.seq.len();
        let ok = match self.selection {
            Selection::None => true,
            // site numbers belong to the old sequence's site list
            Selection::Site(_) => false,
            Selection::Caret(at) => at <= len,
            Selection::Range(r) => r.start <= len && r.end <= len,
            Selection::Feature(i) => i < self.record.features.len(),
        };
        if !ok {
            self.selection = Selection::None;
        }
    }
}
