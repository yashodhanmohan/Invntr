//! Meshing an imported part into quadratic tetrahedra.
//!
//! 1. **Surface to size.** The part's closed, face-tagged surface is refined by longest-edge
//!    bisection until no edge is longer than the element size `h` (new points sit on the facet,
//!    within the import's chord tolerance of the true surface).
//! 2. **Interior points.** A lattice of spacing `h`, slightly jittered so it is not cospherical,
//!    keeps the points inside the surface and at least `h/2` from it.
//! 3. **Delaunay** ([`super::delaunay`]) of surface and interior points with exact predicates.
//! 4. **Surface recovery.** Every surface triangle must be a face of the tetrahedralization; a
//!    missing one has its longest edge split (on the surface and in the tetrahedralization) until
//!    all are present.
//! 5. **Carving.** Tetrahedra reachable from the enclosing tetrahedron without crossing the
//!    surface are outside; the rest are the part.
//! 6. **T10.** Midside nodes at the edge midpoints; boundary faces keep their B-rep face.
//!
//! The mesh's quality (smallest dihedral angle, slivers) is reported as warnings.

use std::collections::{BinaryHeap, HashMap};

use super::delaunay::{Delaunay, SUPER, morton_order};
use super::sweep::{Face, FaceKind, Mesh3};
use super::tet::{EDGES, FACES, corner_volume};
use super::{MAX_NODES_3D, Part3, Refine3, cross, dot, norm, sub};
use crate::{FeaError, Result};

/// Rounds of surface recovery before giving up.
const RECOVERY_ROUNDS: usize = 12;

/// A closed triangle surface being refined.
struct Surface {
    pts: Vec<[f64; 3]>,
    tris: Vec<[u32; 3]>,
    tags: Vec<u32>,
    /// Triangles on each undirected edge.
    edges: HashMap<(u32, u32), Vec<usize>>,
    /// Target edge length at each point (after [`Surface::refine`]).
    target: Vec<f64>,
}

fn key(a: u32, b: u32) -> (u32, u32) {
    (a.min(b), a.max(b))
}

fn tri_key(t: [u32; 3]) -> [u32; 3] {
    let mut k = t;
    k.sort_unstable();
    k
}

impl Surface {
    fn new(part: &Part3) -> Surface {
        let mut s = Surface { pts: part.positions.clone(), tris: Vec::new(), tags: Vec::new(), edges: HashMap::new(), target: Vec::new() };
        for (t, tag) in part.triangles.iter().zip(&part.tri_face) {
            s.add(*t, *tag);
        }
        s
    }
    fn add(&mut self, t: [u32; 3], tag: u32) -> usize {
        let i = self.tris.len();
        self.tris.push(t);
        self.tags.push(tag);
        for e in 0..3 {
            self.edges.entry(key(t[e], t[(e + 1) % 3])).or_default().push(i);
        }
        i
    }
    fn len(&self, a: u32, b: u32) -> f64 {
        norm(sub(self.pts[a as usize], self.pts[b as usize]))
    }
    /// Split edge a–b at its midpoint (both triangles on it); returns the new point's index and
    /// the edges it made.
    fn split(&mut self, a: u32, b: u32) -> Option<(u32, Vec<(u32, u32)>, Vec<(u32, u32)>)> {
        let on = self.edges.remove(&key(a, b))?;
        let (pa, pb) = (self.pts[a as usize], self.pts[b as usize]);
        let m = self.pts.len() as u32;
        self.pts.push([0.5 * (pa[0] + pb[0]), 0.5 * (pa[1] + pb[1]), 0.5 * (pa[2] + pb[2])]);
        let mut made = Vec::new();
        let mut link = Vec::new();
        for ti in on {
            let t = self.tris[ti];
            let tag = self.tags[ti];
            // Rotate so the split edge is t[0]→t[1].
            let r = (0..3).find(|e| key(t[*e], t[(e + 1) % 3]) == key(a, b))?;
            let (x, y, o) = (t[r], t[(r + 1) % 3], t[(r + 2) % 3]);
            // Unhook the old triangle from its other two edges.
            for (p, q) in [(y, o), (o, x)] {
                if let Some(v) = self.edges.get_mut(&key(p, q)) {
                    v.retain(|k| *k != ti);
                }
            }
            // Reuse its slot for the first half.
            self.tris[ti] = [x, m, o];
            for (p, q) in [(x, m), (m, o), (o, x)] {
                self.edges.entry(key(p, q)).or_default().push(ti);
            }
            self.add([m, y, o], tag);
            made.extend([key(x, m), key(m, y), key(m, o)]);
            link.extend([key(y, o), key(o, x)]);
        }
        Some((m, made, link))
    }
    /// Flip edges inside a face until every one is locally Delaunay (the angles facing it sum to
    /// at most 180°). A 3D Delaunay tetrahedralization holds a flat face's 2D Delaunay
    /// triangulation, so a surface triangulated this way comes back as tetrahedron faces. Only
    /// edges between coplanar triangles of one CAD face are flipped: face boundaries, creases and
    /// facet edges stay.
    fn make_delaunay(&mut self) {
        let stack: Vec<(u32, u32)> = self.edges.keys().copied().collect();
        self.flip_from(stack);
    }

    /// Lawson flips starting from `stack`, spreading to the edges each flip changes.
    fn flip_from(&mut self, mut stack: Vec<(u32, u32)>) {
        let mut budget = 20 * stack.len() + 1000;
        while let Some((a, b)) = stack.pop() {
            if budget == 0 {
                break;
            }
            budget -= 1;
            let Some(on) = self.edges.get(&(a, b)) else { continue };
            let [t1, t2] = on.as_slice() else { continue };
            let (t1, t2) = (*t1, *t2);
            if self.tags[t1] != self.tags[t2] {
                continue;
            }
            // t1 = (x, y, c) along x→y; t2 holds y→x and d.
            let tri = self.tris[t1];
            let Some(r) = (0..3).find(|e| key(tri[*e], tri[(e + 1) % 3]) == (a, b)) else { continue };
            let (x, y, c) = (tri[r], tri[(r + 1) % 3], tri[(r + 2) % 3]);
            let Some(&d) = self.tris[t2].iter().find(|v| **v != x && **v != y) else { continue };
            if c == d || self.edges.contains_key(&key(c, d)) {
                continue;
            }
            let p = |i: u32| self.pts[i as usize];
            let n1 = cross(sub(p(y), p(x)), sub(p(c), p(x)));
            let n2 = cross(sub(p(x), p(y)), sub(p(d), p(y)));
            // Only within a flat region: a flip across a crease (even a facet edge of a curved
            // face) would change the shape.
            if dot(n1, n2) < (1.0 - 1e-9) * norm(n1) * norm(n2) {
                continue;
            }
            let angle = |o: u32, u: u32, v: u32| {
                let (e, f) = (sub(p(u), p(o)), sub(p(v), p(o)));
                (dot(e, f) / (norm(e) * norm(f)).max(1e-300)).clamp(-1.0, 1.0).acos()
            };
            if angle(c, x, y) + angle(d, x, y) <= std::f64::consts::PI * (1.0 + 1e-9) {
                continue;
            }
            // The new pair must not fold over: both keep the old normal's side.
            let (m1, m2) = (cross(sub(p(x), p(c)), sub(p(d), p(c))), cross(sub(p(d), p(c)), sub(p(y), p(c))));
            if dot(m1, n1) <= 0.0 || dot(m2, n1) <= 0.0 {
                continue;
            }
            for (t, old) in [(t1, self.tris[t1]), (t2, self.tris[t2])] {
                for e in 0..3 {
                    if let Some(v) = self.edges.get_mut(&key(old[e], old[(e + 1) % 3])) {
                        v.retain(|k| *k != t);
                    }
                }
            }
            self.edges.remove(&(a, b));
            self.tris[t1] = [c, x, d];
            self.tris[t2] = [c, d, y];
            for t in [t1, t2] {
                let v = self.tris[t];
                for e in 0..3 {
                    self.edges.entry(key(v[e], v[(e + 1) % 3])).or_default().push(t);
                }
            }
            stack.extend([key(c, x), key(x, d), key(d, y), key(y, c)]);
        }
    }

    /// A target edge length at every point: its finest original facet edge (never below h/20),
    /// growing by half the distance away from it, never above `h`. Thin facets next to fine ones
    /// would make sliver tetrahedra, so the surface grades down to its finest facets instead.
    fn size_field(&self, h: f64) -> Vec<f64> {
        let mut t = vec![h; self.pts.len()];
        for &(a, b) in self.edges.keys() {
            let l = (1.5 * self.len(a, b)).clamp(h / 20.0, h);
            t[a as usize] = t[a as usize].min(l);
            t[b as usize] = t[b as usize].min(l);
        }
        let mut nbrs: Vec<Vec<u32>> = vec![Vec::new(); self.pts.len()];
        for &(a, b) in self.edges.keys() {
            nbrs[a as usize].push(b);
            nbrs[b as usize].push(a);
        }
        let mut queue: std::collections::VecDeque<u32> = (0..self.pts.len() as u32).collect();
        let mut budget = 50 * self.pts.len() + 100;
        while let Some(u) = queue.pop_front() {
            if budget == 0 {
                break;
            }
            budget -= 1;
            for &v in &nbrs[u as usize] {
                let via = t[u as usize] + 0.5 * self.len(u, v);
                if via < t[v as usize] {
                    t[v as usize] = via;
                    queue.push_back(v);
                }
            }
        }
        t
    }
    /// Bisect longest edges first until none is longer than the size field says (made finer
    /// by the refinement `zones`).
    fn refine(&mut self, h: f64, zones: &[Refine3], max_tris: usize) -> Result<()> {
        #[derive(PartialEq)]
        struct E(f64, u32, u32);
        impl Eq for E {}
        impl PartialOrd for E {
            fn partial_cmp(&self, o: &Self) -> Option<std::cmp::Ordering> {
                Some(self.cmp(o))
            }
        }
        impl Ord for E {
            fn cmp(&self, o: &Self) -> std::cmp::Ordering {
                self.0.total_cmp(&o.0).then(self.1.cmp(&o.1)).then(self.2.cmp(&o.2))
            }
        }
        let mut target = self.size_field(h);
        for (t, p) in target.iter_mut().zip(&self.pts) {
            *t = zones.iter().map(|z| z.size_at(*p)).fold(*t, f64::min);
        }
        let too_long = |s: &Surface, t: &[f64], a: u32, b: u32| s.len(a, b) > 0.5 * (t[a as usize] + t[b as usize]);
        // Flips can make an edge the queue never saw: sweep again until none is too long.
        for _ in 0..8 {
            let mut heap: BinaryHeap<E> =
                self.edges.keys().filter(|(a, b)| too_long(self, &target, *a, *b)).map(|&(a, b)| E(self.len(a, b), a, b)).collect();
            if heap.is_empty() {
                break;
            }
            while let Some(E(_, a, b)) = heap.pop() {
                if !self.edges.contains_key(&(a, b)) || !too_long(self, &target, a, b) {
                    continue;
                }
                let Some((m, made, link)) = self.split(a, b) else { continue };
                target.push(0.5 * (target[a as usize] + target[b as usize]));
                debug_assert_eq!(target.len(), m as usize + 1);
                // Keep the surface Delaunay: flip the edges facing the new point.
                self.flip_from(link);
                if self.tris.len() > max_tris {
                    return Err(FeaError::Mesh(format!("the surface needs more than {max_tris} triangles at this element size; use a larger one")));
                }
                for (p, q) in made {
                    if self.edges.contains_key(&(p, q)) && too_long(self, &target, p, q) {
                        heap.push(E(self.len(p, q), p, q));
                    }
                }
            }
        }
        self.target = target;
        Ok(())
    }
}

impl Surface {
    /// Area-weighted unit outward normal at each point (zero where the faces around cancel).
    fn vertex_normals(&self) -> Vec<[f64; 3]> {
        let mut n = vec![[0.0; 3]; self.pts.len()];
        for t in &self.tris {
            let [a, b, c] = t.map(|v| self.pts[v as usize]);
            let f = cross(sub(b, a), sub(c, a));
            for v in t {
                for k in 0..3 {
                    n[*v as usize][k] += f[k];
                }
            }
        }
        n.iter()
            .map(|v| {
                let l = norm(*v);
                if l > 0.0 { v.map(|x| x / l) } else { [0.0; 3] }
            })
            .collect()
    }
}

/// Points in uniform cells, for spacing checks.
struct PointHash {
    cell: f64,
    map: HashMap<[i64; 3], Vec<[f64; 3]>>,
}

impl PointHash {
    fn new(cell: f64) -> PointHash {
        PointHash { cell, map: HashMap::new() }
    }
    fn cell_of(&self, p: [f64; 3]) -> [i64; 3] {
        p.map(|x| (x / self.cell).floor() as i64)
    }
    fn add(&mut self, p: [f64; 3]) {
        let c = self.cell_of(p);
        self.map.entry(c).or_default().push(p);
    }
    fn near(&self, p: [f64; 3], r: f64) -> bool {
        let c = self.cell_of(p);
        let reach = (r / self.cell).ceil() as i64;
        for x in -reach..=reach {
            for y in -reach..=reach {
                for z in -reach..=reach {
                    if let Some(v) = self.map.get(&[c[0] + x, c[1] + y, c[2] + z])
                        && v.iter().any(|q| norm(sub(*q, p)) < r)
                    {
                        return true;
                    }
                }
            }
        }
        false
    }
}

/// Uniform bins of triangles, for distance and inside queries.
struct Bins {
    lo: [f64; 3],
    cell: f64,
    n: [usize; 3],
    bins: HashMap<[usize; 3], Vec<usize>>,
}

impl Bins {
    fn new(s: &Surface, cell: f64) -> Bins {
        let (mut lo, mut hi) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
        for p in &s.pts {
            for k in 0..3 {
                lo[k] = lo[k].min(p[k]);
                hi[k] = hi[k].max(p[k]);
            }
        }
        let n = [0, 1, 2].map(|k| (((hi[k] - lo[k]) / cell).ceil() as usize).clamp(1, 4096));
        let mut b = Bins { lo, cell, n, bins: HashMap::new() };
        for (i, t) in s.tris.iter().enumerate() {
            let ps = t.map(|v| s.pts[v as usize]);
            let (mut a, mut z) = ([usize::MAX; 3], [0; 3]);
            for p in ps {
                let c = b.cell_of(p);
                for k in 0..3 {
                    a[k] = a[k].min(c[k]);
                    z[k] = z[k].max(c[k]);
                }
            }
            for x in a[0]..=z[0] {
                for y in a[1]..=z[1] {
                    for w in a[2]..=z[2] {
                        b.bins.entry([x, y, w]).or_default().push(i);
                    }
                }
            }
        }
        b
    }
    fn cell_of(&self, p: [f64; 3]) -> [usize; 3] {
        [0, 1, 2].map(|k| (((p[k] - self.lo[k]) / self.cell).floor().max(0.0) as usize).min(self.n[k] - 1))
    }
    /// Whether a triangle lies within `r` of `p`.
    fn near(&self, s: &Surface, p: [f64; 3], r: f64) -> bool {
        let c = self.cell_of(p);
        let reach = (r / self.cell).ceil() as usize;
        for x in c[0].saturating_sub(reach)..=(c[0] + reach).min(self.n[0] - 1) {
            for y in c[1].saturating_sub(reach)..=(c[1] + reach).min(self.n[1] - 1) {
                for z in c[2].saturating_sub(reach)..=(c[2] + reach).min(self.n[2] - 1) {
                    for &t in self.bins.get(&[x, y, z]).map(Vec::as_slice).unwrap_or(&[]) {
                        let [a, b, cc] = s.tris[t].map(|v| s.pts[v as usize]);
                        if norm(sub(p, closest_on_triangle(p, a, b, cc))) < r {
                            return true;
                        }
                    }
                }
            }
        }
        false
    }
    /// Whether `p` is inside the closed surface: crossings of the ray towards +x.
    fn inside(&self, s: &Surface, p: [f64; 3]) -> bool {
        let c = self.cell_of(p);
        let mut seen = std::collections::HashSet::new();
        let mut crossings = 0;
        for x in c[0]..self.n[0] {
            for &t in self.bins.get(&[x, c[1], c[2]]).map(Vec::as_slice).unwrap_or(&[]) {
                if !seen.insert(t) {
                    continue;
                }
                let [a, b, cc] = s.tris[t].map(|v| s.pts[v as usize]);
                if ray_x_hits(p, a, b, cc) {
                    crossings += 1;
                }
            }
        }
        crossings % 2 == 1
    }
}

/// Whether the ray from `p` along +x crosses triangle a, b, c (half-open edge rule).
fn ray_x_hits(p: [f64; 3], a: [f64; 3], b: [f64; 3], c: [f64; 3]) -> bool {
    // Barycentric coordinates of (p.y, p.z) in the triangle's projection on the yz plane.
    let d = (b[1] - a[1]) * (c[2] - a[2]) - (c[1] - a[1]) * (b[2] - a[2]);
    if d == 0.0 {
        return false;
    }
    let u = ((p[1] - a[1]) * (c[2] - a[2]) - (c[1] - a[1]) * (p[2] - a[2])) / d;
    let v = ((b[1] - a[1]) * (p[2] - a[2]) - (p[1] - a[1]) * (b[2] - a[2])) / d;
    if u < 0.0 || v < 0.0 || u + v >= 1.0 {
        return false;
    }
    let x = a[0] + u * (b[0] - a[0]) + v * (c[0] - a[0]);
    x > p[0]
}

/// The point of triangle a, b, c nearest `p` (Ericson, Real-Time Collision Detection 5.1.5).
fn closest_on_triangle(p: [f64; 3], a: [f64; 3], b: [f64; 3], c: [f64; 3]) -> [f64; 3] {
    let (ab, ac, ap) = (sub(b, a), sub(c, a), sub(p, a));
    let lerp = |o: [f64; 3], d: [f64; 3], t: f64| [o[0] + t * d[0], o[1] + t * d[1], o[2] + t * d[2]];
    let (d1, d2) = (dot(ab, ap), dot(ac, ap));
    if d1 <= 0.0 && d2 <= 0.0 {
        return a;
    }
    let bp = sub(p, b);
    let (d3, d4) = (dot(ab, bp), dot(ac, bp));
    if d3 >= 0.0 && d4 <= d3 {
        return b;
    }
    let vc = d1 * d4 - d3 * d2;
    if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
        return lerp(a, ab, d1 / (d1 - d3));
    }
    let cp = sub(p, c);
    let (d5, d6) = (dot(ab, cp), dot(ac, cp));
    if d6 >= 0.0 && d5 <= d6 {
        return c;
    }
    let vb = d5 * d2 - d1 * d6;
    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
        return lerp(a, ac, d2 / (d2 - d6));
    }
    let va = d3 * d6 - d5 * d4;
    if va <= 0.0 && (d4 - d3) >= 0.0 && (d5 - d6) >= 0.0 {
        return lerp(b, sub(c, b), (d4 - d3) / ((d4 - d3) + (d5 - d6)));
    }
    let den = 1.0 / (va + vb + vc);
    let (v, w) = (vb * den, vc * den);
    [a[0] + ab[0] * v + ac[0] * w, a[1] + ab[1] * v + ac[1] * w, a[2] + ab[2] * v + ac[2] * w]
}

/// A deterministic jitter in [−1, 1] from a lattice index.
fn jitter(i: i64, j: i64, k: i64, axis: u64) -> f64 {
    let mut x = (i as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15)
        ^ (j as u64).wrapping_mul(0xc2b2_ae3d_27d4_eb4f)
        ^ (k as u64).wrapping_mul(0x1656_67b1_9e37_79f9)
        ^ axis;
    x ^= x >> 33;
    x = x.wrapping_mul(0xff51_afd7_ed55_8ccd);
    x ^= x >> 33;
    (x >> 11) as f64 / (1u64 << 52) as f64 - 1.0
}

/// The smallest dihedral angle of a tetrahedron (degrees).
pub fn min_dihedral(p: [[f64; 3]; 4]) -> f64 {
    let mut least = 180.0f64;
    for (i, j) in [(0, 1), (0, 2), (0, 3), (1, 2), (1, 3), (2, 3)] {
        // The edge between the faces opposite i and j joins the other two vertices.
        let (k, l) = match (0..4).filter(|v| *v != i && *v != j).collect::<Vec<_>>().as_slice() {
            [k, l] => (*k, *l),
            _ => continue,
        };
        let e = sub(p[l], p[k]);
        let ni = cross(e, sub(p[i], p[k]));
        let nj = cross(e, sub(p[j], p[k]));
        let (a, b) = (norm(ni), norm(nj));
        if a <= 0.0 || b <= 0.0 {
            return 0.0;
        }
        least = least.min((dot(ni, nj) / (a * b)).clamp(-1.0, 1.0).acos().to_degrees());
    }
    least
}

/// Mesh a part at element size `h`. A mesh with an element too flat for floating point (rare:
/// near-coplanar points the exact predicates still tell apart) is made again with the size
/// nudged, which moves the inner points.
pub fn mesh_part(part: &Part3, h: f64) -> Result<Mesh3> {
    mesh_part_refined(part, h, &[])
}

/// [`mesh_part`] with finer elements in the refinement `zones`.
pub fn mesh_part_refined(part: &Part3, h: f64, zones: &[Refine3]) -> Result<Mesh3> {
    check_size(part, h)?;
    check_zones(part, h, zones)?;
    let mut last = None;
    for scale in [1.0, 0.973, 1.029, 0.951] {
        match mesh_once(part, h * scale, zones) {
            Err(FeaError::Mesh(m)) if m.starts_with(FLAT) => last = Some(m),
            r => return r,
        }
    }
    Err(FeaError::Mesh(last.unwrap_or_else(|| FLAT.into())))
}

const FLAT: &str = "an element is too flat to compute";

fn mesh_once(part: &Part3, h: f64, zones: &[Refine3]) -> Result<Mesh3> {
    let mut s = Surface::new(part);
    s.refine(h, zones, 4 * MAX_NODES_3D)?;
    s.make_delaunay();
    let bins = Bins::new(&s, h);
    let (mut lo, mut hi) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
    for p in &s.pts {
        for k in 0..3 {
            lo[k] = lo[k].min(p[k]);
            hi[k] = hi[k].max(p[k]);
        }
    }
    let interior = interior_points(&s, &bins, h, zones, lo, hi);
    // Delaunay of surface and interior points.
    let mut d = Delaunay::new(lo, hi)?;
    let nsurf = s.pts.len();
    let all: Vec<[f64; 3]> = s.pts.iter().chain(interior.iter()).copied().collect();
    let mut id = vec![0u32; all.len()];
    for i in morton_order(&all) {
        id[i] = d.insert(all[i])?;
    }
    let mut surf_id: Vec<u32> = id[..nsurf].to_vec();
    let missing = recover(&mut s, &mut d, &mut surf_id, h)?;
    let mut warnings = Vec::new();
    let inside = carve(&d, &s, &surf_id, &bins, missing, &mut warnings);
    if inside.is_empty() {
        return Err(FeaError::Mesh("meshing produced no elements".into()));
    }
    // Tags of the surface triangles, by their Delaunay vertices.
    let mut tag_of: HashMap<[u32; 3], u32> = s.tris.iter().zip(&s.tags).map(|(t, g)| (tri_key(t.map(|v| surf_id[v as usize])), *g)).collect();
    let (inside, peeled) = peel_slivers(&d, inside, &mut tag_of);
    if peeled > 0 {
        warnings.push(format!("{peeled} flat tetrahedra lying on the surface were removed"));
    }
    let surface: std::collections::HashSet<u32> = surf_id.iter().copied().collect();
    // Surface points inside one flat CAD face may slide in its plane: (point, plane normal).
    let mut faces_at: HashMap<u32, (std::collections::HashSet<u32>, Vec<[f64; 3]>)> = HashMap::new();
    for (t, tag) in s.tris.iter().zip(&s.tags) {
        let v = t.map(|k| surf_id[k as usize]);
        let p = v.map(|k| d.pts[k as usize]);
        let n = cross(sub(p[1], p[0]), sub(p[2], p[0]));
        let l = norm(n);
        for k in v {
            let e = faces_at.entry(k).or_default();
            e.0.insert(*tag);
            if l > 0.0 {
                e.1.push(n.map(|x| x / l));
            }
        }
    }
    let slide: HashMap<u32, [f64; 3]> = faces_at
        .into_iter()
        .filter_map(|(k, (tags, ns))| {
            let n0 = *ns.first()?;
            (tags.len() == 1 && ns.iter().all(|n| dot(*n, n0).abs() > 1.0 - 1e-9)).then_some((k, n0))
        })
        .collect();
    let mut pos = d.pts.clone();
    let (moved, before, after) = smooth_slivers(&mut pos, &inside, &surface, &slide);
    if moved > 0 && std::env::var_os("FEA_MESH_TRACE").is_some() {
        eprintln!("sliver smoothing: moved {moved} vertices; slivers {before} -> {after}");
    }
    build_t10(&pos, &inside, &tag_of, warnings)
}

/// Move the inner corners of slivers (a dihedral angle under 5°) to raise the smallest dihedral
/// angle of the tetrahedra round them: the mesh's connections stay, surface points never move,
/// and a move that would flatten or turn over a tetrahedron is not taken. Returns the vertices
/// moved and the sliver count before and after.
fn smooth_slivers(
    pos: &mut [[f64; 3]],
    tets: &[[u32; 4]],
    surface: &std::collections::HashSet<u32>,
    slide: &HashMap<u32, [f64; 3]>,
) -> (usize, usize, usize) {
    let mut around: HashMap<u32, Vec<usize>> = HashMap::new();
    for (t, v) in tets.iter().enumerate() {
        for x in v {
            around.entry(*x).or_default().push(t);
        }
    }
    let quality = |pos: &[[f64; 3]], t: usize| -> f64 {
        let v = tets[t];
        let p = v.map(|i| pos[i as usize]);
        // Signed: a turned-over or flat element is worse than any.
        let xyz: [[f64; 3]; 10] = std::array::from_fn(|q| p[q.min(3)]);
        let vol = corner_volume(&xyz);
        let e = (0..4).flat_map(|a| (a + 1..4).map(move |b| (a, b))).map(|(a, b)| norm(sub(p[a], p[b]))).fold(0.0f64, f64::max);
        if vol.abs() <= 1e-10 * e.powi(3) { -1.0 } else { min_dihedral(p) }
    };
    // Orientation of each element as built (Delaunay's sign), kept by every move.
    let sign: Vec<f64> = tets
        .iter()
        .map(|v| {
            let p = v.map(|i| pos[i as usize]);
            let xyz: [[f64; 3]; 10] = std::array::from_fn(|q| p[q.min(3)]);
            corner_volume(&xyz).signum()
        })
        .collect();
    let ok = |pos: &[[f64; 3]], t: usize| -> bool {
        let p = tets[t].map(|i| pos[i as usize]);
        let xyz: [[f64; 3]; 10] = std::array::from_fn(|q| p[q.min(3)]);
        corner_volume(&xyz) * sign[t] > 0.0
    };
    let count = |pos: &[[f64; 3]]| (0..tets.len()).filter(|t| quality(pos, *t) < 5.0).count();
    let before = count(pos);
    let mut moved = 0;
    for pass in 0..4 {
        let slivers: Vec<usize> = (0..tets.len()).filter(|t| quality(pos, *t) < 5.0).collect();
        if slivers.is_empty() {
            break;
        }
        let mut touched = std::collections::HashSet::new();
        for t in slivers {
            for v in tets[t] {
                // A surface point moves only in the plane of its flat face.
                let plane = slide.get(&v).copied();
                if (surface.contains(&v) && plane.is_none()) || !touched.insert(v) {
                    continue;
                }
                let Some(ring) = around.get(&v) else { continue };
                let worst = |pos: &[[f64; 3]]| ring.iter().map(|t| quality(pos, *t)).fold(180.0f64, f64::min);
                let start = pos[v as usize];
                let best0 = worst(pos);
                // Candidates: the centroid of its neighbours, and steps along the axes.
                let mut nbr = std::collections::HashSet::new();
                for t in ring {
                    nbr.extend(tets[*t].iter().copied().filter(|x| *x != v));
                }
                let c = nbr.iter().fold([0.0; 3], |a, x| {
                    let p = pos[*x as usize];
                    [a[0] + p[0], a[1] + p[1], a[2] + p[2]]
                });
                let c = c.map(|x| x / nbr.len().max(1) as f64);
                let len = nbr.iter().map(|x| norm(sub(pos[*x as usize], start))).fold(f64::INFINITY, f64::min);
                let step = 0.15 * len / f64::from(pass + 1);
                let mut cands = vec![c, [0.5 * (c[0] + start[0]), 0.5 * (c[1] + start[1]), 0.5 * (c[2] + start[2])]];
                for k in 0..3 {
                    for sgn in [-1.0, 1.0] {
                        let mut q = start;
                        q[k] += sgn * step;
                        cands.push(q);
                    }
                }
                if let Some(n) = plane {
                    for q in &mut cands {
                        let off = dot(sub(*q, start), n);
                        *q = [q[0] - off * n[0], q[1] - off * n[1], q[2] - off * n[2]];
                    }
                }
                let (mut best, mut at) = (best0, start);
                for q in cands {
                    pos[v as usize] = q;
                    if ring.iter().all(|t| ok(pos, *t)) {
                        let w = worst(pos);
                        if w > best + 1e-9 {
                            best = w;
                            at = q;
                        }
                    }
                }
                pos[v as usize] = at;
                if at != start {
                    moved += 1;
                }
            }
        }
    }
    (moved, before, count(pos))
}

/// Refuse sizes that are not positive, absurdly small, or would make too many nodes.
/// Refuse zones that are invalid or would need more nodes than a 3D mesh may have.
fn check_zones(part: &Part3, h: f64, zones: &[Refine3]) -> Result<()> {
    let mut nodes = 0.0;
    for z in zones {
        if !z.valid() {
            return Err(FeaError::Input("a refinement zone needs a finite centre and radius and a positive size".into()));
        }
        if z.size < part.size() * 1e-4 {
            return Err(FeaError::Input("a refinement size is too small for the part (below 1/10000 of its size)".into()));
        }
        // The zone's ball and its grading shell, at ~7 T10 nodes per lattice point, two points
        // per cell.
        let r = z.radius + 2.0 * (h - z.size).max(0.0);
        nodes += 14.0 * (4.0 / 3.0 * std::f64::consts::PI * (z.radius + z.size).powi(3)) / z.size.powi(3) + 14.0 * r.powi(3) / h.powi(3);
    }
    if nodes > MAX_NODES_3D as f64 {
        return Err(FeaError::Input(format!(
            "the refinement zones would need about {nodes:.0} nodes; the limit is {MAX_NODES_3D}. Use larger sizes or smaller zones"
        )));
    }
    Ok(())
}

fn check_size(part: &Part3, h: f64) -> Result<()> {
    if !(h.is_finite() && h > 0.0) {
        return Err(FeaError::Input("the element size must be a positive number".into()));
    }
    if h < part.size() * 1e-4 {
        return Err(FeaError::Input("the element size is too small for the part (below 1/10000 of its size)".into()));
    }
    // Volume from the surface (divergence theorem).
    let vol: f64 = part
        .triangles
        .iter()
        .map(|t| {
            let [a, b, c] = t.map(|v| part.positions.get(v as usize).copied().unwrap_or([0.0; 3]));
            dot(a, cross(b, c)) / 6.0
        })
        .sum();
    if vol <= 0.0 {
        return Err(FeaError::Mesh("the part's surface encloses no volume (inside out or open)".into()));
    }
    // Two lattice points per h³ and ~7 T10 nodes per point.
    let estimate = 14.0 * vol / h.powi(3);
    if estimate > MAX_NODES_3D as f64 {
        return Err(FeaError::Mesh(format!(
            "an element size of {h} would give about {estimate:.0} nodes; the limit is {MAX_NODES_3D}: use a larger size"
        )));
    }
    Ok(())
}

/// Points inside the part: layers below the surface, then a lattice.
fn interior_points(s: &Surface, bins: &Bins, h: f64, zones: &[Refine3], lo: [f64; 3], hi: [f64; 3]) -> Vec<[f64; 3]> {
    // Layers of points below the surface, from each surface point inwards along its normal at
    // its own spacing, growing by 35 % a layer up to `h`: the tetrahedra next to the surface come
    // out well shaped instead of slivers spanning from fine facets to coarse inner points.
    let normals = s.vertex_normals();
    let mut taken = PointHash::new(h / 4.0);
    let mut interior = Vec::new();
    for (v, p) in s.pts.iter().enumerate() {
        let n = normals[v];
        if norm(n) < 0.5 {
            continue;
        }
        let mut sp = s.target.get(v).copied().unwrap_or(h);
        let mut depth = 0.0;
        for k in 0..16 {
            depth += 0.85 * sp;
            if depth > 1.2 * h {
                break;
            }
            // Jittered like the lattice: layers from opposite, mirrored surfaces would otherwise
            // put points at mirrored positions, four of which make a flat tetrahedron.
            let j = |axis: u64| 0.12 * sp * jitter(v as i64, k as i64, 7, axis);
            let q = [p[0] - n[0] * depth + j(1), p[1] - n[1] * depth + j(2), p[2] - n[2] * depth + j(3)];
            if !bins.inside(s, q) || bins.near(s, q, 0.6 * depth) {
                break;
            }
            if !taken.near(q, 0.75 * sp) {
                taken.add(q);
                interior.push(q);
            }
            sp = (sp * 1.35).min(h);
        }
    }
    // The local size: `h`, finer in the refinement zones.
    let size = |p: [f64; 3]| zones.iter().map(|z| z.size_at(p)).fold(h, f64::min);
    // In each zone, body-centred lattices at its size and doubling sizes out to `h`, each kept
    // where its spacing is the local size (within a factor √2 either way).
    for (zi, z) in zones.iter().enumerate() {
        let mut sp = z.size;
        let mut level = 0i64;
        while sp < h / std::f64::consts::SQRT_2 {
            // Where the zone's size reaches √2·sp: as far as this level's points can be kept.
            let reach = z.radius + 2.0 * (std::f64::consts::SQRT_2 * sp - z.size).max(0.0) + sp;
            let n = (reach / sp).ceil() as i64 + 1;
            for i in -n..=n {
                for j in -n..=n {
                    for k in -n..=n {
                        for (off, tag) in [(0.0, 0u64), (0.5, 4)] {
                            let salt = (zi as u64 + 1) * 1000 + level as u64 * 10 + tag;
                            let p = [
                                z.center[0] + (i as f64 + off + 0.04 * jitter(i, j, k, 1 + salt)) * sp,
                                z.center[1] + (j as f64 + off + 0.04 * jitter(i, j, k, 2 + salt)) * sp,
                                z.center[2] + (k as f64 + off + 0.04 * jitter(i, j, k, 3 + salt)) * sp,
                            ];
                            let here = size(p);
                            if here < sp / std::f64::consts::SQRT_2 || here > sp * std::f64::consts::SQRT_2 {
                                continue;
                            }
                            if bins.inside(s, p) && !bins.near(s, p, 0.75 * sp) && !taken.near(p, 0.7 * sp) {
                                taken.add(p);
                                interior.push(p);
                            }
                        }
                    }
                }
            }
            sp *= 2.0;
            level += 1;
        }
    }
    // Body-centred cubic lattice (cube corners and centres) beyond the layers: its Delaunay
    // tetrahedra are all well shaped, where a plain cubic lattice's cospherical cubes make
    // slivers. A small jitter keeps the points off exact spheres. Where a zone asks for finer
    // elements, its own lattices hold the points.
    let n = [0, 1, 2].map(|k| ((hi[k] - lo[k]) / h).ceil() as i64 + 1);
    for i in -1..=n[0] {
        for j in -1..=n[1] {
            for k in -1..=n[2] {
                for (off, tag) in [(0.0, 0u64), (0.5, 4)] {
                    let p = [
                        lo[0] + (i as f64 + off + 0.04 * jitter(i, j, k, 1 + tag)) * h,
                        lo[1] + (j as f64 + off + 0.04 * jitter(i, j, k, 2 + tag)) * h,
                        lo[2] + (k as f64 + off + 0.04 * jitter(i, j, k, 3 + tag)) * h,
                    ];
                    if size(p) >= h / std::f64::consts::SQRT_2 && bins.inside(s, p) && !bins.near(s, p, 0.75 * h) && !taken.near(p, 0.7 * h) {
                        interior.push(p);
                    }
                }
            }
        }
    }
    interior
}

/// Split the longest edge of every surface triangle the tetrahedralization lacks, until it has
/// them all; returns how many are still missing.
fn recover(s: &mut Surface, d: &mut Delaunay, surf_id: &mut Vec<u32>, h: f64) -> Result<usize> {
    let mut missing = 0;
    for _ in 0..RECOVERY_ROUNDS {
        let faces = tet_faces(d);
        let lost: Vec<usize> = (0..s.tris.len()).filter(|t| !faces.contains_key(&tri_key(s.tris[*t].map(|v| surf_id[v as usize])))).collect();
        missing = lost.len();
        if missing == 0 {
            break;
        }
        let mut split: Vec<(u32, u32)> = lost
            .iter()
            .filter_map(|t| {
                let v = s.tris[*t];
                (0..3).map(|e| key(v[e], v[(e + 1) % 3])).max_by(|x, y| s.len(x.0, x.1).total_cmp(&s.len(y.0, y.1)))
            })
            .collect();
        split.sort_unstable();
        split.dedup();
        for (a, b) in split {
            if let Some((m, _, _)) = s.split(a, b) {
                let t = 0.5 * (s.target.get(a as usize).copied().unwrap_or(h) + s.target.get(b as usize).copied().unwrap_or(h));
                s.target.push(t);
                let p = s.pts[m as usize];
                surf_id.push(d.insert(p)?);
            }
        }
        s.make_delaunay();
        if s.tris.len() > 4 * MAX_NODES_3D {
            break;
        }
    }
    Ok(missing)
}

/// The tetrahedra inside the part: those the outside cannot reach without crossing the surface
/// (by centroid when the surface was not fully recovered).
fn carve(d: &Delaunay, s: &Surface, surf_id: &[u32], bins: &Bins, missing: usize, warnings: &mut Vec<String>) -> Vec<[u32; 4]> {
    let live: Vec<(u32, [u32; 4])> = d.tets().collect();
    if missing > 0 {
        warnings.push(format!("{missing} surface triangles could not be recovered; the boundary there follows the tetrahedra, not the CAD surface"));
        return live
            .iter()
            .filter(|(_, v)| v.iter().all(|x| *x >= SUPER))
            .filter(|(_, v)| {
                let c = v.iter().fold([0.0; 3], |a, x| {
                    let p = d.pts[*x as usize];
                    [a[0] + 0.25 * p[0], a[1] + 0.25 * p[1], a[2] + 0.25 * p[2]]
                });
                bins.inside(s, c)
            })
            .map(|(_, v)| *v)
            .collect();
    }
    let wall: std::collections::HashSet<[u32; 3]> = s.tris.iter().map(|t| tri_key(t.map(|v| surf_id[v as usize]))).collect();
    let mut outside: HashMap<u32, bool> = live.iter().map(|(t, _)| (*t, false)).collect();
    let mut stack: Vec<u32> = live.iter().filter(|(_, v)| v.iter().any(|x| *x < SUPER)).map(|(t, _)| *t).collect();
    for t in &stack {
        outside.insert(*t, true);
    }
    while let Some(t) = stack.pop() {
        let v = d.tet(t);
        for k in 0..4 {
            if wall.contains(&tri_key([v[(k + 1) % 4], v[(k + 2) % 4], v[(k + 3) % 4]])) {
                continue;
            }
            if let Some(nb) = d.neighbour(t, k)
                && outside.get(&nb) == Some(&false)
            {
                outside.insert(nb, true);
                stack.push(nb);
            }
        }
    }
    live.iter().filter(|(t, _)| outside.get(t) == Some(&false)).map(|(_, v)| *v).collect()
}

/// Remove flat tetrahedra lying on the boundary (two or three of their faces on it): surface
/// points on a gently curved or slightly uneven facet can make such slivers, whose volume is
/// below what floating point can tell from zero. Their inner faces become boundary faces with
/// the tag of the surface they lay on. Interior slivers stay (reported by quality).
fn peel_slivers(d: &Delaunay, mut inside: Vec<[u32; 4]>, tag_of: &mut HashMap<[u32; 3], u32>) -> (Vec<[u32; 4]>, usize) {
    let faces_of = |v: &[u32; 4]| [0, 1, 2, 3].map(|k| tri_key([v[(k + 1) % 4], v[(k + 2) % 4], v[(k + 3) % 4]]));
    let p = |i: u32| d.pts[i as usize];
    let normal = |f: [u32; 3]| {
        let n = cross(sub(p(f[1]), p(f[0])), sub(p(f[2]), p(f[0])));
        let l = norm(n).max(1e-300);
        n.map(|x| x / l)
    };
    let mut peeled = 0;
    for _ in 0..8 {
        let mut count: HashMap<[u32; 3], u32> = HashMap::new();
        for v in &inside {
            for f in faces_of(v) {
                *count.entry(f).or_default() += 1;
            }
        }
        let mut keep = Vec::with_capacity(inside.len());
        let mut removed = 0;
        for v in inside {
            let fs = faces_of(&v);
            let on: Vec<[u32; 3]> = fs.iter().copied().filter(|f| count.get(f) == Some(&1)).collect();
            if on.len() < 2 || min_dihedral(v.map(p)) > 2.0 {
                keep.push(v);
                continue;
            }
            // The faces it exposes take the tag of the boundary face they lie closest to.
            for f in fs.iter().filter(|f| count.get(*f) != Some(&1)) {
                let nf = normal(*f);
                let best = on.iter().filter_map(|b| tag_of.get(b).map(|t| (*t, dot(normal(*b), nf).abs()))).max_by(|x, y| x.1.total_cmp(&y.1));
                if let Some((t, _)) = best {
                    tag_of.insert(*f, t);
                }
            }
            for f in fs {
                if let Some(c) = count.get_mut(&f) {
                    *c = c.saturating_sub(1);
                }
            }
            removed += 1;
        }
        inside = keep;
        peeled += removed;
        if removed == 0 {
            break;
        }
    }
    (inside, peeled)
}

/// Every face of every live tetrahedron.
fn tet_faces(d: &Delaunay) -> HashMap<[u32; 3], ()> {
    let mut out = HashMap::new();
    for (_, v) in d.tets() {
        for k in 0..4 {
            out.insert(tri_key([v[(k + 1) % 4], v[(k + 2) % 4], v[(k + 3) % 4]]), ());
        }
    }
    out
}

fn build_t10(pts: &[[f64; 3]], inside: &[[u32; 4]], tag_of: &HashMap<[u32; 3], u32>, mut warnings: Vec<String>) -> Result<Mesh3> {
    let mut index: HashMap<u32, usize> = HashMap::new();
    let mut nodes: Vec<[f64; 3]> = Vec::new();
    let mut node = |v: u32, nodes: &mut Vec<[f64; 3]>| -> usize {
        *index.entry(v).or_insert_with(|| {
            nodes.push(pts[v as usize]);
            nodes.len() - 1
        })
    };
    let mut mids: HashMap<(usize, usize), usize> = HashMap::new();
    let mut tets = Vec::with_capacity(inside.len());
    let mut dv: Vec<[u32; 4]> = Vec::with_capacity(inside.len());
    let (mut least, mut slivers) = (180.0f64, 0usize);
    for v in inside {
        let mut c = [node(v[0], &mut nodes), node(v[1], &mut nodes), node(v[2], &mut nodes), node(v[3], &mut nodes)];
        let mut dvv = *v;
        let xyz: [[f64; 3]; 10] = std::array::from_fn(|q| nodes[c[q.min(3)]]);
        if corner_volume(&xyz) < 0.0 {
            c.swap(1, 2);
            dvv.swap(1, 2);
        }
        let ang = min_dihedral([nodes[c[0]], nodes[c[1]], nodes[c[2]], nodes[c[3]]]);
        least = least.min(ang);
        if ang < 5.0 {
            slivers += 1;
        }
        let mut w = [0usize; 10];
        w[..4].copy_from_slice(&c);
        for (e, (a, b)) in EDGES.iter().enumerate() {
            let (ga, gb) = (c[*a].min(c[*b]), c[*a].max(c[*b]));
            w[4 + e] = *mids.entry((ga, gb)).or_insert_with(|| {
                let (pa, pb) = (nodes[ga], nodes[gb]);
                nodes.push([0.5 * (pa[0] + pb[0]), 0.5 * (pa[1] + pb[1]), 0.5 * (pa[2] + pb[2])]);
                nodes.len() - 1
            });
        }
        tets.push(w);
        dv.push(dvv);
    }
    // Every element must have a volume floating point can tell from zero.
    for w in &tets {
        let xyz: [[f64; 3]; 10] = std::array::from_fn(|q| nodes[w[q]]);
        let e = EDGES.iter().map(|(a, b)| norm(sub(xyz[*a], xyz[*b]))).fold(0.0f64, f64::max);
        if corner_volume(&xyz) <= 1e-10 * e.powi(3) {
            let c = xyz[0];
            return Err(FeaError::Mesh(format!("{FLAT} near ({:.4}, {:.4}, {:.4}); try a slightly different element size", c[0], c[1], c[2])));
        }
    }
    if nodes.len() > MAX_NODES_3D {
        return Err(FeaError::Mesh(format!("the mesh has {} nodes; the limit is {MAX_NODES_3D}: use a larger element size", nodes.len())));
    }
    // Boundary faces: faces of exactly one element.
    let mut count: HashMap<[u32; 3], u32> = HashMap::new();
    for v in &dv {
        for f in FACES {
            *count.entry(tri_key([v[f[0]], v[f[1]], v[f[2]]])).or_default() += 1;
        }
    }
    let mut faces = Vec::new();
    let mut untagged = 0;
    for (w, v) in tets.iter().zip(&dv) {
        for f in FACES {
            let k = tri_key([v[f[0]], v[f[1]], v[f[2]]]);
            if count.get(&k) != Some(&1) {
                continue;
            }
            let face = tag_of.get(&k).copied().unwrap_or_else(|| {
                untagged += 1;
                u32::MAX
            });
            faces.push(Face { nodes: f.iter().map(|q| w[*q]).collect(), kind: FaceKind::Brep { face }, sign: 1.0 });
        }
    }
    if untagged > 0 {
        warnings.push(format!("{untagged} boundary faces lie on no CAD face (supports and loads by face skip them)"));
    }
    if slivers > 0 {
        warnings
            .push(format!("{slivers} of {} tetrahedra are slivers (a dihedral angle under 5°); stresses inside them are less accurate", tets.len()));
    }
    warnings.push(format!("mesh quality: smallest dihedral angle {least:.1}°"));
    Ok(Mesh3 { nodes, tets, faces, warnings, ..Default::default() })
}

#[cfg(test)]
mod tests;
