#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use super::super::tet_tests::block;
use super::super::{Load3, Selector3, Study3, Support3};
use super::*;
use crate::{Hardening, Material, Stage};

const A: f64 = 50.0;
const B: f64 = 100.0;
const SY: f64 = 250.0;

fn on(f: u32) -> Selector3 {
    Selector3::Faces { faces: vec![f] }
}

/// A quarter ring a..b, 10 thick, held on its symmetry planes and in z (plane strain), bore
/// pressure p, perfectly plastic.
fn ring(p: f64, nu: f64) -> (Study3, Mesh3) {
    let (mesh, part) = block([16, 12, 1], &|q| {
        let (r, t) = (A + (B - A) * q[0], std::f64::consts::FRAC_PI_2 * q[1]);
        [r * t.cos(), r * t.sin(), 10.0 * q[2]]
    });
    let m = Material { nu, yield_strength: Some(SY), hardening: Some(Hardening::Linear { modulus: 0.0 }), ..Material::steel_mpa() };
    let mut st = Study3::of_part("ring", part, m);
    let hold = |f: u32, k: usize| Support3 { at: on(f), x: k == 0, y: k == 1, z: k == 2, normal: None, label: String::new() };
    st.supports = vec![hold(2, 1), hold(3, 0), hold(4, 2), hold(5, 2)];
    st.loads = vec![Load3::Pressure { at: on(0), p, label: "bore".into() }];
    st.nonlinear = Some(crate::Nonlinear {
        stages: vec![
            Stage { name: "load".into(), factors: vec![1.0], increments: 10, thermal: None },
            Stage { name: "unload".into(), factors: vec![0.0], increments: 4, thermal: None },
        ],
        ..Default::default()
    });
    (st, mesh)
}

/// The closed-form elastic-plastic thick cylinder (Tresca-like for ν → ½): the plastic front at
/// c for p = k(2 ln(c/a) + 1 − c²/b²), and the bore's residual hoop stress after unloading,
/// −p + 2k − p(b² + a²)/(b² − a²), with k = σy/√3.
#[test]
fn elastic_plastic_thick_cylinder_in_3d() {
    let c = 75.0;
    let k = SY / 3f64.sqrt();
    let p = k * (2.0 * (c / A).ln() + 1.0 - c * c / (B * B));
    let (st, mesh) = ring(p, 0.49);
    let stages = solve3_nonlinear_mesh(&st, mesh, None).unwrap();
    let (_, load) = &stages[0];
    let (_, unload) = &stages[1];
    let peeq = load.plastic_strain.as_ref().unwrap();
    let at_r = |r: f64| -> Vec<usize> {
        (0..load.mesh.nodes.len()).filter(|i| (load.mesh.nodes[*i][0].hypot(load.mesh.nodes[*i][1]) - r).abs() < 0.8).collect()
    };
    for (r, plastic) in [(A + 3.0, true), (c - 6.0, true), (c + 6.0, false), (B - 3.0, false)] {
        let mean = at_r(r).iter().map(|i| peeq[*i]).sum::<f64>() / at_r(r).len().max(1) as f64;
        assert_eq!(mean > 1e-6, plastic, "r {r}: plastic strain {mean}");
    }
    let expect = -p + 2.0 * k - p * (B * B + A * A) / (B * B - A * A);
    let bore: Vec<f64> = (0..unload.mesh.nodes.len())
        .filter(|i| (unload.mesh.nodes[*i][0].hypot(unload.mesh.nodes[*i][1]) - A).abs() < 1e-6)
        .map(|i| {
            let (q, s) = (unload.mesh.nodes[i], unload.stress[i]);
            let r = q[0].hypot(q[1]);
            let (cs, sn) = (q[0] / r, q[1] / r);
            s[0] * sn * sn + s[1] * cs * cs - 2.0 * s[3] * sn * cs
        })
        .collect();
    let got = bore.iter().sum::<f64>() / bore.len() as f64;
    assert!((got - expect).abs() < 0.01 * expect.abs(), "residual bore hoop {got} vs {expect}");
    assert!(load.summary.equilibrium_error < 1e-4, "{}", load.summary.equilibrium_error);
}

/// Below yield the 3D nonlinear solve is the linear one.
#[test]
fn elastic_load_matches_the_linear_solve() {
    let (mut st, mesh) = ring(50.0, 0.3);
    st.material.yield_strength = Some(1e9);
    let nl = solve3_nonlinear_mesh(&st, mesh.clone(), None).unwrap();
    let mut lin = st.clone();
    lin.material.hardening = None;
    lin.nonlinear = None;
    let r = super::super::solve3_mesh(&lin, mesh).unwrap();
    let (_, s0) = &nl[0];
    let du = s0.displacement.iter().zip(&r.displacement).map(|(a, b)| (0..3).map(|k| (a[k] - b[k]).abs()).fold(0.0, f64::max)).fold(0.0, f64::max);
    assert!(du < 1e-9 * r.summary.max_displacement.max(1e-12) * 1e3, "max difference {du}");
}

/// Two meshes as one study: the second's nodes and CAD faces numbered after the first's.
fn join(a: (Mesh3, crate::solid::Part3), b: (Mesh3, crate::solid::Part3)) -> (Mesh3, crate::solid::Part3) {
    use crate::solid::FaceKind;
    let (mut m, mut p) = a;
    let (m2, p2) = b;
    let (off, foff) = (m.nodes.len(), p.faces.len() as u32);
    m.nodes.extend(m2.nodes);
    m.tets.extend(m2.tets.iter().map(|w| w.map(|k| k + off)));
    m.faces.extend(m2.faces.into_iter().map(|mut f| {
        f.nodes.iter_mut().for_each(|k| *k += off);
        if let FaceKind::Brep { face } = f.kind {
            f.kind = FaceKind::Brep { face: face + foff };
        }
        f
    }));
    let poff = p.positions.len() as u32;
    p.positions.extend(p2.positions);
    p.triangles.extend(p2.triangles.iter().map(|t| t.map(|k| k + poff)));
    p.tri_face.extend(p2.tri_face.iter().map(|f| f + foff));
    p.faces.extend(p2.faces.into_iter().map(|mut f| {
        f.index += foff;
        f
    }));
    (m, p)
}

/// A shrink fit (plane strain): a quarter ring a..b+δ pressed into a quarter ring b..c, no load.
/// Lamé gives the interface pressure; the inner ring's bore hoop stress −2p·b²/(b²−a²) measures it.
#[test]
fn shrink_fit_in_3d() {
    let (a, b, c, d, len) = (10.0, 20.0, 40.0, 0.01, 4.0);
    let ring = |r0: f64, r1: f64, nr: usize| {
        block([nr, 16, 1], &move |q| {
            let (r, t) = (r0 + (r1 - r0) * q[0], std::f64::consts::FRAC_PI_2 * q[1]);
            [r * t.cos(), r * t.sin(), len * q[2]]
        })
    };
    let (mesh, part) = join(ring(a, b + d, 8), ring(b, c, 12));
    let mut st = Study3::of_part("shrink", part, Material::steel_mpa());
    st.mesh_size = Some(1.5);
    let hold =
        |faces: Vec<u32>, k: usize| Support3 { at: Selector3::Faces { faces }, x: k == 0, y: k == 1, z: k == 2, normal: None, label: String::new() };
    // Ring 1 faces 0..6 (r−, r+, θ=0, θ=90°, z−, z+); ring 2 faces 6..12.
    st.supports = vec![hold(vec![2, 8], 1), hold(vec![3, 9], 0), hold(vec![4, 5, 10, 11], 2)];
    st.contacts = vec![crate::solid::Contact3 { slave: on(1), master: on(6), penalty: None, label: "fit".into() }];
    let stages = solve3_nonlinear_mesh(&st, mesh, None).unwrap();
    let (_, r) = &stages[0];
    let (e, nu) = (Material::steel_mpa().e, Material::steel_mpa().nu);
    let (ep, nup) = (e / (1.0 - nu * nu), nu / (1.0 - nu));
    let exact = d / ((b / ep) * ((c * c + b * b) / (c * c - b * b) + nup) + (b / ep) * ((b * b + a * a) / (b * b - a * a) - nup));
    let hoop: Vec<f64> = (0..r.mesh.nodes.len())
        .filter(|i| (r.mesh.nodes[*i][0].hypot(r.mesh.nodes[*i][1]) - a).abs() < 1e-6)
        .map(|i| {
            let (q, s) = (r.mesh.nodes[i], r.stress[i]);
            let rr = q[0].hypot(q[1]);
            let (cs, sn) = (q[0] / rr, q[1] / rr);
            s[0] * sn * sn + s[1] * cs * cs - 2.0 * s[3] * sn * cs
        })
        .collect();
    let p = -(hoop.iter().sum::<f64>() / hoop.len() as f64) * (b * b - a * a) / (2.0 * b * b);
    assert!((p - exact).abs() < 0.01 * exact, "interface pressure {p} vs {exact}");
}
