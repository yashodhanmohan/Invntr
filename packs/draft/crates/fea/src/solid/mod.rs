//! 3D linear statics on swept solids.
//!
//! A [`Study3`] is a 2D profile (the same closed loops as a 2D study) swept into a solid by
//! [`Sweep::Extrude`] (along +Z) or [`Sweep::Revolve`] (about the Y axis, x = radius). The 2D T6
//! mesh of the profile sweeps into quadratic 18-node wedges ([`wedge`]): every T6 node is copied
//! onto `2·layers + 1` planes. Supports and loads pick nodes and boundary faces with a
//! [`Selector3`]: a 2D selector in profile coordinates (swept along), the start or end cap, or a
//! box, plane or cylinder in 3D.

mod contact3;
pub mod delaunay;
mod nl3;
mod solve;
mod sweep;
#[cfg(test)]
mod tests;
pub mod tet;
#[cfg(test)]
pub(crate) mod tet_tests;
pub mod tetmesh;
mod wedge;

pub use nl3::{Stage3, solve3_nonlinear, solve3_nonlinear_mesh};
pub use solve::{Results3, Summary3, select_faces, select_nodes, solve3, solve3_mesh};
pub use sweep::{Face, FaceKind, Mesh3, sweep_mesh};
pub use wedge::{principal3, von_mises6};

use serde::{Deserialize, Serialize};

use crate::{FeaError, Material, Result, Selector};

/// Most nodes a 3D mesh may have. The direct solver's memory grows fast with size in 3D.
pub const MAX_NODES_3D: usize = 250_000;
/// Most layers or segments in a sweep.
pub const MAX_LAYERS: u32 = 2_000;

/// How the profile becomes a solid.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Sweep {
    /// Along +Z from z = 0 to `depth`, in `layers` quadratic element layers.
    Extrude { depth: f64, layers: u32 },
    /// About the Y axis by `angle` degrees (360 = a full ring), in `segments` element segments.
    /// A profile point (x, y) at angle θ goes to (x·cos θ, y, x·sin θ); x is the radius.
    Revolve { angle: f64, segments: u32 },
}

impl Default for Sweep {
    /// A placeholder for part studies, which have no sweep.
    fn default() -> Self {
        Sweep::Extrude { depth: 1.0, layers: 1 }
    }
}

impl Sweep {
    fn check(&self) -> Result<()> {
        let ok = match *self {
            Sweep::Extrude { depth, layers } => depth.is_finite() && depth > 0.0 && (1..=MAX_LAYERS).contains(&layers),
            Sweep::Revolve { angle, segments } => {
                angle.is_finite()
                    && angle > 0.0
                    && angle <= 360.0 + 1e-9
                    && (1..=MAX_LAYERS).contains(&segments)
                    && (!is_full(angle) || segments >= 3)
            }
        };
        if ok {
            Ok(())
        } else {
            Err(FeaError::Input(format!(
                "bad sweep: extrude needs depth > 0 and 1..={MAX_LAYERS} layers; revolve needs 0 < angle <= 360 and 1..={MAX_LAYERS} segments (3 or more for a full ring)"
            )))
        }
    }
    pub fn layers(&self) -> u32 {
        match *self {
            Sweep::Extrude { layers, .. } => layers,
            Sweep::Revolve { segments, .. } => segments,
        }
    }
    /// A full 360° revolve: no caps, and the last plane is the first.
    pub fn closed(&self) -> bool {
        matches!(*self, Sweep::Revolve { angle, .. } if is_full(angle))
    }
}

fn is_full(angle: f64) -> bool {
    (angle - 360.0).abs() < 1e-9
}

/// Which nodes or boundary faces a support or load acts on.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Selector3 {
    /// A 2D selector in profile coordinates, swept along: the side faces swept from the profile
    /// edges it picks (and their nodes on every plane).
    Profile { at: Selector },
    /// The cap at z = 0 (extrude) or θ = 0 (revolve).
    Start,
    /// The cap at z = depth (extrude) or θ = angle (revolve).
    End,
    /// Nodes inside an axis-aligned box.
    Box { min: [f64; 3], max: [f64; 3] },
    /// Nodes within `tol` of a plane.
    Plane {
        point: [f64; 3],
        normal: [f64; 3],
        #[serde(default)]
        tol: Option<f64>,
    },
    /// The boundary faces lying on these B-rep faces of an imported part (`Part3::faces`).
    Faces { faces: Vec<u32> },
    /// Nodes within `tol` of a cylinder surface (a bore).
    Cylinder {
        point: [f64; 3],
        axis: [f64; 3],
        radius: f64,
        #[serde(default)]
        tol: Option<f64>,
    },
}

/// A support: fixes the selected nodes' X, Y and/or Z displacement.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Support3 {
    pub at: Selector3,
    #[serde(default = "yes")]
    pub x: bool,
    #[serde(default = "yes")]
    pub y: bool,
    #[serde(default = "yes")]
    pub z: bool,
    /// Hold only the movement along this direction (a symmetry plane at a slant): `x`, `y`, `z`
    /// are then ignored. Done with stiff springs (1e4·E·element size per node).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub normal: Option<[f64; 3]>,
    #[serde(default)]
    pub label: String,
}

fn yes() -> bool {
    true
}

/// A 3D load.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Load3 {
    /// Pressure on the selected faces, pushing into the material when positive.
    Pressure {
        at: Selector3,
        p: f64,
        #[serde(default)]
        label: String,
    },
    /// A traction (force per area) with a fixed direction.
    Traction {
        at: Selector3,
        t: [f64; 3],
        #[serde(default)]
        label: String,
    },
    /// A total force spread evenly over the selected faces (by area).
    Force {
        at: Selector3,
        f: [f64; 3],
        #[serde(default)]
        label: String,
    },
    /// Body acceleration with `density` (gravity: [0, -9810, 0] mm/s² with density in t/mm³).
    Body {
        a: [f64; 3],
        density: f64,
        #[serde(default)]
        label: String,
    },
}

impl Load3 {
    pub fn label(&self) -> &str {
        match self {
            Load3::Pressure { label, .. } | Load3::Traction { label, .. } | Load3::Force { label, .. } | Load3::Body { label, .. } => label,
        }
    }
}

/// One B-rep face of an imported part.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PartFace {
    pub index: u32,
    pub area: f64,
    pub centroid: [f64; 3],
    /// Unit outward normal of a planar face.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub normal: Option<[f64; 3]>,
    /// The solid it belongs to (a study of several imported solids).
    #[serde(default)]
    pub body: u32,
}

/// An imported solid: a closed triangle surface (counter-clockwise seen from outside) whose
/// triangles name the B-rep face they lie on.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Part3 {
    pub positions: Vec<[f64; 3]>,
    pub triangles: Vec<[u32; 3]>,
    pub tri_face: Vec<u32>,
    pub faces: Vec<PartFace>,
    /// The exact (B-rep) volume, for checking the mesh.
    #[serde(default)]
    pub volume: f64,
}

/// Most surface triangles a part may bring.
pub const MAX_PART_TRIANGLES: usize = 2_000_000;

impl Part3 {
    fn check(&self) -> Result<()> {
        let n = self.positions.len();
        if self.triangles.is_empty() || self.triangles.len() > MAX_PART_TRIANGLES {
            return Err(FeaError::Input(format!("a part needs 1..={MAX_PART_TRIANGLES} surface triangles")));
        }
        if self.tri_face.len() != self.triangles.len() {
            return Err(FeaError::Input("a part needs one face index per triangle".into()));
        }
        if self.positions.iter().flatten().any(|v| !v.is_finite()) {
            return Err(FeaError::Input("a part has a non-finite vertex".into()));
        }
        if self.triangles.iter().flatten().any(|i| *i as usize >= n) {
            return Err(FeaError::Input("a part's triangle refers to a missing vertex".into()));
        }
        Ok(())
    }
    /// Bounding box diagonal.
    pub fn size(&self) -> f64 {
        let (mut lo, mut hi) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
        for p in &self.positions {
            for k in 0..3 {
                lo[k] = lo[k].min(p[k]);
                hi[k] = hi[k].max(p[k]);
            }
        }
        if lo[0] > hi[0] { 0.0 } else { norm(sub(hi, lo)) }
    }
}

/// Frictionless contact in 3D: the `slave` faces' nodes may not pass through the `master` faces.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Contact3 {
    pub slave: Selector3,
    pub master: Selector3,
    /// Penalty stiffness as a multiple of E / element size (default 100).
    #[serde(default)]
    pub penalty: Option<f64>,
    #[serde(default)]
    pub label: String,
}

/// A 3D study.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Study3 {
    pub name: String,
    /// The profile's closed loops (holes by nesting), as in a 2D study. Empty for a part.
    #[serde(default)]
    pub loops: Vec<Vec<[f64; 2]>>,
    pub material: Material,
    /// Target element size in the profile (or the part). `None` = 1/30 of the profile's larger
    /// extent (1/20 of a part's diagonal).
    #[serde(default)]
    pub mesh_size: Option<f64>,
    /// How the profile is swept (unused for a part).
    #[serde(default)]
    pub sweep: Sweep,
    /// An imported solid meshed into tetrahedra instead of a swept profile.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub part: Option<Part3>,
    /// Load stages and Newton settings for an elastic-plastic or contact solve (as in 2D).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nonlinear: Option<crate::Nonlinear>,
    /// Frictionless contact between faces of the part (penalty, small sliding).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub contacts: Vec<Contact3>,
    #[serde(default)]
    pub supports: Vec<Support3>,
    #[serde(default)]
    pub loads: Vec<Load3>,
    /// Spheres meshed finer than `mesh_size` (a part's tetrahedra grade out from them).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub refine: Vec<Refine3>,
}

/// A sphere meshed with elements of about `size`; outside it the size grows by half the
/// distance from it, up to the study's element size.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Refine3 {
    pub center: [f64; 3],
    pub radius: f64,
    pub size: f64,
}

impl Refine3 {
    /// The element size this zone asks for at `p` (infinite where it asks for nothing).
    pub fn size_at(&self, p: [f64; 3]) -> f64 {
        let d = norm(sub(p, self.center));
        self.size + 0.5 * (d - self.radius).max(0.0)
    }
    fn valid(&self) -> bool {
        self.center.iter().all(|x| x.is_finite()) && self.radius.is_finite() && self.radius >= 0.0 && self.size.is_finite() && self.size > 0.0
    }
}

impl Study3 {
    pub fn new(name: impl Into<String>, loops: Vec<Vec<[f64; 2]>>, material: Material, sweep: Sweep) -> Study3 {
        Study3 {
            name: name.into(),
            loops,
            material,
            mesh_size: None,
            sweep,
            part: None,
            nonlinear: None,
            contacts: Vec::new(),
            supports: Vec::new(),
            loads: Vec::new(),
            refine: Vec::new(),
        }
    }

    /// A study of an imported part.
    pub fn of_part(name: impl Into<String>, part: Part3, material: Material) -> Study3 {
        Study3 {
            name: name.into(),
            loops: Vec::new(),
            material,
            mesh_size: None,
            sweep: Sweep::default(),
            part: Some(part),
            nonlinear: None,
            contacts: Vec::new(),
            supports: Vec::new(),
            loads: Vec::new(),
            refine: Vec::new(),
        }
    }

    /// Whether the solve is elastic-plastic or has contact ([`solve3_nonlinear`]).
    pub fn is_nonlinear(&self) -> bool {
        !self.contacts.is_empty() || self.material.hardening.is_some()
    }

    /// How the solid was made, in words.
    pub fn describe(&self) -> String {
        match (&self.part, self.sweep) {
            (Some(p), _) => format!("imported part ({} CAD faces)", p.faces.len()),
            (None, Sweep::Extrude { depth, layers }) => format!("profile extruded {depth} along +Z in {layers} layers"),
            (None, Sweep::Revolve { angle, segments }) => format!("profile revolved {angle}° about Y in {segments} segments"),
        }
    }

    /// The target element size.
    pub fn element_size(&self) -> f64 {
        match &self.part {
            Some(p) => self.mesh_size.filter(|h| h.is_finite() && *h > 0.0).unwrap_or(p.size() / 20.0),
            None => self.profile().effective_mesh_size(),
        }
    }

    /// The 2D study the profile is meshed with.
    pub fn profile(&self) -> crate::Study {
        let mut s = crate::Study::new(self.name.clone(), self.loops.clone(), crate::Analysis::PlaneStress, self.material.clone());
        s.mesh_size = self.mesh_size;
        s
    }

    pub fn check(&self) -> Result<()> {
        if self.refine.iter().any(|r| !r.valid()) {
            return Err(FeaError::Input("a refinement zone needs a finite centre and radius and a positive size".into()));
        }
        if let Some(p) = &self.part {
            p.check()?;
            self.material.check()?;
            if let Some(h) = self.mesh_size
                && !(h.is_finite() && h > 0.0)
            {
                return Err(FeaError::Input("the mesh size must be a positive number".into()));
            }
        } else {
            self.profile().check()?;
            self.sweep.check()?;
        }
        if self.part.is_none()
            && let Sweep::Revolve { .. } = self.sweep
        {
            let tol = self.profile().size() * 1e-9;
            if self.loops.iter().flatten().any(|p| p[0] <= tol) {
                return Err(FeaError::Input(
                    "a revolved profile must stay off the axis (every point at x > 0); a solid that reaches the axis is not available yet".into(),
                ));
            }
        }
        let fin3 = |p: &[f64; 3]| p.iter().all(|v| v.is_finite());
        for s in &self.supports {
            check_selector(&s.at, &fin3)?;
            if let Some(n) = s.normal
                && !(fin3(&n) && norm(n) > 0.0)
            {
                return Err(FeaError::Input("a support's normal must be a finite, non-zero direction".into()));
            }
        }
        for l in &self.loads {
            let ok = match l {
                Load3::Pressure { at, p, .. } => check_selector(at, &fin3).is_ok() && p.is_finite(),
                Load3::Traction { at, t, .. } | Load3::Force { at, f: t, .. } => check_selector(at, &fin3).is_ok() && fin3(t),
                Load3::Body { a, density, .. } => fin3(a) && density.is_finite(),
            };
            if !ok {
                return Err(FeaError::Input("a load has a non-finite value".into()));
            }
        }
        Ok(())
    }

    /// The larger extent of the solid (for tolerances).
    pub fn size(&self) -> f64 {
        if let Some(part) = &self.part {
            return part.size();
        }
        let p = self.profile().size();
        match self.sweep {
            Sweep::Extrude { depth, .. } => p.max(depth),
            Sweep::Revolve { .. } => {
                let r = self.loops.iter().flatten().fold(0.0f64, |m, q| m.max(q[0].abs()));
                p.max(2.0 * r)
            }
        }
    }
}

fn check_selector(s: &Selector3, fin3: &dyn Fn(&[f64; 3]) -> bool) -> Result<()> {
    let ok = match s {
        Selector3::Profile { at } => at.check().is_ok(),
        Selector3::Start | Selector3::End | Selector3::Faces { .. } => true,
        Selector3::Box { min, max } => fin3(min) && fin3(max),
        Selector3::Plane { point, normal, tol } => {
            fin3(point) && fin3(normal) && norm(*normal) > 0.0 && tol.is_none_or(|t| t.is_finite() && t >= 0.0)
        }
        Selector3::Cylinder { point, axis, radius, tol } => {
            fin3(point) && fin3(axis) && norm(*axis) > 0.0 && radius.is_finite() && *radius >= 0.0 && tol.is_none_or(|t| t.is_finite() && t >= 0.0)
        }
    };
    if ok { Ok(()) } else { Err(FeaError::Input("a 3D selector has a non-finite, zero or negative value".into())) }
}

pub(crate) fn norm(v: [f64; 3]) -> f64 {
    (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt()
}

pub(crate) fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

pub(crate) fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

pub(crate) fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}
