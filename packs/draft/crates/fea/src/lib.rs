//! ForgeCraft finite element analysis: linear-elastic studies of 2D sections.
//!
//! A [`Study`] is a closed profile (outer loops and holes), a material, an analysis type and a
//! list of supports and loads. [`solve`] meshes the profile with quadratic six-node triangles
//! (T6), assembles the stiffness matrix, solves it with a sparse Cholesky factorisation and
//! recovers displacements, stresses and reactions.
//!
//! Three analysis types share one element:
//! - **plane stress**: thin plates and brackets loaded in their plane (`thickness` applies);
//! - **plane strain**: long prismatic bodies (dams, extrusions), per unit `thickness`;
//! - **axisymmetric**: bodies of revolution about the Y axis (x = radius, y = axial). Forces
//!   and reactions are totals over the full 360°.
//!
//! Units are whatever the caller uses consistently (e.g. mm, N, MPa). Everything input-derived
//! is checked: non-finite numbers, empty or self-crossing profiles, unrestrained models and
//! oversized meshes return [`FeaError`], never a panic.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![forbid(unsafe_code)]

pub mod convergence;
pub mod curves;
mod element;
mod linsolve;
mod mesh;
mod nonlinear;
mod plastic;
mod progress;
pub mod solid;
mod solve;
mod thermal;

#[cfg(test)]
mod tests;

pub use convergence::Convergence;
pub use curves::Curves;
pub use element::{principal, von_mises};
pub use mesh::{Mesh, element_centroid, mesh_profile};
pub use nonlinear::{NlResults, Nonlinear, Stage, StageResult, solve_nonlinear, solve_nonlinear_with};
pub use plastic::Hardening;
pub use progress::{Progress, ProgressState};
pub use solve::{Results, Summary, calculix_element_type, solve, solve_mesh, to_calculix_inp};
pub use thermal::{Convection, FixedTemperature, HeatFlux, TempField, Thermal, temperatures};

use serde::{Deserialize, Serialize};

/// Most nodes a mesh may have (T6 nodes, corners and midsides). Bounds memory and solve time.
pub const MAX_NODES: usize = 400_000;
/// Most vertices in the input profile.
pub const MAX_PROFILE_VERTICES: usize = 100_000;

/// What went wrong.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum FeaError {
    #[error("invalid input: {0}")]
    Input(String),
    #[error("meshing failed: {0}")]
    Mesh(String),
    #[error("the model is not restrained: add supports so it cannot move or rotate freely ({0})")]
    Unrestrained(String),
    #[error("solver failed: {0}")]
    Solver(String),
    #[error("stopped")]
    Cancelled,
}

pub type Result<T> = std::result::Result<T, FeaError>;

/// The analysis type.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Analysis {
    PlaneStress,
    PlaneStrain,
    Axisymmetric,
}

impl Analysis {
    pub fn parse(s: &str) -> Option<Analysis> {
        match s.to_ascii_lowercase().replace(['-', '_', ' '], "").as_str() {
            "planestress" | "stress" | "ps" => Some(Analysis::PlaneStress),
            "planestrain" | "strain" | "pe" => Some(Analysis::PlaneStrain),
            "axisymmetric" | "axi" | "axisym" | "revolve" => Some(Analysis::Axisymmetric),
            _ => None,
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Analysis::PlaneStress => "Plane stress",
            Analysis::PlaneStrain => "Plane strain",
            Analysis::Axisymmetric => "Axisymmetric (Y = axis of revolution)",
        }
    }
}

/// An isotropic linear-elastic material.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Material {
    pub name: String,
    /// Young's modulus.
    pub e: f64,
    /// Poisson's ratio.
    pub nu: f64,
    /// Yield strength, for the safety factor and (with `hardening`) the initial yield of a
    /// plastic analysis. Optional.
    #[serde(default)]
    pub yield_strength: Option<f64>,
    /// Isotropic hardening past yield. Only nonlinear studies use it; linear studies stay elastic.
    #[serde(default)]
    pub hardening: Option<Hardening>,
    /// Secant coefficient of thermal expansion (1/K) from the study's reference temperature.
    #[serde(default)]
    pub expansion: Option<f64>,
    /// Thermal conductivity, for a conduction solve (consistent units, e.g. W/(mm·K)).
    #[serde(default)]
    pub conductivity: Option<f64>,
    /// Temperature-dependent properties; each curve overrides the constant where given.
    #[serde(default)]
    pub curves: Option<TempCurves>,
}

/// Property curves against temperature: `[T, value]` points, ascending in T, interpolated
/// linearly and held flat outside.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TempCurves {
    #[serde(default)]
    pub e: Vec<[f64; 2]>,
    /// Secant expansion coefficient from the reference temperature.
    #[serde(default)]
    pub expansion: Vec<[f64; 2]>,
    /// Yield strength; a hardening table scales with it.
    #[serde(default)]
    pub yield_strength: Vec<[f64; 2]>,
    #[serde(default)]
    pub conductivity: Vec<[f64; 2]>,
}

/// Every sparse factorisation here runs on one thread (issue #5). faer splits a factorisation
/// across as many threads as the machine has, and the split changes the order of the sums:
/// measured on the Kirsch known answer, 1, 2, 4 and 12 threads gave four different sets of bits
/// (33 numbers, the largest change 1e-10 relative outside the declared near-zero readings). One
/// thread makes the readings depend only on the arithmetic, not on the machine's core count.
pub(crate) fn one_thread() -> faer::Par {
    faer::set_global_parallelism(faer::Par::Seq);
    faer::Par::Seq
}

pub(crate) fn interp(curve: &[[f64; 2]], t: f64) -> Option<f64> {
    let (first, last) = (curve.first()?, curve.last()?);
    if t <= first[0] {
        return Some(first[1]);
    }
    if t >= last[0] {
        return Some(last[1]);
    }
    curve.windows(2).find(|w| t <= w[1][0]).map(|w| {
        let f = (t - w[0][0]) / (w[1][0] - w[0][0]);
        w[0][1] + f * (w[1][1] - w[0][1])
    })
}

impl Material {
    /// The material at temperature `t`: curves replace the constants; a hardening table scales
    /// with the yield strength.
    pub fn at(&self, t: f64) -> Material {
        let Some(c) = &self.curves else { return self.clone() };
        let mut m = self.clone();
        if let Some(e) = interp(&c.e, t) {
            m.e = e;
        }
        if let Some(a) = interp(&c.expansion, t) {
            m.expansion = Some(a);
        }
        if let Some(k) = interp(&c.conductivity, t) {
            m.conductivity = Some(k);
        }
        if let Some(y) = interp(&c.yield_strength, t) {
            if let (Some(y0), Some(Hardening::Table { points })) = (self.yield_strength, &mut m.hardening)
                && y0 > 0.0
            {
                for p in points.iter_mut() {
                    p[1] *= y / y0;
                }
            }
            m.yield_strength = Some(y);
        }
        m
    }

    /// Structural steel in N/mm² (MPa): E 200 GPa, ν 0.3, yield 250 MPa.
    pub fn steel_mpa() -> Material {
        Material {
            name: "Structural steel".into(),
            e: 200_000.0,
            nu: 0.3,
            yield_strength: Some(250.0),
            hardening: None,
            expansion: None,
            conductivity: None,
            curves: None,
        }
    }
    /// A small library of common materials, in MPa (N/mm²).
    pub fn library() -> Vec<Material> {
        vec![
            Material::steel_mpa(),
            Material {
                name: "Stainless steel 304".into(),
                e: 193_000.0,
                nu: 0.29,
                yield_strength: Some(215.0),
                hardening: None,
                expansion: None,
                conductivity: None,
                curves: None,
            },
            Material {
                name: "Aluminium 6061-T6".into(),
                e: 68_900.0,
                nu: 0.33,
                yield_strength: Some(276.0),
                hardening: None,
                expansion: None,
                conductivity: None,
                curves: None,
            },
            Material {
                name: "Titanium Ti-6Al-4V".into(),
                e: 113_800.0,
                nu: 0.342,
                yield_strength: Some(880.0),
                hardening: None,
                expansion: None,
                conductivity: None,
                curves: None,
            },
            Material {
                name: "Grey cast iron".into(),
                e: 110_000.0,
                nu: 0.26,
                yield_strength: None,
                hardening: None,
                expansion: None,
                conductivity: None,
                curves: None,
            },
            Material {
                name: "Copper C110".into(),
                e: 117_000.0,
                nu: 0.34,
                yield_strength: Some(69.0),
                hardening: None,
                expansion: None,
                conductivity: None,
                curves: None,
            },
        ]
    }
    pub fn find(name: &str) -> Option<Material> {
        let n = name.to_ascii_lowercase();
        Material::library().into_iter().find(|m| m.name.to_ascii_lowercase().contains(&n))
    }
    pub(crate) fn check(&self) -> Result<()> {
        if !(self.e.is_finite() && self.e > 0.0) {
            return Err(FeaError::Input("Young's modulus must be a positive number".into()));
        }
        if !(self.nu.is_finite() && self.nu > -1.0 && self.nu < 0.5) {
            return Err(FeaError::Input("Poisson's ratio must be between -1 and 0.5 (exclusive)".into()));
        }
        if self.expansion.is_some_and(|a| !a.is_finite()) || self.conductivity.is_some_and(|k| !(k.is_finite() && k > 0.0)) {
            return Err(FeaError::Input("expansion must be a number and conductivity a positive number".into()));
        }
        if let Some(c) = &self.curves {
            for (name, curve) in [("e", &c.e), ("expansion", &c.expansion), ("yieldStrength", &c.yield_strength), ("conductivity", &c.conductivity)] {
                let ok =
                    curve.len() <= 1000 && curve.iter().all(|p| p[0].is_finite() && p[1].is_finite()) && curve.windows(2).all(|w| w[1][0] > w[0][0]);
                let positive = name == "expansion" || curve.iter().all(|p| p[1] > 0.0);
                if !(ok && positive) {
                    return Err(FeaError::Input(format!(
                        "the `{name}` temperature curve needs [T, value] points with T ascending (and positive values)"
                    )));
                }
            }
        }
        if let Some(h) = &self.hardening {
            h.check()?;
            if !self.yield_strength.is_some_and(|y| y.is_finite() && y > 0.0) {
                return Err(FeaError::Input("a hardening law needs a positive yield strength".into()));
            }
        }
        Ok(())
    }
}

/// Which part of the boundary (or which nodes) a support or load acts on.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Selector {
    /// Nodes within `tol` of the segment `a`–`b` (the edges along it, for edge loads).
    Segment {
        a: [f64; 2],
        b: [f64; 2],
        #[serde(default)]
        tol: Option<f64>,
    },
    /// Nodes inside the axis-aligned box.
    Window { min: [f64; 2], max: [f64; 2] },
    /// Nodes within `radius` of a point (e.g. a bolt hole's edge: centre and hole radius + tol).
    Circle {
        center: [f64; 2],
        radius: f64,
        #[serde(default)]
        tol: Option<f64>,
    },
}

impl Selector {
    fn check(&self) -> Result<()> {
        let ok = match self {
            Selector::Segment { a, b, tol } => finite(a) && finite(b) && tol.is_none_or(|t| t.is_finite() && t >= 0.0),
            Selector::Window { min, max } => finite(min) && finite(max),
            Selector::Circle { center, radius, tol } => {
                finite(center) && radius.is_finite() && *radius >= 0.0 && tol.is_none_or(|t| t.is_finite() && t >= 0.0)
            }
        };
        if ok { Ok(()) } else { Err(FeaError::Input("a selector has a non-finite or negative value".into())) }
    }
    /// Is the point selected? `dtol` is the default tolerance (a small fraction of the model size).
    pub fn contains(&self, p: [f64; 2], dtol: f64) -> bool {
        self.contains_slack(p, dtol, 0.0)
    }
    /// [`Selector::contains`] with `slack` added to whichever tolerance applies.
    pub fn contains_slack(&self, p: [f64; 2], dtol: f64, slack: f64) -> bool {
        let dtol = dtol + slack;
        match self {
            Selector::Segment { a, b, tol } => dist_to_segment(p, *a, *b) <= tol.map_or(dtol, |t| t + slack),
            Selector::Window { min, max } => {
                let (x0, x1) = (min[0].min(max[0]), min[0].max(max[0]));
                let (y0, y1) = (min[1].min(max[1]), min[1].max(max[1]));
                p[0] >= x0 - dtol && p[0] <= x1 + dtol && p[1] >= y0 - dtol && p[1] <= y1 + dtol
            }
            // A drawn circle reaches the solver as a polygon whose split points sit up to a
            // sagitta inside it, so the default tolerance is at least 1% of the radius.
            Selector::Circle { center, radius, tol } => {
                ((p[0] - center[0]).hypot(p[1] - center[1]) - radius).abs() <= tol.map_or(dtol.max(radius * 0.01 + slack), |t| t + slack)
            }
        }
    }
}

/// A support: fixes the X and/or Y displacement of the selected nodes.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Support {
    pub at: Selector,
    #[serde(default = "yes")]
    pub x: bool,
    #[serde(default = "yes")]
    pub y: bool,
    #[serde(default)]
    pub label: String,
}

fn yes() -> bool {
    true
}

/// A load.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Load {
    /// Pressure on the boundary edges of the selection, acting into the material (positive
    /// pushes in, negative pulls out). Force per area.
    Pressure {
        at: Selector,
        p: f64,
        #[serde(default)]
        label: String,
    },
    /// A traction (force per area) with a fixed direction on the boundary edges of the selection.
    Traction {
        at: Selector,
        t: [f64; 2],
        #[serde(default)]
        label: String,
    },
    /// A total force spread evenly over the selected boundary edges (by length).
    Force {
        at: Selector,
        f: [f64; 2],
        #[serde(default)]
        label: String,
    },
    /// A pin in a hole pulling (or pushing) with total force `f`: a cosine bearing pressure on the
    /// half of the hole facing the load (the usual model for pin-loaded lugs and bolt holes).
    Bearing {
        center: [f64; 2],
        radius: f64,
        f: [f64; 2],
        #[serde(default)]
        label: String,
    },
    /// Body acceleration (e.g. gravity: [0, -9810] mm/s²) with `density` (mass per volume).
    Body {
        a: [f64; 2],
        density: f64,
        #[serde(default)]
        label: String,
    },
    /// The selected nodes moved by `u` (a roller or mandrel setting them): the directions in
    /// `x`/`y` are held at factor·u while a stage's factor for this load is positive, and let go
    /// when it is 0 (the force they carried ramps off over that stage, as a tool withdrawing).
    /// With a `segment` selection, `taper` (> 0) ramps the movement linearly from 0 at each end
    /// over that length (a roller's end radius). Solved by the elastic-plastic solver.
    Displacement {
        at: Selector,
        u: [f64; 2],
        #[serde(default = "yes")]
        x: bool,
        #[serde(default = "yes")]
        y: bool,
        #[serde(default)]
        taper: f64,
        #[serde(default)]
        label: String,
    },
}

impl Load {
    fn check(&self) -> Result<()> {
        let ok = match self {
            Load::Pressure { at, p, .. } => at.check().is_ok() && p.is_finite(),
            Load::Traction { at, t, .. } | Load::Force { at, f: t, .. } => at.check().is_ok() && finite(t),
            Load::Bearing { center, radius, f, .. } => finite(center) && finite(f) && radius.is_finite() && *radius > 0.0,
            Load::Body { a, density, .. } => finite(a) && density.is_finite(),
            Load::Displacement { at, u, x, y, taper, .. } => at.check().is_ok() && finite(u) && taper.is_finite() && *taper >= 0.0 && (*x || *y),
        };
        if ok { Ok(()) } else { Err(FeaError::Input("a load has a non-finite value".into())) }
    }
    pub fn label(&self) -> &str {
        match self {
            Load::Pressure { label, .. }
            | Load::Traction { label, .. }
            | Load::Force { label, .. }
            | Load::Bearing { label, .. }
            | Load::Body { label, .. }
            | Load::Displacement { label, .. } => label,
        }
    }
}

/// A complete study: geometry, material, analysis type, mesh size, supports and loads.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Study {
    pub name: String,
    /// Closed loops (first point not repeated). Holes are loops inside others; nesting is by
    /// parity, so orientation does not matter.
    pub loops: Vec<Vec<[f64; 2]>>,
    pub analysis: Analysis,
    /// Plate thickness (plane stress) or depth (plane strain). Ignored for axisymmetric.
    pub thickness: f64,
    pub material: Material,
    /// Target element edge length. `None` = 1/30 of the model's larger extent.
    #[serde(default)]
    pub mesh_size: Option<f64>,
    #[serde(default)]
    pub supports: Vec<Support>,
    #[serde(default)]
    pub loads: Vec<Load>,
    /// Load stages and Newton settings for an elastic-plastic solve ([`solve_nonlinear`]).
    #[serde(default)]
    pub nonlinear: Option<Nonlinear>,
    /// Regions with their own material (elements whose centroid is in the window); the last
    /// matching zone wins, `material` elsewhere.
    #[serde(default)]
    pub zones: Vec<Zone>,
    /// Windows meshed finer than `mesh_size` (the mesh grades out from them).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub refine: Vec<Refine>,
    /// Contact between boundaries of separate bodies (solved by [`solve_nonlinear`]).
    #[serde(default)]
    pub contacts: Vec<Contact>,
    /// Temperatures and the stress-free reference temperature (thermal strain).
    #[serde(default)]
    pub thermal: Option<Thermal>,
    /// How curves drawn as points are meshed: runs of points on one circle as the true circle
    /// (`arcs`, the default), or every loop as its straight facets (`asDrawn`). See [`curves`].
    #[serde(default, skip_serializing_if = "Curves::is_default")]
    pub curves: Curves,
}

/// A window meshed with elements of about `size`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Refine {
    /// `[min, max]` corners.
    pub window: [[f64; 2]; 2],
    pub size: f64,
}

/// A region with its own material.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Zone {
    /// `[min, max]` corners; elements whose centroid lies inside take `material`.
    pub window: [[f64; 2]; 2],
    pub material: Material,
    #[serde(default)]
    pub label: String,
}

/// Frictionless contact: nodes on the `slave` boundary may not pass through the `master`
/// boundary (node-to-segment, penalty, small sliding, evaluated on the deformed shape).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Contact {
    pub slave: Selector,
    pub master: Selector,
    /// Penalty stiffness as a multiple of E / (element size). Default 100.
    #[serde(default)]
    pub penalty: Option<f64>,
    #[serde(default)]
    pub label: String,
}

impl Study {
    pub fn new(name: impl Into<String>, loops: Vec<Vec<[f64; 2]>>, analysis: Analysis, material: Material) -> Study {
        Study {
            name: name.into(),
            loops,
            analysis,
            thickness: 1.0,
            material,
            mesh_size: None,
            supports: Vec::new(),
            loads: Vec::new(),
            nonlinear: None,
            zones: Vec::new(),
            refine: Vec::new(),
            contacts: Vec::new(),
            thermal: None,
            curves: Curves::Arcs,
        }
    }

    /// Checks the study for bad numbers before meshing.
    pub fn check(&self) -> Result<()> {
        for r in &self.refine {
            if !(finite(&r.window[0]) && finite(&r.window[1]) && r.size.is_finite() && r.size > 0.0) {
                return Err(FeaError::Input("a refinement window needs finite corners and a positive size".into()));
            }
            if r.size < self.size() * 1e-5 {
                return Err(FeaError::Input("a refinement size is too small for the profile (below 1/100000 of its size)".into()));
            }
        }
        self.material.check()?;
        if !(self.thickness.is_finite() && self.thickness > 0.0) {
            return Err(FeaError::Input("thickness must be a positive number".into()));
        }
        if self.mesh_size.is_some_and(|h| !(h.is_finite() && h > 0.0)) {
            return Err(FeaError::Input("mesh size must be a positive number".into()));
        }
        let n: usize = self.loops.iter().map(Vec::len).sum();
        if n > MAX_PROFILE_VERTICES {
            return Err(FeaError::Input(format!("the profile has {n} vertices; the limit is {MAX_PROFILE_VERTICES}")));
        }
        if self.loops.iter().flatten().any(|p| !finite(p)) {
            return Err(FeaError::Input("the profile has a non-finite coordinate".into()));
        }
        if self.analysis == Analysis::Axisymmetric && self.loops.iter().flatten().any(|p| p[0] < -self.size() * 1e-9) {
            return Err(FeaError::Input("an axisymmetric profile must lie at x >= 0 (x is the radius, Y the axis)".into()));
        }
        for s in &self.supports {
            s.at.check()?;
        }
        for z in &self.zones {
            z.material.check()?;
            if !(finite(&z.window[0]) && finite(&z.window[1])) {
                return Err(FeaError::Input("a material zone's window has a non-finite corner".into()));
            }
        }
        if let Some(th) = &self.thermal {
            th.check()?;
        }
        for c in &self.contacts {
            c.slave.check()?;
            c.master.check()?;
            if c.penalty.is_some_and(|k| !(k.is_finite() && k > 0.0)) {
                return Err(FeaError::Input("a contact penalty must be positive".into()));
            }
        }
        for l in &self.loads {
            l.check()?;
        }
        Ok(())
    }

    /// The larger extent of the profile.
    pub fn size(&self) -> f64 {
        let (mut x0, mut y0, mut x1, mut y1) = (f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY);
        for p in self.loops.iter().flatten() {
            x0 = x0.min(p[0]);
            y0 = y0.min(p[1]);
            x1 = x1.max(p[0]);
            y1 = y1.max(p[1]);
        }
        if x1 >= x0 { (x1 - x0).max(y1 - y0) } else { 0.0 }
    }

    /// The material of an element with centroid `c`.
    pub fn material_at(&self, c: [f64; 2]) -> &Material {
        self.zones
            .iter()
            .rev()
            .find(|z| {
                let (lo, hi) = (z.window[0], z.window[1]);
                c[0] >= lo[0].min(hi[0]) && c[0] <= lo[0].max(hi[0]) && c[1] >= lo[1].min(hi[1]) && c[1] <= lo[1].max(hi[1])
            })
            .map(|z| &z.material)
            .unwrap_or(&self.material)
    }

    /// True when the study needs the nonlinear solver: a hardening law or contact.
    pub fn is_nonlinear(&self) -> bool {
        !self.contacts.is_empty()
            || self.material.hardening.is_some()
            || self.zones.iter().any(|z| z.material.hardening.is_some())
            || self.loads.iter().any(|l| matches!(l, Load::Displacement { .. }))
    }

    pub fn effective_mesh_size(&self) -> f64 {
        self.mesh_size.unwrap_or(self.size() / 30.0)
    }
}

fn finite(p: &[f64; 2]) -> bool {
    p[0].is_finite() && p[1].is_finite()
}

pub(crate) fn dist_to_segment(p: [f64; 2], a: [f64; 2], b: [f64; 2]) -> f64 {
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let l2 = dx * dx + dy * dy;
    let t = if l2 > 0.0 { (((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / l2).clamp(0.0, 1.0) } else { 0.0 };
    (p[0] - a[0] - t * dx).hypot(p[1] - a[1] - t * dy)
}
