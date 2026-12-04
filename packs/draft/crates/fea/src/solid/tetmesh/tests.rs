#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use super::super::tet_tests::steel;
use super::super::{Load3, Part3, PartFace, Selector3, Study3, Support3, solve3_mesh};
use super::*;

/// A box's surface: two triangles per side, sides tagged 0..6 (x−, x+, y−, y+, z−, z+).
fn box_part(l: [f64; 3]) -> Part3 {
    let p = |i: u32| [if i & 1 == 1 { l[0] } else { 0.0 }, if i & 2 == 2 { l[1] } else { 0.0 }, if i & 4 == 4 { l[2] } else { 0.0 }];
    let positions: Vec<[f64; 3]> = (0..8).map(p).collect();
    // Quads counter-clockwise seen from outside.
    let quads: [([u32; 4], u32); 6] =
        [([0, 4, 6, 2], 0), ([1, 3, 7, 5], 1), ([0, 1, 5, 4], 2), ([2, 6, 7, 3], 3), ([0, 2, 3, 1], 4), ([4, 5, 7, 6], 5)];
    let mut triangles = Vec::new();
    let mut tri_face = Vec::new();
    for (q, f) in quads {
        triangles.push([q[0], q[1], q[2]]);
        triangles.push([q[0], q[2], q[3]]);
        tri_face.extend([f, f]);
    }
    Part3 {
        positions,
        triangles,
        tri_face,
        faces: (0..6).map(|i| PartFace { index: i, area: 0.0, centroid: [0.0; 3], normal: None, body: 0 }).collect(),
        volume: l[0] * l[1] * l[2],
    }
}

/// A hollow cylinder (radii a, b, length l along z) faceted with `n` sides: faces 0 bore,
/// 1 outside, 2 z = 0 end, 3 z = l end.
fn tube_part(a: f64, b: f64, l: f64, n: u32) -> Part3 {
    let mut positions = Vec::new();
    for (r, z) in [(a, 0.0), (b, 0.0), (a, l), (b, l)] {
        for i in 0..n {
            let t = std::f64::consts::TAU * f64::from(i) / f64::from(n);
            positions.push([r * t.cos(), r * t.sin(), z]);
        }
    }
    let (ia0, ib0, ia1, ib1) = (0, n, 2 * n, 3 * n);
    let mut triangles = Vec::new();
    let mut tri_face = Vec::new();
    let mut quad = |q: [u32; 4], f: u32| {
        triangles.push([q[0], q[1], q[2]]);
        triangles.push([q[0], q[2], q[3]]);
        tri_face.extend([f, f]);
    };
    for i in 0..n {
        let j = (i + 1) % n;
        quad([ib0 + i, ib0 + j, ib1 + j, ib1 + i], 1); // outside, normal outwards
        quad([ia0 + j, ia0 + i, ia1 + i, ia1 + j], 0); // bore, normal towards the axis
        quad([ia0 + i, ia0 + j, ib0 + j, ib0 + i], 2); // z = 0, normal −z
        quad([ia1 + j, ia1 + i, ib1 + i, ib1 + j], 3); // z = l, normal +z
    }
    Part3 {
        positions,
        triangles,
        tri_face,
        faces: (0..4).map(|i| PartFace { index: i, area: 0.0, centroid: [0.0; 3], normal: None, body: 0 }).collect(),
        volume: 0.0,
    }
}

fn mesh_volume(m: &Mesh3) -> f64 {
    m.tets.iter().map(|w| corner_volume(&std::array::from_fn(|i| m.nodes[w[i]]))).sum()
}

#[test]
fn a_box_meshes_exactly_with_every_face_tagged() {
    let part = box_part([40.0, 30.0, 20.0]);
    let m = mesh_part(&part, 5.0).unwrap();
    assert!((mesh_volume(&m) - 24_000.0).abs() < 1e-6, "volume {}", mesh_volume(&m));
    assert!(m.tets.iter().all(|w| corner_volume(&std::array::from_fn(|i| m.nodes[w[i]])) > 0.0), "no inverted elements");
    assert!(m.faces.iter().all(|f| matches!(f.kind, FaceKind::Brep { face } if face < 6)), "{:?}", m.warnings);
    // The faces of each side add up to its area, and point out of the box.
    let mut area = [0.0f64; 6];
    for f in &m.faces {
        let FaceKind::Brep { face } = f.kind else { continue };
        let [a, b, c] = [m.nodes[f.nodes[0]], m.nodes[f.nodes[1]], m.nodes[f.nodes[2]]];
        let n = cross(sub(b, a), sub(c, a));
        area[face as usize] += 0.5 * norm(n);
        let centre = [20.0, 15.0, 10.0];
        assert!(dot(n, sub(a, centre)) > 0.0, "outward");
    }
    for (got, want) in area.iter().zip([600.0, 600.0, 800.0, 800.0, 1200.0, 1200.0]) {
        assert!((got - want).abs() < 1e-6, "{area:?}");
    }
    assert!(!m.warnings.iter().any(|w| w.contains("could not be recovered")), "{:?}", m.warnings);
}

/// The meshed tube under bore pressure against Lamé (plane strain), loads and supports by face.
#[test]
fn a_meshed_tube_matches_lame() {
    let (a, b, p, l) = (50.0, 100.0, 100.0, 20.0);
    let part = tube_part(a, b, l, 96);
    let m = mesh_part(&part, 8.0).unwrap();
    assert!(!m.warnings.iter().any(|w| w.contains("could not be recovered")), "{:?}", m.warnings);
    let mut st = Study3::of_part("tube", part, steel());
    st.mesh_size = Some(8.0);
    st.supports = vec![
        Support3 { at: Selector3::Faces { faces: vec![2, 3] }, x: false, y: false, z: true, normal: None, label: "ends".into() },
        Support3 {
            at: Selector3::Plane { point: [0.0; 3], normal: [1.0, 0.0, 0.0], tol: None },
            x: true,
            y: false,
            z: false,
            normal: None,
            label: "x = 0".into(),
        },
        Support3 {
            at: Selector3::Plane { point: [0.0; 3], normal: [0.0, 1.0, 0.0], tol: None },
            x: false,
            y: true,
            z: false,
            normal: None,
            label: "y = 0".into(),
        },
    ];
    st.loads = vec![Load3::Pressure { at: Selector3::Faces { faces: vec![0] }, p, label: "bore".into() }];
    let r = solve3_mesh(&st, m).unwrap();
    assert!(r.summary.equilibrium_error < 1e-8, "{}", r.summary.equilibrium_error);
    let nu = 0.3;
    let ur_a = (1.0 + nu) / 200_000.0 * (p * a * a / (b * b - a * a)) * ((1.0 - 2.0 * nu) * a + b * b / a);
    let hoop_a = p * (b * b + a * a) / (b * b - a * a);
    let (mut us, mut ss) = (Vec::new(), Vec::new());
    for (q, (d, s)) in r.mesh.nodes.iter().zip(r.displacement.iter().zip(&r.stress)) {
        let rr = q[0].hypot(q[1]);
        // Bore corner nodes (on the facets' vertices), away from the ends.
        if (rr - a).abs() > 1e-9 || q[2] < 4.0 || q[2] > l - 4.0 {
            continue;
        }
        let (c, sn) = (q[0] / rr, q[1] / rr);
        us.push(d[0] * c + d[1] * sn);
        ss.push(s[0] * sn * sn + s[1] * c * c - 2.0 * s[3] * sn * c);
    }
    let mean = |v: &[f64]| v.iter().sum::<f64>() / v.len() as f64;
    assert!(!us.is_empty());
    let (ue, se) = ((mean(&us) - ur_a) / ur_a, (mean(&ss) - hoop_a) / hoop_a);
    eprintln!("tube: {} nodes, {} tets; bore u {ue:+.4}, hoop {se:+.4}; {:?}", r.summary.nodes, r.summary.elements, r.mesh.warnings);
    assert!(ue.abs() < 0.005 && se.abs() < 0.03, "bore u {ue}, hoop {se}");
}

/// Mean edge length of the tetrahedra whose centroid is within `r` of `c` (or beyond `r` with
/// `outside`).
fn edge_near(m: &Mesh3, c: [f64; 3], r: f64, outside: bool) -> f64 {
    let (mut sum, mut n) = (0.0, 0usize);
    for w in &m.tets {
        let p: [[f64; 3]; 4] = std::array::from_fn(|i| m.nodes[w[i]]);
        let g = [0, 1, 2].map(|k| p.iter().map(|q| q[k]).sum::<f64>() / 4.0);
        if (norm(sub(g, c)) <= r) == outside {
            continue;
        }
        for (a, b) in [(0, 1), (0, 2), (0, 3), (1, 2), (1, 3), (2, 3)] {
            sum += norm(sub(p[a], p[b]));
            n += 1;
        }
    }
    sum / n.max(1) as f64
}

/// A refinement zone inside a box meshes at its size and grades out to the box's; the mesh
/// stays exact (volume, tags, no inverted elements).
#[test]
fn a_refinement_zone_meshes_finer_and_grades_out() {
    let part = box_part([40.0, 20.0, 10.0]);
    let zone = Refine3 { center: [20.0, 10.0, 5.0], radius: 3.0, size: 1.25 };
    let plain = mesh_part(&part, 5.0).unwrap();
    let m = mesh_part_refined(&part, 5.0, &[zone]).unwrap();
    assert!((mesh_volume(&m) - 8000.0).abs() < 1e-6, "volume {}", mesh_volume(&m));
    assert!(m.tets.iter().all(|w| corner_volume(&std::array::from_fn(|i| m.nodes[w[i]])) > 0.0), "no inverted elements");
    assert!(m.faces.iter().all(|f| matches!(f.kind, FaceKind::Brep { face } if face < 6)), "{:?}", m.warnings);
    let (inner, far) = (edge_near(&m, zone.center, 2.0, false), edge_near(&m, zone.center, 15.0, true));
    let before = edge_near(&plain, zone.center, 6.0, false);
    eprintln!(
        "zone: {} tets (plain {}), edges in the zone {inner:.3} (plain {before:.3}), far {far:.3}; {:?}",
        m.tets.len(),
        plain.tets.len(),
        m.warnings
    );
    assert!(inner < 1.6 && inner < 0.45 * before, "finer in the zone, near its 1.25: {inner} (the plain mesh there: {before})");
    assert!(far > 3.0, "the size away from the zone: {far}");
    // Zones that are bad or would need too many nodes are refused.
    assert!(mesh_part_refined(&part, 5.0, &[Refine3 { size: 0.0, ..zone }]).is_err());
    assert!(mesh_part_refined(&part, 5.0, &[Refine3 { radius: 40.0, size: 0.05, ..zone }]).is_err());
}

/// Run a 3D solve and its mesh check, printing what the check found.
fn checked3(st: &Study3) -> crate::solid::Results3 {
    let mut r = crate::solid::solve3(st).unwrap();
    crate::convergence::check3(st, &mut r);
    let c = &r.summary.convergence;
    eprintln!("{}: {:?} {}", st.name, c.status, c.reason);
    for p in &c.points {
        eprintln!("  {} {}: {:?} sizes {:?} slope {:.3} floor {:?} -> {:?}", p.label, p.place(), p.values, p.sizes, p.slope, p.facet_floor, p.status);
    }
    r
}

/// A block clamped at one end and pulled down at the other: the stress at the clamped edge
/// grows with every refinement (singular), while the bending peak away from it converges and
/// is the one the part is judged by.
#[test]
fn a_clamped_block_edge_is_singular_and_the_bending_peak_governs() {
    use crate::convergence::Status;
    let mut st = Study3::of_part("block", box_part([60.0, 10.0, 10.0]), steel());
    st.mesh_size = Some(3.0);
    st.supports = vec![Support3 { at: Selector3::Faces { faces: vec![0] }, x: true, y: true, z: true, normal: None, label: "clamped".into() }];
    st.loads = vec![Load3::Force { at: Selector3::Faces { faces: vec![1] }, f: [0.0, -1000.0, 0.0], label: "end".into() }];
    let r = checked3(&st);
    let c = &r.summary.convergence;
    assert_eq!(c.points.first().map(|p| p.status), Some(Status::Singular), "{:?}", c.points);
    assert_eq!(c.governing, Some(1), "{}", c.reason);
    assert_ne!(c.status, Status::Singular, "{}", c.reason);
    assert!(r.summary.safety_factor.is_some());
}

/// A tube under bore pressure whose bore is drawn as facets (24 or 96 sides): refined past
/// them, each crease would grow like an edge. The check stops at half a facet's width and does
/// not call the smooth bore singular.
#[test]
fn a_faceted_bore_is_not_singular() {
    use crate::convergence::Status;
    for n in [24u32, 96] {
        let mut st = Study3::of_part(format!("tube {n}"), tube_part(50.0, 100.0, 20.0, n), steel());
        st.mesh_size = Some(8.0);
        st.supports = vec![
            Support3 { at: Selector3::Faces { faces: vec![2, 3] }, x: false, y: false, z: true, normal: None, label: "ends".into() },
            Support3 {
                at: Selector3::Plane { point: [0.0; 3], normal: [1.0, 0.0, 0.0], tol: None },
                x: true,
                y: false,
                z: false,
                normal: None,
                label: "x = 0".into(),
            },
            Support3 {
                at: Selector3::Plane { point: [0.0; 3], normal: [0.0, 1.0, 0.0], tol: None },
                x: false,
                y: true,
                z: false,
                normal: None,
                label: "y = 0".into(),
            },
        ];
        st.loads = vec![Load3::Pressure { at: Selector3::Faces { faces: vec![0] }, p: 100.0, label: "bore".into() }];
        let r = checked3(&st);
        let c = &r.summary.convergence;
        assert_ne!(c.status, Status::Singular, "{n} sides: {}", c.reason);
        let width = 2.0 * 50.0 * (std::f64::consts::PI / f64::from(n)).sin();
        match c.governing_point() {
            // Refined down to half a facet's width.
            Some(g) => assert!(g.facet_floor.is_some_and(|f| (f - width / 2.0).abs() < 1e-6), "{n} sides: {:?} vs {}", g.facet_floor, width / 2.0),
            // Half a facet is no finer than the mesh already is: nothing to refine, and it says so.
            None => assert!(c.status == Status::NotChecked && c.reason.contains("facets"), "{n} sides: {}", c.reason),
        }
        assert_eq!(c.governing_point().is_some(), n == 96, "{n} sides: {}", c.reason);
    }
}
