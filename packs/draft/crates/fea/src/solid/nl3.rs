//! Elastic-plastic 3D solves on tetrahedral meshes: J2 plasticity with isotropic hardening at
//! the Gauss points ([`crate::plastic`], the same stress update as in 2D), load stages ramped in
//! increments, Newton–Raphson with the consistent tangent and a backtracking line search, and an
//! increment halved when it does not converge. Stages and settings are the 2D ones
//! ([`crate::Nonlinear`]): each stage ramps every load from the previous stage's factor to its own.

// Small fixed-size matrix arithmetic reads best as index loops.
#![allow(clippy::needless_range_loop)]

use super::contact3::{ContactSet3, Pairing};
use super::solve::{Pattern, Sums, add_springs, apply_load, fixed_dofs, near_supports, node_adjacency, springs, summarise, tet_coords};
use super::sweep::{Mesh3, sweep_mesh};
use super::tet::{NODE_XI, grad, rule};
use super::{Results3, Study3, principal3, von_mises6};
use crate::plastic::{PointState, update};
use crate::{FeaError, Nonlinear, Progress, Result, Stage};

/// Most increments one solve may take (all stages, cuts included).
const MAX_INCREMENTS: u32 = 5_000;

/// One stage's results.
pub type Stage3 = (String, Results3);

/// An element's contribution at the current displacements.
struct Elem {
    fint: [f64; 30],
    k: Vec<f64>,
    states: Vec<PointState>,
    stress: Vec<[f64; 6]>,
}

/// B·u at a Gauss point (Voigt strain with engineering shears) and the Cartesian gradients.
fn strain(dn: &[[f64; 3]; 10], ue: &[f64; 30]) -> [f64; 6] {
    let mut h = [[0.0; 3]; 3];
    for a in 0..10 {
        for i in 0..3 {
            for j in 0..3 {
                h[i][j] += ue[3 * a + i] * dn[a][j];
            }
        }
    }
    [h[0][0], h[1][1], h[2][2], h[0][1] + h[1][0], h[1][2] + h[2][1], h[2][0] + h[0][2]]
}

/// The columns of B for node `a`: d(strain)/d(u_a,i).
fn b_cols(d: [f64; 3]) -> [[f64; 6]; 3] {
    [[d[0], 0.0, 0.0, d[1], 0.0, d[2]], [0.0, d[1], 0.0, d[0], d[2], 0.0], [0.0, 0.0, d[2], 0.0, d[1], d[0]]]
}

fn element(xyz: &[[f64; 3]; 10], ue: &[f64; 30], m: &crate::Material, prev: &[PointState], tangent: bool) -> Option<Elem> {
    let pts = rule(xyz);
    let mut out = Elem {
        fint: [0.0; 30],
        k: if tangent { vec![0.0; 900] } else { Vec::new() },
        states: Vec::with_capacity(pts.len()),
        stress: Vec::with_capacity(pts.len()),
    };
    for (g, &(xi, eta, zeta, w)) in pts.iter().enumerate() {
        let gr = grad(xyz, xi, eta, zeta)?;
        if gr.det <= 0.0 {
            return None;
        }
        let dv = w * gr.det;
        let eps = strain(&gr.dn, ue);
        let up = update(m, &eps, prev.get(g).unwrap_or(&PointState::default()));
        let bc: [[[f64; 6]; 3]; 10] = std::array::from_fn(|a| b_cols(gr.dn[a]));
        for a in 0..10 {
            for i in 0..3 {
                out.fint[3 * a + i] += (0..6).map(|r| bc[a][i][r] * up.stress[r]).sum::<f64>() * dv;
            }
        }
        if tangent {
            for a in 0..10 {
                for i in 0..3 {
                    // C·B column for (a, i).
                    let cb: [f64; 6] = std::array::from_fn(|r| (0..6).map(|c| up.tangent[r][c] * bc[a][i][c]).sum());
                    for b in 0..10 {
                        for j in 0..3 {
                            let v: f64 = (0..6).map(|r| bc[b][j][r] * cb[r]).sum();
                            out.k[(3 * b + j) * 30 + 3 * a + i] += v * dv;
                        }
                    }
                }
            }
        }
        out.states.push(up.state);
        out.stress.push(up.stress);
    }
    Some(out)
}

/// The whole mesh at displacements `u`.
struct Assembly {
    fint: Vec<f64>,
    vals: Vec<f64>,
    states: Vec<Vec<PointState>>,
    stress: Vec<Vec<[f64; 6]>>,
    /// Contact pressure at each slave point, per contact set.
    pressure: Vec<Vec<f64>>,
}

/// The contact state an assembly uses: per contact set, each slave point's pairing and whether
/// it is pushed (active).
#[derive(Clone, Debug, Default, PartialEq)]
struct ContactState {
    pairing: Vec<Vec<Option<Pairing>>>,
    active: Vec<Vec<bool>>,
}

#[allow(clippy::too_many_arguments)]
fn assemble(
    study: &Study3,
    mesh: &Mesh3,
    pattern: &Pattern,
    map: &[usize],
    u: &[f64],
    committed: &[Vec<PointState>],
    tangent: bool,
    contacts: &[ContactSet3],
    cs: &ContactState,
    sp: &[(usize, [f64; 3], f64)],
) -> Result<Assembly> {
    let mut a = Assembly {
        fint: vec![0.0; u.len()],
        vals: if tangent { vec![0.0; pattern.rows.len()] } else { Vec::new() },
        states: Vec::with_capacity(mesh.tets.len()),
        stress: Vec::with_capacity(mesh.tets.len()),
        pressure: vec![Vec::new(); contacts.len()],
    };
    for (ci, c) in contacts.iter().enumerate() {
        let mut press = vec![0.0; c.points.len()];
        for (i, pr) in cs.pairing.get(ci).map(Vec::as_slice).unwrap_or(&[]).iter().enumerate() {
            let (Some(p), true) = (pr, cs.active.get(ci).and_then(|v| v.get(i)).copied().unwrap_or(false)) else { continue };
            let g = c.gap(mesh, u, i, p);
            let w = c.points[i].w;
            press[i] = -c.k * g;
            let (nodes, dg) = c.gradient(i, p);
            for (j, v) in dg.iter().enumerate() {
                a.fint[3 * nodes[j / 3] + j % 3] += c.k * w * g * v;
            }
            if tangent {
                let ke: Vec<f64> = (0..36 * 36).map(|q| c.k * w * dg[q / 36] * dg[q % 36]).collect();
                pattern.add(map, &nodes, &ke, &mut a.vals);
            }
        }
        a.pressure[ci] = press;
    }
    if tangent {
        add_springs(sp, Some((pattern, map, &mut a.vals)), u, &mut a.fint);
    } else {
        add_springs(sp, None, u, &mut a.fint);
    }
    for (e, w) in mesh.tets.iter().enumerate() {
        let xyz = tet_coords(mesh, w);
        let ue: [f64; 30] = std::array::from_fn(|i| u[3 * w[i / 3] + i % 3]);
        let el = element(&xyz, &ue, &study.material, committed.get(e).map(Vec::as_slice).unwrap_or(&[]), tangent)
            .ok_or_else(|| FeaError::Mesh("a degenerate or inverted tetrahedron".into()))?;
        for i in 0..30 {
            a.fint[3 * w[i / 3] + i % 3] += el.fint[i];
        }
        if tangent {
            pattern.add(map, w, &el.k, &mut a.vals);
        }
        a.states.push(el.states);
        a.stress.push(el.stress);
    }
    Ok(a)
}

/// Nodal values of a field known at each element's Gauss points: a least-squares linear fit in
/// the element (exact for the 4-point rule's linear stresses), evaluated at its nodes and
/// averaged where elements meet.
fn to_nodes<const K: usize>(mesh: &Mesh3, gp: &[Vec<[f64; K]>]) -> Vec<[f64; K]> {
    let mut acc = vec![[0.0; K]; mesh.nodes.len()];
    let mut cnt = vec![0u32; mesh.nodes.len()];
    for (e, w) in mesh.tets.iter().enumerate() {
        let Some(vals) = gp.get(e) else { continue };
        let pts = rule(&tet_coords(mesh, w));
        // Normal equations for f = c0 + c1 ξ + c2 η + c3 ζ.
        let mut ata = [[0.0; 4]; 4];
        let mut atb = [[0.0; K]; 4];
        for (g, &(xi, eta, zeta, _)) in pts.iter().enumerate() {
            let row = [1.0, xi, eta, zeta];
            let Some(v) = vals.get(g) else { continue };
            for r in 0..4 {
                for c in 0..4 {
                    ata[r][c] += row[r] * row[c];
                }
                for k in 0..K {
                    atb[r][k] += row[r] * v[k];
                }
            }
        }
        let Some(coef) = solve4(ata, atb) else { continue };
        for (n, (xi, eta, zeta)) in NODE_XI.iter().enumerate() {
            let row = [1.0, *xi, *eta, *zeta];
            for k in 0..K {
                acc[w[n]][k] += (0..4).map(|r| row[r] * coef[r][k]).sum::<f64>();
            }
            cnt[w[n]] += 1;
        }
    }
    acc.iter().zip(&cnt).map(|(s, c)| if *c > 0 { s.map(|v| v / f64::from(*c)) } else { [0.0; K] }).collect()
}

/// Gaussian elimination with partial pivoting for a 4×4 system with K right-hand sides.
fn solve4<const K: usize>(mut a: [[f64; 4]; 4], mut b: [[f64; K]; 4]) -> Option<[[f64; K]; 4]> {
    for c in 0..4 {
        let p = (c..4).max_by(|x, y| a[*x][c].abs().total_cmp(&a[*y][c].abs()))?;
        if a[p][c].abs() < 1e-300 {
            return None;
        }
        a.swap(c, p);
        b.swap(c, p);
        for r in 0..4 {
            if r != c {
                let f = a[r][c] / a[c][c];
                for k in c..4 {
                    a[r][k] -= f * a[c][k];
                }
                for k in 0..K {
                    b[r][k] -= f * b[c][k];
                }
            }
        }
    }
    for r in 0..4 {
        for k in 0..K {
            b[r][k] /= a[r][r];
        }
    }
    Some(b)
}

/// Meshes the study and solves it in stages.
pub fn solve3_nonlinear(study: &Study3, progress: Option<&Progress>) -> Result<Vec<Stage3>> {
    let mesh = sweep_mesh(study)?;
    solve3_nonlinear_mesh(study, mesh, progress)
}

pub fn solve3_nonlinear_mesh(study: &Study3, mesh: Mesh3, progress: Option<&Progress>) -> Result<Vec<Stage3>> {
    study.check()?;
    if !mesh.elements.is_empty() || mesh.tets.is_empty() {
        return Err(FeaError::Input("3D elastic-plastic and contact solves need a tetrahedral mesh (an imported part)".into()));
    }
    let settings = study.nonlinear.clone().unwrap_or_default();
    if !(settings.tolerance.is_finite() && settings.tolerance > 0.0) || settings.max_iterations == 0 {
        return Err(FeaError::Input("nonlinear settings need a positive tolerance and iteration count".into()));
    }
    let nl = study.loads.len();
    let stages: Vec<Stage> = if settings.stages.is_empty() {
        vec![Stage { name: "Load".into(), factors: vec![1.0; nl], increments: 10, thermal: None }]
    } else {
        settings.stages.clone()
    };
    if stages.iter().any(|s| s.increments == 0 || s.factors.len() > nl || s.factors.iter().any(|f| !f.is_finite())) {
        return Err(FeaError::Input("each stage needs 1 or more increments and at most one finite factor per load".into()));
    }
    let n = 3 * mesh.nodes.len();
    let dtol = study.size().max(1e-12) * 1e-5;
    let fixed = fixed_dofs(study, &mesh, dtol)?;
    let mut map = vec![usize::MAX; n];
    let mut nfree = 0;
    for (i, m) in map.iter_mut().enumerate() {
        if !fixed[i] {
            *m = nfree;
            nfree += 1;
        }
    }
    let contacts: Vec<ContactSet3> = study.contacts.iter().map(|c| ContactSet3::new(study, &mesh, c, dtol)).collect::<Result<_>>()?;
    let sp = springs(study, &mesh, dtol);
    let base_adj = node_adjacency(&mesh);
    let mut fl = Vec::with_capacity(nl);
    for l in &study.loads {
        let mut f = vec![0.0; n];
        apply_load(study, &mesh, l, dtol, &mut f)?;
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
    let free_norm = |v: &[f64]| v.iter().enumerate().filter(|(i, _)| !fixed[*i]).map(|(_, x)| x * x).sum::<f64>().sqrt();
    let mut fref = stages.iter().map(|s| free_norm(&ext(&s.factors))).fold(0.0f64, f64::max);
    if fref <= 0.0 && !contacts.is_empty() {
        // Contact alone (a shrink fit): a stress of 1e-4·E over the slave faces.
        let area: f64 = contacts.iter().flat_map(|c| c.points.iter().map(|p| p.w)).sum();
        fref = 1e-4 * study.material.e * area;
    }
    if fref <= 0.0 {
        return Err(FeaError::Input("the stages apply no load".into()));
    }
    let mut u = vec![0.0; n];
    let mut committed: Vec<Vec<PointState>> = vec![Vec::new(); mesh.tets.len()];
    let solver = Solver {
        study,
        mesh: &mesh,
        map: &map,
        fixed: &fixed,
        nfree,
        base_adj: &base_adj,
        contacts: &contacts,
        springs: &sp,
        settings: &settings,
        progress,
        fref,
    };
    let mut cstate = ContactState::default();
    let mut lam = vec![0.0; nl];
    let (mut total_inc, mut cuts) = (0u32, 0u32);
    let mut out = Vec::new();
    for (si, stage) in stages.iter().enumerate() {
        if let Some(p) = progress {
            p.update(|st| {
                st.stage = si;
                st.stages = stages.len();
                st.stage_name = stage.name.clone();
                st.fraction = 0.0;
            });
        }
        let target: Vec<f64> = (0..nl).map(|i| stage.factors.get(i).copied().unwrap_or(0.0)).collect();
        let start = lam.clone();
        let (mut done, mut step) = (0.0f64, 1.0 / f64::from(stage.increments));
        let mut last = None;
        while done < 1.0 - 1e-12 {
            let to = (done + step).min(1.0);
            let lam_to: Vec<f64> = (0..nl).map(|i| start[i] + (target[i] - start[i]) * to).collect();
            let fext = ext(&lam_to);
            match solver.increment(&u, &committed, &fext, &cstate) {
                Ok((u_new, asm, cs)) => {
                    u = u_new;
                    cstate = cs;
                    committed = asm.states.clone();
                    last = Some(asm);
                    lam = lam_to;
                    done = to;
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
        let asm = match last {
            Some(a) => a,
            None => {
                let pattern = solver.pattern(&cstate);
                assemble(study, &mesh, &pattern, &map, &u, &committed, false, &contacts, &cstate, &sp)?
            }
        };
        let pattern = solver.pattern(&cstate);
        out.push((stage.name.clone(), stage_results(study, &mesh, &fixed, &u, &asm, &ext(&lam), nfree, &pattern, &contacts, &sp, fref)));
    }
    Ok(out)
}

/// What every Newton iteration needs.
struct Solver<'a> {
    study: &'a Study3,
    mesh: &'a Mesh3,
    map: &'a [usize],
    fixed: &'a [bool],
    nfree: usize,
    base_adj: &'a [Vec<u32>],
    contacts: &'a [ContactSet3],
    springs: &'a [(usize, [f64; 3], f64)],
    settings: &'a Nonlinear,
    progress: Option<&'a Progress>,
    fref: f64,
}

impl Solver<'_> {
    /// The matrix pattern: the elements' couplings plus each pairing's slave and master nodes.
    fn pattern(&self, cs: &ContactState) -> Pattern {
        if self.contacts.is_empty() {
            return Pattern::build(self.base_adj, self.map, self.nfree);
        }
        let mut adj = self.base_adj.to_vec();
        for (ci, c) in self.contacts.iter().enumerate() {
            for (i, p) in cs.pairing.get(ci).map(Vec::as_slice).unwrap_or(&[]).iter().enumerate() {
                if let Some(p) = p {
                    let (nodes, _) = c.gradient(i, p);
                    for a in nodes {
                        adj[a].extend(nodes.iter().map(|b| *b as u32));
                    }
                }
            }
        }
        for a in &mut adj {
            a.sort_unstable();
            a.dedup();
        }
        Pattern::build(&adj, self.map, self.nfree)
    }

    /// Pairings and penetration at `u`; a point keeps its status while its gap stands for a
    /// pressure under 0.1 % of the largest (points at the edge of contact otherwise flip forever).
    fn contact_at(&self, u: &[f64], prev: &ContactState) -> ContactState {
        let mut cs = ContactState::default();
        for (ci, c) in self.contacts.iter().enumerate() {
            let pairing = c.pair(self.mesh, u);
            let gaps: Vec<Option<f64>> = pairing.iter().enumerate().map(|(i, p)| p.as_ref().map(|p| c.gap(self.mesh, u, i, p))).collect();
            let pmax = gaps.iter().flatten().fold(0.0f64, |m, g| m.max(-c.k * g));
            let active = gaps
                .iter()
                .enumerate()
                .map(|(i, g)| match g {
                    Some(g) if (c.k * g).abs() <= 1e-3 * pmax => prev.active.get(ci).and_then(|v| v.get(i)).copied().unwrap_or(*g < 0.0),
                    Some(g) => *g < 0.0,
                    None => false,
                })
                .collect();
            cs.pairing.push(pairing);
            cs.active.push(active);
        }
        cs
    }

    /// One load increment: Newton with the contact status following the first iterations and
    /// then frozen, repeated until the status at the converged state stops changing.
    fn increment(&self, u0: &[f64], committed: &[Vec<PointState>], fext: &[f64], prev: &ContactState) -> Result<(Vec<f64>, Assembly, ContactState)> {
        let mut u = u0.to_vec();
        let mut cs = if self.contacts.is_empty() { ContactState::default() } else { self.contact_at(&u, prev) };
        let mut seen = vec![cs.clone()];
        for _ in 0..12 {
            let (u_new, asm, used) = self.newton(&u, committed, fext, &cs)?;
            u = u_new;
            if self.contacts.is_empty() {
                return Ok((u, asm, used));
            }
            let next = self.contact_at(&u, &used);
            if next.active == used.active || seen.iter().any(|s| s.active == next.active) {
                return Ok((u, asm, used));
            }
            seen.push(next.clone());
            cs = next;
        }
        Err(FeaError::Solver("the contact status kept changing".into()))
    }

    fn newton(&self, u0: &[f64], committed: &[Vec<PointState>], fext: &[f64], cs0: &ContactState) -> Result<(Vec<f64>, Assembly, ContactState)> {
        let (study, mesh, s) = (self.study, self.mesh, self.settings);
        let mut u = u0.to_vec();
        let mut cs = cs0.clone();
        let mut pattern = self.pattern(&cs);
        let resid = |a: &Assembly| -> (Vec<f64>, f64) {
            let r: Vec<f64> = (0..u0.len()).map(|i| if self.fixed[i] { 0.0 } else { fext[i] - a.fint[i] }).collect();
            let n = r.iter().map(|x| x * x).sum::<f64>().sqrt();
            (r, n)
        };
        for it in 1..=s.max_iterations {
            // The contact front moves a few points at a time: let the status and pairings follow
            // the first iterations, then hold them so the iteration can converge.
            if (2..=4).contains(&it) && !self.contacts.is_empty() {
                let next = self.contact_at(&u, &cs);
                if next != cs {
                    cs = next;
                    pattern = self.pattern(&cs);
                }
            }
            let asm = assemble(study, mesh, &pattern, self.map, &u, committed, true, self.contacts, &cs, self.springs)?;
            let (r, rn) = resid(&asm);
            if !rn.is_finite() {
                return Err(FeaError::Solver("the residual is not finite".into()));
            }
            if let Some(p) = self.progress {
                if p.cancelled() {
                    return Err(FeaError::Cancelled);
                }
                p.update(|st| {
                    st.iteration = it;
                    st.residual = rn / (s.tolerance * self.fref);
                });
            }
            if rn <= s.tolerance * self.fref && it > 1 {
                return Ok((u, asm, cs));
            }
            let mut x: Vec<f64> = vec![0.0; self.nfree];
            for (g, m) in self.map.iter().enumerate() {
                if *m != usize::MAX {
                    x[*m] = r[g];
                }
            }
            crate::linsolve::cholesky_solve(x.len(), &pattern.col_ptr, &pattern.rows, &asm.vals, &mut x)?;
            let du: Vec<f64> = (0..u.len()).map(|g| if self.map[g] == usize::MAX { 0.0 } else { x[self.map[g]] }).collect();
            // Backtracking line search on the residual norm.
            let mut alpha = 1.0;
            let mut u_try: Vec<f64> = u.iter().zip(&du).map(|(a, b)| a + b).collect();
            for _ in 0..6 {
                let t = assemble(study, mesh, &pattern, self.map, &u_try, committed, false, self.contacts, &cs, self.springs)?;
                if resid(&t).1 < rn {
                    break;
                }
                alpha *= 0.5;
                u_try = u.iter().zip(&du).map(|(a, b)| a + alpha * b).collect();
            }
            u = u_try;
            let dn = alpha * du.iter().map(|v| v * v).sum::<f64>().sqrt();
            let un = u.iter().map(|v| v * v).sum::<f64>().sqrt();
            if it > 1 && dn <= 1e-12 * un.max(1e-30) {
                let asm = assemble(study, mesh, &pattern, self.map, &u, committed, false, self.contacts, &cs, self.springs)?;
                return Ok((u, asm, cs));
            }
        }
        Err(FeaError::Solver(format!("no convergence in {} iterations", s.max_iterations)))
    }
}

#[allow(clippy::too_many_arguments)]
fn stage_results(
    study: &Study3,
    mesh: &Mesh3,
    fixed: &[bool],
    u: &[f64],
    asm: &Assembly,
    fext: &[f64],
    nfree: usize,
    pattern: &Pattern,
    contacts: &[ContactSet3],
    sp: &[(usize, [f64; 3], f64)],
    fref: f64,
) -> Results3 {
    let nn = mesh.nodes.len();
    let disp: Vec<[f64; 3]> = (0..nn).map(|i| [u[3 * i], u[3 * i + 1], u[3 * i + 2]]).collect();
    let stress = to_nodes::<6>(mesh, &asm.stress);
    let alpha_gp: Vec<Vec<[f64; 1]>> = asm.states.iter().map(|ps| ps.iter().map(|p| [p.alpha]).collect()).collect();
    let peeq: Vec<f64> = to_nodes::<1>(mesh, &alpha_gp).iter().map(|v| v[0].max(0.0)).collect();
    let vm: Vec<f64> = stress.iter().map(|s| von_mises6(*s)).collect();
    let (mut applied, mut reactions) = ([0.0; 3], [0.0; 3]);
    let (mut rnum, mut rden) = (0.0, 0.0);
    // The springs hold the structure too: their forces are reactions.
    let mut spring_f = vec![0.0; u.len()];
    add_springs(sp, None, u, &mut spring_f);
    for g in 0..u.len() {
        applied[g % 3] += fext[g];
        reactions[g % 3] -= spring_f[g];
        if fixed[g] {
            reactions[g % 3] += asm.fint[g] - fext[g];
        } else {
            rnum += (asm.fint[g] - fext[g]).powi(2);
            rden += fext[g] * fext[g];
        }
    }
    // Never below the solver's force reference: an unloaded stage's applied load is rounding noise.
    let load_scale: f64 = fext.chunks(3).map(|c| (c[0] * c[0] + c[1] * c[1] + c[2] * c[2]).sqrt()).sum::<f64>().max(fref);
    let residual = if rden > 0.0 { (rnum / rden).sqrt() } else { rnum.sqrt() };
    let near = near_supports(study, mesh, fixed);
    let mut summary = summarise(
        study,
        mesh,
        &disp,
        &stress,
        &vm,
        &near,
        Sums { applied, reactions, residual, nfree, entries: pattern.rows.len(), factor_entries: 0, load_scale },
    );
    let pmax = peeq.iter().fold(0.0f64, |m, v| m.max(*v));
    if pmax > 0.0 {
        summary.warnings.push(format!("yielded: largest equivalent plastic strain {pmax:.4e}"));
    }
    let _ = principal3;
    // Contact pressure at the slave nodes: their points' pressures, weighted by the (positive)
    // shape values.
    let contact_pressure = (!contacts.is_empty()).then(|| {
        let (mut num, mut den) = (vec![0.0; nn], vec![0.0; nn]);
        for (c, press) in contacts.iter().zip(&asm.pressure) {
            for (p, v) in c.points.iter().zip(press) {
                for k in 0..6 {
                    let w = p.n[k].max(0.0) * p.w + 1e-12 * p.w;
                    num[p.nodes[k]] += w * v.max(0.0);
                    den[p.nodes[k]] += w;
                }
            }
        }
        num.iter().zip(&den).map(|(a, b)| if *b > 0.0 { a / b } else { 0.0 }).collect::<Vec<f64>>()
    });
    if let Some(cp) = &contact_pressure {
        let pmax = cp.iter().fold(0.0f64, |m, v| m.max(*v));
        summary.warnings.push(format!("largest contact pressure {pmax:.4e}"));
    }
    Results3 { mesh: mesh.clone(), displacement: disp, stress, von_mises: vm, summary, plastic_strain: Some(peeq), contact_pressure }
}

#[cfg(test)]
mod tests;
