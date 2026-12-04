//! 3D benchmarks: closed-form solutions and cross-checks against the 2D solver.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use super::{Load3, Selector3, Study3, Support3, Sweep, solve3};
use crate::{Analysis, Load, Material, Selector, Study, Support, solve};

fn steel() -> Material {
    Material::steel_mpa()
}

fn rect(x0: f64, y0: f64, x1: f64, y1: f64) -> Vec<[f64; 2]> {
    vec![[x0, y0], [x1, y0], [x1, y1], [x0, y1]]
}

fn seg(a: [f64; 2], b: [f64; 2]) -> Selector {
    Selector::Segment { a, b, tol: None }
}

fn prof(a: [f64; 2], b: [f64; 2]) -> Selector3 {
    Selector3::Profile { at: seg(a, b) }
}

fn fix(at: Selector3, x: bool, y: bool, z: bool) -> Support3 {
    Support3 { at, x, y, z, normal: None, label: String::new() }
}

fn nearest(r: &super::Results3, p: [f64; 3]) -> usize {
    let d = |q: &[f64; 3]| super::norm(super::sub(*q, p));
    (0..r.mesh.nodes.len()).min_by(|a, b| d(&r.mesh.nodes[*a]).total_cmp(&d(&r.mesh.nodes[*b]))).unwrap()
}

/// Uniform tension along Z through an extruded block: σzz exact everywhere.
#[test]
fn patch_test_3d() {
    let mut s = Study3::new("patch", vec![rect(0.0, 0.0, 10.0, 10.0)], steel(), Sweep::Extrude { depth: 10.0, layers: 3 });
    s.mesh_size = Some(3.0);
    s.supports.push(fix(Selector3::Start, false, false, true));
    s.supports.push(fix(prof([0.0, 0.0], [0.0, 10.0]), true, false, false));
    s.supports.push(fix(prof([0.0, 0.0], [10.0, 0.0]), false, true, false));
    s.loads.push(Load3::Traction { at: Selector3::End, t: [0.0, 0.0, 100.0], label: "pull".into() });
    let r = solve3(&s).unwrap();
    for st in &r.stress {
        assert!((st[2] - 100.0).abs() < 1e-6, "σzz {}", st[2]);
        for c in [0, 1, 3, 4, 5] {
            assert!(st[c].abs() < 1e-6, "component {c}: {}", st[c]);
        }
    }
    let top = nearest(&r, [5.0, 5.0, 10.0]);
    assert!((r.displacement[top][2] - 100.0 * 10.0 / 200_000.0).abs() < 1e-9);
    // Poisson contraction: ux at x = 10 is −ν σ L / E.
    let side = nearest(&r, [10.0, 5.0, 5.0]);
    assert!((r.displacement[side][0] + 0.3 * 100.0 * 10.0 / 200_000.0).abs() < 1e-9);
    assert!(r.summary.equilibrium_error < 1e-9, "{:?}", r.summary);
}

/// A thin plate cantilever extruded from the 2D profile agrees with the 2D plane-stress solve
/// and with beam theory.
#[test]
fn extruded_cantilever_matches_2d_and_beam_theory() {
    let (l, h, t, p) = (100.0, 10.0, 2.0, 100.0);
    let mut s3 = Study3::new("cantilever", vec![rect(0.0, 0.0, l, h)], steel(), Sweep::Extrude { depth: t, layers: 1 });
    s3.mesh_size = Some(2.0);
    s3.supports.push(fix(prof([0.0, 0.0], [0.0, h]), true, true, true));
    s3.loads.push(Load3::Force { at: prof([l, 0.0], [l, h]), f: [0.0, -p, 0.0], label: String::new() });
    let r3 = solve3(&s3).unwrap();
    let tip3 = -r3.displacement[nearest(&r3, [l, h / 2.0, t / 2.0])][1];

    let mut s2 = Study::new("cantilever", vec![rect(0.0, 0.0, l, h)], Analysis::PlaneStress, steel());
    s2.thickness = t;
    s2.mesh_size = Some(2.0);
    s2.supports.push(Support { at: seg([0.0, 0.0], [0.0, h]), x: true, y: true, label: String::new() });
    s2.loads.push(Load::Force { at: seg([l, 0.0], [l, h]), f: [0.0, -p], label: String::new() });
    let r2 = solve(&s2).unwrap();
    let tip2 = -r2.displacement[r2.mesh.nodes.iter().position(|q| (q[0] - l).abs() < 1e-9 && (q[1] - h / 2.0).abs() < 1e-9).unwrap()][1];

    let (e, nu) = (200_000.0, 0.3);
    let i_ = t * h.powi(3) / 12.0;
    let exact = p * l.powi(3) / (3.0 * e * i_) + p * l / (5.0 / 6.0 * e / (2.0 * (1.0 + nu)) * h * t);
    eprintln!("cantilever 3D {tip3:.6}  2D {tip2:.6}  beam {exact:.6}  nodes {}", r3.summary.nodes);
    assert!((tip3 - tip2).abs() / tip2 < 0.01, "3D {tip3} vs 2D {tip2}");
    assert!((tip3 - exact).abs() / exact < 0.03, "3D {tip3} vs beam {exact}");
    assert!(r3.summary.equilibrium_error < 1e-9);
}

/// A 90° sector of a thick cylinder under internal pressure, revolved from the r–z profile, against
/// Lamé and the 2D axisymmetric solve.
#[test]
fn revolved_sector_matches_lame_and_axisymmetric() {
    let (ri, ro, len, p) = (50.0, 100.0, 20.0, 10.0);
    let mut s = Study3::new("lame", vec![rect(ri, 0.0, ro, len)], steel(), Sweep::Revolve { angle: 90.0, segments: 8 });
    s.mesh_size = Some(5.0);
    // Symmetry: θ = 0 is the plane z = 0, θ = 90° the plane x = 0; ends restrained axially.
    s.supports.push(fix(Selector3::Start, false, false, true));
    s.supports.push(fix(Selector3::End, true, false, false));
    s.supports.push(fix(prof([ri, 0.0], [ro, 0.0]), false, true, false));
    s.supports.push(fix(prof([ri, len], [ro, len]), false, true, false));
    s.loads.push(Load3::Pressure { at: prof([ri, 0.0], [ri, len]), p, label: "bore".into() });
    let r = solve3(&s).unwrap();
    let hoop = |rr: f64| p * ri * ri / (ro * ro - ri * ri) * (1.0 + ro * ro / (rr * rr));
    let radial = |rr: f64| p * ri * ri / (ro * ro - ri * ri) * (1.0 - ro * ro / (rr * rr));
    let th = 45f64.to_radians();
    for rr in [ri, 75.0, ro] {
        let i = nearest(&r, [rr * th.cos(), len / 2.0, rr * th.sin()]);
        let st = r.stress[i];
        let q = r.mesh.nodes[i];
        let (c, sn) = (q[0] / q[0].hypot(q[2]), q[2] / q[0].hypot(q[2]));
        // σθθ = eθᵀσeθ with eθ = (−sin, 0, cos); σrr with er = (cos, 0, sin).
        let s_tt = st[0] * sn * sn + st[2] * c * c - 2.0 * st[5] * sn * c;
        let s_rr = st[0] * c * c + st[2] * sn * sn + 2.0 * st[5] * sn * c;
        let rq = q[0].hypot(q[2]);
        eprintln!("lame3d r={rq:.2}: hoop {s_tt:.4} exact {:.4}  radial {s_rr:.4} exact {:.4}", hoop(rq), radial(rq));
        assert!((s_tt - hoop(rq)).abs() / hoop(rq) < 0.02, "hoop at r={rq}");
        assert!((s_rr - radial(rq)).abs() < 0.02 * p, "radial at r={rq}");
    }
    // The bore's radial displacement against the axisymmetric 2D solve of the same section.
    let mut s2 = Study::new("lame", vec![rect(ri, 0.0, ro, len)], Analysis::Axisymmetric, steel());
    s2.mesh_size = Some(5.0);
    s2.supports.push(Support { at: seg([ri, 0.0], [ro, 0.0]), x: false, y: true, label: String::new() });
    s2.supports.push(Support { at: seg([ri, len], [ro, len]), x: false, y: true, label: String::new() });
    s2.loads.push(Load::Pressure { at: seg([ri, 0.0], [ri, len]), p, label: String::new() });
    let r2 = solve(&s2).unwrap();
    let i2 = r2.mesh.nodes.iter().position(|q| (q[0] - ri).abs() < 1e-9 && (q[1] - len / 2.0).abs() < 1e-9).unwrap();
    let i3 = nearest(&r, [ri * th.cos(), len / 2.0, ri * th.sin()]);
    let ur3 = r.displacement[i3][0] * th.cos() + r.displacement[i3][2] * th.sin();
    eprintln!("bore ur: 3D {ur3:.6e}  axi {:.6e}", r2.displacement[i2][0]);
    assert!((ur3 - r2.displacement[i2][0]).abs() / r2.displacement[i2][0] < 0.01);
}

/// A full ring merges its seam and stays balanced; hoop stress matches Lamé all the way round.
#[test]
fn full_ring_under_pressure() {
    let (ri, ro, len, p) = (50.0, 60.0, 10.0, 5.0);
    let mut s = Study3::new("ring", vec![rect(ri, 0.0, ro, len)], steel(), Sweep::Revolve { angle: 360.0, segments: 16 });
    s.mesh_size = Some(2.5);
    // Rigid-body motion: fix Y on the bottom face; fix X and Z at two points on it.
    s.supports.push(fix(prof([ri, 0.0], [ro, 0.0]), false, true, false));
    s.supports.push(fix(Selector3::Box { min: [ri - 1.0, -1.0, -1.0], max: [ro + 1.0, 1.0, 1.0] }, false, false, true));
    s.supports.push(fix(Selector3::Box { min: [-1.0, -1.0, ri - 1.0], max: [1.0, 1.0, ro + 1.0] }, true, false, false));
    s.loads.push(Load3::Pressure { at: prof([ri, 0.0], [ri, len]), p, label: String::new() });
    let r = solve3(&s).unwrap();
    assert!(r.mesh.closed);
    assert_eq!(r.summary.nodes, r.mesh.profile.nodes.len() * 32, "the seam's nodes are shared");
    let hoop = p * ri * ri / (ro * ro - ri * ri) * (1.0 + ro * ro / (ri * ri));
    for deg in [10.0f64, 100.0, 200.0, 350.0] {
        let th = deg.to_radians();
        let i = nearest(&r, [ri * th.cos(), len / 2.0, ri * th.sin()]);
        let (st, q) = (r.stress[i], r.mesh.nodes[i]);
        let rq = q[0].hypot(q[2]);
        let (c, sn) = (q[0] / rq, q[2] / rq);
        let s_tt = st[0] * sn * sn + st[2] * c * c - 2.0 * st[5] * sn * c;
        assert!((s_tt - hoop).abs() / hoop < 0.03, "hoop at {deg}°: {s_tt} vs {hoop}");
    }
    assert!(r.summary.equilibrium_error < 1e-6 || r.summary.applied.iter().all(|a| a.abs() < 1e-6));
}

/// An extruded quarter plate with a hole: the same concentration as the 2D plane-stress solve.
#[test]
fn extruded_plate_with_hole() {
    let (w, a) = (100.0, 10.0);
    let mut lp = vec![[a, 0.0], [w, 0.0], [w, w], [0.0, w], [0.0, a]];
    for k in 1..48 {
        let t = std::f64::consts::FRAC_PI_2 * (1.0 - f64::from(k) / 48.0);
        lp.push([a * t.cos(), a * t.sin()]);
    }
    let mut s = Study3::new("kirsch", vec![lp], steel(), Sweep::Extrude { depth: 2.0, layers: 1 });
    s.mesh_size = Some(2.0);
    s.supports.push(fix(prof([0.0, a], [0.0, w]), true, false, false));
    s.supports.push(fix(prof([a, 0.0], [w, 0.0]), false, true, false));
    s.supports.push(fix(Selector3::Start, false, false, true));
    s.loads.push(Load3::Traction { at: prof([w, 0.0], [w, w]), t: [1.0, 0.0, 0.0], label: String::new() });
    let r = solve3(&s).unwrap();
    let kt = r.stress[nearest(&r, [0.0, a, 1.0])][0];
    eprintln!("kirsch3d Kt {kt:.4} nodes {}", r.summary.nodes);
    assert!(kt > 2.9 && kt < 3.25, "Kt {kt}");
}

#[test]
fn hostile_3d_input() {
    let base = || Study3::new("h", vec![rect(0.0, 0.0, 1.0, 1.0)], steel(), Sweep::Extrude { depth: 1.0, layers: 1 });
    let mut s = base();
    s.sweep = Sweep::Extrude { depth: 0.0, layers: 1 };
    assert!(solve3(&s).is_err());
    s.sweep = Sweep::Extrude { depth: 1.0, layers: 0 };
    assert!(solve3(&s).is_err());
    s.sweep = Sweep::Extrude { depth: f64::NAN, layers: 1 };
    assert!(solve3(&s).is_err());
    s.sweep = Sweep::Revolve { angle: 400.0, segments: 4 };
    assert!(solve3(&s).is_err());
    // A revolved profile touching the axis.
    let mut s = Study3::new("axis", vec![rect(0.0, 0.0, 1.0, 1.0)], steel(), Sweep::Revolve { angle: 90.0, segments: 4 });
    s.supports.push(fix(Selector3::Start, true, true, true));
    assert!(solve3(&s).is_err());
    // Too many nodes.
    let mut s = base();
    s.mesh_size = Some(0.01);
    s.sweep = Sweep::Extrude { depth: 1.0, layers: 2000 };
    assert!(solve3(&s).is_err());
    // No supports; a load that selects nothing.
    let mut s = base();
    s.loads.push(Load3::Pressure { at: Selector3::End, p: 1.0, label: String::new() });
    assert!(solve3(&s).is_err());
    s.supports.push(fix(Selector3::Start, true, true, true));
    s.loads.push(Load3::Pressure { at: Selector3::Box { min: [5.0, 5.0, 5.0], max: [6.0, 6.0, 6.0] }, p: 1.0, label: String::new() });
    assert!(solve3(&s).is_err());
    // A degenerate plane normal.
    let mut s = base();
    s.supports.push(fix(Selector3::Plane { point: [0.0; 3], normal: [0.0; 3], tol: None }, true, true, true));
    assert!(solve3(&s).is_err());
}

#[test]
fn study3_round_trips_as_json() {
    let mut s = Study3::new("j", vec![rect(1.0, 0.0, 2.0, 1.0)], steel(), Sweep::Revolve { angle: 180.0, segments: 6 });
    s.supports.push(fix(Selector3::Cylinder { point: [0.0; 3], axis: [0.0, 1.0, 0.0], radius: 1.0, tol: None }, true, true, true));
    s.loads.push(Load3::Body { a: [0.0, -9810.0, 0.0], density: 7.85e-9, label: "g".into() });
    let j = serde_json::to_string(&s).unwrap();
    assert_eq!(serde_json::from_str::<Study3>(&j).unwrap(), s);
}

/// Size and time sweep (run with `--ignored --nocapture`): a perforated plate, extruded.
#[test]
#[ignore]
fn scaling_sweep() {
    for (h, layers) in [(4.0, 4), (3.0, 6)] {
        let mut loops = vec![rect(0.0, 0.0, 120.0, 120.0)];
        for i in 0..3 {
            for j in 0..3 {
                let (cx, cy) = (20.0 + 40.0 * f64::from(i), 20.0 + 40.0 * f64::from(j));
                loops.push(
                    (0..32)
                        .map(|k| {
                            let t = std::f64::consts::TAU * f64::from(k) / 32.0;
                            [cx + 10.0 * t.cos(), cy + 10.0 * t.sin()]
                        })
                        .collect(),
                );
            }
        }
        let mut s = Study3::new("plate", loops, steel(), Sweep::Extrude { depth: 30.0, layers });
        s.mesh_size = Some(h);
        s.supports.push(fix(Selector3::Start, true, true, true));
        s.loads.push(Load3::Pressure { at: Selector3::End, p: 1.0, label: String::new() });
        let t0 = std::time::Instant::now();
        match solve3(&s) {
            Ok(r) => eprintln!(
                "h {h} layers {layers}: {} nodes, {} dofs, {} entries, factor {}, {:.2} s",
                r.summary.nodes,
                r.summary.dofs,
                r.summary.matrix_entries,
                r.summary.factor_entries,
                t0.elapsed().as_secs_f64()
            ),
            Err(e) => eprintln!("h {h}: {e}"),
        }
    }
}
