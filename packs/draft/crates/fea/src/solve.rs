//! Assembly, supports and loads, the sparse solve and stress recovery.

use faer::linalg::solvers::Solve;
use faer::sparse::{SparseColMat, Triplet};
use faer::{Mat, Side};
use serde::{Deserialize, Serialize};

use crate::element::{GAUSS6, NODE_XI, dmat, factor, principal, shape, stiffness, stress_at, von_mises};
use crate::mesh::{Mesh, mesh_profile};
use crate::{Analysis, FeaError, Load, Result, Selector, Study};

/// Everything a solve produces. Arrays are per node of `mesh`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Results {
    pub mesh: Mesh,
    /// Displacement `[ux, uy]` per node.
    pub displacement: Vec<[f64; 2]>,
    /// Nodal-averaged stress `[σx, σy, τxy, σ3]`; σ3 is σz (plane strain), σθ (axisymmetric) or 0.
    pub stress: Vec<[f64; 4]>,
    pub von_mises: Vec<f64>,
    /// Equivalent plastic strain per node (elastic-plastic stages only).
    #[serde(default)]
    pub plastic_strain: Option<Vec<f64>>,
    /// Contact pressure per node (contact studies only).
    #[serde(default)]
    pub contact_pressure: Option<Vec<f64>>,
    /// Temperature per node (thermal studies only).
    #[serde(default)]
    pub temperature: Option<Vec<f64>>,
    pub summary: Summary,
}

/// The numbers a report leads with.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Summary {
    pub nodes: usize,
    pub elements: usize,
    pub dofs: usize,
    pub free_dofs: usize,
    pub min_angle_deg: f64,
    pub max_von_mises: f64,
    pub max_von_mises_at: [f64; 2],
    pub max_principal: f64,
    pub min_principal: f64,
    pub max_displacement: f64,
    pub max_displacement_at: [f64; 2],
    /// Sum of applied loads (X, Y).
    pub applied: [f64; 2],
    /// Sum of support reactions (X, Y). Equilibrium: applied + reactions = 0.
    pub reactions: [f64; 2],
    /// |applied + reactions| / |applied|, in the direction(s) equilibrium holds for.
    pub equilibrium_error: f64,
    /// ‖K·u − f‖ / ‖f‖ on the free dofs.
    pub residual: f64,
    /// Peak von Mises more than 1.5 element sizes from any supported node. Supports are rigid
    /// in the model, so stress at their ends and corners is singular (it grows without bound as
    /// the mesh is refined); this is the peak an engineer judges the part by.
    pub max_von_mises_free: f64,
    pub max_von_mises_free_at: [f64; 2],
    /// Yield strength / the peak away from supports, when the material has a yield strength.
    pub safety_factor: Option<f64>,
    pub warnings: Vec<String>,
    /// Whether the mesh is fine enough at the peaks ([`crate::convergence::check`]); "not
    /// checked", with the reason, until that runs.
    #[serde(default)]
    pub convergence: crate::Convergence,
}

impl Summary {
    /// The peak the part is judged by: the governing peak of the convergence check (its finest
    /// value), else the peak away from supports. With what it is ("overall peak", "peak away
    /// from supports").
    pub fn judged_peak(&self) -> (f64, [f64; 2], String) {
        match self.convergence.governing_point() {
            Some(g) if self.convergence.status != crate::convergence::Status::NotChecked => (g.finest(), g.at, g.label.clone()),
            _ => (self.max_von_mises_free, self.max_von_mises_free_at, "peak away from supports".into()),
        }
    }
}

/// Meshes and solves a study.
pub fn solve(study: &Study) -> Result<Results> {
    let mesh = mesh_profile(study)?;
    solve_mesh(study, mesh)
}

/// Solves a study on a given mesh (the study's geometry is used only for tolerances).
pub fn solve_mesh(study: &Study, mesh: Mesh) -> Result<Results> {
    study.check()?;
    if study.loads.iter().any(|l| matches!(l, Load::Displacement { .. })) {
        return Err(FeaError::Input("displacement loads are solved by the elastic-plastic solver (solve_nonlinear)".into()));
    }
    if !study.contacts.is_empty() {
        return Err(FeaError::Input("contact needs the nonlinear solver (solve_nonlinear)".into()));
    }
    let n = mesh.nodes.len();
    let ndof = 2 * n;
    let dtol = study.size().max(1e-12) * 1e-5;

    let fixed = fixed_dofs(study, &mesh, dtol)?;
    let mut f = vec![0.0; ndof];
    for l in &study.loads {
        apply_load(study, &mesh, l, dtol, &mut f)?;
    }

    // Element matrices, kept for the reaction pass.
    // Temperatures (the reference without a thermal set-up): properties are taken at each
    // element's centroid temperature, and the thermal strain loads the body.
    let temps = crate::thermal::temperatures(study, &mesh)?;
    let reference = study.thermal.as_ref().map(|t| t.reference).unwrap_or(0.0);
    let mut kes = Vec::with_capacity(mesh.elements.len());
    for e in &mesh.elements {
        let xy = coords(&mesh, e);
        let te: [f64; 6] = std::array::from_fn(|k| temps[e[k]]);
        let m = element_material(study, &mesh, e, &te);
        let d = dmat(&m, study.analysis);
        let ke = stiffness(&xy, &d, study.analysis, study.thickness)
            .ok_or_else(|| FeaError::Mesh("a degenerate (zero-area or inverted) element".into()))?;
        kes.push(ke);
        if study.thermal.is_some() {
            thermal_load(study, &m, &xy, e, &te, reference, &mut f);
        }
    }

    // Free-dof numbering.
    let mut map = vec![usize::MAX; ndof];
    let mut nfree = 0;
    for (i, m) in map.iter_mut().enumerate() {
        if !fixed[i] {
            *m = nfree;
            nfree += 1;
        }
    }
    if nfree == 0 {
        return Err(FeaError::Input("every degree of freedom is fixed; nothing to solve".into()));
    }
    let mut trip = Vec::with_capacity(kes.len() * 144);
    for (e, ke) in mesh.elements.iter().zip(&kes) {
        let dofs = elem_dofs(e);
        for (i, gi) in dofs.iter().enumerate() {
            let ri = map[*gi];
            if ri == usize::MAX {
                continue;
            }
            for (j, gj) in dofs.iter().enumerate() {
                let cj = map[*gj];
                if cj != usize::MAX && cj <= ri {
                    trip.push(Triplet::new(ri, cj, ke[i][j]));
                }
            }
        }
    }
    let k = SparseColMat::<usize, f64>::try_new_from_triplets(nfree, nfree, &trip).map_err(|e| FeaError::Solver(format!("assembly: {e:?}")))?;
    crate::one_thread();
    let llt = k.sp_cholesky(Side::Lower).map_err(|e| FeaError::Unrestrained(format!("{e:?}")))?;
    let mut rhs = Mat::<f64>::zeros(nfree, 1);
    for (g, m) in map.iter().enumerate() {
        if *m != usize::MAX {
            rhs[(*m, 0)] = f[g];
        }
    }
    let x = llt.solve(&rhs);
    let mut u = vec![0.0; ndof];
    for (g, m) in map.iter().enumerate() {
        if *m != usize::MAX {
            u[g] = x[(*m, 0)];
        }
    }
    if u.iter().any(|v| !v.is_finite()) {
        return Err(FeaError::Unrestrained("the displacements are not finite".into()));
    }

    // K·u for residual and reactions.
    let mut ku = vec![0.0; ndof];
    for (e, ke) in mesh.elements.iter().zip(&kes) {
        let dofs = elem_dofs(e);
        for (i, gi) in dofs.iter().enumerate() {
            ku[*gi] += dofs.iter().enumerate().map(|(j, gj)| ke[i][j] * u[*gj]).sum::<f64>();
        }
    }
    let (mut rnum, mut rden) = (0.0, 0.0);
    let mut reactions = [0.0; 2];
    let mut applied = [0.0; 2];
    for g in 0..ndof {
        applied[g % 2] += f[g];
        if fixed[g] {
            reactions[g % 2] += ku[g] - f[g];
        } else {
            rnum += (ku[g] - f[g]).powi(2);
            rden += f[g] * f[g];
        }
    }
    let residual = if rden > 0.0 { (rnum / rden).sqrt() } else { rnum.sqrt() };
    if residual > 1e-6 {
        return Err(FeaError::Unrestrained(format!(
            "the solution does not satisfy the equations (residual {residual:.2e}); the model can probably move freely"
        )));
    }
    let disp: Vec<[f64; 2]> = (0..n).map(|i| [u[2 * i], u[2 * i + 1]]).collect();
    let stress = recover(study, &mesh, &u, &temps, reference);
    let vm: Vec<f64> = stress.iter().map(|s| von_mises(*s)).collect();
    let near = near_supports(study, &mesh, &fixed);
    let summary = summarise(study, &mesh, &disp, &stress, &vm, applied, reactions, residual, nfree, &near, &f);
    Ok(Results {
        mesh,
        displacement: disp,
        stress,
        von_mises: vm,
        plastic_strain: None,
        contact_pressure: None,
        temperature: study.thermal.as_ref().map(|_| temps.clone()),
        summary,
    })
}

fn coords(m: &Mesh, e: &[usize; 6]) -> [[f64; 2]; 6] {
    [m.nodes[e[0]], m.nodes[e[1]], m.nodes[e[2]], m.nodes[e[3]], m.nodes[e[4]], m.nodes[e[5]]]
}

fn elem_dofs(e: &[usize; 6]) -> [usize; 12] {
    let mut d = [0; 12];
    for k in 0..6 {
        d[2 * k] = 2 * e[k];
        d[2 * k + 1] = 2 * e[k] + 1;
    }
    d
}

pub(crate) fn fixed_dofs(study: &Study, mesh: &Mesh, dtol: f64) -> Result<Vec<bool>> {
    let mut fixed = vec![false; 2 * mesh.nodes.len()];
    for (i, s) in study.supports.iter().enumerate() {
        let mut hit = 0;
        let mut fix = |k: usize| {
            hit += 1;
            fixed[2 * k] |= s.x;
            fixed[2 * k + 1] |= s.y;
        };
        for (k, p) in mesh.nodes.iter().enumerate() {
            if s.at.contains(*p, dtol) {
                fix(k);
            }
        }
        // Midside nodes of selected curved edges, which sit just off the selector.
        for e in selected_edges(mesh, &s.at, dtol) {
            fix(e[1]);
        }
        if hit == 0 {
            return Err(FeaError::Input(format!("support {} ({}) selects no mesh nodes; check its position", i + 1, describe(&s.at))));
        }
    }
    if !fixed.iter().any(|f| *f) {
        return Err(FeaError::Unrestrained("no supports".into()));
    }
    Ok(fixed)
}

/// Gauss points on [-1, 1] for the quadratic edges.
const G3: [(f64, f64); 3] = [(-0.774_596_669_241_483_4, 5.0 / 9.0), (0.0, 8.0 / 9.0), (0.774_596_669_241_483_4, 5.0 / 9.0)];

/// Integrates `N_i · g(point, outward normal) · factor · ds` over one boundary edge into `f`.
fn edge_integrate(study: &Study, mesh: &Mesh, edge: &[usize; 3], f: &mut [f64], g: &dyn Fn([f64; 2], [f64; 2]) -> [f64; 2]) -> f64 {
    let p = [mesh.nodes[edge[0]], mesh.nodes[edge[1]], mesh.nodes[edge[2]]];
    let mut measure = 0.0;
    for (s, w) in G3 {
        let nn = [0.5 * s * (s - 1.0), 1.0 - s * s, 0.5 * s * (s + 1.0)];
        let dn = [s - 0.5, -2.0 * s, s + 0.5];
        let x = nn[0] * p[0][0] + nn[1] * p[1][0] + nn[2] * p[2][0];
        let tx = dn[0] * p[0][0] + dn[1] * p[1][0] + dn[2] * p[2][0];
        let ty = dn[0] * p[0][1] + dn[1] * p[1][1] + dn[2] * p[2][1];
        let jac = tx.hypot(ty);
        if jac <= 0.0 {
            continue;
        }
        let normal = [ty / jac, -tx / jac];
        let y = nn[0] * p[0][1] + nn[1] * p[1][1] + nn[2] * p[2][1];
        let t = g([x, y], normal);
        let dw = w * jac * factor(study.analysis, study.thickness, x);
        measure += dw;
        for k in 0..3 {
            f[2 * edge[k]] += nn[k] * t[0] * dw;
            f[2 * edge[k] + 1] += nn[k] * t[1] * dw;
        }
    }
    measure
}

/// The boundary edges a selector picks: both end nodes inside it, and the midside node too
/// within a tenth of the edge length (a midside node of a curved boundary sits on the chord,
/// inside a circle that its end nodes lie on).
pub(crate) fn selected_edges<'a>(mesh: &'a Mesh, sel: &Selector, dtol: f64) -> Vec<&'a [usize; 3]> {
    mesh.boundary
        .iter()
        .filter(|e| {
            let (a, m, b) = (mesh.nodes[e[0]], mesh.nodes[e[1]], mesh.nodes[e[2]]);
            let len = (b[0] - a[0]).hypot(b[1] - a[1]);
            sel.contains(a, dtol) && sel.contains(b, dtol) && sel.contains_slack(m, dtol, 0.1 * len)
        })
        .collect()
}

pub(crate) fn apply_load(study: &Study, mesh: &Mesh, l: &Load, dtol: f64, f: &mut [f64]) -> Result<()> {
    let none = |at: &Selector| FeaError::Input(format!("load \"{}\" ({}) selects no boundary edges; check its position", l.label(), describe(at)));
    match l {
        Load::Pressure { at, p, .. } => {
            let edges = selected_edges(mesh, at, dtol);
            if edges.is_empty() {
                return Err(none(at));
            }
            for e in edges {
                edge_integrate(study, mesh, e, f, &|_, nrm| [-p * nrm[0], -p * nrm[1]]);
            }
        }
        Load::Traction { at, t, .. } => {
            let edges = selected_edges(mesh, at, dtol);
            if edges.is_empty() {
                return Err(none(at));
            }
            for e in edges {
                edge_integrate(study, mesh, e, f, &|_, _| *t);
            }
        }
        Load::Force { at, f: total, .. } => {
            let edges = selected_edges(mesh, at, dtol);
            if edges.is_empty() {
                return Err(none(at));
            }
            // Integrate a unit traction to find the loaded measure, then scale.
            let mut unit = vec![0.0; f.len()];
            let measure: f64 = edges.iter().map(|e| edge_integrate(study, mesh, e, &mut unit, &|_, _| [1.0, 1.0])).sum();
            if measure <= 0.0 {
                return Err(none(at));
            }
            for (g, v) in unit.iter().enumerate() {
                f[g] += v * total[g % 2] / measure;
            }
        }
        Load::Bearing { center, radius, f: total, .. } => bearing_load(study, mesh, *center, *radius, *total, dtol, f)
            .ok_or_else(|| none(&Selector::Circle { center: *center, radius: *radius, tol: None }))?,
        Load::Body { a, density, .. } => body_load(study, mesh, *a, *density, f),
        // Sets displacements, not forces (see `prescribed`).
        Load::Displacement { .. } => {}
    }
    Ok(())
}

/// A pin bearing on a hole: pressure q(θ) = q0·cos(θ − θ0) on the half of the hole facing the
/// load, pushing the material away from the pin centre, scaled so the resultant equals `total`.
fn bearing_load(study: &Study, mesh: &Mesh, center: [f64; 2], radius: f64, total: [f64; 2], dtol: f64, f: &mut [f64]) -> Option<()> {
    let mag = total[0].hypot(total[1]);
    if mag.is_nan() || mag <= 0.0 {
        return Some(());
    }
    let d = [total[0] / mag, total[1] / mag];
    let sel = Selector::Circle { center, radius, tol: None };
    let edges: Vec<&[usize; 3]> = selected_edges(mesh, &sel, dtol);
    if edges.is_empty() {
        return None;
    }
    let shape = |q: [f64; 2], _: [f64; 2]| {
        let (rx, ry) = (q[0] - center[0], q[1] - center[1]);
        let r = rx.hypot(ry);
        if r <= 0.0 {
            return [0.0, 0.0];
        }
        let c = ((rx * d[0] + ry * d[1]) / r).max(0.0);
        [c * rx / r, c * ry / r]
    };
    let mut unit = vec![0.0; f.len()];
    for e in &edges {
        edge_integrate(study, mesh, e, &mut unit, &shape);
    }
    // The unit pattern's resultant along the load direction.
    let along: f64 = (0..unit.len()).map(|g| unit[g] * d[g % 2]).sum();
    if along.is_nan() || along <= 0.0 {
        return None;
    }
    for (g, v) in unit.iter().enumerate() {
        f[g] += v * mag / along;
    }
    Some(())
}

fn body_load(study: &Study, mesh: &Mesh, a: [f64; 2], density: f64, f: &mut [f64]) {
    for e in &mesh.elements {
        let xy = coords(mesh, e);
        for &(xi, eta, w) in &GAUSS6 {
            let Some(bm) = crate::element::bmat(&xy, xi, eta, false) else { continue };
            let dw = w * 0.5 * bm.det.abs() * factor(study.analysis, study.thickness, bm.x);
            let (nn, _, _) = shape(xi, eta);
            for k in 0..6 {
                f[2 * e[k]] += nn[k] * density * a[0] * dw;
                f[2 * e[k] + 1] += nn[k] * density * a[1] * dw;
            }
        }
    }
}

/// The material of element `e` at its centroid temperature.
pub(crate) fn element_material(study: &Study, mesh: &Mesh, e: &[usize; 6], te: &[f64; 6]) -> crate::Material {
    let base = study.material_at(crate::element_centroid(mesh, e));
    if study.thermal.is_some() { base.at(crate::thermal::at_point(te, 1.0 / 3.0, 1.0 / 3.0)) } else { base.clone() }
}

/// ∫ Bᵀ σ_restrained dV: the load the thermal strain applies.
pub(crate) fn thermal_load(study: &Study, m: &crate::Material, xy: &[[f64; 2]; 6], e: &[usize; 6], te: &[f64; 6], reference: f64, f: &mut [f64]) {
    for &(xi, eta, w) in &crate::element::GAUSS6 {
        let Some(bm) = crate::element::bmat(xy, xi, eta, study.analysis == crate::Analysis::Axisymmetric) else { continue };
        let tg = crate::thermal::at_point(te, xi, eta);
        let sr = crate::thermal::restrained_stress(m, study.analysis, tg, reference);
        let dv = w * 0.5 * bm.det * crate::element::factor(study.analysis, study.thickness, bm.x);
        for c in 0..12 {
            let v: f64 = (0..4).map(|r| bm.b[r][c] * sr[r]).sum();
            f[2 * e[c / 2] + c % 2] += v * dv;
        }
    }
}

fn recover(study: &Study, mesh: &Mesh, u: &[f64], temps: &[f64], reference: f64) -> Vec<[f64; 4]> {
    let mut acc = vec![[0.0; 4]; mesh.nodes.len()];
    let mut cnt = vec![0u32; mesh.nodes.len()];
    for e in &mesh.elements {
        let xy = coords(mesh, e);
        let dofs = elem_dofs(e);
        let mut ue = [0.0; 12];
        for (k, g) in dofs.iter().enumerate() {
            ue[k] = u[*g];
        }
        for (k, (xi, eta)) in NODE_XI.iter().enumerate() {
            let te: [f64; 6] = std::array::from_fn(|j| temps[e[j]]);
            let m = element_material(study, mesh, e, &te);
            let sr = if study.thermal.is_some() { crate::thermal::restrained_stress(&m, study.analysis, temps[e[k]], reference) } else { [0.0; 4] };
            if let Some(s) = stress_at(&xy, &ue, &m, study.analysis, *xi, *eta).map(|s| [s[0] - sr[0], s[1] - sr[1], s[2] - sr[2], s[3] - sr[3]]) {
                for c in 0..4 {
                    acc[e[k]][c] += s[c];
                }
                cnt[e[k]] += 1;
            }
        }
    }
    acc.iter().zip(&cnt).map(|(s, c)| if *c > 0 { s.map(|v| v / f64::from(*c)) } else { [0.0; 4] }).collect()
}

#[allow(clippy::too_many_arguments)]
fn summarise(
    study: &Study,
    mesh: &Mesh,
    disp: &[[f64; 2]],
    stress: &[[f64; 4]],
    vm: &[f64],
    applied: [f64; 2],
    reactions: [f64; 2],
    residual: f64,
    nfree: usize,
    near: &[bool],
    f: &[f64],
) -> Summary {
    let (mut ivm, mut idisp) = (0, 0);
    let (mut pmax, mut pmin) = (f64::NEG_INFINITY, f64::INFINITY);
    for i in 0..mesh.nodes.len() {
        if vm[i] > vm[ivm] {
            ivm = i;
        }
        if disp[i][0].hypot(disp[i][1]) > disp[idisp][0].hypot(disp[idisp][1]) {
            idisp = i;
        }
        let (p1, p2) = principal(stress[i]);
        pmax = pmax.max(p1.max(stress[i][3]));
        pmin = pmin.min(p2.min(stress[i][3]));
    }
    // Axisymmetric radial loads balance around the ring, so only the axial (Y) sum must vanish.
    let comps: &[usize] = if study.analysis == Analysis::Axisymmetric { &[1] } else { &[0, 1] };
    let num: f64 = comps.iter().map(|c| (applied[*c] + reactions[*c]).powi(2)).sum::<f64>().sqrt();
    // Relative to the sum of nodal load magnitudes (balanced loads have no resultant to scale by).
    let den: f64 = f.chunks(2).map(|n| comps.iter().map(|c| n[*c].powi(2)).sum::<f64>().sqrt()).sum();
    // A reaction component below a billionth of the load is rounding, not a force: two machines
    // differ in it. It is reported as zero (the equilibrium error above keeps what was computed).
    let reactions = reactions.map(|r| if den > 0.0 && r.abs() <= crate::convergence::ROUNDING * den { 0.0 } else { r });
    let max_vm = vm.get(ivm).copied().unwrap_or(0.0);
    let ifree = (0..mesh.nodes.len()).filter(|i| !near.get(*i).copied().unwrap_or(false)).max_by(|a, b| vm[*a].total_cmp(&vm[*b]));
    let (free_vm, free_at) = match ifree {
        Some(i) => (vm[i], mesh.nodes[i]),
        None => (max_vm, mesh.nodes.get(ivm).copied().unwrap_or([0.0; 2])),
    };
    let mut warnings = mesh.warnings.clone();
    if near.get(ivm).copied().unwrap_or(false) && free_vm < max_vm * 0.98 {
        warnings.push(format!(
            "the overall peak ({max_vm:.4}) sits at a support, where a rigid restraint makes the stress singular; the part is judged by the peak away from supports. Model the real attachment (a weld, bolts) to judge the stress there"
        ));
    }
    if mesh.min_angle_deg < 15.0 {
        warnings.push(format!("the flattest element has a {:.1}° angle; stresses near it are less accurate", mesh.min_angle_deg));
    }
    Summary {
        nodes: mesh.nodes.len(),
        elements: mesh.elements.len(),
        dofs: 2 * mesh.nodes.len(),
        free_dofs: nfree,
        min_angle_deg: mesh.min_angle_deg,
        max_von_mises: max_vm,
        max_von_mises_at: mesh.nodes.get(ivm).copied().unwrap_or([0.0; 2]),
        max_principal: pmax,
        min_principal: pmin,
        max_displacement: disp.get(idisp).map(|d| d[0].hypot(d[1])).unwrap_or(0.0),
        max_displacement_at: mesh.nodes.get(idisp).copied().unwrap_or([0.0; 2]),
        applied,
        reactions,
        equilibrium_error: if den > 0.0 { num / den } else { num },
        residual,
        max_von_mises_free: free_vm,
        max_von_mises_free_at: free_at,
        safety_factor: study.material.yield_strength.filter(|_| free_vm > 0.0).map(|y| y / free_vm),
        warnings,
        convergence: crate::Convergence::default(),
    }
}

/// Nodes within 1.5 element sizes of a supported node.
fn near_supports(study: &Study, mesh: &Mesh, fixed: &[bool]) -> Vec<bool> {
    let r = 1.5 * study.effective_mesh_size();
    let mut sup: Vec<[f64; 2]> = (0..mesh.nodes.len()).filter(|k| fixed[2 * k] || fixed[2 * k + 1]).map(|k| mesh.nodes[k]).collect();
    // Bound the n·m scan: a few thousand restraint points describe any support well enough.
    if sup.len() > 4000 {
        let step = sup.len() / 4000 + 1;
        sup = sup.into_iter().step_by(step).collect();
    }
    mesh.nodes.iter().map(|p| sup.iter().any(|q| (p[0] - q[0]).hypot(p[1] - q[1]) <= r)).collect()
}

fn describe(s: &Selector) -> String {
    match s {
        Selector::Segment { a, b, .. } => format!("segment ({}, {}) to ({}, {})", a[0], a[1], b[0], b[1]),
        Selector::Window { min, max } => format!("window ({}, {}) to ({}, {})", min[0], min[1], max[0], max[1]),
        Selector::Circle { center, radius, .. } => format!("circle at ({}, {}) radius {}", center[0], center[1], radius),
    }
}

/// The summed tributary area (2πr·length in axisymmetry, thickness·length in plane) of every
/// contact's slave edges.
/// The degrees of freedom a displacement load sets and their values at factor 1 (empty for any
/// other load).
pub(crate) fn prescribed(mesh: &Mesh, l: &Load, dtol: f64) -> Result<Vec<(usize, f64)>> {
    let Load::Displacement { at, u, x, y, taper, .. } = l else { return Ok(Vec::new()) };
    let mut nodes: Vec<usize> = (0..mesh.nodes.len()).filter(|k| at.contains(mesh.nodes[*k], dtol)).collect();
    nodes.extend(selected_edges(mesh, at, dtol).iter().map(|e| e[1]));
    nodes.sort_unstable();
    nodes.dedup();
    if nodes.is_empty() {
        return Err(FeaError::Input(format!("load \"{}\" ({}) selects no mesh nodes; check its position", l.label(), describe(at))));
    }
    // A taper along a segment: 0 at each end, 1 from `taper` in.
    let weight = |p: [f64; 2]| -> f64 {
        match at {
            Selector::Segment { a, b, .. } if *taper > 0.0 => {
                let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
                let len = dx.hypot(dy);
                if len <= 0.0 {
                    return 1.0;
                }
                let s = (((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / len).clamp(0.0, len);
                (s.min(len - s) / taper).clamp(0.0, 1.0)
            }
            _ => 1.0,
        }
    };
    let mut out = Vec::new();
    for k in nodes {
        let w = weight(mesh.nodes[k]);
        if *x {
            out.push((2 * k, w * u[0]));
        }
        if *y {
            out.push((2 * k + 1, w * u[1]));
        }
    }
    Ok(out)
}

/// The area of the boundary a selector picks (length × thickness, or × 2πr axisymmetric).
pub(crate) fn selection_area(study: &Study, mesh: &Mesh, sel: &Selector, dtol: f64) -> f64 {
    selected_edges(mesh, sel, dtol)
        .iter()
        .map(|e| {
            let (p, q) = (mesh.nodes[e[0]], mesh.nodes[e[2]]);
            (q[0] - p[0]).hypot(q[1] - p[1]) * crate::element::factor(study.analysis, study.thickness, mesh.nodes[e[1]][0])
        })
        .sum()
}

pub(crate) fn total_slave_area(study: &Study, mesh: &Mesh, dtol: f64) -> f64 {
    let mut a = 0.0;
    for c in &study.contacts {
        for e in selected_edges(mesh, &c.slave, dtol) {
            let (p, q) = (mesh.nodes[e[0]], mesh.nodes[e[2]]);
            let len = (q[0] - p[0]).hypot(q[1] - p[1]);
            a += len * crate::element::factor(study.analysis, study.thickness, mesh.nodes[e[1]][0]);
        }
    }
    a
}

/// CalculiX / Abaqus 6-node triangle element code corresponding to a 2D analysis mode.
pub fn calculix_element_type(analysis: Analysis) -> &'static str {
    match analysis {
        Analysis::PlaneStress => "CPS6",
        Analysis::PlaneStrain => "CPE6",
        Analysis::Axisymmetric => "CAX6",
    }
}

fn calculix_material_name(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len().min(64));
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() || ch == '_' {
            out.push(ch.to_ascii_uppercase());
        } else if !out.ends_with('_') {
            out.push('_');
        }
        if out.len() >= 64 {
            break;
        }
    }
    let trimmed = out.trim_matches('_').to_string();
    if trimmed.is_empty() {
        "MAT1".to_string()
    } else if trimmed.as_bytes()[0].is_ascii_digit() {
        format!("MAT_{trimmed}")
    } else {
        trimmed
    }
}

/// Exports the finite-element mesh, material, restraints and work-equivalent nodal loads as an
/// Abaqus / CalculiX input deck (`CPS6`, `CPE6` or `CAX6`).
pub fn to_calculix_inp(study: &Study, mesh: &Mesh) -> Result<String> {
    use std::fmt::Write as _;

    let elem_type = calculix_element_type(study.analysis);
    let mat_name = calculix_material_name(&study.material.name);
    let dtol = study.size().max(1e-12) * 1e-5;
    let fixed = fixed_dofs(study, mesh, dtol)?;

    let mut f = vec![0.0_f64; 2 * mesh.nodes.len()];
    for l in &study.loads {
        if !matches!(l, Load::Displacement { .. }) {
            apply_load(study, mesh, l, dtol, &mut f)?;
        }
    }

    let mut s = String::with_capacity(64 * (mesh.nodes.len() + mesh.elements.len()) + 512);
    let heading = study.name.replace(['\r', '\n'], " ");
    let _ = writeln!(s, "*HEADING");
    let _ = writeln!(s, "{heading} ({elem_type}, exported by Invntr fea2d)");
    let _ = writeln!(s, "*NODE, NSET=NALL");
    for (i, p) in mesh.nodes.iter().enumerate() {
        let _ = writeln!(s, "{}, {:.12e}, {:.12e}, 0.0", i + 1, p[0], p[1]);
    }
    let _ = writeln!(s, "*ELEMENT, TYPE={elem_type}, ELSET=EALL");
    for (eid, e) in mesh.elements.iter().enumerate() {
        let [p0, p1, p2] = [mesh.nodes[e[0]], mesh.nodes[e[1]], mesh.nodes[e[2]]];
        let area2 = (p1[0] - p0[0]) * (p2[1] - p0[1]) - (p1[1] - p0[1]) * (p2[0] - p0[0]);
        let ord = if area2 >= 0.0 {
            *e
        } else {
            [e[0], e[2], e[1], e[5], e[4], e[3]]
        };
        let _ = writeln!(
            s,
            "{}, {}, {}, {}, {}, {}, {}",
            eid + 1,
            ord[0] + 1,
            ord[1] + 1,
            ord[2] + 1,
            ord[3] + 1,
            ord[4] + 1,
            ord[5] + 1
        );
    }
    let _ = writeln!(s, "*MATERIAL, NAME={mat_name}");
    let _ = writeln!(s, "*ELASTIC");
    let _ = writeln!(s, "{:.12e}, {:.12e}", study.material.e, study.material.nu);
    let _ = writeln!(s, "*SOLID SECTION, ELSET=EALL, MATERIAL={mat_name}");
    if matches!(study.analysis, Analysis::PlaneStress | Analysis::PlaneStrain) {
        let _ = writeln!(s, "{:.12e}", study.thickness);
    }
    let _ = writeln!(s, "*STEP");
    let _ = writeln!(s, "*STATIC");

    let mut bc_lines = Vec::new();
    let mut emitted_dof = vec![false; 2 * mesh.nodes.len()];
    for k in 0..mesh.nodes.len() {
        if fixed[2 * k] {
            emitted_dof[2 * k] = true;
            bc_lines.push(format!("{}, 1, 1, 0.0", k + 1));
        }
        if fixed[2 * k + 1] {
            emitted_dof[2 * k + 1] = true;
            bc_lines.push(format!("{}, 2, 2, 0.0", k + 1));
        }
    }
    for l in &study.loads {
        if matches!(l, Load::Displacement { .. }) {
            for (dof_idx, val) in prescribed(mesh, l, dtol)? {
                if !emitted_dof[dof_idx] {
                    emitted_dof[dof_idx] = true;
                    let node_id = dof_idx / 2 + 1;
                    let comp = (dof_idx % 2) + 1;
                    bc_lines.push(format!("{node_id}, {comp}, {comp}, {val:.12e}"));
                }
            }
        }
    }
    if !bc_lines.is_empty() {
        let _ = writeln!(s, "*BOUNDARY");
        for line in bc_lines {
            let _ = writeln!(s, "{line}");
        }
    }

    let load_lines: Vec<String> = f
        .iter()
        .enumerate()
        .filter(|(_, val)| val.abs() > 0.0)
        .map(|(dof_idx, val)| {
            let node_id = dof_idx / 2 + 1;
            let comp = (dof_idx % 2) + 1;
            format!("{node_id}, {comp}, {val:.12e}")
        })
        .collect();
    if !load_lines.is_empty() {
        let _ = writeln!(s, "*CLOAD");
        for line in load_lines {
            let _ = writeln!(s, "{line}");
        }
    }

    let _ = writeln!(s, "*NODE FILE");
    let _ = writeln!(s, "U, RF");
    let _ = writeln!(s, "*EL FILE");
    let _ = writeln!(s, "S, E");
    let _ = writeln!(s, "*END STEP");
    Ok(s)
}

#[cfg(test)]
mod calculix_tests {
    use super::*;

    #[test]
    fn calculix_inp_has_cax6_cards_and_valid_indices() {
        let study: Study = serde_json::from_value(serde_json::json!({
            "name": "test-lame",
            "loops": [[[50.0, 0.0], [100.0, 0.0], [100.0, 10.0], [50.0, 10.0]]],
            "analysis": "axisymmetric",
            "thickness": 1.0,
            "material": { "name": "304-SS (Annealed)", "e": 200000.0, "nu": 0.3 },
            "meshSize": 5.0,
            "supports": [{ "at": { "kind": "segment", "a": [50.0, 0.0], "b": [100.0, 0.0] }, "x": false, "y": true }],
            "loads": [{ "kind": "pressure", "at": { "kind": "segment", "a": [50.0, 0.0], "b": [50.0, 10.0] }, "p": 100.0 }]
        }))
        .expect("valid study json");
        let res = solve(&study).expect("axisymmetric solve succeeds");
        let inp = to_calculix_inp(&study, &res.mesh).expect("inp export succeeds");
        assert!(inp.contains("*ELEMENT, TYPE=CAX6, ELSET=EALL"));
        assert!(inp.contains("*MATERIAL, NAME=304_SS_ANNEALED") || inp.contains("*MATERIAL, NAME=MAT_304_SS_ANNEALED"));
        assert!(inp.contains("*BOUNDARY"));
        assert!(inp.contains("*CLOAD"));
        assert!(inp.contains("*END STEP"));
    }
}
