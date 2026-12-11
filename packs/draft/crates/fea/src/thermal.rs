//! Temperatures and thermal strain.
//!
//! A study's temperature field is either uniform or the solution of steady heat conduction on
//! the same quadratic mesh (fixed temperatures, convection and heat flux on boundary edges). The
//! thermal strain α(T)·(T − T_ref) (secant α) enters the linear solve as a load and the
//! elastic-plastic solve as a strain subtracted at every material point.

// Small fixed-size matrix arithmetic reads best as index loops.
#![allow(clippy::needless_range_loop)]

use faer::linalg::solvers::Solve;
use faer::sparse::{SparseColMat, Triplet};
use faer::{Mat, Side};
use serde::{Deserialize, Serialize};

use crate::element::{GAUSS6, factor, shape};
use crate::mesh::Mesh;
use crate::{Analysis, FeaError, Material, Result, Selector, Study};

/// Thermal settings of a study.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Thermal {
    /// The temperature at which the body is stress-free (thermal strain is zero).
    pub reference: f64,
    pub field: TempField,
}

/// Where temperatures come from.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum TempField {
    Uniform {
        t: f64,
    },
    /// Steady conduction with these boundary conditions (materials need `conductivity`).
    Conduction {
        #[serde(default)]
        fixed: Vec<FixedTemperature>,
        #[serde(default)]
        convection: Vec<Convection>,
        #[serde(default)]
        flux: Vec<HeatFlux>,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FixedTemperature {
    pub at: Selector,
    pub t: f64,
}

/// Heat transfer to a fluid at `t_inf` with film coefficient `h` on boundary edges.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Convection {
    pub at: Selector,
    pub h: f64,
    pub t_inf: f64,
}

/// Heat flowing into the body through boundary edges (per area).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct HeatFlux {
    pub at: Selector,
    pub q: f64,
}

impl Thermal {
    pub(crate) fn check(&self) -> Result<()> {
        let bad = |m: &str| Err(FeaError::Input(m.into()));
        if !self.reference.is_finite() {
            return bad("the reference temperature must be a number");
        }
        match &self.field {
            TempField::Uniform { t } if !t.is_finite() => bad("the temperature must be a number"),
            TempField::Uniform { .. } => Ok(()),
            TempField::Conduction { fixed, convection, flux } => {
                for f in fixed {
                    f.at.check()?;
                    if !f.t.is_finite() {
                        return bad("a fixed temperature must be a number");
                    }
                }
                for c in convection {
                    c.at.check()?;
                    if !(c.h.is_finite() && c.h > 0.0 && c.t_inf.is_finite()) {
                        return bad("convection needs h > 0 and a fluid temperature");
                    }
                }
                for q in flux {
                    q.at.check()?;
                    if !q.q.is_finite() {
                        return bad("a heat flux must be a number");
                    }
                }
                if fixed.is_empty() && convection.is_empty() {
                    return bad("a conduction solve needs a fixed temperature or convection somewhere");
                }
                Ok(())
            }
        }
    }
}

/// Nodal temperatures of the study on `mesh` (the reference temperature without a thermal set-up).
pub fn temperatures(study: &Study, mesh: &Mesh) -> Result<Vec<f64>> {
    let n = mesh.nodes.len();
    let Some(th) = &study.thermal else { return Ok(vec![0.0; n]) };
    th.check()?;
    match &th.field {
        TempField::Uniform { t } => Ok(vec![*t; n]),
        TempField::Conduction { fixed, convection, flux } => conduction(study, mesh, fixed, convection, flux),
    }
}

fn conduction(study: &Study, mesh: &Mesh, fixed: &[FixedTemperature], conv: &[Convection], flux: &[HeatFlux]) -> Result<Vec<f64>> {
    let n = mesh.nodes.len();
    let dtol = study.size().max(1e-12) * 1e-5;
    let mut trips: Vec<(usize, usize, f64)> = Vec::with_capacity(mesh.elements.len() * 36);
    let mut f = vec![0.0; n];
    for e in &mesh.elements {
        let xy: [[f64; 2]; 6] = std::array::from_fn(|i| mesh.nodes[e[i]]);
        let m = study.material_at(crate::element_centroid(mesh, e));
        let k = m.conductivity.ok_or_else(|| FeaError::Input(format!("material \"{}\" has no conductivity for the conduction solve", m.name)))?;
        let mut ke = [[0.0; 6]; 6];
        for &(xi, eta, w) in &GAUSS6 {
            let bm = crate::element::bmat(&xy, xi, eta, false).ok_or_else(|| FeaError::Mesh("a degenerate element".into()))?;
            // ∇N from the strain matrix's first two rows (∂N/∂x at column 2k, ∂N/∂y at 2k+1).
            let g: [[f64; 2]; 6] = std::array::from_fn(|a| [bm.b[0][2 * a], bm.b[1][2 * a + 1]]);
            let dv = w * 0.5 * bm.det * factor(study.analysis, study.thickness, bm.x);
            for a in 0..6 {
                for b in 0..6 {
                    ke[a][b] += k * (g[a][0] * g[b][0] + g[a][1] * g[b][1]) * dv;
                }
            }
        }
        for a in 0..6 {
            for b in 0..6 {
                trips.push((e[a], e[b], ke[a][b]));
            }
        }
    }
    // Boundary edges: convection (h N Nᵀ on K, h T∞ N on f) and flux (q N on f).
    let g3 = [(-0.774_596_669_241_483_4, 5.0 / 9.0), (0.0, 8.0 / 9.0), (0.774_596_669_241_483_4, 5.0 / 9.0)];
    let edge = |e: &[usize; 3], hcoef: f64, rhs: f64, trips: &mut Vec<(usize, usize, f64)>, f: &mut [f64]| {
        let p = [mesh.nodes[e[0]], mesh.nodes[e[1]], mesh.nodes[e[2]]];
        for (s, w) in g3 {
            let nn = [0.5 * s * (s - 1.0), 1.0 - s * s, 0.5 * s * (s + 1.0)];
            let dn = [s - 0.5, -2.0 * s, s + 0.5];
            let x = nn[0] * p[0][0] + nn[1] * p[1][0] + nn[2] * p[2][0];
            let jac = (dn[0] * p[0][0] + dn[1] * p[1][0] + dn[2] * p[2][0]).hypot(dn[0] * p[0][1] + dn[1] * p[1][1] + dn[2] * p[2][1]);
            let da = w * jac * factor(study.analysis, study.thickness, x);
            for a in 0..3 {
                f[e[a]] += nn[a] * rhs * da;
                for b in 0..3 {
                    trips.push((e[a], e[b], hcoef * nn[a] * nn[b] * da));
                }
            }
        }
    };
    for c in conv {
        let edges = crate::solve::selected_edges(mesh, &c.at, dtol);
        if edges.is_empty() {
            return Err(FeaError::Input("a convection boundary selects no edges".into()));
        }
        for e in edges {
            edge(e, c.h, c.h * c.t_inf, &mut trips, &mut f);
        }
    }
    for q in flux {
        let edges = crate::solve::selected_edges(mesh, &q.at, dtol);
        if edges.is_empty() {
            return Err(FeaError::Input("a heat flux boundary selects no edges".into()));
        }
        for e in edges {
            edge(e, 0.0, q.q, &mut trips, &mut f);
        }
    }
    // Fixed temperatures: eliminate.
    let mut known: Vec<Option<f64>> = vec![None; n];
    for fx in fixed {
        let mut hit = 0;
        for (i, p) in mesh.nodes.iter().enumerate() {
            if fx.at.contains(*p, dtol) {
                known[i] = Some(fx.t);
                hit += 1;
            }
        }
        for e in crate::solve::selected_edges(mesh, &fx.at, dtol) {
            known[e[1]] = Some(fx.t);
        }
        if hit == 0 {
            return Err(FeaError::Input("a fixed temperature selects no nodes".into()));
        }
    }
    let mut map = vec![usize::MAX; n];
    let mut nfree = 0;
    for i in 0..n {
        if known[i].is_none() {
            map[i] = nfree;
            nfree += 1;
        }
    }
    let mut rhs = vec![0.0; nfree];
    for i in 0..n {
        if map[i] != usize::MAX {
            rhs[map[i]] += f[i];
        }
    }
    let mut t = Vec::with_capacity(trips.len());
    for (i, j, v) in &trips {
        match (map[*i], known[*j]) {
            (r, Some(tj)) if r != usize::MAX => rhs[r] -= v * tj,
            (r, None) if r != usize::MAX && map[*j] <= r => t.push(Triplet::new(r, map[*j], *v)),
            _ => {}
        }
    }
    let mut temps: Vec<f64> = known.iter().map(|k| k.unwrap_or(0.0)).collect();
    if nfree > 0 {
        let k = SparseColMat::<usize, f64>::try_new_from_triplets(nfree, nfree, &t).map_err(|e| FeaError::Solver(format!("{e:?}")))?;
        crate::one_thread();
        let llt = k
            .sp_cholesky(Side::Lower)
            .map_err(|e| FeaError::Solver(format!("the conduction matrix is singular ({e:?}): add a fixed temperature or convection")))?;
        let b = Mat::<f64>::from_fn(nfree, 1, |i, _| rhs[i]);
        let x = llt.solve(&b);
        for i in 0..n {
            if map[i] != usize::MAX {
                temps[i] = x[(map[i], 0)];
            }
        }
    }
    if temps.iter().any(|v| !v.is_finite()) {
        return Err(FeaError::Solver("the temperatures are not finite".into()));
    }
    Ok(temps)
}

/// Temperature at a natural point of an element from its nodal temperatures.
pub(crate) fn at_point(nodal: &[f64; 6], xi: f64, eta: f64) -> f64 {
    let (n, _, _) = shape(xi, eta);
    (0..6).map(|k| n[k] * nodal[k]).sum()
}

/// The thermal strain, 3D Voigt `[xx, yy, zz, xy, yz, zx]`, of material `m` at temperature `t`.
pub(crate) fn strain6(m: &Material, t: f64, reference: f64) -> [f64; 6] {
    let a = m.expansion.unwrap_or(0.0) * (t - reference);
    [a, a, a, 0.0, 0.0, 0.0]
}

/// The stress a fully restrained point would carry from thermal strain alone, in the 2D order
/// `[σx, σy, τxy, σ3]`: the load the linear solve applies is ∫ Bᵀ·this.
pub(crate) fn restrained_stress(m: &Material, a: Analysis, t: f64, reference: f64) -> [f64; 4] {
    let at = m.expansion.unwrap_or(0.0) * (t - reference);
    match a {
        Analysis::PlaneStress => {
            let s = m.e * at / (1.0 - m.nu);
            [s, s, 0.0, 0.0]
        }
        Analysis::PlaneStrain | Analysis::Axisymmetric => {
            let s = m.e * at / (1.0 - 2.0 * m.nu);
            [s, s, 0.0, s]
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::panic)]

    use super::{Convection, FixedTemperature, TempField, Thermal, temperatures};
    use crate::{Analysis, Material, Selector, Study, Support, mesh_profile, solve};

    fn seg(a: [f64; 2], b: [f64; 2]) -> Selector {
        Selector::Segment { a, b, tol: None }
    }

    fn mat() -> Material {
        Material { expansion: Some(12e-6), conductivity: Some(0.05), ..Material::steel_mpa() }
    }

    fn wall(field: TempField) -> Study {
        let mut s = Study::new("wall", vec![vec![[50.0, 0.0], [100.0, 0.0], [100.0, 10.0], [50.0, 10.0]]], Analysis::Axisymmetric, mat());
        s.mesh_size = Some(2.0);
        s.thermal = Some(Thermal { reference: 0.0, field });
        s
    }

    /// Steady conduction through a cylinder wall: T(r) = Ti + (To − Ti)·ln(r/a)/ln(b/a).
    #[test]
    fn log_profile_through_a_cylinder_wall() {
        let s = wall(TempField::Conduction {
            fixed: vec![
                FixedTemperature { at: seg([50.0, 0.0], [50.0, 10.0]), t: 100.0 },
                FixedTemperature { at: seg([100.0, 0.0], [100.0, 10.0]), t: 0.0 },
            ],
            convection: vec![],
            flux: vec![],
        });
        let mesh = mesh_profile(&s).unwrap();
        let t = temperatures(&s, &mesh).unwrap();
        for (i, q) in mesh.nodes.iter().enumerate() {
            let exact = 100.0 * (1.0 - (q[0] / 50.0).ln() / 2f64.ln());
            assert!((t[i] - exact).abs() < 0.05, "r {}: {} vs {exact}", q[0], t[i]);
        }
    }

    /// Convection on the outside: the wall's heat flow matches the series resistance.
    #[test]
    fn convection_boundary() {
        let (h, k, a, b) = (0.002, 0.05, 50.0f64, 100.0f64);
        let s = wall(TempField::Conduction {
            fixed: vec![FixedTemperature { at: seg([50.0, 0.0], [50.0, 10.0]), t: 100.0 }],
            convection: vec![Convection { at: seg([100.0, 0.0], [100.0, 10.0]), h, t_inf: 0.0 }],
            flux: vec![],
        });
        let mesh = mesh_profile(&s).unwrap();
        let t = temperatures(&s, &mesh).unwrap();
        // Per unit length: q = ΔT / (ln(b/a)/(2πk) + 1/(2πbh)); T(b) = q/(2πbh).
        let q = 100.0 / ((b / a).ln() / (2.0 * std::f64::consts::PI * k) + 1.0 / (2.0 * std::f64::consts::PI * b * h));
        let tb = q / (2.0 * std::f64::consts::PI * b * h);
        let i = mesh.nodes.iter().position(|p| (p[0] - b).abs() < 1e-9 && (p[1] - 5.0).abs() < 1.0).unwrap();
        assert!((t[i] - tb).abs() < 0.01 * tb, "{} vs {tb}", t[i]);
    }

    /// Uniform heating of an unrestrained ring: no stress, and the radius grows by α·ΔT·r.
    #[test]
    fn free_uniform_heating() {
        let mut s = wall(TempField::Uniform { t: 150.0 });
        // Only a rigid-body restraint: one point fixed axially.
        s.supports.push(Support {
            at: Selector::Circle { center: [50.0, 0.0], radius: 0.0, tol: Some(1e-6) },
            x: false,
            y: true,
            label: String::new(),
        });
        let r = solve(&s).unwrap();
        for (i, q) in r.mesh.nodes.iter().enumerate() {
            assert!(r.von_mises[i] < 1e-6, "stress {}", r.von_mises[i]);
            assert!((r.displacement[i][0] - 12e-6 * 150.0 * q[0]).abs() < 1e-9);
        }
    }

    /// Thermal stresses in a cylinder wall with the logarithmic temperature (plane strain, ends
    /// held): σθ(a) and σθ(b) against the closed form (Timoshenko).
    #[test]
    fn thermal_stress_in_a_cylinder_wall() {
        let (a, b, dt) = (50.0f64, 100.0f64, 100.0f64);
        let mut s = wall(TempField::Conduction {
            fixed: vec![FixedTemperature { at: seg([a, 0.0], [a, 10.0]), t: dt }, FixedTemperature { at: seg([b, 0.0], [b, 10.0]), t: 0.0 }],
            convection: vec![],
            flux: vec![],
        });
        s.supports.push(Support { at: seg([a, 0.0], [b, 0.0]), x: false, y: true, label: String::new() });
        s.supports.push(Support { at: seg([a, 10.0], [b, 10.0]), x: false, y: true, label: String::new() });
        let r = solve(&s).unwrap();
        let (e, nu, al) = (200_000.0, 0.3, 12e-6);
        let c = al * e * dt / (2.0 * (1.0 - nu) * (b / a).ln());
        let hoop = |rr: f64| c * (1.0 - (b / rr).ln() - a * a / (b * b - a * a) * (1.0 + b * b / (rr * rr)) * (b / a).ln());
        for rr in [a, b] {
            let i = r
                .mesh
                .nodes
                .iter()
                .enumerate()
                .min_by(|x, y| (x.1[0] - rr).hypot(x.1[1] - 5.0).total_cmp(&(y.1[0] - rr).hypot(y.1[1] - 5.0)))
                .unwrap()
                .0;
            let s3 = r.stress[i][3];
            eprintln!("thermal hoop at r={rr}: {s3:.3} vs {:.3}", hoop(rr));
            assert!((s3 - hoop(rr)).abs() < 0.02 * hoop(rr).abs(), "r={rr}: {s3} vs {}", hoop(rr));
        }
    }
}
