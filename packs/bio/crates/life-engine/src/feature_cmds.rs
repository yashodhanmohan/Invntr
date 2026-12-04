//! Features: list, add, edit, delete. Coordinates are 1-based inclusive; a feature's `index` is
//! its place in `feature.list`, counted from 1 like a coordinate (1 is the first feature).

use bench_core::edit::Range;
use bench_core::{Feature, Location, LocationOp, Qualifier, Record, Span, Strand};
use serde_json::{Value as J, json};

use crate::args::{need_ordinal, range, range_len, shown, text};
use crate::commands::{CommandSpec, always, bad};
use crate::{Result, Session, cmd};

/// The ApE qualifiers that carry a feature's display colour
const FWD_COLOR: &str = "ApEinfo_fwdcolor";
const REV_COLOR: &str = "ApEinfo_revcolor";
/// Longest feature key GenBank allows
const MAX_KEY: usize = 15;
/// Longest name or colour accepted
const MAX_NAME: usize = 1000;
const MAX_COLOR: usize = 32;

pub(crate) fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(
            "feature.list",
            "List features",
            [],
            None,
            "{doc?} → [{index, type, name, start, end, strand, location, length, color, qualifiers}]. start/end 1-based inclusive in top-strand order (start > end runs across the origin); null for a location kept as text",
            always,
            list
        ),
        cmd!(
            "feature.add",
            "Add feature",
            [],
            None,
            "{doc?, start, end, strand?: \"+\"|\"-\", type?: \"misc_feature\", name?, color?} → {index, warnings, revision}",
            always,
            add
        ),
        cmd!(
            "feature.edit",
            "Edit feature",
            [],
            None,
            "{doc?, index (1 is the first feature), type?, name?, color? (\"\" removes it), start?, end?, strand?} → {warnings, revision}. start/end only for a one-piece feature",
            always,
            edit
        ),
        cmd!("feature.delete", "Delete feature", [], None, "{doc?, index} (1 is the first feature) → {warnings, revision}", always, delete),
    ]
}

fn list(s: &mut Session, p: &J) -> Result<J> {
    let rec = &s.doc(p)?.record;
    Ok(J::Array(rec.features.iter().enumerate().map(|(i, f)| feature_json(i, f)).collect()))
}

/// The spans in top-strand order (5' to 3' on the forward strand)
pub(crate) fn top_order(f: &Feature) -> Vec<Span> {
    let mut spans = f.location.spans.clone();
    if !spans.is_empty() && spans.iter().all(|s| s.strand == Strand::Reverse) {
        spans.reverse();
    }
    spans
}

fn strand_name(f: &Feature) -> Option<&'static str> {
    let mut it = f.location.spans.iter().map(|s| s.strand);
    let first = it.next()?;
    Some(if it.any(|s| s != first) {
        "mixed"
    } else if first == Strand::Forward {
        "+"
    } else {
        "-"
    })
}

/// `i` is the feature's 0-based place in the record; the JSON shows it 1-based
pub(crate) fn feature_json(i: usize, f: &Feature) -> J {
    let spans = top_order(f);
    json!({
        "index": shown(i),
        "type": f.kind,
        "name": f.label(),
        "start": spans.first().map(|s| s.start.saturating_add(1)),
        "end": spans.last().map(|s| s.end),
        "strand": strand_name(f),
        "location": f.location.to_genbank(),
        "length": f.location.len(),
        "color": f.qualifier(FWD_COLOR),
        "qualifiers": f.qualifiers.iter().map(|q| json!({"key": q.key, "value": q.value})).collect::<Vec<_>>(),
    })
}

pub(crate) fn strand_param(cmd: &str, p: &J) -> Result<Option<Strand>> {
    match text(cmd, p, "strand")? {
        None => Ok(None),
        Some("+") => Ok(Some(Strand::Forward)),
        Some("-") => Ok(Some(Strand::Reverse)),
        Some(s) => Err(bad(cmd, format!("`strand` must be \"+\" or \"-\", not {s:?}"))),
    }
}

fn kind_param(cmd: &str, p: &J) -> Result<Option<String>> {
    let Some(k) = text(cmd, p, "type")? else { return Ok(None) };
    let k = k.trim();
    if k.is_empty() || k.len() > MAX_KEY || !k.bytes().all(|b| b.is_ascii_graphic() && b != b'/' && b != b'"') {
        return Err(bad(cmd, format!("`type` must be a feature key of 1 to {MAX_KEY} letters, digits or _-'*, not {k:?}")));
    }
    Ok(Some(k.to_string()))
}

pub(crate) fn name_param(cmd: &str, p: &J) -> Result<Option<String>> {
    let Some(n) = text(cmd, p, "name")? else { return Ok(None) };
    if n.chars().count() > MAX_NAME || n.chars().any(char::is_control) {
        return Err(bad(cmd, format!("`name` must be at most {MAX_NAME} characters, with no control characters")));
    }
    Ok(Some(n.trim().to_string()))
}

fn color_param(cmd: &str, p: &J) -> Result<Option<String>> {
    let Some(c) = text(cmd, p, "color")? else { return Ok(None) };
    let c = c.trim();
    if c.len() > MAX_COLOR || !c.bytes().all(|b| b.is_ascii_graphic() && b != b'"') {
        return Err(bad(cmd, format!("`color` must be a colour such as \"#31849b\", not {c:?}")));
    }
    Ok(Some(c.to_string()))
}

/// A location for a range (which may run across the origin) on one strand
pub(crate) fn location(r: Range, len: usize, strand: Strand, partial: (bool, bool)) -> Location {
    let span = |start, end| Span { start, end, strand, partial_start: false, partial_end: false, between: false };
    if r.start < r.end {
        let mut s = span(r.start, r.end);
        (s.partial_start, s.partial_end) = partial;
        return Location { spans: vec![s], op: LocationOp::Single, verbatim: None };
    }
    let (head, tail) = (span(r.start, len), span(0, r.end));
    let spans = if strand == Strand::Forward { vec![head, tail] } else { vec![tail, head] };
    Location { spans, op: LocationOp::Join, verbatim: None }
}

pub(crate) fn set_qualifier(f: &mut Feature, key: &str, value: Option<&str>, front: bool) {
    match (f.qualifiers.iter().position(|q| q.key == key), value) {
        (Some(i), Some(v)) => {
            if let Some(q) = f.qualifiers.get_mut(i) {
                q.value = Some(v.to_string());
            }
        }
        (Some(_), None) => f.qualifiers.retain(|q| q.key != key),
        (None, Some(v)) => {
            let q = Qualifier { key: key.to_string(), value: Some(v.to_string()) };
            if front { f.qualifiers.insert(0, q) } else { f.qualifiers.push(q) }
        }
        (None, None) => {}
    }
}

pub(crate) fn set_name(f: &mut Feature, name: &str) {
    set_qualifier(f, "label", if name.is_empty() { None } else { Some(name) }, true);
}

fn set_color(f: &mut Feature, color: &str) {
    let v = if color.is_empty() { None } else { Some(color) };
    set_qualifier(f, FWD_COLOR, v, false);
    set_qualifier(f, REV_COLOR, v, false);
}

fn add(s: &mut Session, p: &J) -> Result<J> {
    const CMD: &str = "feature.add";
    s.doc_id(p)?;
    let strand = strand_param(CMD, p)?.unwrap_or(Strand::Forward);
    let kind = kind_param(CMD, p)?.unwrap_or_else(|| "misc_feature".into());
    let name = name_param(CMD, p)?.unwrap_or_default();
    let color = color_param(CMD, p)?;
    let mut added = 0usize;
    let mut r = s.edit(p, |rec| {
        let r = range(CMD, rec, p)?;
        let mut f = Feature { kind, location: location(r, rec.seq.len(), strand, (false, false)), qualifiers: Vec::new() };
        set_name(&mut f, &name);
        if let Some(c) = &color {
            set_color(&mut f, c);
        }
        rec.features.push(f);
        added = rec.features.len().saturating_sub(1);
        Ok(Vec::new())
    })?;
    r["index"] = json!(shown(added));
    Ok(r)
}

pub(crate) fn feature_mut<'a>(cmd: &str, rec: &'a mut Record, i: usize) -> Result<&'a mut Feature> {
    let n = rec.features.len();
    rec.features.get_mut(i).ok_or_else(|| bad(cmd, format!("there is no feature {} ({n} features, numbered from 1)", shown(i))))
}

fn edit(s: &mut Session, p: &J) -> Result<J> {
    const CMD: &str = "feature.edit";
    s.doc_id(p)?;
    let i = need_ordinal(CMD, p, "index")?;
    let kind = kind_param(CMD, p)?;
    let name = name_param(CMD, p)?;
    let color = color_param(CMD, p)?;
    let strand = strand_param(CMD, p)?;
    let given = |k: &str| p.get(k).is_some_and(|v| !v.is_null());
    let (new_start, new_end) = (given("start"), given("end"));
    s.edit(p, |rec| {
        let len = rec.seq.len();
        let topology = rec.topology;
        let f = feature_mut(CMD, rec, i)?;
        if new_start || new_end {
            let spans = top_order(f);
            let one_piece = spans.len() == 1 || (spans.len() == 2 && f.location.op == LocationOp::Join && wraps(&spans, len));
            if f.location.verbatim.is_some() && !(new_start && new_end) {
                return Err(bad(CMD, "its location is kept as text: give both `start` and `end`"));
            }
            if f.location.verbatim.is_none() && !one_piece {
                return Err(bad(CMD, format!("it has {} pieces; only a one-piece feature's start and end can be changed", spans.len())));
            }
            let start = spans.first().map_or(1, |s| s.start.saturating_add(1));
            let end = spans.last().map_or(1, |s| s.end);
            let q = json!({
                "start": if new_start { p.get("start").cloned().unwrap_or(J::Null) } else { json!(start) },
                "end": if new_end { p.get("end").cloned().unwrap_or(J::Null) } else { json!(end) },
            });
            let r = range_len(CMD, len, topology, &q)?;
            let st = strand.or_else(|| f.location.spans.first().map(|s| s.strand)).unwrap_or(Strand::Forward);
            let partial = if spans.len() == 1 { spans.first().map_or((false, false), |s| (s.partial_start, s.partial_end)) } else { (false, false) };
            f.location = location(r, len, st, partial);
        } else if let Some(st) = strand
            && f.location.verbatim.is_none()
            && f.location.spans.iter().any(|s| s.strand != st)
        {
            f.location.spans.reverse();
            for s in &mut f.location.spans {
                s.strand = st;
            }
        } else if strand.is_some() && f.location.verbatim.is_some() {
            return Err(bad(CMD, "its location is kept as text: give `start` and `end` with the strand"));
        }
        if let Some(k) = kind {
            f.kind = k;
        }
        if let Some(n) = &name {
            set_name(f, n);
        }
        if let Some(c) = &color {
            set_color(f, c);
        }
        Ok(Vec::new())
    })
}

/// Two spans that together run across the origin (`len` then `1`): one piece on a circle
fn wraps(spans: &[Span], len: usize) -> bool {
    matches!(spans, [a, b] if a.end == len && b.start == 0 && a.strand == b.strand)
}

fn delete(s: &mut Session, p: &J) -> Result<J> {
    const CMD: &str = "feature.delete";
    s.doc_id(p)?;
    let i = need_ordinal(CMD, p, "index")?;
    s.edit(p, |rec| {
        feature_mut(CMD, rec, i)?;
        rec.features.remove(i);
        Ok(Vec::new())
    })
}
