//! Measuring a site against a rule set.

use bench_draft_doc::Handle;
use bench_draft_geom::Vec2;
use bench_mason_scene::site::{self, AreaUnit};
use bench_mason_scene::{Item, Kind};
use serde_json::{Value, json};

use crate::measure::{self, Gap, Shape};
use crate::{Capacity, LengthUnit, Measure, Per, Rule, RuleKind, RuleSet, Selector, Target, VolumeUnit, prop_number};

/// The most measurements one rule lists; the counts cover them all.
pub const MAX_CHECKS: usize = 500;
/// The most pairs of items one rule looks at.
const MAX_PAIRS: usize = 20_000_000;
/// A length is met when it is short by no more than this, in metres: sizes are stored to the
/// micrometre.
const SLACK: f64 = 1e-6;

/// What a check reads of the drawing.
#[derive(Clone, Copy, Debug)]
pub struct Site<'a> {
    pub items: &'a [Item],
    /// The plot boundary, in drawing units.
    pub boundary: Option<&'a [Vec2]>,
    /// Drawing units in one metre.
    pub units_per_metre: f64,
    /// The name of the drawing's length unit (`m`, `ft`).
    pub length_unit: &'a str,
    pub area_unit: AreaUnit,
}

/// One side of a measurement.
#[derive(Clone, Debug, PartialEq)]
pub enum Party {
    Item {
        handle: Handle,
        name: String,
    },
    Boundary,
    /// The site as a whole.
    Site,
}

impl Party {
    fn of(i: &Item) -> Party {
        Party::Item { handle: i.handle, name: i.name.trim().to_string() }
    }

    fn to_json(&self) -> Value {
        match self {
            Party::Item { handle, name } => json!({ "handle": handle.hex(), "name": name }),
            Party::Boundary => json!("boundary"),
            Party::Site => json!("site"),
        }
    }
}

/// One measurement against a rule's value.
#[derive(Clone, Debug, PartialEq)]
pub struct Check {
    pub from: Party,
    pub to: Party,
    /// In the result's unit.
    pub measured: f64,
    /// The value it is held against, in the result's unit.
    pub limit: f64,
    pub pass: bool,
    /// The two points the measurement runs between, in drawing units.
    pub points: Option<[Vec2; 2]>,
    /// What the number alone does not say ("outside the plot").
    pub note: &'static str,
    /// The numbers behind the measurement, by name, in the result's unit unless the name says
    /// otherwise.
    pub details: Vec<(&'static str, f64)>,
}

/// Whether a rule holds on the site.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Pass,
    Fail,
    /// The rule found nothing it could measure; `reason` says why.
    NotChecked,
}

impl Status {
    pub fn id(self) -> &'static str {
        match self {
            Status::Pass => "pass",
            Status::Fail => "fail",
            Status::NotChecked => "not-checked",
        }
    }
}

/// What one rule found.
#[derive(Clone, Debug, PartialEq)]
pub struct RuleResult {
    pub id: String,
    pub type_id: &'static str,
    pub citation: String,
    pub status: Status,
    /// Why the rule was not checked; empty otherwise.
    pub reason: String,
    /// The rule's value, in `unit`; `None` when each measurement has its own (`clearance`).
    pub limit: Option<f64>,
    /// Whether `limit` is the least allowed (`"min"`) or the most (`"max"`).
    pub bound: &'static str,
    /// The unit of `limit` and of every `measured`.
    pub unit: String,
    /// How many measurements were made, and how many of them failed.
    pub checked: usize,
    pub failed: usize,
    /// The failed measurements first, then the passed ones; at most [`MAX_CHECKS`].
    pub checks: Vec<Check>,
}

/// A number for a result: to the micro-unit, never -0.
fn tidy(v: f64) -> f64 {
    let r = (v * 1e6).round() / 1e6 + 0.0;
    if r.is_finite() { r } else { 0.0 }
}

impl RuleResult {
    pub fn to_json(&self) -> Value {
        let checks: Vec<Value> = self
            .checks
            .iter()
            .map(|c| {
                let margin = if self.bound == "min" { c.measured - c.limit } else { c.limit - c.measured };
                let mut v = json!({
                    "from": c.from.to_json(),
                    "to": c.to.to_json(),
                    "measured": tidy(c.measured),
                    "limit": tidy(c.limit),
                    "unit": self.unit,
                    "margin": tidy(margin),
                    "pass": c.pass,
                });
                if let (Some([a, b]), Some(o)) = (c.points, v.as_object_mut()) {
                    o.insert("points".into(), json!([[a.x, a.y], [b.x, b.y]]));
                }
                if let (false, Some(o)) = (c.note.is_empty(), v.as_object_mut()) {
                    o.insert("note".into(), json!(c.note));
                }
                if let (false, Some(o)) = (c.details.is_empty(), v.as_object_mut()) {
                    let details: serde_json::Map<String, Value> = c.details.iter().map(|(k, n)| (k.to_string(), json!(tidy(*n)))).collect();
                    o.insert("details".into(), Value::Object(details));
                }
                v
            })
            .collect();
        json!({
            "id": self.id,
            "type": self.type_id,
            "citation": self.citation,
            "status": self.status.id(),
            "reason": self.reason,
            "limit": self.limit.map(tidy),
            "bound": self.bound,
            "unit": self.unit,
            "checked": self.checked,
            "failed": self.failed,
            "listed": self.checks.len(),
            "checks": checks,
        })
    }
}

/// What a rule set found on a site.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Report {
    pub rule_set: String,
    pub results: Vec<RuleResult>,
}

impl Report {
    pub fn count(&self, status: Status) -> usize {
        self.results.iter().filter(|r| r.status == status).count()
    }

    /// `fail` when a rule fails, `incomplete` when none fails and some rule could not be checked,
    /// `pass` when every rule was checked and holds, `no-rules` without rules.
    pub fn status(&self) -> &'static str {
        match (self.results.is_empty(), self.count(Status::Fail), self.count(Status::NotChecked)) {
            (true, ..) => "no-rules",
            (_, 1.., _) => "fail",
            (_, 0, 1..) => "incomplete",
            _ => "pass",
        }
    }

    pub fn message(&self) -> String {
        match self.status() {
            "no-rules" => "The drawing has no rules to check (rules.set or rules.add writes them).".to_string(),
            _ => format!(
                "Rules: {} passed, {} failed, {} not checked",
                self.count(Status::Pass),
                self.count(Status::Fail),
                self.count(Status::NotChecked)
            ),
        }
    }

    pub fn to_json(&self) -> Value {
        json!({
            "ruleSet": self.rule_set,
            "status": self.status(),
            "rules": self.results.len(),
            "passed": self.count(Status::Pass),
            "failed": self.count(Status::Fail),
            "notChecked": self.count(Status::NotChecked),
            "results": self.results.iter().map(RuleResult::to_json).collect::<Vec<_>>(),
            "message": self.message(),
        })
    }
}

/// Check `site` against `set`, or against its one rule `only`.
pub fn check(set: &RuleSet, site: &Site, only: Option<&str>) -> Report {
    let results = set.rules.iter().filter(|r| only.is_none_or(|id| r.id.eq_ignore_ascii_case(id.trim()))).map(|r| check_rule(r, site)).collect();
    Report { rule_set: set.name.clone(), results }
}

/// The measurements of one rule as they come in.
struct Tally {
    checked: usize,
    failed: Vec<Check>,
    passed: Vec<Check>,
    failures: usize,
}

impl Tally {
    fn new() -> Tally {
        Tally { checked: 0, failed: Vec::new(), passed: Vec::new(), failures: 0 }
    }

    fn add(&mut self, c: Check) {
        self.checked += 1;
        if !c.pass {
            self.failures += 1;
        }
        let list = if c.pass { &mut self.passed } else { &mut self.failed };
        if list.len() < MAX_CHECKS {
            list.push(c);
        }
    }
}

/// A rule's length: its value in its unit.
#[derive(Clone, Copy)]
struct Length {
    value: f64,
    unit: LengthUnit,
}

impl Length {
    /// The least drawing length that meets it, in a drawing of `upm` units per metre.
    fn floor(self, upm: f64) -> f64 {
        (self.value * self.unit.metres() - SLACK) * upm
    }

    /// A drawing length in this length's unit.
    fn of(self, drawing: f64, upm: f64) -> f64 {
        drawing / (upm * self.unit.metres())
    }
}

/// What a rule's check comes to: its measurements, or why there are none.
type Outcome = Result<Tally, String>;

fn check_rule(rule: &Rule, site: &Site) -> RuleResult {
    let (outcome, limit, bound, unit) = match &rule.kind {
        RuleKind::Separation { from, to, min, unit, measure, per } => {
            let sep = Separation { from, to, min: Length { value: *min, unit: *unit }, measure: *measure, per: *per };
            (separation(site, &sep), per.is_none().then_some(*min), "min", unit.id().to_string())
        }
        RuleKind::Setback { items, min, unit } => {
            (setback(site, items, Length { value: *min, unit: *unit }), Some(*min), "min", unit.id().to_string())
        }
        RuleKind::NoOverlap { items } => (no_overlap(site, items), Some(0.0), "max", site.area_unit.label().to_string()),
        RuleKind::Clearance { items } => (clearance(site, items), None, "min", site.length_unit.to_string()),
        RuleKind::Coverage { max } => (coverage(site, *max), Some(*max), "max", "ratio".to_string()),
        RuleKind::MaxHeight { items, max, unit } => (max_height(site, items, *max, *unit), Some(*max), "max", unit.id().to_string()),
        RuleKind::OpenSide { items, min } => (open_side(site, items, *min), Some(f64::from(*min)), "min", "sides".to_string()),
        RuleKind::Count { items, min, max, per } => (
            count(site, items, min.or(*max).unwrap_or(0.0), min.is_some(), per.as_ref()),
            None,
            if min.is_some() { "min" } else { "max" },
            "items".to_string(),
        ),
        RuleKind::Containment { items, holds, capacity, factor, unit } => {
            (containment(site, items, holds, capacity.as_ref(), *factor, *unit), None, "min", unit.id().to_string())
        }
    };
    let mut r = RuleResult {
        id: rule.id.clone(),
        type_id: rule.kind.type_id(),
        citation: rule.citation.clone(),
        status: Status::NotChecked,
        reason: String::new(),
        limit,
        bound,
        unit,
        checked: 0,
        failed: 0,
        checks: Vec::new(),
    };
    match outcome {
        Err(reason) => r.reason = reason,
        Ok(t) => {
            r.status = if t.failures > 0 { Status::Fail } else { Status::Pass };
            r.checked = t.checked;
            r.failed = t.failures;
            r.checks = t.failed.into_iter().chain(t.passed).take(MAX_CHECKS).collect();
        }
    }
    r
}

fn matching<'a>(site: &Site<'a>, sel: &Selector, what: &str) -> Result<Vec<&'a Item>, String> {
    let found: Vec<&Item> = site.items.iter().filter(|i| sel.matches(i)).collect();
    if found.is_empty() { Err(format!("no item on the site matches `{what}`")) } else { Ok(found) }
}

fn within_budget(pairs: usize) -> Result<(), String> {
    if pairs > MAX_PAIRS { Err(format!("more than {MAX_PAIRS} pairs of items to measure; narrow the rule's selectors")) } else { Ok(()) }
}

/// An item's footprint as it is measured: its true circle when it is round.
pub fn shape(item: &Item) -> Shape<'_> {
    match item.round {
        Some((centre, radius)) => Shape::Circle { centre, radius },
        None => Shape::Polygon(&item.footprint),
    }
}

/// The gap from an item, measured from its edge or its centre, to another item's footprint.
pub fn gap_from(item: &Item, measure: Measure, to: &Item) -> Option<Gap> {
    match measure {
        Measure::Edge => measure::shape_gap(shape(item), shape(to)),
        Measure::Centre => measure::point_shape_gap(item.position, shape(to)),
    }
}

/// How two items' footprints overlap in plan. The shared area is exact for two round items and
/// for straight-edged ones; a round item against a straight-edged one is measured by its chords.
pub fn item_overlap(a: &Item, b: &Item) -> measure::Overlap {
    match (a.round, b.round) {
        (Some((c1, r1)), Some((c2, r2))) => {
            let area = measure::circle_overlap(c1, r1, c2, r2);
            let area = if area > 1e-9 * r1.min(r2).powi(2) { area } else { 0.0 };
            measure::Overlap { overlaps: area > 0.0, area: Some(area) }
        }
        _ => measure::overlap(&a.footprint, &b.footprint),
    }
}

/// The gap from the `from` item to the plot boundary's line; zero with a note when the item is
/// not inside the plot.
pub fn gap_to_boundary(item: &Item, measure: Measure, boundary: &[Vec2]) -> Option<(Gap, &'static str)> {
    let inside = match measure {
        Measure::Edge => measure::shape_inside(boundary, shape(item)),
        Measure::Centre => bench_draft_geom::point_in_polygon(boundary, item.position),
    };
    if !inside {
        return Some((Gap { distance: 0.0, a: item.position, b: item.position }, "outside the plot"));
    }
    let gap = match measure {
        Measure::Edge => measure::shape_outline_gap(shape(item), boundary),
        Measure::Centre => measure::point_outline_gap(item.position, boundary),
    };
    gap.map(|g| (g, ""))
}

/// A separation rule's parts.
struct Separation<'a> {
    from: &'a Selector,
    to: &'a [Target],
    min: Length,
    measure: Measure,
    per: Option<Per>,
}

/// An item's diameter in metres, when it is round.
fn diameter_m(item: &Item, upm: f64) -> Option<f64> {
    item.round.map(|(_, r)| 2.0 * r / upm)
}

impl Separation<'_> {
    /// The distance two items are held to, in the rule's unit; `None` when the rule goes by
    /// diameters and one of them is not round.
    fn need(&self, a: &Item, b: &Item, upm: f64) -> Option<f64> {
        let Some(per) = self.per else { return Some(self.min.value) };
        let by_size = per.factor * per.of.of(diameter_m(a, upm)?, diameter_m(b, upm)?) / self.min.unit.metres();
        Some(self.min.value.max(by_size))
    }

    fn check(&self, from: &Item, to: Party, need: f64, gap: Gap, note: &'static str, upm: f64) -> Check {
        let need_len = Length { value: need, unit: self.min.unit };
        Check {
            from: Party::of(from),
            to,
            measured: need_len.of(gap.distance, upm),
            limit: need,
            pass: note.is_empty() && gap.distance >= need_len.floor(upm),
            points: Some([gap.a, gap.b]),
            note,
            details: Vec::new(),
        }
    }
}

fn separation(site: &Site, sep: &Separation) -> Outcome {
    let froms = matching(site, sep.from, "from")?;
    let to_boundary = sep.to.iter().any(|t| matches!(t, Target::Boundary));
    let others: Vec<&Item> = site.items.iter().filter(|i| sep.to.iter().any(|t| matches!(t, Target::Items(s) if s.matches(i)))).collect();
    if to_boundary && site.boundary.is_none() {
        return Err("the site has no plot boundary".into());
    }
    if others.is_empty() && !to_boundary {
        return Err("no item on the site matches `to`".into());
    }
    within_budget(froms.len().saturating_mul(others.len()))?;
    let upm = site.units_per_metre;
    let mut tally = Tally::new();
    for f in froms {
        // Every target nearer than the rule allows, and otherwise the nearest one.
        let mut nearest: Option<Check> = None;
        let mut any_failed = false;
        let mut take = |c: Check, tally: &mut Tally| {
            if !c.pass {
                any_failed = true;
                tally.add(c);
            } else if nearest.as_ref().is_none_or(|n| c.measured - c.limit < n.measured - n.limit) {
                nearest = Some(c);
            }
        };
        for o in others.iter().filter(|o| o.handle != f.handle) {
            let (Some(need), Some(g)) = (sep.need(f, o, upm), gap_from(f, sep.measure, o)) else { continue };
            take(sep.check(f, Party::of(o), need, g, "", upm), &mut tally);
        }
        if let Some((g, note)) = site.boundary.filter(|_| to_boundary).and_then(|b| gap_to_boundary(f, sep.measure, b)) {
            take(sep.check(f, Party::Boundary, sep.min.value, g, note, upm), &mut tally);
        }
        if let Some(c) = nearest.filter(|_| !any_failed) {
            tally.add(c);
        }
    }
    match (tally.checked, sep.per) {
        (0, Some(_)) => Err("no pair of round items to measure: `per` goes by diameters".into()),
        (0, None) => Err("no `to` item other than the `from` items themselves".into()),
        _ => Ok(tally),
    }
}

fn setback(site: &Site, items: &Selector, min: Length) -> Outcome {
    let boundary = site.boundary.ok_or("the site has no plot boundary")?;
    let upm = site.units_per_metre;
    let min_du = min.floor(upm);
    let mut tally = Tally::new();
    for i in matching(site, items, "items")? {
        if let Some((g, note)) = gap_to_boundary(i, Measure::Edge, boundary) {
            let pass = note.is_empty() && g.distance >= min_du;
            tally.add(Check {
                from: Party::of(i),
                to: Party::Boundary,
                measured: min.of(g.distance, upm),
                limit: min.value,
                pass,
                points: Some([g.a, g.b]),
                note,
                details: Vec::new(),
            });
        }
    }
    Ok(tally)
}

/// Call `f` with every pair of `boxes` (lower-left and upper-right corners) that come within
/// `reach` of each other, by index. `Err` when there are more than [`MAX_PAIRS`] to look at.
fn near_pairs(boxes: &[(Vec2, Vec2)], reach: f64, mut f: impl FnMut(usize, usize)) -> Result<(), String> {
    let mut order: Vec<usize> = (0..boxes.len()).collect();
    order.sort_by(|a, b| boxes.get(*a).zip(boxes.get(*b)).map_or(std::cmp::Ordering::Equal, |(x, y)| x.0.x.total_cmp(&y.0.x)));
    let mut seen = 0usize;
    for (n, &i) in order.iter().enumerate() {
        let Some((ilo, ihi)) = boxes.get(i) else { continue };
        for &j in order.iter().skip(n + 1) {
            let Some((jlo, jhi)) = boxes.get(j) else { continue };
            if jlo.x > ihi.x + reach {
                break;
            }
            seen += 1;
            within_budget(seen)?;
            if jlo.y <= ihi.y + reach && ilo.y <= jhi.y + reach {
                f(i, j);
            }
        }
    }
    Ok(())
}

fn boxes(items: &[&Item]) -> Vec<(Vec2, Vec2)> {
    items.iter().map(|i| i.bounds().unwrap_or((i.position, i.position))).collect()
}

/// Whether one of the two wholly holds the other as a building holds a machine on its shop floor,
/// or a containment the tanks in it.
fn housed(a: &Item, b: &Item) -> bool {
    // A containment holds buildings and everything else; a building holds everything but those.
    let rank = |i: &Item| match i.kind {
        Kind::Containment => 2,
        Kind::Building => 1,
        _ => 0,
    };
    let holds = |outer: &Item, inner: &Item| rank(outer) > rank(inner) && measure::shape_inside(&outer.footprint, shape(inner));
    holds(a, b) || holds(b, a)
}

/// Whether two items share a level: their heights overlap by more than the slack.
fn same_level(a: &Item, b: &Item) -> bool {
    (a.base + a.height).min(b.base + b.height) - a.base.max(b.base) > SLACK
}

fn no_overlap(site: &Site, items: &Selector) -> Outcome {
    let chosen = matching(site, items, "items")?;
    let side = site.units_per_metre * site.area_unit.side_metres();
    let mut tally = Tally::new();
    near_pairs(&boxes(&chosen), 0.0, |i, j| {
        let (Some(a), Some(b)) = (chosen.get(i), chosen.get(j)) else { return };
        if !same_level(a, b) || housed(a, b) {
            return;
        }
        let o = item_overlap(a, b);
        if o.overlaps {
            let note = if o.area.is_some() { "the footprints overlap" } else { "the footprints overlap; the shared area was not measured" };
            tally.add(Check {
                from: Party::of(a),
                to: Party::of(b),
                measured: o.area.unwrap_or(0.0) / (side * side),
                limit: 0.0,
                pass: false,
                points: None,
                note,
                details: Vec::new(),
            });
        }
    })?;
    // Every pair was looked at; only the clashes are listed.
    tally.checked = chosen.len().saturating_mul(chosen.len().saturating_sub(1)) / 2;
    Ok(tally)
}

fn clearance(site: &Site, items: &Selector) -> Outcome {
    let all: Vec<&Item> = site.items.iter().collect();
    let chosen: Vec<bool> = all.iter().map(|i| items.matches(i)).collect();
    if !all.iter().zip(&chosen).any(|(i, c)| *c && i.clearance > 0.0) {
        return Err("no item on the site matches `items` and asks for a clearance".into());
    }
    let upm = site.units_per_metre;
    let reach = all.iter().map(|i| i.clearance).fold(0.0, f64::max) * upm;
    let mut tally = Tally::new();
    near_pairs(&boxes(&all), reach, |i, j| {
        let (Some(a), Some(b)) = (all.get(i), all.get(j)) else { return };
        let asks = |n: usize, item: &Item| if chosen.get(n).copied().unwrap_or(false) { item.clearance } else { 0.0 };
        let need = asks(i, a).max(asks(j, b));
        if need <= 0.0 || !same_level(a, b) || housed(a, b) {
            return;
        }
        let Some(g) = measure::shape_gap(shape(a), shape(b)) else { return };
        if g.distance < (need - SLACK) * upm {
            let (from, to) = if asks(i, a) >= asks(j, b) { (a, b) } else { (b, a) };
            let (note, points) = ("inside the clear strip", Some([g.a, g.b]));
            tally.add(Check {
                from: Party::of(from),
                to: Party::of(to),
                measured: g.distance,
                limit: need * upm,
                pass: false,
                points,
                note,
                details: Vec::new(),
            });
        }
    })?;
    tally.checked = tally.checked.max(chosen.iter().filter(|c| **c).count());
    Ok(tally)
}

fn coverage(site: &Site, max: f64) -> Outcome {
    let boundary = site.boundary.ok_or("the site has no plot boundary")?;
    let k = site::kpi_of(site.items, Some(boundary), site.units_per_metre, site.area_unit);
    let ratio = k.coverage.ok_or("the plot has no area")?;
    let mut tally = Tally::new();
    tally.add(Check {
        from: Party::Site,
        to: Party::Boundary,
        measured: ratio,
        limit: max,
        pass: ratio <= max + 1e-9,
        points: None,
        note: "",
        details: Vec::new(),
    });
    Ok(tally)
}

fn max_height(site: &Site, items: &Selector, max: f64, unit: LengthUnit) -> Outcome {
    let mut tally = Tally::new();
    for i in matching(site, items, "items")? {
        let top = i.base + i.height;
        let pass = top <= max * unit.metres() + SLACK;
        tally.add(Check {
            from: Party::of(i),
            to: Party::Site,
            measured: top / unit.metres(),
            limit: max,
            pass,
            points: None,
            note: "",
            details: Vec::new(),
        });
    }
    Ok(tally)
}

fn open_side(site: &Site, items: &Selector, min: u8) -> Outcome {
    let chosen = matching(site, items, "items")?;
    within_budget(chosen.len().saturating_mul(chosen.len()))?;
    let boxes = boxes(&chosen);
    let slack = SLACK * site.units_per_metre;
    let mut tally = Tally::new();
    for (n, (item, (lo, hi))) in chosen.iter().zip(&boxes).enumerate() {
        let others = || boxes.iter().enumerate().filter(move |(m, _)| *m != n).map(|(_, b)| b);
        // Another item stands beside this one on a side when it lies beyond that side and
        // overlaps it along the side.
        let beside_x = |olo: &Vec2, ohi: &Vec2| olo.y < hi.y - slack && ohi.y > lo.y + slack;
        let beside_y = |olo: &Vec2, ohi: &Vec2| olo.x < hi.x - slack && ohi.x > lo.x + slack;
        let blocked = [
            others().any(|(olo, ohi)| beside_x(olo, ohi) && olo.x >= hi.x - slack),
            others().any(|(olo, ohi)| beside_x(olo, ohi) && ohi.x <= lo.x + slack),
            others().any(|(olo, ohi)| beside_y(olo, ohi) && olo.y >= hi.y - slack),
            others().any(|(olo, ohi)| beside_y(olo, ohi) && ohi.y <= lo.y + slack),
        ];
        let open = blocked.iter().filter(|b| !**b).count();
        let note = if open == 0 { "boxed in on every side" } else { "" };
        let details = vec![
            ("east", f64::from(u8::from(!blocked[0]))),
            ("west", f64::from(u8::from(!blocked[1]))),
            ("north", f64::from(u8::from(!blocked[2]))),
            ("south", f64::from(u8::from(!blocked[3]))),
        ];
        tally.add(Check {
            from: Party::of(item),
            to: Party::Site,
            measured: open as f64,
            limit: f64::from(min),
            pass: open >= usize::from(min),
            points: None,
            note,
            details,
        });
    }
    Ok(tally)
}

fn count(site: &Site, items: &Selector, each: f64, at_least: bool, per: Option<&Selector>) -> Outcome {
    let found = site.items.iter().filter(|i| items.matches(i)).count() as f64;
    let groups = match per {
        Some(p) => matching(site, p, "per")?.len() as f64,
        None => 1.0,
    };
    let limit = each * groups;
    let pass = if at_least { found >= limit } else { found <= limit };
    let mut tally = Tally::new();
    let details = if per.is_some() { vec![("per", groups), ("each", each)] } else { Vec::new() };
    tally.add(Check { from: Party::Site, to: Party::Site, measured: found, limit, pass, points: None, note: "", details });
    Ok(tally)
}

/// What a containment holds, in cubic metres.
#[derive(Clone, Debug, PartialEq)]
pub struct Contained {
    /// The items counted in it.
    pub items: usize,
    /// Its area times its wall height.
    pub gross: f64,
    /// What the items other than the largest take up below the top of the wall.
    pub displaced: f64,
    /// `gross` less `displaced`.
    pub net: f64,
    /// The capacity of the largest item, and that item.
    pub largest: f64,
    pub largest_item: Party,
    /// The wall height, in metres, at which `net` would equal what the containment is held to;
    /// `None` when an item in it is lower than that.
    pub wall_needed: Option<f64>,
}

/// An item's capacity in cubic metres: the number in its property, or its footprint times its
/// height.
fn capacity_m3(item: &Item, capacity: Option<&Capacity>, upm: f64) -> Result<f64, String> {
    match capacity {
        None => Ok(item.area() / (upm * upm) * item.height),
        Some(c) => item
            .props
            .get(&c.prop)
            .and_then(|v| prop_number(v))
            .filter(|v| *v >= 0.0)
            .map(|v| v * c.unit.cubic_metres())
            .ok_or_else(|| format!("\"{}\" has no number in its property `{}`", item.name.trim(), c.prop)),
    }
}

/// What the containment `c` holds of the items `holds` matches, held to `factor` times its
/// largest item. `Ok(None)` when nothing stands in it.
pub fn contained(site: &Site, c: &Item, holds: &Selector, capacity: Option<&Capacity>, factor: f64) -> Result<Option<Contained>, String> {
    let upm = site.units_per_metre;
    let inside: Vec<&Item> = site
        .items
        .iter()
        .filter(|i| i.handle != c.handle && i.kind != Kind::Containment && holds.matches(i) && measure::shape_inside(&c.footprint, shape(i)))
        .collect();
    let mut sized = Vec::with_capacity(inside.len());
    for i in &inside {
        sized.push((*i, capacity_m3(i, capacity, upm)?));
    }
    let Some((largest_item, largest)) = sized.iter().copied().reduce(|a, b| if b.1 > a.1 { b } else { a }) else { return Ok(None) };
    let area = |i: &Item| i.area() / (upm * upm);
    let others = || inside.iter().filter(|i| i.handle != largest_item.handle);
    // Each other item takes up its footprint over the part of the wall's height it stands in.
    let below_wall = |i: &Item| ((c.base + c.height).min(i.base + i.height) - c.base.max(i.base)).max(0.0);
    let displaced: f64 = others().map(|i| area(i) * below_wall(i)).sum();
    let gross = area(c) * c.height;
    let free = area(c) - others().map(|i| area(i)).sum::<f64>();
    let wall = if free > 0.0 { factor * largest / free } else { f64::INFINITY };
    let all_reach = others().all(|i| i.base <= c.base + SLACK && i.base + i.height >= c.base + wall - SLACK);
    Ok(Some(Contained {
        items: inside.len(),
        gross,
        displaced,
        net: gross - displaced,
        largest,
        largest_item: Party::of(largest_item),
        wall_needed: (wall.is_finite() && all_reach).then_some(wall),
    }))
}

fn containment(site: &Site, items: &Selector, holds: &Selector, capacity: Option<&Capacity>, factor: f64, unit: VolumeUnit) -> Outcome {
    let mut tally = Tally::new();
    for c in matching(site, items, "items")? {
        let Some(k) = contained(site, c, holds, capacity, factor)? else { continue };
        let per = unit.cubic_metres();
        let need = factor * k.largest;
        let mut details = vec![("gross", k.gross / per), ("displaced", k.displaced / per), ("largest", k.largest / per), ("items", k.items as f64)];
        if need > 0.0 {
            details.push(("ratio", k.net / need));
        }
        if let Some(w) = k.wall_needed {
            // In drawing units, as the items' own heights are reported.
            details.push(("wallNeeded", w * site.units_per_metre));
        }
        let pass = k.net >= need * (1.0 - 1e-12);
        tally.add(Check { from: Party::of(c), to: k.largest_item, measured: k.net / per, limit: need / per, pass, points: None, note: "", details });
    }
    if tally.checked == 0 { Err("no containment with an item of `holds` standing in it".into()) } else { Ok(tally) }
}
