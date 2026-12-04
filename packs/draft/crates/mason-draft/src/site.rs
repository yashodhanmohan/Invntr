//! The site commands: the plot, its grid, and placing and arranging catalogue items.
//!
//! The model is `bench_mason_scene::site`; this file gives it JSON forms and prompts. Every length a
//! command takes or returns (positions, sizes, levels, clearances, the grid) is in drawing units,
//! so a site drawn in feet is placed in feet. Areas are in m² in a metric drawing and in ft² in an
//! imperial one (`areaUnits`). Only the catalogue's own sizes are in metres. The model keeps
//! sizes and levels in metres; the conversion happens here, at the edge.

use bench_draft_doc::color::{Color, Rgb};
use bench_draft_doc::{Common, Drawing, Entity, EntityKind, HVal, Handle, LwPolyline};
use bench_draft_geom::{Mat3, PolyVertex, Vec2, shoelace};
use bench_mason_scene::catalog::{self, CATALOG, CatalogItem, Kind};
use bench_mason_scene::site::{self, AreaUnit, Item, ItemSpec};
use serde_json::{Value, json};

use super::machines::{SelOutcome, SelectPhase, SelectRun, number};
use super::{CommandSpec, always, bad, bool_or, f64_or, point_param, point_req, points_param, size_param, str_param, targets};
use crate::snap::{grid_frame, grid_snap};
use crate::{Accept, EngineError, Input, Interactive, Prompt, Result, Session, Step, View};

/// The most items one `place.batch` call places.
const MAX_BATCH: usize = 10_000;
/// The longest side of a plot `site.new` draws, in metres.
const MAX_PLOT: f64 = 100_000.0;
/// The widest grid spacing, in metres.
const MAX_GRID: f64 = 1_000.0;
/// How near the cursor an edge of another item pulls the ghost flush, in pixels.
const FLUSH_PX: f64 = 8.0;

pub fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec::new("site.new", "New Site", run_new)
            .menu(&["Site", "New Site"])
            .params("{units?: \"m\"|\"mm\"|\"cm\"|\"ft\"|\"in\" (default m), size?: [width, depth] of a rectangular plot, grid?: spacing (default 1 m, or 1 ft in feet and inches); lengths in those units}")
            .enabled(always)
            .noundo(),
        CommandSpec::new("site.boundary", "Plot Boundary", run_boundary)
            .menu(&["Site", "Plot Boundary"])
            .params("{points: [[x, y], …]} draws it | {handle} makes that closed polyline the boundary | {largest: true} takes the largest closed polyline | {} reports it")
            .interactive(|_| Ok(Box::new(BoundaryM::default()))),
        CommandSpec::new("site.grid", "Site Grid", run_grid)
            .menu(&["Site", "Site Grid"])
            .params("{spacing?: drawing units, on?: bool} sets the snap and display grid | {} reports it")
            .interactive(|_| Ok(Box::new(GridM))),
        CommandSpec::new("site.info", "Site Information", run_info).menu(&["Site", "Site Information"]).params("{} → areas in areaUnits (m² metric, ft² imperial), ratios 0–1, counts").noundo(),
        CommandSpec::new("place.item", "Place Item", run_place)
            .menu(&["Site", "Place Item"])
            .alias(&["place"])
            .params(
                "{item: catalogue id | kind: building|machine|storage|handling|yard|containment with width and depth (or diameter, for a round item), at: [x, y] centre, \
                 rotation?: degrees, base?, name?, width?, depth?, height?, clearance?, shape?: rect|round, props?: {key: value}} — every length in drawing units",
            )
            .interactive(|_| Ok(Box::new(PlaceM::default()))),
        CommandSpec::new("place.batch", "Place Items", run_batch).params("{items: [place.item params, …]} — all or none, one undo step"),
        CommandSpec::new("place.catalog", "Item Catalogue", run_catalog).params("{kind?} → the catalogue, sizes in metres").enabled(always).noundo(),
        CommandSpec::new("place.list", "Item List", run_list).params("{} → every placed item").noundo(),
        CommandSpec::new("place.set", "Set Item Properties", run_set)
            .params(
                "{handles?, name?, props?: {key: text | number | true | false | null to remove}, width?, depth?, diameter?, height?, clearance?} — on each placed item among the objects. \
                 A new size places the item again where it stands, so its handle changes (`items[].handle`, `was`)",
            ),
        CommandSpec::new("place.rotate", "Rotate Items", run_rotate)
            .menu(&["Site", "Rotate Items"])
            .params("{handles?, angle?: degrees (default 90)} — each item about its own centre")
            .interactive(|_| Ok(Box::new(SelectRun::new("place.rotate", "PLACE.ROTATE")))),
        CommandSpec::new("place.align", "Align Items", run_align)
            .menu(&["Site", "Align Items"])
            .params("{handles?, edge: left|right|top|bottom|center|middle}")
            .interactive(|_| Ok(Box::new(ArrangeM::new("place.align", "PLACE.ALIGN")))),
        CommandSpec::new("place.distribute", "Distribute Items", run_distribute)
            .menu(&["Site", "Distribute Items"])
            .params("{handles?, axis: horizontal|vertical} — equal gaps, the end items stay")
            .interactive(|_| Ok(Box::new(ArrangeM::new("place.distribute", "PLACE.DISTRIBUTE")))),
    ]
}

fn other(msg: String) -> EngineError {
    EngineError::Other(msg)
}

/// A number for JSON: two decimals are enough for areas and ratios read by people and agents.
/// Never -0.
pub(super) fn round(v: f64, places: i32) -> f64 {
    let k = 10f64.powi(places);
    let r = (v * k).round() / k + 0.0;
    if r.is_finite() { r } else { 0.0 }
}

/// Drawing units in one side of the drawing's area unit.
fn area_side(d: &Drawing) -> (AreaUnit, f64) {
    let unit = site::area_unit(d);
    (unit, site::units_per_metre(d) * unit.side_metres())
}

pub(super) fn point_json(p: Vec2) -> Value {
    json!([p.x, p.y])
}

// ---------- site.new ----------

fn run_new(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "site.new";
    let units = str_param(p, "units").unwrap_or("m").trim().to_ascii_lowercase();
    let code = match units.as_str() {
        "m" | "metre" | "metres" | "meter" | "meters" => 6,
        "mm" | "millimetre" | "millimetres" | "millimeter" | "millimeters" => 4,
        "cm" | "centimetre" | "centimetres" | "centimeter" | "centimeters" => 5,
        "ft" | "foot" | "feet" => 2,
        "in" | "inch" | "inches" => 1,
        _ => return Err(bad(CMD, "`units` must be m, mm, cm, ft or in")),
    };
    let size = match p.get("size") {
        None | Some(Value::Null) => None,
        Some(_) => Some(
            point_param(p, "size").filter(|v| v.x > 0.0 && v.y > 0.0).ok_or_else(|| bad(CMD, "`size` must be [width, depth], each more than 0"))?,
        ),
    };
    let grid = size_param(CMD, p, "grid", false)?;
    let index = s.new_drawing(!matches!(code, 1 | 2));
    s.doc_mut()?.header.set("INSUNITS", HVal::Int(code));
    let (_, side) = area_side(s.doc()?);
    let upm = site::units_per_metre(s.doc()?);
    if size.is_some_and(|v| v.x / upm > MAX_PLOT || v.y / upm > MAX_PLOT) {
        return Err(bad(CMD, format!("`size`: each side must be at most {MAX_PLOT} m")));
    }
    let grid = grid.unwrap_or(side);
    if grid / upm > MAX_GRID {
        return Err(bad(CMD, format!("`grid` must be at most {MAX_GRID} m")));
    }
    set_grid(s, grid)?;
    s.settings.snapmode = true;
    s.settings.gridmode = true;
    let mut boundary = Value::Null;
    match size {
        Some(size) => {
            let (w, d) = (size.x, size.y);
            let h = site::set_boundary(s.doc_mut()?, &[Vec2::ZERO, Vec2::new(w, 0.0), Vec2::new(w, d), Vec2::new(0.0, d)]).map_err(other)?;
            boundary = json!(h.hex());
            s.zoom_extents()?;
        }
        // No plot yet: show a hectare or so about the origin's first quadrant.
        None => s.state_mut()?.set_view_quiet(View { center: Vec2::new(60.0, 40.0) * upm, height: 100.0 * upm, twist: 0.0 }),
    }
    s.touch();
    Ok(json!({ "index": index, "units": unit_name(code), "unitsPerMetre": upm, "grid": round(grid, 6), "boundary": boundary }))
}

fn unit_name(code: i64) -> &'static str {
    match code {
        1 => "in",
        2 => "ft",
        4 => "mm",
        5 => "cm",
        6 => "m",
        _ => "other",
    }
}

/// The name of the drawing's units, as `site.new` takes it.
pub(super) fn doc_units(d: &Drawing) -> &'static str {
    match d.header.i64("INSUNITS", 0) {
        0 if d.header.i64("MEASUREMENT", 0) == 1 => "mm",
        0 => "in",
        code => unit_name(code),
    }
}

// ---------- site.grid ----------

/// Set the snap and the display grid to one square spacing, in drawing units.
fn set_grid(s: &mut Session, spacing: f64) -> Result<()> {
    crate::sysvars::set(s, "SNAPUNIT", &json!([spacing, spacing]))?;
    crate::sysvars::set(s, "GRIDUNIT", &json!([spacing, spacing]))
}

fn run_grid(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "site.grid";
    let upm = site::units_per_metre(s.doc()?);
    let spacing = size_param(CMD, p, "spacing", false)?;
    if let Some(v) = spacing {
        if v / upm > MAX_GRID {
            return Err(bad(CMD, format!("`spacing` must be at most {MAX_GRID} m")));
        }
        set_grid(s, v)?;
    }
    if let Some(on) = p.get("on").and_then(Value::as_bool).or(spacing.map(|_| true)) {
        s.settings.snapmode = on;
        s.settings.gridmode = on;
    }
    s.touch();
    let now = s.doc()?.header.snap_unit().x;
    let units = doc_units(s.doc()?);
    let on = s.settings.snapmode;
    Ok(json!({
        "spacing": round(now, 6),
        "units": units,
        "on": on,
        "message": format!("Grid {} {units}, snap {}", catalog::trim(now), if on { "on" } else { "off" }),
    }))
}

/// "Specify grid spacing in m or [ON/OFf] <1>:" (in the drawing's units).
struct GridM;

impl Interactive for GridM {
    fn name(&self) -> &'static str {
        "SITE.GRID"
    }
    fn prompt(&self, s: &Session) -> Prompt {
        let now = s.doc().map(|d| d.header.snap_unit().x).unwrap_or(1.0);
        let units = s.doc().map(doc_units).unwrap_or("m");
        Prompt::new(format!("Specify grid spacing in {units}"), Accept::NUMBER).kw(&["ON", "OFf"]).default(catalog::trim(now))
    }
    fn input(&mut self, s: &mut Session, i: Input) -> Result<Step> {
        let params = match &i {
            Input::Keyword(k) if k.eq_ignore_ascii_case("on") => json!({ "on": true }),
            Input::Keyword(k) if k.eq_ignore_ascii_case("off") => json!({ "on": false }),
            Input::Text(t) => match number(t).filter(|v| *v > 0.0) {
                Some(v) => json!({ "spacing": v }),
                None => {
                    s.echo("Requires a spacing above 0, or an option keyword.".to_string());
                    return Ok(Step::Continue);
                }
            },
            Input::Enter | Input::Cancel => return Ok(Step::Done),
            _ => return Ok(Step::Continue),
        };
        let r = run_grid(s, &params)?;
        echo_message(s, &r);
        Ok(Step::Done)
    }
}

fn echo_message(s: &mut Session, r: &Value) {
    if let Some(m) = r.get("message").and_then(Value::as_str) {
        s.echo(m.to_string());
    }
}

// ---------- site.boundary ----------

fn boundary_json(d: &Drawing) -> Value {
    let (unit, side) = area_side(d);
    match site::boundary(d) {
        Some((h, pts)) => {
            let area = shoelace(&pts).abs() / (side * side);
            json!({
                "handle": h.hex(),
                "vertices": pts.len(),
                "area": round(area, 2),
                "areaUnits": unit.label(),
                "message": format!("Plot boundary: {} corners, {} {}", pts.len(), catalog::trim(round(area, 2)), unit.label()),
            })
        }
        None => json!({ "handle": null, "vertices": 0, "area": null, "message": "The site has no plot boundary." }),
    }
}

fn run_boundary(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "site.boundary";
    if p.get("points").is_some_and(|v| !v.is_null()) {
        let pts = points_param(p, "points").ok_or_else(|| bad(CMD, "`points` must be an array of [x, y]"))?;
        site::set_boundary(s.doc_mut()?, &pts).map_err(|m| bad(CMD, m))?;
    } else if p.get("handle").is_some_and(|v| !v.is_null()) || p.get("handles").is_some_and(|v| !v.is_null()) {
        let h = targets(s, p)?.first().copied().ok_or_else(|| bad(CMD, "`handle` names no object"))?;
        site::adopt_boundary(s.doc_mut()?, h).map_err(|m| bad(CMD, m))?;
    } else if bool_or(p, "largest", false) {
        let h = site::largest_outline(s.doc()?).ok_or_else(|| bad(CMD, "the drawing has no closed polyline to take as the boundary"))?;
        site::adopt_boundary(s.doc_mut()?, h).map_err(|m| bad(CMD, m))?;
    }
    Ok(boundary_json(s.doc()?))
}

/// "Specify first corner of the plot or [Object/Largest]:", then "Specify next corner or
/// [Close/Undo]:" until Close or Enter.
#[derive(Default)]
struct BoundaryM {
    pts: Vec<Vec2>,
    /// Picking the closed polyline to take (Object).
    object: Option<SelectPhase>,
}

impl BoundaryM {
    fn finish(&self, s: &mut Session, params: &Value) -> Result<Step> {
        let r = run_boundary(s, params)?;
        echo_message(s, &r);
        Ok(Step::Done)
    }
    fn close(&self, s: &mut Session) -> Result<Step> {
        if self.pts.len() < 3 {
            s.echo("A plot boundary needs three corners.");
            return Ok(Step::Continue);
        }
        self.finish(s, &json!({ "points": self.pts.iter().map(|p| point_json(*p)).collect::<Vec<_>>() }))
    }
}

impl Interactive for BoundaryM {
    fn name(&self) -> &'static str {
        "SITE.BOUNDARY"
    }
    fn prompt(&self, _s: &Session) -> Prompt {
        match (&self.object, self.pts.last()) {
            (Some(_), _) => Prompt::new("Select a closed polyline", Accept::SELECT),
            (None, None) => Prompt::new("Specify first corner of the plot", Accept::POINT).kw(&["Object", "Largest"]),
            (None, Some(last)) => Prompt::new("Specify next corner", Accept::POINT).kw(&["Close", "Undo"]).base(*last),
        }
    }
    fn input(&mut self, s: &mut Session, i: Input) -> Result<Step> {
        if let Some(sel) = &mut self.object {
            return match sel.feed(s, &i)? {
                SelOutcome::More => Ok(Step::Continue),
                SelOutcome::Empty => Ok(Step::Done),
                SelOutcome::Done(hs) => {
                    s.set_selection(Vec::new());
                    let r = self.finish(s, &json!({ "handles": hs.iter().map(|h| h.hex()).collect::<Vec<_>>() }));
                    // Not a closed polyline: say why and ask again.
                    if let Err(EngineError::BadParams { msg, .. }) = &r {
                        s.echo(msg.clone());
                        self.object = Some(SelectPhase::single());
                        return Ok(Step::Continue);
                    }
                    r
                }
            };
        }
        match i {
            Input::Point(p) => {
                // The model keeps this many points of an outline; a point picked twice counts once.
                if self.pts.len() < 4_096 && !self.pts.last().is_some_and(|l| l.near(p, 1e-9)) {
                    self.pts.push(p);
                }
                Ok(Step::Continue)
            }
            Input::Keyword(k) => match k.to_ascii_lowercase().as_str() {
                "object" => {
                    self.object = Some(SelectPhase::single());
                    Ok(Step::Continue)
                }
                "largest" => match self.finish(s, &json!({ "largest": true })) {
                    Err(EngineError::BadParams { msg, .. }) => {
                        s.echo(msg);
                        Ok(Step::Continue)
                    }
                    r => r,
                },
                "close" => self.close(s),
                "undo" => {
                    self.pts.pop();
                    Ok(Step::Continue)
                }
                _ => Ok(Step::Continue),
            },
            Input::Enter if self.pts.is_empty() => Ok(Step::Done),
            Input::Enter => self.close(s),
            _ => Ok(Step::Continue),
        }
    }
    fn preview(&self, _s: &Session, cursor: Vec2) -> Vec<EntityKind> {
        if self.object.is_some() || self.pts.is_empty() {
            return Vec::new();
        }
        let mut pts = self.pts.clone();
        pts.push(cursor);
        vec![outline(&pts, pts.len() > 2)]
    }
}

fn outline(pts: &[Vec2], closed: bool) -> EntityKind {
    EntityKind::LwPolyline(LwPolyline {
        vertices: pts.iter().copied().map(PolyVertex::new).collect(),
        closed,
        const_width: 0.0,
        elevation: 0.0,
        plinegen: false,
    })
}

// ---------- site.info, place.catalog, place.list ----------

fn run_info(s: &mut Session, _p: &Value) -> Result<Value> {
    let d = s.doc()?;
    let upm = site::units_per_metre(d);
    let items = site::items(d);
    let plot = site::boundary(d);
    let unit = site::area_unit(d);
    let au = unit.label();
    let k = site::kpi_of(&items, plot.as_ref().map(|(_, b)| b.as_slice()), upm, unit);
    let kinds: serde_json::Map<String, Value> =
        Kind::ALL.iter().map(|kind| (kind.id().to_string(), json!(items.iter().filter(|i| i.kind == *kind).count()))).collect();
    let area = |v: Option<f64>| v.map(|a| json!(round(a, 2))).unwrap_or(Value::Null);
    let ratio = |v: Option<f64>| v.map(|a| json!(round(a, 4))).unwrap_or(Value::Null);
    let sq = |a: f64| format!("{} {au}", catalog::trim(round(a, 2)));
    let pc = |r: f64| format!("{} %", catalog::trim(r * 100.0));
    let dash = || "–".to_string();
    let message = format!(
        "Plot {}  Built-up {}  Coverage {}  Open {}  Floor use {}  Items {}  Outside {}",
        k.plot_area.map_or_else(dash, sq),
        sq(k.built_up),
        k.coverage.map_or_else(dash, pc),
        k.open_area.map_or_else(dash, sq),
        k.floor_used.map_or_else(dash, pc),
        k.items,
        k.outside,
    );
    Ok(json!({
        "units": doc_units(d),
        "unitsPerMetre": upm,
        "areaUnits": au,
        "boundary": plot.map(|(h, _)| json!(h.hex())).unwrap_or(Value::Null),
        "plotArea": area(k.plot_area),
        "builtUp": round(k.built_up, 2),
        "footprints": round(k.footprints, 2),
        "coverage": ratio(k.coverage),
        "openArea": area(k.open_area),
        "floorUsed": ratio(k.floor_used),
        "items": k.items,
        "outside": k.outside,
        "kinds": kinds,
        "message": message,
    }))
}

fn catalog_json(c: &CatalogItem) -> Value {
    json!({
        "item": c.id,
        "kind": c.kind.id(),
        "name": c.name,
        "width": c.width,
        "depth": c.depth,
        "height": c.height,
        "clearance": c.clearance,
        "shape": shape_name(c.round),
    })
}

fn run_catalog(_s: &mut Session, p: &Value) -> Result<Value> {
    let kind = match str_param(p, "kind") {
        Some(k) => {
            Some(Kind::parse(k).ok_or_else(|| bad("place.catalog", "`kind` must be building, machine, storage, handling, yard or containment"))?)
        }
        None => None,
    };
    let items: Vec<Value> = CATALOG.iter().filter(|c| kind.is_none_or(|k| c.kind == k)).map(catalog_json).collect();
    Ok(json!({ "units": "m", "items": items }))
}

/// One placed item; lengths in drawing units (`upm` per metre), the area in the area unit of
/// side `side` drawing units.
fn item_json(i: &Item, upm: f64, side: f64) -> Value {
    json!({
        "handle": i.handle.hex(),
        "kind": i.kind.id(),
        "name": i.name,
        "block": i.block,
        "at": point_json(i.position),
        "rotation": round(i.rotation.to_degrees(), 6),
        "base": round(i.base * upm, 6),
        "height": round(i.height * upm, 6),
        "clearance": round(i.clearance * upm, 6),
        "area": round(i.area() / (side * side), 2),
        "shape": shape_name(i.round.is_some()),
        "diameter": i.round.map(|(_, r)| round(2.0 * r, 6)),
        "props": i.props,
    })
}

fn run_list(s: &mut Session, _p: &Value) -> Result<Value> {
    let d = s.doc()?;
    let upm = site::units_per_metre(d);
    let (unit, side) = area_side(d);
    let items: Vec<Value> = site::items(d).iter().map(|i| item_json(i, upm, side)).collect();
    Ok(json!({ "count": items.len(), "units": doc_units(d), "areaUnits": unit.label(), "items": items }))
}

// ---------- place.item, place.batch ----------

/// One item to place, read from JSON and checked.
struct Placement {
    spec: ItemSpec,
    at: Vec2,
    rotation: f64,
    base: f64,
}

/// The item a JSON entry names, with its lengths (given in drawing units, `upm` per metre) turned
/// into the metres the model keeps.
fn spec_param(cmd: &str, p: &Value, upm: f64) -> Result<ItemSpec> {
    let mut spec = match (str_param(p, "item"), str_param(p, "kind")) {
        (Some(id), _) => {
            ItemSpec::from(catalog::find(id).ok_or_else(|| bad(cmd, format!("no catalogue item \"{}\" (place.catalog lists them)", id.trim())))?)
        }
        (None, Some(kind)) => {
            let kind = Kind::parse(kind).ok_or_else(|| bad(cmd, "`kind` must be building, machine, storage, handling, yard or containment"))?;
            ItemSpec {
                kind,
                name: kind.noun().to_string(),
                width: 0.0,
                depth: 0.0,
                height: 3.0,
                clearance: 0.0,
                round: false,
                props: Default::default(),
            }
        }
        (None, None) => return Err(bad(cmd, "`item` (a catalogue id) or `kind` with `width` and `depth` is required")),
    };
    if let Some(name) = str_param(p, "name") {
        spec.name = name.to_string();
    }
    for (key, slot) in [("width", &mut spec.width), ("depth", &mut spec.depth), ("height", &mut spec.height), ("clearance", &mut spec.clearance)] {
        match p.get(key) {
            None | Some(Value::Null) => {}
            Some(v) => *slot = v.as_f64().ok_or_else(|| bad(cmd, format!("`{key}` must be a number (drawing units)")))? / upm,
        }
    }
    match str_param(p, "shape").map(|t| t.trim().to_ascii_lowercase()).as_deref() {
        None => {}
        Some("round") => spec.round = true,
        Some("rect" | "rectangle") => spec.round = false,
        Some(_) => return Err(bad(cmd, "`shape` must be \"rect\" or \"round\"")),
    }
    match p.get("diameter") {
        None | Some(Value::Null) => {}
        Some(v) => {
            spec.width = v.as_f64().ok_or_else(|| bad(cmd, "`diameter` must be a number (drawing units)"))? / upm;
            spec.depth = spec.width;
            spec.round = true;
        }
    }
    // A round item given by `width` alone: that is its diameter.
    if spec.round && p.get("depth").is_none_or(Value::is_null) {
        spec.depth = spec.width;
    }
    if let Some(v) = p.get("props").filter(|v| !v.is_null()) {
        for (k, v) in props_param(cmd, v)? {
            match v {
                Some(v) => spec.props.insert(k, v),
                None => spec.props.remove(&k),
            };
        }
    }
    spec.check().map_err(|m| bad(cmd, m))?;
    Ok(spec)
}

/// `props`: an object of key to text, number or true/false; null takes a property away.
fn props_param(cmd: &str, v: &Value) -> Result<Vec<(String, Option<String>)>> {
    let o = v.as_object().ok_or_else(|| bad(cmd, "`props` must be an object such as {\"class\": \"IB\"}"))?;
    o.iter()
        .map(|(k, v)| {
            let value = match v {
                Value::Null => None,
                Value::String(s) => Some(s.trim().to_string()),
                Value::Number(n) => Some(n.to_string()),
                Value::Bool(b) => Some(b.to_string()),
                _ => return Err(bad(cmd, format!("`props.{k}` must be text, a number, true or false"))),
            };
            Ok((site::prop_key(k), value))
        })
        .collect()
}

fn placement(cmd: &str, p: &Value, upm: f64) -> Result<Placement> {
    if !p.is_object() {
        return Err(bad(cmd, "an item is an object such as {\"item\": \"cnc-3x2\", \"at\": [10, 20]}"));
    }
    let spec = spec_param(cmd, p, upm)?;
    let at = point_req(cmd, p, "at")?;
    let num = |key: &str| match p.get(key) {
        None | Some(Value::Null) => Ok(0.0),
        Some(v) => v.as_f64().filter(|x| x.is_finite()).ok_or_else(|| bad(cmd, format!("`{key}` must be a number"))),
    };
    Ok(Placement { spec, at, rotation: num("rotation")?.to_radians(), base: num("base")? / upm })
}

fn placed_json(h: Handle, pl: &Placement, upm: f64) -> Value {
    json!({
        "handle": h.hex(),
        "kind": pl.spec.kind.id(),
        "name": pl.spec.name.trim(),
        "block": pl.spec.block_name(),
        "at": point_json(pl.at),
        "rotation": round(pl.rotation.to_degrees(), 6),
        "width": round(pl.spec.width * upm, 6),
        "depth": round(pl.spec.depth * upm, 6),
        "base": round(pl.base * upm, 6),
        "height": round(pl.spec.height * upm, 6),
        "shape": shape_name(pl.spec.round),
        "props": pl.spec.props,
    })
}

fn shape_name(round: bool) -> &'static str {
    if round { "round" } else { "rect" }
}

fn run_place(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "place.item";
    let upm = site::units_per_metre(s.doc()?);
    let pl = placement(CMD, p, upm)?;
    let h = site::place(s.doc_mut()?, &pl.spec, pl.at, pl.rotation, pl.base).map_err(|m| bad(CMD, m))?;
    Ok(placed_json(h, &pl, upm))
}

fn run_batch(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "place.batch";
    let list = p.get("items").and_then(Value::as_array).ok_or_else(|| bad(CMD, "`items` (an array of place.item params) is required"))?;
    if list.len() > MAX_BATCH {
        return Err(bad(CMD, format!("one call places at most {MAX_BATCH} items")));
    }
    // Read everything before the drawing changes: a bad entry places nothing.
    let upm = site::units_per_metre(s.doc()?);
    let mut todo = Vec::with_capacity(list.len());
    for (n, v) in list.iter().enumerate() {
        todo.push(placement(CMD, v, upm).map_err(|e| match e {
            EngineError::BadParams { msg, .. } => bad(CMD, format!("items[{n}]: {msg}")),
            e => e,
        })?);
    }
    let before = s.state()?.doc.clone();
    let mut placed = Vec::with_capacity(todo.len());
    for (n, pl) in todo.iter().enumerate() {
        match site::place(s.doc_mut()?, &pl.spec, pl.at, pl.rotation, pl.base) {
            Ok(h) => placed.push(placed_json(h, pl, upm)),
            Err(m) => {
                s.state_mut()?.doc = before;
                return Err(bad(CMD, format!("items[{n}]: {m}")));
            }
        }
    }
    Ok(json!({ "placed": placed.len(), "items": placed }))
}

/// "Enter item name or [?]:", then "Specify position or [Rotate/Item]:" again and again: every
/// point places one more of the item, until Enter.
#[derive(Default)]
struct PlaceM {
    spec: Option<ItemSpec>,
    /// Radians.
    rotation: f64,
    /// The footprints of the items on the site, as lower-left and upper-right corners: the ghost
    /// goes flush against them.
    others: Vec<(Vec2, Vec2)>,
}

impl PlaceM {
    fn take_item(&mut self, s: &mut Session, text: &str) {
        let t = text.trim();
        if t == "?" {
            for kind in Kind::ALL {
                let ids: Vec<&str> = CATALOG.iter().filter(|c| c.kind == kind).map(|c| c.id).collect();
                s.echo(format!("{}: {}", kind.label(), ids.join(", ")));
            }
            return;
        }
        match catalog::find(t) {
            Some(c) => self.spec = Some(ItemSpec::from(c)),
            None => s.echo(format!("No catalogue item \"{t}\". Enter ? for the list.")),
        }
    }

    /// Where the item lands when dropped at `p`: with snap on, the footprint's lower-left corner
    /// on the grid (so sizes that are not twice the spacing still line up), and then an edge flush
    /// against a near item's edge.
    fn landing(&self, s: &Session, spec: &ItemSpec, p: Vec2) -> Vec2 {
        let Ok(d) = s.doc() else { return p };
        let half = spec.half_extent(site::units_per_metre(d), self.rotation);
        let mut at = p;
        if s.settings.snapmode {
            let (origin, angle) = grid_frame(d);
            at = grid_snap(p - half, d.header.snap_unit(), origin, angle) + half;
        }
        let reach = s.pixel_size() * FLUSH_PX;
        if !(reach.is_finite() && reach > 0.0) {
            return at;
        }
        // The smallest pull along each axis, from the items the ghost is next to.
        let (mut dx, mut dy): (Option<f64>, Option<f64>) = (None, None);
        let nearer = |best: &mut Option<f64>, pull: f64| {
            if pull.abs() <= reach && best.is_none_or(|b| pull.abs() < b.abs()) {
                *best = Some(pull);
            }
        };
        let (lo, hi) = (at - half, at + half);
        let near = reach + 2.0 * half.x.max(half.y);
        for (olo, ohi) in &self.others {
            if lo.x > ohi.x + near || hi.x < olo.x - near || lo.y > ohi.y + near || hi.y < olo.y - near {
                continue;
            }
            for pull in [olo.x - lo.x, ohi.x - hi.x, ohi.x - lo.x, olo.x - hi.x] {
                nearer(&mut dx, pull);
            }
            for pull in [olo.y - lo.y, ohi.y - hi.y, ohi.y - lo.y, olo.y - hi.y] {
                nearer(&mut dy, pull);
            }
        }
        let out = at + Vec2::new(dx.unwrap_or(0.0), dy.unwrap_or(0.0));
        if out.is_finite() { out } else { at }
    }

    fn read_others(&mut self, s: &Session) {
        self.others = s.doc().map(|d| site::items(d).iter().filter_map(Item::bounds).collect()).unwrap_or_default();
    }
}

impl Interactive for PlaceM {
    fn name(&self) -> &'static str {
        "PLACE"
    }
    fn begin(&mut self, s: &mut Session) -> Result<Step> {
        self.read_others(s);
        Ok(Step::Continue)
    }
    fn prompt(&self, _s: &Session) -> Prompt {
        match &self.spec {
            None => Prompt::new("Enter item name", Accept::TEXT).kw(&["?"]),
            Some(spec) => Prompt::new(
                format!(
                    "{} {} m at {}°: specify position",
                    spec.name,
                    catalog::shape_label(spec.width, spec.depth, spec.round),
                    catalog::trim(self.rotation.to_degrees())
                ),
                Accept::POINT_OR_NUMBER,
            )
            .kw(&["Rotate", "Item"]),
        }
    }
    fn input(&mut self, s: &mut Session, i: Input) -> Result<Step> {
        let Some(spec) = self.spec.clone() else {
            match i {
                Input::Text(t) | Input::Keyword(t) => self.take_item(s, &t),
                Input::Enter => return Ok(Step::Done),
                _ => {}
            }
            return Ok(Step::Continue);
        };
        match i {
            Input::Point(p) => {
                // A click lands where the ghost shows it; a typed position is taken as it is.
                let at = if p.near(s.cursor, 1e-9) { self.landing(s, &spec, p) } else { p };
                let h = site::place(s.doc_mut()?, &spec, at, self.rotation, 0.0).map_err(other)?;
                let d = s.doc()?;
                if let Some(b) = d.model.get(h).and_then(|e| site::item_of(d, h, &e.kind)).and_then(|i| i.bounds()) {
                    self.others.push(b);
                }
                Ok(Step::Continue)
            }
            Input::Keyword(k) if k.eq_ignore_ascii_case("rotate") => {
                self.rotation = (self.rotation + std::f64::consts::FRAC_PI_2).rem_euclid(std::f64::consts::TAU);
                Ok(Step::Continue)
            }
            Input::Keyword(k) if k.eq_ignore_ascii_case("item") => {
                self.spec = None;
                Ok(Step::Continue)
            }
            // A number turns the item to that angle; a catalogue name changes the item.
            Input::Text(t) => {
                match t.trim().parse::<f64>().ok().filter(|v| v.is_finite() && v.abs() <= 1e6) {
                    Some(deg) => self.rotation = deg.to_radians().rem_euclid(std::f64::consts::TAU),
                    None => self.take_item(s, &t),
                }
                Ok(Step::Continue)
            }
            Input::Enter => Ok(Step::Done),
            _ => Ok(Step::Continue),
        }
    }
    fn preview_objects(&self, s: &Session, cursor: Vec2) -> Vec<Entity> {
        let (Some(spec), Ok(d)) = (&self.spec, s.doc()) else { return Vec::new() };
        let upm = site::units_per_metre(d);
        let at = self.landing(s, spec, cursor);
        let ghost = |pts: Vec<Vec2>, [r, g, b]: [u8; 3]| Entity {
            handle: Handle(0),
            common: Common { color: Color::True(Rgb(r, g, b)), ..Common::default() },
            kind: outline(&pts, true),
        };
        let mut out = vec![ghost(spec.footprint(upm, at, self.rotation), spec.kind.color())];
        let halo = spec.halo(upm, at, self.rotation);
        if !halo.is_empty() {
            out.push(ghost(halo, site::CLEARANCE_COLOR));
        }
        out
    }
}

// ---------- place.rotate, place.align, place.distribute ----------

/// The placed items among the targets of a call, in the order given.
fn target_items(s: &Session, p: &Value) -> Result<Vec<Item>> {
    let d = s.doc()?;
    Ok(targets(s, p)?.into_iter().filter_map(|h| d.model.get(h).and_then(|e| site::item_of(d, h, &e.kind))).collect())
}

fn shift(d: &mut Drawing, h: Handle, by: Vec2) -> Result<()> {
    if by == Vec2::ZERO || !by.is_finite() {
        return Ok(());
    }
    Ok(d.modify_entity(h, |e| e.kind.transform(&Mat3::translate(by)))?)
}

/// Set the value of an item's attribute, adding the attribute (after the pattern of its kind
/// attribute) when its block has none.
fn set_attrib(ins: &mut bench_draft_doc::Insert, tag: &str, value: &str) {
    if let Some(a) = ins.attribs.iter_mut().find(|a| a.tag.eq_ignore_ascii_case(tag)) {
        a.text.value = value.to_string();
    } else if let Some(mut a) = ins.attribs.iter().find(|a| a.tag.eq_ignore_ascii_case(site::TAG_KIND)).cloned() {
        a.tag = tag.to_string();
        a.text.value = value.to_string();
        a.invisible = true;
        ins.attribs.push(a);
    }
}

/// The size keys of `place.set`.
const SIZE_KEYS: [&str; 6] = ["width", "depth", "diameter", "height", "clearance", "shape"];

fn run_set(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "place.set";
    let resize = SIZE_KEYS.iter().any(|k| p.get(k).is_some_and(|v| !v.is_null()));
    if !resize && p.get("name").is_none_or(Value::is_null) && p.get("props").is_none_or(Value::is_null) {
        return Err(bad(CMD, "`name`, `props` or a size (`width`, `depth`, `diameter`, `height`, `clearance`) is required"));
    }
    if p.get("name").is_some_and(|v| !v.is_null() && v.as_str().is_none_or(|n| n.trim().is_empty())) {
        return Err(bad(CMD, "`name` must be text"));
    }
    let items = target_items(s, p)?;
    if items.is_empty() {
        return Err(bad(CMD, "no placed items among the objects given"));
    }
    let upm = site::units_per_metre(s.doc()?);
    // Work out every item's new self before the drawing changes: a bad value changes nothing.
    let mut todo = Vec::with_capacity(items.len());
    for i in &items {
        let mut entry = serde_json::Map::new();
        entry.insert("kind".into(), json!(i.kind.id()));
        let now = i.spec(upm).ok_or_else(|| bad(CMD, format!("\"{}\" is not a rectangle or a circle: its size can't be set", i.name.trim())));
        // An item of another shape keeps its block; only its name and properties change.
        let base = match (now, resize) {
            (Ok(spec), _) => spec,
            (Err(e), true) => return Err(e),
            (Err(_), false) => ItemSpec {
                kind: i.kind,
                name: i.name.clone(),
                width: 1.0,
                depth: 1.0,
                height: i.height.max(0.001),
                clearance: i.clearance,
                round: false,
                props: i.props.clone(),
            },
        };
        for (key, v) in [
            ("name", json!(base.name)),
            ("width", json!(base.width * upm)),
            ("depth", json!(base.depth * upm)),
            ("height", json!(base.height * upm)),
            ("clearance", json!(base.clearance * upm)),
        ] {
            entry.insert(key.into(), v);
        }
        entry.insert("shape".into(), json!(shape_name(base.round)));
        // A new width or diameter of a round item is its depth too.
        if base.round
            || p.get("diameter").is_some_and(|v| !v.is_null())
            || str_param(p, "shape").is_some_and(|t| t.trim().eq_ignore_ascii_case("round"))
        {
            entry.remove("depth");
        }
        for (key, v) in p.as_object().into_iter().flatten().filter(|(k, v)| !v.is_null() && (k.as_str() == "name" || SIZE_KEYS.contains(&k.as_str())))
        {
            entry.insert(key.clone(), v.clone());
        }
        let mut spec = spec_param(CMD, &Value::Object(entry), upm)?;
        spec.props = i.props.clone();
        if let Some(v) = p.get("props").filter(|v| !v.is_null()) {
            for (k, v) in props_param(CMD, v)? {
                match v {
                    Some(v) => spec.props.insert(k, v),
                    None => spec.props.remove(&k),
                };
            }
        }
        spec.check().map_err(|m| bad(CMD, m))?;
        todo.push((i, spec));
    }
    let before = s.state()?.doc.clone();
    let mut out = Vec::with_capacity(todo.len());
    for (i, spec) in todo {
        let handle = if resize {
            // A new size is a new block: place the item again where it stands, then take the old one out.
            let placed = site::place(s.doc_mut()?, &spec, i.position, i.rotation, i.base);
            match placed {
                Ok(h) => {
                    s.doc_mut()?.remove_entity(i.handle);
                    h
                }
                Err(m) => {
                    s.state_mut()?.doc = before;
                    return Err(bad(CMD, m));
                }
            }
        } else {
            s.doc_mut()?.modify_entity(i.handle, |e| {
                let EntityKind::Insert(ins) = &mut e.kind else { return };
                set_attrib(ins, site::TAG_NAME, spec.name.trim());
                set_attrib(ins, site::TAG_PROPS, &site::props_text(&spec.props));
            })?;
            i.handle
        };
        out.push(json!({ "handle": handle.hex(), "was": i.handle.hex(), "name": spec.name.trim(), "props": spec.props }));
    }
    Ok(json!({ "changed": out.len(), "items": out, "message": format!("{} item(s) changed", out.len()) }))
}

fn run_rotate(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "place.rotate";
    let angle = f64_or(p, "angle", 90.0);
    if angle.abs() > 1e6 {
        return Err(bad(CMD, "`angle` is in degrees"));
    }
    let items = target_items(s, p)?;
    if items.is_empty() {
        return Err(bad(CMD, "no placed items among the objects given"));
    }
    let d = s.doc_mut()?;
    for i in &items {
        d.modify_entity(i.handle, |e| e.kind.transform(&Mat3::rotate_about(i.position, angle.to_radians())))?;
    }
    Ok(json!({ "rotated": items.len(), "message": format!("{} item(s) turned by {}°", items.len(), catalog::trim(angle)) }))
}

fn run_align(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "place.align";
    let edge = str_param(p, "edge")
        .map(|e| e.trim().to_ascii_lowercase())
        .ok_or_else(|| bad(CMD, "`edge` (left, right, top, bottom, center or middle) is required"))?;
    let boxes: Vec<(Handle, Vec2, Vec2)> = target_items(s, p)?.iter().filter_map(|i| i.bounds().map(|(lo, hi)| (i.handle, lo, hi))).collect();
    if boxes.len() < 2 {
        return Err(bad(CMD, "align takes two or more placed items"));
    }
    let Some((lo, hi)) = site::bounds(boxes.iter().flat_map(|(_, lo, hi)| [*lo, *hi])) else { return Err(bad(CMD, "the items have no extent")) };
    // How far one item moves, from its own corners.
    let by: fn(Vec2, Vec2, Vec2, Vec2) -> Vec2 = match edge.as_str() {
        "left" => |lo, _, ilo, _| Vec2::new(lo.x - ilo.x, 0.0),
        "right" => |_, hi, _, ihi| Vec2::new(hi.x - ihi.x, 0.0),
        "bottom" => |lo, _, ilo, _| Vec2::new(0.0, lo.y - ilo.y),
        "top" => |_, hi, _, ihi| Vec2::new(0.0, hi.y - ihi.y),
        "center" | "centre" => |lo, hi, ilo, ihi| Vec2::new((lo.x + hi.x - ilo.x - ihi.x) / 2.0, 0.0),
        "middle" => |lo, hi, ilo, ihi| Vec2::new(0.0, (lo.y + hi.y - ilo.y - ihi.y) / 2.0),
        _ => return Err(bad(CMD, "`edge` must be left, right, top, bottom, center or middle")),
    };
    let d = s.doc_mut()?;
    for (h, ilo, ihi) in &boxes {
        shift(d, *h, by(lo, hi, *ilo, *ihi))?;
    }
    Ok(json!({ "aligned": boxes.len(), "message": format!("{} items aligned {edge}", boxes.len()) }))
}

fn run_distribute(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "place.distribute";
    let along_x = match str_param(p, "axis").map(|a| a.trim().to_ascii_lowercase()).as_deref() {
        Some("x" | "horizontal") => true,
        Some("y" | "vertical") => false,
        _ => return Err(bad(CMD, "`axis` (horizontal or vertical) is required")),
    };
    let pick = |v: Vec2| if along_x { v.x } else { v.y };
    // Each item as its handle and its span along the axis.
    let mut spans: Vec<(Handle, f64, f64)> =
        target_items(s, p)?.iter().filter_map(|i| i.bounds().map(|(lo, hi)| (i.handle, pick(lo), pick(hi)))).collect();
    if spans.len() < 3 {
        return Err(bad(CMD, "distribute takes three or more placed items"));
    }
    spans.sort_by(|a, b| a.1.total_cmp(&b.1).then(a.2.total_cmp(&b.2)));
    let (Some(first), Some(end)) = (spans.first().map(|s| s.1), spans.iter().map(|s| s.2).reduce(f64::max)) else {
        return Err(bad(CMD, "the items have no extent"));
    };
    let filled: f64 = spans.iter().map(|s| s.2 - s.1).sum();
    let gap = (end - first - filled) / (spans.len() - 1) as f64;
    let d = s.doc_mut()?;
    let mut at = first;
    for (h, lo, hi) in &spans {
        let by = at - lo;
        shift(d, *h, if along_x { Vec2::new(by, 0.0) } else { Vec2::new(0.0, by) })?;
        at += hi - lo + gap;
    }
    Ok(json!({ "distributed": spans.len(), "message": format!("{} items spaced evenly", spans.len()) }))
}

/// "Select objects:", then one keyword: the edge to align on, or the direction to space along.
struct ArrangeM {
    id: &'static str,
    name: &'static str,
    sel: SelectPhase,
}

impl ArrangeM {
    fn new(id: &'static str, name: &'static str) -> Self {
        ArrangeM { id, name, sel: SelectPhase::default() }
    }
    fn aligns(&self) -> bool {
        self.id == "place.align"
    }
    fn options(&self) -> Prompt {
        if self.aligns() {
            Prompt::new("Enter the edge to align on", super::curves::KW).kw(&["Left", "Right", "Top", "Bottom", "Center", "Middle"])
        } else {
            Prompt::new("Enter the direction to space along", super::curves::KW).kw(&["Horizontal", "Vertical"])
        }
    }
}

impl Interactive for ArrangeM {
    fn name(&self) -> &'static str {
        self.name
    }
    fn begin(&mut self, s: &mut Session) -> Result<Step> {
        self.sel = SelectPhase::begin(s);
        Ok(Step::Continue)
    }
    fn prompt(&self, _s: &Session) -> Prompt {
        if self.sel.done { self.options() } else { self.sel.prompt() }
    }
    fn input(&mut self, s: &mut Session, i: Input) -> Result<Step> {
        if !self.sel.done {
            return Ok(match self.sel.feed(s, &i)? {
                SelOutcome::Empty => Step::Done,
                SelOutcome::More | SelOutcome::Done(_) => Step::Continue,
            });
        }
        let word = match &i {
            Input::Keyword(k) | Input::Text(k) => self.options().match_keyword(k),
            Input::Enter => return Ok(Step::Done),
            _ => None,
        };
        let Some(word) = word else { return Ok(Step::Continue) };
        let handles: Vec<String> = self.sel.picked.iter().map(|h| h.hex()).collect();
        let key = if self.aligns() { "edge" } else { "axis" };
        let run = if self.aligns() { run_align } else { run_distribute };
        let r = run(s, &json!({ "handles": handles, key: word.to_ascii_lowercase() }));
        s.set_selection(Vec::new());
        match r {
            Ok(v) => echo_message(s, &v),
            // Too few items picked: say so and end, as nothing can be done with this selection.
            Err(EngineError::BadParams { msg, .. }) => s.echo(msg),
            Err(e) => return Err(e),
        }
        Ok(Step::Done)
    }
}
