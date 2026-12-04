//! J2 (von Mises) plasticity with isotropic hardening: the radial-return stress update and its
//! consistent tangent, for one material point in 3D Voigt form.
//!
//! Strains are `[xx, yy, zz, xy, yz, zx]` with engineering shears (γ = 2ε); stresses
//! `[xx, yy, zz, xy, yz, zx]`. 2D elements map onto this: plane strain has εzz = 0, the axisymmetric
//! element puts the hoop strain in `zz`.

// Small fixed-size matrix arithmetic reads best as index loops.
#![allow(clippy::needless_range_loop)]

use serde::{Deserialize, Serialize};

use crate::{FeaError, Material, Result};

/// Isotropic hardening: the flow stress as a function of equivalent plastic strain.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Hardening {
    /// σy(ε̄p) = σy0 + H·ε̄p (H = 0: perfectly plastic).
    Linear { modulus: f64 },
    /// Piecewise-linear σy(ε̄p) through `[ε̄p, σy]` points (ε̄p ascending from 0; flat past the
    /// last point). The first point's stress is the initial yield.
    Table { points: Vec<[f64; 2]> },
}

impl Hardening {
    pub(crate) fn check(&self) -> Result<()> {
        let ok = match self {
            Hardening::Linear { modulus } => modulus.is_finite() && *modulus >= 0.0,
            Hardening::Table { points } => {
                !points.is_empty()
                    && points.len() <= 1000
                    && points.iter().all(|p| p[0].is_finite() && p[1].is_finite() && p[0] >= 0.0 && p[1] > 0.0)
                    && points.windows(2).all(|w| w[1][0] > w[0][0] && w[1][1] >= w[0][1])
            }
        };
        if ok { Ok(()) } else { Err(FeaError::Input("bad hardening: a modulus >= 0, or [plastic strain, stress] points with both ascending".into())) }
    }

    /// Flow stress and its slope at equivalent plastic strain `a`.
    fn flow(&self, sy0: f64, a: f64) -> (f64, f64) {
        match self {
            Hardening::Linear { modulus } => (sy0 + modulus * a, *modulus),
            Hardening::Table { points } => {
                let (Some(first), Some(last)) = (points.first(), points.last()) else { return (sy0, 0.0) };
                if a <= first[0] {
                    return (first[1], points.get(1).map(|p| (p[1] - first[1]) / (p[0] - first[0])).unwrap_or(0.0));
                }
                for w in points.windows(2) {
                    if a <= w[1][0] {
                        let h = (w[1][1] - w[0][1]) / (w[1][0] - w[0][0]);
                        return (w[0][1] + h * (a - w[0][0]), h);
                    }
                }
                (last[1], 0.0)
            }
        }
    }
}

/// The state of a material point between increments.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct PointState {
    /// Plastic strain, Voigt with engineering shears.
    pub eps_p: [f64; 6],
    /// Equivalent plastic strain.
    pub alpha: f64,
}

/// The result of a stress update.
pub(crate) struct Update {
    pub stress: [f64; 6],
    pub tangent: [[f64; 6]; 6],
    pub state: PointState,
}

/// The elastic stiffness in Voigt form (engineering shears).
pub(crate) fn elastic(m: &Material) -> [[f64; 6]; 6] {
    let (e, nu) = (m.e, m.nu);
    let lam = e * nu / ((1.0 + nu) * (1.0 - 2.0 * nu));
    let mu = e / (2.0 * (1.0 + nu));
    let mut c = [[0.0; 6]; 6];
    for i in 0..3 {
        for j in 0..3 {
            c[i][j] = lam;
        }
        c[i][i] += 2.0 * mu;
        c[i + 3][i + 3] = mu;
    }
    c
}

/// Radial return from `prev` for total strain `eps`. Without a yield strength or hardening law
/// the point stays elastic.
pub(crate) fn update(m: &Material, eps: &[f64; 6], prev: &PointState) -> Update {
    let c = elastic(m);
    let ee: [f64; 6] = std::array::from_fn(|i| eps[i] - prev.eps_p[i]);
    let mut st = [0.0; 6];
    for i in 0..6 {
        st[i] = (0..6).map(|j| c[i][j] * ee[j]).sum();
    }
    let (Some(sy0), Some(hard)) = (m.yield_strength, m.hardening.as_ref()) else {
        return Update { stress: st, tangent: c, state: *prev };
    };
    let mu = m.e / (2.0 * (1.0 + m.nu));
    let kb = m.e / (3.0 * (1.0 - 2.0 * m.nu));
    let p = (st[0] + st[1] + st[2]) / 3.0;
    let s: [f64; 6] = [st[0] - p, st[1] - p, st[2] - p, st[3], st[4], st[5]];
    let snorm = (s[0] * s[0] + s[1] * s[1] + s[2] * s[2] + 2.0 * (s[3] * s[3] + s[4] * s[4] + s[5] * s[5])).sqrt();
    let q = (1.5f64).sqrt() * snorm;
    let (sy, _) = hard.flow(sy0, prev.alpha);
    if q - sy <= 1e-12 * sy0.max(1.0) || snorm <= 0.0 {
        return Update { stress: st, tangent: c, state: *prev };
    }
    // Solve q − 3μ·Δγ − σy(α + Δγ) = 0 by Newton (one step for linear hardening).
    let mut dg = 0.0;
    let mut hslope = 0.0;
    for _ in 0..50 {
        let (sy_a, h) = hard.flow(sy0, prev.alpha + dg);
        hslope = h;
        let r = q - 3.0 * mu * dg - sy_a;
        if r.abs() <= 1e-12 * sy0.max(1.0) {
            break;
        }
        dg += r / (3.0 * mu + h);
        if dg < 0.0 {
            dg = 0.0;
        }
    }
    let nh: [f64; 6] = std::array::from_fn(|i| s[i] / snorm);
    let scale = 1.0 - 3.0 * mu * dg / q;
    let mut stress = [0.0; 6];
    for i in 0..3 {
        stress[i] = p + s[i] * scale;
    }
    for i in 3..6 {
        stress[i] = s[i] * scale;
    }
    // Δεp = Δγ · 3/2 · s/q = Δγ · √(3/2) · n̂ (tensor); engineering shears double.
    let k = dg * (1.5f64).sqrt();
    let mut eps_p = prev.eps_p;
    for i in 0..3 {
        eps_p[i] += k * nh[i];
    }
    for i in 3..6 {
        eps_p[i] += 2.0 * k * nh[i];
    }
    // Consistent tangent: K 1⊗1 + 2μβ I_dev − 2μ γ̄ n̂⊗n̂.
    let beta = scale;
    let gbar = 1.0 / (1.0 + hslope / (3.0 * mu)) - (1.0 - beta);
    let mut t = [[0.0; 6]; 6];
    for i in 0..3 {
        for j in 0..3 {
            t[i][j] = kb + 2.0 * mu * beta * (if i == j { 2.0 / 3.0 } else { -1.0 / 3.0 });
        }
    }
    for i in 3..6 {
        t[i][i] = 2.0 * mu * beta * 0.5;
    }
    for i in 0..6 {
        for j in 0..6 {
            t[i][j] -= 2.0 * mu * gbar * nh[i] * nh[j];
        }
    }
    Update { stress, tangent: t, state: PointState { eps_p, alpha: prev.alpha + dg } }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::panic)]
    use super::*;

    fn steel(h: f64) -> Material {
        Material { hardening: Some(Hardening::Linear { modulus: h }), ..Material::steel_mpa() }
    }

    /// Uniaxial stress path (lateral stresses kept at zero by iterating the lateral strain): the
    /// curve is σ = σy + Et (ε − σy/E) with Et = E·H/(E + H).
    #[test]
    fn uniaxial_curve_with_linear_hardening() {
        let m = steel(2000.0);
        let (e, sy, h) = (200_000.0, 250.0, 2000.0);
        let et = e * h / (e + h);
        let mut st = PointState::default();
        for k in 1..=40 {
            let ex = 0.0001 * f64::from(k);
            // Find the lateral strain that zeroes σyy = σzz.
            let mut lat = -0.3 * ex;
            for _ in 0..60 {
                let eps = [ex, lat, lat, 0.0, 0.0, 0.0];
                let u = update(&m, &eps, &st);
                let r = u.stress[1];
                let d = u.tangent[1][1] + u.tangent[1][2];
                lat -= r / d;
            }
            let u = update(&m, &[ex, lat, lat, 0.0, 0.0, 0.0], &st);
            let exact = if ex * e <= sy { ex * e } else { sy + et * (ex - sy / e) };
            assert!((u.stress[0] - exact).abs() < 1e-6 * exact, "ε {ex}: {} vs {exact}", u.stress[0]);
            st = u.state;
        }
    }

    /// The consistent tangent matches a finite difference of the stress update.
    #[test]
    fn tangent_matches_finite_difference() {
        let m = steel(1500.0);
        let prev = PointState { eps_p: [0.001, -0.0004, -0.0006, 0.0002, 0.0, 0.0001], alpha: 0.0012 };
        let eps = [0.004, -0.001, -0.0012, 0.002, 0.0006, -0.0009];
        let u0 = update(&m, &eps, &prev);
        assert!(u0.state.alpha > prev.alpha);
        let h = 1e-8;
        for j in 0..6 {
            let mut e2 = eps;
            e2[j] += h;
            let u1 = update(&m, &e2, &prev);
            for i in 0..6 {
                let fd = (u1.stress[i] - u0.stress[i]) / h;
                assert!((fd - u0.tangent[i][j]).abs() < 1e-3 * 200_000.0, "C[{i}][{j}]: fd {fd} vs {}", u0.tangent[i][j]);
            }
        }
    }

    /// The returned stress sits on the yield surface.
    #[test]
    fn return_lands_on_the_yield_surface() {
        let m = Material { hardening: Some(Hardening::Table { points: vec![[0.0, 250.0], [0.01, 300.0], [0.05, 350.0]] }), ..Material::steel_mpa() };
        let u = update(&m, &[0.02, -0.005, 0.001, 0.003, 0.0, 0.0], &PointState::default());
        let s = u.stress;
        let vm = crate::solid::von_mises6(s);
        let (sy, _) = m.hardening.as_ref().unwrap().flow(250.0, u.state.alpha);
        assert!((vm - sy).abs() < 1e-6 * sy, "vm {vm} vs flow {sy}");
    }
}
