//! The site commands (`site.*`, `place.*`): JSON forms, the command line, prompts, undo and the
//! DXF round trip of placed items.

use bench_draft_engine::doc::{EntityKind, Handle};
use bench_draft_engine::geom::Vec2;
use bench_mason_scene::site;
use bench_draft_engine::{Input, Session};
use serde_json::{Value, json};

/// A 200 × 100 m plot in a metre drawing.
fn plot() -> Session {
    let mut s = { bench_mason_draft::register_alone(); Session::empty() };
    s.execute("site.new", &json!({ "size": [200, 100] })).unwrap();
    s
}

fn place(s: &mut Session, item: &str, x: f64, y: f64) -> Handle {
    let r = s.execute("place.item", &json!({ "item": item, "at": [x, y] })).unwrap();
    Handle::parse_hex(r["handle"].as_str().unwrap()).unwrap()
}

fn info(s: &mut Session) -> Value {
    s.execute("site.info", &json!({})).unwrap()
}

fn item(s: &Session, h: Handle) -> site::Item {
    let d = s.doc().unwrap();
    site::item_of(d, h, &d.model.get(h).unwrap().kind).unwrap()
}

fn near(a: Vec2, x: f64, y: f64) -> bool {
    a.near(Vec2::new(x, y), 1e-9)
}

#[test]
fn a_new_site_draws_in_metres_with_a_plot_and_a_grid() {
    let mut s = plot();
    let r = info(&mut s);
    assert_eq!(r["units"], "m");
    assert_eq!(r["plotArea"], 20000.0);
    assert_eq!(r["items"], 0);
    assert!(s.settings.snapmode && s.settings.gridmode);
    assert_eq!(s.doc().unwrap().header.snap_unit(), Vec2::new(1.0, 1.0));
    // The view shows the whole plot.
    let v = s.state().unwrap().view();
    assert!(v.height >= 100.0 && v.center.near(Vec2::new(100.0, 50.0), 1.0), "{v:?}");

    let mut mm = { bench_mason_draft::register_alone(); Session::empty() };
    // Lengths are in the drawing's units; areas in m² for a metric drawing.
    mm.execute("site.new", &json!({ "units": "mm", "size": [20_000, 10_000], "grid": 500 })).unwrap();
    assert_eq!(mm.doc().unwrap().header.snap_unit(), Vec2::new(500.0, 500.0));
    assert_eq!((info(&mut mm)["plotArea"].as_f64(), info(&mut mm)["areaUnits"].as_str()), (Some(200.0), Some("m²")));
    // Without `grid`, one metre (1,000 mm).
    mm.execute("site.new", &json!({ "units": "mm" })).unwrap();
    assert_eq!(mm.doc().unwrap().header.snap_unit(), Vec2::new(1000.0, 1000.0));
    assert!(mm.execute("site.new", &json!({ "units": "furlong" })).is_err());
    assert!(mm.execute("site.new", &json!({ "size": [0, 10] })).is_err());
    assert!(mm.execute("site.new", &json!({ "size": [1e9, 10] })).is_err());
    assert!(mm.execute("site.new", &json!({ "units": "mm", "size": [1e9, 10] })).is_err());
}

#[test]
fn the_boundary_is_the_same_from_json_and_from_the_command_line() {
    let mut a = { bench_mason_draft::register_alone(); Session::empty() };
    a.execute("site.new", &json!({})).unwrap();
    let r = a.execute("site.boundary", &json!({ "points": [[0, 0], [60, 0], [60, 40], [0, 40]] })).unwrap();
    assert_eq!(r["area"], 2400.0);
    assert_eq!(r["vertices"], 4);

    let mut b = { bench_mason_draft::register_alone(); Session::empty() };
    b.execute("site.new", &json!({})).unwrap();
    b.cmdline("site.boundary 0,0 60,0 60,40 0,40 c").unwrap();
    assert!(b.running.is_none());
    assert_eq!(b.execute("site.boundary", &json!({})).unwrap()["area"], 2400.0);
    let (_, pa) = site::boundary(a.doc().unwrap()).unwrap();
    let (hb, pb) = site::boundary(b.doc().unwrap()).unwrap();
    assert_eq!(pa, pb);
    assert_eq!(b.doc().unwrap().model.get(hb).unwrap().common.layer, site::BOUNDARY_LAYER);

    // A new boundary replaces the old one, and one undo brings the old one back.
    b.execute("site.boundary", &json!({ "points": [[0, 0], [10, 0], [10, 10]] })).unwrap();
    assert_eq!(b.execute("site.boundary", &json!({})).unwrap()["area"], 50.0);
    assert_eq!(b.doc().unwrap().model.len(), 1);
    b.undo().unwrap();
    assert_eq!(b.execute("site.boundary", &json!({})).unwrap()["area"], 2400.0);
}

#[test]
fn a_drawn_outline_becomes_the_boundary() {
    let mut s = { bench_mason_draft::register_alone(); Session::empty() };
    s.execute("site.new", &json!({})).unwrap();
    s.execute("rectang", &json!({ "p1": [0, 0], "p2": [30, 20] })).unwrap();
    s.execute("rectang", &json!({ "p1": [0, 0], "p2": [80, 50] })).unwrap();
    s.execute("line", &json!({ "points": [[0, 0], [500, 0]] })).unwrap();
    s.set_selection(Vec::new());
    let hs: Vec<Handle> = s.doc().unwrap().model.iter().map(|e| e.handle).collect();

    // A line is no boundary.
    assert!(s.execute("site.boundary", &json!({ "handle": hs[2].hex() })).is_err());
    assert_eq!(s.execute("site.boundary", &json!({ "largest": true })).unwrap()["area"], 4000.0);
    // The other outline is taken instead; the first one goes, as a site has one plot.
    assert_eq!(s.execute("site.boundary", &json!({ "handle": hs[0].hex() })).unwrap()["area"], 600.0);
    assert!(s.doc().unwrap().model.get(hs[1]).is_none());

    // At the prompt: Object, then a pick.
    s.undo().unwrap();
    s.start("site.boundary").unwrap();
    s.input(Input::Keyword("Object".into())).unwrap();
    assert!(s.prompt_text().contains("Select a closed polyline"), "{}", s.prompt_text());
    s.input(Input::Pick(vec![hs[2]])).unwrap();
    assert!(s.running.is_some(), "a line is refused and the prompt stays");
    s.input(Input::Pick(vec![hs[0]])).unwrap();
    assert!(s.running.is_none());
    assert_eq!(s.execute("site.boundary", &json!({})).unwrap()["area"], 600.0);
    assert!(s.selection().is_empty());
}

#[test]
fn place_item_takes_a_catalogue_id_or_a_size() {
    let mut s = plot();
    let r = s.execute("place.item", &json!({ "item": "shed-20x40", "at": [30, 40], "rotation": 90, "base": 0.5 })).unwrap();
    assert_eq!(r["kind"], "building");
    assert_eq!(r["block"], "MC_BUILDING_20X40_C5");
    let h = Handle::parse_hex(r["handle"].as_str().unwrap()).unwrap();
    let i = item(&s, h);
    assert_eq!((i.name.as_str(), i.height, i.base, i.clearance), ("Shed", 8.0, 0.5, 5.0));
    // Turned a quarter: 40 wide, 20 deep about (30, 40).
    let (lo, hi) = i.bounds().unwrap();
    assert!(near(lo, 10.0, 30.0) && near(hi, 50.0, 50.0), "{lo:?} {hi:?}");

    let r =
        s.execute("place.item", &json!({ "kind": "machine", "name": "Lathe 7", "width": 2.5, "depth": 1, "height": 1.8, "at": [100, 50] })).unwrap();
    assert_eq!(r["block"], "MC_MACHINE_2.5X1");
    let i = item(&s, Handle::parse_hex(r["handle"].as_str().unwrap()).unwrap());
    assert_eq!((i.name.as_str(), i.height, i.clearance), ("Lathe 7", 1.8, 0.0));

    let k = info(&mut s);
    assert_eq!(k["builtUp"], 800.0);
    assert_eq!(k["coverage"], 0.04);
    assert_eq!(k["kinds"]["machine"], 1);
    assert_eq!(k["outside"], 0);

    for bad in [
        json!({ "at": [0, 0] }),
        json!({ "item": "no-such-thing", "at": [0, 0] }),
        json!({ "item": "cnc-3x2" }),
        json!({ "item": "cnc-3x2", "at": [0, 0], "height": -1 }),
        json!({ "item": "cnc-3x2", "at": [0, 0], "width": "wide" }),
        json!({ "item": "cnc-3x2", "at": [0, 0], "rotation": "north" }),
        json!({ "kind": "machine", "at": [0, 0] }),
        json!({ "kind": "spaceship", "width": 1, "depth": 1, "at": [0, 0] }),
        json!({ "item": "cnc-3x2", "at": [0, 0], "name": "" }),
        json!({ "item": "cnc-3x2", "at": [0, 0], "base": 1e9 }),
    ] {
        assert!(s.execute("place.item", &bad).is_err(), "{bad}");
    }
    assert_eq!(info(&mut s)["items"], 2);
}

#[test]
fn place_at_the_command_line() {
    let mut s = plot();
    s.cmdline("place cnc-3x2 10,20").unwrap();
    assert!(s.prompt_text().contains("CNC Machine 3 × 2 m at 0°: specify position"), "{}", s.prompt_text());
    // Each point places one more; a number turns the next ones; a name changes the item.
    s.cmdline("20,20").unwrap();
    s.cmdline("90").unwrap();
    s.cmdline("30,20").unwrap();
    s.cmdline("r").unwrap();
    assert!(s.prompt_text().contains("at 180°"), "{}", s.prompt_text());
    s.cmdline("press-4x3").unwrap();
    s.cmdline("40,20").unwrap();
    s.cmdline("i").unwrap();
    assert!(s.prompt_text().contains("Enter item name"), "{}", s.prompt_text());
    s.cmdline("?").unwrap();
    assert!(s.log.iter().any(|l| l.starts_with("Machines: cnc-3x2, cnc-5x3")), "{:?}", s.log);
    s.cmdline("teleporter").unwrap();
    assert!(s.log.iter().any(|l| l.contains("No catalogue item \"teleporter\"")), "{:?}", s.log);
    s.cmdline("bench-2x1").unwrap();
    s.cmdline("50,20").unwrap();
    s.cmdline("").unwrap();
    assert!(s.running.is_none());

    let items = site::items(s.doc().unwrap());
    let seen: Vec<(&str, f64, f64, f64)> =
        items.iter().map(|i| (i.name.as_str(), i.position.x, i.position.y, i.rotation.to_degrees().round())).collect();
    assert_eq!(
        seen,
        [
            ("CNC Machine", 10.0, 20.0, 0.0),
            ("CNC Machine", 20.0, 20.0, 0.0),
            ("CNC Machine", 30.0, 20.0, 90.0),
            ("Press", 40.0, 20.0, 180.0),
            ("Assembly Bench", 50.0, 20.0, 180.0),
        ]
    );
    // The whole command is one undo step.
    s.undo().unwrap();
    assert!(site::items(s.doc().unwrap()).is_empty());
}

#[test]
fn a_script_line_places_an_item() {
    let mut s = plot();
    s.script("place cnc-3x2 10,20\n\nplace shed-20x40 60,50\n\n").unwrap();
    assert!(s.running.is_none());
    assert_eq!(info(&mut s)["items"], 2);
}

#[test]
fn a_click_lands_on_the_grid_and_flush_against_a_neighbour() {
    let mut s = plot();
    // One pixel is 0.1 m, so an edge within 0.8 m of a neighbour's edge goes flush.
    s.viewport_px = (2000.0, 1000.0);
    s.execute("zoom", &json!({ "mode": "center", "center": [100, 50], "height": 100 })).unwrap();
    assert!((s.pixel_size() - 0.1).abs() < 1e-9, "{}", s.pixel_size());
    let click = |s: &mut Session, x: f64, y: f64| {
        s.cursor = Vec2::new(x, y);
        s.input(Input::Point(Vec2::new(x, y))).unwrap();
    };
    let ghost = |s: &Session, x: f64, y: f64| -> (Vec2, Vec2) {
        let pts: Vec<Vec2> = s
            .preview(Vec2::new(x, y))
            .iter()
            .filter_map(|e| match &e.kind {
                EntityKind::LwPolyline(p) => Some(p.vertices.iter().map(|v| v.p).collect::<Vec<_>>()),
                _ => None,
            })
            .next()
            .unwrap();
        site::bounds(pts.into_iter()).unwrap()
    };

    s.start("place").unwrap();
    s.cmdline("cnc-3x2").unwrap();
    // The ghost: footprint and halo, the footprint's corner on the 1 m grid (its centre is not).
    assert_eq!(s.preview(Vec2::new(50.2, 30.1)).len(), 2);
    let (lo, hi) = ghost(&s, 50.2, 30.1);
    assert!(near(lo, 49.0, 29.0) && near(hi, 52.0, 31.0), "{lo:?} {hi:?}");
    click(&mut s, 50.2, 30.1);
    // A typed position is exact.
    s.cmdline("70.25,30.1").unwrap();

    // Without the grid: a ghost almost beside the first item goes flush with it and level.
    s.settings.snapmode = false;
    let (lo, hi) = ghost(&s, 54.0, 30.3);
    assert!(near(lo, 52.0, 29.0) && near(hi, 55.0, 31.0), "{lo:?} {hi:?}");
    click(&mut s, 54.0, 30.3);
    // Far from every item it stays under the cursor.
    let (lo, _) = ghost(&s, 120.3, 70.7);
    assert!(near(lo, 118.8, 69.7), "{lo:?}");
    s.input(Input::Enter).unwrap();

    let at: Vec<Vec2> = site::items(s.doc().unwrap()).iter().map(|i| i.position).collect();
    assert!(near(at[0], 50.5, 30.0) && near(at[1], 70.25, 30.1) && near(at[2], 53.5, 30.0), "{at:?}");
}

#[test]
fn a_batch_is_all_or_none_and_one_undo_step() {
    let mut s = plot();
    let line: Vec<Value> = (0..8).map(|i| json!({ "item": "cnc-3x2", "at": [20 + i * 6, 30], "rotation": 90 })).collect();
    let r = s.execute("place.batch", &json!({ "items": line })).unwrap();
    assert_eq!(r["placed"], 8);
    assert_eq!(r["items"].as_array().unwrap().len(), 8);
    assert_eq!(info(&mut s)["items"], 8);
    // Eight items, one block.
    assert_eq!(s.doc().unwrap().blocks.keys().filter(|n| n.starts_with("MC_")).count(), 1);
    s.undo().unwrap();
    assert_eq!(info(&mut s)["items"], 0);

    // The third entry is bad: nothing is placed, and the message names it.
    let e = s
        .execute(
            "place.batch",
            &json!({ "items": [{ "item": "cnc-3x2", "at": [1, 1] }, { "item": "cnc-5x3", "at": [9, 1] }, { "item": "cnc-9x9", "at": [20, 1] }] }),
        )
        .unwrap_err()
        .to_string();
    assert!(e.contains("items[2]") && e.contains("cnc-9x9"), "{e}");
    assert_eq!(info(&mut s)["items"], 0);
    assert!(s.doc().unwrap().blocks.keys().all(|n| !n.starts_with("MC_")));

    assert!(s.execute("place.batch", &json!({})).is_err());
    assert!(s.execute("place.batch", &json!({ "items": [7] })).is_err());
    let many: Vec<Value> = (0..10_001).map(|_| json!({ "item": "cnc-3x2", "at": [1, 1] })).collect();
    assert!(s.execute("place.batch", &json!({ "items": many })).is_err());
    assert_eq!(info(&mut s)["items"], 0);
}

#[test]
fn placed_items_survive_dxf() {
    let mut s = { bench_mason_draft::register_alone(); Session::empty() };
    s.execute("site.new", &json!({ "units": "mm", "size": [200_000, 100_000] })).unwrap();
    s.execute("place.item", &json!({ "item": "shed-20x40", "at": [50000, 50000], "base": 300 })).unwrap();
    s.execute("place.item", &json!({ "item": "press-6x4", "at": [48000, 45000], "rotation": 30, "name": "Press 12" })).unwrap();
    s.execute("place.item", &json!({ "kind": "yard", "name": "Scrap Bay", "width": 7500, "depth": 4000, "height": 1500, "at": [150000, 20000] }))
        .unwrap();
    let before = site::items(s.doc().unwrap());
    let kpi = site::kpi(s.doc().unwrap());
    assert!((kpi.plot_area.unwrap() - 20000.0).abs() < 1e-6 && (kpi.built_up - 800.0).abs() < 1e-6, "{kpi:?}");
    assert!((kpi.floor_used.unwrap() - 24.0 / 800.0).abs() < 1e-9 && (kpi.items, kpi.outside) == (3, 0), "{kpi:?}");

    let text = bench_draft_io::write_dxf(s.doc().unwrap());
    let back = bench_draft_io::read_dxf(text.as_bytes()).unwrap();
    let after = site::items(&back);
    assert_eq!(after.len(), 3);
    for (a, b) in before.iter().zip(&after) {
        assert_eq!((a.kind, &a.name, &a.block, a.base, a.height, a.clearance), (b.kind, &b.name, &b.block, b.base, b.height, b.clearance));
        assert!(a.position.near(b.position, 1e-6) && (a.rotation - b.rotation).abs() < 1e-9);
        assert_eq!(a.footprint.len(), b.footprint.len());
        assert!(a.footprint.iter().zip(&b.footprint).all(|(p, q)| p.near(*q, 1e-6)), "{:?} {:?}", a.footprint, b.footprint);
        assert!(a.halo.len() == b.halo.len() && a.halo.iter().zip(&b.halo).all(|(p, q)| p.near(*q, 1e-6)));
    }
    assert_eq!(after[0].halo.len(), 4);
    let again = site::kpi(&back);
    assert!((again.plot_area.unwrap() - 20000.0).abs() < 1e-6 && (again.built_up - 800.0).abs() < 1e-6);
    assert_eq!((again.items, again.outside), (3, 0));
    assert!(site::boundary(&back).is_some());
}

#[test]
fn the_grid_is_set_in_drawing_units() {
    let mut s = { bench_mason_draft::register_alone(); Session::empty() };
    s.execute("site.new", &json!({ "units": "mm" })).unwrap();
    let r = s.execute("site.grid", &json!({ "spacing": 2500 })).unwrap();
    assert_eq!((r["spacing"].as_f64(), r["units"].as_str(), r["on"].as_bool()), (Some(2500.0), Some("mm"), Some(true)));
    assert_eq!(s.doc().unwrap().header.snap_unit(), Vec2::new(2500.0, 2500.0));
    assert_eq!(s.doc().unwrap().header.grid_unit(), Vec2::new(2500.0, 2500.0));
    s.execute("site.grid", &json!({ "on": false })).unwrap();
    assert!(!s.settings.snapmode && !s.settings.gridmode);
    assert_eq!(s.execute("site.grid", &json!({})).unwrap()["spacing"], 2500.0);
    assert!(s.execute("site.grid", &json!({ "spacing": 0 })).is_err());
    assert!(s.execute("site.grid", &json!({ "spacing": 1e10 })).is_err());

    s.cmdline("site.grid 5000").unwrap();
    assert!(s.running.is_none() && s.settings.snapmode);
    assert_eq!(s.doc().unwrap().header.snap_unit(), Vec2::new(5000.0, 5000.0));
    s.cmdline("site.grid off").unwrap();
    assert!(s.running.is_none() && !s.settings.snapmode);
}

#[test]
fn items_align_distribute_and_rotate() {
    let mut s = plot();
    let a = place(&mut s, "cnc-3x2", 10.0, 10.0);
    let b = place(&mut s, "press-6x4", 20.0, 13.0);
    let c = place(&mut s, "bench-2x1", 44.0, 17.0);
    s.execute("line", &json!({ "points": [[0, 0], [5, 90]] })).unwrap();
    let line = s.doc().unwrap().model.iter().last().unwrap().handle;
    s.set_selection(Vec::new());
    let all = json!([a.hex(), b.hex(), c.hex(), line.hex()]);
    let lows = |s: &Session| [a, b, c].map(|h| item(s, h).bounds().unwrap().0);

    // Bottom edges on the lowest one (y = 9); nothing moves along x; the line is not an item.
    s.execute("place.align", &json!({ "handles": all, "edge": "bottom" })).unwrap();
    let l = lows(&s);
    assert!(near(l[0], 8.5, 9.0) && near(l[1], 17.0, 9.0) && near(l[2], 43.0, 9.0), "{l:?}");
    // The name moves with its item.
    let d = s.doc().unwrap();
    let EntityKind::Insert(ins) = &d.model.get(b).unwrap().kind else { panic!() };
    let name = ins.attribs.iter().find(|t| t.tag == site::TAG_NAME).unwrap();
    let at = name.text.align_pt.unwrap_or(name.text.insert).xy();
    assert!(at.near(Vec2::new(20.0, 11.0), 1e-9), "{at:?}");

    // Equal gaps: 8.5–11.5, then 6 wide, then 43–45: the gaps are (45 − 8.5 − 11) / 2 = 12.75.
    s.execute("place.distribute", &json!({ "handles": all, "axis": "horizontal" })).unwrap();
    let l = lows(&s);
    assert!(near(l[0], 8.5, 9.0) && near(l[1], 24.25, 9.0) && near(l[2], 43.0, 9.0), "{l:?}");
    s.undo().unwrap();
    assert!(near(lows(&s)[1], 17.0, 9.0));

    s.execute("place.align", &json!({ "handles": all, "edge": "center" })).unwrap();
    let centres: Vec<f64> = [a, b, c].iter().map(|h| item(&s, *h).position.x).collect();
    assert!(centres.iter().all(|x| (x - 26.75).abs() < 1e-9), "{centres:?}");

    // A quarter turn about its own centre.
    s.execute("place.rotate", &json!({ "handles": [b.hex()] })).unwrap();
    let i = item(&s, b);
    let (lo, hi) = i.bounds().unwrap();
    assert!((i.rotation.to_degrees() - 90.0).abs() < 1e-9 && near(i.position, 26.75, 11.0));
    assert!(near(lo, 24.75, 8.0) && near(hi, 28.75, 14.0), "{lo:?} {hi:?}");

    assert!(s.execute("place.align", &json!({ "handles": [a.hex()], "edge": "left" })).is_err());
    assert!(s.execute("place.align", &json!({ "handles": all, "edge": "diagonal" })).is_err());
    assert!(s.execute("place.distribute", &json!({ "handles": [a.hex(), b.hex()], "axis": "x" })).is_err());
    assert!(s.execute("place.distribute", &json!({ "handles": all })).is_err());
    assert!(s.execute("place.rotate", &json!({ "handles": [line.hex()] })).is_err());
}

#[test]
fn align_at_the_prompt_takes_the_selection_and_a_keyword() {
    let mut s = plot();
    let a = place(&mut s, "cnc-3x2", 10.0, 10.0);
    let b = place(&mut s, "cnc-3x2", 20.0, 14.0);
    s.set_selection(Vec::new());
    s.start("place.align").unwrap();
    assert!(s.prompt_text().contains("Select objects"), "{}", s.prompt_text());
    s.input(Input::Pick(vec![a, b])).unwrap();
    s.input(Input::Enter).unwrap();
    assert!(s.prompt_text().contains("[Left/Right/Top/Bottom/Center/Middle]"), "{}", s.prompt_text());
    s.cmdline("t").unwrap();
    assert!(s.running.is_none());
    assert_eq!(item(&s, a).position.y, 14.0);
    assert!(s.selection().is_empty());

    // With a selection made first, the keyword is asked for at once.
    s.set_selection(vec![a, b]);
    s.cmdline("place.align l").unwrap();
    assert!(s.running.is_none());
    assert_eq!(item(&s, b).position.x, 10.0);
}

#[test]
fn the_catalogue_and_the_item_list_are_readable_by_agents() {
    let mut s = { bench_mason_draft::register_alone(); Session::empty() };
    // The catalogue needs no drawing.
    let all = s.execute("place.catalog", &json!({})).unwrap();
    assert_eq!(all["items"].as_array().unwrap().len(), bench_mason_scene::CATALOG.len());
    let yards = s.execute("place.catalog", &json!({ "kind": "yard" })).unwrap();
    assert!(yards["items"].as_array().unwrap().iter().all(|i| i["kind"] == "yard"));
    assert!(s.execute("place.catalog", &json!({ "kind": "moat" })).is_err());
    assert!(s.execute("place.list", &json!({})).is_err(), "no drawing open");

    let mut s = plot();
    place(&mut s, "shed-20x40", 30.0, 40.0);
    place(&mut s, "cnc-3x2", 30.0, 40.0);
    // Part of this car park is off the plot.
    place(&mut s, "parking-25x16", 195.0, 50.0);
    let list = s.execute("place.list", &json!({})).unwrap();
    assert_eq!(list["count"], 3);
    assert_eq!(list["items"][1]["name"], "CNC Machine");
    assert_eq!(list["items"][1]["area"], 6.0);
    let k = info(&mut s);
    assert_eq!((k["outside"].as_u64(), k["floorUsed"].as_f64()), (Some(1), Some(0.0075)));
    // The plot less the shed and the car park.
    assert_eq!(k["openArea"], 20000.0 - 800.0 - 400.0);
    assert!(k["message"].as_str().unwrap().starts_with("Plot 20000 m²  Built-up 800 m²  Coverage 4 %"), "{}", k["message"]);
}

/// A site drawn in feet is placed and reported in feet (round-1 pair replay: 110 ft tanks were read
/// as 110 m, so tanks inside the plot counted as outside it).
#[test]
fn a_site_in_feet_takes_and_reports_feet() {
    let mut s = { bench_mason_draft::register_alone(); Session::empty() };
    let r = s.execute("site.new", &json!({ "units": "ft", "size": [600, 300] })).unwrap();
    assert_eq!((r["units"].as_str(), r["grid"].as_f64()), (Some("ft"), Some(1.0)), "the default grid is 1 ft");
    let tank = |at: [f64; 2]| json!({ "kind": "storage", "name": "Tank", "width": 110, "depth": 110, "height": 48, "at": at });
    let placed = s.execute("place.batch", &json!({ "items": [tank([74.0, 78.5]), tank([220.0, 78.5])] })).unwrap();
    let first = &placed["items"][0];
    assert_eq!((first["width"].as_f64(), first["height"].as_f64()), (Some(110.0), Some(48.0)), "{first}");
    let k = info(&mut s);
    assert_eq!(k["areaUnits"], "ft²");
    assert_eq!(k["plotArea"], 180000.0);
    assert_eq!(k["footprints"], 24200.0);
    assert_eq!(k["openArea"], 155800.0);
    assert_eq!(k["outside"], 0, "both tanks stand inside the plot: {k}");
    assert_eq!(k["builtUp"], 0.0);
    assert!(k["message"].as_str().is_some_and(|m| m.contains("Built-up 0 ft²") && !m.contains("-0")), "{k}");
    let list = s.execute("place.list", &json!({})).unwrap();
    let t = &list["items"][0];
    assert_eq!((t["area"].as_f64(), t["height"].as_f64(), list["areaUnits"].as_str()), (Some(12100.0), Some(48.0), Some("ft²")), "{list}");
    let b = s.execute("site.boundary", &json!({})).unwrap();
    assert_eq!((b["area"].as_f64(), b["areaUnits"].as_str()), (Some(180000.0), Some("ft²")));
}

/// An empty site reports 0, never -0 (an empty float sum is -0).
#[test]
fn an_empty_site_reports_zero_not_minus_zero() {
    let mut s = plot();
    let k = info(&mut s);
    assert!(k["builtUp"].as_f64().is_some_and(|v| v == 0.0 && v.is_sign_positive()), "{k}");
    assert!(!k["message"].as_str().unwrap_or_default().contains("-0"), "{k}");
}

#[test]
fn round_items_and_properties_are_placed_listed_and_changed() {
    let mut s = { bench_mason_draft::register_alone(); Session::empty() };
    s.execute("site.new", &json!({ "units": "ft", "size": [800, 500] })).unwrap();
    let r = s
        .execute("place.item", &json!({ "kind": "storage", "name": "T1", "diameter": 110, "height": 48, "at": [100, 100], "props": { "class": "IB", "capacity-gal": 3360000, "floating-roof": true } }))
        .unwrap();
    assert_eq!(
        (r["shape"].as_str(), r["width"].as_f64(), r["depth"].as_f64(), r["height"].as_f64()),
        (Some("round"), Some(110.0), Some(110.0), Some(48.0))
    );
    assert_eq!(r["props"], json!({ "capacity-gal": "3360000", "class": "IB", "floating-roof": "true" }));
    // `shape` with a width, and a catalogue tank (its size is in metres).
    s.execute("place.item", &json!({ "kind": "storage", "name": "T2", "shape": "round", "width": 110, "at": [246, 100] })).unwrap();
    s.execute("place.item", &json!({ "item": "tank-d10", "at": [600, 300] })).unwrap();
    let list = s.execute("place.list", &json!({})).unwrap();
    let items = list["items"].as_array().unwrap();
    assert_eq!((items[0]["shape"].as_str(), items[0]["diameter"].as_f64(), items[0]["area"].as_f64()), (Some("round"), Some(110.0), Some(9503.32)));
    assert_eq!(items[0]["props"]["class"], "IB");
    assert_eq!((items[2]["name"].as_str(), items[2]["diameter"].as_f64()), (Some("Tank"), Some(32.808399)));
    let handles: Vec<&str> = items.iter().map(|i| i["handle"].as_str().unwrap()).collect();
    assert_eq!(s.execute("site.distance", &json!({ "from": handles[0], "to": handles[1] })).unwrap()["distance"], 36.0);

    // Change a name and properties on two items at once; null takes a property away.
    let set = s
        .execute("place.set", &json!({ "handles": [handles[0], handles[1]], "props": { "Class": "IC", "floating-roof": null, "walls": "double" } }))
        .unwrap();
    assert_eq!(
        (set["changed"].as_u64(), &set["items"][0]["props"]),
        (Some(2), &json!({ "capacity-gal": "3360000", "class": "IC", "walls": "double" }))
    );
    s.execute("place.set", &json!({ "handle": handles[1], "name": "Tank 80-2" })).unwrap();
    let list = s.execute("place.list", &json!({})).unwrap();
    assert_eq!((list["items"][1]["name"].as_str(), &list["items"][1]["props"]), (Some("Tank 80-2"), &json!({ "class": "IC", "walls": "double" })));
    s.undo().unwrap();
    assert_eq!(s.execute("place.list", &json!({})).unwrap()["items"][1]["name"], "T2");
    // Properties survive the file.
    let back = bench_draft_io::read_dxf(bench_draft_io::write_dxf(s.doc().unwrap()).as_bytes()).unwrap();
    let again = site::items(&back);
    assert_eq!((again[0].props.get("class").map(String::as_str), again[0].round.map(|(_, r)| r)), (Some("IC"), Some(55.0)));

    for bad in [
        json!({ "handle": handles[0] }),
        json!({ "handle": handles[0], "props": { "bad key": "x" } }),
        json!({ "handle": handles[0], "props": { "k": [1] } }),
        json!({ "handle": handles[0], "props": "class" }),
        json!({ "handle": handles[0], "name": "" }),
        json!({ "handle": "FFFF", "name": "x" }),
    ] {
        assert!(s.execute("place.set", &bad).is_err(), "{bad}");
    }
    for bad in [
        json!({ "kind": "storage", "shape": "oval", "width": 5, "depth": 5, "at": [0, 0] }),
        json!({ "kind": "storage", "shape": "round", "width": 5, "depth": 6, "at": [0, 0] }),
        json!({ "kind": "storage", "diameter": "wide", "at": [0, 0] }),
        json!({ "kind": "storage", "diameter": 5, "at": [0, 0], "props": { "k": "a;b" } }),
    ] {
        assert!(s.execute("place.item", &bad).is_err(), "{bad}");
    }
}

#[test]
fn an_item_is_resized_where_it_stands() {
    let mut s = plot();
    let h = s.execute("place.item", &json!({ "kind": "building", "name": "Cutting", "width": 26, "depth": 19.5, "height": 8, "at": [50, 40], "rotation": 90, "base": 0.5, "props": { "zone": "wet" } })).unwrap();
    let r = s.execute("place.set", &json!({ "handle": h["handle"], "width": 31.2 })).unwrap();
    let new = r["items"][0]["handle"].as_str().unwrap().to_string();
    assert_eq!((r["changed"].as_u64(), r["items"][0]["was"].as_str(), new != h["handle"]), (Some(1), h["handle"].as_str(), true));
    let list = s.execute("place.list", &json!({})).unwrap();
    let i = &list["items"][0];
    // 31.2 × 19.5 = 608.4; the place, the turn, the level, the height, the name and the properties stay.
    assert_eq!(
        (list["count"].as_u64(), i["area"].as_f64(), i["at"].clone(), i["rotation"].as_f64()),
        (Some(1), Some(608.4), json!([50.0, 40.0]), Some(90.0))
    );
    assert_eq!(
        (i["base"].as_f64(), i["height"].as_f64(), i["name"].as_str(), i["props"].clone()),
        (Some(0.5), Some(8.0), Some("Cutting"), json!({ "zone": "wet" }))
    );
    s.undo().unwrap();
    assert_eq!(s.execute("place.list", &json!({})).unwrap()["items"][0]["area"], 507.0);
    // A rectangle made round, a round item given a new diameter, and a new height alone.
    let h = s.execute("place.list", &json!({})).unwrap()["items"][0]["handle"].as_str().unwrap().to_string();
    let round = s.execute("place.set", &json!({ "handle": h, "diameter": 10 })).unwrap()["items"][0]["handle"].as_str().unwrap().to_string();
    let wider =
        s.execute("place.set", &json!({ "handle": round, "width": 20, "height": 12 })).unwrap()["items"][0]["handle"].as_str().unwrap().to_string();
    let i = s.execute("place.list", &json!({})).unwrap()["items"][0].clone();
    assert_eq!((i["shape"].as_str(), i["diameter"].as_f64(), i["height"].as_f64()), (Some("round"), Some(20.0), Some(12.0)));
    for bad in [
        json!({ "handle": wider, "width": 0 }),
        json!({ "handle": wider, "width": "wide" }),
        json!({ "handle": wider, "height": -1 }),
        json!({ "handle": wider, "name": 3 }),
    ] {
        assert!(s.execute("place.set", &bad).is_err(), "{bad}");
    }
    assert_eq!(s.execute("place.list", &json!({})).unwrap()["count"], 1);
}
