//! Sweeping a 2D T6 mesh into an 18-node wedge mesh.
//!
//! Node planes: `2·layers + 1` copies of the profile's nodes (corner and mid planes alternate);
//! a full revolve has `2·segments` planes and wraps around. Node `k` of the profile on plane `p`
//! is `p·n + k`. Wedge node `j·6 + k` is profile-element node `k` on plane `2·layer + j`.

// Small fixed-size vector arithmetic reads best as index loops.
#![allow(clippy::needless_range_loop)]

use serde::{Deserialize, Serialize};

use super::{MAX_NODES_3D, Study3, Sweep, cross};
use crate::mesh::{Mesh, mesh_profile};
use crate::{FeaError, Result};

/// Where a boundary face came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum FaceKind {
    /// Swept from profile boundary edge `edge` (an index into the profile's `boundary`).
    Side {
        edge: usize,
    },
    Start,
    End,
    /// On B-rep face `face` of an imported part.
    Brep {
        face: u32,
    },
}

/// A boundary face: a 9-node quadrilateral (side; node `j·3 + i` is edge node `i` on plane
/// `j` of its layer) or a 6-node triangle (cap; profile element node order).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Face {
    pub nodes: Vec<usize>,
    pub kind: FaceKind,
    /// +1 when the parametric normal (∂x/∂s × ∂x/∂t) points out of the solid, −1 when in.
    pub sign: f64,
}

/// A swept mesh.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Mesh3 {
    pub nodes: Vec<[f64; 3]>,
    pub elements: Vec<[usize; 18]>,
    /// Quadratic tetrahedra (a meshed part); see [`super::tet`] for the node order.
    #[serde(default)]
    pub tets: Vec<[usize; 10]>,
    pub faces: Vec<Face>,
    /// The profile mesh it was swept from.
    pub profile: Mesh,
    /// Distinct node planes.
    pub planes: usize,
    pub closed: bool,
    pub warnings: Vec<String>,
}

impl Mesh3 {
    /// The plane index of node `i`.
    pub fn plane_of(&self, i: usize) -> usize {
        i / self.profile.nodes.len().max(1)
    }
    /// The profile node of node `i`.
    pub fn profile_node(&self, i: usize) -> usize {
        i % self.profile.nodes.len().max(1)
    }
}

/// The position of profile point `p` on sweep parameter `t` ∈ [0, 1].
pub(crate) fn place(sweep: &Sweep, p: [f64; 2], t: f64) -> [f64; 3] {
    match *sweep {
        Sweep::Extrude { depth, .. } => [p[0], p[1], depth * t],
        Sweep::Revolve { angle, .. } => {
            let th = angle.to_radians() * t;
            [p[0] * th.cos(), p[1], p[0] * th.sin()]
        }
    }
}

/// Meshes the profile and sweeps it.
pub fn sweep_mesh(study: &Study3) -> Result<Mesh3> {
    study.check()?;
    if let Some(part) = &study.part {
        return super::tetmesh::mesh_part_refined(part, study.element_size(), &study.refine);
    }
    let profile = mesh_profile(&study.profile())?;
    sweep_profile(study, profile)
}

/// Sweeps an existing profile mesh.
pub fn sweep_profile(study: &Study3, profile: Mesh) -> Result<Mesh3> {
    let sweep = study.sweep;
    let n = profile.nodes.len();
    let layers = sweep.layers() as usize;
    let closed = sweep.closed();
    if let Sweep::Revolve { .. } = sweep {
        let tol = study.size() * 1e-9;
        if profile.nodes.iter().any(|p| p[0] <= tol) {
            return Err(FeaError::Input(
                "a revolved profile must stay off the axis (every point at x > 0); a solid that reaches the axis is not available yet".into(),
            ));
        }
    }
    // Distinct planes: 2L + 1, or 2L for a full ring (the last plane is the first).
    let planes = if closed { 2 * layers } else { 2 * layers + 1 };
    let total = planes.checked_mul(n).ok_or_else(|| FeaError::Input("the mesh is too large".into()))?;
    if total > MAX_NODES_3D {
        return Err(FeaError::Input(format!(
            "the solid would have {total} nodes; the limit is {MAX_NODES_3D}. Use a larger mesh size or fewer layers"
        )));
    }
    let span = (2 * layers) as f64;
    let mut nodes = Vec::with_capacity(total);
    for p in 0..planes {
        let t = p as f64 / span;
        nodes.extend(profile.nodes.iter().map(|q| place(&sweep, *q, t)));
    }
    let node = |plane: usize, k: usize| (plane % planes) * n + k;
    let mut elements = Vec::with_capacity(profile.elements.len() * layers);
    for l in 0..layers {
        for e in &profile.elements {
            let mut w = [0usize; 18];
            for j in 0..3 {
                for k in 0..6 {
                    w[j * 6 + k] = node(2 * l + j, e[k]);
                }
            }
            elements.push(w);
        }
    }
    let mut faces = Vec::new();
    for (bi, b) in profile.boundary.iter().enumerate() {
        for l in 0..layers {
            let mut f = Vec::with_capacity(9);
            for j in 0..3 {
                for i in 0..3 {
                    f.push(node(2 * l + j, b[i]));
                }
            }
            faces.push(Face { nodes: f, kind: FaceKind::Side { edge: bi }, sign: 1.0 });
        }
    }
    if !closed {
        for e in &profile.elements {
            faces.push(Face { nodes: e.iter().map(|k| node(0, *k)).collect(), kind: FaceKind::Start, sign: -1.0 });
            faces.push(Face { nodes: e.iter().map(|k| node(2 * layers, *k)).collect(), kind: FaceKind::End, sign: 1.0 });
        }
    }
    let mut m = Mesh3 { nodes, elements, tets: Vec::new(), faces, warnings: profile.warnings.clone(), profile, planes, closed };
    orient(&mut m)?;
    Ok(m)
}

/// Makes every wedge right-handed (positive Jacobian), flipping its plane order if not, and
/// checks the side faces' outward sense against the element they bound.
fn orient(m: &mut Mesh3) -> Result<()> {
    for w in &mut m.elements {
        let xyz: [[f64; 3]; 18] = std::array::from_fn(|i| m.nodes[w[i]]);
        let d = super::wedge::det_at(&xyz, 1.0 / 3.0, 1.0 / 3.0, 0.0);
        if !d.is_finite() || d == 0.0 {
            return Err(FeaError::Mesh("a degenerate swept element".into()));
        }
        if d < 0.0 {
            for k in 0..6 {
                w.swap(k, 12 + k);
            }
        }
    }
    // The side-face sense follows from the profile's counter-clockwise boundary and the sweep
    // direction; verify it on one face so a wrong assumption fails loudly in tests.
    if let Some(f) = m.faces.iter().find(|f| matches!(f.kind, FaceKind::Side { .. })) {
        let p = |i: usize| m.nodes[f.nodes[i]];
        let ts = super::sub(p(5), p(3));
        let tt = super::sub(p(7), p(1));
        let n = cross(ts, tt);
        // The profile centroid side: the mid-plane node of the edge's element interior.
        let c = super::sub(p(4), centroid_near(m, f));
        if super::dot(n, c) < 0.0 {
            for f in &mut m.faces {
                if matches!(f.kind, FaceKind::Side { .. }) {
                    f.sign = -f.sign;
                }
            }
        }
    }
    Ok(())
}

/// The centroid of the element that owns side face `f`.
fn centroid_near(m: &Mesh3, f: &Face) -> [f64; 3] {
    let target = f.nodes[4];
    for w in &m.elements {
        if w.contains(&target) && w.contains(&f.nodes[0]) {
            let mut c = [0.0; 3];
            for i in w {
                for k in 0..3 {
                    c[k] += m.nodes[*i][k] / 18.0;
                }
            }
            return c;
        }
    }
    m.nodes[target]
}
