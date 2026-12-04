use bench_draft_doc::Drawing;
use bench_draft_geom::Vec2;
use bench_mason_scene::site::{self, ItemSpec};
use bench_mason_scene::{Item, Kind};
use serde_json::{Value, json};

use crate::measure::{Shape, circle_overlap, contains, overlap, point_gap, polygon_gap, shape_gap, shape_inside};
use crate::{Report, Rule, RuleSet, Site, Status, check, glob, value_matches};

/// A drawing in `units` (6 metres, 2 feet) with a plot of `w` × `d` drawing units from the origin.
fn drawing(units: i64, w: f64, d: f64) -> Drawing {
    let mut dr = Drawing::new_metric();
    dr.header.set_i64("INSUNITS", units);
    site::set_boundary(&mut dr, &[Vec2::ZERO, Vec2::new(w, 0.0), Vec2::new(w, d), Vec2::new(0.0, d)]).unwrap();
    dr
}

/// Place a `w` × `d` item (drawing units) with its centre at `x`, `y`.
fn put(dr: &mut Drawing, kind: Kind, name: &str, w: f64, d: f64, x: f64, y: f64) {
    let upm = site::units_per_metre(dr);
    let spec =
        ItemSpec { kind, name: name.into(), width: w / upm, depth: d / upm, height: 3.0, clearance: 0.0, round: false, props: Default::default() };
    site::place(dr, &spec, Vec2::new(x, y), 0.0, 0.0).unwrap();
}

fn run(dr: &Drawing, rules: Value) -> Report {
    let set = RuleSet::from_json(&rules).unwrap();
    let items = site::items(dr);
    let plot = site::boundary(dr);
    let unit = if dr.header.i64("INSUNITS", 0) == 2 { "ft" } else { "m" };
    let site = Site {
        items: &items,
        boundary: plot.as_ref().map(|(_, b)| b.as_slice()),
        units_per_metre: site::units_per_metre(dr),
        length_unit: unit,
        area_unit: site::area_unit(dr),
    };
    check(&set, &site, None)
}

fn rect(x: f64, y: f64, w: f64, d: f64) -> Vec<Vec2> {
    vec![Vec2::new(x, y), Vec2::new(x + w, y), Vec2::new(x + w, y + d), Vec2::new(x, y + d)]
}

#[test]
fn gaps_between_footprints() {
    let a = rect(0.0, 0.0, 10.0, 10.0);
    // Side by side, 5 apart.
    let g = polygon_gap(&a, &rect(15.0, 2.0, 4.0, 4.0)).unwrap();
    assert!((g.distance - 5.0).abs() < 1e-12 && (g.a.x - 10.0).abs() < 1e-12 && (g.b.x - 15.0).abs() < 1e-12, "{g:?}");
    // Corner to corner: 3-4-5.
    assert!((polygon_gap(&a, &rect(13.0, 14.0, 2.0, 2.0)).unwrap().distance - 5.0).abs() < 1e-12);
    // Touching, crossing and one inside the other are all a gap of zero.
    for b in [rect(10.0, 0.0, 5.0, 5.0), rect(5.0, 5.0, 10.0, 10.0), rect(2.0, 2.0, 3.0, 3.0), rect(-5.0, -5.0, 30.0, 30.0)] {
        assert_eq!(polygon_gap(&a, &b).unwrap().distance, 0.0, "{b:?}");
    }
    // A cross of two bars: no corner of one is inside the other.
    assert_eq!(polygon_gap(&rect(0.0, 4.0, 10.0, 2.0), &rect(4.0, 0.0, 2.0, 10.0)).unwrap().distance, 0.0);
    assert_eq!(point_gap(Vec2::new(5.0, 5.0), &a).unwrap().distance, 0.0);
    assert!((point_gap(Vec2::new(5.0, 17.0), &a).unwrap().distance - 7.0).abs() < 1e-12);
    assert!(polygon_gap(&a, &[]).is_none());
}

#[test]
fn overlap_is_shared_area_and_touching_is_not() {
    let a = rect(0.0, 0.0, 10.0, 10.0);
    let o = overlap(&a, &rect(6.0, 7.0, 10.0, 10.0));
    assert!(o.overlaps && (o.area.unwrap() - 12.0).abs() < 1e-9, "{o:?}");
    // An edge in common, a corner in common, and apart.
    for b in [rect(10.0, 0.0, 5.0, 10.0), rect(10.0, 10.0, 5.0, 5.0), rect(20.0, 0.0, 5.0, 5.0)] {
        let o = overlap(&a, &b);
        assert!(!o.overlaps && o.area == Some(0.0), "{b:?} {o:?}");
    }
    // A clockwise outline measures the same.
    let cw: Vec<Vec2> = rect(6.0, 7.0, 10.0, 10.0).into_iter().rev().collect();
    assert!((overlap(&a, &cw).area.unwrap() - 12.0).abs() < 1e-9);
    // One inside the other: the smaller one's area.
    assert!((overlap(&a, &rect(2.0, 2.0, 3.0, 3.0)).area.unwrap() - 9.0).abs() < 1e-9);
    // Two L shapes (neither convex): told as overlapping, without an area.
    let l = |x: f64, y: f64| {
        vec![(0.0, 0.0), (6.0, 0.0), (6.0, 2.0), (2.0, 2.0), (2.0, 6.0), (0.0, 6.0)]
            .into_iter()
            .map(|(a, b)| Vec2::new(x + a, y + b))
            .collect::<Vec<_>>()
    };
    assert_eq!(overlap(&l(0.0, 0.0), &l(1.0, 1.0)), crate::measure::Overlap { overlaps: true, area: None });
    assert!(!overlap(&l(0.0, 0.0), &l(6.0, 0.0)).overlaps);
    // An L holds a square in its arm, not one across its notch.
    assert!(contains(&l(0.0, 0.0), &rect(0.0, 0.0, 2.0, 6.0)));
    assert!(!contains(&l(0.0, 0.0), &rect(1.0, 1.0, 3.0, 3.0)));
    assert!(contains(&a, &a));
}

#[test]
fn name_patterns() {
    assert!(glob("*fill spout*", "S2 Fill Spout, Class I"));
    assert!(glob("tank ?", "Tank 7") && !glob("tank ?", "Tank 12"));
    assert!(glob("*", "") && glob("a*b*c", "aXXbYYc") && !glob("a*b*c", "aXXbYY"));
    assert!(!glob("", "x") && glob("", ""));
    // A long run of stars against a long text ends.
    assert!(!glob(&"*a".repeat(200), &"a".repeat(199)));
}

#[test]
fn a_rule_set_reads_strictly_and_writes_back() {
    let v = json!({ "name": "Yard", "rules": [
        { "id": "spout", "type": "separation", "from": { "name": "*spout*" }, "to": [{ "kind": "building" }, "boundary"], "min": 25, "unit": "ft",
          "measure": "centre", "citation": "29 CFR 1910.106(f)(3)(i)", "note": "Class I" },
        { "id": "in-plot", "type": "setback", "min": 0, "unit": "m" },
        { "id": "clash", "type": "no-overlap" },
        { "id": "strips", "type": "clearance", "items": { "kind": "machine" } },
        { "id": "cover", "type": "coverage", "max": 0.4 },
        { "id": "tall", "type": "max-height", "items": { "kind": "building" }, "max": 15, "unit": "m" },
    ]});
    let set = RuleSet::from_json(&v).unwrap();
    assert_eq!(set.rules.len(), 6);
    assert_eq!(RuleSet::from_text(&set.to_text()).unwrap(), set);
    assert_eq!(set.to_json()["rules"][0]["to"], json!([{ "kind": "building" }, "boundary"]));
    // A bare list is a set without a name; no text is no rules.
    assert_eq!(RuleSet::from_json(&v["rules"]).unwrap().rules, set.rules);
    assert!(RuleSet::from_text("  ").unwrap().is_empty() && RuleSet::default().to_text().is_empty());

    let bad = |rule: Value| Rule::from_json(&rule, "rule").unwrap_err();
    assert!(bad(json!({ "id": "x", "type": "separation", "to": "boundary", "min": 25 })).contains("unit"));
    assert!(bad(json!({ "id": "x", "type": "separation", "to": "boundary", "min": "25", "unit": "ft" })).contains("min"));
    assert!(
        bad(json!({ "id": "x", "type": "separation", "min": 25, "unit": "ft" })).contains("`to`")
            || bad(json!({ "id": "x", "type": "separation", "min": 25, "unit": "ft" })).contains(".to")
    );
    assert!(bad(json!({ "id": "x", "type": "separation", "to": "fence", "min": 25, "unit": "ft" })).contains("boundary"));
    assert!(bad(json!({ "id": "x", "type": "setback", "min": 1, "unit": "m", "mim": 2 })).contains("unknown key `mim`"));
    assert!(bad(json!({ "id": "x", "type": "setback", "min": -1, "unit": "m" })).contains("min"));
    assert!(bad(json!({ "id": "x", "type": "setback", "min": f64::MAX, "unit": "m" })).contains("min"));
    assert!(bad(json!({ "id": "x", "type": "coverage", "max": 40 })).contains("max"));
    assert!(bad(json!({ "id": "x", "type": "fire" })).contains("separation"));
    assert!(bad(json!({ "type": "no-overlap" })).contains("id"));
    assert!(bad(json!({ "id": "x", "type": "no-overlap", "items": { "kind": "tank" } })).contains("kind"));
    assert!(bad(json!({ "id": "x", "type": "no-overlap", "items": { "colour": "red" } })).contains("colour"));
    assert!(bad(json!([1])).contains("object"));
    assert!(
        RuleSet::from_json(&json!({ "rules": [{ "id": "a", "type": "no-overlap" }, { "id": "A", "type": "clearance" }] }))
            .unwrap_err()
            .contains("twice")
    );
    assert!(RuleSet::from_json(&json!({ "rules": 3 })).is_err() && RuleSet::from_text("{").is_err());
}

#[test]
fn put_and_remove_rules() {
    let mut set = RuleSet::default();
    let rule = |max: f64| Rule::from_json(&json!({ "id": "cover", "type": "coverage", "max": max }), "rule").unwrap();
    set.put(rule(0.4)).unwrap();
    set.put(rule(0.5)).unwrap();
    assert_eq!((set.rules.len(), set.rule("COVER").unwrap().to_json()["max"].as_f64()), (1, Some(0.5)));
    assert!(set.remove("cover") && !set.remove("cover") && set.rules.is_empty());
}

fn result<'a>(r: &'a Report, id: &str) -> &'a crate::RuleResult {
    r.results.iter().find(|x| x.id == id).unwrap()
}

/// A drawing in feet: a point 20 ft from a warehouse fails a 25 ft rule and passes a 15 ft one;
/// exactly at the limit passes.
#[test]
fn separation_in_feet() {
    let mut d = drawing(2, 600.0, 400.0);
    put(&mut d, Kind::Building, "Warehouse W1", 100.0, 50.0, 150.0, 200.0);
    // The spout is a 1 ft square item; its centre is 20 ft from the warehouse's east face.
    put(&mut d, Kind::Handling, "S2 fill spout", 1.0, 1.0, 220.0, 200.0);
    put(&mut d, Kind::Storage, "Tank T1", 20.0, 20.0, 400.0, 200.0);
    put(&mut d, Kind::Handling, "S4 fill spout", 1.0, 1.0, 425.0, 200.0);
    let rule = |id: &str, name: &str, min: f64| {
        json!({ "id": id, "type": "separation", "from": { "name": name }, "to": [{ "kind": "building" }, { "kind": "storage" }],
        "min": min, "unit": "ft", "measure": "centre" })
    };
    let r =
        run(&d, json!([rule("class-1", "S2*", 25.0), rule("class-2", "S2*", 15.0), rule("at-limit", "S4*", 15.0), rule("in-metres", "S4*", 4.572)]));
    let c1 = result(&r, "class-1");
    assert_eq!((c1.status, c1.checked, c1.failed), (Status::Fail, 1, 1));
    assert!((c1.checks[0].measured - 20.0).abs() < 1e-9 && !c1.checks[0].pass);
    let j = c1.to_json();
    assert_eq!((j["checks"][0]["measured"].as_f64(), j["checks"][0]["margin"].as_f64(), j["unit"].as_str()), (Some(20.0), Some(-5.0), Some("ft")));
    assert_eq!(j["checks"][0]["to"]["name"], "Warehouse W1");
    assert_eq!(j["checks"][0]["points"], json!([[220.0, 200.0], [200.0, 200.0]]));
    // Passing: the nearest target is the one listed.
    let c2 = result(&r, "class-2");
    assert_eq!((c2.status, c2.checked, c2.failed, c2.checks.len()), (Status::Pass, 1, 0, 1));
    assert_eq!(result(&r, "at-limit").status, Status::Pass);
    assert_eq!(r.status(), "fail");
    // The same limit written in metres, measured in metres.
    let m = result(&run(&d, json!([{ "id": "m", "type": "separation", "from": { "name": "S4*" }, "to": { "kind": "storage" }, "min": 4.572, "unit": "m", "measure": "centre" }])), "m").clone();
    assert!(m.status == Status::Pass && (m.checks[0].measured - 4.572).abs() < 1e-9, "{m:?}");
}

#[test]
fn separation_from_edges_and_to_the_boundary() {
    let mut d = drawing(6, 100.0, 60.0);
    put(&mut d, Kind::Storage, "Tank A", 10.0, 10.0, 20.0, 30.0);
    put(&mut d, Kind::Storage, "Tank B", 10.0, 10.0, 33.0, 30.0);
    put(&mut d, Kind::Storage, "Tank C", 10.0, 10.0, 96.0, 30.0);
    let r = run(
        &d,
        json!([
            { "id": "shells", "type": "separation", "from": { "name": "Tank*" }, "to": { "name": "Tank*" }, "min": 5, "unit": "m" },
            { "id": "fence", "type": "separation", "from": { "name": "Tank*" }, "to": "boundary", "min": 2, "unit": "m" },
        ]),
    );
    // A and B are 3 m apart, shell to shell: each fails against the other; C is clear.
    let s = result(&r, "shells");
    assert_eq!((s.status, s.checked, s.failed), (Status::Fail, 3, 2));
    assert!(s.checks.iter().take(2).all(|c| (c.measured - 3.0).abs() < 1e-9 && !c.pass) && s.checks[2].pass);
    // C stands across the boundary.
    let f = result(&r, "fence");
    assert_eq!((f.status, f.failed), (Status::Fail, 1));
    assert_eq!((f.checks[0].measured, f.checks[0].note), (0.0, "outside the plot"));
    assert!((f.checks[1].measured - 15.0).abs() < 1e-9);
}

#[test]
fn a_rule_with_nothing_to_measure_is_not_checked() {
    let mut d = Drawing::new_metric();
    d.header.set_i64("INSUNITS", 6);
    put(&mut d, Kind::Machine, "Press", 4.0, 3.0, 0.0, 0.0);
    let r = run(
        &d,
        json!([
            { "id": "a", "type": "separation", "from": { "name": "tank*" }, "to": "boundary", "min": 1, "unit": "m" },
            { "id": "b", "type": "separation", "from": { "kind": "machine" }, "to": "boundary", "min": 1, "unit": "m" },
            { "id": "c", "type": "separation", "from": { "kind": "machine" }, "to": { "kind": "building" }, "min": 1, "unit": "m" },
            { "id": "d", "type": "separation", "from": { "kind": "machine" }, "to": { "kind": "machine" }, "min": 1, "unit": "m" },
            { "id": "e", "type": "setback", "min": 1, "unit": "m" },
            { "id": "f", "type": "coverage", "max": 0.5 },
            { "id": "g", "type": "clearance" },
            { "id": "h", "type": "max-height", "items": { "kind": "yard" }, "max": 5, "unit": "m" },
        ]),
    );
    assert!(r.results.iter().all(|x| x.status == Status::NotChecked && !x.reason.is_empty() && x.checks.is_empty()), "{r:?}");
    assert!(result(&r, "a").reason.contains("`from`") && result(&r, "b").reason.contains("boundary") && result(&r, "c").reason.contains("`to`"));
    assert_eq!((r.status(), r.to_json()["notChecked"].as_u64()), ("incomplete", Some(8)));
    assert_eq!(run(&d, json!([])).status(), "no-rules");
}

fn item<'a>(items: &'a [Item], name: &str) -> &'a Item {
    items.iter().find(|i| i.name == name).unwrap()
}

#[test]
fn overlaps_setbacks_coverage_and_heights() {
    let mut d = drawing(6, 100.0, 100.0);
    put(&mut d, Kind::Building, "Hall", 40.0, 40.0, 30.0, 30.0);
    put(&mut d, Kind::Building, "Office", 20.0, 10.0, 60.0, 30.0); // flush against the hall
    put(&mut d, Kind::Building, "Store", 20.0, 20.0, 55.0, 55.0); // 5 × 5 m into the hall's corner
    put(&mut d, Kind::Machine, "Press", 4.0, 3.0, 30.0, 30.0); // on the hall's floor
    put(&mut d, Kind::Machine, "Saw", 4.0, 4.0, 50.0, 20.0); // across the hall's wall
    put(&mut d, Kind::Yard, "Car park", 20.0, 10.0, 90.0, 95.0); // touches the plot's top edge
    let items = site::items(&d);
    assert_eq!(item(&items, "Hall").area(), 1600.0);
    let r = run(
        &d,
        json!([
            { "id": "clash", "type": "no-overlap" },
            { "id": "line", "type": "setback", "min": 0, "unit": "m" },
            { "id": "strip", "type": "setback", "items": { "kind": "building" }, "min": 10, "unit": "m" },
            { "id": "cover", "type": "coverage", "max": 0.2 },
            { "id": "cover-ok", "type": "coverage", "max": 0.22 },
            { "id": "tall", "type": "max-height", "max": 3, "unit": "m" },
            { "id": "low", "type": "max-height", "max": 9, "unit": "ft" },
        ]),
    );
    let clash = result(&r, "clash");
    assert_eq!((clash.status, clash.checked, clash.failed), (Status::Fail, 15, 2), "{clash:?}");
    let pairs: Vec<(String, f64)> = clash.to_json()["checks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| (format!("{}+{}", c["from"]["name"].as_str().unwrap(), c["to"]["name"].as_str().unwrap()), c["measured"].as_f64().unwrap()))
        .collect();
    assert!(pairs.contains(&("Hall+Store".into(), 25.0)) && pairs.contains(&("Hall+Saw".into(), 8.0)), "{pairs:?}");
    // Flush against the boundary is inside it.
    assert_eq!(result(&r, "line").status, Status::Pass);
    let strip = result(&r, "strip");
    assert_eq!((strip.status, strip.checked, strip.failed), (Status::Pass, 3, 0));
    // 1600 + 200 + 400 m² of buildings on 10,000 m².
    let cover = result(&r, "cover");
    assert!(cover.status == Status::Fail && (cover.checks[0].measured - 0.22).abs() < 1e-12);
    assert_eq!(result(&r, "cover-ok").status, Status::Pass);
    assert_eq!(result(&r, "tall").status, Status::Pass);
    let low = result(&r, "low");
    assert!(low.status == Status::Fail && low.failed == 6 && (low.checks[0].measured - 3.0 / 0.3048).abs() < 1e-9);
}

#[test]
fn items_on_different_levels_do_not_clash() {
    let mut d = drawing(6, 50.0, 50.0);
    let spec = ItemSpec {
        kind: Kind::Machine,
        name: "Duct".into(),
        width: 10.0,
        depth: 2.0,
        height: 1.0,
        clearance: 0.0,
        round: false,
        props: Default::default(),
    };
    site::place(&mut d, &spec, Vec2::new(20.0, 20.0), 0.0, 4.0).unwrap();
    put(&mut d, Kind::Machine, "Press", 4.0, 3.0, 20.0, 20.0);
    let rule = json!([{ "id": "clash", "type": "no-overlap" }]);
    // The duct runs from 4 m to 5 m, over the 3 m press.
    assert_eq!(run(&d, rule.clone()).status(), "pass");
    site::place(&mut d, &spec, Vec2::new(20.0, 20.0), 0.0, 2.5).unwrap();
    assert_eq!(run(&d, rule).status(), "fail");
}

#[test]
fn clear_strips() {
    let mut d = drawing(6, 100.0, 100.0);
    let press = ItemSpec {
        kind: Kind::Machine,
        name: "Press".into(),
        width: 4.0,
        depth: 4.0,
        height: 3.0,
        clearance: 1.5,
        round: false,
        props: Default::default(),
    };
    site::place(&mut d, &press, Vec2::new(20.0, 20.0), 0.0, 0.0).unwrap();
    put(&mut d, Kind::Storage, "Rack", 2.0, 2.0, 24.0, 20.0); // 1 m from the press
    put(&mut d, Kind::Storage, "Bin", 2.0, 2.0, 20.0, 24.5); // 1.5 m from it: just clear
    put(&mut d, Kind::Building, "Hall", 60.0, 60.0, 40.0, 40.0); // holds them all
    let r = run(&d, json!([{ "id": "strip", "type": "clearance" }, { "id": "racks", "type": "clearance", "items": { "kind": "storage" } }]));
    let s = result(&r, "strip");
    assert_eq!((s.status, s.failed, s.limit), (Status::Fail, 1, None));
    let j = s.to_json();
    assert_eq!((j["checks"][0]["from"]["name"].as_str(), j["checks"][0]["to"]["name"].as_str()), (Some("Press"), Some("Rack")));
    assert_eq!(
        (j["checks"][0]["measured"].as_f64(), j["checks"][0]["limit"].as_f64(), j["checks"][0]["margin"].as_f64()),
        (Some(1.0), Some(1.5), Some(-0.5))
    );
    // The racks ask for no strip of their own.
    assert_eq!(result(&r, "racks").status, Status::NotChecked);
}

#[test]
fn circles_are_measured_exactly() {
    let circle = |x: f64, y: f64, r: f64| Shape::Circle { centre: Vec2::new(x, y), radius: r };
    // Shell to shell.
    let g = shape_gap(circle(0.0, 0.0, 55.0), circle(146.0, 0.0, 55.0)).unwrap();
    assert!((g.distance - 36.0).abs() < 1e-12 && (g.a.x - 55.0).abs() < 1e-12 && (g.b.x - 91.0).abs() < 1e-12, "{g:?}");
    assert_eq!(shape_gap(circle(0.0, 0.0, 5.0), circle(8.0, 0.0, 5.0)).unwrap().distance, 0.0);
    assert_eq!(shape_gap(circle(0.0, 0.0, 5.0), circle(0.0, 0.0, 2.0)).unwrap().distance, 0.0);
    // A circle and a wall, either way round; the points lie on the shell and on the wall.
    let wall = rect(10.0, -20.0, 2.0, 40.0);
    let g = shape_gap(circle(0.0, 0.0, 4.0), Shape::Polygon(&wall)).unwrap();
    assert!((g.distance - 6.0).abs() < 1e-12 && g.a.near(Vec2::new(4.0, 0.0), 1e-12) && g.b.near(Vec2::new(10.0, 0.0), 1e-12), "{g:?}");
    let back = shape_gap(Shape::Polygon(&wall), circle(0.0, 0.0, 4.0)).unwrap();
    assert!(back.a.near(g.b, 1e-12) && back.b.near(g.a, 1e-12));
    assert_eq!(shape_gap(circle(9.0, 0.0, 4.0), Shape::Polygon(&wall)).unwrap().distance, 0.0);
    // Inside a plot: clear of the line, touching it, and across it.
    let plot = rect(0.0, 0.0, 100.0, 100.0);
    assert!(shape_inside(&plot, circle(50.0, 50.0, 50.0)) && shape_inside(&plot, circle(10.0, 10.0, 5.0)));
    assert!(!shape_inside(&plot, circle(4.0, 50.0, 5.0)) && !shape_inside(&plot, circle(-20.0, 50.0, 5.0)));
    // Shared area: apart, touching, one in the other, and two unit circles one radius apart.
    let o = Vec2::ZERO;
    assert_eq!(circle_overlap(o, 1.0, Vec2::new(3.0, 0.0), 1.0), 0.0);
    assert_eq!(circle_overlap(o, 1.0, Vec2::new(2.0, 0.0), 1.0), 0.0);
    assert!((circle_overlap(o, 3.0, Vec2::new(1.0, 0.0), 1.0) - std::f64::consts::PI).abs() < 1e-12);
    let lens = 2.0 * std::f64::consts::PI / 3.0 - 3f64.sqrt() / 2.0;
    assert!((circle_overlap(o, 1.0, Vec2::new(1.0, 0.0), 1.0) - lens).abs() < 1e-12);
    assert_eq!(circle_overlap(o, 1.0, Vec2::new(f64::NAN, 0.0), 1.0), 0.0);
}

/// Round tanks in feet: 110 ft tanks on 146 ft centres stand 36 ft apart, shell to shell.
#[test]
fn round_tanks_and_properties_in_rules() {
    let mut d = drawing(2, 800.0, 500.0);
    let tank = |name: &str, class: &str| ItemSpec {
        kind: Kind::Storage,
        name: name.into(),
        width: 110.0 * 0.3048,
        depth: 110.0 * 0.3048,
        height: 14.0,
        clearance: 0.0,
        round: true,
        props: [("class".to_string(), class.to_string())].into_iter().collect(),
    };
    site::place(&mut d, &tank("T1", "IB"), Vec2::new(100.0, 100.0), 0.0, 0.0).unwrap();
    site::place(&mut d, &tank("T2", "IB"), Vec2::new(246.0, 100.0), 0.0, 0.0).unwrap();
    site::place(&mut d, &tank("T3", "IIIA"), Vec2::new(246.0, 246.0), 0.0, 0.0).unwrap();
    let rule = |id: &str, min: f64, class: &str| {
        json!({ "id": id, "type": "separation", "from": { "props": { "class": class } },
        "to": { "kind": "storage" }, "min": min, "unit": "ft" })
    };
    let r = run(
        &d,
        json!([rule("ok", 36.0, "I*"), rule("short", 36.667, "I?"), rule("none", 1.0, "II"), rule("any", 36.0, "*"),
        { "id": "clash", "type": "no-overlap" }, { "id": "line", "type": "setback", "min": 45, "unit": "ft" }]),
    );
    let ok = result(&r, "ok");
    assert_eq!((ok.status, ok.checked), (Status::Pass, 3), "{ok:?}");
    assert!(ok.checks.iter().all(|c| (c.measured - 36.0).abs() < 1e-9));
    // Only the two class IB tanks are measured from; each is 36 ft from its neighbour.
    let short = result(&r, "short");
    assert_eq!((short.status, short.failed), (Status::Fail, 3));
    assert!(short.checks.iter().all(|c| (c.measured - 36.0).abs() < 1e-9 && !c.pass));
    assert_eq!(result(&r, "none").status, Status::NotChecked);
    assert_eq!(result(&r, "any").checked, 3);
    assert_eq!(result(&r, "clash").status, Status::Pass);
    // T1's shell is 45 ft from the west and south lines.
    let line = result(&r, "line");
    assert!(line.status == Status::Pass && line.checks.iter().any(|c| (c.measured - 45.0).abs() < 1e-9), "{line:?}");
    // Two tanks pushed together clash by a lens, measured exactly.
    site::place(&mut d, &tank("T4", "IB"), Vec2::new(155.0, 100.0), 0.0, 0.0).unwrap();
    let clash = run(&d, json!([{ "id": "clash", "type": "no-overlap" }]));
    let c = result(&clash, "clash");
    assert_eq!((c.status, c.failed), (Status::Fail, 2));
    let lens = circle_overlap(Vec2::new(100.0, 100.0), 55.0, Vec2::new(155.0, 100.0), 55.0);
    assert!(c.checks.iter().any(|k| (k.measured - lens).abs() < 1e-6), "{c:?}");
    // A selector with properties writes back.
    let set = RuleSet::from_json(&json!([rule("ok", 36.0, "I*")])).unwrap();
    assert_eq!(set.to_json()["rules"][0]["from"], json!({ "props": { "class": "I*" } }));
    assert!(RuleSet::from_json(&json!([{ "id": "x", "type": "no-overlap", "items": { "props": { "class": "" } } }])).is_err());
    assert!(RuleSet::from_json(&json!([{ "id": "x", "type": "no-overlap", "items": { "props": ["class"] } }])).is_err());
}

#[test]
fn property_values_compare_as_numbers() {
    assert!(value_matches(">50000", "80,000") && !value_matches(">50000", "50000") && value_matches(">=50000", "50000"));
    assert!(value_matches("<3", "2.5") && value_matches("<= 3", "3") && value_matches("=2", "2.0") && !value_matches("=2", "3"));
    // Text is no number; a pattern that is no comparison is a name pattern.
    assert!(!value_matches(">5", "big") && value_matches(">x", ">x") && value_matches("I*", "IB"));
}

/// Fifteen 110 ft tanks, three rows of five, in a 732 × 449 ft dike with a 4 ft wall.
fn farm(spacing: f64) -> Drawing {
    let mut d = drawing(2, 2000.0, 1200.0);
    let ft = 0.3048;
    let dike = ItemSpec {
        kind: Kind::Containment,
        name: "Dike".into(),
        width: 732.0 * ft,
        depth: 449.0 * ft,
        height: 4.0 * ft,
        clearance: 0.0,
        round: false,
        props: Default::default(),
    };
    site::place(&mut d, &dike, Vec2::new(366.0, 224.5), 0.0, 0.0).unwrap();
    let pitch = 110.0 + spacing;
    for n in 0..15 {
        let tank = ItemSpec {
            kind: Kind::Storage,
            name: format!("T{}", n + 1),
            width: 110.0 * ft,
            depth: 110.0 * ft,
            height: 48.0 * ft,
            clearance: 0.0,
            round: true,
            props: [("capacity-gal".to_string(), "3,360,000".to_string())].into_iter().collect(),
        };
        let at = Vec2::new(74.0 + (n % 5) as f64 * pitch, 78.5 + (n / 5) as f64 * pitch);
        site::place(&mut d, &tank, at, 0.0, 0.0).unwrap();
    }
    d
}

#[test]
fn a_tank_farm_is_checked_by_diameters_rows_counts_and_its_dike() {
    let d = farm(36.0);
    let rules = json!([
        { "id": "sixth", "type": "separation", "from": { "kind": "storage" }, "to": { "kind": "storage" }, "min": 3, "unit": "ft", "per": { "factor": "1/6", "of": "sum-of-diameters" } },
        { "id": "one-and-a-half", "type": "separation", "from": { "props": { "capacity-gal": ">2100000" } }, "to": { "kind": "storage" }, "unit": "ft", "per": { "factor": 1.5, "of": "larger-diameter" } },
        { "id": "floor", "type": "separation", "from": { "kind": "storage" }, "to": { "kind": "storage" }, "min": 3, "unit": "ft", "per": { "factor": 0.01, "of": "smaller-diameter" } },
        { "id": "reach", "type": "open-side", "items": { "kind": "storage" } },
        { "id": "dike", "type": "containment", "capacity": { "prop": "capacity-gal", "unit": "gal" }, "unit": "ft3" },
        { "id": "dike-shell", "type": "containment", "unit": "gal" },
        { "id": "curbs", "type": "count", "items": { "props": { "role": "subdivision" } }, "per": { "props": { "capacity-gal": ">100000" } }, "min": 1 },
        { "id": "tanks", "type": "count", "items": { "kind": "storage" }, "max": 15 },
        { "id": "clash", "type": "no-overlap" },
    ]);
    let r = run(&d, rules.clone());
    // One-sixth of 220 ft is 36.667 ft: 36 ft is short of it, for every tank.
    let sixth = result(&r, "sixth");
    assert_eq!((sixth.status, sixth.limit), (Status::Fail, None));
    assert!(sixth.checks.iter().all(|c| (c.limit - 220.0 / 6.0).abs() < 1e-9 && (c.measured - 36.0).abs() < 1e-9 && !c.pass), "{sixth:?}");
    let wide = result(&r, "one-and-a-half");
    assert!(wide.status == Status::Fail && (wide.checks[0].limit - 165.0).abs() < 1e-9);
    // 1 % of 110 ft is less than the 3 ft floor, which holds.
    let floor = result(&r, "floor");
    assert!(floor.status == Status::Pass && floor.checks.iter().all(|c| c.limit == 3.0));
    // The three tanks in the middle of the middle row have a neighbour on every side.
    let reach = result(&r, "reach");
    assert_eq!((reach.status, reach.checked, reach.failed), (Status::Fail, 15, 3));
    let boxed: Vec<String> =
        reach.to_json()["checks"].as_array().unwrap().iter().take(3).map(|c| c["from"]["name"].as_str().unwrap().to_string()).collect();
    assert_eq!(boxed, ["T7", "T8", "T9"]);
    assert_eq!(reach.to_json()["checks"][0]["details"], json!({ "east": 0.0, "west": 0.0, "north": 0.0, "south": 0.0 }));
    // The dike: 732 × 449 × 4 ft, less fourteen tanks below the wall, against one tank.
    let dike = result(&r, "dike").to_json();
    let c = &dike["checks"][0];
    let tank = std::f64::consts::PI * 55.0 * 55.0;
    let net = 732.0 * 449.0 * 4.0 - 14.0 * tank * 4.0;
    let one = 3_360_000.0 * 231.0 / 1728.0;
    assert_eq!((dike["status"].as_str(), c["from"]["name"].as_str(), c["details"]["items"].as_f64()), (Some("pass"), Some("Dike"), Some(15.0)));
    assert!((c["measured"].as_f64().unwrap() - net).abs() < 1e-3 && (c["limit"].as_f64().unwrap() - one).abs() < 1e-3, "{c}");
    assert!((c["details"]["ratio"].as_f64().unwrap() - net / one).abs() < 1e-6);
    assert!((c["details"]["wallNeeded"].as_f64().unwrap() - one / (732.0 * 449.0 - 14.0 * tank)).abs() < 1e-5);
    // By shell volume the largest tank is 110 ft across and 48 ft high.
    let shell = result(&r, "dike-shell");
    assert!(shell.status == Status::Pass && (shell.checks[0].limit - tank * 48.0 * 1728.0 / 231.0).abs() < 1.0, "{shell:?}");
    // No subdivision for any of the fifteen tanks over 100,000 gal.
    let curbs = result(&r, "curbs");
    assert_eq!((curbs.status, curbs.checks[0].measured, curbs.checks[0].limit), (Status::Fail, 0.0, 15.0));
    assert_eq!(result(&r, "tanks").status, Status::Pass);
    // Tanks stand in their dike without clashing with it.
    assert_eq!(result(&r, "clash").status, Status::Pass);
    assert_eq!(RuleSet::from_text(&RuleSet::from_json(&rules).unwrap().to_text()).unwrap(), RuleSet::from_json(&rules).unwrap());

    // At 36.667 ft the one-sixth rule holds; two rows of five box no tank in.
    assert_eq!(result(&run(&farm(36.667), rules.clone()), "sixth").status, Status::Pass);
    let mut two = drawing(2, 2000.0, 1200.0);
    for n in 0..10 {
        let tank = ItemSpec {
            kind: Kind::Storage,
            name: format!("T{n}"),
            width: 10.0,
            depth: 10.0,
            height: 5.0,
            clearance: 0.0,
            round: true,
            props: Default::default(),
        };
        site::place(&mut two, &tank, Vec2::new(100.0 + (n % 5) as f64 * 60.0, 100.0 + (n / 5) as f64 * 60.0), 0.0, 0.0).unwrap();
    }
    let r2 = run(&two, rules);
    assert_eq!(result(&r2, "reach").status, Status::Pass);
    // No dike, no capacity property, square items against a diameter rule: not checked.
    assert_eq!(result(&r2, "dike").status, Status::NotChecked);
    assert_eq!(result(&r2, "curbs").status, Status::NotChecked);
    let mut boxes = drawing(6, 100.0, 100.0);
    put(&mut boxes, Kind::Storage, "A", 5.0, 5.0, 10.0, 10.0);
    put(&mut boxes, Kind::Storage, "B", 5.0, 5.0, 30.0, 10.0);
    put(&mut boxes, Kind::Containment, "Bund", 40.0, 20.0, 20.0, 10.0);
    let rb = run(
        &boxes,
        json!([
            { "id": "sixth", "type": "separation", "to": { "kind": "storage" }, "unit": "m", "per": { "factor": "1/6", "of": "sum-of-diameters" } },
            { "id": "dike", "type": "containment", "capacity": { "prop": "capacity", "unit": "m3" }, "unit": "m3" },
            { "id": "bund", "type": "containment", "factor": 1.1, "unit": "m3" },
        ]),
    );
    assert!(result(&rb, "sixth").reason.contains("round") && result(&rb, "dike").reason.contains("capacity"));
    // 40 × 20 × 3 m gross, less one 5 × 5 × 3 m box, against 110 % of the other.
    let bund = result(&rb, "bund");
    assert!(bund.status == Status::Pass && (bund.checks[0].measured - 2325.0).abs() < 1e-9 && (bund.checks[0].limit - 82.5).abs() < 1e-9, "{bund:?}");
    for bad in [
        json!({ "id": "x", "type": "separation", "to": "boundary", "unit": "m", "per": { "factor": 0, "of": "sum-of-diameters" } }),
        json!({ "id": "x", "type": "separation", "to": "boundary", "unit": "m", "per": { "factor": "1/0", "of": "sum-of-diameters" } }),
        json!({ "id": "x", "type": "separation", "to": "boundary", "unit": "m", "per": { "factor": 1, "of": "radius" } }),
        json!({ "id": "x", "type": "count", "min": 1, "max": 2 }),
        json!({ "id": "x", "type": "count" }),
        json!({ "id": "x", "type": "open-side", "min": 5 }),
        json!({ "id": "x", "type": "containment", "unit": "m" }),
        json!({ "id": "x", "type": "containment", "unit": "m3", "capacity": { "unit": "gal" } }),
    ] {
        assert!(Rule::from_json(&bad, "rule").is_err(), "{bad}");
    }
}
