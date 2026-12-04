//! Structure lists: an SD file opened as a list of records beside the drawing. One record is
//! drawn at a time; an edited record keeps its edit when another is selected, and Export SDF
//! writes them all. The list lives in the document for undo, but a `.potion` file saves only the
//! drawing.

use std::collections::BTreeMap;

use bench_chem::{Molecule, Record, StructureList, read_molfile, read_sdf, write_molfile, write_sdf};
use serde_json::{Value as J, json};

use crate::commands::{CommandSpec, always, bad, i64p, strp};
use crate::{Document, EngineError, Result, Session, cmd};

/// Most records one `list.info` page returns.
const MAX_PAGE: usize = 500;

/// The open list: its records, the ones edited here, and which one is drawn.
#[derive(Clone, Debug, PartialEq)]
pub struct ListState {
    pub list: StructureList,
    /// Records changed in this session, by index.
    pub edits: BTreeMap<usize, Record>,
    pub current: usize,
    /// The molecule as drawn when the current record was selected, to tell an edit.
    shown: Molecule,
}

impl ListState {
    /// Record `i` with any edit made here.
    pub fn record(&self, i: usize) -> Option<&Record> {
        self.edits.get(&i).or_else(|| self.list.get(i))
    }

    pub fn len(&self) -> usize {
        self.list.len()
    }

    pub fn is_empty(&self) -> bool {
        self.list.is_empty()
    }

    /// Every record, edits included, with the drawing written into the current one if it changed.
    fn merged(&self, drawn: &Molecule) -> Result<Vec<Record>> {
        let mut out: Vec<Record> = (0..self.len()).filter_map(|i| self.record(i).cloned()).collect();
        if *drawn != self.shown
            && let Some(r) = out.get_mut(self.current)
        {
            r.block = write_molfile(drawn, &r.name)?;
        }
        Ok(out)
    }
}

pub(crate) fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(
            "file.openList",
            "Open Structure List…",
            ["File"],
            None,
            "{path}: open an SD file as a list of records, even with one record; the first is drawn",
            always,
            open_list
        ),
        cmd!(
            "file.exportSdf",
            "Export Structure List…",
            ["File"],
            None,
            "{path, indices?}: write the open list as an SD file, edits included (`indices`: only these records, in this order)",
            has_list,
            export_sdf
        ),
        cmd!(
            "list.info",
            "Structure List Info",
            [],
            None,
            "{from?=0, count?=50}: the open list: {count, current, fields, records: [{index, name, fields, edited}]} (at most 500 per page)",
            has_list,
            info
        ),
        cmd!("list.select", "Select Record", [], None, "{index}: draw record `index` (0-based); an edit to the drawn record stays with it", has_list, select),
        cmd!("list.close", "Close Structure List", [], None, "{}: close the list; the drawn record stays as the drawing", has_list, close),
    ]
}

fn has_list(s: &Session) -> std::result::Result<(), String> {
    if s.doc.list.is_some() { Ok(()) } else { Err("no structure list is open".into()) }
}

fn state<'a>(s: &'a Session, cmd: &str) -> Result<&'a ListState> {
    s.doc.list.as_ref().ok_or_else(|| bad(cmd, "no structure list is open"))
}

/// Open `list` as a new document named `name`, its first readable record drawn.
pub fn open_list_document(s: &mut Session, name: &str, list: StructureList) -> Result<()> {
    if list.is_empty() {
        return Err(EngineError::Io(format!("{name} has no records")));
    }
    let mut doc = Document::new(name);
    let molecule = list.get(0).and_then(|r| read_molfile(&r.block).ok()).map(|(m, _)| m).unwrap_or_default();
    doc.molecule = molecule.clone();
    let count = list.len();
    doc.list = Some(ListState { list, edits: BTreeMap::new(), current: 0, shown: molecule });
    s.replace(doc, None);
    s.log(format!("Opened {name}: {count} records"));
    Ok(())
}

/// Read SD text as a list (any number of records).
pub fn open_list_text(s: &mut Session, name: &str, text: &str) -> Result<()> {
    let list = read_sdf(text)?;
    open_list_document(s, name, list)
}

fn open_list(s: &mut Session, p: &J) -> Result<J> {
    let path = strp(p, "path").filter(|v| !v.trim().is_empty()).ok_or_else(|| bad("file.openList", "`path` is required"))?;
    let bytes = crate::file_cmds::read_bounded(path, bench_chem::MAX_SDF_BYTES)?;
    let text = std::str::from_utf8(&bytes).map_err(|_| EngineError::Io(format!("{path} is not a text SD file")))?;
    let name = std::path::Path::new(path).file_stem().and_then(|v| v.to_str()).unwrap_or("Untitled").to_string();
    open_list_text(s, &name, text)?;
    Ok(json!({"name": s.doc.name, "count": state(s, "file.openList")?.len()}))
}

/// The open list as SD text (all records, or `indices` in that order).
pub fn sdf_text(s: &Session, indices: Option<&[usize]>) -> Result<String> {
    let st = state(s, "file.exportSdf")?;
    let all = st.merged(s.molecule())?;
    let picked: Vec<&Record> = match indices {
        Some(ix) => ix.iter().map(|i| all.get(*i).ok_or_else(|| bad("file.exportSdf", format!("no record {i}")))).collect::<Result<_>>()?,
        None => all.iter().collect(),
    };
    Ok(write_sdf(picked))
}

fn indices_param(p: &J) -> Result<Option<Vec<usize>>> {
    match p.get("indices") {
        None | Some(J::Null) => Ok(None),
        Some(J::Array(a)) => a
            .iter()
            .map(|v| v.as_u64().and_then(|v| usize::try_from(v).ok()).ok_or_else(|| bad("file.exportSdf", "`indices` must be record numbers")))
            .collect::<Result<_>>()
            .map(Some),
        Some(_) => Err(bad("file.exportSdf", "`indices` must be a list of record numbers")),
    }
}

fn export_sdf(s: &mut Session, p: &J) -> Result<J> {
    let path = strp(p, "path").filter(|v| !v.trim().is_empty()).ok_or_else(|| bad("file.exportSdf", "`path` is required"))?;
    let indices = indices_param(p)?;
    let text = sdf_text(s, indices.as_deref())?;
    crate::file_cmds::write_file(path, text.as_bytes())?;
    s.log(format!("Exported {path}"));
    Ok(json!({"path": path, "records": text.matches("$$$$").count()}))
}

fn info(s: &mut Session, p: &J) -> Result<J> {
    let st = state(s, "list.info")?;
    let from = i64p(p, "from").map_or(0, |v| usize::try_from(v.max(0)).unwrap_or(0));
    let count = i64p(p, "count").map_or(50, |v| usize::try_from(v.max(0)).unwrap_or(0)).min(MAX_PAGE);
    let edited_now = *s.molecule() != st.shown;
    let records: Vec<J> = (from..st.len().min(from.saturating_add(count)))
        .filter_map(|i| {
            let r = st.record(i)?;
            let fields: serde_json::Map<String, J> = r.fields.iter().map(|(n, v)| (n.clone(), J::String(v.clone()))).collect();
            let edited = st.edits.contains_key(&i) || (i == st.current && edited_now);
            Some(json!({"index": i, "name": r.name, "fields": fields, "edited": edited}))
        })
        .collect();
    Ok(json!({"count": st.len(), "current": st.current, "fields": st.list.field_names(), "records": records}))
}

fn select(s: &mut Session, p: &J) -> Result<J> {
    let index = i64p(p, "index").and_then(|v| usize::try_from(v).ok()).ok_or_else(|| bad("list.select", "`index` must be a record number"))?;
    let st = state(s, "list.select")?;
    let record = st.record(index).ok_or_else(|| bad("list.select", format!("no record {index}; the list has {}", st.len())))?;
    let (molecule, _) = read_molfile(&record.block).map_err(|e| EngineError::Io(format!("record {} ({}) cannot be drawn: {e}", index + 1, record.name)))?;
    s.edit("Select Record", |s| {
        let drawn = s.doc.molecule.clone();
        let st = s.doc.list.as_mut().ok_or_else(|| bad("list.select", "no structure list is open"))?;
        // The record being left keeps its edit.
        if drawn != st.shown
            && let Some(mut r) = st.record(st.current).cloned()
        {
            r.block = write_molfile(&drawn, &r.name)?;
            st.edits.insert(st.current, r);
        }
        st.current = index;
        st.shown = molecule.clone();
        s.doc.molecule = molecule;
        s.doc.scheme = Default::default();
        s.selection = Default::default();
        Ok(json!({"index": index, "atoms": s.doc.molecule.atom_count()}))
    })
}

fn close(s: &mut Session, _p: &J) -> Result<J> {
    state(s, "list.close")?;
    s.edit("Close Structure List", |s| {
        s.doc.list = None;
        Ok(json!({}))
    })
}
