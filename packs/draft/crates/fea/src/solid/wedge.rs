//! The quadratic 18-node wedge: the six-node triangle (ξ, η) times the three-node line (ζ).
//! Node `j·6 + k` is triangle node `k` at ζ = −1, 0, +1 for j = 0, 1, 2. Strains and stresses are
//! `[xx, yy, zz, xy, yz, zx]` (engineering shear strains).

// Small fixed-size matrix arithmetic reads best as index loops.
#![allow(clippy::needless_range_loop)]

use crate::Material;
use crate::element::{GAUSS6, NODE_XI, shape};

/// Three-point Gauss on [−1, 1].
pub(crate) const G3: [(f64, f64); 3] = [(-0.774_596_669_241_483_4, 5.0 / 9.0), (0.0, 8.0 / 9.0), (0.774_596_669_241_483_4, 5.0 / 9.0)];

fn line3(z: f64) -> ([f64; 3], [f64; 3]) {
    ([0.5 * z * (z - 1.0), 1.0 - z * z, 0.5 * z * (z + 1.0)], [z - 0.5, -2.0 * z, z + 0.5])
}

/// Shape functions and their natural derivatives `[d/dξ, d/dη, d/dζ]`.
pub(crate) fn shape18(xi: f64, eta: f64, zeta: f64) -> ([f64; 18], [[f64; 3]; 18]) {
    let (t, tx, te) = shape(xi, eta);
    let (l, dl) = line3(zeta);
    let mut n = [0.0; 18];
    let mut d = [[0.0; 3]; 18];
    for j in 0..3 {
        for k in 0..6 {
            n[j * 6 + k] = t[k] * l[j];
            d[j * 6 + k] = [tx[k] * l[j], te[k] * l[j], t[k] * dl[j]];
        }
    }
    (n, d)
}

/// Cartesian shape derivatives, detJ and the point, at a natural point. `None` if degenerate.
pub(crate) struct Grad {
    pub dn: [[f64; 3]; 18],
    pub det: f64,
    pub n: [f64; 18],
}

fn jac(xyz: &[[f64; 2 + 1]; 18], d: &[[f64; 3]; 18]) -> [[f64; 3]; 3] {
    let mut j = [[0.0; 3]; 3];
    for a in 0..18 {
        for r in 0..3 {
            for c in 0..3 {
                j[r][c] += d[a][r] * xyz[a][c];
            }
        }
    }
    j
}

fn det3(j: &[[f64; 3]; 3]) -> f64 {
    j[0][0] * (j[1][1] * j[2][2] - j[1][2] * j[2][1]) - j[0][1] * (j[1][0] * j[2][2] - j[1][2] * j[2][0])
        + j[0][2] * (j[1][0] * j[2][1] - j[1][1] * j[2][0])
}

pub(crate) fn det_at(xyz: &[[f64; 3]; 18], xi: f64, eta: f64, zeta: f64) -> f64 {
    let (_, d) = shape18(xi, eta, zeta);
    det3(&jac(xyz, &d))
}

pub(crate) fn grad(xyz: &[[f64; 3]; 18], xi: f64, eta: f64, zeta: f64) -> Option<Grad> {
    let (n, d) = shape18(xi, eta, zeta);
    let j = jac(xyz, &d);
    let det = det3(&j);
    if !(det.is_finite() && det.abs() > 0.0) {
        return None;
    }
    // Inverse of J (rows: natural, cols: Cartesian): dN/dx = J⁻¹ · dN/dξ.
    let inv = [
        [(j[1][1] * j[2][2] - j[1][2] * j[2][1]) / det, (j[0][2] * j[2][1] - j[0][1] * j[2][2]) / det, (j[0][1] * j[1][2] - j[0][2] * j[1][1]) / det],
        [(j[1][2] * j[2][0] - j[1][0] * j[2][2]) / det, (j[0][0] * j[2][2] - j[0][2] * j[2][0]) / det, (j[0][2] * j[1][0] - j[0][0] * j[1][2]) / det],
        [(j[1][0] * j[2][1] - j[1][1] * j[2][0]) / det, (j[0][1] * j[2][0] - j[0][0] * j[2][1]) / det, (j[0][0] * j[1][1] - j[0][1] * j[1][0]) / det],
    ];
    let mut dn = [[0.0; 3]; 18];
    for a in 0..18 {
        for c in 0..3 {
            dn[a][c] = inv[c][0] * d[a][0] + inv[c][1] * d[a][1] + inv[c][2] * d[a][2];
        }
    }
    Some(Grad { dn, det, n })
}

/// Lamé constants (λ, μ).
pub(crate) fn lame(m: &Material) -> (f64, f64) {
    let (e, nu) = (m.e, m.nu);
    (e * nu / ((1.0 + nu) * (1.0 - 2.0 * nu)), e / (2.0 * (1.0 + nu)))
}

/// The 54×54 stiffness (row-major, dofs `[u0x, u0y, u0z, u1x, …]`), isotropic closed form:
/// K_ab,ij = ∫ λ ∂Na/∂xi ∂Nb/∂xj + μ ∂Na/∂xj ∂Nb/∂xi + μ δij ∇Na·∇Nb dV.
pub(crate) fn stiffness(xyz: &[[f64; 3]; 18], m: &Material) -> Option<Vec<f64>> {
    let (lam, mu) = lame(m);
    let mut k = vec![0.0; 54 * 54];
    for &(xi, eta, wt) in &GAUSS6 {
        for &(zeta, wz) in &G3 {
            let g = grad(xyz, xi, eta, zeta)?;
            if g.det < 0.0 {
                return None;
            }
            let dv = wt * 0.5 * wz * g.det;
            for a in 0..18 {
                let da = g.dn[a];
                for b in a..18 {
                    let db = g.dn[b];
                    let gg = mu * (da[0] * db[0] + da[1] * db[1] + da[2] * db[2]);
                    for i in 0..3 {
                        for j in 0..3 {
                            let mut v = lam * da[i] * db[j] + mu * da[j] * db[i];
                            if i == j {
                                v += gg;
                            }
                            k[(3 * a + i) * 54 + 3 * b + j] += v * dv;
                        }
                    }
                }
            }
        }
    }
    // Mirror the upper block triangle.
    for a in 0..18 {
        for b in 0..a {
            for i in 0..3 {
                for j in 0..3 {
                    k[(3 * a + i) * 54 + 3 * b + j] = k[(3 * b + j) * 54 + 3 * a + i];
                }
            }
        }
    }
    Some(k)
}

/// Stress `[xx, yy, zz, xy, yz, zx]` at a natural point.
pub(crate) fn stress_at(xyz: &[[f64; 3]; 18], u: &[f64; 54], m: &Material, xi: f64, eta: f64, zeta: f64) -> Option<[f64; 6]> {
    let g = grad(xyz, xi, eta, zeta)?;
    // Displacement gradient H[i][j] = ∂ui/∂xj.
    let mut h = [[0.0; 3]; 3];
    for a in 0..18 {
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

/// The natural coordinates of the 18 nodes.
pub(crate) fn node_natural(i: usize) -> (f64, f64, f64) {
    let (xi, eta) = NODE_XI[i % 6];
    (xi, eta, [-1.0, 0.0, 1.0][(i / 6).min(2)])
}

/// Von Mises stress of `[xx, yy, zz, xy, yz, zx]`.
pub fn von_mises6(s: [f64; 6]) -> f64 {
    (0.5 * ((s[0] - s[1]).powi(2) + (s[1] - s[2]).powi(2) + (s[2] - s[0]).powi(2)) + 3.0 * (s[3] * s[3] + s[4] * s[4] + s[5] * s[5])).max(0.0).sqrt()
}

/// Principal stresses (max, mid, min) of a symmetric stress tensor (closed-form eigenvalues).
pub fn principal3(s: [f64; 6]) -> [f64; 3] {
    let (xx, yy, zz, xy, yz, zx) = (s[0], s[1], s[2], s[3], s[4], s[5]);
    let p1 = xy * xy + yz * yz + zx * zx;
    let q = (xx + yy + zz) / 3.0;
    let p2 = (xx - q).powi(2) + (yy - q).powi(2) + (zz - q).powi(2) + 2.0 * p1;
    let p = (p2 / 6.0).sqrt();
    if p < 1e-300 {
        return [q, q, q];
    }
    let b = [[(xx - q) / p, xy / p, zx / p], [xy / p, (yy - q) / p, yz / p], [zx / p, yz / p, (zz - q) / p]];
    let r = (det3(&b) / 2.0).clamp(-1.0, 1.0);
    let phi = r.acos() / 3.0;
    let e1 = q + 2.0 * p * phi.cos();
    let e3 = q + 2.0 * p * (phi + 2.0 * std::f64::consts::PI / 3.0).cos();
    [e1, 3.0 * q - e1 - e3, e3]
}
