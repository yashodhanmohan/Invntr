//! The rule commands: the drawing's rule set as data (`rules.set`, `rules.add`, `rules.remove`,
//! `rules.list`, `rules.export`), the check of the site against it (`rules.check`), and the two
//! measurements behind most rules as commands of their own (`site.distance`, `site.clashes`).
//!
//! The model is `bench_mason_rules`. The architect writes the values; MasonCraft measures and
//! reports. A result never says more than the rule: a rule with nothing to measure is "not
//! checked", not passed.

use bench_draft_doc::{Drawing, Handle};
use bench_mason_rules::{
    Measure, Party, Report, Rule, RuleSet, Selector, Site, Status, VolumeUnit, contained, gap_from, gap_to_boundary, item_overlap, type_docs,
};
use bench_mason_scene::site::{self, Item};
use serde_json::{Value, json};

use super::site::{doc_units, point_json, round};
use super::{CommandSpec, always, bad, str_param};
use crate::{EngineError, Result, Session};

/// The most failed measurements the command line lists after a check.
const MAX_ECHO: usize = 12;

pub fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec::new("rules.set", "Set Rules", run_set)
            .params("{rules: {name?, rules: [rule, …]} | [rule, …]} or {file: path of a .rules.json} replaces the drawing's rule set; {rules: null} clears it. rules.types lists the rule types"),
        CommandSpec::new("rules.add", "Add Rule", run_add).params("{rule: {id, type, …}} adds the rule, in place of the rule with its id"),
        CommandSpec::new("rules.remove", "Remove Rule", run_remove).params("{id}"),
        CommandSpec::new("rules.list", "Rule List", run_list).params("{} → the drawing's rule set").noundo(),
        CommandSpec::new("rules.types", "Rule Types", run_types).params("{} → every rule type, what it checks and its keys").enabled(always).noundo(),
        CommandSpec::new("rules.check", "Check Rules", run_check)
            .menu(&["Site", "Check Rules"])
            .params("{id?: one rule} → status pass | fail | incomplete | no-rules, and per rule its measurements with the limit, the unit and pass or fail")
            .noundo(),
        CommandSpec::new("rules.export", "Export Rules", run_export).params("{path} writes the rule set as a .rules.json file").noundo(),
        CommandSpec::new("site.distance", "Item Distance", run_distance)
            .params("{from: item handle, to: item handle | \"boundary\", measure?: \"edge\" (default) | \"centre\" of the from item} → the nearest distance, in drawing units")
            .noundo(),
        CommandSpec::new("site.clashes", "Find Clashes", run_clashes)
            .menu(&["Site", "Find Clashes"])
            .params("{} → the items that share plan area and level; items that touch, and items inside a building, don't clash")
            .noundo(),
        CommandSpec::new("site.containment", "Containment Capacity", run_containment)
            .menu(&["Site", "Containment Capacity"])
            .params("{unit?: m3|l|ft3|gal|bbl (default m3, or ft3 in feet and inches)} → for each containment: gross, displaced and net capacity, and its largest item (footprint times height)")
            .noundo(),
    ]
}

fn other(msg: String) -> EngineError {
    EngineError::Other(msg)
}

/// The drawing's rule set. Rules text that can't be read is an error, never an empty set.
fn rule_set(d: &Drawing) -> Result<RuleSet> {
    RuleSet::from_text(&d.site_rules).map_err(|m| other(format!("the drawing's rules can't be read: {m}")))
}

fn store(s: &mut Session, set: &RuleSet) -> Result<Value> {
    s.doc_mut()?.site_rules = set.to_text();
    Ok(list_json(set))
}

fn list_json(set: &RuleSet) -> Value {
    let mut v = set.to_json();
    if let Some(o) = v.as_object_mut() {
        o.insert("count".into(), json!(set.rules.len()));
        o.insert("message".into(), json!(format!("{} rule(s) in the drawing", set.rules.len())));
    }
    v
}

#[cfg(not(target_arch = "wasm32"))]
pub(super) fn read_text_file(cmd: &str, path: &str, max: usize) -> Result<String> {
    let bytes = crate::capped_read::read_capped(std::path::Path::new(path), max).map_err(|e| bad(cmd, format!("{path}: {e}")))?;
    String::from_utf8(bytes).map_err(|_| bad(cmd, format!("{path}: not UTF-8 text")))
}

#[cfg(target_arch = "wasm32")]
pub(super) fn read_text_file(cmd: &str, _path: &str, _max: usize) -> Result<String> {
    Err(bad(cmd, "files can't be read in this build; pass the data in the call"))
}

fn run_set(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "rules.set";
    let set = match (str_param(p, "file"), p.get("rules")) {
        (Some(path), None | Some(Value::Null)) => {
            RuleSet::from_text(&read_text_file(CMD, path, bench_mason_rules::MAX_JSON)?).map_err(|m| bad(CMD, format!("{path}: {m}")))?
        }
        (Some(_), Some(_)) => return Err(bad(CMD, "give `rules` or `file`, not both")),
        (None, Some(Value::Null)) => RuleSet::default(),
        (None, Some(v)) => RuleSet::from_json(v).map_err(|m| bad(CMD, m))?,
        (None, None) => return Err(bad(CMD, "`rules` (a rule set, or null to clear) or `file` is required")),
    };
    store(s, &set)
}

fn run_add(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "rules.add";
    let rule = Rule::from_json(p.get("rule").ok_or_else(|| bad(CMD, "`rule` ({id, type, …}) is required"))?, "rule").map_err(|m| bad(CMD, m))?;
    let mut set = rule_set(s.doc()?)?;
    set.put(rule).map_err(|m| bad(CMD, m))?;
    store(s, &set)
}

fn run_remove(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "rules.remove";
    let id = str_param(p, "id").ok_or_else(|| bad(CMD, "`id` is required"))?;
    let mut set = rule_set(s.doc()?)?;
    if !set.remove(id) {
        return Err(bad(CMD, format!("no rule \"{}\" (rules.list shows them)", id.trim())));
    }
    store(s, &set)
}

fn run_list(s: &mut Session, _p: &Value) -> Result<Value> {
    Ok(list_json(&rule_set(s.doc()?)?))
}

fn run_types(_s: &mut Session, _p: &Value) -> Result<Value> {
    let types: Vec<Value> = type_docs().iter().map(|(id, checks, keys)| json!({ "type": id, "checks": checks, "keys": keys })).collect();
    Ok(json!({
        "types": types,
        "common": "id: text, type, citation?: text, note?: text",
        "selector": "{kind?: building|machine|storage|handling|yard|containment, name?: pattern with * and ?, props?: {key: pattern for the value}}; {} takes every item",
        "units": ["m", "mm", "cm", "ft", "in"],
    }))
}

/// Check the drawing against `set`, or against its rule `only`.
pub(super) fn check_doc(d: &Drawing, set: &RuleSet, only: Option<&str>) -> Report {
    let items = site::items(d);
    let plot = site::boundary(d);
    let site = Site {
        items: &items,
        boundary: plot.as_ref().map(|(_, b)| b.as_slice()),
        units_per_metre: site::units_per_metre(d),
        length_unit: doc_units(d),
        area_unit: site::area_unit(d),
    };
    bench_mason_rules::check(set, &site, only)
}

/// The command-line text of a report: its counts, then the failed measurements and the rules
/// that were not checked.
fn report_text(r: &Report) -> String {
    let mut lines = vec![r.message()];
    for res in r.results.iter().filter(|x| x.status != Status::Pass) {
        if res.status == Status::NotChecked {
            lines.push(format!("  {}: not checked, {}", res.id, res.reason));
            continue;
        }
        let v = res.to_json();
        for c in v["checks"].as_array().into_iter().flatten().filter(|c| c["pass"] == false) {
            let party = |p: &Value| p.get("name").and_then(Value::as_str).or(p.as_str()).unwrap_or("?").to_string();
            lines.push(format!(
                "  {}: {} to {}: {} {}, {} {}",
                res.id,
                party(&c["from"]),
                party(&c["to"]),
                c["measured"],
                res.unit,
                res.bound,
                c["limit"]
            ));
        }
    }
    let more = lines.len().saturating_sub(MAX_ECHO + 1);
    lines.truncate(MAX_ECHO + 1);
    if more > 0 {
        lines.push(format!("  … and {more} more (rules.check lists them all)"));
    }
    lines.join("\n")
}

fn run_check(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "rules.check";
    let d = s.doc()?;
    let set = rule_set(d)?;
    let only = str_param(p, "id");
    if let Some(id) = only.filter(|id| set.rule(id).is_none()) {
        return Err(bad(CMD, format!("no rule \"{}\" (rules.list shows them)", id.trim())));
    }
    let report = check_doc(d, &set, only);
    let mut v = report.to_json();
    if let Some(o) = v.as_object_mut() {
        o.insert("units".into(), json!(doc_units(d)));
        o.insert("message".into(), json!(report_text(&report)));
    }
    Ok(v)
}

#[cfg(not(target_arch = "wasm32"))]
fn write_rules_file(cmd: &str, path: &str, text: &str) -> Result<()> {
    std::fs::write(path, text).map_err(|e| bad(cmd, format!("{path}: {e}")))
}

#[cfg(target_arch = "wasm32")]
fn write_rules_file(cmd: &str, path: &str, text: &str) -> Result<()> {
    let name = std::path::Path::new(path).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| path.to_string());
    let deliver = crate::cmd::file::deliver().ok_or_else(|| bad(cmd, "files can't be written in this build; rules.list returns the rule set"))?;
    deliver(&name, "application/json", text.as_bytes()).map_err(|e| bad(cmd, format!("{name}: {e}")))
}

fn run_export(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "rules.export";
    let path = str_param(p, "path").filter(|x| !x.trim().is_empty()).ok_or_else(|| bad(CMD, "`path` is required"))?;
    let set = rule_set(s.doc()?)?;
    let text = serde_json::to_string_pretty(&set.to_json()).map_err(|e| other(e.to_string()))?;
    write_rules_file(CMD, path, &text)?;
    Ok(json!({ "path": path, "count": set.rules.len(), "message": format!("{} rule(s) written to {path}", set.rules.len()) }))
}

// ---------- site.distance, site.clashes ----------

fn item_param(cmd: &str, d: &Drawing, p: &Value, key: &str) -> Result<Item> {
    let v = p.get(key).ok_or_else(|| bad(cmd, format!("`{key}` (an item's handle) is required")))?;
    let h = v
        .as_str()
        .and_then(Handle::parse_hex)
        .or_else(|| v.as_u64().map(Handle))
        .ok_or_else(|| bad(cmd, format!("`{key}`: {v} is not an object handle")))?;
    d.model
        .get(h)
        .and_then(|e| site::item_of(d, h, &e.kind))
        .ok_or_else(|| bad(cmd, format!("`{key}`: {} is not a placed item (place.list shows them)", h.hex())))
}

pub(super) fn item_ref(i: &Item) -> Value {
    json!({ "handle": i.handle.hex(), "name": i.name.trim(), "kind": i.kind.id() })
}

fn run_distance(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "site.distance";
    let d = s.doc()?;
    let from = item_param(CMD, d, p, "from")?;
    let how = match str_param(p, "measure").map(|m| m.trim().to_ascii_lowercase()).as_deref() {
        None | Some("edge") => Measure::Edge,
        Some("centre" | "center") => Measure::Centre,
        Some(_) => return Err(bad(CMD, "`measure` must be \"edge\" or \"centre\"")),
    };
    let units = doc_units(d);
    let no_gap = || other("the two have no outline to measure between".to_string());
    let (gap, to, note) = if str_param(p, "to").is_some_and(|t| t.trim().eq_ignore_ascii_case("boundary")) {
        let (_, plot) = site::boundary(d).ok_or_else(|| bad(CMD, "the site has no plot boundary"))?;
        let (gap, note) = gap_to_boundary(&from, how, &plot).ok_or_else(no_gap)?;
        (gap, json!("boundary"), note)
    } else {
        let to = item_param(CMD, d, p, "to")?;
        let gap = gap_from(&from, how, &to).ok_or_else(no_gap)?;
        let note = if gap.distance > 0.0 || how == Measure::Centre || !item_overlap(&from, &to).overlaps { "" } else { "the footprints overlap" };
        (gap, item_ref(&to), note)
    };
    let dist = round(gap.distance, 6);
    let mut message = format!("Distance = {dist} {units}");
    if !note.is_empty() {
        message.push_str(&format!(" ({note})"));
    }
    Ok(json!({
        "distance": dist,
        "units": units,
        "measure": how.id(),
        "from": item_ref(&from),
        "to": to,
        "points": [point_json(gap.a), point_json(gap.b)],
        "note": note,
        "message": message,
    }))
}

fn run_clashes(s: &mut Session, _p: &Value) -> Result<Value> {
    let d = s.doc()?;
    let set = RuleSet::from_json(&json!([{ "id": "clashes", "type": "no-overlap" }])).map_err(other)?;
    let report = check_doc(d, &set, None);
    let Some(res) = report.results.first() else { return Err(other("the clash check did not run".to_string())) };
    let items = site::items(d).len();
    // No item at all is no clash.
    let found = res.to_json();
    let clashes: Vec<Value> = found["checks"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|c| json!({ "a": c["from"], "b": c["to"], "area": c["measured"], "note": c["note"] }))
        .collect();
    let message = match res.failed {
        0 => format!("No clashes among {items} item(s)"),
        n => format!("{n} clash(es) among {items} item(s)"),
    };
    Ok(json!({ "items": items, "count": res.failed, "listed": clashes.len(), "areaUnits": res.unit, "clashes": clashes, "message": message }))
}

fn run_containment(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "site.containment";
    let d = s.doc()?;
    let unit = match str_param(p, "unit") {
        Some(u) => VolumeUnit::parse(u).ok_or_else(|| bad(CMD, "`unit` must be m3, l, ft3, gal or bbl"))?,
        None if site::area_unit(d) == site::AreaUnit::SquareFoot => VolumeUnit::CubicFoot,
        None => VolumeUnit::CubicMetre,
    };
    let items = site::items(d);
    let plot = site::boundary(d);
    let upm = site::units_per_metre(d);
    let site = Site {
        items: &items,
        boundary: plot.as_ref().map(|(_, b)| b.as_slice()),
        units_per_metre: upm,
        length_unit: doc_units(d),
        area_unit: site::area_unit(d),
    };
    let per = unit.cubic_metres();
    let mut out = Vec::new();
    for c in items.iter().filter(|i| i.kind == bench_mason_scene::Kind::Containment) {
        let mut v = json!({ "containment": item_ref(c), "wallHeight": round(c.height * upm, 6), "items": 0 });
        if let (Some(k), Some(o)) = (contained(&site, c, &Selector::default(), None, 1.0).map_err(other)?, v.as_object_mut()) {
            let largest = match &k.largest_item {
                Party::Item { handle, name } => json!({ "handle": handle.hex(), "name": name, "capacity": round(k.largest / per, 3) }),
                _ => Value::Null,
            };
            o.insert("items".into(), json!(k.items));
            o.insert("gross".into(), json!(round(k.gross / per, 3)));
            o.insert("displaced".into(), json!(round(k.displaced / per, 3)));
            o.insert("net".into(), json!(round(k.net / per, 3)));
            o.insert("largest".into(), largest);
            o.insert("ratio".into(), if k.largest > 0.0 { json!(round(k.net / k.largest, 4)) } else { Value::Null });
            o.insert("wallNeeded".into(), k.wall_needed.map(|w| json!(round(w * upm, 6))).unwrap_or(Value::Null));
        }
        out.push(v);
    }
    let message = match out.as_slice() {
        [] => "The site has no containment (place.item with kind \"containment\" makes one).".to_string(),
        list => list
            .iter()
            .map(|v| match v["net"].as_f64() {
                Some(net) => format!(
                    "{}: net {} {} for a largest item of {} {}",
                    v["containment"]["name"].as_str().unwrap_or("?"),
                    net,
                    unit.id(),
                    v["largest"]["capacity"],
                    unit.id()
                ),
                None => format!("{}: nothing stands in it", v["containment"]["name"].as_str().unwrap_or("?")),
            })
            .collect::<Vec<_>>()
            .join("\n"),
    };
    Ok(json!({ "unit": unit.id(), "lengthUnits": doc_units(d), "count": out.len(), "containments": out, "message": message }))
}
