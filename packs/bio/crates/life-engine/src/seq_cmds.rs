//! Sequence edits, selection, undo and redo, translation and the summary. Coordinates are
//! 1-based inclusive; `at` means "before base `at`".

use bench_bio::{gc_percent, revcomp, translate, translate_feature};
use bench_core::edit;
use bench_core::{Record, Topology};
use bench_formats::MAX_INPUT_BYTES;
use serde_json::{Value as J, json};

use crate::args::{base, bases, flag, gap, ordinal, range, shown, slice};
use crate::commands::{CommandSpec, always, bad};
use crate::document::Selection;
use crate::{Result, Session, cmd};

/// Longest translation `seq.translate` returns, in bases read
const MAX_TRANSLATE: usize = 64 << 20;

/// Most bases `seq.bases` returns in one reply
const MAX_BASES: usize = 16 << 20;

pub(crate) fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(
            "seq.select",
            "Select",
            [],
            None,
            "{doc?, start, end} | {doc?, caret} | {doc?, feature: n} (the nth feature, 1 is the first) | {doc?} (clears) → {selection}. 1-based inclusive; caret is before base `caret` (len+1 = the end); on a circle start > end runs across the origin",
            always,
            select
        ),
        cmd!(
            "seq.insert",
            "Insert bases",
            [],
            None,
            "{doc?, at, bases} → {warnings, revision}. Before 1-based base `at`: 1 prepends, len+1 appends. IUPAC codes and - only; ambiguous or gap letters add an `ambiguous_bases` warning with their count; over 64 MiB of bases is refused",
            always,
            insert
        ),
        cmd!("seq.delete", "Delete bases", [], None, "{doc?, start, end} → {warnings, revision}. 1-based inclusive", always, delete),
        cmd!(
            "seq.replace",
            "Replace bases",
            [],
            None,
            "{doc?, start, end, bases} → {warnings, revision}. 1-based inclusive; letters as seq.insert",
            always,
            replace
        ),
        cmd!("seq.revcomp", "Reverse complement", [], None, "{doc?, start?, end?} → {warnings, revision}. No range: the whole sequence", always, revcomp_cmd),
        cmd!("seq.topology", "Circular / linear", [], None, "{doc?, circular: bool} → {warnings, revision}", always, topology),
        cmd!("seq.origin", "Set origin", [], None, "{doc?, at} → {warnings, revision}. Base `at` (1-based) becomes base 1; circular only", always, origin),
        cmd!("edit.undo", "Undo", [], None, "{doc?} → {revision}", always, undo),
        cmd!("edit.redo", "Redo", [], None, "{doc?} → {revision}", always, redo),
        cmd!(
            "seq.translate",
            "Translate",
            [],
            None,
            "{doc?, start, end, frame?: 1|2|3|-1|-2|-3} | {doc?, feature: n} (1 is the first feature) → {protein, start, end, frame}. Negative frames read the bottom strand from `end`",
            always,
            translate_cmd
        ),
        cmd!(
            "seq.bases",
            "Read bases",
            [],
            None,
            "{doc?, start, end, strand?: \"+\"|\"-\"} → {bases, start, end, length, strand}. 1-based inclusive, as stored; \"-\" returns the reverse complement (the bottom strand, 5' to 3'); on a circle start > end runs across the origin. Changes nothing",
            always,
            bases_cmd
        ),
        cmd!(
            "seq.info",
            "Sequence info",
            [],
            None,
            "{doc?} → {doc, name, length, topology, gc_percent, features, revision, dirty, path, header}",
            always,
            info
        ),
    ]
}

fn select(s: &mut Session, p: &J) -> Result<J> {
    const CMD: &str = "seq.select";
    let doc = s.doc(p)?;
    let rec = &doc.record;
    let sel = if p.get("caret").is_some_and(|v| !v.is_null()) {
        Selection::Caret(gap(CMD, rec, p, "caret")?)
    } else if let Some(i) = ordinal(CMD, p, "feature")? {
        if i >= rec.features.len() {
            return Err(bad(CMD, format!("there is no feature {} ({} features, numbered from 1)", shown(i), rec.features.len())));
        }
        Selection::Feature(i)
    } else if p.get("start").is_some_and(|v| !v.is_null()) || p.get("end").is_some_and(|v| !v.is_null()) {
        Selection::Range(range(CMD, rec, p)?)
    } else {
        Selection::None
    };
    let doc = s.doc_mut(p)?;
    doc.selection = sel;
    Ok(json!({"selection": sel.to_json()}))
}

/// The bases a `seq.insert` or `seq.replace` brings, refused past what a file can hold: a
/// document that long could be saved but never opened again
fn new_bases(cmd: &str, p: &J) -> Result<Vec<u8>> {
    let b = bases(cmd, p, "bases")?;
    if b.len() > MAX_INPUT_BYTES {
        return Err(bad(cmd, format!("`bases` is {} bases; the most one edit takes is {MAX_INPUT_BYTES} (the largest file LifeCraft reads)", b.len())));
    }
    Ok(b)
}

/// Add a warning to an edit's result when the new bases hold ambiguous or other non-base letters
/// (input sanity): `{feature: null, kind: "ambiguous_bases", message}`, also in the session log
fn letters_checked(s: &mut Session, mut out: J, b: &[u8]) -> J {
    if let Some(message) = bench_bio::letters_warning("the new bases", b) {
        s.log(format!("{}{message}", crate::WARNING_PREFIX));
        if let Some(list) = out.get_mut("warnings").and_then(J::as_array_mut) {
            list.push(json!({"feature": J::Null, "kind": "ambiguous_bases", "message": message}));
        }
    }
    out
}

fn insert(s: &mut Session, p: &J) -> Result<J> {
    const CMD: &str = "seq.insert";
    s.doc_id(p)?;
    let b = new_bases(CMD, p)?;
    let out = s.edit(p, |rec| {
        let at = gap(CMD, rec, p, "at")?;
        let len = rec.seq.len();
        if rec.topology == Topology::Circular && at == len && len > 0 {
            // core reads the end of a circle as its start; `len + 1` means append, so insert at the
            // origin and turn the circle so the old first base is first again
            let mut w = edit::insert(rec, 0, &b).map_err(|e| bad(CMD, e.to_string()))?;
            w.extend(edit::set_origin(rec, b.len()).map_err(|e| bad(CMD, e.to_string()))?);
            return Ok(w);
        }
        edit::insert(rec, at, &b).map_err(|e| bad(CMD, e.to_string()))
    })?;
    Ok(letters_checked(s, out, &b))
}

fn delete(s: &mut Session, p: &J) -> Result<J> {
    const CMD: &str = "seq.delete";
    s.doc_id(p)?;
    s.edit(p, |rec| {
        let r = range(CMD, rec, p)?;
        edit::delete(rec, r).map_err(|e| bad(CMD, e.to_string()))
    })
}

fn replace(s: &mut Session, p: &J) -> Result<J> {
    const CMD: &str = "seq.replace";
    s.doc_id(p)?;
    let b = new_bases(CMD, p)?;
    let out = s.edit(p, |rec| {
        let r = range(CMD, rec, p)?;
        edit::replace(rec, r, &b).map_err(|e| bad(CMD, e.to_string()))
    })?;
    Ok(letters_checked(s, out, &b))
}

fn revcomp_cmd(s: &mut Session, p: &J) -> Result<J> {
    const CMD: &str = "seq.revcomp";
    s.doc_id(p)?;
    let given = |k: &str| p.get(k).is_some_and(|v| !v.is_null());
    let whole_seq = match (given("start"), given("end")) {
        (false, false) => true,
        (true, true) => false,
        _ => return Err(bad(CMD, "give both `start` and `end`, or neither for the whole sequence")),
    };
    s.edit(p, |rec| {
        let r = if whole_seq { None } else { Some(range(CMD, rec, p)?) };
        edit::reverse_complement(rec, r).map_err(|e| bad(CMD, e.to_string()))
    })
}

fn topology(s: &mut Session, p: &J) -> Result<J> {
    const CMD: &str = "seq.topology";
    s.doc_id(p)?;
    let circular = flag(CMD, p, "circular")?.ok_or_else(|| bad(CMD, "`circular` (true or false) is required"))?;
    s.edit(p, |rec| Ok(edit::set_topology(rec, if circular { Topology::Circular } else { Topology::Linear })))
}

fn origin(s: &mut Session, p: &J) -> Result<J> {
    const CMD: &str = "seq.origin";
    s.doc_id(p)?;
    s.edit(p, |rec| {
        let at = base(CMD, rec, p, "at")?;
        edit::set_origin(rec, at).map_err(|e| bad(CMD, e.to_string()))
    })
}

fn undo(s: &mut Session, p: &J) -> Result<J> {
    s.step(p, false)
}

fn redo(s: &mut Session, p: &J) -> Result<J> {
    s.step(p, true)
}

fn translate_cmd(s: &mut Session, p: &J) -> Result<J> {
    const CMD: &str = "seq.translate";
    let rec = &s.doc(p)?.record;
    if let Some(i) = ordinal(CMD, p, "feature")? {
        let f = rec.features.get(i).ok_or_else(|| bad(CMD, format!("there is no feature {} ({} features, numbered from 1)", shown(i), rec.features.len())))?;
        let protein = translate_feature(rec, f).map_err(|e| bad(CMD, e.to_string()))?;
        return Ok(json!({"protein": String::from_utf8_lossy(&protein), "feature": shown(i)}));
    }
    let r = range(CMD, rec, p)?;
    let frame = match p.get("frame").filter(|v| !v.is_null()) {
        None => 1,
        Some(v) => match v.as_i64() {
            Some(f @ (1..=3 | -3..=-1)) => f,
            _ => return Err(bad(CMD, format!("`frame` must be 1, 2, 3, -1, -2 or -3, not {v}"))),
        },
    };
    let mut bases = slice(rec, r);
    if bases.len() > MAX_TRANSLATE {
        return Err(bad(CMD, format!("{} bases is too long to translate at once", bases.len())));
    }
    if frame < 0 {
        bases = revcomp(&bases);
    }
    let skip = usize::try_from(frame.unsigned_abs().saturating_sub(1)).unwrap_or(0);
    let protein = translate(bases.get(skip..).unwrap_or_default(), bench_bio::STANDARD);
    Ok(json!({"protein": String::from_utf8_lossy(&protein), "start": r.start.saturating_add(1), "end": r.end, "frame": frame}))
}

fn bases_cmd(s: &mut Session, p: &J) -> Result<J> {
    const CMD: &str = "seq.bases";
    let rec = &s.doc(p)?.record;
    let r = range(CMD, rec, p)?;
    let minus = match p.get("strand").filter(|v| !v.is_null()) {
        None => false,
        Some(v) => match v.as_str() {
            Some("+") => false,
            Some("-") => true,
            _ => return Err(bad(CMD, format!("`strand` must be \"+\" or \"-\", not {v}"))),
        },
    };
    let mut out = slice(rec, r);
    if out.len() > MAX_BASES {
        return Err(bad(CMD, format!("{} bases is too many for one reply (the most is {MAX_BASES}); read it in parts", out.len())));
    }
    let length = out.len();
    if minus {
        out = revcomp(&out);
    }
    Ok(json!({
        "bases": String::from_utf8_lossy(&out),
        "start": r.start.saturating_add(1),
        "end": r.end,
        "length": length,
        "strand": if minus { "-" } else { "+" },
    }))
}

fn info(s: &mut Session, p: &J) -> Result<J> {
    let d = s.doc(p)?;
    Ok(json!({
        "doc": d.id.0,
        "name": d.record.name,
        "length": d.record.seq.len(),
        "topology": topology_name(d.record.topology),
        "gc_percent": gc_percent(&d.record.seq),
        "features": d.record.features.len(),
        "revision": d.revision,
        "dirty": d.dirty,
        "path": d.path,
        "header": header_json(&d.record),
    }))
}

pub(crate) fn topology_name(t: Topology) -> &'static str {
    match t {
        Topology::Linear => "linear",
        Topology::Circular => "circular",
    }
}

/// The record's header blocks as `[{keyword, value}]`, without the position markers the GenBank
/// reader keeps in the same list (`FEATURES`, `ORIGIN`)
pub(crate) fn header_json(rec: &Record) -> J {
    J::Array(rec.header.blocks.iter().filter(|(k, _)| k != "FEATURES" && k != "ORIGIN").map(|(k, v)| json!({"keyword": k, "value": v})).collect())
}
