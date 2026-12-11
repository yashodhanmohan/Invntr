//! Nonlinear (elastic-plastic) statics of 2D sections: load stages, Newton–Raphson with the
//! consistent tangent, increment cutting, and results at the end of every stage.
//!
//! A stage ramps every load's factor linearly from where the previous stage left it to the
//! stage's target in `increments` steps, so "load to full, then unload" is two stages and the
//! second leaves the residual stresses. Plane strain and axisymmetric sections only: plane stress
//! needs a different return algorithm and is refused.

// Small fixed-size matrix arithmetic reads best as index loops.
#![allow(clippy::needless_range_loop)]

use faer::linalg::solvers::Solve;
use faer::sparse::{SparseColMat, Triplet};
use faer::{Mat, Side};
use serde::{Deserialize, Serialize};

use crate::element::{GAUSS6, NODE_XI, bmat, factor};
use crate::mesh::{Mesh, mesh_profile};
use crate::plastic::{PointState, update};
use crate::{Analysis, FeaError, Result, Study};

/// Most increments in one solve, cuts included.
pub const MAX_INCREMENTS: u32 = 2_000;

/// One load stage.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Stage {
    #[serde(default)]
    pub name: String,
    /// Target factor for each load, in the study's load order (a missing entry keeps 0).
    pub factors: Vec<f64>,
    /// Increments to get there.
    #[serde(default = "ten")]
    pub increments: u32,
    /// Target thermal factor: temperatures are T_ref + factor·(T_field − T_ref). Absent keeps the
    /// previous stage's; when no stage sets it, the temperature field applies from the start.
    #[serde(default)]
    pub thermal: Option<f64>,
}

fn ten() -> u32 {
    10
}

/// Nonlinear solution settings.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Nonlinear {
    /// Load stages; empty = one stage ramping every load to 1 in 10 increments.
    #[serde(default)]
    pub stages: Vec<Stage>,
    /// Newton iterations allowed per increment before the increment is halved.
    #[serde(default = "twenty_five")]
    pub max_iterations: u32,
    /// Convergence: residual norm below `tolerance` × the largest external load norm (1e-5).
    #[serde(default = "tol")]
    pub tolerance: f64,
}

fn twenty_five() -> u32 {
    25
}
/// 1e-5 of the largest external load norm: far tighter than engineering codes use (CalculiX's
/// default is about 5e-3 on the average force), loose enough that the small-sliding contact
/// tangent's linear convergence still meets it.
fn tol() -> f64 {
    1e-5
}

impl Default for Nonlinear {
    fn default() -> Self {
        Nonlinear { stages: Vec::new(), max_iterations: 25, tolerance: 1e-5 }
    }
}

/// Fields at the end of a stage. Arrays are per node.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StageResult {
    pub name: String,
    pub factors: Vec<f64>,
    pub displacement: Vec<[f64; 2]>,
    /// `[σx, σy, τxy, σ3]` (σ3 = σθ axisymmetric, σz plane strain), recovered from the
    /// integration points.
    pub stress: Vec<[f64; 4]>,
    pub von_mises: Vec<f64>,
    /// Equivalent plastic strain.
    pub plastic_strain: Vec<f64>,
    pub max_von_mises: f64,
    pub max_von_mises_at: [f64; 2],
    pub max_plastic_strain: f64,
    pub max_displacement: f64,
    /// Newton iterations of each increment of the stage.
    pub iterations: Vec<u32>,
    /// Support reactions (sums X, Y) at the end of the stage.
    pub reactions: [f64; 2],
    /// Applied loads (sums X, Y) at the end of the stage.
    pub applied: [f64; 2],
    /// |applied + reactions| / the sum of nodal load magnitudes (0 when unloaded).
    pub equilibrium_error: f64,
    /// Contact pressure per node: the compressive normal stress at the slave surface where it
    /// touches (0 off contact). Smoother than the penalty pressure on non-matching meshes.
    #[serde(default)]
    pub contact_pressure: Vec<f64>,
    /// The penalty contact pressure at the slave nodes (diagnostic; oscillates between corner
    /// and midside nodes where the two meshes do not match).
    #[serde(default)]
    pub penalty_pressure: Vec<f64>,
    #[serde(default)]
    pub max_contact_pressure: f64,
    /// Temperature per node at the end of the stage (thermal studies).
    #[serde(default)]
    pub temperature: Vec<f64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NlResults {
    pub mesh: Mesh,
    pub stages: Vec<StageResult>,
    pub increments: u32,
    pub cuts: u32,
    pub warnings: Vec<String>,
}

impl StageResult {
    /// The stage as linear-style results, so plots, probes and reports read it the same way.
    pub fn to_results(&self, study: &Study, mesh: &Mesh) -> crate::Results {
        let n = mesh.nodes.len();
        let ivm = (0..n).max_by(|a, b| self.von_mises[*a].total_cmp(&self.von_mises[*b])).unwrap_or(0);
        let idisp = (0..n).max_by(|a, b| {
            let (p, q) = (self.displacement[*a], self.displacement[*b]);
            p[0].hypot(p[1]).total_cmp(&q[0].hypot(q[1]))
        });
        let (mut pmax, mut pmin) = (f64::NEG_INFINITY, f64::INFINITY);
        for s in &self.stress {
            let (p1, p2) = crate::principal(*s);
            pmax = pmax.max(p1.max(s[3]));
            pmin = pmin.min(p2.min(s[3]));
        }
        let at = |i: usize| mesh.nodes.get(i).copied().unwrap_or([0.0; 2]);
        let summary = crate::solve::Summary {
            nodes: n,
            elements: mesh.elements.len(),
            dofs: 2 * n,
            free_dofs: 0,
            min_angle_deg: mesh.min_angle_deg,
            max_von_mises: self.max_von_mises,
            max_von_mises_at: self.max_von_mises_at,
            max_von_mises_free: self.max_von_mises,
            max_von_mises_free_at: at(ivm),
            max_principal: pmax,
            min_principal: pmin,
            max_displacement: self.max_displacement,
            max_displacement_at: idisp.map(at).unwrap_or([0.0; 2]),
            applied: self.applied,
            reactions: self.reactions,
            equilibrium_error: self.equilibrium_error,
            residual: 0.0,
            safety_factor: None,
            warnings: Vec::new(),
            convergence: crate::Convergence::not_checked(
                "elastic-plastic and contact studies are not checked yet; refine the mesh and compare by hand",
            ),
        };
        let _ = study;
        crate::Results {
            mesh: mesh.clone(),
            displacement: self.displacement.clone(),
            stress: self.stress.clone(),
            von_mises: self.von_mises.clone(),
            plastic_strain: Some(self.plastic_strain.clone()),
            contact_pressure: if self.contact_pressure.is_empty() { None } else { Some(self.contact_pressure.clone()) },
            temperature: if self.temperature.is_empty() { None } else { Some(self.temperature.clone()) },
            summary,
        }
    }
}

fn coords(m: &Mesh, e: &[usize; 6]) -> [[f64; 2]; 6] {
    std::array::from_fn(|i| m.nodes[e[i]])
}

fn dofs(e: &[usize; 6]) -> [usize; 12] {
    std::array::from_fn(|i| 2 * e[i / 2] + i % 2)
}

/// 2D strain `[εx, εy, γxy, ε3]` to 3D Voigt `[xx, yy, zz, xy, yz, zx]`.
fn to3(e: [f64; 4]) -> [f64; 6] {
    [e[0], e[1], e[3], e[2], 0.0, 0.0]
}
/// Back from 3D Voigt to the 2D order.
const MAP: [usize; 4] = [0, 1, 3, 2];

/// The internal force vector and (optionally) the tangent triplets at displacement `u`, with the
/// trial states of every integration point.
struct Assembly {
    fint: Vec<f64>,
    trips: Vec<(usize, usize, f64)>,
    states: Vec<[PointState; 6]>,
    stress: Vec<[[f64; 4]; 6]>,
    /// Contact pressure per node (slave nodes in contact).
    pressure: Vec<f64>,
}

#[allow(clippy::too_many_arguments)]
fn assemble(
    study: &Study,
    mesh: &Mesh,
    mats: &[&crate::Material],
    contacts: &[ContactSet],
    active: &[Vec<bool>],
    pairing: &[Vec<Option<(usize, f64)>>],
    thermal: Option<(&[f64], f64, f64)>,
    u: &[f64],
    committed: &[[PointState; 6]],
    tangent: bool,
) -> Result<Assembly> {
    let axi = study.analysis == Analysis::Axisymmetric;
    let mut fint = vec![0.0; u.len()];
    let mut trips = Vec::with_capacity(if tangent { mesh.elements.len() * 144 } else { 0 });
    let mut states = Vec::with_capacity(mesh.elements.len());
    let mut stress = Vec::with_capacity(mesh.elements.len());
    for (ei, e) in mesh.elements.iter().enumerate() {
        let xy = coords(mesh, e);
        let d = dofs(e);
        let ue: [f64; 12] = std::array::from_fn(|i| u[d[i]]);
        let mut ke = [[0.0; 12]; 12];
        let mut fe = [0.0; 12];
        let mut st_e = [PointState::default(); 6];
        let mut sg_e = [[0.0; 4]; 6];
        for (g, &(xi, eta, w)) in GAUSS6.iter().enumerate() {
            let bm = bmat(&xy, xi, eta, axi).ok_or_else(|| FeaError::Mesh("a degenerate element".into()))?;
            let mut eps = [0.0; 4];
            for r in 0..4 {
                eps[r] = (0..12).map(|c| bm.b[r][c] * ue[c]).sum();
            }
            let (mat, eth) = match thermal {
                Some((temps, reference, theta)) => {
                    let te: [f64; 6] = std::array::from_fn(|k| temps[e[k]]);
                    let tg = reference + theta * (crate::thermal::at_point(&te, xi, eta) - reference);
                    let m = if mats[ei].curves.is_some() { std::borrow::Cow::Owned(mats[ei].at(tg)) } else { std::borrow::Cow::Borrowed(mats[ei]) };
                    let eth = crate::thermal::strain6(&m, tg, reference);
                    (m, eth)
                }
                None => (std::borrow::Cow::Borrowed(mats[ei]), [0.0; 6]),
            };
            let e6 = to3(eps);
            let mech: [f64; 6] = std::array::from_fn(|i| e6[i] - eth[i]);
            let up = update(&mat, &mech, &committed[ei][g]);
            let s4: [f64; 4] = std::array::from_fn(|i| up.stress[MAP[i]]);
            let dv = w * 0.5 * bm.det * factor(study.analysis, study.thickness, bm.x);
            for c in 0..12 {
                fe[c] += (0..4).map(|r| bm.b[r][c] * s4[r]).sum::<f64>() * dv;
            }
            if tangent {
                let mut db = [[0.0; 12]; 4];
                for r in 0..4 {
                    for c in 0..12 {
                        db[r][c] = (0..4).map(|q| up.tangent[MAP[r]][MAP[q]] * bm.b[q][c]).sum();
                    }
                }
                for i in 0..12 {
                    for j in 0..12 {
                        ke[i][j] += dv * (0..4).map(|q| bm.b[q][i] * db[q][j]).sum::<f64>();
                    }
                }
            }
            st_e[g] = up.state;
            sg_e[g] = [up.stress[0], up.stress[1], up.stress[3], up.stress[2]];
        }
        for i in 0..12 {
            fint[d[i]] += fe[i];
            if tangent {
                for j in 0..12 {
                    trips.push((d[i], d[j], ke[i][j]));
                }
            }
        }
        states.push(st_e);
        stress.push(sg_e);
    }
    let mut press = vec![(0.0, 0.0); mesh.nodes.len()];
    for (ci, c) in contacts.iter().enumerate() {
        let pts = c.points(mesh, u, pairing.get(ci).map(Vec::as_slice));
        let act: Vec<bool> = match active.get(ci) {
            Some(a) => a.clone(),
            None => pts.iter().map(|p| p.as_ref().is_some_and(|p| p.gap < 0.0)).collect(),
        };
        c.add(&pts, &act, &mut fint, if tangent { Some(&mut trips) } else { None }, &mut press);
    }
    let pressure = press.iter().map(|(v, w)| if *w > 0.0 { v / w } else { 0.0 }).collect();
    Ok(Assembly { fint, trips, states, stress, pressure })
}

/// A contact pair ready for assembly: the slave boundary's edges, integrated at three Gauss
/// points each, against master sub-segments (corner–midside halves of the master boundary edges,
/// in their outward sense). Integrating the penalty along the slave edges (rather than at nodes)
/// gives a smooth pressure on quadratic elements.
pub(crate) struct ContactSet {
    slave: Vec<[usize; 3]>,
    master: Vec<(usize, usize)>,
    /// Penalty per area (force / length³).
    k: f64,
    /// Farthest a slave point may be from a master segment to be paired with it.
    reach: f64,
    analysis: Analysis,
    thickness: f64,
}

/// A slave integration point and its pairing.
pub(crate) struct CPoint {
    nodes: [usize; 3],
    n: [f64; 3],
    /// Gauss weight × edge length × (2πr or thickness), on the undeformed shape.
    w: f64,
    m: (usize, usize),
    /// Index of the master segment (for freezing the pairing).
    seg: usize,
    t: f64,
    normal: [f64; 2],
    gap: f64,
}

const G3E: [(f64, f64); 3] = [(-0.774_596_669_241_483_4, 5.0 / 9.0), (0.0, 8.0 / 9.0), (0.774_596_669_241_483_4, 5.0 / 9.0)];

impl ContactSet {
    fn new(study: &Study, mesh: &Mesh, c: &crate::Contact, dtol: f64) -> Result<ContactSet> {
        let slave: Vec<[usize; 3]> = crate::solve::selected_edges(mesh, &c.slave, dtol).into_iter().copied().collect();
        let master_edges = crate::solve::selected_edges(mesh, &c.master, dtol);
        if slave.is_empty() || master_edges.is_empty() {
            return Err(FeaError::Input(format!(
                "contact \"{}\": the {} side selects no boundary edges",
                c.label,
                if slave.is_empty() { "slave" } else { "master" }
            )));
        }
        let master: Vec<(usize, usize)> = master_edges.iter().flat_map(|e| [(e[0], e[1]), (e[1], e[2])]).collect();
        let h = study.effective_mesh_size();
        let e_min = study.zones.iter().map(|z| z.material.e).fold(study.material.e, f64::min);
        Ok(ContactSet {
            slave,
            master,
            k: c.penalty.unwrap_or(100.0) * e_min / h,
            reach: 2.0 * h,
            analysis: study.analysis,
            thickness: study.thickness,
        })
    }

    /// Every slave integration point, paired with its closest master segment on the deformed
    /// shape (`None` when no segment is within reach).
    /// With `pairing`, each point keeps the master segment and position it had (a smooth
    /// function of the displacements, for Newton's final iterations); without, it searches.
    fn points(&self, mesh: &Mesh, u: &[f64], pairing: Option<&[Option<(usize, f64)>]>) -> Vec<Option<CPoint>> {
        let x = |i: usize| [mesh.nodes[i][0] + u[2 * i], mesh.nodes[i][1] + u[2 * i + 1]];
        let mut out = Vec::with_capacity(self.slave.len() * 3);
        for e in &self.slave {
            let (x0, xm, x1) = (mesh.nodes[e[0]], mesh.nodes[e[1]], mesh.nodes[e[2]]);
            let (y0, ym, y1) = (x(e[0]), x(e[1]), x(e[2]));
            for (s, gw) in G3E {
                let n = [0.5 * s * (s - 1.0), 1.0 - s * s, 0.5 * s * (s + 1.0)];
                let dn = [s - 0.5, -2.0 * s, s + 0.5];
                let jac = (dn[0] * x0[0] + dn[1] * xm[0] + dn[2] * x1[0]).hypot(dn[0] * x0[1] + dn[1] * xm[1] + dn[2] * x1[1]);
                let r0 = n[0] * x0[0] + n[1] * xm[0] + n[2] * x1[0];
                let w = gw * jac * factor(self.analysis, self.thickness, r0);
                let xs = [n[0] * y0[0] + n[1] * ym[0] + n[2] * y1[0], n[0] * y0[1] + n[1] * ym[1] + n[2] * y1[1]];
                if let Some(pair) = pairing {
                    let fixed = pair.get(out.len()).copied().flatten().and_then(|(si, t)| {
                        let &(m1, m2) = self.master.get(si)?;
                        let (a, b) = (x(m1), x(m2));
                        let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
                        let l = dx.hypot(dy);
                        if l <= 0.0 {
                            return None;
                        }
                        let nr = [dy / l, -dx / l];
                        let p = [a[0] + t * dx, a[1] + t * dy];
                        Some(CPoint { nodes: *e, n, w, m: (m1, m2), seg: si, t, normal: nr, gap: (xs[0] - p[0]) * nr[0] + (xs[1] - p[1]) * nr[1] })
                    });
                    out.push(fixed);
                    continue;
                }
                let mut best: Option<(f64, usize, f64, [f64; 2], f64)> = None;
                for (si, &(m1, m2)) in self.master.iter().enumerate() {
                    let (a, b) = (x(m1), x(m2));
                    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
                    let l2 = dx * dx + dy * dy;
                    if l2 <= 0.0 {
                        continue;
                    }
                    let t = (((xs[0] - a[0]) * dx + (xs[1] - a[1]) * dy) / l2).clamp(0.0, 1.0);
                    let p = [a[0] + t * dx, a[1] + t * dy];
                    let dist = (xs[0] - p[0]).hypot(xs[1] - p[1]);
                    if dist > self.reach || best.is_some_and(|bb| dist >= bb.0) {
                        continue;
                    }
                    let l = l2.sqrt();
                    let nr = [dy / l, -dx / l];
                    best = Some((dist, si, t, nr, (xs[0] - p[0]) * nr[0] + (xs[1] - p[1]) * nr[1]));
                }
                out.push(best.map(|(_, si, t, normal, gap)| CPoint { nodes: *e, n, w, m: self.master[si], seg: si, t, normal, gap }));
            }
        }
        out
    }

    /// Adds the penalty forces (and tangent) of the active points; accumulates the pressure
    /// projected to the slave nodes into `press` (value, weight).
    fn add(
        &self,
        pts: &[Option<CPoint>],
        active: &[bool],
        fint: &mut [f64],
        mut trips: Option<&mut Vec<(usize, usize, f64)>>,
        press: &mut [(f64, f64)],
    ) {
        for (gi, cp) in pts.iter().enumerate() {
            let Some(cp) = cp else { continue };
            for (k, nk) in cp.nodes.iter().zip(cp.n) {
                press[*k].1 += nk * cp.w;
            }
            if !active.get(gi).copied().unwrap_or(false) {
                continue;
            }
            let kw = self.k * cp.w;
            // ∂g/∂u: slave nodes N_k·n, master ends −(1−t)·n and −t·n (small sliding).
            let nodes = [cp.nodes[0], cp.nodes[1], cp.nodes[2], cp.m.0, cp.m.1];
            let wts = [cp.n[0], cp.n[1], cp.n[2], -(1.0 - cp.t), -cp.t];
            for (ni, wi) in nodes.iter().zip(wts) {
                for c in 0..2 {
                    fint[2 * ni + c] += kw * cp.gap * wi * cp.normal[c];
                }
            }
            if let Some(tr) = trips.as_deref_mut() {
                for (ni, wi) in nodes.iter().zip(wts) {
                    for (nj, wj) in nodes.iter().zip(wts) {
                        for c in 0..2 {
                            for d in 0..2 {
                                tr.push((2 * ni + c, 2 * nj + d, kw * wi * wj * cp.normal[c] * cp.normal[d]));
                            }
                        }
                    }
                }
            }
            let p = (-self.k * cp.gap).max(0.0);
            for (k, nk) in cp.nodes.iter().zip(cp.n) {
                press[*k].0 += nk * cp.w * p;
            }
        }
    }
}

/// Solves the free-dof system K Δu = r (symmetric; full triplets).
fn linear_solve(n: usize, map: &[usize], trips: &[(usize, usize, f64)], r: &[f64]) -> Result<Vec<f64>> {
    let nfree = map.iter().filter(|m| **m != usize::MAX).count();
    let t: Vec<Triplet<usize, usize, f64>> = trips
        .iter()
        .filter_map(|(i, j, v)| {
            let (a, b) = (map[*i], map[*j]);
            (a != usize::MAX && b != usize::MAX && b <= a).then(|| Triplet::new(a, b, *v))
        })
        .collect();
    let k = SparseColMat::<usize, f64>::try_new_from_triplets(nfree, nfree, &t).map_err(|e| FeaError::Solver(format!("{e:?}")))?;
    crate::one_thread();
    let llt = k
        .sp_cholesky(Side::Lower)
        .map_err(|e| FeaError::Unrestrained(format!("the tangent is not positive definite ({e:?}): the model is unrestrained or has collapsed")))?;
    let mut rhs = Mat::<f64>::zeros(nfree, 1);
    for (g, m) in map.iter().enumerate() {
        if *m != usize::MAX {
            rhs[(*m, 0)] = r[g];
        }
    }
    let x = llt.solve(&rhs);
    let mut du = vec![0.0; n];
    for (g, m) in map.iter().enumerate() {
        if *m != usize::MAX {
            du[g] = x[(*m, 0)];
        }
    }
    Ok(du)
}

/// Solves an elastic-plastic study through its load stages.
pub fn solve_nonlinear(study: &Study) -> Result<NlResults> {
    solve_nonlinear_with(study, None)
}

/// [`solve_nonlinear`], reporting to `progress` and stopping with [`FeaError::Cancelled`] when it
/// is cancelled.
pub fn solve_nonlinear_with(study: &Study, progress: Option<&crate::Progress>) -> Result<NlResults> {
    study.check()?;
    if study.analysis == Analysis::PlaneStress {
        return Err(FeaError::Input(
            "nonlinear plane stress (plasticity, contact) is not available yet: use plane strain, axisymmetric or 3D".into(),
        ));
    }
    let settings = study.nonlinear.clone().unwrap_or_default();
    if !(settings.tolerance.is_finite() && settings.tolerance > 0.0) || settings.max_iterations == 0 {
        return Err(FeaError::Input("nonlinear settings need a positive tolerance and iteration count".into()));
    }
    let nl = study.loads.len();
    let stages = if settings.stages.is_empty() {
        vec![Stage { name: "Load".into(), factors: vec![1.0; nl], increments: 10, thermal: None }]
    } else {
        settings.stages.clone()
    };
    if stages.iter().any(|s| s.increments == 0 || s.factors.len() > nl || s.factors.iter().any(|f| !f.is_finite())) {
        return Err(FeaError::Input("each stage needs 1 or more increments and at most one finite factor per load".into()));
    }
    if stages.iter().map(|s| u64::from(s.increments)).sum::<u64>() > u64::from(MAX_INCREMENTS) {
        return Err(FeaError::Input(format!("too many increments; the limit is {MAX_INCREMENTS}")));
    }
    let mesh = mesh_profile(study)?;
    let n = 2 * mesh.nodes.len();
    let dtol = study.size().max(1e-12) * 1e-5;
    let fixed = crate::solve::fixed_dofs(study, &mesh, dtol)?;
    let mats: Vec<&crate::Material> = mesh.elements.iter().map(|e| study.material_at(crate::element_centroid(&mesh, e))).collect();
    let contacts: Vec<ContactSet> = study.contacts.iter().map(|c| ContactSet::new(study, &mesh, c, dtol)).collect::<Result<_>>()?;
    let temps = if study.thermal.is_some() { Some(crate::thermal::temperatures(study, &mesh)?) } else { None };
    let reference = study.thermal.as_ref().map(|t| t.reference).unwrap_or(0.0);
    let ctx = Ctx {
        study,
        mesh: &mesh,
        mats: &mats,
        contacts: &contacts,
        temps: temps.as_deref().map(|t| (t, reference)),
        theta: std::cell::Cell::new(0.0),
        progress,
    };
    let staged_thermal = stages.iter().any(|s| s.thermal.is_some());
    let mut theta = if staged_thermal { 0.0 } else { 1.0 };
    let mut map = vec![usize::MAX; n];
    let mut k = 0;
    for (i, m) in map.iter_mut().enumerate() {
        if !fixed[i] {
            *m = k;
            k += 1;
        }
    }
    // One external force vector per load.
    let mut fl = Vec::with_capacity(nl);
    for l in &study.loads {
        let mut f = vec![0.0; n];
        crate::solve::apply_load(study, &mesh, l, dtol, &mut f)?;
        fl.push(f);
    }
    let ext = |lam: &[f64]| -> Vec<f64> {
        let mut f = vec![0.0; n];
        for (li, fv) in fl.iter().enumerate() {
            let a = lam.get(li).copied().unwrap_or(0.0);
            if a != 0.0 {
                for (x, y) in f.iter_mut().zip(fv) {
                    *x += a * y;
                }
            }
        }
        f
    };
    // Displacement loads: the load's index and the dofs it sets with their values at factor 1.
    let disp: Vec<(usize, Vec<(usize, f64)>)> = study
        .loads
        .iter()
        .enumerate()
        .filter(|(_, l)| matches!(l, crate::Load::Displacement { .. }))
        .map(|(i, l)| Ok((i, crate::solve::prescribed(&mesh, l, dtol)?)))
        .collect::<Result<_>>()?;
    let free_norm = |v: &[f64]| v.iter().enumerate().filter(|(i, _)| !fixed[*i]).map(|(_, x)| x * x).sum::<f64>().sqrt();
    let mut fref = stages.iter().map(|s| free_norm(&ext(&s.factors))).fold(0.0f64, f64::max);
    if fref <= 0.0 && study.thermal.is_some() {
        // A thermal-only study: judge convergence against the restrained thermal load.
        let temps = crate::thermal::temperatures(study, &mesh)?;
        let reference = study.thermal.as_ref().map(|t| t.reference).unwrap_or(0.0);
        let mut f = vec![0.0; n];
        for e in &mesh.elements {
            let xy: [[f64; 2]; 6] = std::array::from_fn(|i| mesh.nodes[e[i]]);
            let te: [f64; 6] = std::array::from_fn(|k| temps[e[k]]);
            let m = crate::solve::element_material(study, &mesh, e, &te);
            crate::solve::thermal_load(study, &m, &xy, e, &te, reference, &mut f);
        }
        fref = free_norm(&f);
    }
    if fref <= 0.0 && !study.contacts.is_empty() {
        // A contact-only study (a shrink fit): judge convergence against a contact force of
        // 1e-4·E over the slave surfaces.
        let e_min = study.zones.iter().map(|z| z.material.e).fold(study.material.e, f64::min);
        fref = 1e-4 * e_min * crate::solve::total_slave_area(study, &mesh, dtol);
    }
    if fref <= 0.0 && !disp.is_empty() {
        // Only displacements: judge convergence against a stress of 1e-4·E over the moved edges.
        let e_min = study.zones.iter().map(|z| z.material.e).fold(study.material.e, f64::min);
        let area: f64 = study
            .loads
            .iter()
            .filter_map(|l| match l {
                crate::Load::Displacement { at, .. } => Some(crate::solve::selection_area(study, &mesh, at, dtol)),
                _ => None,
            })
            .sum();
        fref = 1e-4 * e_min * area;
    }
    if fref <= 0.0 {
        return Err(FeaError::Input("the stages apply no load".into()));
    }
    let mut u = vec![0.0; n];
    let mut committed = vec![[PointState::default(); 6]; mesh.elements.len()];
    let mut lam = vec![0.0; nl];
    let mut last_fint = vec![0.0; n];
    let (mut total_inc, mut cuts) = (0u32, 0u32);
    let mut out = Vec::new();
    let n_stages = stages.len();
    for (si, stage) in stages.iter().enumerate() {
        if let Some(p) = progress {
            p.update(|st| {
                st.stage = si;
                st.stages = n_stages;
                st.stage_name = stage.name.clone();
                st.fraction = 0.0;
            });
        }
        let target: Vec<f64> = (0..nl).map(|i| stage.factors.get(i).copied().unwrap_or(0.0)).collect();
        let start = lam.clone();
        // Displacements held this stage (a non-zero target) join the fixed dofs; one let go
        // (non-zero to zero) frees its dofs, and the force it carried ramps off over the stage.
        let mut sfixed = fixed.clone();
        let mut f_rel = vec![0.0; n];
        let f_start = ext(&start);
        for (li, dofs) in &disp {
            let (a, b) = (start.get(*li).copied().unwrap_or(0.0), target.get(*li).copied().unwrap_or(0.0));
            for (dof, _) in dofs {
                if b != 0.0 {
                    sfixed[*dof] = true;
                } else if a != 0.0 {
                    f_rel[*dof] = last_fint[*dof] - f_start[*dof];
                }
            }
        }
        let mut smap = vec![usize::MAX; n];
        let mut k = 0;
        for (i, m) in smap.iter_mut().enumerate() {
            if !sfixed[i] {
                *m = k;
                k += 1;
            }
        }
        let (theta0, theta1) = (theta, stage.thermal.unwrap_or(theta));
        let mut done = 0.0f64; // fraction of the stage completed
        let mut step = 1.0 / f64::from(stage.increments);
        let mut iters = Vec::new();
        let mut last_stress = Vec::new();
        let mut last_pressure = vec![0.0; mesh.nodes.len()];
        while done < 1.0 - 1e-12 {
            let to = (done + step).min(1.0);
            let lam_to: Vec<f64> = (0..nl).map(|i| start[i] + (target[i] - start[i]) * to).collect();
            ctx.theta.set(theta0 + (theta1 - theta0) * to);
            let mut fext = ext(&lam_to);
            for (x, r) in fext.iter_mut().zip(&f_rel) {
                *x += (1.0 - to) * r;
            }
            let mut u0 = u.clone();
            for (li, dofs) in &disp {
                if target.get(*li).copied().unwrap_or(0.0) != 0.0 {
                    let fac = lam_to.get(*li).copied().unwrap_or(0.0);
                    for (dof, val) in dofs {
                        u0[*dof] = fac * val;
                    }
                }
            }
            match newton(&ctx, &smap, &sfixed, &u0, &committed, &fext, fref, &settings) {
                Ok((u_new, asm, it)) => {
                    u = u_new;
                    last_fint = asm.fint;
                    committed = asm.states;
                    last_stress = asm.stress;
                    last_pressure = asm.pressure;
                    lam = lam_to;
                    theta = ctx.theta.get();
                    done = to;
                    iters.push(it);
                    total_inc += 1;
                    if let Some(p) = progress {
                        p.update(|st| {
                            st.fraction = to;
                            st.increments = total_inc;
                        });
                    }
                }
                Err(FeaError::Cancelled) => return Err(FeaError::Cancelled),
                Err(e) => {
                    step *= 0.5;
                    cuts += 1;
                    if let Some(p) = progress {
                        p.update(|st| st.cuts = cuts);
                    }
                    if step < 1.0 / f64::from(stage.increments) / 256.0 || total_inc + cuts > MAX_INCREMENTS {
                        return Err(FeaError::Solver(format!(
                            "stage \"{}\" did not converge at {:.1}% of the stage ({e}); the load may exceed the collapse load",
                            stage.name,
                            100.0 * done
                        )));
                    }
                }
            }
        }
        let fext = ext(&lam);
        let mut sr = stage_result(fref, &ctx, &u, &committed, &last_stress, &sfixed, &lam, &stage.name, iters, &fext)?;
        sr.contact_pressure = surface_pressure(&mesh, &contacts, &sr.stress, &last_pressure);
        sr.max_contact_pressure = sr.contact_pressure.iter().fold(0.0f64, |m, v| m.max(*v));
        sr.penalty_pressure = last_pressure;
        if let Some((tf, r0)) = ctx.temps {
            sr.temperature = tf.iter().map(|t| r0 + theta * (t - r0)).collect();
        }
        out.push(sr);
    }
    Ok(NlResults { warnings: mesh.warnings.clone(), mesh, stages: out, increments: total_inc, cuts })
}

/// What every assembly needs.
struct Ctx<'a> {
    study: &'a Study,
    mesh: &'a Mesh,
    mats: &'a [&'a crate::Material],
    contacts: &'a [ContactSet],
    /// Nodal temperature field and reference temperature (thermal studies).
    temps: Option<(&'a [f64], f64)>,
    /// The thermal factor of the increment being solved.
    theta: std::cell::Cell<f64>,
    progress: Option<&'a crate::Progress>,
}

impl Ctx<'_> {
    /// Assembly with contact points active where they penetrate.
    fn assemble(&self, u: &[f64], committed: &[[PointState; 6]], tangent: bool) -> Result<Assembly> {
        assemble(self.study, self.mesh, self.mats, self.contacts, &[], &[], self.thermal(), u, committed, tangent)
    }
    /// Assembly with a fixed set of active contact points.
    fn assemble_with(&self, active: &[Vec<bool>], u: &[f64], committed: &[[PointState; 6]], tangent: bool) -> Result<Assembly> {
        assemble(self.study, self.mesh, self.mats, self.contacts, active, &[], self.thermal(), u, committed, tangent)
    }
    /// Assembly with a fixed status and fixed master pairings.
    fn assemble_frozen(
        &self,
        active: &[Vec<bool>],
        pairing: &[Vec<Option<(usize, f64)>>],
        u: &[f64],
        committed: &[[PointState; 6]],
        tangent: bool,
    ) -> Result<Assembly> {
        assemble(self.study, self.mesh, self.mats, self.contacts, active, pairing, self.thermal(), u, committed, tangent)
    }
    /// Each contact point's master segment and position at `u`.
    fn pairing_at(&self, u: &[f64]) -> Vec<Vec<Option<(usize, f64)>>> {
        self.contacts.iter().map(|c| c.points(self.mesh, u, None).iter().map(|p| p.as_ref().map(|p| (p.seg, p.t))).collect()).collect()
    }
    fn thermal(&self) -> Option<(&[f64], f64, f64)> {
        self.temps.map(|(t, r)| (t, r, self.theta.get()))
    }
    /// The contact points that penetrate at `u`.
    fn active_at(&self, u: &[f64]) -> Vec<Vec<bool>> {
        self.contacts.iter().map(|c| c.points(self.mesh, u, None).iter().map(|p| p.as_ref().is_some_and(|p| p.gap < 0.0)).collect()).collect()
    }
    /// The contact status at `u`, starting from `current`: a point changes state only when its
    /// gap stands for a pressure above 0.1 % of the largest contact pressure. Points sitting at
    /// zero gap (the edge of the contact zone) otherwise flip in and out forever while carrying
    /// no force worth the name.
    fn active_next(&self, u: &[f64], current: &[Vec<bool>]) -> Vec<Vec<bool>> {
        self.contacts
            .iter()
            .enumerate()
            .map(|(ci, c)| {
                let pts = c.points(self.mesh, u, None);
                let pmax = pts.iter().flatten().map(|p| -c.k * p.gap).fold(0.0f64, f64::max);
                let tol = 1e-3 * pmax;
                pts.iter()
                    .enumerate()
                    .map(|(i, p)| {
                        let was = current.get(ci).and_then(|a| a.get(i)).copied().unwrap_or(false);
                        match p {
                            Some(p) if (c.k * p.gap).abs() <= tol => was,
                            Some(p) => p.gap < 0.0,
                            None => false,
                        }
                    })
                    .collect()
            })
            .collect()
    }
}

/// One increment: Newton with the contact active set frozen, then the set updated (penetrating
/// points join, pulling points leave) until it stops changing.
#[allow(clippy::too_many_arguments)]
fn newton(
    ctx: &Ctx,
    map: &[usize],
    fixed: &[bool],
    u0: &[f64],
    committed: &[[PointState; 6]],
    fext: &[f64],
    fref: f64,
    s: &Nonlinear,
) -> Result<(Vec<f64>, Assembly, u32)> {
    let mut u = u0.to_vec();
    let mut active = ctx.active_at(&u);
    let mut seen = vec![active.clone()];
    let mut total = 0;
    for _ in 0..16 {
        let (u_new, it, used) = newton_fixed(ctx, &active, map, fixed, &u, committed, fext, fref, s)?;
        total += it;
        u = u_new;
        active = used;
        let next = ctx.active_next(&u, &active);
        if std::env::var_os("FEA_NL_TRACE").is_some() {
            let d: usize = next.iter().zip(&active).map(|(a, b)| a.iter().zip(b).filter(|(x, y)| x != y).count()).sum();
            eprintln!("  active set: {d} points changed");
        }
        if next == active || seen.contains(&next) {
            // Settled (or cycling between sets that both satisfy equilibrium to tolerance).
            let asm = ctx.assemble_with(&active, &u, committed, false)?;
            return Ok((u, asm, total));
        }
        seen.push(next.clone());
        active = next;
    }
    Err(FeaError::Solver("the contact status did not settle".into()))
}

#[allow(clippy::too_many_arguments)]
fn newton_fixed(
    ctx: &Ctx,
    active: &[Vec<bool>],
    map: &[usize],
    fixed: &[bool],
    u0: &[f64],
    committed: &[[PointState; 6]],
    fext: &[f64],
    fref: f64,
    s: &Nonlinear,
) -> Result<(Vec<f64>, u32, Vec<Vec<bool>>)> {
    let mut u = u0.to_vec();
    // The contact front moves a few points at a time; letting the status follow the first few
    // iterations saves a full Newton solve per move. It is frozen after that, so the solve can
    // converge (a status that keeps changing makes the residual cycle).
    let mut active = active.to_vec();
    let mut pairing: Vec<Vec<Option<(usize, f64)>>> = Vec::new();
    for it in 1..=s.max_iterations {
        if (2..=4).contains(&it) && !ctx.contacts.is_empty() {
            active = ctx.active_next(&u, &active);
        }
        // From iteration 5 each point also keeps its master segment and position, so the contact
        // force is smooth in u and Newton converges instead of stalling on re-pairings.
        if it == 5 && !ctx.contacts.is_empty() {
            pairing = ctx.pairing_at(&u);
        }
        let asm = ctx.assemble_frozen(&active, &pairing, &u, committed, true)?;
        let r: Vec<f64> = (0..u.len()).map(|i| if fixed[i] { 0.0 } else { fext[i] - asm.fint[i] }).collect();
        let rn = r.iter().map(|x| x * x).sum::<f64>().sqrt();
        if !rn.is_finite() {
            return Err(FeaError::Solver("the residual is not finite".into()));
        }
        if let Some(p) = ctx.progress {
            if p.cancelled() {
                return Err(FeaError::Cancelled);
            }
            p.update(|st| {
                st.iteration = it;
                st.residual = rn / (s.tolerance * fref);
            });
        }
        if std::env::var_os("FEA_NL_TRACE").is_some() {
            let n_act: usize = active.iter().map(|a| a.iter().filter(|x| **x).count()).sum();
            eprintln!("    it {it}: |r| {rn:.3e} (tol {:.3e}), {n_act} contact points active", s.tolerance * fref);
        }
        if rn <= s.tolerance * fref && it > 1 {
            return Ok((u, it - 1, active));
        }
        let du = linear_solve(u.len(), map, &asm.trips, &r)?;
        // Backtracking line search: a full step that raises the residual (points flipping
        // between loading and unloading, contact closing) is shortened, which breaks the
        // two-state cycles plain Newton falls into.
        let mut alpha = 1.0;
        let mut u_try: Vec<f64> = u.iter().zip(&du).map(|(a, b)| a + b).collect();
        for _ in 0..6 {
            let asm_t = ctx.assemble_frozen(&active, &pairing, &u_try, committed, false)?;
            let rt = (0..u.len()).filter(|i| !fixed[*i]).map(|i| (fext[i] - asm_t.fint[i]).powi(2)).sum::<f64>().sqrt();
            if rt.is_finite() && rt < rn {
                break;
            }
            alpha *= 0.5;
            u_try = u.iter().zip(&du).map(|(a, b)| a + alpha * b).collect();
        }
        u = u_try;
        let dn = alpha * du.iter().map(|x| x * x).sum::<f64>().sqrt();
        let un = u.iter().map(|x| x * x).sum::<f64>().sqrt();
        if it > 1 && dn <= 1e-12 * un.max(1e-30) {
            return Ok((u, it, active));
        }
    }
    Err(FeaError::Solver(format!("no convergence in {} iterations", s.max_iterations)))
}

/// −σnn at the slave nodes in contact (n: the slave boundary's outward normal).
fn surface_pressure(mesh: &Mesh, contacts: &[ContactSet], stress: &[[f64; 4]], penalty: &[f64]) -> Vec<f64> {
    let mut nrm = vec![[0.0f64; 2]; mesh.nodes.len()];
    let mut on = vec![false; mesh.nodes.len()];
    for c in contacts {
        for e in &c.slave {
            let (a, b) = (mesh.nodes[e[0]], mesh.nodes[e[2]]);
            let n = [b[1] - a[1], -(b[0] - a[0])];
            for k in e {
                nrm[*k][0] += n[0];
                nrm[*k][1] += n[1];
                on[*k] = true;
            }
        }
    }
    (0..mesh.nodes.len())
        .map(|i| {
            let l = nrm[i][0].hypot(nrm[i][1]);
            if !on[i] || l <= 0.0 || penalty.get(i).copied().unwrap_or(0.0) <= 0.0 {
                return 0.0;
            }
            let (nx, ny) = (nrm[i][0] / l, nrm[i][1] / l);
            let s = stress[i];
            (-(s[0] * nx * nx + s[1] * ny * ny + 2.0 * s[2] * nx * ny)).max(0.0)
        })
        .collect()
}

/// Least-squares linear fit of the six Gauss-point values, evaluated at the six nodes.
fn extrapolate(vals: &[f64; 6]) -> [f64; 6] {
    // Normal equations of [1, ξ, η] over the Gauss points.
    let mut ata = [[0.0; 3]; 3];
    let mut atb = [0.0; 3];
    for (g, &(xi, eta, _)) in GAUSS6.iter().enumerate() {
        let row = [1.0, xi, eta];
        for i in 0..3 {
            atb[i] += row[i] * vals[g];
            for j in 0..3 {
                ata[i][j] += row[i] * row[j];
            }
        }
    }
    let c = solve3(ata, atb);
    std::array::from_fn(|k| c[0] + c[1] * NODE_XI[k].0 + c[2] * NODE_XI[k].1)
}

fn solve3(a: [[f64; 3]; 3], b: [f64; 3]) -> [f64; 3] {
    let det = |m: [[f64; 3]; 3]| {
        m[0][0] * (m[1][1] * m[2][2] - m[1][2] * m[2][1]) - m[0][1] * (m[1][0] * m[2][2] - m[1][2] * m[2][0])
            + m[0][2] * (m[1][0] * m[2][1] - m[1][1] * m[2][0])
    };
    let d = det(a);
    if d.abs() < 1e-300 {
        return [b[0] / a[0][0].max(1e-300), 0.0, 0.0];
    }
    std::array::from_fn(|k| {
        let mut m = a;
        for r in 0..3 {
            m[r][k] = b[r];
        }
        det(m) / d
    })
}

#[allow(clippy::too_many_arguments)]
fn stage_result(
    fref: f64,
    ctx: &Ctx,
    u: &[f64],
    states: &[[PointState; 6]],
    stress_gp: &[[[f64; 4]; 6]],
    fixed: &[bool],
    lam: &[f64],
    name: &str,
    iterations: Vec<u32>,
    fext: &[f64],
) -> Result<StageResult> {
    let (study, mesh) = (ctx.study, ctx.mesh);
    let nn = mesh.nodes.len();
    let mut acc = vec![[0.0; 5]; nn];
    let mut cnt = vec![0u32; nn];
    for (ei, e) in mesh.elements.iter().enumerate() {
        let mut fields = [[0.0; 6]; 5];
        for g in 0..6 {
            for c in 0..4 {
                fields[c][g] = stress_gp.get(ei).map(|s| s[g][c]).unwrap_or(0.0);
            }
            fields[4][g] = states[ei][g].alpha;
        }
        let ex: Vec<[f64; 6]> = fields.iter().map(extrapolate).collect();
        for k in 0..6 {
            for c in 0..5 {
                acc[e[k]][c] += ex[c][k];
            }
            cnt[e[k]] += 1;
        }
    }
    let avg: Vec<[f64; 5]> = acc.iter().zip(&cnt).map(|(a, c)| if *c > 0 { a.map(|v| v / f64::from(*c)) } else { [0.0; 5] }).collect();
    let stress: Vec<[f64; 4]> = avg.iter().map(|a| [a[0], a[1], a[2], a[3]]).collect();
    let peeq: Vec<f64> = avg.iter().map(|a| a[4].max(0.0)).collect();
    let vm: Vec<f64> = stress.iter().map(|s| crate::von_mises(*s)).collect();
    let disp: Vec<[f64; 2]> = (0..nn).map(|i| [u[2 * i], u[2 * i + 1]]).collect();
    let ivm = (0..nn).max_by(|a, b| vm[*a].total_cmp(&vm[*b])).unwrap_or(0);
    // Reactions from the converged internal forces.
    let asm = ctx.assemble(u, states, false)?;
    let mut reactions = [0.0; 2];
    for (g, f) in asm.fint.iter().enumerate() {
        if fixed[g] {
            reactions[g % 2] -= f;
        }
    }
    let mut applied = [0.0; 2];
    for (g, f) in fext.iter().enumerate() {
        applied[g % 2] += f;
    }
    // Relative to the applied loads, or with none (a shrink fit, a roller withdrawn, temperatures)
    // to the force the solver converges against.
    // Never below that reference: an unloaded stage's applied load is rounding noise.
    let scale: f64 = fext.chunks(2).map(|c| c[0].hypot(c[1])).sum::<f64>().max(fref);
    let axi = study.analysis == Analysis::Axisymmetric;
    let num = if axi { (applied[1] + reactions[1]).abs() } else { (applied[0] + reactions[0]).hypot(applied[1] + reactions[1]) };
    Ok(StageResult {
        applied,
        equilibrium_error: if scale > 0.0 { num / scale } else { num },
        contact_pressure: Vec::new(),
        penalty_pressure: Vec::new(),
        max_contact_pressure: 0.0,
        temperature: Vec::new(),
        name: name.into(),
        factors: lam.to_vec(),
        max_von_mises: vm.get(ivm).copied().unwrap_or(0.0),
        max_von_mises_at: mesh.nodes.get(ivm).copied().unwrap_or([0.0; 2]),
        max_plastic_strain: peeq.iter().fold(0.0f64, |m, v| m.max(*v)),
        max_displacement: disp.iter().map(|d| d[0].hypot(d[1])).fold(0.0, f64::max),
        displacement: disp,
        stress,
        von_mises: vm,
        plastic_strain: peeq,
        iterations,
        reactions,
    })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

    use super::{Nonlinear, Stage, solve_nonlinear};
    use crate::{Analysis, Hardening, Load, Material, Selector, Study, Support};

    const A: f64 = 50.0;
    const B: f64 = 100.0;
    const SY: f64 = 250.0;

    fn seg(a: [f64; 2], b: [f64; 2]) -> Selector {
        Selector::Segment { a, b, tol: None }
    }

    /// A thick cylinder, axisymmetric with both ends held axially (plane strain), under bore
    /// pressure p, then unloaded.
    fn cylinder(nu: f64, p: f64, h: f64) -> Study {
        let m = Material { nu, hardening: Some(Hardening::Linear { modulus: h }), ..Material::steel_mpa() };
        let mut s = Study::new("cyl", vec![vec![[A, 0.0], [B, 0.0], [B, 10.0], [A, 10.0]]], Analysis::Axisymmetric, m);
        s.mesh_size = Some(2.0);
        s.supports.push(Support { at: seg([A, 0.0], [B, 0.0]), x: false, y: true, label: String::new() });
        s.supports.push(Support { at: seg([A, 10.0], [B, 10.0]), x: false, y: true, label: String::new() });
        s.loads.push(Load::Pressure { at: seg([A, 0.0], [A, 10.0]), p, label: "bore".into() });
        s.nonlinear = Some(Nonlinear {
            stages: vec![
                Stage { name: "pressurise".into(), factors: vec![1.0], increments: 10, thermal: None },
                Stage { name: "release".into(), factors: vec![0.0], increments: 4, thermal: None },
            ],
            ..Nonlinear::default()
        });
        s
    }

    fn at(_: &super::StageResult, mesh: &crate::Mesh, x: f64) -> usize {
        let d = |q: &[f64; 2]| (q[0] - x).hypot(q[1] - 5.0);
        (0..mesh.nodes.len()).min_by(|a, b| d(&mesh.nodes[*a]).total_cmp(&d(&mesh.nodes[*b]))).unwrap()
    }

    /// First yield: von Mises at the bore with σz = ν(σr + σθ) (plane strain) reaches σy at
    /// p_y = σy / vm(−1, k, ν(k − 1)), k = (b² + a²)/(b² − a²).
    #[test]
    fn first_yield_pressure() {
        let nu = 0.3;
        let k = (B * B + A * A) / (B * B - A * A);
        let unit = crate::von_mises([-1.0, k, 0.0, nu * (k - 1.0)]);
        let py = SY / unit;
        let below = solve_nonlinear(&cylinder(nu, 0.97 * py, 0.0)).unwrap();
        assert_eq!(below.stages[0].max_plastic_strain, 0.0, "elastic below first yield");
        let above = solve_nonlinear(&cylinder(nu, 1.08 * py, 0.0)).unwrap();
        let s = &above.stages[0];
        assert!(s.max_plastic_strain > 0.0, "yields above first yield");
        // Yield starts at the bore.
        let ib = at(s, &above.mesh, A);
        let im = at(s, &above.mesh, 75.0);
        assert!(s.plastic_strain[ib] > 0.0 && s.plastic_strain[im] == 0.0);
    }

    /// Partial yield of a nearly incompressible, perfectly plastic cylinder against the closed form
    /// p = (σy/√3)(2 ln(c/a) + 1 − c²/b²): the plastic front at c = 75, and the residual hoop
    /// stress at the bore after unloading, σθ = −p + 2σy/√3 − p(b² + a²)/(b² − a²).
    #[test]
    fn partial_yield_front_and_residual_stress() {
        let c = 75.0;
        let k = SY / 3f64.sqrt();
        let p = k * (2.0 * (c / A).ln() + 1.0 - c * c / (B * B));
        let r = solve_nonlinear(&cylinder(0.49, p, 0.0)).unwrap();
        let load = &r.stages[0];
        for (x, plastic) in [(A + 2.0, true), (c - 6.0, true), (c + 6.0, false), (B - 2.0, false)] {
            let i = at(load, &r.mesh, x);
            assert_eq!(load.plastic_strain[i] > 1e-9, plastic, "r = {x}: εp {}", load.plastic_strain[i]);
        }
        // Loaded state at the bore: σθ − σr = 2k.
        let ib = at(load, &r.mesh, A);
        let s = load.stress[ib];
        eprintln!("loaded bore: σr {:.2} σθ {:.2} (σθ−σr {:.2} vs 2k {:.2}); p {p:.2}", s[0], s[3], s[3] - s[0], 2.0 * k);
        assert!(((s[3] - s[0]) - 2.0 * k).abs() < 0.03 * 2.0 * k);
        let unl = &r.stages[1];
        let res = unl.stress[ib][3];
        let exact = -p + 2.0 * k - p * (B * B + A * A) / (B * B - A * A);
        eprintln!("residual bore hoop {res:.2} vs {exact:.2}; iterations {:?} / {:?}", load.iterations, unl.iterations);
        assert!((res - exact).abs() < 0.04 * exact.abs(), "residual {res} vs {exact}");
        assert!(unl.max_displacement < load.max_displacement, "springs back partly");
    }

    /// Above the collapse pressure 2σy/√3 · ln(b/a) a perfectly plastic cylinder cannot carry the
    /// load: the solve reports it instead of returning garbage.
    #[test]
    fn collapse_is_reported() {
        let pl = 2.0 * SY / 3f64.sqrt() * (B / A).ln();
        assert!(solve_nonlinear(&cylinder(0.3, 0.9 * pl, 0.0)).is_ok());
        let e = solve_nonlinear(&cylinder(0.3, 1.1 * pl, 0.0)).unwrap_err().to_string();
        assert!(e.contains("did not converge") || e.contains("collapsed"), "{e}");
    }

    fn roller(y: f64, x0: f64, x1: f64) -> Support {
        Support { at: seg([x0, y], [x1, y]), x: false, y: true, label: String::new() }
    }

    /// A shrink fit (plane strain): inner ring 10..20+δ inside an outer ring 20..40, no load.
    /// Contact pressure against p = δ / [(b/E')((c²+b²)/(c²−b²) + ν') + (b/E')((b²+a²)/(b²−a²) − ν')],
    /// E' = E/(1−ν²), ν' = ν/(1−ν).
    #[test]
    fn shrink_fit_contact_pressure() {
        let (a, b, c, d, len) = (10.0, 20.0, 40.0, 0.01, 4.0);
        let inner = vec![[a, 0.0], [b + d, 0.0], [b + d, len], [a, len]];
        let outer = vec![[b, 0.0], [c, 0.0], [c, len], [b, len]];
        let mut s = Study::new("shrink", vec![inner, outer], Analysis::Axisymmetric, Material::steel_mpa());
        s.mesh_size = Some(1.0);
        s.supports.push(roller(0.0, a, c));
        s.supports.push(roller(len, a, c));
        s.contacts.push(crate::Contact {
            slave: seg([b + d, 0.0], [b + d, len]),
            master: seg([b, 0.0], [b, len]),
            penalty: None,
            label: "fit".into(),
        });
        let r = solve_nonlinear(&s).unwrap();
        let st = &r.stages[0];
        let (e, nu) = (200_000.0f64, 0.3f64);
        let (ep, nup) = (e / (1.0 - nu * nu), nu / (1.0 - nu));
        let exact = d / ((b / ep) * ((c * c + b * b) / (c * c - b * b) + nup) + (b / ep) * ((b * b + a * a) / (b * b - a * a) - nup));
        // Mid-height slave nodes (away from the ends' corners).
        let mid: Vec<f64> = (0..r.mesh.nodes.len())
            .filter(|i| (r.mesh.nodes[*i][0] - (b + d)).abs() < 1e-9 && (r.mesh.nodes[*i][1] - len / 2.0).abs() < 1.1)
            .map(|i| st.contact_pressure[i])
            .collect();
        let p = mid.iter().sum::<f64>() / mid.len() as f64;
        let force: f64 =
            (0..r.mesh.nodes.len()).filter(|i| (r.mesh.nodes[*i][0] - (b + d)).abs() < 1e-9).map(|i| st.contact_pressure[i]).sum::<f64>();
        let cnt = (0..r.mesh.nodes.len()).filter(|i| (r.mesh.nodes[*i][0] - (b + d)).abs() < 1e-9).count();
        eprintln!("all slave nodes mean {:.3}; mid nodes {:?}", force / cnt as f64, mid);
        // Radial force carried by the outer ring's support-free bore = Σ reactions are zero here;
        // use the inner ring's hoop stress instead: Lamé at r = a gives σθ(a) = −2p b²/(b²−a²).
        let ia = (0..r.mesh.nodes.len())
            .min_by(|x, y| {
                (r.mesh.nodes[*x][0] - a)
                    .hypot(r.mesh.nodes[*x][1] - len / 2.0)
                    .total_cmp(&(r.mesh.nodes[*y][0] - a).hypot(r.mesh.nodes[*y][1] - len / 2.0))
            })
            .unwrap();
        let p_from_hoop = -st.stress[ia][3] * (b * b - a * a) / (2.0 * b * b);
        eprintln!("p implied by the inner ring's bore hoop stress: {p_from_hoop:.3}");
        eprintln!("shrink fit: contact pressure {p:.3} vs {exact:.3} (max {:.3}); iterations {:?}", st.max_contact_pressure, st.iterations);
        assert!((p - exact).abs() / exact < 0.03, "{p} vs {exact}");
    }

    /// Hydraulic expansion of a tube into a hole with clearance: the tube yields, closes the gap and
    /// presses on the hole; after the pressure is released a residual contact pressure remains.
    #[test]
    fn hydraulic_expansion_leaves_residual_contact() {
        let (ri, ro, rh, rs, len) = (8.0, 9.5, 9.6, 25.0, 6.0);
        let tube = Material {
            name: "tube".into(),
            e: 193_000.0,
            nu: 0.29,
            yield_strength: Some(215.0),
            hardening: Some(Hardening::Linear { modulus: 1500.0 }),
            ..Material::steel_mpa()
        };
        let sheet = Material {
            name: "sheet".into(),
            e: 200_000.0,
            nu: 0.3,
            yield_strength: Some(250.0),
            hardening: Some(Hardening::Linear { modulus: 1500.0 }),
            ..Material::steel_mpa()
        };
        let mut s = Study::new(
            "expand",
            vec![vec![[ri, 0.0], [ro, 0.0], [ro, len], [ri, len]], vec![[rh, 0.0], [rs, 0.0], [rs, len], [rh, len]]],
            Analysis::Axisymmetric,
            sheet,
        );
        s.zones.push(crate::Zone { window: [[ri - 0.01, -1.0], [ro + 0.01, len + 1.0]], material: tube, label: "tube".into() });
        s.mesh_size = Some(0.4);
        s.supports.push(roller(0.0, ri, rs));
        s.supports.push(roller(len, ri, rs));
        // Well below the assembly's collapse pressure (the 25 mm ring alone collapses near 276 MPa).
        s.loads.push(Load::Pressure { at: seg([ri, 0.0], [ri, len]), p: 220.0, label: "expansion".into() });
        s.contacts.push(crate::Contact { slave: seg([ro, 0.0], [ro, len]), master: seg([rh, 0.0], [rh, len]), penalty: None, label: "joint".into() });
        s.nonlinear = Some(Nonlinear {
            stages: vec![
                Stage { name: "expand".into(), factors: vec![1.0], increments: 16, thermal: None },
                Stage { name: "release".into(), factors: vec![0.0], increments: 8, thermal: None },
            ],
            ..Nonlinear::default()
        });
        let r = solve_nonlinear(&s).unwrap();
        let (ex, rel) = (&r.stages[0], &r.stages[1]);
        eprintln!(
            "expansion: contact {:.1} MPa loaded, {:.1} MPa residual; tube εp {:.4}; equilibrium {:.1e}/{:.1e}; cuts {}",
            ex.max_contact_pressure, rel.max_contact_pressure, ex.max_plastic_strain, ex.equilibrium_error, rel.equilibrium_error, r.cuts
        );
        assert!(ex.max_contact_pressure > 10.0, "the tube reaches the hole");
        assert!(rel.max_contact_pressure > 1.0 && rel.max_contact_pressure < ex.max_contact_pressure, "residual grip");
        assert!(ex.equilibrium_error < 1e-5 && rel.equilibrium_error < 1e-5);
    }

    /// Temperature ramped through stages in the nonlinear solver gives the linear thermal stress.
    #[test]
    fn staged_thermal_matches_linear() {
        let (a, b) = (50.0, 100.0);
        let m = Material { expansion: Some(12e-6), conductivity: Some(0.05), ..Material::steel_mpa() };
        let mut s = Study::new("hot", vec![vec![[a, 0.0], [b, 0.0], [b, 10.0], [a, 10.0]]], Analysis::Axisymmetric, m);
        s.mesh_size = Some(2.0);
        s.supports.push(roller(0.0, a, b));
        s.supports.push(roller(10.0, a, b));
        s.thermal = Some(crate::Thermal {
            reference: 0.0,
            field: crate::TempField::Conduction {
                fixed: vec![
                    crate::FixedTemperature { at: seg([a, 0.0], [a, 10.0]), t: 100.0 },
                    crate::FixedTemperature { at: seg([b, 0.0], [b, 10.0]), t: 0.0 },
                ],
                convection: vec![],
                flux: vec![],
            },
        });
        let lin = crate::solve(&s).unwrap();
        s.nonlinear = Some(Nonlinear {
            stages: vec![Stage { name: "heat".into(), factors: vec![], increments: 3, thermal: Some(1.0) }],
            ..Nonlinear::default()
        });
        // A token load so the solver has a force scale; thermal-only studies are also allowed.
        let r = solve_nonlinear(&s).unwrap();
        let st = &r.stages[0];
        let i = (0..r.mesh.nodes.len())
            .min_by(|x, y| {
                (r.mesh.nodes[*x][0] - a).hypot(r.mesh.nodes[*x][1] - 5.0).total_cmp(&(r.mesh.nodes[*y][0] - a).hypot(r.mesh.nodes[*y][1] - 5.0))
            })
            .unwrap();
        let j = (0..lin.mesh.nodes.len())
            .min_by(|x, y| {
                (lin.mesh.nodes[*x][0] - a)
                    .hypot(lin.mesh.nodes[*x][1] - 5.0)
                    .total_cmp(&(lin.mesh.nodes[*y][0] - a).hypot(lin.mesh.nodes[*y][1] - 5.0))
            })
            .unwrap();
        eprintln!("staged thermal hoop {:.3} vs linear {:.3}", st.stress[i][3], lin.stress[j][3]);
        assert!((st.stress[i][3] - lin.stress[j][3]).abs() < 0.01 * lin.stress[j][3].abs());
    }

    /// Heating the inner ring of a clearance fit until it grows past the gap: the contact
    /// pressure equals the mechanical shrink fit with the same net interference.
    #[test]
    fn thermal_shrink_fit() {
        let (a, b, c, gap, len) = (10.0, 20.0, 40.0, 0.005, 4.0);
        let alpha = 12e-6;
        // Held axially (plane strain), a heated ring grows radially by (1 + ν)·α·ΔT·r.
        let dt = (0.01 + gap) / ((1.0 + 0.3) * alpha * b); // net interference 0.01
        let inner = Material { expansion: Some(alpha), ..Material::steel_mpa() };
        let outer = Material { expansion: Some(0.0), ..Material::steel_mpa() };
        let mut s = Study::new(
            "hot fit",
            vec![vec![[a, 0.0], [b, 0.0], [b, len], [a, len]], vec![[b + gap, 0.0], [c, 0.0], [c, len], [b + gap, len]]],
            Analysis::Axisymmetric,
            outer,
        );
        s.zones.push(crate::Zone { window: [[a - 0.01, -1.0], [b + 0.001, len + 1.0]], material: inner, label: "inner".into() });
        s.mesh_size = Some(1.0);
        s.supports.push(roller(0.0, a, c));
        s.supports.push(roller(len, a, c));
        s.contacts.push(crate::Contact {
            slave: seg([b, 0.0], [b, len]),
            master: seg([b + gap, 0.0], [b + gap, len]),
            penalty: None,
            label: "fit".into(),
        });
        s.thermal = Some(crate::Thermal { reference: 0.0, field: crate::TempField::Uniform { t: dt } });
        s.nonlinear = Some(Nonlinear {
            stages: vec![Stage { name: "heat".into(), factors: vec![], increments: 4, thermal: Some(1.0) }],
            ..Nonlinear::default()
        });
        let r = solve_nonlinear(&s).unwrap();
        let st = &r.stages[0];
        let (e, nu) = (200_000.0f64, 0.3f64);
        let (ep, nup) = (e / (1.0 - nu * nu), nu / (1.0 - nu));
        // With the inner ring's own thermal growth, its interference is measured at the hot radius.
        let exact = 0.01 / ((b / ep) * ((c * c + b * b) / (c * c - b * b) + nup) + (b / ep) * ((b * b + a * a) / (b * b - a * a) - nup));
        let ia = (0..r.mesh.nodes.len())
            .min_by(|x, y| {
                (r.mesh.nodes[*x][0] - a)
                    .hypot(r.mesh.nodes[*x][1] - len / 2.0)
                    .total_cmp(&(r.mesh.nodes[*y][0] - a).hypot(r.mesh.nodes[*y][1] - len / 2.0))
            })
            .unwrap();
        let p = -st.stress[ia][3] * (b * b - a * a) / (2.0 * b * b);
        eprintln!("thermal shrink fit: p from the inner ring's hoop stress {p:.3} vs {exact:.3}");
        assert!((p - exact).abs() / exact < 0.03, "{p} vs {exact}");
    }

    #[test]
    fn plane_stress_plasticity_is_refused() {
        let mut s = cylinder(0.3, 10.0, 0.0);
        s.analysis = Analysis::PlaneStress;
        assert!(solve_nonlinear(&s).is_err());
    }

    /// The solve reports where it is and stops when asked.
    #[test]
    fn progress_is_reported_and_stop_stops() {
        let study = cylinder(0.3, 100.0, 0.0);
        let p = crate::Progress::new();
        super::solve_nonlinear_with(&study, Some(&p)).unwrap();
        let st = p.get();
        assert!(st.increments >= 10 && st.stages == 2 && st.stage == 1 && (st.fraction - 1.0).abs() < 1e-12 && st.residual <= 1.0, "{st:?}");
        let p = crate::Progress::new();
        p.cancel();
        assert!(matches!(super::solve_nonlinear_with(&study, Some(&p)), Err(crate::FeaError::Cancelled)));
    }

    /// The cylinder's bore pushed out by `ua` instead of pressurised (a roller), then let go.
    fn rolled(ua: f64, hardening: Option<Hardening>) -> Study {
        let mut s = cylinder(0.3, 0.0, 0.0);
        s.material.hardening = hardening;
        s.loads = vec![Load::Displacement { at: seg([A, 0.0], [A, 10.0]), u: [ua, 0.0], x: true, y: false, taper: 0.0, label: "roller".into() }];
        s
    }

    fn bore_and_rim(r: &super::StageResult, mesh: &crate::Mesh) -> (f64, f64, f64) {
        let near = |x: f64, y: f64| {
            (0..mesh.nodes.len())
                .min_by(|a, b| {
                    let d = |k: usize| (mesh.nodes[k][0] - x).hypot(mesh.nodes[k][1] - y);
                    d(*a).total_cmp(&d(*b))
                })
                .unwrap()
        };
        let (i, o) = (near(A, 5.0), near(B, 5.0));
        (r.displacement[i][0], r.stress[i][3], r.displacement[o][0])
    }

    /// Elastic, plane strain: u = C·r + D/r with σr(b) = 0 and u(a) = ua; let go, it springs
    /// back to nothing.
    #[test]
    fn prescribed_bore_displacement_matches_lame_and_lets_go() {
        let (ua, nu, e) = (0.05, 0.3, Material::steel_mpa().e);
        let r = solve_nonlinear(&rolled(ua, None)).unwrap();
        let dd = ua / ((1.0 - 2.0 * nu) * A / (B * B) + 1.0 / A);
        let cc = (1.0 - 2.0 * nu) * dd / (B * B);
        let k = e / ((1.0 + nu) * (1.0 - 2.0 * nu));
        let hoop = |rr: f64| k * (nu * (cc - dd / (rr * rr)) + (1.0 - nu) * (cc + dd / (rr * rr)));
        let (u_bore, s_bore, u_rim) = bore_and_rim(&r.stages[0], &r.mesh);
        assert!((u_bore - ua).abs() < 1e-12, "held at {u_bore}");
        assert!((u_rim - (cc * B + dd / B)).abs() < 1e-3 * u_rim, "rim {u_rim} vs {}", cc * B + dd / B);
        assert!((s_bore - hoop(A)).abs() < 0.01 * hoop(A), "hoop {s_bore} vs {}", hoop(A));
        assert!(r.stages[0].equilibrium_error < 1e-6, "{}", r.stages[0].equilibrium_error);
        let (u_back, s_back, _) = bore_and_rim(&r.stages[1], &r.mesh);
        assert!(u_back.abs() < 1e-6 * ua && s_back.abs() < 1e-6 * hoop(A), "released: u {u_back}, hoop {s_back}");
    }

    /// Pushed past yield, the bore keeps part of its growth when let go, and the bore's hoop
    /// stress turns compressive (the autofrettage residual).
    #[test]
    fn a_rolled_bore_keeps_a_set_after_release() {
        let r = solve_nonlinear(&rolled(0.25, Some(Hardening::Linear { modulus: 0.0 }))).unwrap();
        let (loaded, _, _) = bore_and_rim(&r.stages[0], &r.mesh);
        let (set, hoop, _) = bore_and_rim(&r.stages[1], &r.mesh);
        assert!((loaded - 0.25).abs() < 1e-12);
        assert!(set > 0.02 && set < 0.24, "permanent set {set}");
        assert!(hoop < 0.0, "residual hoop stress at the bore {hoop}");
        assert!(r.stages[1].max_plastic_strain > 0.0);
    }
}
