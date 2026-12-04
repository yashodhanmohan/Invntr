//! The rule commands (`rules.*`) and the measurements behind them (`site.distance`,
//! `site.clashes`): the rule set as data in the drawing, the check, undo and the file round trip.

use bench_draft_engine::Session;
use bench_draft_engine::doc::Handle;
use serde_json::{Value, json};

/// A 600 × 400 ft yard: a warehouse, a tank, and a fill connection 20 ft from the warehouse and
/// another 15 ft from the tank.
fn yard() -> Session {
    let mut s = { bench_mason_draft::register_alone(); Session::empty() };
    s.execute("site.new", &json!({ "units": "ft", "size": [600, 400] })).unwrap();
    s.execute(
        "place.batch",
        &json!({ "items": [
            { "kind": "building", "name": "Warehouse W1", "width": 100, "depth": 50, "height": 20, "at": [150, 200] },
            { "kind": "storage", "name": "Tank T1", "width": 20, "depth": 20, "height": 12, "at": [400, 200] },
            { "kind": "handling", "name": "S2 fill connection", "width": 1, "depth": 1, "height": 3, "at": [220, 200] },
            { "kind": "handling", "name": "S4 fill connection", "width": 1, "depth": 1, "height": 3, "at": [425, 200] },
        ]}),
    )
    .unwrap();
    s
}

fn separation(id: &str, from: &str, min: f64) -> Value {
    json!({ "id": id, "type": "separation", "from": { "name": from }, "to": [{ "kind": "building" }, { "kind": "storage" }, "boundary"],
        "min": min, "unit": "ft", "measure": "centre", "citation": "the yard standard, 3.1" })
}

fn handle(s: &mut Session, name: &str) -> String {
    let list = s.execute("place.list", &json!({})).unwrap();
    list["items"].as_array().unwrap().iter().find(|i| i["name"] == name).unwrap()["handle"].as_str().unwrap().to_string()
}

fn result<'a>(report: &'a Value, id: &str) -> &'a Value {
    report["results"].as_array().unwrap().iter().find(|r| r["id"] == id).unwrap()
}

#[test]
fn a_rule_set_is_checked_with_measured_values_and_limits() {
    let mut s = yard();
    assert_eq!(s.execute("rules.check", &json!({})).unwrap()["status"], "no-rules");
    let set = s
        .execute("rules.set", &json!({ "rules": { "name": "Yard", "rules": [separation("near", "S2*", 25.0), separation("far", "S4*", 15.0)] } }))
        .unwrap();
    assert_eq!((set["count"].as_u64(), set["name"].as_str()), (Some(2), Some("Yard")));

    let r = s.execute("rules.check", &json!({})).unwrap();
    assert_eq!(
        (r["status"].as_str(), r["passed"].as_u64(), r["failed"].as_u64(), r["notChecked"].as_u64()),
        (Some("fail"), Some(1), Some(1), Some(0))
    );
    assert_eq!((r["ruleSet"].as_str(), r["units"].as_str()), (Some("Yard"), Some("ft")));
    let near = result(&r, "near");
    assert_eq!(
        (near["status"].as_str(), near["limit"].as_f64(), near["bound"].as_str(), near["unit"].as_str()),
        (Some("fail"), Some(25.0), Some("min"), Some("ft"))
    );
    assert_eq!(near["citation"], "the yard standard, 3.1");
    let c = &near["checks"][0];
    assert_eq!((c["measured"].as_f64(), c["margin"].as_f64(), c["pass"].as_bool()), (Some(20.0), Some(-5.0), Some(false)));
    assert_eq!((c["from"]["name"].as_str(), c["to"]["name"].as_str()), (Some("S2 fill connection"), Some("Warehouse W1")));
    // The connection at exactly 15 ft passes a 15 ft rule.
    let far = result(&r, "far");
    assert_eq!(
        (far["status"].as_str(), far["checks"][0]["measured"].as_f64(), far["checks"][0]["to"]["name"].as_str()),
        (Some("pass"), Some(15.0), Some("Tank T1"))
    );
    // The command line names the failure and its numbers.
    let message = r["message"].as_str().unwrap();
    assert!(message.contains("1 passed, 1 failed") && message.contains("near: S2 fill connection to Warehouse W1: 20.0 ft, min 25.0"), "{message}");

    // One rule alone; an unknown rule is an error.
    let one = s.execute("rules.check", &json!({ "id": "far" })).unwrap();
    assert_eq!((one["status"].as_str(), one["rules"].as_u64()), (Some("pass"), Some(1)));
    assert!(s.execute("rules.check", &json!({ "id": "nope" })).is_err());
}

#[test]
fn rules_are_added_replaced_removed_and_undone() {
    let mut s = yard();
    s.execute("rules.add", &json!({ "rule": separation("near", "S2*", 25.0) })).unwrap();
    s.execute("rules.add", &json!({ "rule": { "id": "cover", "type": "coverage", "max": 0.5 } })).unwrap();
    // The same id replaces.
    let list = s.execute("rules.add", &json!({ "rule": separation("NEAR", "S2*", 20.0) })).unwrap();
    assert_eq!((list["count"].as_u64(), list["rules"][0]["min"].as_f64()), (Some(2), Some(20.0)));
    assert_eq!(s.execute("rules.check", &json!({})).unwrap()["status"], "pass");
    s.undo().unwrap();
    assert_eq!(s.execute("rules.check", &json!({})).unwrap()["status"], "fail");

    let list = s.execute("rules.remove", &json!({ "id": "near" })).unwrap();
    assert_eq!((list["count"].as_u64(), list["rules"][0]["id"].as_str()), (Some(1), Some("cover")));
    assert!(s.execute("rules.remove", &json!({ "id": "near" })).is_err());
    s.execute("rules.set", &json!({ "rules": null })).unwrap();
    assert_eq!(s.execute("rules.list", &json!({})).unwrap()["count"], 0);
    assert!(s.doc().unwrap().site_rules.is_empty());

    // A slip in a rule is refused with the place named, and changes nothing.
    for bad in [
        json!({}),
        json!({ "rule": { "id": "x", "type": "separation", "to": "boundary", "min": 5 } }),
        json!({ "rule": { "id": "x", "type": "setback", "min": 1, "unit": "m", "mni": 2 } }),
    ] {
        assert!(s.execute("rules.add", &bad).is_err(), "{bad}");
    }
    assert!(s.execute("rules.set", &json!({})).is_err());
    assert!(s.execute("rules.set", &json!({ "rules": [], "file": "x.rules.json" })).is_err());
    assert!(s.doc().unwrap().site_rules.is_empty());
    let types = s.execute("rules.types", &json!({})).unwrap();
    assert_eq!(types["types"].as_array().unwrap().len(), 9);
}

#[test]
fn rules_survive_dxf_dwg_and_a_rules_file() {
    let mut s = yard();
    s.execute("rules.set", &json!({ "rules": [separation("near", "S2*", 25.0)] })).unwrap();
    let rules = s.doc().unwrap().site_rules.clone();
    let text = bench_draft_io::write_dxf(s.doc().unwrap());
    assert_eq!(bench_draft_io::read_dxf(text.as_bytes()).unwrap().site_rules, rules);

    let dir = std::env::temp_dir().join(format!("masoncraft-rules-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let dwg = dir.join("yard.dwg");
    std::fs::write(&dwg, bench_draft_io::write(s.doc().unwrap(), &dwg).unwrap()).unwrap();
    assert_eq!(bench_draft_io::read(&std::fs::read(&dwg).unwrap(), &dwg).unwrap().site_rules, rules);

    // Out to a .rules.json, and into another site.
    let path = dir.join("yard.rules.json");
    let out = s.execute("rules.export", &json!({ "path": path })).unwrap();
    assert_eq!(out["count"], 1);
    let mut other = yard();
    let set = other.execute("rules.set", &json!({ "file": path })).unwrap();
    assert_eq!(set["rules"][0]["id"], "near");
    assert_eq!(other.execute("rules.check", &json!({})).unwrap()["status"], "fail");
    std::fs::write(&path, "{ not json").unwrap();
    assert!(other.execute("rules.set", &json!({ "file": path })).is_err());
    assert!(other.execute("rules.set", &json!({ "file": dir.join("missing.rules.json") })).is_err());
    assert_eq!(other.execute("rules.list", &json!({})).unwrap()["count"], 1);
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn rules_that_can_not_be_read_are_an_error_not_a_pass() {
    let mut s = yard();
    s.doc_mut().unwrap().site_rules = r#"{"rules":[{"id":"x","type":"from-the-future"}]}"#.to_string();
    for cmd in ["rules.check", "rules.list"] {
        let e = s.execute(cmd, &json!({})).unwrap_err().to_string();
        assert!(e.contains("can't be read"), "{e}");
    }
}

#[test]
fn the_distance_between_two_items_and_to_the_boundary() {
    let mut s = yard();
    let (w, t, s2) = (handle(&mut s, "Warehouse W1"), handle(&mut s, "Tank T1"), handle(&mut s, "S2 fill connection"));
    // Face to face: 200 to 390 ft.
    let r = s.execute("site.distance", &json!({ "from": w, "to": t })).unwrap();
    assert_eq!((r["distance"].as_f64(), r["units"].as_str(), r["measure"].as_str()), (Some(190.0), Some("ft"), Some("edge")));
    assert_eq!(r["points"], json!([[200.0, 190.0], [390.0, 190.0]]));
    assert_eq!(r["to"]["name"], "Tank T1");
    // From the connection's edge and from its centre.
    assert_eq!(s.execute("site.distance", &json!({ "from": s2, "to": w })).unwrap()["distance"], 19.5);
    assert_eq!(s.execute("site.distance", &json!({ "from": s2, "to": w, "measure": "centre" })).unwrap()["distance"], 20.0);
    // The warehouse's south face is 175 ft from the plot line, its west face 100 ft.
    let b = s.execute("site.distance", &json!({ "from": w, "to": "boundary" })).unwrap();
    assert_eq!((b["distance"].as_f64(), b["to"].as_str()), (Some(100.0), Some("boundary")));

    assert!(s.execute("site.distance", &json!({ "from": w })).is_err());
    assert!(s.execute("site.distance", &json!({ "from": w, "to": "FFFF" })).is_err());
    assert!(s.execute("site.distance", &json!({ "from": w, "to": t, "measure": "corner" })).is_err());
    let line = s.execute("line", &json!({ "points": [[0, 0], [5, 5]] })).unwrap();
    let line = line["handle"].as_str().or(line["handles"][0].as_str()).map(str::to_string);
    if let Some(h) = line.and_then(|h| Handle::parse_hex(&h)) {
        assert!(s.execute("site.distance", &json!({ "from": w, "to": h.hex() })).is_err());
    }
}

#[test]
fn clashes_are_found_and_touching_is_not_one() {
    let mut s = { bench_mason_draft::register_alone(); Session::empty() };
    s.execute("site.new", &json!({ "size": [100, 100] })).unwrap();
    assert_eq!(s.execute("site.clashes", &json!({})).unwrap()["count"], 0);
    let place = |s: &mut Session, name: &str, kind: &str, w: f64, d: f64, x: f64, y: f64| {
        s.execute("place.item", &json!({ "kind": kind, "name": name, "width": w, "depth": d, "at": [x, y] })).unwrap();
    };
    place(&mut s, "Hall", "building", 40.0, 40.0, 30.0, 30.0);
    place(&mut s, "Office", "building", 20.0, 10.0, 60.0, 30.0);
    place(&mut s, "Press", "machine", 4.0, 3.0, 30.0, 30.0);
    let r = s.execute("site.clashes", &json!({})).unwrap();
    assert_eq!((r["count"].as_u64(), r["items"].as_u64(), r["message"].as_str()), (Some(0), Some(3), Some("No clashes among 3 item(s)")));
    place(&mut s, "Store", "building", 20.0, 20.0, 55.0, 55.0);
    let r = s.execute("site.clashes", &json!({})).unwrap();
    assert_eq!((r["count"].as_u64(), r["areaUnits"].as_str()), (Some(1), Some("m²")));
    let c = &r["clashes"][0];
    assert_eq!((c["a"]["name"].as_str(), c["b"]["name"].as_str(), c["area"].as_f64()), (Some("Hall"), Some("Store"), Some(25.0)));
}

#[test]
fn a_containment_reports_what_it_holds() {
    let mut s = { bench_mason_draft::register_alone(); Session::empty() };
    s.execute("site.new", &json!({ "units": "ft", "size": [1000, 600] })).unwrap();
    assert_eq!(s.execute("site.containment", &json!({})).unwrap()["count"], 0);
    s.execute("place.item", &json!({ "kind": "containment", "name": "Dike A", "width": 300, "depth": 150, "height": 4, "at": [200, 100] })).unwrap();
    let empty = s.execute("site.containment", &json!({})).unwrap();
    assert_eq!((empty["count"].as_u64(), empty["containments"][0]["items"].as_u64(), empty["unit"].as_str()), (Some(1), Some(0), Some("ft3")));
    for (name, x) in [("T1", 125.0), ("T2", 275.0)] {
        s.execute("place.item", &json!({ "kind": "storage", "name": name, "diameter": 100, "height": 40, "at": [x, 100] })).unwrap();
    }
    let r = s.execute("site.containment", &json!({})).unwrap();
    let c = &r["containments"][0];
    let tank = std::f64::consts::PI * 2500.0;
    assert_eq!(
        (c["containment"]["name"].as_str(), c["items"].as_u64(), c["wallHeight"].as_f64(), c["gross"].as_f64()),
        (Some("Dike A"), Some(2), Some(4.0), Some(180000.0))
    );
    assert!((c["displaced"].as_f64().unwrap() - tank * 4.0).abs() < 1e-2 && (c["net"].as_f64().unwrap() - (180000.0 - tank * 4.0)).abs() < 1e-2);
    assert!((c["largest"]["capacity"].as_f64().unwrap() - tank * 40.0).abs() < 1e-2);
    // The wall that would hold one full tank: its volume over the floor the other leaves free.
    assert!((c["wallNeeded"].as_f64().unwrap() - tank * 40.0 / (45000.0 - tank)).abs() < 1e-5, "{c}");
    assert!(r["message"].as_str().unwrap().starts_with("Dike A: net "));
    let gal = s.execute("site.containment", &json!({ "unit": "gal" })).unwrap();
    assert!((gal["containments"][0]["gross"].as_f64().unwrap() - 180000.0 * 1728.0 / 231.0).abs() < 1e-2);
    assert!(s.execute("site.containment", &json!({ "unit": "acre" })).is_err());
    // The dike takes no area from the site's numbers, and holds its tanks without a clash.
    let info = s.execute("site.info", &json!({})).unwrap();
    assert_eq!((info["kinds"]["containment"].as_u64(), info["footprints"].as_f64()), (Some(1), Some((2.0 * tank * 100.0).round() / 100.0)));
    assert_eq!(s.execute("site.clashes", &json!({})).unwrap()["count"], 0);
}
