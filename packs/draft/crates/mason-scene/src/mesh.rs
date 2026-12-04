//! Triangle meshes for the 3D site view, built from plan footprints.

use bench_draft_geom::{Vec2, shoelace};

/// The most corners of one polygon that is triangulated (ear clipping is quadratic).
pub const MAX_POLYGON: usize = 4_096;

/// An indexed triangle mesh with one normal per vertex (flat-shaded faces repeat their corners).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Mesh {
    pub positions: Vec<[f32; 3]>,
    pub normals: Vec<[f32; 3]>,
    pub indices: Vec<u32>,
}

impl Mesh {
    /// Whether the mesh has no triangles.
    pub fn is_empty(&self) -> bool {
        self.indices.is_empty()
    }

    /// Append one quad (corners in counter-clockwise order seen from outside) with a flat normal.
    fn quad(&mut self, corners: [[f64; 3]; 4], normal: [f32; 3]) {
        let Ok(base) = u32::try_from(self.positions.len()) else { return };
        for c in corners {
            self.positions.push([c[0] as f32, c[1] as f32, c[2] as f32]);
            self.normals.push(normal);
        }
        self.indices.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
    }
}

/// A box over the plan rectangle `min`..`max`, from level `base` up by `height`: four walls and a
/// roof, no floor. Empty when the width, depth or height is not a positive finite number.
pub fn extrude_rect(min: Vec2, max: Vec2, base: f64, height: f64) -> Mesh {
    let mut mesh = Mesh::default();
    let finite = [min.x, min.y, max.x, max.y, base, height].iter().all(|v| v.is_finite());
    if !finite || max.x - min.x <= 0.0 || max.y - min.y <= 0.0 || height <= 0.0 {
        return mesh;
    }
    let (x0, y0, x1, y1, z0, z1) = (min.x, min.y, max.x, max.y, base, base + height);
    mesh.quad([[x0, y0, z1], [x1, y0, z1], [x1, y1, z1], [x0, y1, z1]], [0.0, 0.0, 1.0]);
    mesh.quad([[x0, y0, z0], [x1, y0, z0], [x1, y0, z1], [x0, y0, z1]], [0.0, -1.0, 0.0]);
    mesh.quad([[x1, y0, z0], [x1, y1, z0], [x1, y1, z1], [x1, y0, z1]], [1.0, 0.0, 0.0]);
    mesh.quad([[x1, y1, z0], [x0, y1, z0], [x0, y1, z1], [x1, y1, z1]], [0.0, 1.0, 0.0]);
    mesh.quad([[x0, y1, z0], [x0, y0, z0], [x0, y0, z1], [x0, y1, z1]], [-1.0, 0.0, 0.0]);
    mesh
}

/// Triangles covering a simple polygon, as indices into `pts`, wound counter-clockwise (ear
/// clipping). Empty for fewer than three points, more than [`MAX_POLYGON`], or a polygon with no
/// area. A self-crossing polygon gives some covering without panicking.
pub fn triangulate(pts: &[Vec2]) -> Vec<[u32; 3]> {
    let n = pts.len();
    if !(3..=MAX_POLYGON).contains(&n) || pts.iter().any(|p| !p.is_finite()) {
        return Vec::new();
    }
    let area = shoelace(pts);
    if !(area.is_finite() && area != 0.0) {
        return Vec::new();
    }
    let mut ring: Vec<usize> = if area > 0.0 { (0..n).collect() } else { (0..n).rev().collect() };
    let at = |i: usize| pts.get(i).copied().unwrap_or(Vec2::ZERO);
    let tri = |a: usize, b: usize, c: usize| [a as u32, b as u32, c as u32];
    let mut out = Vec::with_capacity(n.saturating_sub(2));
    while ring.len() > 3 {
        let m = ring.len();
        let ear = (0..m).find(|&i| {
            let (Some(&a), Some(&b), Some(&c)) = (ring.get((i + m - 1) % m), ring.get(i), ring.get((i + 1) % m)) else { return false };
            let (pa, pb, pc) = (at(a), at(b), at(c));
            (pb - pa).cross(pc - pb) > 0.0 && !ring.iter().any(|&j| j != a && j != b && j != c && in_triangle(at(j), pa, pb, pc))
        });
        // No ear (a degenerate or self-crossing ring): drop a corner so the loop still ends.
        let i = ear.unwrap_or(0);
        if ear.is_some()
            && let (Some(&a), Some(&b), Some(&c)) = (ring.get((i + m - 1) % m), ring.get(i), ring.get((i + 1) % m))
        {
            out.push(tri(a, b, c));
        }
        ring.remove(i);
    }
    if let [a, b, c] = ring[..]
        && (at(b) - at(a)).cross(at(c) - at(b)) > 0.0
    {
        out.push(tri(a, b, c));
    }
    out
}

/// Whether `p` is inside or on the counter-clockwise triangle `a`, `b`, `c`.
fn in_triangle(p: Vec2, a: Vec2, b: Vec2, c: Vec2) -> bool {
    (b - a).cross(p - a) >= 0.0 && (c - b).cross(p - b) >= 0.0 && (a - c).cross(p - c) >= 0.0
}

/// A flat polygon at level `z`, facing up. Empty when [`triangulate`] is.
pub fn flat_polygon(pts: &[Vec2], z: f64) -> Mesh {
    let mut mesh = Mesh::default();
    if !z.is_finite() {
        return mesh;
    }
    let tris = triangulate(pts);
    if tris.is_empty() {
        return mesh;
    }
    mesh.positions.extend(pts.iter().map(|p| [p.x as f32, p.y as f32, z as f32]));
    mesh.normals.extend(pts.iter().map(|_| [0.0, 0.0, 1.0]));
    mesh.indices.extend(tris.into_iter().flatten());
    mesh
}

/// A prism over the plan polygon `pts`, from level `base` up by `height`: a wall per edge and a
/// roof, no floor. Empty when the polygon can't be triangulated or the height is not a positive
/// finite number.
pub fn extrude_polygon(pts: &[Vec2], base: f64, height: f64) -> Mesh {
    if !(base.is_finite() && height.is_finite() && height > 0.0) {
        return Mesh::default();
    }
    let mut mesh = flat_polygon(pts, base + height);
    if mesh.is_empty() {
        return mesh;
    }
    let ccw = shoelace(pts) > 0.0;
    let (z0, z1) = (base, base + height);
    for (i, a) in pts.iter().enumerate() {
        let Some(b) = pts.get((i + 1) % pts.len()) else { continue };
        // Walk the edge with the inside on the left, so the normal points out.
        let (a, b) = if ccw { (*a, *b) } else { (*b, *a) };
        let d = b - a;
        let len = d.len();
        if !(len.is_finite() && len > 0.0) {
            continue;
        }
        let normal = [(d.y / len) as f32, (-d.x / len) as f32, 0.0];
        mesh.quad([[a.x, a.y, z0], [b.x, b.y, z0], [b.x, b.y, z1], [a.x, a.y, z1]], normal);
    }
    mesh
}
