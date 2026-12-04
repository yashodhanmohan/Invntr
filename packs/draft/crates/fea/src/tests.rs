//! Benchmarks against closed-form solutions, plus hostile input.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use crate::{Analysis, FeaError, Load, Material, Selector, Study, Support, solve};

fn steel() -> Material {
    Material::steel_mpa()
}

fn rect(x0: f64, y0: f64, x1: f64, y1: f64) -> Vec<[f64; 2]> {
    vec![[x0, y0], [x1, y0], [x1, y1], [x0, y1]]
}

fn seg(a: [f64; 2], b: [f64; 2]) -> Selector {
    Selector::Segment { a, b, tol: None }
}

fn fix(at: Selector, x: bool, y: bool) -> Support {
    Support { at, x, y, label: String::new() }
}

fn nearest(r: &crate::Results, p: [f64; 2]) -> usize {
    let d = |q: &[f64; 2]| (q[0] - p[0]).hypot(q[1] - p[1]);
    (0..r.mesh.nodes.len()).min_by(|a, b| d(&r.mesh.nodes[*a]).total_cmp(&d(&r.mesh.nodes[*b]))).unwrap()
}

/// Constant strain must be reproduced exactly: uniform tension on a square.
#[test]
fn patch_test_uniform_tension() {
    let mut s = Study::new("patch", vec![rect(0.0, 0.0, 10.0, 10.0)], Analysis::PlaneStress, steel());
    s.mesh_size = Some(2.5);
    s.supports.push(fix(seg([0.0, 0.0], [0.0, 10.0]), true, false));
    s.supports.push(fix(Selector::Circle { center: [0.0, 0.0], radius: 0.0, tol: Some(1e-6) }, false, true));
    s.loads.push(Load::Traction { at: seg([10.0, 0.0], [10.0, 10.0]), t: [100.0, 0.0], label: "tension".into() });
    let r = solve(&s).unwrap();
    for st in &r.stress {
        assert!((st[0] - 100.0).abs() < 1e-6, "σx {}", st[0]);
        assert!(st[1].abs() < 1e-6 && st[2].abs() < 1e-6, "σy {} τ {}", st[1], st[2]);
    }
    // ux = σ L / E at the loaded edge.
    let i = nearest(&r, [10.0, 5.0]);
    assert!((r.displacement[i][0] - 100.0 * 10.0 / 200_000.0).abs() < 1e-9);
    assert!(r.summary.equilibrium_error < 1e-9, "{:?}", r.summary);
}

/// Cantilever with an end load vs Timoshenko beam theory (bending + shear).
#[test]
fn cantilever_tip_deflection() {
    let (l, h, p) = (100.0, 10.0, 100.0);
    let mut s = Study::new("cantilever", vec![rect(0.0, 0.0, l, h)], Analysis::PlaneStress, steel());
    s.mesh_size = Some(2.0);
    s.supports.push(fix(seg([0.0, 0.0], [0.0, h]), true, true));
    s.loads.push(Load::Force { at: seg([l, 0.0], [l, h]), f: [0.0, -p], label: "tip".into() });
    let r = solve(&s).unwrap();
    let (e, nu) = (200_000.0, 0.3);
    let i_ = h.powi(3) / 12.0;
    let g = e / (2.0 * (1.0 + nu));
    let exact = p * l.powi(3) / (3.0 * e * i_) + p * l / (5.0 / 6.0 * g * h);
    let tip = -r.displacement[nearest(&r, [l, h / 2.0])][1];
    let err = (tip - exact).abs() / exact;
    eprintln!("cantilever: tip {tip:.6} exact {exact:.6} err {:.3}% nodes {}", err * 100.0, r.summary.nodes);
    assert!(err < 0.03, "tip {tip} vs {exact} ({:.2}%)", err * 100.0);
    // Bending stress at the root: M c / I = P L (h/2) / I = 600 MPa (away from the corner singularity).
    let root = r.stress[nearest(&r, [l / 4.0, h])][0];
    let exact_root = p * (l * 0.75) * (h / 2.0) / i_;
    assert!((root - exact_root).abs() / exact_root < 0.03, "σx {root} vs {exact_root}");
    assert!(r.summary.equilibrium_error < 1e-9);
}

/// A quarter plate with a central hole in tension: the peak hoop stress is about 3× the far
/// field (Kirsch), a little more for a finite width.
#[test]
fn kirsch_hole_concentration() {
    let (w, a) = (100.0, 10.0);
    let mut lp = vec![[a, 0.0], [w, 0.0], [w, w], [0.0, w], [0.0, a]];
    for k in 1..64 {
        let t = std::f64::consts::FRAC_PI_2 * (1.0 - f64::from(k) / 64.0);
        lp.push([a * t.cos(), a * t.sin()]);
    }
    let mut s = Study::new("kirsch", vec![lp], Analysis::PlaneStress, steel());
    s.mesh_size = Some(1.5);
    s.supports.push(fix(seg([0.0, a], [0.0, w]), true, false));
    s.supports.push(fix(seg([a, 0.0], [w, 0.0]), false, true));
    s.loads.push(Load::Traction { at: seg([w, 0.0], [w, w]), t: [1.0, 0.0], label: "far field".into() });
    let r = solve(&s).unwrap();
    let kt = r.stress[nearest(&r, [0.0, a])][0];
    eprintln!("kirsch: Kt {kt:.4} vm {:.4} nodes {} minangle {:.1}", r.summary.max_von_mises, r.summary.nodes, r.summary.min_angle_deg);
    assert!(kt > 2.9 && kt < 3.25, "Kt {kt}");
    assert!((r.summary.max_von_mises - kt).abs() / kt < 0.05, "{}", r.summary.max_von_mises);
}

/// A thick cylinder under internal pressure (axisymmetric, ends restrained axially) vs Lamé.
#[test]
fn lame_thick_cylinder() {
    let (ri, ro, len, p) = (50.0, 100.0, 20.0, 10.0);
    let mut s = Study::new("lame", vec![rect(ri, 0.0, ro, len)], Analysis::Axisymmetric, steel());
    s.mesh_size = Some(3.0);
    s.supports.push(fix(seg([ri, 0.0], [ro, 0.0]), false, true));
    s.supports.push(fix(seg([ri, len], [ro, len]), false, true));
    s.loads.push(Load::Pressure { at: seg([ri, 0.0], [ri, len]), p, label: "bore".into() });
    let r = solve(&s).unwrap();
    let hoop = |rr: f64| p * ri * ri / (ro * ro - ri * ri) * (1.0 + ro * ro / (rr * rr));
    let radial = |rr: f64| p * ri * ri / (ro * ro - ri * ri) * (1.0 - ro * ro / (rr * rr));
    for rr in [ri, 75.0, ro] {
        let i = nearest(&r, [rr, len / 2.0]);
        let st = r.stress[i];
        eprintln!("lame r={rr}: hoop {:.4} exact {:.4} radial {:.4} exact {:.4}", st[3], hoop(rr), st[0], radial(rr));
        assert!((st[3] - hoop(rr)).abs() / hoop(rr) < 0.02, "σθ at r={rr}: {} vs {}", st[3], hoop(rr));
        assert!((st[0] - radial(rr)).abs() < 0.02 * p, "σr at r={rr}: {} vs {}", st[0], radial(rr));
    }
    // Axial balance: the end supports carry nothing net (pressure is radial).
    assert!(r.summary.reactions[1].abs() < 1e-6 * p * ri * len);
}

/// Plane strain: a block squeezed between rigid walls in Y and free in X: σz = ν(σx + σy).
#[test]
fn plane_strain_out_of_plane_stress() {
    let mut s = Study::new("ps", vec![rect(0.0, 0.0, 10.0, 10.0)], Analysis::PlaneStrain, steel());
    s.mesh_size = Some(2.5);
    s.supports.push(fix(seg([0.0, 0.0], [10.0, 0.0]), false, true));
    s.supports.push(fix(Selector::Circle { center: [0.0, 0.0], radius: 0.0, tol: Some(1e-6) }, true, false));
    s.loads.push(Load::Pressure { at: seg([0.0, 10.0], [10.0, 10.0]), p: 50.0, label: String::new() });
    let r = solve(&s).unwrap();
    for st in &r.stress {
        assert!((st[1] + 50.0).abs() < 1e-6 && st[0].abs() < 1e-6);
        assert!((st[3] - 0.3 * (st[0] + st[1])).abs() < 1e-6);
    }
}

#[test]
fn hostile_input_returns_errors() {
    // Self-crossing bow tie.
    let bow = vec![[0.0, 0.0], [10.0, 10.0], [10.0, 0.0], [0.0, 10.0]];
    let mut s = Study::new("bow", vec![bow], Analysis::PlaneStress, steel());
    s.supports.push(fix(seg([0.0, 0.0], [0.0, 10.0]), true, true));
    assert!(solve(&s).is_err());
    // No supports.
    let s = Study::new("free", vec![rect(0.0, 0.0, 1.0, 1.0)], Analysis::PlaneStress, steel());
    assert!(matches!(solve(&s), Err(FeaError::Unrestrained(_))));
    // Only a roller: rigid-body motion left.
    let mut s = Study::new("roller", vec![rect(0.0, 0.0, 1.0, 1.0)], Analysis::PlaneStress, steel());
    s.supports.push(fix(seg([0.0, 0.0], [1.0, 0.0]), false, true));
    s.loads.push(Load::Traction { at: seg([0.0, 1.0], [1.0, 1.0]), t: [0.0, -1.0], label: String::new() });
    assert!(solve(&s).is_err());
    // Non-finite numbers, empty profiles, silly mesh sizes.
    let mut s = Study::new("nan", vec![vec![[0.0, 0.0], [f64::NAN, 0.0], [1.0, 1.0]]], Analysis::PlaneStress, steel());
    assert!(solve(&s).is_err());
    s.loops = vec![];
    assert!(solve(&s).is_err());
    s.loops = vec![rect(0.0, 0.0, 1000.0, 1000.0)];
    s.mesh_size = Some(1e-3);
    assert!(solve(&s).is_err());
    s.mesh_size = Some(-1.0);
    assert!(solve(&s).is_err());
    s.mesh_size = None;
    s.material.nu = 0.5;
    assert!(solve(&s).is_err());
    // Axisymmetric profile crossing the axis.
    let s = Study::new("axi", vec![rect(-1.0, 0.0, 1.0, 1.0)], Analysis::Axisymmetric, steel());
    assert!(solve(&s).is_err());
    // A support that selects nothing.
    let mut s = Study::new("miss", vec![rect(0.0, 0.0, 1.0, 1.0)], Analysis::PlaneStress, steel());
    s.supports.push(fix(seg([5.0, 5.0], [6.0, 6.0]), true, true));
    assert!(matches!(solve(&s), Err(FeaError::Input(_))));
}

#[test]
fn study_round_trips_as_json() {
    let mut s = Study::new("j", vec![rect(0.0, 0.0, 1.0, 1.0)], Analysis::Axisymmetric, steel());
    s.loads.push(Load::Pressure { at: seg([0.0, 0.0], [1.0, 0.0]), p: 2.0, label: "p".into() });
    let j = serde_json::to_string(&s).unwrap();
    let back: Study = serde_json::from_str(&j).unwrap();
    assert_eq!(s, back);
}

/// A load and a support on a hole's edge reach its curved boundary edges (midside nodes sit on
/// the chords, inside the circle).
#[test]
fn circle_selector_picks_curved_hole_edges() {
    let mut outer = rect(0.0, 0.0, 100.0, 40.0);
    let hole: Vec<[f64; 2]> = (0..48)
        .map(|k| {
            let t = std::f64::consts::TAU * f64::from(k) / 48.0;
            [80.0 + 6.0 * t.cos(), 20.0 + 6.0 * t.sin()]
        })
        .collect();
    outer.reverse();
    let mut s = Study::new("hole", vec![outer, hole], Analysis::PlaneStress, steel());
    s.mesh_size = Some(3.0);
    s.supports.push(fix(Selector::Circle { center: [80.0, 20.0], radius: 6.0, tol: None }, true, true));
    s.loads.push(Load::Force { at: seg([0.0, 0.0], [0.0, 40.0]), f: [0.0, 500.0], label: String::new() });
    let r = solve(&s).unwrap();
    assert!((r.summary.reactions[1] + 500.0).abs() < 1e-6);
    let mut s2 = s.clone();
    s2.supports = vec![fix(seg([0.0, 0.0], [0.0, 40.0]), true, true)];
    s2.loads = vec![Load::Force { at: Selector::Circle { center: [80.0, 20.0], radius: 6.0, tol: None }, f: [0.0, -500.0], label: String::new() }];
    let r2 = solve(&s2).unwrap();
    assert!((r2.summary.applied[1] + 500.0).abs() < 1e-9, "{:?}", r2.summary.applied);
}

/// A pin bearing: the resultant equals the pin force, and it loads only the side it bears on.
#[test]
fn pin_bearing_resultant_and_side() {
    let hole: Vec<[f64; 2]> = (0..64)
        .map(|k| {
            let t = std::f64::consts::TAU * f64::from(k) / 64.0;
            [60.0 + 20.0 * t.cos(), 100.0 + 20.0 * t.sin()]
        })
        .collect();
    let mut s = Study::new("lug", vec![rect(0.0, 0.0, 120.0, 160.0), hole], Analysis::PlaneStress, steel());
    s.thickness = 20.0;
    s.mesh_size = Some(4.0);
    s.supports.push(fix(seg([0.0, 0.0], [120.0, 0.0]), true, true));
    s.loads.push(Load::Bearing { center: [60.0, 100.0], radius: 20.0, f: [0.0, 10_000.0], label: String::new() });
    let r = solve(&s).unwrap();
    assert!(r.summary.applied[0].abs() < 1e-6 && (r.summary.applied[1] - 10_000.0).abs() < 1e-6, "{:?}", r.summary.applied);
    // Pulled up: the material above the hole is squeezed (σy < 0 at the crown), below is unloaded.
    let crown = nearest(&r, [60.0, 120.0]);
    assert!(r.stress[crown][1] < 0.0, "crown σy {}", r.stress[crown][1]);
    // Net-section peak beside the hole is tensile.
    let side = nearest(&r, [40.0, 100.0]);
    assert!(r.stress[side][1] > 0.0);
}

/// A hole that reached the mesher as a coarse polygon (split points inside the true circle) is
/// still found by a circle selector with the drawn radius.
#[test]
fn circle_selector_tolerates_a_coarse_polygon_hole() {
    let hole: Vec<[f64; 2]> = (0..24)
        .map(|k| {
            let t = std::f64::consts::TAU * f64::from(k) / 24.0;
            [60.0 + 20.0 * t.cos(), 100.0 + 20.0 * t.sin()]
        })
        .collect();
    let mut s = Study::new("coarse", vec![rect(0.0, 0.0, 120.0, 160.0), hole], Analysis::PlaneStress, steel());
    s.mesh_size = Some(1.5);
    s.supports.push(fix(seg([0.0, 0.0], [120.0, 0.0]), true, true));
    s.loads.push(Load::Bearing { center: [60.0, 100.0], radius: 20.0, f: [5000.0, 8000.0], label: String::new() });
    let r = solve(&s).unwrap();
    assert!((r.summary.applied[0] - 5000.0).abs() < 1e-6 && (r.summary.applied[1] - 8000.0).abs() < 1e-6);
}

/// A refinement window: elements about its size inside, the global size far from it, and far
/// fewer nodes than meshing everything fine.
#[test]
fn refinement_window_grades_the_mesh() {
    let mut s = Study::new("strip", vec![rect(0.0, 0.0, 100.0, 50.0)], Analysis::PlaneStress, steel());
    s.mesh_size = Some(10.0);
    s.refine = vec![crate::Refine { window: [[0.0, 0.0], [10.0, 50.0]], size: 1.0 }];
    let m = crate::mesh_profile(&s).unwrap();
    let edge = |e: &[usize; 6]| {
        let (a, b) = (m.nodes[e[0]], m.nodes[e[1]]);
        ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)).sqrt()
    };
    let (mut fine, mut coarse) = (0.0f64, 0.0f64);
    for e in &m.elements {
        let c = crate::element_centroid(&m, e);
        if c[0] < 9.0 {
            fine = fine.max(edge(e));
        } else if c[0] > 60.0 {
            coarse = coarse.max(edge(e));
        }
    }
    assert!(fine < 1.6, "inside the window: longest edge {fine}");
    assert!(coarse > 5.0, "far away the mesh is coarse: {coarse}");
    assert!(m.nodes.len() < 8_000, "{} nodes (uniformly fine would be ~20 000)", m.nodes.len());
    assert!(m.min_angle_deg > 20.0, "{}", m.min_angle_deg);
    let mut bad = s.clone();
    bad.refine[0].size = f64::NAN;
    assert!(crate::mesh_profile(&bad).is_err());
}
