//! FEA commands end to end: draw, study, supports, loads, solve, plot, probe, report.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use serde_json::json;

use super::{BC_LAYER, RESULT_LAYER};
use crate::Session;

/// A 100 × 40 plate with a Ø12 hole near its free end, drawn with ordinary drafting commands.
fn bracket() -> Session {
    let mut s = { crate::register_alone(); Session::new() };
    s.execute("pline", &json!({"vertices": [[0, 0], [100, 0], [100, 40], [0, 40]], "closed": true})).unwrap();
    s.execute("circle", &json!({"center": [80, 20], "radius": 6})).unwrap();
    s
}

fn on_layer(s: &Session, layer: &str) -> usize {
    s.doc().unwrap().model.iter().filter(|e| e.common.layer == layer).count()
}

#[test]
fn bracket_study_end_to_end() {
    let mut s = bracket();
    let info = s.execute("fea.study", &json!({"name": "Plate bracket", "thickness": 5, "material": "aluminium", "meshSize": 3})).unwrap();
    assert_eq!(info["loops"], 2);
    let area = info["area"].as_f64().unwrap();
    assert!((area - (4000.0 - std::f64::consts::PI * 36.0)).abs() < 4.0, "area {area}");
    s.execute("fea.support", &json!({"segment": [[0, 0], [0, 40]], "label": "Wall"})).unwrap();
    s.execute("fea.load", &json!({"type": "bearing", "circle": {"center": [80, 20], "radius": 6}, "f": [0, -1000], "label": "Pin load"})).unwrap();
    let sm = s.execute("fea.solve", &json!({})).unwrap();
    // The wall carries the whole pin load.
    assert!((sm["reactions"][1].as_f64().unwrap() - 1000.0).abs() < 1e-6, "{sm}");
    assert!(sm["equilibriumError"].as_f64().unwrap() < 1e-9);
    let vm = sm["maxVonMises"].as_f64().unwrap();
    // Root bending stress of a 40-deep, 5-thick cantilever under 1 kN at 80: 6·M/(t·h²) = 60 MPa;
    // the root corners concentrate it and the hole adds its own peak.
    assert!(vm > 40.0 && vm < 300.0, "peak {vm}");
    assert!(sm["safetyFactor"].as_f64().unwrap() > 0.5);
    assert!(on_layer(&s, RESULT_LAYER) > 1000, "contour drawn");
    assert!(on_layer(&s, BC_LAYER) > 0, "markers drawn");

    // Re-plotting replaces the old plot rather than piling up.
    let before = s.doc().unwrap().model.len();
    s.execute("fea.plot", &json!({"field": "uy", "deformed": true})).unwrap();
    assert_eq!(s.doc().unwrap().model.len(), before);

    let probe = s.execute("fea.probe", &json!({"point": [100, 20]})).unwrap();
    assert!(probe["uy"].as_f64().unwrap() < 0.0, "the free end goes down: {probe}");

    let dir = std::env::temp_dir().join(format!("forgecraft-fea-report-{}", std::process::id()));
    let out = s.execute("fea.report", &json!({"path": dir.to_string_lossy()})).unwrap();
    let html = std::fs::read_to_string(dir.join("report.html")).unwrap();
    assert!(html.contains("Plate bracket") && html.contains("data:image/png;base64,"), "{out}");
    assert!(std::fs::metadata(dir.join("contour.png")).unwrap().len() > 10_000);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Every 2D solve says whether its mesh is fine enough, and the report and header say the same:
/// the bracket's clamped wall corners are singular, so the peak away from the wall governs; with
/// `convergence: false` the summary says the check was off rather than leaving it out.
#[test]
fn solve_reports_mesh_convergence() {
    let mut s = bracket();
    s.execute("fea.study", &json!({"name": "Plate bracket", "thickness": 5, "material": "aluminium", "meshSize": 3})).unwrap();
    s.execute("fea.support", &json!({"segment": [[0, 0], [0, 40]], "label": "Wall"})).unwrap();
    s.execute("fea.load", &json!({"type": "bearing", "circle": {"center": [80, 20], "radius": 6}, "f": [0, -1000], "label": "Pin load"})).unwrap();
    let sm = s.execute("fea.solve", &json!({})).unwrap();
    let c = &sm["convergence"];
    assert_eq!(c["points"][0]["status"], "singular", "the wall corner: {c}");
    assert_eq!(c["governing"], 1, "{c}");
    assert_eq!(sm["peakBasis"], "peak away from supports");
    assert_ne!(c["status"], "notChecked", "{c}");
    let g = &c["points"][1];
    let finest = g["values"].as_array().unwrap().last().unwrap().as_f64().unwrap();
    assert_eq!(sm["peakVonMises"].as_f64().unwrap(), finest);
    assert!(s.log.iter().any(|l| l.starts_with("Mesh: ")), "{:?}", s.log);

    let dir = std::env::temp_dir().join(format!("forgecraft-fea-convergence-{}", std::process::id()));
    s.execute("fea.report", &json!({"path": dir.to_string_lossy()})).unwrap();
    let html = std::fs::read_to_string(dir.join("report.html")).unwrap();
    assert!(html.contains("Mesh convergence") && html.contains("singular"), "the report shows the check");
    let _ = std::fs::remove_dir_all(&dir);

    let off = s.execute("fea.solve", &json!({"convergence": false})).unwrap();
    assert_eq!(off["convergence"]["status"], "notChecked");
    assert!(off["convergence"]["reason"].as_str().unwrap().contains("turned off"));
}

/// An imported part's solve checks its mesh too (spheres of finer tetrahedra around each peak),
/// and the summary, the command line and the report say what it found.
#[test]
fn an_imported_part_reports_mesh_convergence() {
    let mut s = { crate::register_alone(); Session::new() };
    let imp = s.execute("fea.import", &json!({"sample": true, "material": "steel", "meshSize": 5})).unwrap();
    let faces = imp["faces"].as_array().unwrap();
    let end = faces.iter().min_by(|a, b| a["centroid"][0].as_f64().unwrap().total_cmp(&b["centroid"][0].as_f64().unwrap())).unwrap()["index"].clone();
    s.execute("fea.support", &json!({"faces": [end]})).unwrap();
    let far = faces.iter().max_by(|a, b| a["centroid"][0].as_f64().unwrap().total_cmp(&b["centroid"][0].as_f64().unwrap())).unwrap()["index"].clone();
    s.execute("fea.load", &json!({"type": "force", "faces": [far], "f": [0, -1000, 0]})).unwrap();
    let sm = s.execute("fea.solve", &json!({"plot": false})).unwrap();
    let c = &sm["convergence"];
    assert_ne!(c["status"], "notChecked", "{c}");
    assert!(c["points"][0]["z"].is_number(), "3D points carry z: {c}");
    assert_eq!(c["points"][0]["status"], "singular", "the clamped end's edge: {c}");
    assert!(s.log.iter().any(|l| l.starts_with("Mesh: ")), "{:?}", s.log);
    let dir = std::env::temp_dir().join(format!("forgecraft-fea3-convergence-{}", std::process::id()));
    s.execute("fea.report", &json!({"path": dir.to_string_lossy()})).unwrap();
    let html = std::fs::read_to_string(dir.join("report.html")).unwrap();
    assert!(html.contains("Mesh convergence"), "the 3D report shows the check");
    let _ = std::fs::remove_dir_all(&dir);
    let off = s.execute("fea.solve", &json!({"plot": false, "convergence": false})).unwrap();
    assert_eq!(off["convergence"]["status"], "notChecked");
}

#[test]
fn study_round_trips_through_a_file_and_the_command_line_runs_it() {
    let mut s = bracket();
    s.execute("fea.study", &json!({"meshSize": 4})).unwrap();
    s.execute("fea.support", &json!({"segment": [[0, 0], [0, 40]]})).unwrap();
    s.execute("fea.load", &json!({"type": "pressure", "segment": [[0, 40], [100, 40]], "p": 1})).unwrap();
    let path = std::env::temp_dir().join(format!("forgecraft-fea-study-{}.json", std::process::id()));
    s.execute("fea.save", &json!({"path": path.to_string_lossy()})).unwrap();
    let mut t = { crate::register_alone(); Session::new() };
    t.execute("fea.open", &json!({"path": path.to_string_lossy()})).unwrap();
    // Typed at the prompt like any other command.
    t.cmdline("fea.solve").unwrap();
    assert!(super::fea_of(t.state().unwrap()).results.is_some());
    let _ = std::fs::remove_file(&path);
}

#[test]
fn axisymmetric_pipe_from_a_rectangle() {
    let mut s = { crate::register_alone(); Session::new() };
    s.execute("pline", &json!({"vertices": [[50, 0], [60, 0], [60, 30], [50, 30]], "closed": true})).unwrap();
    s.execute("fea.study", &json!({"analysis": "axisymmetric", "meshSize": 1.5, "material": "steel"})).unwrap();
    s.execute("fea.support", &json!({"type": "rollerX", "segment": [[50, 0], [60, 0]]})).unwrap();
    s.execute("fea.support", &json!({"type": "rollerX", "segment": [[50, 30], [60, 30]]})).unwrap();
    s.execute("fea.load", &json!({"type": "pressure", "segment": [[50, 0], [50, 30]], "p": 10})).unwrap();
    s.execute("fea.solve", &json!({"field": "hoop"})).unwrap();
    let p = s.execute("fea.probe", &json!({"point": [50, 15]})).unwrap();
    // Lamé hoop stress at the bore: p (ro² + ri²) / (ro² − ri²) = 10 · 6100 / 1100.
    let exact = 10.0 * 6100.0 / 1100.0;
    assert!((p["s3"].as_f64().unwrap() - exact).abs() / exact < 0.02, "{p}");
}

#[test]
fn bad_requests_are_errors_not_crashes() {
    let mut s = bracket();
    assert!(s.execute("fea.load", &json!({"type": "pressure", "p": 1})).is_err(), "no study yet");
    assert!(s.execute("fea.solve", &json!({})).is_err());
    s.execute("fea.study", &json!({})).unwrap();
    assert!(s.execute("fea.solve", &json!({})).is_err(), "no loads");
    assert!(s.execute("fea.load", &json!({"type": "pressure", "p": 1})).is_err(), "no location");
    assert!(s.execute("fea.load", &json!({"type": "magic", "point": [0, 0]})).is_err());
    assert!(s.execute("fea.support", &json!({"segment": [[0, 0], [0, 40]], "x": false, "y": false})).is_err());
    assert!(s.execute("fea.study", &json!({"analysis": "4d"})).is_err());
    assert!(s.execute("fea.study", &json!({"material": {"e": -1, "nu": 0.3}})).is_err());
    assert!(s.execute("fea.study", &json!({"meshSize": 0})).is_err());
    assert!(s.execute("fea.study", &json!({"loops": [[[0, 0], [1e308, 0], ["x", 1]]]})).is_err());
    s.execute("fea.study", &json!({})).unwrap();
    s.execute("fea.load", &json!({"type": "pressure", "segment": [[0, 40], [100, 40]], "p": 1})).unwrap();
    // A load but no support: unrestrained.
    let e = s.execute("fea.solve", &json!({})).unwrap_err().to_string();
    assert!(e.contains("restrained") || e.contains("support"), "{e}");
    // A support that misses the part.
    s.execute("fea.support", &json!({"point": [500, 500]})).unwrap();
    assert!(s.execute("fea.solve", &json!({})).is_err());
    assert!(s.execute("fea.probe", &json!({"point": [0, 0]})).is_err(), "no results");
}

#[test]
fn undo_removes_the_plot() {
    let mut s = bracket();
    s.execute("fea.study", &json!({"meshSize": 5})).unwrap();
    s.execute("fea.support", &json!({"segment": [[0, 0], [0, 40]]})).unwrap();
    s.execute("fea.load", &json!({"type": "force", "segment": [[100, 0], [100, 40]], "f": [0, -100]})).unwrap();
    s.execute("fea.solve", &json!({})).unwrap();
    assert!(on_layer(&s, RESULT_LAYER) > 0);
    s.undo().unwrap();
    assert_eq!(on_layer(&s, RESULT_LAYER), 0);
    assert_eq!(s.doc().unwrap().model.len(), 2);
}

/// A thick tube drawn as an r–y rectangle, revolved into a 90° sector, pressurised: hoop stress
/// against Lamé through fea.probe; then a 3D report.
#[test]
fn revolve_tube_sector_end_to_end() {
    let mut s = { crate::register_alone(); Session::new() };
    s.execute("pline", &json!({"vertices": [[50, 0], [100, 0], [100, 20], [50, 20]], "closed": true})).unwrap();
    s.execute("fea.study", &json!({"name": "Thick tube", "meshSize": 5, "material": "steel"})).unwrap();
    let info = s.execute("fea.revolve", &json!({"angle": 90, "segments": 8})).unwrap();
    assert_eq!(info["sweep"]["kind"], "revolve");
    s.execute("fea.support", &json!({"face": "start", "type": "symmetryZ"})).unwrap();
    s.execute("fea.support", &json!({"face": "end", "type": "symmetryX"})).unwrap();
    s.execute("fea.support", &json!({"segment": [[50, 0], [100, 0]], "type": "symmetryY"})).unwrap();
    s.execute("fea.support", &json!({"segment": [[50, 20], [100, 20]], "type": "symmetryY"})).unwrap();
    s.execute("fea.load", &json!({"type": "pressure", "segment": [[50, 0], [50, 20]], "p": 10})).unwrap();
    let sm = s.execute("fea.solve", &json!({"field": "hoop"})).unwrap();
    assert_eq!(sm["analysis"], "3D solid");
    assert!(sm["equilibriumError"].as_f64().unwrap() < 1e-9, "{sm}");
    let th = 45f64.to_radians();
    let p = s.execute("fea.probe", &json!({"point": [50.0 * th.cos(), 10, 50.0 * th.sin()]})).unwrap();
    let hoop = p["aboutY"]["hoop"].as_f64().unwrap();
    let exact = 10.0 * 2500.0 / 7500.0 * (1.0 + 10000.0 / 2500.0);
    assert!((hoop - exact).abs() / exact < 0.02, "hoop {hoop} vs {exact}");
    assert!(on_layer(&s, RESULT_LAYER) > 500, "3D picture drawn");
    let dir = std::env::temp_dir().join(format!("forgecraft-fea3-report-{}", std::process::id()));
    s.execute("fea.report", &json!({"path": dir.to_string_lossy()})).unwrap();
    let html = std::fs::read_to_string(dir.join("report.html")).unwrap();
    assert!(html.contains("3D solid") && html.contains("revolved 90°"), "3D report");
    assert!(std::fs::metadata(dir.join("contour-back.png")).unwrap().len() > 10_000);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Extrude, mesh, solve, save and reopen a 3D study; fea.flat goes back to 2D.
#[test]
fn extrude_bracket_and_round_trip() {
    let mut s = bracket();
    s.execute("fea.study", &json!({"meshSize": 4, "material": "aluminium"})).unwrap();
    s.execute("fea.extrude", &json!({"depth": 8, "layers": 2})).unwrap();
    let m = s.execute("fea.mesh", &json!({})).unwrap();
    assert!(m["elements"].as_u64().unwrap() > 100 && on_layer(&s, super::MESH_LAYER) > 100);
    s.execute("fea.support", &json!({"segment": [[0, 0], [0, 40]]})).unwrap();
    s.execute("fea.load", &json!({"type": "force", "circle": {"center": [80, 20], "radius": 6}, "f": [0, -1000, 0]})).unwrap();
    let sm = s.execute("fea.solve", &json!({"view": "front"})).unwrap();
    assert!((sm["reactions"][1].as_f64().unwrap() - 1000.0).abs() < 1e-6, "{sm}");
    let path = std::env::temp_dir().join(format!("forgecraft-fea3-study-{}.json", std::process::id()));
    s.execute("fea.save", &json!({"path": path.to_string_lossy()})).unwrap();
    let mut t = { crate::register_alone(); Session::new() };
    let back = t.execute("fea.open", &json!({"path": path.to_string_lossy()})).unwrap();
    assert_eq!(back["mode"], "3D");
    t.execute("fea.solve", &json!({"plot": false})).unwrap();
    assert!(super::fea_of(t.state().unwrap()).results3.is_some());
    s.execute("fea.flat", &json!({})).unwrap();
    assert_eq!(s.execute("fea.info", &json!({})).unwrap()["mode"], "2D");
    let _ = std::fs::remove_file(&path);
}

#[test]
fn bad_3d_requests_are_errors() {
    let mut s = bracket();
    assert!(s.execute("fea.extrude", &json!({"depth": 5})).is_err(), "no study yet");
    s.execute("fea.study", &json!({"meshSize": 5})).unwrap();
    assert!(s.execute("fea.extrude", &json!({"depth": -1})).is_err());
    assert!(s.execute("fea.revolve", &json!({"angle": 90})).is_err(), "the bracket touches x = 0 (the axis)");
    s.execute("fea.extrude", &json!({"depth": 5, "layers": 1})).unwrap();
    assert!(s.execute("fea.support", &json!({"face": "middle"})).is_err());
    assert!(s.execute("fea.support", &json!({"box": [[0, 0, 0]]})).is_err());
    assert!(s.execute("fea.support", &json!({"plane": {"point": [0, 0, 0], "normal": [0, 0, 0]}})).is_err());
    assert!(s.execute("fea.load", &json!({"type": "force", "face": "end"})).is_err(), "no f");
    assert!(s.execute("fea.load", &json!({"type": "bearing", "face": "end", "f": [1, 0, 0]})).is_err(), "bearing is 2D only");
    s.execute("fea.load", &json!({"type": "pressure", "face": "end", "p": 1})).unwrap();
    assert!(s.execute("fea.solve", &json!({})).is_err(), "no supports");
    assert!(s.execute("fea.probe", &json!({"point": [0, 0, 0]})).is_err());
}

/// An elastic-plastic thick tube through the commands: pressurise past first yield, release, and
/// read the residual hoop stress at the bore through a probe of the release stage.
#[test]
fn autofrettage_through_commands() {
    let mut s = { crate::register_alone(); Session::new() };
    s.execute("pline", &json!({"vertices": [[50, 0], [100, 0], [100, 10], [50, 10]], "closed": true})).unwrap();
    s.execute(
        "fea.study",
        &json!({"analysis": "axisymmetric", "meshSize": 2, "material": {"e": 200000, "nu": 0.49, "yieldStrength": 250, "hardening": {"modulus": 0}}}),
    )
    .unwrap();
    s.execute("fea.support", &json!({"segment": [[50, 0], [100, 0]], "type": "rollerX"})).unwrap();
    s.execute("fea.support", &json!({"segment": [[50, 10], [100, 10]], "type": "rollerX"})).unwrap();
    let k = 250.0 / 3f64.sqrt();
    let p = k * (2.0 * 1.5f64.ln() + 1.0 - 0.5625);
    s.execute("fea.load", &json!({"type": "pressure", "segment": [[50, 0], [50, 10]], "p": p, "label": "bore"})).unwrap();
    s.execute(
        "fea.stages",
        &json!({"stages": [{"name": "pressurise", "factors": {"bore": 1}}, {"name": "release", "factors": [0], "increments": 4}]}),
    )
    .unwrap();
    let sm = s.execute("fea.solve", &json!({"field": "peeq"})).unwrap();
    assert_eq!(sm["analysisKind"], "elastic-plastic");
    assert_eq!(sm["stages"].as_array().unwrap().len(), 2);
    assert!(sm["stages"][0]["maxPlasticStrain"].as_f64().unwrap() > 0.0);
    let probe = s.execute("fea.probe", &json!({"point": [50, 5]})).unwrap();
    let exact = -p + 2.0 * k - p * 12500.0 / 7500.0;
    assert!((probe["s3"].as_f64().unwrap() - exact).abs() < 0.05 * exact.abs(), "{probe} vs {exact}");
    // The loaded stage, plotted on request.
    let shown = s.execute("fea.plot", &json!({"stage": "pressurise", "field": "hoop"})).unwrap();
    assert!(shown["max"].as_f64().unwrap() > 0.0, "the loaded stage is in hoop tension");
    assert!(s.execute("fea.plot", &json!({"stage": "nope"})).is_err());
}

/// A tube expanded into a hole through the commands: two bodies, a material zone, contact, two
/// stages; the release stage keeps a residual contact pressure.
#[test]
fn tube_expansion_through_commands() {
    let mut s = { crate::register_alone(); Session::new() };
    s.execute("pline", &json!({"vertices": [[8, 0], [9.5, 0], [9.5, 6], [8, 6]], "closed": true})).unwrap();
    s.execute("pline", &json!({"vertices": [[9.6, 0], [25, 0], [25, 6], [9.6, 6]], "closed": true})).unwrap();
    s.execute(
        "fea.study",
        &json!({"name": "Expanded joint", "analysis": "axisymmetric", "meshSize": 0.4,
                "material": {"name": "sheet", "e": 200000, "nu": 0.3, "yieldStrength": 250, "hardening": {"modulus": 1500}}}),
    )
    .unwrap();
    s.execute(
        "fea.zone",
        &json!({"window": [[7.99, -1], [9.51, 7]], "label": "tube",
        "material": {"name": "tube", "e": 193000, "nu": 0.29, "yieldStrength": 215, "hardening": {"modulus": 1500}}}),
    )
    .unwrap();
    s.execute("fea.support", &json!({"segment": [[8, 0], [25, 0]], "type": "rollerX"})).unwrap();
    s.execute("fea.support", &json!({"segment": [[8, 6], [25, 6]], "type": "rollerX"})).unwrap();
    s.execute("fea.load", &json!({"type": "pressure", "segment": [[8, 0], [8, 6]], "p": 220, "label": "expansion"})).unwrap();
    s.execute("fea.contact", &json!({"slave": {"segment": [[9.5, 0], [9.5, 6]]}, "master": {"segment": [[9.6, 0], [9.6, 6]]}, "label": "joint"}))
        .unwrap();
    s.execute(
        "fea.stages",
        &json!({"stages": [{"name": "expand", "factors": [1], "increments": 16}, {"name": "release", "factors": [0], "increments": 8}]}),
    )
    .unwrap();
    let sm = s.execute("fea.solve", &json!({"field": "contact"})).unwrap();
    let st = sm["stages"].as_array().unwrap();
    let (loaded, residual) = (st[0]["maxContactPressure"].as_f64().unwrap(), st[1]["maxContactPressure"].as_f64().unwrap());
    assert!(loaded > 10.0 && residual > 1.0 && residual < loaded, "{sm}");
    let probe = s.execute("fea.probe", &json!({"point": [9.5, 3]})).unwrap();
    assert!(probe["contact"].as_f64().unwrap() > 0.0 && probe["peeq"].as_f64().is_some(), "{probe}");
    assert!(s.execute("fea.contact", &json!({"slave": {"segment": [[9.5, 0], [9.5, 6]]}})).is_err(), "master missing");
}

/// Conduction through a pipe wall and its thermal stress through the commands.
#[test]
fn thermal_wall_through_commands() {
    let mut s = { crate::register_alone(); Session::new() };
    s.execute("pline", &json!({"vertices": [[50, 0], [100, 0], [100, 10], [50, 10]], "closed": true})).unwrap();
    s.execute(
        "fea.study",
        &json!({"analysis": "axisymmetric", "meshSize": 2, "material": {"e": 200000, "nu": 0.3, "expansion": 12e-6, "conductivity": 0.05}}),
    )
    .unwrap();
    s.execute("fea.support", &json!({"segment": [[50, 0], [100, 0]], "type": "rollerX"})).unwrap();
    s.execute("fea.support", &json!({"segment": [[50, 10], [100, 10]], "type": "rollerX"})).unwrap();
    s.execute(
        "fea.thermal",
        &json!({"reference": 0, "fixed": [{"segment": [[50, 0], [50, 10]], "t": 100}, {"segment": [[100, 0], [100, 10]], "t": 0}]}),
    )
    .unwrap();
    // Thermal strain alone loads it: no mechanical load needed.
    s.execute("fea.solve", &json!({"field": "temperature"})).unwrap();
    let p = s.execute("fea.probe", &json!({"point": [50, 5]})).unwrap();
    assert!((p["s3"].as_f64().unwrap() + 209.82).abs() < 1.0, "{p}");
    assert!(s.execute("fea.thermal", &json!({"reference": 0, "convection": [{"segment": [[100, 0], [100, 10]], "h": -1, "tInf": 0}]})).is_err());
}

/// The pickers build the study an agent would: a click takes the nearest boundary edge (a whole
/// circle for a hole), keywords choose the type, and the span option trims a pressure.
#[test]
fn pickers_set_up_the_bracket_by_hand() {
    use crate::Input;
    use bench_fea::{Load, Selector};
    use bench_draft_geom::Vec2;
    let mut s = bracket();
    s.execute("fea.study", &json!({"thickness": 5, "meshSize": 3})).unwrap();
    let pt = |x: f64, y: f64| Input::Point(Vec2::new(x, y));

    // Support: click near the left edge, Enter, RollerX.
    s.start("fea.support").unwrap();
    s.input(pt(0.4, 21.0)).unwrap();
    s.input(Input::Enter).unwrap();
    s.input(Input::Keyword("RollerX".into())).unwrap();
    // Load: click the top edge, pressure 2, span from x 50 to x 90.
    s.start("fea.load").unwrap();
    s.input(pt(60.0, 39.0)).unwrap();
    s.input(Input::Enter).unwrap();
    s.input(Input::Enter).unwrap(); // default Pressure
    s.input(Input::Text("2".into())).unwrap();
    s.input(pt(50.0, 41.0)).unwrap();
    s.input(pt(90.0, 40.5)).unwrap();
    // Bearing-style pick: a click inside the hole takes the whole circle.
    s.start("fea.support").unwrap();
    s.input(pt(80.0, 25.5)).unwrap();
    s.input(Input::Enter).unwrap();
    s.input(Input::Enter).unwrap(); // Fixed
    assert!(!s.prompting(), "every picker finished");

    let st = super::fea_of(s.state().unwrap()).study.clone().unwrap();
    assert_eq!(st.supports.len(), 2);
    let a = &st.supports[0];
    assert!(!a.x && a.y, "rollerX slides along X: {a:?}");
    assert!(matches!(a.at, Selector::Segment { a: [0.0, _], b: [0.0, _], .. }), "{a:?}");
    match &st.supports[1].at {
        Selector::Circle { center, radius, .. } => assert!((center[0] - 80.0).abs() < 1e-6 && (radius - 6.0).abs() < 0.05, "{center:?} {radius}"),
        o => panic!("hole picked as {o:?}"),
    }
    match &st.loads[0] {
        Load::Pressure { at: Selector::Segment { a, b, .. }, p, .. } => {
            assert_eq!(*p, 2.0);
            assert!((a[0] - 50.0).abs() < 1e-9 && (b[0] - 90.0).abs() < 1e-9 && a[1] == 40.0 && b[1] == 40.0, "{a:?} {b:?}");
        }
        o => panic!("{o:?}"),
    }
    // The hand-made study solves.
    s.execute("fea.solve", &json!({"plot": false})).unwrap();

    // Remove takes one item out by index.
    s.execute("fea.remove", &json!({"what": "support", "index": 0})).unwrap();
    assert_eq!(super::fea_of(s.state().unwrap()).study.as_ref().unwrap().supports.len(), 1);
    assert!(s.execute("fea.remove", &json!({"what": "load", "index": 7})).is_err());
    assert!(s.execute("fea.remove", &json!({"what": "nonsense", "index": 0})).is_err());
}

/// Contact takes the slave edge, then the master; a zone takes a window and a material name.
#[test]
fn pickers_make_a_contact_pair_and_a_zone() {
    use crate::Input;
    use bench_draft_geom::Vec2;
    let mut s = { crate::register_alone(); Session::new() };
    s.execute("pline", &json!({"vertices": [[0, 0], [10, 0], [10, 20], [0, 20]], "closed": true})).unwrap();
    s.execute("pline", &json!({"vertices": [[10.1, 0], [30, 0], [30, 20], [10.1, 20]], "closed": true})).unwrap();
    s.execute("fea.study", &json!({"analysis": "axisymmetric", "meshSize": 2})).unwrap();
    let pt = |x: f64, y: f64| Input::Point(Vec2::new(x, y));
    s.start("fea.contact").unwrap();
    s.input(pt(9.9, 10.0)).unwrap();
    s.input(pt(10.2, 10.0)).unwrap();
    s.start("fea.zone").unwrap();
    s.input(pt(-1.0, -1.0)).unwrap();
    s.input(pt(10.05, 21.0)).unwrap();
    s.input(Input::Text("alu".into())).unwrap();
    assert!(!s.prompting());
    let st = super::fea_of(s.state().unwrap()).study.clone().unwrap();
    let c = &st.contacts[0];
    assert!(matches!(c.slave, bench_fea::Selector::Segment { a: [10.0, _], .. }), "{c:?}");
    assert!(matches!(c.master, bench_fea::Selector::Segment { a: [x, _], .. } if (x - 10.1).abs() < 1e-12), "{c:?}");
    assert!(st.zones[0].material.name.to_ascii_lowercase().contains("alu"), "{:?}", st.zones[0].material.name);

    // Esc during a pick adds nothing.
    s.start("fea.support").unwrap();
    s.input(pt(0.0, 5.0)).unwrap();
    s.input(Input::Cancel).unwrap();
    assert!(super::fea_of(s.state().unwrap()).study.as_ref().unwrap().supports.is_empty());
}

/// The background solve: a job taken out of the session solves on another thread, reports
/// progress, attaches like FEA.SOLVE, and is refused when the study changed meanwhile.
#[test]
fn solve_job_runs_on_a_thread_and_attaches() {
    use super::{finish_solve, solve_job};
    let mut s = { crate::register_alone(); Session::new() };
    s.execute("pline", &json!({"vertices": [[50, 0], [100, 0], [100, 10], [50, 10]], "closed": true})).unwrap();
    s.execute("fea.study", &json!({"analysis": "axisymmetric", "meshSize": 2.5, "material": {"e": 200000, "nu": 0.3, "yieldStrength": 250, "hardening": {"modulus": 0}}})).unwrap();
    s.execute("fea.support", &json!({"segment": [[50, 0], [100, 0]], "type": "rollerX"})).unwrap();
    s.execute("fea.support", &json!({"segment": [[50, 10], [100, 10]], "type": "rollerX"})).unwrap();
    s.execute("fea.load", &json!({"segment": [[50, 0], [50, 10]], "p": 100})).unwrap();
    s.execute(
        "fea.stages",
        &json!({"stages": [{"name": "load", "factors": [1], "increments": 5}, {"name": "unload", "factors": [0], "increments": 3}]}),
    )
    .unwrap();
    let job = solve_job(&s, &json!({"plot": false})).unwrap();
    assert!(job.is_nonlinear());
    let progress = std::sync::Arc::new(bench_fea::Progress::new());
    let (j, p) = (job.clone(), progress.clone());
    let solved = std::thread::spawn(move || j.run(Some(&p))).join().unwrap().unwrap();
    assert_eq!(progress.get().increments, 8);
    let sm = finish_solve(&mut s, &job, solved).unwrap();
    assert_eq!(sm["stages"].as_array().unwrap().len(), 2);
    assert!(super::fea_of(s.state().unwrap()).nl.is_some());
    // A line across the wall: one curve per stage; hoop stress falls from bore to rim under load,
    // and the line's part past the rim (x 100..110) is left out.
    let pl = s.execute("fea.probe", &json!({"line": [[50, 5], [110, 5]], "field": "s3", "n": 61})).unwrap();
    let curves = pl["curves"].as_array().unwrap();
    assert_eq!(curves.len(), 2);
    let load = curves[0]["points"].as_array().unwrap();
    assert!(load.len() >= 50 && load.len() <= 53, "{} points", load.len());
    let (first, last) = (load[0][1].as_f64().unwrap(), load[load.len() - 1][1].as_f64().unwrap());
    assert!(first > last && first > 0.0, "{first} {last}");

    // Edited while solving: the results are not attached.
    let solved = job.run(None).unwrap();
    s.execute("fea.load", &json!({"segment": [[100, 0], [100, 10]], "p": 1})).unwrap();
    assert!(finish_solve(&mut s, &job, solved).unwrap_err().to_string().contains("changed"));
    // Stopped: an error, nothing attached.
    let p = bench_fea::Progress::new();
    p.cancel();
    let job = solve_job(&s, &json!({})).unwrap();
    assert!(job.run(Some(&p)).is_err());
}

/// The pickers' preview: the picked side in orange, the edge under the cursor in blue.
#[test]
fn picker_preview_colours_the_picked_and_hovered_edges() {
    use crate::Input;
    use bench_draft_doc::color::{Color, Rgb};
    use bench_draft_geom::Vec2;
    let mut s = { crate::register_alone(); Session::new() };
    s.execute("pline", &json!({"vertices": [[0, 0], [10, 0], [10, 20], [0, 20]], "closed": true})).unwrap();
    s.execute("pline", &json!({"vertices": [[10.1, 0], [30, 0], [30, 20], [10.1, 20]], "closed": true})).unwrap();
    s.execute("fea.study", &json!({"analysis": "axisymmetric"})).unwrap();
    s.start("fea.contact").unwrap();
    s.input(Input::Point(Vec2::new(9.9, 10.0))).unwrap();
    let ents = s.preview(Vec2::new(10.3, 12.0));
    let has = |rgb: Rgb| ents.iter().any(|e| e.common.color == Color::True(rgb));
    assert!(has(Rgb(0xff, 0x8c, 0x1a)) && has(Rgb(0x3c, 0xa0, 0xff)), "{ents:?}");
}

/// A STEP part end to end: import, supports and loads by CAD face, tetrahedral mesh, solve,
/// plot, report.
#[test]
fn imported_step_bracket_end_to_end() {
    let step = bench_forge_cad::sample_bracket_step().unwrap();
    let mut s = { crate::register_alone(); Session::new() };
    let info = s.execute("fea.import", &json!({"step": step, "name": "Bracket", "meshSize": 4})).unwrap();
    let faces = info["faces"].as_array().unwrap();
    let face = |n: [f64; 3]| -> u64 {
        faces.iter().find(|f| f["normal"].as_array().is_some_and(|v| (0..3).all(|k| (v[k].as_f64().unwrap() - n[k]).abs() < 1e-9))).unwrap()["index"]
            .as_u64()
            .unwrap()
    };
    let (wall, tip) = (face([-1.0, 0.0, 0.0]), face([1.0, 0.0, 0.0]));
    let bore = faces.iter().find(|f| f["normal"].is_null()).unwrap()["index"].as_u64().unwrap();
    s.execute("fea.support", &json!({"faces": [wall], "label": "Wall"})).unwrap();
    s.execute("fea.load", &json!({"type": "force", "faces": [tip], "f": [0, -1000, 0], "label": "Tip"})).unwrap();
    let sm = s.execute("fea.solve", &json!({})).unwrap();
    assert!(sm["equilibriumError"].as_f64().unwrap() < 1e-8, "{sm}");
    assert!((sm["reactions"][1].as_f64().unwrap() - 1000.0).abs() < 1e-6);
    // Beam theory with shear for the 40-deep plate: 0.0352 mm; the hole softens it a little.
    let tip_u = s.execute("fea.probe", &json!({"point": [100, 20, 5]})).unwrap()["u"][1].as_f64().unwrap();
    assert!(-tip_u > 0.033 && -tip_u < 0.040, "tip {tip_u}");
    assert!(sm["geometry"].as_str().unwrap().contains("imported part"));
    // A pressure in the bore by its face.
    s.execute("fea.load", &json!({"type": "pressure", "faces": [bore], "p": 10})).unwrap();
    s.execute("fea.solve", &json!({"plot": false})).unwrap();
    let dir = std::env::temp_dir().join(format!("forgecraft-step-report-{}", std::process::id()));
    s.execute("fea.report", &json!({"path": dir.to_string_lossy()})).unwrap();
    let html = std::fs::read_to_string(dir.join("report.html")).unwrap();
    assert!(html.contains("imported CAD part") && html.contains("tetrahedra"), "report names the method");
    let _ = std::fs::remove_dir_all(&dir);
    // Bad requests are errors.
    assert!(s.execute("fea.import", &json!({"step": "garbage"})).is_err());
    assert!(s.execute("fea.support", &json!({"faces": []})).is_err());
}

/// The window's background path for a 3D part: the job solves off the session and attaching
/// draws the contour over the mesh picture.
#[test]
fn background_3d_solve_plots_the_results() {
    use super::{finish_solve, solve_job};
    let mut s = { crate::register_alone(); Session::new() };
    s.execute("fea.import", &json!({"sample": true, "meshSize": 8})).unwrap();
    s.execute("fea.mesh", &json!({"faceLabels": true})).unwrap();
    s.execute("fea.support", &json!({"faces": [2]})).unwrap();
    s.execute("fea.load", &json!({"type": "force", "faces": [4], "f": [0, -2000, 0]})).unwrap();
    let job = solve_job(&s, &json!({})).unwrap();
    assert!(job.is_3d());
    let solved = job.run(None).unwrap();
    let rev = s.state().unwrap().revision;
    let sm = finish_solve(&mut s, &job, solved).unwrap();
    assert!(s.state().unwrap().revision > rev, "the window is told to redraw");
    assert!(sm["nodes"].as_u64().unwrap() > 1000);
    assert!(on_layer(&s, RESULT_LAYER) > 1000, "contour drawn");
    assert_eq!(on_layer(&s, super::MESH_LAYER), 0, "the mesh picture is replaced");
}

/// A roller expansion through commands: a tube in a hole with a coarse plate round it (refined
/// near the tube), the bore pushed out with a tapered roller and withdrawn; the tube keeps its
/// set and grips the hole.
#[test]
fn roller_expansion_through_commands() {
    let mut s = { crate::register_alone(); Session::new() };
    // Tube r 8–9.5, hole at 9.6 in a plate to r 40, all 20 long (axisymmetric section).
    s.execute("pline", &json!({"vertices": [[8, 0], [9.5, 0], [9.5, 20], [8, 20]], "closed": true})).unwrap();
    s.execute("pline", &json!({"vertices": [[9.6, 0], [40, 0], [40, 20], [9.6, 20]], "closed": true})).unwrap();
    s.execute("fea.study", &json!({"analysis": "axisymmetric", "meshSize": 4, "material": {"e": 200000, "nu": 0.3, "yieldStrength": 250, "hardening": {"modulus": 1000}}})).unwrap();
    s.execute("fea.refine", &json!({"window": [[7.5, -1], [12, 21]], "size": 0.5})).unwrap();
    assert!(s.execute("fea.refine", &json!({"window": [[0, 0], [1, 1]], "size": -1})).is_err());
    s.execute("fea.support", &json!({"segment": [[8, 0], [40, 0]], "type": "rollerX"})).unwrap();
    s.execute("fea.contact", &json!({"slave": {"segment": [[9.5, 0], [9.5, 20]]}, "master": {"segment": [[9.6, 0], [9.6, 20]]}})).unwrap();
    s.execute("fea.load", &json!({"type": "displacement", "segment": [[8, 2], [8, 18]], "u": [0.3, 0], "y": false, "taper": 2, "label": "Roller"}))
        .unwrap();
    s.execute(
        "fea.stages",
        &json!({"stages": [{"name": "rolled", "factors": [1], "increments": 12}, {"name": "withdrawn", "factors": [0], "increments": 6}]}),
    )
    .unwrap();
    let sm = s.execute("fea.solve", &json!({"plot": false})).unwrap();
    let st = &sm["stages"];
    assert!(st[1]["maxPlasticStrain"].as_f64().unwrap() > 0.0, "{sm}");
    s.execute("fea.plot", &json!({"stage": 1, "field": "contact"})).unwrap();
    let bore = s.execute("fea.probe", &json!({"point": [8, 10]})).unwrap();
    let grip = s.execute("fea.probe", &json!({"point": [9.5, 10]})).unwrap();
    assert!(bore["ux"].as_f64().unwrap() > 0.1, "the bore keeps its set: {bore}");
    assert!(grip["contact"].as_f64().unwrap() > 1.0, "residual grip: {grip}");
    let info = s.execute("fea.info", &json!({})).unwrap();
    assert_eq!(info["study"]["refine"].as_array().unwrap().len(), 1);
}

/// A CAD part loaded past yield and unloaded through commands: stages, plastic strain kept after
/// unloading, stage and field plots.
#[test]
fn imported_part_yields_and_unloads_through_commands() {
    let mut s = { crate::register_alone(); Session::new() };
    s.execute("fea.import", &json!({"sample": true, "meshSize": 6})).unwrap();
    s.execute("fea.material", &json!({"name": "steel", "e": 200000, "nu": 0.3, "yieldStrength": 250, "hardening": {"modulus": 2000}})).unwrap();
    s.execute("fea.support", &json!({"faces": [2]})).unwrap();
    s.execute("fea.load", &json!({"type": "force", "faces": [4], "f": [0, -9000, 0], "label": "tip"})).unwrap();
    s.execute(
        "fea.stages",
        &json!({"stages": [{"name": "loaded", "factors": {"tip": 1}, "increments": 6}, {"name": "unloaded", "factors": [0], "increments": 3}]}),
    )
    .unwrap();
    let sm = s.execute("fea.solve", &json!({"plot": false})).unwrap();
    let stages = sm["stages"].as_array().unwrap();
    assert_eq!(stages.len(), 2, "{sm}");
    assert!(stages[0]["maxPlasticStrain"].as_f64().unwrap() > 1e-4, "{sm}");
    assert!(stages[1]["maxPlasticStrain"].as_f64().unwrap() > 1e-4, "plastic strain stays after unloading");
    assert!(stages[1]["maxDisplacement"].as_f64().unwrap() < stages[0]["maxDisplacement"].as_f64().unwrap());
    s.execute("fea.plot", &json!({"stage": "loaded", "field": "peeq"})).unwrap();
    assert!(s.execute("fea.plot", &json!({"stage": 7})).is_err());
    let q = s.execute("fea.probe", &json!({"point": [0, 40, 5]})).unwrap();
    assert!(q["peeq"].as_f64().unwrap() > 0.0, "{q}");
}
