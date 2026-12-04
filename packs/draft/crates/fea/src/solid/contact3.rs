//! Frictionless penalty contact in 3D, as in 2D: points at the Gauss points of the slave faces
//! (six-node triangles) against the master faces. A point's gap is its distance from its master
//! face along that face's outward normal; a point that has passed through (gap < 0) is pushed back
//! with pressure −k·gap. With the master point and normal held fixed for an iteration, the
//! contribution is the derivative of ½·k·gap² per area and its tangent is k·∇g·∇gᵀ (symmetric).

// Small fixed-size vector arithmetic reads best as index loops.
#![allow(clippy::needless_range_loop)]

use std::collections::HashMap;

use super::sweep::Mesh3;
use super::{Contact3, Study3, cross, dot, norm, select_faces, sub};
use crate::element::{GAUSS6, shape};
use crate::{FeaError, Result};

/// A slave Gauss point: its face's six nodes, their shape values there, and its area weight.
#[derive(Clone, Debug)]
pub(super) struct SlavePoint {
    pub nodes: [usize; 6],
    pub n: [f64; 6],
    pub w: f64,
}

/// Where a slave point meets its master: the face, the point on it (ξ, η) and its outward
/// normal there.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Pairing {
    pub face: usize,
    pub xi: f64,
    pub eta: f64,
    pub normal: [f64; 3],
}

pub(super) struct ContactSet3 {
    pub points: Vec<SlavePoint>,
    /// The master faces' six nodes.
    pub masters: Vec<[usize; 6]>,
    /// Penalty stiffness (force / length³).
    pub k: f64,
    /// How far from a master face a point may be and still pair with it.
    pub reach: f64,
}

fn at(mesh: &Mesh3, u: &[f64], k: usize) -> [f64; 3] {
    let p = mesh.nodes[k];
    [p[0] + u[3 * k], p[1] + u[3 * k + 1], p[2] + u[3 * k + 2]]
}

impl ContactSet3 {
    pub fn new(study: &Study3, mesh: &Mesh3, c: &Contact3, dtol: f64) -> Result<ContactSet3> {
        let six = |fi: usize| -> Option<[usize; 6]> {
            let f = mesh.faces.get(fi)?;
            (f.nodes.len() == 6).then(|| std::array::from_fn(|i| f.nodes[i]))
        };
        let slave_faces: Vec<[usize; 6]> = select_faces(mesh, &c.slave, dtol).into_iter().filter_map(six).collect();
        let masters: Vec<[usize; 6]> = select_faces(mesh, &c.master, dtol).into_iter().filter_map(six).collect();
        if slave_faces.is_empty() || masters.is_empty() {
            return Err(FeaError::Input(format!(
                "contact \"{}\" selects no {} faces; check its position",
                c.label,
                if slave_faces.is_empty() { "slave" } else { "master" }
            )));
        }
        let mut points = Vec::with_capacity(6 * slave_faces.len());
        for f in &slave_faces {
            for &(xi, eta, w) in &GAUSS6 {
                let (n, dx, de) = shape(xi, eta);
                let (mut ts, mut tt) = ([0.0; 3], [0.0; 3]);
                for k in 0..6 {
                    for c in 0..3 {
                        ts[c] += dx[k] * mesh.nodes[f[k]][c];
                        tt[c] += de[k] * mesh.nodes[f[k]][c];
                    }
                }
                points.push(SlavePoint { nodes: *f, n, w: 0.5 * w * norm(cross(ts, tt)) });
            }
        }
        let h = study.element_size().max(1e-12);
        let k = c.penalty.unwrap_or(100.0) * study.material.e / h;
        if !(k.is_finite() && k > 0.0) {
            return Err(FeaError::Input("the contact penalty must be a positive number".into()));
        }
        Ok(ContactSet3 { points, masters, k, reach: 1.5 * h })
    }

    /// The point on a slave point's face at displacements `u`.
    pub fn slave_at(&self, mesh: &Mesh3, u: &[f64], i: usize) -> [f64; 3] {
        let s = &self.points[i];
        let mut x = [0.0; 3];
        for k in 0..6 {
            let p = at(mesh, u, s.nodes[k]);
            for c in 0..3 {
                x[c] += s.n[k] * p[c];
            }
        }
        x
    }

    /// The master point for (ξ, η) on face `f` at displacements `u`.
    fn master_at(&self, mesh: &Mesh3, u: &[f64], f: usize, xi: f64, eta: f64) -> [f64; 3] {
        let (n, _, _) = shape(xi, eta);
        let mut x = [0.0; 3];
        for k in 0..6 {
            let p = at(mesh, u, self.masters[f][k]);
            for c in 0..3 {
                x[c] += n[k] * p[c];
            }
        }
        x
    }

    /// Each slave point's nearest master face (by its corner triangle) at `u`, or `None` when no
    /// master face is within reach.
    pub fn pair(&self, mesh: &Mesh3, u: &[f64]) -> Vec<Option<Pairing>> {
        // Bin the master faces by their corners' bounding boxes.
        let cell = self.reach.max(1e-12);
        let key = |p: [f64; 3]| p.map(|v| (v / cell).floor() as i64);
        let mut bins: HashMap<[i64; 3], Vec<usize>> = HashMap::new();
        let tri: Vec<[[f64; 3]; 3]> = self.masters.iter().map(|m| [at(mesh, u, m[0]), at(mesh, u, m[1]), at(mesh, u, m[2])]).collect();
        for (fi, t) in tri.iter().enumerate() {
            let (mut lo, mut hi) = ([i64::MAX; 3], [i64::MIN; 3]);
            for p in t {
                let k = key(*p);
                for c in 0..3 {
                    lo[c] = lo[c].min(k[c]);
                    hi[c] = hi[c].max(k[c]);
                }
            }
            for x in lo[0]..=hi[0] {
                for y in lo[1]..=hi[1] {
                    for z in lo[2]..=hi[2] {
                        bins.entry([x, y, z]).or_default().push(fi);
                    }
                }
            }
        }
        (0..self.points.len())
            .map(|i| {
                let x = self.slave_at(mesh, u, i);
                let k = key(x);
                let mut best: Option<(f64, Pairing)> = None;
                for dx in -1..=1 {
                    for dy in -1..=1 {
                        for dz in -1..=1 {
                            for &fi in bins.get(&[k[0] + dx, k[1] + dy, k[2] + dz]).map(Vec::as_slice).unwrap_or(&[]) {
                                let [a, b, c] = tri[fi];
                                let (xi, eta) = closest_bary(x, a, b, c);
                                let nrm = cross(sub(b, a), sub(c, a));
                                let ln = norm(nrm);
                                if ln <= 0.0 {
                                    continue;
                                }
                                let normal = nrm.map(|v| v / ln);
                                let q = [
                                    a[0] + xi * (b[0] - a[0]) + eta * (c[0] - a[0]),
                                    a[1] + xi * (b[1] - a[1]) + eta * (c[1] - a[1]),
                                    a[2] + xi * (b[2] - a[2]) + eta * (c[2] - a[2]),
                                ];
                                let d = norm(sub(x, q));
                                if d <= self.reach && best.as_ref().is_none_or(|(bd, _)| d < *bd) {
                                    best = Some((d, Pairing { face: fi, xi, eta, normal }));
                                }
                            }
                        }
                    }
                }
                best.map(|(_, p)| p)
            })
            .collect()
    }

    /// The gap of slave point `i` against its pairing at `u` (negative: passed through).
    pub fn gap(&self, mesh: &Mesh3, u: &[f64], i: usize, p: &Pairing) -> f64 {
        dot(sub(self.slave_at(mesh, u, i), self.master_at(mesh, u, p.face, p.xi, p.eta)), p.normal)
    }

    /// The nodes and gap gradient (dg/du for each of their three dofs) of a pairing.
    pub fn gradient(&self, i: usize, p: &Pairing) -> ([usize; 12], [f64; 36]) {
        let s = &self.points[i];
        let (m, _, _) = shape(p.xi, p.eta);
        let mut nodes = [0usize; 12];
        let mut g = [0.0; 36];
        for k in 0..6 {
            nodes[k] = s.nodes[k];
            nodes[6 + k] = self.masters[p.face][k];
            for c in 0..3 {
                g[3 * k + c] = s.n[k] * p.normal[c];
                g[3 * (6 + k) + c] = -m[k] * p.normal[c];
            }
        }
        (nodes, g)
    }
}

/// Barycentric (ξ, η) of the point of triangle a, b, c nearest `x` (ξ along b − a, η along c − a).
fn closest_bary(x: [f64; 3], a: [f64; 3], b: [f64; 3], c: [f64; 3]) -> (f64, f64) {
    let (e1, e2, d) = (sub(b, a), sub(c, a), sub(x, a));
    let (a11, a12, a22) = (dot(e1, e1), dot(e1, e2), dot(e2, e2));
    let (b1, b2) = (dot(d, e1), dot(d, e2));
    let det = a11 * a22 - a12 * a12;
    if det <= 0.0 {
        return (0.0, 0.0);
    }
    let (mut s, mut t) = ((a22 * b1 - a12 * b2) / det, (a11 * b2 - a12 * b1) / det);
    if s >= 0.0 && t >= 0.0 && s + t <= 1.0 {
        return (s, t);
    }
    // Outside: the nearest point of the three edges.
    let seg = |p: [f64; 3], q: [f64; 3]| -> f64 {
        let e = sub(q, p);
        let l = dot(e, e);
        if l > 0.0 { (dot(sub(x, p), e) / l).clamp(0.0, 1.0) } else { 0.0 }
    };
    let cands = [
        {
            let r = seg(a, b);
            (r, 0.0)
        },
        {
            let r = seg(a, c);
            (0.0, r)
        },
        {
            let r = seg(b, c);
            (1.0 - r, r)
        },
    ];
    let dist = |(s, t): (f64, f64)| {
        let q = [a[0] + s * e1[0] + t * e2[0], a[1] + s * e1[1] + t * e2[1], a[2] + s * e1[2] + t * e2[2]];
        norm(sub(x, q))
    };
    (s, t) = cands.into_iter().min_by(|p, q| dist(*p).total_cmp(&dist(*q))).unwrap_or((0.0, 0.0));
    (s, t)
}
