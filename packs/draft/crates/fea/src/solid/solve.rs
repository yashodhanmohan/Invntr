//! 3D assembly, supports, face loads, the sparse solve and stress recovery.

// Small fixed-size vector arithmetic reads best as index loops.
#![allow(clippy::needless_range_loop)]

use serde::{Deserialize, Serialize};

use super::sweep::{Face, FaceKind, Mesh3, sweep_mesh};
use super::tet;
use super::wedge::{G3, grad, node_natural, principal3, stiffness, stress_at, von_mises6};
use super::{Load3, Selector3, Study3, cross, dot, norm, sub};
use crate::element::{GAUSS6, shape};
use crate::{FeaError, Result};

/// Everything a 3D solve produces. Arrays are per node of `mesh`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Results3 {
    pub mesh: Mesh3,
    pub displacement: Vec<[f64; 3]>,
    /// Nodal-averaged stress `[xx, yy, zz, xy, yz, zx]`.
    pub stress: Vec<[f64; 6]>,
    pub von_mises: Vec<f64>,
    pub summary: Summary3,
    /// Equivalent plastic strain per node (elastic-plastic solves).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plastic_strain: Option<Vec<f64>>,
    /// Contact pressure per node (solves with contact).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub contact_pressure: Option<Vec<f64>>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Summary3 {
    pub nodes: usize,
    pub elements: usize,
    pub dofs: usize,
    pub free_dofs: usize,
    /// Stored entries of the factorised matrix's lower triangle before fill-in.
    pub matrix_entries: usize,
    /// Entries of the Cholesky factor (fill-in shows here).
    pub factor_entries: usize,
    pub max_von_mises: f64,
    pub max_von_mises_at: [f64; 3],
    /// Peak von Mises more than 1.5 element sizes from any supported node (see the 2D summary).
    pub max_von_mises_free: f64,
    pub max_von_mises_free_at: [f64; 3],
    pub max_principal: f64,
    pub min_principal: f64,
    pub max_displacement: f64,
    pub max_displacement_at: [f64; 3],
    pub applied: [f64; 3],
    pub reactions: [f64; 3],
    pub equilibrium_error: f64,
    pub residual: f64,
    pub safety_factor: Option<f64>,
    pub warnings: Vec<String>,
    /// Whether the mesh is fine enough at the peaks ([`crate::convergence::check3`]); "not
    /// checked", with the reason, until that runs.
    #[serde(default)]
    pub convergence: crate::Convergence,
}

impl Summary3 {
    /// The peak the part is judged by: the convergence check's governing peak (its finest
    /// value), else the peak away from supports; with what it is.
    pub fn judged_peak(&self) -> (f64, [f64; 3], String) {
        match self.convergence.governing_point() {
            Some(g) if self.convergence.status != crate::convergence::Status::NotChecked => {
                (g.finest(), [g.at[0], g.at[1], g.z.unwrap_or(0.0)], g.label.clone())
            }
            _ => (self.max_von_mises_free, self.max_von_mises_free_at, "peak away from supports".into()),
        }
    }
}

pub fn solve3(study: &Study3) -> Result<Results3> {
    let mesh = sweep_mesh(study)?;
    solve3_mesh(study, mesh)
}

fn coords(m: &Mesh3, w: &[usize; 18]) -> [[f64; 3]; 18] {
    std::array::from_fn(|i| m.nodes[w[i]])
}

pub(super) fn tet_coords(m: &Mesh3, w: &[usize; 10]) -> [[f64; 3]; 10] {
    std::array::from_fn(|i| m.nodes[w[i]])
}

pub fn solve3_mesh(study: &Study3, mesh: Mesh3) -> Result<Results3> {
    study.check()?;
    let n = mesh.nodes.len();
    let ndof = 3 * n;
    let dtol = study.size().max(1e-12) * 1e-5;
    let fixed = fixed_dofs(study, &mesh, dtol)?;
    let mut f = vec![0.0; ndof];
    for l in &study.loads {
        apply_load(study, &mesh, l, dtol, &mut f)?;
    }
    let adj = node_adjacency(&mesh);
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
    let pattern = Pattern::build(&adj, &map, nfree);
    let mut vals = vec![0.0; pattern.rows.len()];
    for w in &mesh.elements {
        let ke = stiffness(&coords(&mesh, w), &study.material).ok_or_else(|| FeaError::Mesh("a degenerate or inverted 3D element".into()))?;
        pattern.add(&map, w, &ke, &mut vals);
    }
    for w in &mesh.tets {
        let ke =
            tet::stiffness(&tet_coords(&mesh, w), &study.material).ok_or_else(|| FeaError::Mesh("a degenerate or inverted tetrahedron".into()))?;
        pattern.add(&map, w, &ke, &mut vals);
    }
    let sp = springs(study, &mesh, dtol);
    let mut scratch = vec![0.0; ndof];
    add_springs(&sp, Some((&pattern, &map, &mut vals)), &vec![0.0; ndof], &mut scratch);
    let mut x = vec![0.0; nfree];
    for (g, m) in map.iter().enumerate() {
        if *m != usize::MAX {
            x[*m] = f[g];
        }
    }
    let factor_entries = crate::linsolve::cholesky_solve(nfree, &pattern.col_ptr, &pattern.rows, &vals, &mut x)?;
    let mut u = vec![0.0; ndof];
    for (g, m) in map.iter().enumerate() {
        if *m != usize::MAX {
            u[g] = x[*m];
        }
    }
    if u.iter().any(|v| !v.is_finite()) {
        return Err(FeaError::Unrestrained("the displacements are not finite".into()));
    }
    // K·u element by element, for the residual and the reactions.
    let mut ku = vec![0.0; ndof];
    for w in &mesh.elements {
        let Some(ke) = stiffness(&coords(&mesh, w), &study.material) else { continue };
        let dofs: [usize; 54] = std::array::from_fn(|i| 3 * w[i / 3] + i % 3);
        for (i, gi) in dofs.iter().enumerate() {
            ku[*gi] += dofs.iter().enumerate().map(|(j, gj)| ke[i * 54 + j] * u[*gj]).sum::<f64>();
        }
    }
    for w in &mesh.tets {
        let Some(ke) = tet::stiffness(&tet_coords(&mesh, w), &study.material) else { continue };
        let dofs: [usize; 30] = std::array::from_fn(|i| 3 * w[i / 3] + i % 3);
        for (i, gi) in dofs.iter().enumerate() {
            ku[*gi] += dofs.iter().enumerate().map(|(j, gj)| ke[i * 30 + j] * u[*gj]).sum::<f64>();
        }
    }
    // The springs' forces: on the structure through ku, and reactions for the balance.
    let mut spring_f = vec![0.0; ndof];
    add_springs(&sp, None, &u, &mut spring_f);
    for (k, v) in ku.iter_mut().zip(&spring_f) {
        *k += v;
    }
    let (mut rnum, mut rden) = (0.0, 0.0);
    let (mut applied, mut reactions) = ([0.0; 3], [0.0; 3]);
    for g in 0..ndof {
        applied[g % 3] += f[g];
        reactions[g % 3] -= spring_f[g];
        if fixed[g] {
            reactions[g % 3] += ku[g] - f[g];
        } else {
            rnum += (ku[g] - f[g]).powi(2);
            rden += f[g] * f[g];
        }
    }
    let load_scale: f64 = f.chunks(3).map(|c| (c[0] * c[0] + c[1] * c[1] + c[2] * c[2]).sqrt()).sum();
    let residual = if rden > 0.0 { (rnum / rden).sqrt() } else { rnum.sqrt() };
    if residual > 1e-6 {
        return Err(FeaError::Unrestrained(format!(
            "the solution does not satisfy the equations (residual {residual:.2e}); the model can probably move freely"
        )));
    }
    let disp: Vec<[f64; 3]> = (0..n).map(|i| [u[3 * i], u[3 * i + 1], u[3 * i + 2]]).collect();
    let stress = recover(study, &mesh, &u);
    let vm: Vec<f64> = stress.iter().map(|s| von_mises6(*s)).collect();
    let near = near_supports(study, &mesh, &fixed);
    let summary = summarise(
        study,
        &mesh,
        &disp,
        &stress,
        &vm,
        &near,
        Sums { applied, reactions, residual, nfree, entries: pattern.rows.len(), factor_entries, load_scale },
    );
    Ok(Results3 { mesh, displacement: disp, stress, von_mises: vm, summary, plastic_strain: None, contact_pressure: None })
}

/// The upper-triangle CSC pattern of the free-dof stiffness matrix, built from node adjacency
/// (no triplet list: 3D triplets would need gigabytes).
pub(super) struct Pattern {
    pub(super) col_ptr: Vec<usize>,
    pub(super) rows: Vec<usize>,
}

/// For each node, the sorted nodes that share an element with it (itself included).
pub(super) fn node_adjacency(mesh: &Mesh3) -> Vec<Vec<u32>> {
    let mut adj: Vec<Vec<u32>> = vec![Vec::new(); mesh.nodes.len()];
    let elems = mesh.elements.iter().map(|w| &w[..]).chain(mesh.tets.iter().map(|w| &w[..]));
    for w in elems {
        for a in w {
            adj[*a].extend(w.iter().map(|b| *b as u32));
        }
    }
    for a in &mut adj {
        a.sort_unstable();
        a.dedup();
    }
    adj
}

impl Pattern {
    pub(super) fn build(adj: &[Vec<u32>], map: &[usize], nfree: usize) -> Pattern {
        let n = adj.len();
        let mut cols: Vec<Vec<usize>> = vec![Vec::new(); nfree];
        for a in 0..n {
            for i in 0..3 {
                let c = map[3 * a + i];
                if c == usize::MAX {
                    continue;
                }
                let col = &mut cols[c];
                for b in &adj[a] {
                    for j in 0..3 {
                        let r = map[3 * (*b as usize) + j];
                        if r != usize::MAX && r <= c {
                            col.push(r);
                        }
                    }
                }
                col.sort_unstable();
                col.dedup();
            }
        }
        let mut col_ptr = Vec::with_capacity(nfree + 1);
        col_ptr.push(0);
        let mut rows = Vec::with_capacity(cols.iter().map(Vec::len).sum());
        for c in cols {
            rows.extend(c);
            col_ptr.push(rows.len());
        }
        Pattern { col_ptr, rows }
    }

    pub(super) fn add(&self, map: &[usize], w: &[usize], ke: &[f64], vals: &mut [f64]) {
        let nd = 3 * w.len();
        for i in 0..nd {
            let c = map[3 * w[i / 3] + i % 3];
            if c == usize::MAX {
                continue;
            }
            let (lo, hi) = (self.col_ptr[c], self.col_ptr[c + 1]);
            let col = &self.rows[lo..hi];
            for j in 0..nd {
                let r = map[3 * w[j / 3] + j % 3];
                if r == usize::MAX || r > c {
                    continue;
                }
                if let Ok(pos) = col.binary_search(&r) {
                    vals[lo + pos] += ke[j * nd + i];
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Selection

/// The profile nodes a 2D selector picks: those inside it plus the midside nodes of the
/// profile edges it picks.
fn profile_nodes(mesh: &Mesh3, sel: &crate::Selector, dtol: f64) -> Vec<bool> {
    let p = &mesh.profile;
    let mut hit: Vec<bool> = p.nodes.iter().map(|q| sel.contains(*q, dtol)).collect();
    for e in crate::solve::selected_edges(p, sel, dtol) {
        hit[e[1]] = true;
    }
    hit
}

fn point_hit(sel: &Selector3, q: [f64; 3], dtol: f64, slack: f64) -> bool {
    match sel {
        Selector3::Box { min, max } => (0..3).all(|k| q[k] >= min[k].min(max[k]) - dtol - slack && q[k] <= min[k].max(max[k]) + dtol + slack),
        Selector3::Plane { point, normal, tol } => (dot(sub(q, *point), *normal) / norm(*normal)).abs() <= tol.unwrap_or(dtol) + slack,
        Selector3::Cylinder { point, axis, radius, tol } => {
            let a = norm(*axis);
            let d = sub(q, *point);
            let along = dot(d, *axis) / a;
            let r = (dot(d, d) - along * along).max(0.0).sqrt();
            (r - radius).abs() <= tol.unwrap_or(dtol.max(radius * 0.01)) + slack
        }
        Selector3::Profile { .. } | Selector3::Start | Selector3::End | Selector3::Faces { .. } => false,
    }
}

/// Nodes a selector picks.
pub fn select_nodes(mesh: &Mesh3, sel: &Selector3, dtol: f64) -> Vec<bool> {
    let n2 = mesh.profile.nodes.len();
    match sel {
        Selector3::Profile { at } => {
            let hit = profile_nodes(mesh, at, dtol);
            (0..mesh.nodes.len()).map(|i| hit[i % n2]).collect()
        }
        Selector3::Start => (0..mesh.nodes.len()).map(|i| !mesh.closed && mesh.plane_of(i) == 0).collect(),
        Selector3::End => (0..mesh.nodes.len()).map(|i| !mesh.closed && mesh.plane_of(i) == mesh.planes - 1).collect(),
        _ => {
            let mut hit: Vec<bool> = mesh.nodes.iter().map(|q| point_hit(sel, *q, dtol, 0.0)).collect();
            for fi in select_faces(mesh, sel, dtol) {
                for k in &mesh.faces[fi].nodes {
                    hit[*k] = true;
                }
            }
            hit
        }
    }
}

/// Boundary faces a selector picks.
pub fn select_faces(mesh: &Mesh3, sel: &Selector3, dtol: f64) -> Vec<usize> {
    match sel {
        Selector3::Profile { at } => {
            let edges: std::collections::HashSet<[usize; 3]> = crate::solve::selected_edges(&mesh.profile, at, dtol).into_iter().copied().collect();
            let picked: std::collections::HashSet<usize> =
                mesh.profile.boundary.iter().enumerate().filter(|(_, e)| edges.contains(*e)).map(|(i, _)| i).collect();
            mesh.faces
                .iter()
                .enumerate()
                .filter(|(_, f)| matches!(f.kind, FaceKind::Side { edge } if picked.contains(&edge)))
                .map(|(i, _)| i)
                .collect()
        }
        Selector3::Start => mesh.faces.iter().enumerate().filter(|(_, f)| f.kind == FaceKind::Start).map(|(i, _)| i).collect(),
        Selector3::End => mesh.faces.iter().enumerate().filter(|(_, f)| f.kind == FaceKind::End).map(|(i, _)| i).collect(),
        Selector3::Faces { faces } => {
            let want: std::collections::HashSet<u32> = faces.iter().copied().collect();
            mesh.faces.iter().enumerate().filter(|(_, f)| matches!(f.kind, FaceKind::Brep { face } if want.contains(&face))).map(|(i, _)| i).collect()
        }
        _ => mesh
            .faces
            .iter()
            .enumerate()
            .filter(|(_, f)| {
                let corners: &[usize] = if f.nodes.len() == 9 { &[0, 2, 6, 8] } else { &[0, 1, 2] };
                let size = norm(sub(mesh.nodes[f.nodes[corners[0]]], mesh.nodes[f.nodes[corners[1]]]));
                corners.iter().all(|c| point_hit(sel, mesh.nodes[f.nodes[*c]], dtol, 0.0))
                    && f.nodes.iter().all(|k| point_hit(sel, mesh.nodes[*k], dtol, 0.1 * size))
            })
            .map(|(i, _)| i)
            .collect(),
    }
}

pub(super) fn fixed_dofs(study: &Study3, mesh: &Mesh3, dtol: f64) -> Result<Vec<bool>> {
    let mut fixed = vec![false; 3 * mesh.nodes.len()];
    for (i, s) in study.supports.iter().enumerate() {
        let hit = select_nodes(mesh, &s.at, dtol);
        let mut count = 0;
        for (k, h) in hit.iter().enumerate() {
            if *h && s.normal.is_some() {
                count += 1;
            } else if *h {
                count += 1;
                fixed[3 * k] |= s.x;
                fixed[3 * k + 1] |= s.y;
                fixed[3 * k + 2] |= s.z;
            }
        }
        if count == 0 {
            return Err(FeaError::Input(format!("support {} (\"{}\") selects no mesh nodes; check its position", i + 1, s.label)));
        }
    }
    if !fixed.iter().any(|f| *f) && !study.supports.iter().any(|s| s.normal.is_some()) {
        return Err(FeaError::Unrestrained("no supports".into()));
    }
    Ok(fixed)
}

/// Springs holding nodes along a direction (supports with a `normal`): (node, unit normal,
/// stiffness).
pub(super) fn springs(study: &Study3, mesh: &Mesh3, dtol: f64) -> Vec<(usize, [f64; 3], f64)> {
    let k = 1e4 * study.material.e * study.element_size();
    let mut out = Vec::new();
    for s in &study.supports {
        let Some(n) = s.normal else { continue };
        let l = norm(n);
        let n = n.map(|v| v / l);
        for (i, h) in select_nodes(mesh, &s.at, dtol).iter().enumerate() {
            if *h {
                out.push((i, n, k));
            }
        }
    }
    out
}

/// Add the springs' stiffness to the matrix and their forces at `u` to `fint`.
pub(super) fn add_springs(springs: &[(usize, [f64; 3], f64)], pattern: Option<(&Pattern, &[usize], &mut [f64])>, u: &[f64], fint: &mut [f64]) {
    let mut pattern = pattern;
    for (node, n, k) in springs {
        let un: f64 = (0..3).map(|c| u[3 * node + c] * n[c]).sum();
        for c in 0..3 {
            fint[3 * node + c] += k * un * n[c];
        }
        if let Some((p, map, vals)) = pattern.as_mut() {
            let ke: Vec<f64> = (0..9).map(|q| k * n[q / 3] * n[q % 3]).collect();
            p.add(map, &[*node], &ke, vals);
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Loads

/// Integrates `N_i · g(point, unit outward normal) dA` over a face into `f`; returns its area.
fn face_integrate(mesh: &Mesh3, face: &Face, f: &mut [f64], g: &dyn Fn([f64; 3], [f64; 3]) -> [f64; 3]) -> f64 {
    let mut area = 0.0;
    let mut add = |nn: &[f64], ts: [f64; 3], tt: [f64; 3], w: f64| {
        let nraw = cross(ts, tt);
        let a = norm(nraw);
        if a <= 0.0 {
            return;
        }
        let nrm = [face.sign * nraw[0] / a, face.sign * nraw[1] / a, face.sign * nraw[2] / a];
        let mut x = [0.0; 3];
        for (k, nk) in nn.iter().enumerate() {
            for c in 0..3 {
                x[c] += nk * mesh.nodes[face.nodes[k]][c];
            }
        }
        let t = g(x, nrm);
        let da = w * a;
        area += da;
        for (k, nk) in nn.iter().enumerate() {
            for c in 0..3 {
                f[3 * face.nodes[k] + c] += nk * t[c] * da;
            }
        }
    };
    let pos = |k: usize| mesh.nodes[face.nodes[k]];
    if face.nodes.len() == 9 {
        let l3 = |z: f64| ([0.5 * z * (z - 1.0), 1.0 - z * z, 0.5 * z * (z + 1.0)], [z - 0.5, -2.0 * z, z + 0.5]);
        for &(s, ws) in &G3 {
            for &(t, wt) in &G3 {
                let ((ns, ds), (nt, dt)) = (l3(s), l3(t));
                let mut nn = [0.0; 9];
                let (mut ts, mut tt) = ([0.0; 3], [0.0; 3]);
                for j in 0..3 {
                    for i in 0..3 {
                        let k = j * 3 + i;
                        nn[k] = ns[i] * nt[j];
                        for c in 0..3 {
                            ts[c] += ds[i] * nt[j] * pos(k)[c];
                            tt[c] += ns[i] * dt[j] * pos(k)[c];
                        }
                    }
                }
                add(&nn, ts, tt, ws * wt);
            }
        }
    } else {
        for &(xi, eta, w) in &GAUSS6 {
            let (nn, dx, de) = shape(xi, eta);
            let (mut ts, mut tt) = ([0.0; 3], [0.0; 3]);
            for k in 0..6 {
                for c in 0..3 {
                    ts[c] += dx[k] * pos(k)[c];
                    tt[c] += de[k] * pos(k)[c];
                }
            }
            add(&nn, ts, tt, w * 0.5);
        }
    }
    area
}

pub(super) fn apply_load(study: &Study3, mesh: &Mesh3, l: &Load3, dtol: f64, f: &mut [f64]) -> Result<()> {
    let faces = |at: &Selector3| -> Result<Vec<usize>> {
        let fs = select_faces(mesh, at, dtol);
        if fs.is_empty() {
            return Err(FeaError::Input(format!("load \"{}\" selects no boundary faces; check its position", l.label())));
        }
        Ok(fs)
    };
    match l {
        Load3::Pressure { at, p, .. } => {
            for fi in faces(at)? {
                face_integrate(mesh, &mesh.faces[fi], f, &|_, n| [-p * n[0], -p * n[1], -p * n[2]]);
            }
        }
        Load3::Traction { at, t, .. } => {
            for fi in faces(at)? {
                face_integrate(mesh, &mesh.faces[fi], f, &|_, _| *t);
            }
        }
        Load3::Force { at, f: total, .. } => {
            let mut unit = vec![0.0; f.len()];
            let area: f64 = faces(at)?.iter().map(|fi| face_integrate(mesh, &mesh.faces[*fi], &mut unit, &|_, _| [1.0, 1.0, 1.0])).sum();
            if area <= 0.0 {
                return Err(FeaError::Input(format!("load \"{}\" selects faces of zero area", l.label())));
            }
            for (g, v) in unit.iter().enumerate() {
                f[g] += v * total[g % 3] / area;
            }
        }
        Load3::Body { a, density, .. } => {
            for w in &mesh.elements {
                let xyz = coords(mesh, w);
                for &(xi, eta, wt) in &GAUSS6 {
                    for &(zeta, wz) in &G3 {
                        let Some(g) = grad(&xyz, xi, eta, zeta) else { continue };
                        let dv = wt * 0.5 * wz * g.det.abs();
                        for k in 0..18 {
                            for c in 0..3 {
                                f[3 * w[k] + c] += g.n[k] * density * a[c] * dv;
                            }
                        }
                    }
                }
            }
            for w in &mesh.tets {
                let Some(nw) = tet::body_weights(&tet_coords(mesh, w)) else { continue };
                for k in 0..10 {
                    for c in 0..3 {
                        f[3 * w[k] + c] += nw[k] * density * a[c];
                    }
                }
            }
        }
    }
    let _ = study;
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Results

fn recover(study: &Study3, mesh: &Mesh3, u: &[f64]) -> Vec<[f64; 6]> {
    let mut acc = vec![[0.0; 6]; mesh.nodes.len()];
    let mut cnt = vec![0u32; mesh.nodes.len()];
    for w in &mesh.elements {
        let xyz = coords(mesh, w);
        let ue: [f64; 54] = std::array::from_fn(|i| u[3 * w[i / 3] + i % 3]);
        for k in 0..18 {
            let (xi, eta, zeta) = node_natural(k);
            if let Some(s) = stress_at(&xyz, &ue, &study.material, xi, eta, zeta) {
                for c in 0..6 {
                    acc[w[k]][c] += s[c];
                }
                cnt[w[k]] += 1;
            }
        }
    }
    for w in &mesh.tets {
        let xyz = tet_coords(mesh, w);
        let ue: [f64; 30] = std::array::from_fn(|i| u[3 * w[i / 3] + i % 3]);
        // The stress is linear in the element: its value at each node is exact for the element.
        for (k, (xi, eta, zeta)) in tet::NODE_XI.iter().enumerate() {
            if let Some(s) = tet::stress_at(&xyz, &ue, &study.material, *xi, *eta, *zeta) {
                for c in 0..6 {
                    acc[w[k]][c] += s[c];
                }
                cnt[w[k]] += 1;
            }
        }
    }
    acc.iter().zip(&cnt).map(|(s, c)| if *c > 0 { s.map(|v| v / f64::from(*c)) } else { [0.0; 6] }).collect()
}

pub(super) fn near_supports(study: &Study3, mesh: &Mesh3, fixed: &[bool]) -> Vec<bool> {
    let r = 1.5 * study.element_size();
    let mut sup: Vec<[f64; 3]> =
        (0..mesh.nodes.len()).filter(|k| fixed[3 * k] || fixed[3 * k + 1] || fixed[3 * k + 2]).map(|k| mesh.nodes[k]).collect();
    if sup.len() > 3000 {
        let step = sup.len() / 3000 + 1;
        sup = sup.into_iter().step_by(step).collect();
    }
    mesh.nodes.iter().map(|p| sup.iter().any(|q| norm(sub(*p, *q)) <= r)).collect()
}

pub(super) struct Sums {
    pub(super) applied: [f64; 3],
    pub(super) reactions: [f64; 3],
    pub(super) residual: f64,
    pub(super) nfree: usize,
    pub(super) entries: usize,
    pub(super) factor_entries: usize,
    pub(super) load_scale: f64,
}

pub(super) fn summarise(study: &Study3, mesh: &Mesh3, disp: &[[f64; 3]], stress: &[[f64; 6]], vm: &[f64], near: &[bool], s: Sums) -> Summary3 {
    let n = mesh.nodes.len();
    let mag = |d: &[f64; 3]| norm(*d);
    let ivm = (0..n).max_by(|a, b| vm[*a].total_cmp(&vm[*b])).unwrap_or(0);
    let ifree = (0..n).filter(|i| !near[*i]).max_by(|a, b| vm[*a].total_cmp(&vm[*b])).unwrap_or(ivm);
    let idisp = (0..n).max_by(|a, b| mag(&disp[*a]).total_cmp(&mag(&disp[*b]))).unwrap_or(0);
    let (mut pmax, mut pmin) = (f64::NEG_INFINITY, f64::INFINITY);
    for st in stress {
        let p = principal3(*st);
        pmax = pmax.max(p[0]);
        pmin = pmin.min(p[2]);
    }
    let num = norm([s.applied[0] + s.reactions[0], s.applied[1] + s.reactions[1], s.applied[2] + s.reactions[2]]);
    // Relative to the sum of nodal load magnitudes: balanced loads (pressure in a ring) sum to
    // nothing, so their resultant is no scale.
    let den = s.load_scale;
    let at = |i: usize| mesh.nodes.get(i).copied().unwrap_or([0.0; 3]);
    let (max_vm, free_vm) = (vm.get(ivm).copied().unwrap_or(0.0), vm.get(ifree).copied().unwrap_or(0.0));
    let mut warnings = mesh.warnings.clone();
    if near.get(ivm).copied().unwrap_or(false) && free_vm < 0.98 * max_vm {
        warnings.push(format!(
            "the overall peak ({max_vm:.4}) sits at a support, where a rigid restraint makes the stress singular; the part is judged by the peak away from supports"
        ));
    }
    Summary3 {
        nodes: n,
        elements: mesh.elements.len() + mesh.tets.len(),
        dofs: 3 * n,
        free_dofs: s.nfree,
        matrix_entries: s.entries,
        factor_entries: s.factor_entries,
        max_von_mises: max_vm,
        max_von_mises_at: at(ivm),
        max_von_mises_free: free_vm,
        max_von_mises_free_at: at(ifree),
        max_principal: pmax,
        min_principal: pmin,
        max_displacement: disp.get(idisp).map(mag).unwrap_or(0.0),
        max_displacement_at: at(idisp),
        applied: s.applied,
        reactions: s.reactions,
        equilibrium_error: if den > 0.0 { num / den } else { num },
        residual: s.residual,
        safety_factor: study.material.yield_strength.filter(|_| free_vm > 0.0).map(|y| y / free_vm),
        warnings,
        convergence: crate::Convergence::default(),
    }
}
