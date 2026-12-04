//! The quadratic 10-node tetrahedron. Corners 0–3; midside nodes 4 (0–1), 5 (1–2), 6 (2–0),
//! 7 (0–3), 8 (1–3), 9 (2–3). Natural coordinates (ξ, η, ζ) with corner 0 at the origin and
//! corners 1, 2, 3 on the axes; volume coordinates L0 = 1 − ξ − η − ζ, L1 = ξ, L2 = η, L3 = ζ.
//! Strains and stresses are `[xx, yy, zz, xy, yz, zx]` (engineering shear strains).

// Small fixed-size matrix arithmetic reads best as index loops.
#![allow(clippy::needless_range_loop)]

use super::wedge::lame;
use crate::Material;

/// The corners each midside node sits between.
pub const EDGES: [(usize, usize); 6] = [(0, 1), (1, 2), (2, 0), (0, 3), (1, 3), (2, 3)];

/// The four faces as six-node triangles (corners a, b, c, then midsides ab, bc, ca), each
/// ordered so (b − a) × (c − a) points out of a positively oriented tetrahedron. Face `k` is
/// opposite corner `k`.
pub const FACES: [[usize; 6]; 4] = [[1, 2, 3, 5, 9, 8], [0, 3, 2, 7, 9, 6], [0, 1, 3, 4, 8, 7], [0, 2, 1, 6, 5, 4]];

/// Four-point Gauss rule on the unit tetrahedron (exact for quadratics): (ξ, η, ζ, weight).
const A: f64 = 0.585_410_196_624_968_5;
const B: f64 = 0.138_196_601_125_010_5;
pub(crate) const GAUSS4: [(f64, f64, f64, f64); 4] = [(B, B, B, 1.0 / 24.0), (A, B, B, 1.0 / 24.0), (B, A, B, 1.0 / 24.0), (B, B, A, 1.0 / 24.0)];

/// A rule for a curved element: three Gauss points per direction on the cube, collapsed onto
/// the tetrahedron (ξ = u, η = v(1 − u), ζ = w(1 − u)(1 − v)); exact to degree 5, positive
/// weights. A curved element's integrands are not polynomials of degree 2, so the 4-point rule
/// would miss the patch test.
fn collapsed27() -> Vec<(f64, f64, f64, f64)> {
    let g = [(0.112_701_665_379_258_3, 5.0 / 18.0), (0.5, 8.0 / 18.0), (0.887_298_334_620_741_7, 5.0 / 18.0)];
    let mut out = Vec::with_capacity(27);
    for &(u, wu) in &g {
        for &(v, wv) in &g {
            for &(w, ww) in &g {
                out.push((u, v * (1.0 - u), w * (1.0 - u) * (1.0 - v), wu * wv * ww * (1.0 - u) * (1.0 - u) * (1.0 - v)));
            }
        }
    }
    out
}

/// Whether a midside node sits off the straight line between its corners.
fn curved(xyz: &[[f64; 3]; 10]) -> bool {
    let size = (0..3).map(|c| (xyz[1][c] - xyz[0][c]).abs() + (xyz[2][c] - xyz[0][c]).abs() + (xyz[3][c] - xyz[0][c]).abs()).sum::<f64>();
    EDGES.iter().enumerate().any(|(k, (a, b))| (0..3).any(|c| (xyz[4 + k][c] - 0.5 * (xyz[*a][c] + xyz[*b][c])).abs() > 1e-9 * size))
}

/// The integration rule for an element: 4 points when straight-sided, 27 when curved.
pub(crate) fn rule(xyz: &[[f64; 3]; 10]) -> Vec<(f64, f64, f64, f64)> {
    if curved(xyz) { collapsed27() } else { GAUSS4.to_vec() }
}

/// Natural coordinates of the ten nodes.
pub const NODE_XI: [(f64, f64, f64); 10] = [
    (0.0, 0.0, 0.0),
    (1.0, 0.0, 0.0),
    (0.0, 1.0, 0.0),
    (0.0, 0.0, 1.0),
    (0.5, 0.0, 0.0),
    (0.5, 0.5, 0.0),
    (0.0, 0.5, 0.0),
    (0.0, 0.0, 0.5),
    (0.5, 0.0, 0.5),
    (0.0, 0.5, 0.5),
];

/// Shape functions and their natural derivatives `[d/dξ, d/dη, d/dζ]`.
pub(crate) fn shape10(xi: f64, eta: f64, zeta: f64) -> ([f64; 10], [[f64; 3]; 10]) {
    let l = [1.0 - xi - eta - zeta, xi, eta, zeta];
    let dl: [[f64; 3]; 4] = [[-1.0, -1.0, -1.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    let mut n = [0.0; 10];
    let mut d = [[0.0; 3]; 10];
    for i in 0..4 {
        n[i] = l[i] * (2.0 * l[i] - 1.0);
        for c in 0..3 {
            d[i][c] = (4.0 * l[i] - 1.0) * dl[i][c];
        }
    }
    for (k, (a, b)) in EDGES.iter().enumerate() {
        n[4 + k] = 4.0 * l[*a] * l[*b];
        for c in 0..3 {
            d[4 + k][c] = 4.0 * (dl[*a][c] * l[*b] + l[*a] * dl[*b][c]);
        }
    }
    (n, d)
}

/// Cartesian shape derivatives and detJ at a natural point.
pub(crate) struct Grad {
    pub dn: [[f64; 3]; 10],
    pub det: f64,
}

pub(crate) fn grad(xyz: &[[f64; 3]; 10], xi: f64, eta: f64, zeta: f64) -> Option<Grad> {
    let (_, d) = shape10(xi, eta, zeta);
    let mut j = [[0.0; 3]; 3];
    for a in 0..10 {
        for r in 0..3 {
            for c in 0..3 {
                j[r][c] += d[a][r] * xyz[a][c];
            }
        }
    }
    let det = j[0][0] * (j[1][1] * j[2][2] - j[1][2] * j[2][1]) - j[0][1] * (j[1][0] * j[2][2] - j[1][2] * j[2][0])
        + j[0][2] * (j[1][0] * j[2][1] - j[1][1] * j[2][0]);
    if !(det.is_finite() && det.abs() > 0.0) {
        return None;
    }
    let inv = [
        [(j[1][1] * j[2][2] - j[1][2] * j[2][1]) / det, (j[0][2] * j[2][1] - j[0][1] * j[2][2]) / det, (j[0][1] * j[1][2] - j[0][2] * j[1][1]) / det],
        [(j[1][2] * j[2][0] - j[1][0] * j[2][2]) / det, (j[0][0] * j[2][2] - j[0][2] * j[2][0]) / det, (j[0][2] * j[1][0] - j[0][0] * j[1][2]) / det],
        [(j[1][0] * j[2][1] - j[1][1] * j[2][0]) / det, (j[0][1] * j[2][0] - j[0][0] * j[2][1]) / det, (j[0][0] * j[1][1] - j[0][1] * j[1][0]) / det],
    ];
    let mut dn = [[0.0; 3]; 10];
    for a in 0..10 {
        for c in 0..3 {
            dn[a][c] = inv[c][0] * d[a][0] + inv[c][1] * d[a][1] + inv[c][2] * d[a][2];
        }
    }
    Some(Grad { dn, det })
}

/// Signed volume of the corner tetrahedron (positive when corners 1, 2, 3 are counter-clockwise
/// seen from corner 0's opposite side, i.e. (1−0)·((2−0)×(3−0)) > 0).
pub fn corner_volume(xyz: &[[f64; 3]; 10]) -> f64 {
    let s = |a: [f64; 3], b: [f64; 3]| [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
    let (u, v, w) = (s(xyz[1], xyz[0]), s(xyz[2], xyz[0]), s(xyz[3], xyz[0]));
    (u[0] * (v[1] * w[2] - v[2] * w[1]) - u[1] * (v[0] * w[2] - v[2] * w[0]) + u[2] * (v[0] * w[1] - v[1] * w[0])) / 6.0
}

/// The 30×30 stiffness (row-major, dofs `[u0x, u0y, u0z, u1x, …]`), isotropic closed form as
/// the wedge's. `None` for a degenerate or inverted element.
pub(crate) fn stiffness(xyz: &[[f64; 3]; 10], m: &Material) -> Option<Vec<f64>> {
    let (lam, mu) = lame(m);
    let mut k = vec![0.0; 30 * 30];
    for &(xi, eta, zeta, wt) in &rule(xyz) {
        let g = grad(xyz, xi, eta, zeta)?;
        if g.det <= 0.0 {
            return None;
        }
        let dv = wt * g.det;
        for a in 0..10 {
            let da = g.dn[a];
            for b in a..10 {
                let db = g.dn[b];
                let gg = mu * (da[0] * db[0] + da[1] * db[1] + da[2] * db[2]);
                for i in 0..3 {
                    for j in 0..3 {
                        let mut v = lam * da[i] * db[j] + mu * da[j] * db[i];
                        if i == j {
                            v += gg;
                        }
                        k[(3 * a + i) * 30 + 3 * b + j] += v * dv;
                    }
                }
            }
        }
    }
    for a in 0..10 {
        for b in 0..a {
            for i in 0..3 {
                for j in 0..3 {
                    k[(3 * a + i) * 30 + 3 * b + j] = k[(3 * b + j) * 30 + 3 * a + i];
                }
            }
        }
    }
    Some(k)
}

/// Stress at a natural point.
pub(crate) fn stress_at(xyz: &[[f64; 3]; 10], u: &[f64; 30], m: &Material, xi: f64, eta: f64, zeta: f64) -> Option<[f64; 6]> {
    let g = grad(xyz, xi, eta, zeta)?;
    let mut h = [[0.0; 3]; 3];
    for a in 0..10 {
        for i in 0..3 {
            for j in 0..3 {
                h[i][j] += u[3 * a + i] * g.dn[a][j];
            }
        }
    }
    let (lam, mu) = lame(m);
    let tr = h[0][0] + h[1][1] + h[2][2];
    Some([
        lam * tr + 2.0 * mu * h[0][0],
        lam * tr + 2.0 * mu * h[1][1],
        lam * tr + 2.0 * mu * h[2][2],
        mu * (h[0][1] + h[1][0]),
        mu * (h[1][2] + h[2][1]),
        mu * (h[2][0] + h[0][2]),
    ])
}

/// Body force `ρ·a` lumped consistently onto the ten nodes: ∫ N dV (corners get −1/20 of the
/// volume, midsides 1/5).
pub(crate) fn body_weights(xyz: &[[f64; 3]; 10]) -> Option<[f64; 10]> {
    let mut w = [0.0; 10];
    for &(xi, eta, zeta, wt) in &rule(xyz) {
        let g = grad(xyz, xi, eta, zeta)?;
        let (n, _) = shape10(xi, eta, zeta);
        for a in 0..10 {
            w[a] += n[a] * wt * g.det;
        }
    }
    Some(w)
}
