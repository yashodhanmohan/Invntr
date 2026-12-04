//! The flow commands (`flow.*`) and the layout search (`layout.search`): the from-to table in the
//! drawing, totals on a site and by tables, and seeded searches that keep the layout legal.

use bench_draft_engine::Session;
use bench_mason_scene::site;
use serde_json::{Value, json};

/// A 100 × 60 m plot with three machines in a row.
fn shop() -> Session {
    let mut s = { bench_mason_draft::register_alone(); Session::empty() };
    s.execute("site.new", &json!({ "size": [100, 60] })).unwrap();
    for (name, x, y) in [("Saw", 10.0, 10.0), ("Press", 40.0, 10.0), ("Paint", 40.0, 50.0)] {
        s.execute("place.item", &json!({ "kind": "machine", "name": name, "width": 4, "depth": 2, "at": [x, y] })).unwrap();
    }
    s
}

fn temp(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("masoncraft-flow-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn flows_are_set_listed_and_totalled_on_the_site() {
    let mut s = shop();
    assert!(s.execute("flow.total", &json!({})).is_err(), "no flows yet");
    let set = s
        .execute(
            "flow.set",
            &json!({ "flows": [["Saw", "Press", 2], { "from": "press", "to": "Paint", "value": 3 }, ["Paint", "Store", 5]], "unit": "trips/day" }),
        )
        .unwrap();
    assert_eq!((set["flows"].as_array().unwrap().len(), set["things"].as_array().unwrap().len(), set["unit"].as_str()), (3, 4, Some("trips/day")));
    // 2 × 30 + 3 × 40; the store is not placed.
    let t = s.execute("flow.total", &json!({})).unwrap();
    assert_eq!(
        (t["total"].as_f64(), t["by"].as_str(), t["metric"].as_str(), t["distanceUnits"].as_str(), t["flowUnits"].as_str()),
        (Some(180.0), Some("site"), Some("rectilinear"), Some("m"), Some("trips/day"))
    );
    assert_eq!(
        (t["missing"].clone(), t["dearest"][0]["cost"].as_f64(), t["dearest"][0]["to"].as_str()),
        (json!(["Store"]), Some(120.0), Some("Paint"))
    );
    assert!(t["message"].as_str().unwrap().contains("Store"));
    // Every pair once, unweighted: 30 + 70 + 40 rectilinear, 30 + 50 + 40 straight.
    assert_eq!(s.execute("flow.total", &json!({ "pairs": "all" })).unwrap()["total"], 140.0);
    assert_eq!(s.execute("flow.total", &json!({ "pairs": "all", "metric": "straight" })).unwrap()["total"], 120.0);
    let chart = s.execute("flow.chart", &json!({})).unwrap();
    assert_eq!((chart["names"].clone(), chart["values"][0].clone()), (json!(["Saw", "Press", "Paint"]), json!([0.0, 30.0, 70.0])));

    // The study stays in the file; one undo takes a change back.
    let back = bench_draft_io::read_dxf(bench_draft_io::write_dxf(s.doc().unwrap()).as_bytes()).unwrap();
    assert_eq!(back.site_flows, s.doc().unwrap().site_flows);
    s.execute("flow.set", &json!({ "flows": null })).unwrap();
    assert_eq!(s.execute("flow.list", &json!({})).unwrap()["flows"], json!([]));
    s.undo().unwrap();
    assert_eq!(s.execute("flow.total", &json!({})).unwrap()["total"], 180.0);

    // Two items of one name can't be told apart by a flow.
    s.execute("place.item", &json!({ "kind": "machine", "name": "saw", "width": 2, "depth": 2, "at": [80, 30] })).unwrap();
    assert!(s.execute("flow.total", &json!({})).unwrap_err().to_string().contains("named"));
    for bad in [json!({}), json!({ "flows": [["A", "A", 1]] }), json!({ "flows": [], "file": "x.csv" }), json!({ "file": "/no/such/file.csv" })] {
        assert!(s.execute("flow.set", &bad).is_err(), "{bad}");
    }
    for bad in [json!({ "metric": "taxi" }), json!({ "pairs": "some" }), json!({ "by": "tables" }), json!({ "by": "air" })] {
        assert!(s.execute("flow.total", &bad).is_err(), "{bad}");
    }
    s.doc_mut().unwrap().site_flows = "{\"flows\": 3}".to_string();
    assert!(s.execute("flow.list", &json!({})).unwrap_err().to_string().contains("can't be read"));
}

#[test]
fn a_study_by_tables_is_read_from_csv_assigned_and_searched() {
    let dir = temp("tables");
    let (flows, distances) = (dir.join("flows.csv"), dir.join("distances.csv"));
    std::fs::write(&flows, "D,D1,D2,D3,D4\nD1,0,5,2,0\nD2,5,0,3,1\nD3,2,3,0,4\nD4,0,1,4,0\n").unwrap();
    std::fs::write(&distances, "L,L1,L2,L3,L4\nL1,0,10,20,30\nL2,10,0,10,20\nL3,20,10,0,10\nL4,30,20,10,0\n").unwrap();
    let mut s = { bench_mason_draft::register_alone(); Session::empty() };
    s.execute("site.new", &json!({})).unwrap();
    s.execute("flow.set", &json!({ "file": flows })).unwrap();
    let l = s.execute("flow.locations", &json!({ "file": distances, "unit": "m" })).unwrap();
    assert_eq!((l["locations"]["names"].clone(), l["locations"]["unit"].as_str()), (json!(["L1", "L2", "L3", "L4"]), Some("m")));
    s.execute("flow.assign", &json!({ "assignment": { "D1": "L4", "D2": "L1", "D3": "L2", "D4": "L3" } })).unwrap();
    // 2 × (5 × 30 + 2 × 20 + 3 × 10 + 1 × 20 + 4 × 10).
    let t = s.execute("flow.total", &json!({})).unwrap();
    assert_eq!((t["total"].as_f64(), t["by"].as_str(), t["distanceUnits"].as_str()), (Some(560.0), Some("tables"), Some("m")));
    assert!(s.execute("flow.assign", &json!({ "assignment": { "D1": "L1", "D2": "L1" } })).is_err());

    // Four things: every assignment is tried, so the answer is the best there is.
    let r = s.execute("layout.search", &json!({ "seed": 7, "options": 3, "apply": false })).unwrap();
    assert_eq!(
        (r["by"].as_str(), r["exact"].as_bool(), r["before"].as_f64(), r["applied"].as_bool()),
        (Some("tables"), Some(true), Some(560.0), Some(false))
    );
    let best = r["total"].as_f64().unwrap();
    let totals: Vec<f64> = r["options"].as_array().unwrap().iter().map(|o| o["total"].as_f64().unwrap()).collect();
    assert!(best <= 560.0 && totals.len() == 3 && totals[0] == best && totals.windows(2).all(|w| w[0] <= w[1]), "{totals:?}");
    assert_eq!(s.execute("flow.total", &json!({})).unwrap()["total"], 560.0, "not applied");
    let again = s.execute("layout.search", &json!({ "seed": 7, "options": 3 })).unwrap();
    assert_eq!(again["options"], r["options"]);
    assert_eq!(s.execute("flow.total", &json!({})).unwrap()["total"], best);
    s.undo().unwrap();
    assert_eq!(s.execute("flow.total", &json!({})).unwrap()["total"], 560.0);
    // More things than locations don't fit; removing the locations drops the assignment.
    s.execute("flow.set", &json!({ "flows": [["A", "B", 1], ["C", "D", 1], ["E", "F", 1]] })).unwrap();
    assert!(s.execute("layout.search", &json!({})).is_err());
    let cleared = s.execute("flow.locations", &json!({ "locations": null })).unwrap();
    assert_eq!((cleared["locations"].clone(), cleared["assignment"].clone()), (Value::Null, json!({})));
    std::fs::remove_dir_all(&dir).ok();
}

fn item_boxes(s: &Session) -> Vec<(String, f64, f64, f64, f64)> {
    site::items(s.doc().unwrap())
        .iter()
        .map(|i| {
            let (lo, hi) = i.bounds().unwrap();
            (i.name.clone(), lo.x, lo.y, hi.x, hi.y)
        })
        .collect()
}

#[test]
fn the_layout_search_moves_items_together_and_keeps_the_site_legal() {
    let mut s = { bench_mason_draft::register_alone(); Session::empty() };
    s.execute("site.new", &json!({ "size": [120, 80] })).unwrap();
    let scattered = [("A", 10.0, 10.0), ("B", 110.0, 12.0), ("C", 12.0, 70.0), ("D", 108.0, 68.0), ("E", 60.0, 8.0), ("F", 60.0, 72.0)];
    for (name, x, y) in scattered {
        s.execute("place.item", &json!({ "kind": "machine", "name": name, "width": 8, "depth": 4, "at": [x, y] })).unwrap();
    }
    let fixed = s.execute("place.list", &json!({})).unwrap()["items"][0]["handle"].as_str().unwrap().to_string();
    let before = s.execute("flow.total", &json!({ "pairs": "all" })).unwrap()["total"].as_f64().unwrap();
    let params = json!({ "seed": 20261115, "pairs": "all", "options": 2, "gap": 1, "fixed": [fixed] });
    let dry =
        s.execute("layout.search", &json!({ "seed": 20261115, "pairs": "all", "options": 2, "gap": 1, "fixed": [fixed], "apply": false })).unwrap();
    assert_eq!(s.execute("flow.total", &json!({ "pairs": "all" })).unwrap()["total"].as_f64(), Some(before), "a dry run moves nothing");
    let r = s.execute("layout.search", &params).unwrap();
    assert_eq!(
        (r["by"].as_str(), r["before"].as_f64(), r["applied"].as_bool(), r["clashes"].as_u64()),
        (Some("site"), Some(before), Some(true), Some(0))
    );
    assert_eq!(r["options"], dry["options"], "the same seed gives the same options");
    let total = r["total"].as_f64().unwrap();
    assert!(total < before * 0.35, "{total} from {before}");
    // The drawing now measures what the search reported.
    let now = s.execute("flow.total", &json!({ "pairs": "all" })).unwrap()["total"].as_f64().unwrap();
    assert!((now - total).abs() < 1e-6, "{now} against {total}");
    // The fixed item stayed; everything is in the plot and a metre apart.
    let boxes = item_boxes(&s);
    assert_eq!((boxes[0].1, boxes[0].2), (6.0, 8.0));
    for (i, a) in boxes.iter().enumerate() {
        assert!(a.1 >= -1e-9 && a.2 >= -1e-9 && a.3 <= 120.0 + 1e-9 && a.4 <= 80.0 + 1e-9, "{a:?}");
        for b in boxes.iter().skip(i + 1) {
            assert!(b.1 - a.3 >= 1.0 - 1e-6 || a.1 - b.3 >= 1.0 - 1e-6 || b.2 - a.4 >= 1.0 - 1e-6 || a.2 - b.4 >= 1.0 - 1e-6, "{a:?} {b:?}");
        }
    }
    // One undo puts the whole layout back.
    s.undo().unwrap();
    assert_eq!(s.execute("flow.total", &json!({ "pairs": "all" })).unwrap()["total"].as_f64(), Some(before));

    for bad in [
        json!({ "seed": -1 }),
        json!({ "options": 0 }),
        json!({ "options": 99 }),
        json!({ "pairs": "all", "step": 0 }),
        json!({ "pairs": "all", "fixed": "A" }),
        json!({}),
    ] {
        assert!(s.execute("layout.search", &bad).is_err(), "{bad}");
    }
}

#[test]
fn machines_stay_in_their_building_and_flows_weigh_the_search() {
    let mut s = { bench_mason_draft::register_alone(); Session::empty() };
    s.execute("site.new", &json!({ "size": [200, 100] })).unwrap();
    s.execute("place.item", &json!({ "kind": "building", "name": "Hall", "width": 60, "depth": 40, "at": [40, 30] })).unwrap();
    for (name, x, y) in [("Saw", 15.0, 15.0), ("Press", 65.0, 45.0), ("Paint", 15.0, 45.0)] {
        s.execute("place.item", &json!({ "kind": "machine", "name": name, "width": 6, "depth": 4, "at": [x, y] })).unwrap();
    }
    s.execute("place.item", &json!({ "kind": "storage", "name": "Yard store", "width": 10, "depth": 10, "at": [180, 80] })).unwrap();
    // The saw and the press trade the most; the yard store trades with the paint shop.
    s.execute("flow.set", &json!({ "flows": [["Saw", "Press", 20], ["Press", "Paint", 1], ["Paint", "Yard store", 2]] })).unwrap();
    let before = s.execute("flow.total", &json!({})).unwrap()["total"].as_f64().unwrap();
    let r = s.execute("layout.search", &json!({ "seed": 3 })).unwrap();
    assert!(r["total"].as_f64().unwrap() < before * 0.5, "{r}");
    assert_eq!(r["clashes"], 0);
    let boxes = item_boxes(&s);
    let of = |n: &str| boxes.iter().find(|b| b.0 == n).unwrap().clone();
    // The hall did not move, and its machines are still in it; the store is still in the plot.
    assert_eq!((of("Hall").1, of("Hall").2, of("Hall").3, of("Hall").4), (10.0, 10.0, 70.0, 50.0));
    for m in ["Saw", "Press", "Paint"] {
        let b = of(m);
        assert!(b.1 >= 10.0 - 1e-9 && b.2 >= 10.0 - 1e-9 && b.3 <= 70.0 + 1e-9 && b.4 <= 50.0 + 1e-9, "{b:?}");
    }
    // The pair with the heaviest flow ends up side by side.
    let (saw, press) = (of("Saw"), of("Press"));
    let apart = ((saw.1 + saw.3) / 2.0 - (press.1 + press.3) / 2.0).abs() + ((saw.2 + saw.4) / 2.0 - (press.2 + press.4) / 2.0).abs();
    assert!(apart <= 6.0 + 1e-6, "{apart}");
}
