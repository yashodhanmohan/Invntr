//! Incremental 3D Delaunay tetrahedralization (Bowyer–Watson) with exact predicates.
//!
//! Points go in one at a time inside a large enclosing tetrahedron (vertices 0–3). Each insertion
//! finds the tetrahedron holding the point by a visibility walk, grows the cavity of tetrahedra
//! whose circumsphere strictly holds it, and joins the cavity's boundary to the point. Orientation
//! and in-sphere tests are Shewchuk's adaptive exact predicates (the `robust` crate), so
//! coplanar and cospherical inputs (grids, flat faces) never produce a flat or inverted
//! tetrahedron: a boundary face the point is not strictly in front of pulls its neighbour into
//! the cavity.
//!
//! Every live tetrahedron is positively oriented in Shewchuk's sense (`orient3d > 0`).

use std::collections::HashMap;

use crate::{FeaError, Result};

const NONE: u32 = u32::MAX;

/// The enclosing tetrahedron's vertices are 0..4; inserted points follow.
pub const SUPER: u32 = 4;

pub struct Delaunay {
    pub pts: Vec<[f64; 3]>,
    tets: Vec<[u32; 4]>,
    /// Neighbour across the face opposite each vertex.
    nbr: Vec<[u32; 4]>,
    alive: Vec<bool>,
    free: Vec<u32>,
    last: u32,
    /// Scratch: cavity membership stamps.
    stamp: Vec<u32>,
    round: u32,
}

fn c3(p: [f64; 3]) -> robust::Coord3D<f64> {
    robust::Coord3D { x: p[0], y: p[1], z: p[2] }
}

fn orient(a: [f64; 3], b: [f64; 3], c: [f64; 3], d: [f64; 3]) -> f64 {
    robust::orient3d(c3(a), c3(b), c3(c), c3(d))
}

impl Delaunay {
    /// An empty triangulation whose enclosing tetrahedron holds the box `lo`–`hi` with room.
    pub fn new(lo: [f64; 3], hi: [f64; 3]) -> Result<Delaunay> {
        let c = [0.5 * (lo[0] + hi[0]), 0.5 * (lo[1] + hi[1]), 0.5 * (lo[2] + hi[2])];
        let d = ((hi[0] - lo[0]).powi(2) + (hi[1] - lo[1]).powi(2) + (hi[2] - lo[2]).powi(2)).sqrt().max(1e-9);
        if !(d.is_finite() && c.iter().all(|v| v.is_finite())) {
            return Err(FeaError::Mesh("the points are not finite".into()));
        }
        let r = 50.0 * d;
        let mut pts =
            vec![[c[0] + r, c[1] + r, c[2] + r], [c[0] - r, c[1] - r, c[2] + r], [c[0] - r, c[1] + r, c[2] - r], [c[0] + r, c[1] - r, c[2] - r]];
        if orient(pts[0], pts[1], pts[2], pts[3]) < 0.0 {
            pts.swap(1, 2);
        }
        Ok(Delaunay { pts, tets: vec![[0, 1, 2, 3]], nbr: vec![[NONE; 4]], alive: vec![true], free: Vec::new(), last: 0, stamp: vec![0], round: 0 })
    }

    fn p(&self, i: u32) -> [f64; 3] {
        self.pts[i as usize]
    }

    /// The tetrahedron with vertex `k` of `t` replaced by `q`, oriented as `t` is.
    fn with(&self, t: u32, k: usize, q: [f64; 3]) -> f64 {
        let v = self.tets[t as usize];
        let mut x = [self.p(v[0]), self.p(v[1]), self.p(v[2]), self.p(v[3])];
        x[k] = q;
        orient(x[0], x[1], x[2], x[3])
    }

    fn insphere(&self, t: u32, q: [f64; 3]) -> f64 {
        let v = self.tets[t as usize];
        robust::insphere(c3(self.p(v[0])), c3(self.p(v[1])), c3(self.p(v[2])), c3(self.p(v[3])), c3(q))
    }

    /// A live tetrahedron holding `q` (inside or on its boundary).
    fn locate(&self, q: [f64; 3]) -> Option<u32> {
        let mut t = if self.alive.get(self.last as usize).copied().unwrap_or(false) { self.last } else { self.alive.iter().position(|a| *a)? as u32 };
        let mut turn = 0usize;
        for _ in 0..(4 * self.tets.len() + 64) {
            let mut moved = false;
            for s in 0..4 {
                let k = (s + turn) % 4;
                if self.with(t, k, q) < 0.0 {
                    let n = self.nbr[t as usize][k];
                    if n == NONE {
                        return None;
                    }
                    t = n;
                    moved = true;
                    break;
                }
            }
            if !moved {
                return Some(t);
            }
            turn = turn.wrapping_add(1);
        }
        // The walk went round in circles: look everywhere.
        (0..self.tets.len() as u32).find(|t| self.alive[*t as usize] && (0..4).all(|k| self.with(*t, k, q) >= 0.0))
    }

    fn new_tet(&mut self, v: [u32; 4]) -> u32 {
        if let Some(t) = self.free.pop() {
            self.tets[t as usize] = v;
            self.nbr[t as usize] = [NONE; 4];
            self.alive[t as usize] = true;
            self.stamp[t as usize] = 0;
            t
        } else {
            self.tets.push(v);
            self.nbr.push([NONE; 4]);
            self.alive.push(true);
            self.stamp.push(0);
            (self.tets.len() - 1) as u32
        }
    }

    /// Insert a point; returns its vertex index (an existing one when it coincides with it).
    pub fn insert(&mut self, q: [f64; 3]) -> Result<u32> {
        if !q.iter().all(|v| v.is_finite()) {
            return Err(FeaError::Mesh("a mesh point is not finite".into()));
        }
        let t0 = self.locate(q).ok_or_else(|| FeaError::Mesh("a point lies outside the enclosing tetrahedron".into()))?;
        if let Some(&v) = self.tets[t0 as usize].iter().find(|&&v| self.p(v) == q) {
            return Ok(v);
        }
        self.round = self.round.wrapping_add(1).max(1);
        let round = self.round;
        let mut cavity = vec![t0];
        self.stamp[t0 as usize] = round;
        let mut i = 0;
        while i < cavity.len() {
            let t = cavity[i];
            i += 1;
            for k in 0..4 {
                let n = self.nbr[t as usize][k];
                if n != NONE && self.stamp[n as usize] != round && self.insphere(n, q) > 0.0 {
                    self.stamp[n as usize] = round;
                    cavity.push(n);
                }
            }
        }
        // Make the cavity star-shaped from q: a boundary face q is not strictly in front of
        // would make a flat or inverted tetrahedron, so its outer neighbour joins the cavity.
        let pid = self.pts.len() as u32;
        let boundary = loop {
            let mut boundary = Vec::new();
            let mut grow = Vec::new();
            for &t in &cavity {
                for k in 0..4 {
                    let n = self.nbr[t as usize][k];
                    if n != NONE && self.stamp[n as usize] == round {
                        continue;
                    }
                    if self.with(t, k, q) > 0.0 {
                        boundary.push((t, k));
                    } else if n == NONE {
                        return Err(FeaError::Mesh("a point lies on the enclosing tetrahedron".into()));
                    } else {
                        grow.push(n);
                    }
                }
            }
            if grow.is_empty() {
                break boundary;
            }
            for n in grow {
                if self.stamp[n as usize] != round {
                    self.stamp[n as usize] = round;
                    cavity.push(n);
                }
            }
        };
        self.pts.push(q);
        // Join the boundary to q.
        let mut made = Vec::with_capacity(boundary.len());
        let mut edges: HashMap<(u32, u32), (u32, usize)> = HashMap::with_capacity(3 * boundary.len());
        for &(t, k) in &boundary {
            let mut v = self.tets[t as usize];
            let outer = self.nbr[t as usize][k];
            v[k] = pid;
            made.push((v, k, outer, t));
        }
        for &t in &cavity {
            self.alive[t as usize] = false;
        }
        let mut ids = Vec::with_capacity(made.len());
        for (v, k, outer, old) in &made {
            let nt = self.new_tet(*v);
            self.nbr[nt as usize][*k] = *outer;
            if *outer != NONE
                && let Some(j) = self.nbr[*outer as usize].iter().position(|x| x == old)
            {
                self.nbr[*outer as usize][j] = nt;
            }
            ids.push(nt);
        }
        for (idx, (v, k, _, _)) in made.iter().enumerate() {
            let nt = ids[idx];
            for j in 0..4 {
                if j == *k {
                    continue;
                }
                // The face opposite j holds q and the two boundary-face vertices other than j.
                let mut e = [NONE; 2];
                let mut m = 0;
                for (s, x) in v.iter().enumerate() {
                    if s != j && s != *k {
                        e[m.min(1)] = *x;
                        m += 1;
                    }
                }
                let key = (e[0].min(e[1]), e[0].max(e[1]));
                if let Some((other, oj)) = edges.remove(&key) {
                    self.nbr[nt as usize][j] = other;
                    self.nbr[other as usize][oj] = nt;
                } else {
                    edges.insert(key, (nt, j));
                }
            }
        }
        // Freed only now, so this insertion's new tetrahedra never reuse a cavity slot.
        self.free.extend(cavity.iter().copied());
        self.last = ids.first().copied().unwrap_or(self.last);
        Ok(pid)
    }

    /// The live tetrahedra, enclosing ones included.
    pub fn tets(&self) -> impl Iterator<Item = (u32, [u32; 4])> + '_ {
        self.tets.iter().enumerate().filter(|(i, _)| self.alive[*i]).map(|(i, t)| (i as u32, *t))
    }

    /// The neighbour of tetrahedron `t` across the face opposite its vertex `k`.
    pub fn neighbour(&self, t: u32, k: usize) -> Option<u32> {
        self.nbr.get(t as usize).and_then(|n| n.get(k)).copied().filter(|n| *n != NONE)
    }

    pub fn tet(&self, t: u32) -> [u32; 4] {
        self.tets[t as usize]
    }
}

/// Points sorted along a Morton (Z-order) curve: insertion walks stay short.
pub fn morton_order(pts: &[[f64; 3]]) -> Vec<usize> {
    let (mut lo, mut hi) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
    for p in pts {
        for k in 0..3 {
            lo[k] = lo[k].min(p[k]);
            hi[k] = hi[k].max(p[k]);
        }
    }
    let spread = |v: u64| {
        let mut x = v & 0x1f_ffff;
        x = (x | (x << 32)) & 0x1f_0000_0000_ffff;
        x = (x | (x << 16)) & 0x1f_0000_ff00_00ff;
        x = (x | (x << 8)) & 0x100f_00f0_0f00_f00f;
        x = (x | (x << 4)) & 0x10c3_0c30_c30c_30c3;
        (x | (x << 2)) & 0x1249_2492_4924_9249
    };
    let key = |p: &[f64; 3]| {
        let q = |k: usize| (((p[k] - lo[k]) / (hi[k] - lo[k]).max(1e-300)).clamp(0.0, 1.0) * 2_097_151.0) as u64;
        spread(q(0)) | (spread(q(1)) << 1) | (spread(q(2)) << 2)
    };
    let mut idx: Vec<usize> = (0..pts.len()).collect();
    idx.sort_by_cached_key(|i| key(&pts[*i]));
    idx
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
    use super::*;

    fn volume_of(d: &Delaunay) -> f64 {
        d.tets()
            .filter(|(_, t)| t.iter().all(|v| *v >= SUPER))
            .map(|(_, t)| {
                let o = orient(d.p(t[0]), d.p(t[1]), d.p(t[2]), d.p(t[3]));
                assert!(o > 0.0, "a flat or inverted tetrahedron");
                o / 6.0
            })
            .sum()
    }

    fn check_neighbours(d: &Delaunay) {
        for (t, v) in d.tets() {
            for k in 0..4 {
                if let Some(n) = d.neighbour(t, k) {
                    let face: Vec<u32> = (0..4).filter(|j| *j != k).map(|j| v[j]).collect();
                    let nv = d.tet(n);
                    assert!(face.iter().all(|f| nv.contains(f)), "neighbours share their face");
                    assert!(d.nbr[n as usize].contains(&t), "neighbour links both ways");
                }
            }
        }
    }

    #[test]
    fn a_grid_of_cospherical_points_fills_its_cube() {
        // 6 × 6 × 6 grid: every cell's eight corners are cospherical.
        let mut d = Delaunay::new([0.0; 3], [5.0; 3]).unwrap();
        let mut pts = Vec::new();
        for i in 0..6 {
            for j in 0..6 {
                for k in 0..6 {
                    pts.push([f64::from(i), f64::from(j), f64::from(k)]);
                }
            }
        }
        for i in morton_order(&pts) {
            d.insert(pts[i]).unwrap();
        }
        check_neighbours(&d);
        assert!((volume_of(&d) - 125.0).abs() < 1e-9, "{}", volume_of(&d));
    }

    #[test]
    fn random_points_are_delaunay() {
        let mut s = 12345u64;
        let mut rnd = || {
            s ^= s << 13;
            s ^= s >> 7;
            s ^= s << 17;
            (s >> 11) as f64 / (1u64 << 53) as f64
        };
        let pts: Vec<[f64; 3]> = (0..400).map(|_| [rnd(), rnd(), rnd()]).collect();
        let mut d = Delaunay::new([0.0; 3], [1.0; 3]).unwrap();
        for i in morton_order(&pts) {
            d.insert(pts[i]).unwrap();
        }
        check_neighbours(&d);
        // Empty spheres: no input point strictly inside any tetrahedron's circumsphere.
        for (t, v) in d.tets() {
            if v.iter().any(|x| *x < SUPER) {
                continue;
            }
            for p in &pts {
                assert!(d.insphere(t, *p) <= 0.0);
            }
        }
        // Duplicates come back as the same vertex.
        let again = d.insert(pts[7]).unwrap();
        assert_eq!(d.p(again), pts[7]);
    }
}
