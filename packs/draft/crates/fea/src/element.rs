//! The quadratic six-node triangle (T6) for plane stress, plane strain and axisymmetry.
//!
//! Strains are always four components `[εx, εy, γxy, εθ]` (εθ = ux / r in axisymmetry, zero in
//! the plane cases), so one code path serves all three analyses. Natural coordinates (ξ, η)
//! with L1 = 1 − ξ − η, L2 = ξ, L3 = η.

// Small fixed-size matrix products read best as index loops.
#![allow(clippy::needless_range_loop)]

use crate::{Analysis, Material};

/// Six-point, degree-4 Gauss rule on the reference triangle: `(ξ, η, weight)`, weights summing
/// to 1 (multiply by the reference area ½ · 2·|J|… i.e. by |detJ|/2).
pub(crate) const GAUSS6: [(f64, f64, f64); 6] = {
    const A: f64 = 0.445_948_490_915_965;
    const WA: f64 = 0.223_381_589_678_011;
    const B: f64 = 0.091_576_213_509_771;
    const WB: f64 = 0.109_951_743_655_322;
    [(A, A, WA), (1.0 - 2.0 * A, A, WA), (A, 1.0 - 2.0 * A, WA), (B, B, WB), (1.0 - 2.0 * B, B, WB), (B, 1.0 - 2.0 * B, WB)]
};

/// Natural coordinates of the six nodes.
pub(crate) const NODE_XI: [(f64, f64); 6] = [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (0.5, 0.0), (0.5, 0.5), (0.0, 0.5)];

/// Shape functions and their ξ and η derivatives.
pub(crate) fn shape(xi: f64, eta: f64) -> ([f64; 6], [f64; 6], [f64; 6]) {
    let (l1, l2, l3) = (1.0 - xi - eta, xi, eta);
    let n = [l1 * (2.0 * l1 - 1.0), l2 * (2.0 * l2 - 1.0), l3 * (2.0 * l3 - 1.0), 4.0 * l1 * l2, 4.0 * l2 * l3, 4.0 * l3 * l1];
    let dxi = [-(4.0 * l1 - 1.0), 4.0 * l2 - 1.0, 0.0, 4.0 * (l1 - l2), 4.0 * l3, -4.0 * l3];
    let deta = [-(4.0 * l1 - 1.0), 0.0, 4.0 * l3 - 1.0, -4.0 * l2, 4.0 * l2, 4.0 * (l1 - l3)];
    (n, dxi, deta)
}

/// The strain-displacement matrix at a point: `b[row][dof]` with dofs `[u0x, u0y, u1x, …]`,
/// plus detJ, the radius x and the shape values. `None` for a degenerate element.
pub(crate) struct Bmat {
    pub b: [[f64; 12]; 4],
    pub det: f64,
    pub x: f64,
}

pub(crate) fn bmat(xy: &[[f64; 2]; 6], xi: f64, eta: f64, axi: bool) -> Option<Bmat> {
    let (n, dxi, deta) = shape(xi, eta);
    let (mut j11, mut j12, mut j21, mut j22, mut x) = (0.0, 0.0, 0.0, 0.0, 0.0);
    for k in 0..6 {
        j11 += dxi[k] * xy[k][0];
        j12 += dxi[k] * xy[k][1];
        j21 += deta[k] * xy[k][0];
        j22 += deta[k] * xy[k][1];
        x += n[k] * xy[k][0];
    }
    let det = j11 * j22 - j12 * j21;
    if !(det.is_finite() && det.abs() > 0.0) {
        return None;
    }
    let mut b = [[0.0; 12]; 4];
    for k in 0..6 {
        let dx = (j22 * dxi[k] - j12 * deta[k]) / det;
        let dy = (-j21 * dxi[k] + j11 * deta[k]) / det;
        b[0][2 * k] = dx;
        b[1][2 * k + 1] = dy;
        b[2][2 * k] = dy;
        b[2][2 * k + 1] = dx;
        if axi {
            // On the axis ur/r → ∂ur/∂r (the hoop strain equals the radial strain there).
            b[3][2 * k] = if x.abs() > 1e-12 * (j11.abs() + j22.abs()) { n[k] / x } else { dx };
        }
    }
    Some(Bmat { b, det, x })
}

/// The 4×4 elasticity matrix for `[εx, εy, γxy, εθ]`.
pub(crate) fn dmat(m: &Material, a: Analysis) -> [[f64; 4]; 4] {
    let (e, nu) = (m.e, m.nu);
    match a {
        Analysis::PlaneStress => {
            let c = e / (1.0 - nu * nu);
            [[c, c * nu, 0.0, 0.0], [c * nu, c, 0.0, 0.0], [0.0, 0.0, c * (1.0 - nu) / 2.0, 0.0], [0.0; 4]]
        }
        Analysis::PlaneStrain | Analysis::Axisymmetric => {
            let c = e / ((1.0 + nu) * (1.0 - 2.0 * nu));
            let t = if a == Analysis::Axisymmetric { 1.0 } else { 0.0 };
            [
                [c * (1.0 - nu), c * nu, 0.0, t * c * nu],
                [c * nu, c * (1.0 - nu), 0.0, t * c * nu],
                [0.0, 0.0, c * (1.0 - 2.0 * nu) / 2.0, 0.0],
                [t * c * nu, t * c * nu, 0.0, t * c * (1.0 - nu)],
            ]
        }
    }
}

/// The integration weight factor at a point: thickness in the plane cases, 2πr in axisymmetry.
pub(crate) fn factor(a: Analysis, thickness: f64, x: f64) -> f64 {
    match a {
        Analysis::Axisymmetric => 2.0 * std::f64::consts::PI * x,
        _ => thickness,
    }
}

/// The 12×12 element stiffness matrix. `None` if the element is degenerate.
pub(crate) fn stiffness(xy: &[[f64; 2]; 6], d: &[[f64; 4]; 4], a: Analysis, thickness: f64) -> Option<[[f64; 12]; 12]> {
    let axi = a == Analysis::Axisymmetric;
    let mut k = [[0.0; 12]; 12];
    for &(xi, eta, w) in &GAUSS6 {
        let bm = bmat(xy, xi, eta, axi)?;
        if bm.det < 0.0 {
            return None;
        }
        let s = w * 0.5 * bm.det * factor(a, thickness, bm.x);
        // db = D · B
        let mut db = [[0.0; 12]; 4];
        for r in 0..4 {
            for c in 0..12 {
                db[r][c] = (0..4).map(|q| d[r][q] * bm.b[q][c]).sum();
            }
        }
        for i in 0..12 {
            for j in 0..12 {
                k[i][j] += s * (0..4).map(|q| bm.b[q][i] * db[q][j]).sum::<f64>();
            }
        }
    }
    Some(k)
}

/// Stress `[σx, σy, τxy, σθ or σz]` at natural point (ξ, η) from the element displacements.
pub(crate) fn stress_at(xy: &[[f64; 2]; 6], u: &[f64; 12], m: &Material, a: Analysis, xi: f64, eta: f64) -> Option<[f64; 4]> {
    let bm = bmat(xy, xi, eta, a == Analysis::Axisymmetric)?;
    let mut eps = [0.0; 4];
    for (r, row) in bm.b.iter().enumerate() {
        eps[r] = row.iter().zip(u).map(|(b, u)| b * u).sum();
    }
    let d = dmat(m, a);
    let mut s = [0.0; 4];
    for r in 0..4 {
        s[r] = (0..4).map(|q| d[r][q] * eps[q]).sum();
    }
    if a == Analysis::PlaneStrain {
        s[3] = m.nu * (s[0] + s[1]);
    }
    Some(s)
}

/// Von Mises equivalent stress of `[σx, σy, τxy, σ3]` where σ3 is the out-of-plane normal stress.
pub fn von_mises(s: [f64; 4]) -> f64 {
    let (sx, sy, txy, sz) = (s[0], s[1], s[2], s[3]);
    (0.5 * ((sx - sy).powi(2) + (sy - sz).powi(2) + (sz - sx).powi(2)) + 3.0 * txy * txy).max(0.0).sqrt()
}

/// In-plane principal stresses (max, min) of `[σx, σy, τxy, _]`.
pub fn principal(s: [f64; 4]) -> (f64, f64) {
    let c = 0.5 * (s[0] + s[1]);
    let r = (0.25 * (s[0] - s[1]).powi(2) + s[2] * s[2]).sqrt();
    (c + r, c - r)
}
