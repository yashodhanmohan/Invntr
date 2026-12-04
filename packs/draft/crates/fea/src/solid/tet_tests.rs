//! The quadratic tetrahedron against closed forms, on structured meshes: a mapped block of
//! cells, each split into six tetrahedra about its diagonal (Freudenthal), midside nodes placed
//! on the mapped geometry. The block's six sides are B-rep faces 0..6 (x−, x+, y−, y+, z−, z+ in
//! the parameter space), so supports and loads pick them as an imported part's faces.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::needless_range_loop)]

use std::collections::HashMap;

use super::sweep::{Face, FaceKind, Mesh3};
use super::tet::{EDGES, FACES, corner_volume};
use super::{Load3, Part3, PartFace, Selector3, Study3, Support3, solve3_mesh};
use crate::Material;

pub(crate) fn steel() -> Material {
    Material { e: 200_000.0, nu: 0.3, yield_strength: Some(250.0), ..Material::steel_mpa() }
}

/// A structured T10 mesh of `n` cells over the unit parameter cube, mapped by `map`.
pub(crate) fn block(n: [usize; 3], map: &dyn Fn([f64; 3]) -> [f64; 3]) -> (Mesh3, Part3) {
    let idx = |i: usize, j: usize, k: usize| (k * (n[1] + 1) + j) * (n[0] + 1) + i;
    let param = |i: usize, j: usize, k: usize| [i as f64 / n[0] as f64, j as f64 / n[1] as f64, k as f64 / n[2] as f64];
    let mut params = Vec::new();
    for k in 0..=n[2] {
        for j in 0..=n[1] {
            for i in 0..=n[0] {
                params.push(param(i, j, k));
            }
        }
    }
    let mut nodes: Vec<[f64; 3]> = params.iter().map(|p| map(*p)).collect();
    let mut mids: HashMap<(usize, usize), usize> = HashMap::new();
    let mut tets = Vec::new();
    let perms = [[0, 1, 2], [0, 2, 1], [1, 0, 2], [1, 2, 0], [2, 0, 1], [2, 1, 0]];
    for k in 0..n[2] {
        for j in 0..n[1] {
            for i in 0..n[0] {
                for p in perms {
                    let mut c = [i, j, k];
                    let mut corners = vec![idx(c[0], c[1], c[2])];
                    for ax in p {
                        c[ax] += 1;
                        corners.push(idx(c[0], c[1], c[2]));
                    }
                    let mut t = [corners[0], corners[1], corners[2], corners[3]];
                    let xyz: [[f64; 3]; 10] = std::array::from_fn(|q| nodes[t[q.min(3)]]);
                    if corner_volume(&xyz) < 0.0 {
                        t.swap(1, 2);
                    }
                    let mut w = [0usize; 10];
                    w[..4].copy_from_slice(&t);
                    for (e, (a, b)) in EDGES.iter().enumerate() {
                        let (ga, gb) = (t[*a].min(t[*b]), t[*a].max(t[*b]));
                        let id = *mids.entry((ga, gb)).or_insert_with(|| {
                            let (pa, pb) = (params[ga], params[gb]);
                            nodes.push(map([0.5 * (pa[0] + pb[0]), 0.5 * (pa[1] + pb[1]), 0.5 * (pa[2] + pb[2])]));
                            nodes.len() - 1
                        });
                        w[4 + e] = id;
                    }
                    tets.push(w);
                }
            }
        }
    }
    // Boundary faces: those on one side of the parameter cube.
    let side_of = |g: usize| -> Vec<u32> {
        let p = params[g];
        let mut s = Vec::new();
        for ax in 0..3 {
            if p[ax] == 0.0 {
                s.push(2 * ax as u32);
            }
            if p[ax] == 1.0 {
                s.push(2 * ax as u32 + 1);
            }
        }
        s
    };
    let mut faces = Vec::new();
    for w in &tets {
        for f in FACES {
            let sides: Vec<Vec<u32>> = (0..3).map(|q| side_of(w[f[q]])).collect();
            if let Some(s) = sides[0].iter().find(|s| sides[1].contains(s) && sides[2].contains(s)) {
                faces.push(Face { nodes: f.iter().map(|q| w[*q]).collect(), kind: FaceKind::Brep { face: *s }, sign: 1.0 });
            }
        }
    }
    let part = Part3 {
        positions: nodes.clone(),
        triangles: faces.iter().map(|f| [f.nodes[0] as u32, f.nodes[1] as u32, f.nodes[2] as u32]).collect(),
        tri_face: faces
            .iter()
            .map(|f| match f.kind {
                FaceKind::Brep { face } => face,
                _ => 0,
            })
            .collect(),
        faces: (0..6).map(|i| PartFace { index: i, area: 0.0, centroid: [0.0; 3], normal: None, body: 0 }).collect(),
        volume: 0.0,
    };
    (Mesh3 { nodes, tets, faces, ..Default::default() }, part)
}

fn on(faces: &[u32]) -> Selector3 {
    Selector3::Faces { faces: faces.to_vec() }
}

fn roller(face: u32, axis: usize) -> Support3 {
    Support3 { at: on(&[face]), x: axis == 0, y: axis == 1, z: axis == 2, normal: None, label: String::new() }
}

/// Uniform tension: every node's stress is the applied traction, the displacement linear.
#[test]
fn t10_patch_test() {
    // Distorted, curved elements inside; the six sides stay flat.
    let (mesh, part) = block([3, 3, 3], &|p| {
        let bump = |a: f64| a * (1.0 - a);
        [10.0 * p[0] + 3.0 * bump(p[0]) * p[1], 10.0 * p[1] + 3.0 * bump(p[1]) * p[2], 10.0 * p[2] + 3.0 * bump(p[2]) * p[0]]
    });
    let mut st = Study3::of_part("patch", part, steel());
    st.supports = vec![roller(0, 0), roller(2, 1), roller(4, 2)];
    st.loads = vec![Load3::Traction { at: on(&[1]), t: [100.0, 0.0, 0.0], label: "pull".into() }];
    let r = solve3_mesh(&st, mesh).unwrap();
    for s in &r.stress {
        assert!((s[0] - 100.0).abs() < 1e-6 && s[1].abs() < 1e-6 && s[2].abs() < 1e-6 && s[3].abs() < 1e-6, "{s:?}");
    }
    assert!(r.summary.equilibrium_error < 1e-9);
    let tip = r.mesh.nodes.iter().zip(&r.displacement).find(|(p, _)| (p[0] - 10.0).abs() < 1e-9).unwrap().1;
    assert!((tip[0] - 100.0 * 10.0 / 200_000.0).abs() < 1e-9, "{tip:?}");
}

/// A 100 × 10 × 10 cantilever under a tip shear: Euler–Bernoulli plus shear deflection.
#[test]
fn t10_cantilever_tip_deflection() {
    let (mesh, part) = block([20, 2, 2], &|p| [100.0 * p[0], 10.0 * p[1], 10.0 * p[2]]);
    let mut st = Study3::of_part("cantilever", part, steel());
    st.supports = vec![Support3 { at: on(&[0]), x: true, y: true, z: true, normal: None, label: "wall".into() }];
    st.loads = vec![Load3::Force { at: on(&[1]), f: [0.0, -1000.0, 0.0], label: "tip".into() }];
    let r = solve3_mesh(&st, mesh).unwrap();
    let (e, nu, l, i, a) = (200_000.0, 0.3, 100.0f64, 10.0f64.powi(4) / 12.0, 100.0);
    let g = e / (2.0 * (1.0 + nu));
    let expect = 1000.0 * l.powi(3) / (3.0 * e * i) + 1000.0 * l / (5.0 / 6.0 * g * a);
    let tip: Vec<f64> = r.mesh.nodes.iter().zip(&r.displacement).filter(|(p, _)| (p[0] - 100.0).abs() < 1e-9).map(|(_, d)| -d[1]).collect();
    let mean = tip.iter().sum::<f64>() / tip.len() as f64;
    assert!((mean - expect).abs() < 0.02 * expect, "tip {mean} vs {expect}");
    assert!(r.summary.equilibrium_error < 1e-9);
}

/// A quarter of a thick ring under bore pressure, held in z (plane strain): Lamé.
#[test]
fn t10_thick_cylinder_lame() {
    let (a, b, p) = (50.0, 100.0, 100.0);
    let (mesh, part) = block([8, 12, 1], &|q| {
        let (r, t) = (a + (b - a) * q[0], std::f64::consts::FRAC_PI_2 * q[1]);
        [r * t.cos(), r * t.sin(), 10.0 * q[2]]
    });
    let mut st = Study3::of_part("ring", part, steel());
    // θ = 0 is the y = 0 plane (hold y), θ = 90° the x = 0 plane (hold x); both ends held in z.
    st.supports = vec![roller(2, 1), roller(3, 0), roller(4, 2), roller(5, 2)];
    st.loads = vec![Load3::Pressure { at: on(&[0]), p, label: "bore".into() }];
    let r = solve3_mesh(&st, mesh).unwrap();
    let nu = 0.3;
    let hoop_a = p * (b * b + a * a) / (b * b - a * a);
    let ur_a = (1.0 + nu) / 200_000.0 * (p * a * a / (b * b - a * a)) * ((1.0 - 2.0 * nu) * a + b * b / a);
    let mut worst_s: f64 = 0.0;
    let mut worst_u: f64 = 0.0;
    for (q, (d, s)) in r.mesh.nodes.iter().zip(r.displacement.iter().zip(&r.stress)) {
        let rr = q[0].hypot(q[1]);
        if (rr - a).abs() > 1e-6 {
            continue;
        }
        let (c, sn) = (q[0] / rr, q[1] / rr);
        let ur = d[0] * c + d[1] * sn;
        let hoop = s[0] * sn * sn + s[1] * c * c - 2.0 * s[3] * sn * c;
        worst_u = worst_u.max((ur - ur_a).abs() / ur_a);
        worst_s = worst_s.max((hoop - hoop_a).abs() / hoop_a);
    }
    assert!(worst_u < 0.002, "bore displacement off by {worst_u}");
    assert!(worst_s < 0.01, "bore hoop stress off by {worst_s}");
}

/// Supports along a slanted direction: a block turned 30° about z, held only normal to three of
/// its faces and pulled along its own axis, carries exactly the applied stress, in both the
/// linear and the elastic-plastic solver.
#[test]
fn normal_supports_on_a_turned_block() {
    let (c, s) = (30f64.to_radians().cos(), 30f64.to_radians().sin());
    let (mesh, part) = block([3, 2, 2], &|p| {
        let (x, y, z) = (10.0 * p[0], 6.0 * p[1], 4.0 * p[2]);
        [c * x - s * y, s * x + c * y, z]
    });
    let normal = |f: u32, n: [f64; 3]| Support3 { at: on(&[f]), x: false, y: false, z: false, normal: Some(n), label: String::new() };
    let mut st = Study3::of_part("turned", part, steel());
    st.supports = vec![normal(0, [c, s, 0.0]), normal(2, [-s, c, 0.0]), normal(4, [0.0, 0.0, 1.0])];
    st.loads = vec![Load3::Traction { at: on(&[1]), t: [100.0 * c, 100.0 * s, 0.0], label: "pull".into() }];
    let check = |r: &super::Results3| {
        for q in &r.stress {
            // Stress along the block's own axes.
            let sxx = q[0] * c * c + q[1] * s * s + 2.0 * q[3] * s * c;
            let syy = q[0] * s * s + q[1] * c * c - 2.0 * q[3] * s * c;
            assert!((sxx - 100.0).abs() < 1e-2 && syy.abs() < 1e-2 && q[2].abs() < 1e-2, "{q:?}");
        }
        assert!(r.summary.equilibrium_error < 1e-6, "{}", r.summary.equilibrium_error);
    };
    check(&solve3_mesh(&st, mesh.clone()).unwrap());
    let mut plastic = st.clone();
    plastic.material.yield_strength = Some(1e9);
    plastic.material.hardening = Some(crate::Hardening::Linear { modulus: 0.0 });
    let stages = super::solve3_nonlinear_mesh(&plastic, mesh, None).unwrap();
    check(&stages[0].1);
}
