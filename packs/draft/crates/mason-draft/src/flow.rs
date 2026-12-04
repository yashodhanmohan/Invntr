//! The flow commands: the from-to table of what moves between the items (`flow.set`,
//! `flow.list`), the distance it costs on the layout (`flow.chart`, `flow.total`), a study by
//! tables with fixed locations (`flow.locations`, `flow.assign`), and the seeded search for a
//! cheaper layout or assignment (`layout.search`).
//!
//! The model is `bench_mason_flow`. Things are matched to placed items by name, letter case
//! ignored. A study is the architect's data; MasonCraft measures it and searches, and says a
//! search result is a good layout, not a proven best one.

use std::collections::BTreeMap;

use bench_draft_doc::{Drawing, Handle};
use bench_mason_flow::search::{self, Arrange, Arranged, Assigned, Block};
use bench_mason_flow::{Locations, Metric, Pairs, Study, Total, csv_matrix, key, site_total, table_total};
use bench_draft_geom::{Mat3, Vec2};
use bench_mason_rules::{RuleSet, measure};
use bench_mason_scene::Kind;
use bench_mason_scene::site::{self, Item};
use serde_json::{Value, json};

use super::program::draw_table;
use super::rules::{check_doc, read_text_file};
use super::site::{doc_units, point_json, round};
use super::{CommandSpec, bad, bool_or, point_req, size_param, str_param};
use crate::{EngineError, Result, Session};

/// The most pairs a total lists.
const MAX_LISTED: usize = 200;
/// The most options one search returns.
const MAX_OPTIONS: usize = 10;

pub fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec::new("flow.set", "Set Flows", run_set).params(
            "{flows: [{from, to, value}, …] | [[from, to, value], …] | {names, values: square table}, unit?} or {file: CSV table with a header row and a name column} \
             replaces the from-to table (things are matched to items by name); {flows: null} clears it",
        ),
        CommandSpec::new("flow.locations", "Set Flow Locations", run_locations)
            .params("{names, values: square table of distances, unit?} or {file: CSV table} sets the fixed locations of a study by tables; {locations: null} removes them"),
        CommandSpec::new("flow.assign", "Assign To Locations", run_assign).params("{assignment: {thing: location, …}}"),
        CommandSpec::new("flow.list", "Flow Study", run_list).params("{} → the study: flows, locations, assignment").noundo(),
        CommandSpec::new("flow.table", "Flow Table", run_table)
            .params("{at: [x, y], what?: assignment (default when things are assigned) | flows} draws the study's table in the drawing"),
        CommandSpec::new("flow.chart", "From-To Chart", run_chart)
            .params("{metric?: rectilinear (default) | straight} → the distance between the centres of every two placed items, in drawing units")
            .noundo(),
        CommandSpec::new("flow.total", "Flow Total", run_total)
            .menu(&["Site", "Flow Total"])
            .params(
                "{metric?: rectilinear | straight, pairs?: flows (default: flow × distance) | all (every pair of items once, unweighted), by?: site | tables, top?: pairs listed} \
                 → the total, its dearest pairs, and the names it could not place",
            )
            .noundo(),
        CommandSpec::new("layout.search", "Search Layout", run_search).params(
            "{seed?: whole number (default 1), options?: 1–10 (default 3), iterations?, apply?: bool (default true: the best option), by?: site | tables; \
             on a site: metric?, pairs?, step?: smallest move (default the grid), gap?: least gap between items, fixed?: [handles that stay], turn?: bool (default true)} \
             → ranked options and the total before and after. A heuristic: a good layout, not a proven best one; the same seed gives the same result",
        ),
    ]
}

fn other(msg: String) -> EngineError {
    EngineError::Other(msg)
}

/// The drawing's study. Text that can't be read is an error, never an empty study.
fn study(d: &Drawing) -> Result<Study> {
    Study::from_text(&d.site_flows).map_err(|m| other(format!("the drawing's flow study can't be read: {m}")))
}

fn store(s: &mut Session, study: &Study) -> Result<Value> {
    s.doc_mut()?.site_flows = study.to_text();
    Ok(list_json(study))
}

fn list_json(study: &Study) -> Value {
    let mut v = study.to_json();
    if let Some(o) = v.as_object_mut() {
        let names = study.names();
        let locations = study.locations.as_ref().map_or(0, |l| l.names.len());
        o.insert(
            "message".into(),
            json!(format!(
                "{} flow(s) between {} thing(s), {} location(s), {} assigned",
                study.flows.len(),
                names.len(),
                locations,
                study.assignment.len()
            )),
        );
        o.insert("things".into(), json!(names));
    }
    v
}

fn metric_param(cmd: &str, p: &Value) -> Result<Metric> {
    match str_param(p, "metric") {
        None => Ok(Metric::Rectilinear),
        Some(m) => Metric::parse(m).ok_or_else(|| bad(cmd, "`metric` must be rectilinear or straight")),
    }
}

/// A square table from `file` (CSV) or from `names` and `values` in `v`.
fn table_param(cmd: &str, p: &Value, v: &Value) -> Result<Value> {
    match str_param(p, "file") {
        Some(path) => {
            let m = csv_matrix(&read_text_file(cmd, path, bench_mason_flow::MAX_JSON)?).map_err(|e| bad(cmd, format!("{path}: {e}")))?;
            Ok(json!({ "names": m.names, "values": m.values }))
        }
        None => Ok(v.clone()),
    }
}

fn run_set(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "flow.set";
    let mut st = study(s.doc()?)?;
    let flows = match (str_param(p, "file"), p.get("flows")) {
        (Some(_), Some(f)) if !f.is_null() => return Err(bad(CMD, "give `flows` or `file`, not both")),
        (None, None) => return Err(bad(CMD, "`flows` (a list, a table, or null to clear) or `file` is required")),
        (_, f) => table_param(CMD, p, f.unwrap_or(&Value::Null))?,
    };
    let unit = p.get("unit").cloned().unwrap_or_else(|| json!(st.unit));
    let read = Study::from_json(&json!({ "flows": flows, "unit": unit })).map_err(|m| bad(CMD, m))?;
    st.flows = read.flows;
    st.unit = read.unit;
    store(s, &st)
}

fn run_locations(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "flow.locations";
    let mut st = study(s.doc()?)?;
    if p.get("locations").is_some_and(Value::is_null) {
        st.locations = None;
        st.assignment.clear();
        return store(s, &st);
    }
    let mut table = table_param(CMD, p, p)?;
    if let (Some(o), Some(u)) = (table.as_object_mut(), p.get("unit")) {
        o.insert("unit".into(), u.clone());
    }
    if let Some(o) = table.as_object_mut() {
        o.remove("file");
    }
    let locations = Locations::from_json(&table, "locations").map_err(|m| bad(CMD, m))?;
    // An assignment to a location that is gone is dropped with it.
    st.assignment.retain(|_, at| locations.index(at).is_some());
    st.locations = Some(locations);
    store(s, &st)
}

fn run_assign(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "flow.assign";
    let mut st = study(s.doc()?)?;
    st.assign(p.get("assignment").ok_or_else(|| bad(CMD, "`assignment` ({thing: location, …}) is required"))?).map_err(|m| bad(CMD, m))?;
    store(s, &st)
}

fn run_list(s: &mut Session, _p: &Value) -> Result<Value> {
    Ok(list_json(&study(s.doc()?)?))
}

fn run_table(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "flow.table";
    let at = point_req(CMD, p, "at")?;
    let st = study(s.doc()?)?;
    let what = match str_param(p, "what").map(|w| w.trim().to_ascii_lowercase()).as_deref() {
        None if st.assignment.is_empty() => "flows",
        None | Some("assignment") => "assignment",
        Some("flows") => "flows",
        Some(_) => return Err(bad(CMD, "`what` must be assignment or flows")),
    };
    let number = |v: f64| bench_mason_scene::catalog::trim(round(v, 2));
    let handle = if what == "assignment" {
        if st.assignment.is_empty() {
            return Err(bad(CMD, "nothing is assigned yet (flow.assign or layout.search sets the assignment)"));
        }
        let rows: Vec<Vec<String>> = st.assignment.iter().map(|(thing, at)| vec![thing.clone(), at.clone()]).collect();
        let title = match table_total(&st) {
            Ok(t) if t.missing.is_empty() => format!("Assignment: flow total {}", number(t.total)),
            _ => "Assignment".to_string(),
        };
        draw_table(s, at, &title, &["Thing", "Location"], &rows)?
    } else {
        if st.flows.is_empty() {
            return Err(bad(CMD, "the drawing has no flows (flow.set writes them)"));
        }
        let rows: Vec<Vec<String>> = st.flows.iter().take(5_000).map(|f| vec![f.from.clone(), f.to.clone(), number(f.value)]).collect();
        let flow = if st.unit.is_empty() { "Flow".to_string() } else { format!("Flow ({})", st.unit) };
        draw_table(s, at, "Flows", &["From", "To", &flow], &rows)?
    };
    Ok(json!({ "handle": handle, "what": what }))
}

/// The placed items a study can name: each name with its item's centre. A name two items share
/// can't be told apart, so it is an error when the study uses it.
fn places(cmd: &str, items: &[Item], st: &Study, every: bool) -> Result<Vec<(String, Vec2)>> {
    let mut by_name: BTreeMap<String, Vec<&Item>> = BTreeMap::new();
    for i in items.iter().filter(|i| !i.name.trim().is_empty()) {
        by_name.entry(key(&i.name)).or_default().push(i);
    }
    if let Some(n) = st.names().into_iter().find(|n| by_name.get(&key(n)).is_some_and(|v| v.len() > 1)) {
        return Err(bad(
            cmd,
            format!("{} items are named \"{n}\": a flow can't tell them apart (place.set renames one)", by_name.get(&key(&n)).map_or(0, Vec::len)),
        ));
    }
    let used: std::collections::BTreeSet<String> = st.names().iter().map(|n| key(n)).collect();
    Ok(items.iter().filter(|i| every || used.contains(&key(&i.name))).map(|i| (i.name.trim().to_string(), centre(i))).collect())
}

/// The point flows run to and from: the middle of the item's footprint.
fn centre(i: &Item) -> Vec2 {
    i.bounds().map_or(i.position, |(lo, hi)| (lo + hi) * 0.5)
}

fn run_chart(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "flow.chart";
    let metric = metric_param(CMD, p)?;
    let d = s.doc()?;
    let items = site::items(d);
    if items.len() > bench_mason_flow::MAX_NAMES {
        return Err(bad(CMD, format!("a chart takes at most {} items", bench_mason_flow::MAX_NAMES)));
    }
    let at: Vec<Vec2> = items.iter().map(centre).collect();
    let values: Vec<Vec<f64>> = at.iter().map(|a| at.iter().map(|b| round(metric.distance(*a, *b), 6)).collect()).collect();
    Ok(json!({
        "metric": metric.id(),
        "units": doc_units(d),
        "names": items.iter().map(|i| i.name.trim()).collect::<Vec<_>>(),
        "handles": items.iter().map(|i| i.handle.hex()).collect::<Vec<_>>(),
        "values": values,
    }))
}

/// Whether a call measures the study by its tables: asked for with `by`, or else when the study
/// has locations.
fn by_tables(cmd: &str, p: &Value, st: &Study) -> Result<bool> {
    match str_param(p, "by").map(|b| b.trim().to_ascii_lowercase()).as_deref() {
        None => Ok(st.locations.is_some()),
        Some("tables") if st.locations.is_some() => Ok(true),
        Some("tables") => Err(bad(cmd, "the study has no locations (flow.locations sets them)")),
        Some("site") => Ok(false),
        Some(_) => Err(bad(cmd, "`by` must be site or tables")),
    }
}

fn pairs_param(cmd: &str, p: &Value) -> Result<Pairs> {
    match str_param(p, "pairs").map(|b| b.trim().to_ascii_lowercase()).as_deref() {
        None | Some("flows") => Ok(Pairs::Flows),
        Some("all") => Ok(Pairs::All),
        Some(_) => Err(bad(cmd, "`pairs` must be flows or all")),
    }
}

fn total_json(t: &Total, top: usize) -> Value {
    let pairs: Vec<Value> = t
        .pairs
        .iter()
        .take(top)
        .map(|c| json!({ "from": c.from, "to": c.to, "flow": c.flow, "distance": round(c.distance, 6), "cost": round(c.cost(), 6) }))
        .collect();
    json!({ "total": round(t.total, 6), "pairs": t.pairs.len(), "listed": pairs.len(), "dearest": pairs, "missing": t.missing })
}

/// The total of the drawing's study on its site.
fn total_on_site(cmd: &str, d: &Drawing, st: &Study, metric: Metric, pairs: Pairs) -> Result<Total> {
    let items = site::items(d);
    if pairs == Pairs::Flows && st.flows.is_empty() {
        return Err(bad(cmd, "the drawing has no flows (flow.set writes them; `pairs: \"all\"` measures every pair of items)"));
    }
    if pairs == Pairs::All && items.len() > 5_000 {
        return Err(bad(cmd, "`pairs: \"all\"` takes at most 5,000 items"));
    }
    Ok(site_total(st, &places(cmd, &items, st, pairs == Pairs::All)?, metric, pairs))
}

fn run_total(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "flow.total";
    let d = s.doc()?;
    let st = study(d)?;
    let top = p.get("top").and_then(Value::as_u64).map_or(20, |n| n as usize).min(MAX_LISTED);
    let (total, mut v) = if by_tables(CMD, p, &st)? {
        let t = table_total(&st).map_err(|m| bad(CMD, m))?;
        let unit = st.locations.as_ref().map(|l| l.unit.clone()).unwrap_or_default();
        (t, json!({ "by": "tables", "distanceUnits": unit }))
    } else {
        let (metric, pairs) = (metric_param(CMD, p)?, pairs_param(CMD, p)?);
        let t = total_on_site(CMD, d, &st, metric, pairs)?;
        (t, json!({ "by": "site", "metric": metric.id(), "pairs": if pairs == Pairs::All { "all" } else { "flows" }, "distanceUnits": doc_units(d) }))
    };
    let mut message = format!("Flow total = {}", round(total.total, 6));
    if !total.missing.is_empty() {
        message.push_str(&format!(" ({} name(s) not placed, their flows left out: {})", total.missing.len(), total.missing.join(", ")));
    }
    if let (Some(o), Value::Object(t)) = (v.as_object_mut(), total_json(&total, top)) {
        o.extend(t);
        o.insert("flowUnits".into(), json!(st.unit));
        o.insert("message".into(), json!(message));
    }
    Ok(v)
}

// ---------- layout.search ----------

/// What every search takes.
struct SearchParams {
    seed: u64,
    options: usize,
    iterations: Option<usize>,
    apply: bool,
}

fn search_params(cmd: &str, p: &Value) -> Result<SearchParams> {
    let whole = |key: &str, lo: u64, hi: u64| match p.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v
            .as_u64()
            .filter(|n| (lo..=hi).contains(n))
            .map(Some)
            .ok_or_else(|| bad(cmd, format!("`{key}` must be a whole number from {lo} to {hi}"))),
    };
    Ok(SearchParams {
        seed: whole("seed", 0, u64::MAX)?.unwrap_or(1),
        options: whole("options", 1, MAX_OPTIONS as u64)?.unwrap_or(3) as usize,
        iterations: whole("iterations", 1, 100_000_000)?.map(|n| n as usize),
        apply: bool_or(p, "apply", true),
    })
}

fn run_search(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "layout.search";
    let st = study(s.doc()?)?;
    let params = search_params(CMD, p)?;
    if by_tables(CMD, p, &st)? { search_tables(s, st, &params) } else { search_site(s, p, &st, &params) }
}

/// Search the assignment of a study by tables.
fn search_tables(s: &mut Session, mut st: Study, params: &SearchParams) -> Result<Value> {
    const CMD: &str = "layout.search";
    let locations = st.locations.clone().ok_or_else(|| bad(CMD, "the study has no locations"))?;
    let things = st.names();
    let n = locations.names.len();
    if things.is_empty() {
        return Err(bad(CMD, "the study has no flows (flow.set writes them)"));
    }
    if things.len() > n {
        return Err(bad(CMD, format!("{} things don't fit {n} locations", things.len())));
    }
    // Things that are fewer than the locations are padded with idle ones, which cost nothing.
    let mut padded = things.clone();
    padded.extend((things.len()..n).map(|i| format!("\u{0}idle {i}")));
    let flow = st.flow_matrix(&padded);
    let before = if st.assignment.is_empty() { None } else { table_total(&st).ok().filter(|t| t.missing.is_empty()).map(|t| t.total) };
    // Enough swaps for a study of some thirty things to reach its best known total on most seeds.
    let iterations = params.iterations.unwrap_or(5_000 * n);
    let found: Vec<Assigned> = search::assign(&flow, &locations.distances, params.seed, iterations, params.options);
    let assignment = |a: &Assigned| -> serde_json::Map<String, Value> {
        things.iter().zip(&a.perm).filter_map(|(t, l)| locations.names.get(*l).map(|l| (t.clone(), json!(l)))).collect()
    };
    let options: Vec<Value> =
        found.iter().enumerate().map(|(i, a)| json!({ "rank": i + 1, "total": round(a.cost, 6), "assignment": assignment(a) })).collect();
    let best = found.first().ok_or_else(|| other("the search found no assignment".to_string()))?;
    if params.apply {
        st.assign(&Value::Object(assignment(best))).map_err(other)?;
        s.doc_mut()?.site_flows = st.to_text();
    }
    Ok(json!({
        "by": "tables",
        "seed": params.seed,
        "iterations": iterations,
        "exact": n <= 8,
        "before": before.map(|b| round(b, 6)),
        "total": round(best.cost, 6),
        "applied": params.apply,
        "distanceUnits": locations.unit,
        "options": options,
        "message": format!("Best total = {} ({} option(s), seed {}){}", round(best.cost, 6), options.len(), params.seed, if params.apply { "; assignment set" } else { "" }),
    }))
}

/// One item as the search sees it.
struct Piece {
    handle: Handle,
    name: String,
    block: Block,
    /// The outline it must stay in: the building or containment it stands in, else the plot.
    home: Option<Vec<Vec2>>,
    /// The buildings and containments with things in them that it does not stand in, as
    /// lower-left and upper-right corners: it keeps out of them.
    keep_out: Vec<(Vec2, Vec2)>,
}

fn handles_param(cmd: &str, p: &Value, key: &str) -> Result<Vec<Handle>> {
    match p.get(key) {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(Value::Array(a)) => a
            .iter()
            .map(|v| {
                v.as_str()
                    .and_then(Handle::parse_hex)
                    .or_else(|| v.as_u64().map(Handle))
                    .ok_or_else(|| bad(cmd, format!("`{key}`: {v} is not an object handle")))
            })
            .collect(),
        Some(_) => Err(bad(cmd, format!("`{key}` must be a list of item handles"))),
    }
}

/// Whether an item stands square to the axes, so a quarter turn keeps it so.
fn square_on(i: &Item) -> bool {
    let quarter = i.rotation.rem_euclid(std::f64::consts::FRAC_PI_2);
    quarter.min(std::f64::consts::FRAC_PI_2 - quarter) < 1e-9
}

/// The items as pieces: the ones that hold others stay, and are obstacles to all but what they
/// hold; every other item is a block that keeps to its home.
fn pieces(items: &[Item], plot: Option<&[Vec2]>, fixed: &[Handle], turn: bool) -> Vec<Piece> {
    let holds = |outer: &Item, inner: &Item| {
        matches!(outer.kind, Kind::Building | Kind::Containment)
            && outer.handle != inner.handle
            && inner.kind != Kind::Containment
            && !(outer.kind == inner.kind)
            && measure::shape_inside(&outer.footprint, bench_mason_rules::shape(inner))
    };
    // A building or containment with something in it is a home, not a piece.
    let homes: Vec<&Item> = items.iter().filter(|i| items.iter().any(|o| holds(i, o))).collect();
    let mut out = Vec::new();
    for i in items.iter().filter(|i| !homes.iter().any(|h| h.handle == i.handle)) {
        let Some((lo, hi)) = i.bounds() else { continue };
        let home = homes
            .iter()
            .filter(|o| holds(o, i))
            .min_by(|a, b| a.area().total_cmp(&b.area()))
            .map(|o| o.footprint.clone())
            .or_else(|| plot.map(<[Vec2]>::to_vec));
        let keep_out = homes.iter().filter(|o| !holds(o, i)).filter_map(|o| o.bounds()).collect();
        let block = Block {
            centre: (lo + hi) * 0.5,
            half: (hi - lo) * 0.5,
            fixed: fixed.contains(&i.handle),
            turns: turn && i.round.is_none() && square_on(i),
        };
        out.push(Piece { handle: i.handle, name: i.name.trim().to_string(), block, home, keep_out });
    }
    out
}

/// The weight between every two pieces: their flows both ways, or one for every pair.
fn weights(st: &Study, pieces: &[Piece], pairs: Pairs) -> Vec<Vec<f64>> {
    let n = pieces.len();
    match pairs {
        Pairs::All => (0..n).map(|i| (0..n).map(|j| if i < j { 1.0 } else { 0.0 }).collect()).collect(),
        Pairs::Flows => st.flow_matrix(&pieces.iter().map(|p| p.name.clone()).collect::<Vec<_>>()),
    }
}

fn search_site(s: &mut Session, p: &Value, st: &Study, params: &SearchParams) -> Result<Value> {
    const CMD: &str = "layout.search";
    let (metric, pairs) = (metric_param(CMD, p)?, pairs_param(CMD, p)?);
    let d = s.doc()?;
    let before = total_on_site(CMD, d, st, metric, pairs)?;
    let items = site::items(d);
    let plot = site::boundary(d).map(|(_, b)| b);
    let fixed = handles_param(CMD, p, "fixed")?;
    let pieces = pieces(&items, plot.as_deref(), &fixed, bool_or(p, "turn", true));
    if pieces.len() > 2_000 {
        return Err(bad(CMD, "a search takes at most 2,000 items"));
    }
    if !pieces.iter().any(|x| !x.block.fixed) {
        return Err(bad(CMD, "no item is free to move"));
    }
    let step = match size_param(CMD, p, "step", false)? {
        Some(v) => v,
        None => Some(d.header.snap_unit().x).filter(|v| v.is_finite() && *v > 0.0).unwrap_or(site::units_per_metre(d)),
    };
    let gap = size_param(CMD, p, "gap", true)?.unwrap_or(0.0);
    let weights = weights(st, &pieces, pairs);
    let blocks: Vec<Block> = pieces.iter().map(|x| x.block).collect();
    // A piece may stand where its box is inside its home; without a plot, anywhere.
    let inside = |i: usize, lo: Vec2, hi: Vec2| {
        let Some(piece) = pieces.get(i) else { return false };
        let clear = |(olo, ohi): &(Vec2, Vec2)| {
            lo.x >= ohi.x + gap - 1e-9 || hi.x <= olo.x - gap + 1e-9 || lo.y >= ohi.y + gap - 1e-9 || hi.y <= olo.y - gap + 1e-9
        };
        piece.keep_out.iter().all(clear)
            && piece.home.as_deref().is_none_or(|home| measure::contains(home, &[lo, Vec2::new(hi.x, lo.y), hi, Vec2::new(lo.x, hi.y)]))
    };
    let iterations = params.iterations.unwrap_or(20_000 + 4_000 * pieces.len());
    let how = Arrange { seed: params.seed, iterations, options: params.options, step, gap, metric };
    let found: Vec<Arranged> = search::arrange(&blocks, &weights, &inside, &how);
    let best = found.first().ok_or_else(|| other("the search found no layout".to_string()))?;
    let moves = |a: &Arranged| -> Vec<Value> {
        pieces
            .iter()
            .zip(&a.places)
            .filter(|(x, (at, turned))| *turned || !at.near(x.block.centre, 1e-9))
            .map(|(x, (at, turned))| json!({ "handle": x.handle.hex(), "name": x.name, "at": point_json(*at), "turned": turned }))
            .collect()
    };
    let options: Vec<Value> = found.iter().enumerate().map(|(i, a)| json!({ "rank": i + 1, "total": round(a.cost, 6), "moves": moves(a) })).collect();
    let (total, units) = (best.cost, doc_units(d));
    // The search never makes the layout dearer: with no gain, nothing moves.
    let gained = total < before.total - 1e-9;
    if params.apply && gained {
        let d = s.doc_mut()?;
        for (x, (at, turned)) in pieces.iter().zip(&best.places) {
            let mut m = Mat3::translate(*at - x.block.centre);
            if *turned {
                m = m.then(Mat3::rotate_about(*at, std::f64::consts::FRAC_PI_2));
            }
            if *turned || !at.near(x.block.centre, 1e-9) {
                d.modify_entity(x.handle, |e| e.kind.transform(&m))?;
            }
        }
    }
    let applied = params.apply && gained;
    let d = s.doc()?;
    let clashes = RuleSet::from_json(&json!([{ "id": "clashes", "type": "no-overlap" }]))
        .ok()
        .map(|set| check_doc(d, &set, None))
        .and_then(|r| r.results.first().map(|x| x.failed));
    let saved = if before.total > 0.0 { round((before.total - total) / before.total, 4) } else { 0.0 };
    Ok(json!({
        "by": "site",
        "seed": params.seed,
        "iterations": iterations,
        "metric": metric.id(),
        "pairs": if pairs == Pairs::All { "all" } else { "flows" },
        "step": step,
        "gap": gap,
        "distanceUnits": units,
        "before": round(before.total, 6),
        "total": round(total, 6),
        "saved": saved,
        "applied": applied,
        "clashes": clashes,
        "missing": before.missing,
        "options": options,
        "message": format!(
            "Flow total {} → {} ({} % less, {} option(s), seed {}){}",
            round(before.total, 6),
            round(total, 6),
            round(saved * 100.0, 2),
            options.len(),
            params.seed,
            if applied { "; layout changed" } else { "" }
        ),
    }))
}
