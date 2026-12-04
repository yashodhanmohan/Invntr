//! The space programme commands (`program.*`) and the tables commands draw in the drawing.

use bench_draft_engine::Session;
use bench_draft_engine::doc::EntityKind;
use serde_json::{Value, json};

fn workshop() -> Session {
    let mut s = { bench_mason_draft::register_alone(); Session::empty() };
    s.execute("site.new", &json!({ "size": [100, 100] })).unwrap();
    for (name, w, d, x, y) in [("Cutting", 26.0, 19.5, 20.0, 20.0), ("Caging", 13.0, 19.5, 60.0, 20.0), ("Genset", 10.0, 10.0, 20.0, 70.0)] {
        s.execute("place.item", &json!({ "kind": "building", "name": name, "width": w, "depth": d, "at": [x, y] })).unwrap();
    }
    s
}

fn space<'a>(st: &'a Value, name: &str) -> &'a Value {
    st["spaces"].as_array().unwrap().iter().find(|r| r["name"] == name).unwrap()
}

#[test]
fn the_area_statement_sets_required_against_provided() {
    let mut s = workshop();
    assert!(s.execute("program.statement", &json!({})).is_err(), "no programme yet");
    let set = s
        .execute(
            "program.set",
            &json!({ "spaces": [
                { "name": "Cutting", "width": 26, "depth": 19.5, "allowance": 20 },
                { "name": "caging", "area": 253.5, "allowance": 20 },
                { "name": "Stock yard", "area": 700, "allowance": 10 },
            ]}),
        )
        .unwrap();
    assert_eq!((set["count"].as_u64(), set["unit"].as_str()), (Some(3), Some("m")));
    let st = s.execute("program.statement", &json!({})).unwrap();
    let cutting = space(&st, "Cutting");
    assert_eq!(
        (cutting["base"].as_f64(), cutting["allowance"].as_f64(), cutting["required"].as_f64(), cutting["provided"].as_f64()),
        (Some(507.0), Some(20.0), Some(608.4), Some(507.0))
    );
    assert_eq!((cutting["met"].as_bool(), cutting["surplus"].as_f64(), cutting["items"].as_u64()), (Some(false), Some(-101.4), Some(1)));
    let yard = space(&st, "Stock yard");
    assert_eq!((yard["required"].as_f64(), yard["provided"].clone(), yard["met"].clone()), (Some(770.0), Value::Null, Value::Null));
    assert_eq!(
        (st["totals"]["base"].as_f64(), st["totals"]["required"].as_f64(), st["totals"]["provided"].as_f64()),
        (Some(1460.5), Some(1682.6), Some(760.5))
    );
    assert_eq!(
        (st["short"].as_u64(), st["notPlaced"].as_u64(), st["areaUnits"].as_str(), st["unprogrammed"].clone()),
        (Some(2), Some(1), Some("m²"), json!([{ "name": "Genset", "area": 100.0 }]))
    );

    // Each station made its required area: the statement is met.
    for (name, width) in [("Cutting", 31.2), ("Caging", 15.6)] {
        let list = s.execute("place.list", &json!({})).unwrap();
        let h = list["items"].as_array().unwrap().iter().find(|i| i["name"] == name).unwrap()["handle"].clone();
        s.execute("place.set", &json!({ "handle": h, "width": width })).unwrap();
    }
    let st = s.execute("program.statement", &json!({})).unwrap();
    assert_eq!(
        (space(&st, "Cutting")["met"].as_bool(), space(&st, "caging")["met"].as_bool(), st["short"].as_u64()),
        (Some(true), Some(true), Some(0))
    );

    // The programme stays in the file, and one undo takes a change back.
    let back = bench_draft_io::read_dxf(bench_draft_io::write_dxf(s.doc().unwrap()).as_bytes()).unwrap();
    assert_eq!(back.site_program, s.doc().unwrap().site_program);
    s.execute("program.set", &json!({ "spaces": null })).unwrap();
    assert_eq!(s.execute("program.list", &json!({})).unwrap()["count"], 0);
    s.undo().unwrap();
    assert_eq!(s.execute("program.list", &json!({})).unwrap()["count"], 3);
    for bad in [
        json!({}),
        json!({ "spaces": [{ "name": "A" }] }),
        json!({ "spaces": [{ "name": "A", "area": 5, "width": 2, "depth": 3 }] }),
        json!({ "spaces": [{ "name": "A", "area": -5 }] }),
        json!({ "spaces": [{ "name": "A", "area": 5, "allowance": -1 }] }),
        json!({ "spaces": [{ "name": "A", "area": 5 }, { "name": "a", "area": 6 }] }),
        json!({ "spaces": [{ "name": "A", "area": 5, "allowence": 3 }] }),
        json!({ "spaces": [{ "name": "A", "area": 5 }], "unit": "yd" }),
    ] {
        assert!(s.execute("program.set", &bad).is_err(), "{bad}");
    }
    s.doc_mut().unwrap().site_program = "[1]".to_string();
    assert!(s.execute("program.statement", &json!({})).unwrap_err().to_string().contains("can't be read"));
}

#[test]
fn a_programme_in_feet_is_stated_in_square_feet() {
    let mut s = { bench_mason_draft::register_alone(); Session::empty() };
    s.execute("site.new", &json!({ "units": "ft", "size": [500, 500] })).unwrap();
    s.execute("place.item", &json!({ "kind": "building", "name": "Hall", "width": 100, "depth": 50, "at": [100, 100] })).unwrap();
    // The programme may be in another unit than the drawing: 20 × 10 m is 2,152.78 ft².
    s.execute("program.set", &json!({ "spaces": [{ "name": "Hall", "width": 20, "depth": 10, "allowance": 50 }], "unit": "m" })).unwrap();
    let st = s.execute("program.statement", &json!({})).unwrap();
    let hall = space(&st, "Hall");
    assert_eq!(
        (st["areaUnits"].as_str(), hall["base"].as_f64(), hall["required"].as_f64(), hall["provided"].as_f64(), hall["met"].as_bool()),
        (Some("ft²"), Some(2152.7821), Some(3229.1731), Some(5000.0), Some(true))
    );
}

fn table_cells(s: &Session, handle: &Value) -> Vec<Vec<String>> {
    let h = bench_draft_engine::doc::Handle::parse_hex(handle.as_str().unwrap()).unwrap();
    let EntityKind::Table(t) = &s.doc().unwrap().entity(h).unwrap().kind else { panic!("not a table") };
    t.cells.iter().map(|row| row.iter().map(|c| c.text.clone()).collect()).collect()
}

#[test]
fn statements_and_assignments_are_drawn_as_tables() {
    let mut s = workshop();
    s.execute("program.set", &json!({ "spaces": [{ "name": "Cutting", "area": 507, "allowance": 20 }, { "name": "Stock yard", "area": 700 }] }))
        .unwrap();
    let st = s.execute("program.statement", &json!({ "table": { "at": [120, 90] } })).unwrap();
    let cells = table_cells(&s, &st["table"]);
    assert_eq!(cells[0][0], "Area statement");
    assert_eq!(cells[1], ["Space", "Base (m²)", "Allowance (%)", "Required (m²)", "Provided (m²)", "Met"]);
    assert_eq!(cells[2], ["Cutting", "507", "20", "608.4", "507", "no"]);
    assert_eq!(cells[3], ["Stock yard", "700", "0", "700", "–", "not placed"]);
    assert_eq!(cells[4], ["Total", "1207", "", "1308.4", "507", ""]);
    assert!(s.execute("program.statement", &json!({ "table": { "at": "here" } })).is_err());

    assert!(s.execute("flow.table", &json!({ "at": [0, 0] })).is_err(), "no study yet");
    s.execute("flow.set", &json!({ "flows": [["D1", "D2", 5]], "unit": "trips/day" })).unwrap();
    let flows = s.execute("flow.table", &json!({ "at": [120, 40] })).unwrap();
    assert_eq!(flows["what"], "flows");
    assert_eq!(table_cells(&s, &flows["handle"])[1..], [vec!["From", "To", "Flow (trips/day)"], vec!["D1", "D2", "5"]]);
    s.execute("flow.locations", &json!({ "names": ["L1", "L2"], "values": [[0, 10], [10, 0]] })).unwrap();
    assert!(s.execute("flow.table", &json!({ "at": [0, 0], "what": "assignment" })).is_err(), "nothing assigned");
    s.execute("flow.assign", &json!({ "assignment": { "D1": "L2", "D2": "L1" } })).unwrap();
    let a = s.execute("flow.table", &json!({ "at": [120, 10] })).unwrap();
    let cells = table_cells(&s, &a["handle"]);
    assert_eq!((a["what"].as_str(), cells[0][0].as_str()), (Some("assignment"), "Assignment: flow total 50"));
    assert_eq!(cells[2..], [vec!["D1", "L2"], vec!["D2", "L1"]]);
    assert!(s.execute("flow.table", &json!({ "at": [0, 0], "what": "chart" })).is_err());
}
