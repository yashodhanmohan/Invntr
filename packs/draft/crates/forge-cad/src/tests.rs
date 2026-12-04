#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use solidcore_record::Vec3;

use super::*;

/// STEP text for kernel-built bodies: the round trip a CAD file takes.
fn step_of(bodies: &[solidcraft_kernel::Body]) -> String {
    let refs: Vec<&solidcraft_kernel::Body> = bodies.iter().collect();
    solidcraft_kernel::step_export(&refs, "ForgeCraft test").unwrap()
}

fn plate_with_hole() -> solidcraft_kernel::Body {
    let plate = solidcraft_kernel::box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(100.0, 40.0, 10.0)).unwrap();
    let pin = solidcraft_kernel::cylinder(Vec3::new(70.0, 20.0, -1.0), Vec3::new(0.0, 0.0, 1.0), 6.0, 12.0).unwrap();
    solidcraft_kernel::boolean(&plate, &pin, solidcraft_kernel::BoolOp::Cut).unwrap().unwrap()
}

#[test]
fn a_box_comes_in_closed_with_six_planar_faces() {
    let b = solidcraft_kernel::box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(40.0, 30.0, 20.0)).unwrap();
    let imp = read_step(&step_of(&[b]), 0.05).unwrap();
    assert_eq!(imp.parts.len(), 1);
    let p = &imp.parts[0];
    assert_eq!(p.faces.len(), 6);
    assert!(p.faces.iter().all(|f| f.normal.is_some()), "all planar");
    assert!((p.volume - 24_000.0).abs() < 1e-6 * 24_000.0, "{}", p.volume);
    let area: f64 = p.faces.iter().map(|f| f.area).sum();
    assert!((area - 2.0 * (1200.0 + 800.0 + 600.0)).abs() < 1e-6, "{area}");
    // The top face: normal +z, centroid at its middle.
    let top = p.faces.iter().find(|f| f.normal.is_some_and(|n| n[2] > 0.99)).unwrap();
    assert!((top.centroid[2] - 20.0).abs() < 1e-9 && (top.centroid[0] - 20.0).abs() < 1e-9);
}

#[test]
fn a_hole_is_one_curved_face_and_the_volume_is_exact() {
    let imp = read_step(&step_of(&[plate_with_hole()]), 0.02).unwrap();
    let p = &imp.parts[0];
    let exact = 100.0 * 40.0 * 10.0 - std::f64::consts::PI * 36.0 * 10.0;
    assert!((p.volume - exact).abs() < 1e-4 * exact, "{} vs {exact}", p.volume);
    let curved: Vec<_> = p.faces.iter().filter(|f| f.normal.is_none()).collect();
    assert!(!curved.is_empty(), "the bore is curved");
    let bore: f64 = curved.iter().map(|f| f.area).sum();
    assert!((bore - 2.0 * std::f64::consts::PI * 6.0 * 10.0).abs() < 0.01 * bore, "{bore}");
    // Every triangle names a listed face.
    assert!(p.tri_face.iter().all(|f| p.faces.iter().any(|g| g.index == *f)));
}

#[test]
fn bad_input_is_an_error() {
    assert!(read_step("not a step file", 0.05).is_err());
    assert!(read_step("", 0.05).is_err());
    let b = solidcraft_kernel::box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(1.0, 1.0, 1.0)).unwrap();
    assert!(read_step(&step_of(&[b]), f64::NAN).is_err());
}
