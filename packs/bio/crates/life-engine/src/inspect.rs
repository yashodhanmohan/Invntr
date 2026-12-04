//! `session.inspect`: what an agent (or anyone) changed, as JSON. The control channel and the
//! headless automation backend both answer with this.

use serde_json::{Value as J, json};

use crate::document::{Document, format_name};
use crate::enzyme_cmds::filter_json;
use crate::seq_cmds::{header_json, topology_name};
use crate::{Session, VERSION};

/// The session: version, log, active document and a summary of every open document
pub fn inspect(s: &Session) -> J {
    json!({
        "version": VERSION,
        "active": s.active.map(|d| d.0),
        "docs": s.docs.iter().map(doc_json).collect::<Vec<_>>(),
        "undo_bytes": s.undo_bytes(),
        "primer_conditions": crate::primer_cmds::conditions_json(s),
        "custom_enzymes": s
            .custom_enzymes
            .iter()
            .map(|e| json!({"name": e.name, "site": String::from_utf8_lossy(&e.site), "cut_after_base_in_site": e.cut_top, "cut_after_base_in_site_bottom": e.cut_bottom}))
            .collect::<Vec<_>>(),
        "log": s.log,
    })
}

fn doc_json(d: &Document) -> J {
    let (undo, redo) = d.undo.steps();
    json!({
        "id": d.id.0,
        "name": d.record.name,
        "length": d.record.seq.len(),
        "topology": topology_name(d.record.topology),
        "features": d.record.features.len(),
        "path": d.path,
        "format": format_name(d.format),
        "dirty": d.dirty,
        "revision": d.revision,
        "selection": d.selection.to_json(),
        "notices": d.notices,
        "enzymes": filter_json(&d.enzymes),
        "show_orfs": d.show_orfs,
        "orf_min_aa": d.orf_min_aa,
        "verifications": d.verifications.len(),
        "undo_steps": undo,
        "redo_steps": redo,
        "header": header_json(&d.record),
    })
}
