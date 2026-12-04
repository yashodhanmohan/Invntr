//! MasonCraft 3D scene: meshes built from the plan drawing and the isometric camera.
//!
//! The plan footprints in the drawing are the single source of truth; this crate turns them into
//! triangles and says how a camera sees them. It knows nothing about the GPU: `ui-egui` uploads
//! [`Mesh`]es and multiplies them by [`IsoCamera::view_proj`].
//!
//! [`site`] is the site model (items, plot boundary, KPIs) read from the drawing, and
//! [`catalog`] the starter catalogue of things to place.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![forbid(unsafe_code)]

pub mod catalog;
mod mesh;
pub mod site;

pub use catalog::{CATALOG, CatalogItem, Kind};
pub use mesh::{MAX_POLYGON, Mesh, extrude_polygon, extrude_rect, flat_polygon, triangulate};
pub use site::{Item, ItemSpec, Kpi, SiteScene, Solid};

/// How far in front of and behind the target the depth buffer reaches, in drawing units.
pub const DEPTH_RANGE: f64 = 100_000.0;

/// The isometric camera: orthographic, looking down at the true isometric angle (35.264°, so the
/// three axes are foreshortened alike), turned in quarter turns about the vertical axis as in
/// strategy games. With no turn it looks from the south-east, so plan +X runs to the lower right
/// and plan +Y to the upper right.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct IsoCamera {
    /// The world point at the centre of the view.
    pub target: [f64; 3],
    /// Quarter turns about the vertical axis, 0 to 3.
    pub quarter_turns: u8,
    /// Half the view height in drawing units (the zoom).
    pub half_height: f64,
}

impl Default for IsoCamera {
    fn default() -> Self {
        Self { target: [0.0; 3], quarter_turns: 0, half_height: 50.0 }
    }
}

impl IsoCamera {
    /// Turn by `by` quarter turns (negative turns the other way).
    pub fn turn(&mut self, by: i8) {
        self.quarter_turns = (i16::from(self.quarter_turns) + i16::from(by)).rem_euclid(4) as u8;
    }

    /// The unit vector from the target towards the camera.
    pub fn eye_direction(&self) -> [f64; 3] {
        let elevation = (1.0 / 2f64.sqrt()).atan();
        let azimuth = (-45.0 + 90.0 * f64::from(self.quarter_turns % 4)).to_radians();
        [elevation.cos() * azimuth.cos(), elevation.cos() * azimuth.sin(), elevation.sin()]
    }

    /// The view-projection matrix, column-major (as WGSL's `mat4x4<f32>` takes it), for a
    /// viewport `aspect` = width / height. Depth runs from 0 (nearest) to 1. `None` when the
    /// aspect, the zoom or the target is not a positive finite number.
    pub fn view_proj(&self, aspect: f64) -> Option<[[f32; 4]; 4]> {
        let h = self.half_height;
        if !(aspect.is_finite() && aspect > 0.0 && h.is_finite() && h > 0.0) || !self.target.iter().all(|v| v.is_finite()) {
            return None;
        }
        let e = self.eye_direction();
        let f = [-e[0], -e[1], -e[2]];
        let right = normalize(cross(f, [0.0, 0.0, 1.0]))?;
        let up = cross(right, f);
        let t = self.target;
        let w = h * aspect;
        let rows = [
            [right[0] / w, right[1] / w, right[2] / w, -dot(t, right) / w],
            [up[0] / h, up[1] / h, up[2] / h, -dot(t, up) / h],
            [f[0] / (2.0 * DEPTH_RANGE), f[1] / (2.0 * DEPTH_RANGE), f[2] / (2.0 * DEPTH_RANGE), 0.5 - dot(t, f) / (2.0 * DEPTH_RANGE)],
            [0.0, 0.0, 0.0, 1.0],
        ];
        let mut cols = [[0f32; 4]; 4];
        for (c, col) in cols.iter_mut().enumerate() {
            for (r, row) in rows.iter().enumerate() {
                col[r] = row[c] as f32;
            }
        }
        Some(cols)
    }
}

/// `m × [p, 1]` for a column-major matrix: clip-space x, y, depth, w.
pub fn transform(m: &[[f32; 4]; 4], p: [f32; 3]) -> [f32; 4] {
    let mut out = [0f32; 4];
    for (r, o) in out.iter_mut().enumerate() {
        *o = m[0][r] * p[0] + m[1][r] * p[1] + m[2][r] * p[2] + m[3][r];
    }
    out
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

fn normalize(a: [f64; 3]) -> Option<[f64; 3]> {
    let len = dot(a, a).sqrt();
    (len.is_finite() && len > 0.0).then(|| [a[0] / len, a[1] / len, a[2] / len])
}

#[cfg(test)]
mod tests;
