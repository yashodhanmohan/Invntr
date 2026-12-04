//! The space programme commands: the area each space needs as data in the drawing
//! (`program.set`, `program.list`), and the area statement that sets it against what the site
//! provides (`program.statement`), which can also be drawn as a table in the drawing.
//!
//! The model is `bench_mason_rules::program`. A space is matched to the placed items of its name.

use bench_draft_doc::Drawing;
use bench_mason_rules::program::{Programme, Statement, statement};
use bench_mason_scene::catalog::trim;
use bench_mason_scene::site;
use serde_json::{Value, json};

use super::site::{doc_units, round};
use super::{CommandSpec, bad, find_command, point_param};
use crate::{EngineError, Result, Session};

pub fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec::new("program.set", "Set Space Programme", run_set).params(
            "{spaces: [{name, area | width and depth, allowance?: percent}], unit?: m|mm|cm|ft|in (default: the drawing's)} replaces the programme; {spaces: null} clears it",
        ),
        CommandSpec::new("program.list", "Space Programme", run_list).params("{} → the programme").noundo(),
        CommandSpec::new("program.statement", "Area Statement", run_statement).menu(&["Site", "Area Statement"]).params(
            "{table?: {at: [x, y]} to draw it in the drawing} → per space: base, allowance, required and provided area (the footprints of the items of its name), \
             and whether the required area is met; areas in areaUnits",
        ),
    ]
}

fn other(msg: String) -> EngineError {
    EngineError::Other(msg)
}

/// The drawing's programme. Text that can't be read is an error, never an empty programme.
fn programme(d: &Drawing) -> Result<Option<Programme>> {
    Programme::from_text(&d.site_program).map_err(|m| other(format!("the drawing's space programme can't be read: {m}")))
}

fn list_json(p: Option<&Programme>) -> Value {
    match p {
        Some(p) => {
            let mut v = p.to_json();
            if let Some(o) = v.as_object_mut() {
                o.insert("count".into(), json!(p.spaces.len()));
                o.insert("message".into(), json!(format!("{} space(s) in the programme", p.spaces.len())));
            }
            v
        }
        None => json!({ "unit": null, "spaces": [], "count": 0, "message": "The drawing has no space programme (program.set writes one)." }),
    }
}

fn run_set(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "program.set";
    let spaces = p.get("spaces").ok_or_else(|| bad(CMD, "`spaces` (a list, or null to clear) is required"))?;
    if spaces.is_null() {
        s.doc_mut()?.site_program.clear();
        return Ok(list_json(None));
    }
    let unit = match p.get("unit") {
        None | Some(Value::Null) => json!(doc_units(s.doc()?)),
        Some(u) => u.clone(),
    };
    let prog = Programme::from_json(&json!({ "unit": unit, "spaces": spaces })).map_err(|m| bad(CMD, m))?;
    s.doc_mut()?.site_program = prog.to_json().to_string();
    Ok(list_json(Some(&prog)))
}

fn run_list(s: &mut Session, _p: &Value) -> Result<Value> {
    Ok(list_json(programme(s.doc()?)?.as_ref()))
}

/// Draw a table in the drawing through the `table` command: a title, a header row and rows of
/// text. Returns the table's handle.
pub(super) fn draw_table(s: &mut Session, at: bench_draft_geom::Vec2, title: &str, header: &[&str], rows: &[Vec<String>]) -> Result<Value> {
    let table = find_command("table").ok_or_else(|| other("the table command is not available".to_string()))?;
    let made =
        (table.run)(s, &json!({ "at": [at.x, at.y], "rows": rows.len(), "cols": header.len(), "title": title, "header": header, "cells": rows }))?;
    Ok(made.get("handle").cloned().unwrap_or(Value::Null))
}

/// `table: {at: [x, y]}`: where a command draws its table, when it is asked to.
pub(super) fn table_at(cmd: &str, p: &Value) -> Result<Option<bench_draft_geom::Vec2>> {
    match p.get("table") {
        None | Some(Value::Null) => Ok(None),
        Some(t) => point_param(t, "at").map(Some).ok_or_else(|| bad(cmd, "`table` must be {at: [x, y]}")),
    }
}

fn statement_rows(st: &Statement) -> Vec<Vec<String>> {
    let n = |v: f64| trim(round(v, 2));
    let mut rows: Vec<Vec<String>> = st
        .rows
        .iter()
        .map(|r| {
            let met = match r.met() {
                Some(true) => "yes",
                Some(false) => "no",
                None => "not placed",
            };
            vec![r.name.clone(), n(r.base), n(r.allowance), n(r.required), r.provided.map_or_else(|| "–".to_string(), n), met.to_string()]
        })
        .collect();
    let provided = st.total(|r| r.provided.unwrap_or(0.0));
    rows.push(vec!["Total".into(), n(st.total(|r| r.base)), String::new(), n(st.total(|r| r.required)), n(provided), String::new()]);
    rows
}

fn run_statement(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "program.statement";
    let at = table_at(CMD, p)?;
    let d = s.doc()?;
    let prog = programme(d)?.ok_or_else(|| bad(CMD, "the drawing has no space programme (program.set writes one)"))?;
    let unit = site::area_unit(d);
    let st = statement(&prog, &site::items(d), site::units_per_metre(d), unit);
    let rows: Vec<Value> = st
        .rows
        .iter()
        .map(|r| {
            json!({
                "name": r.name,
                "base": round(r.base, 4),
                "allowance": r.allowance,
                "required": round(r.required, 4),
                "provided": r.provided.map(|a| round(a, 4)),
                "items": r.items,
                "surplus": r.provided.map(|a| round(a - r.required, 4)),
                "met": r.met(),
            })
        })
        .collect();
    let (short, missing) = st.short_and_missing();
    let unprogrammed: Vec<Value> = st.unprogrammed.iter().map(|(name, a)| json!({ "name": name, "area": round(*a, 4) })).collect();
    let au = unit.label();
    let table = match at {
        Some(at) => {
            let header = ["Space", &format!("Base ({au})"), "Allowance (%)", &format!("Required ({au})"), &format!("Provided ({au})"), "Met"];
            draw_table(s, at, "Area statement", &header, &statement_rows(&st))?
        }
        None => Value::Null,
    };
    Ok(json!({
        "areaUnits": au,
        "spaces": rows,
        "totals": {
            "base": round(st.total(|r| r.base), 4),
            "required": round(st.total(|r| r.required), 4),
            "provided": round(st.total(|r| r.provided.unwrap_or(0.0)), 4),
        },
        "short": short,
        "notPlaced": missing,
        "unprogrammed": unprogrammed,
        "table": table,
        "message": format!(
            "Area statement: {} space(s), required {} {au}, provided {} {au}; {short} too small, {missing} not placed",
            st.rows.len(),
            trim(round(st.total(|r| r.required), 2)),
            trim(round(st.total(|r| r.provided.unwrap_or(0.0)), 2)),
        ),
    }))
}
