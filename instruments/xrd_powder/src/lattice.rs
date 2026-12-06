//! General triclinic-to-cubic crystallographic metric tensor and reciprocal lattice geometry.

use std::f64::consts::PI;

/// Direct and reciprocal metric representation of a 3D Bravais lattice.
#[derive(Clone, Debug)]
pub struct UnitCell {
    pub a: f64,
    pub b: f64,
    pub c: f64,
    /// Direct metric tensor G (Angstrom^2), symmetric positive-definite.
    pub g: [[f64; 3]; 3],
    /// Reciprocal metric tensor G^-1 (Angstrom^-2), symmetric positive-definite.
    pub g_inv: [[f64; 3]; 3],
    /// Unit-cell volume V = sqrt(det G) (Angstrom^3).
    pub volume: f64,
    /// Reciprocal lattice parameters (1/Angstrom and deg).
    pub a_star: f64,
    pub b_star: f64,
    pub c_star: f64,
    pub alpha_star_deg: f64,
    pub beta_star_deg: f64,
    pub gamma_star_deg: f64,
}

impl UnitCell {
    /// Construct and validate a general triclinic unit cell.
    ///
    /// Refuses non-positive edge lengths, out-of-range angles, or a non-positive-definite
    /// metric tensor G (Sylvester's criterion, including det(G) <= 0 such as alpha=beta=gamma=130 deg).
    pub fn new(
        a: f64,
        b: f64,
        c: f64,
        alpha_deg: f64,
        beta_deg: f64,
        gamma_deg: f64,
    ) -> Result<Self, String> {
        if !(a.is_finite() && b.is_finite() && c.is_finite() && a > 0.0 && b > 0.0 && c > 0.0) {
            return Err("unit-cell edge lengths a, b, c must be finite and strictly positive".into());
        }
        for (name, ang) in [("alpha_deg", alpha_deg), ("beta_deg", beta_deg), ("gamma_deg", gamma_deg)] {
            if !(ang.is_finite() && ang > 0.0 && ang < 180.0) {
                return Err(format!("{name} = {ang} deg must lie strictly within (0, 180) deg"));
            }
        }
        if alpha_deg + beta_deg + gamma_deg >= 360.0 {
            return Err(format!(
                "unphysical unit-cell angles: alpha + beta + gamma = {:.4} deg >= 360 deg (non-positive-definite metric tensor)",
                alpha_deg + beta_deg + gamma_deg
            ));
        }

        let cos_a = cos_deg_exact(alpha_deg);
        let cos_b = cos_deg_exact(beta_deg);
        let cos_g = cos_deg_exact(gamma_deg);

        // Dimensionless volume factor omega^2 = 1 - cos^2(a) - cos^2(b) - cos^2(g) + 2 cos(a)cos(b)cos(g).
        let omega2 = 1.0 - cos_a * cos_a - cos_b * cos_b - cos_g * cos_g + 2.0 * cos_a * cos_b * cos_g;
        if !(omega2.is_finite() && omega2 > 1e-12) {
            return Err(format!(
                "unphysical unit-cell angles ({alpha_deg}, {beta_deg}, {gamma_deg} deg): metric tensor G is not positive-definite (angular volume factor = {omega2:.3e} <= 0)"
            ));
        }

        let mut g = [
            [a * a, a * b * cos_g, a * c * cos_b],
            [a * b * cos_g, b * b, b * c * cos_a],
            [a * c * cos_b, b * c * cos_a, c * c],
        ];
        for i in 0..3 {
            for j in 0..3 {
                if i != j {
                    let scale = (g[i][i] * g[j][j]).sqrt();
                    g[i][j] = clean_zero(g[i][j], scale);
                }
            }
        }

        // Sylvester's criterion on leading principal minors
        let m1 = g[0][0];
        let m2 = g[0][0] * g[1][1] - g[0][1] * g[1][0];
        let det_g = g[0][0] * (g[1][1] * g[2][2] - g[1][2] * g[2][1])
            - g[0][1] * (g[1][0] * g[2][2] - g[1][2] * g[2][0])
            + g[0][2] * (g[1][0] * g[2][1] - g[1][1] * g[2][0]);

        if !(m1 > 0.0 && m2 > 0.0 && det_g > 0.0 && det_g.is_finite()) {
            return Err(format!(
                "metric tensor G fails positive-definiteness (det G = {det_g:.3e})"
            ));
        }

        let volume = det_g.sqrt();
        let inv_det = 1.0 / det_g;

        // Exact symmetric 3x3 cofactor inverse G^-1
        let mut g_inv = [
            [
                (g[1][1] * g[2][2] - g[1][2] * g[2][1]) * inv_det,
                (g[0][2] * g[2][1] - g[0][1] * g[2][2]) * inv_det,
                (g[0][1] * g[1][2] - g[0][2] * g[1][1]) * inv_det,
            ],
            [
                (g[1][2] * g[2][0] - g[1][0] * g[2][2]) * inv_det,
                (g[0][0] * g[2][2] - g[0][2] * g[2][0]) * inv_det,
                (g[0][2] * g[1][0] - g[0][0] * g[1][2]) * inv_det,
            ],
            [
                (g[1][0] * g[2][1] - g[1][1] * g[2][0]) * inv_det,
                (g[0][1] * g[2][0] - g[0][0] * g[2][1]) * inv_det,
                (g[0][0] * g[1][1] - g[0][1] * g[1][0]) * inv_det,
            ],
        ];
        for i in 0..3 {
            for j in 0..3 {
                if i != j {
                    let scale = (g_inv[i][i] * g_inv[j][j]).sqrt();
                    g_inv[i][j] = clean_zero(g_inv[i][j], scale);
                }
            }
        }

        let a_star = g_inv[0][0].sqrt();
        let b_star = g_inv[1][1].sqrt();
        let c_star = g_inv[2][2].sqrt();
        let alpha_star_deg =
            libm::acos((g_inv[1][2] / (b_star * c_star)).clamp(-1.0, 1.0)) * (180.0 / PI);
        let beta_star_deg =
            libm::acos((g_inv[0][2] / (a_star * c_star)).clamp(-1.0, 1.0)) * (180.0 / PI);
        let gamma_star_deg =
            libm::acos((g_inv[0][1] / (a_star * b_star)).clamp(-1.0, 1.0)) * (180.0 / PI);

        Ok(UnitCell {
            a,
            b,
            c,
            g,
            g_inv,
            volume,
            a_star,
            b_star,
            c_star,
            alpha_star_deg,
            beta_star_deg,
            gamma_star_deg,
        })
    }

    /// Reciprocal spacing squared 1 / d_{hkl}^2 = h^T G^-1 h (Angstrom^-2).
    #[inline]
    pub fn inv_d_squared(&self, h: i32, k: i32, l: i32) -> f64 {
        let hf = h as f64;
        let kf = k as f64;
        let lf = l as f64;
        let gi = &self.g_inv;
        gi[0][0] * hf * hf
            + gi[1][1] * kf * kf
            + gi[2][2] * lf * lf
            + 2.0 * (gi[0][1] * hf * kf + gi[0][2] * hf * lf + gi[1][2] * kf * lf)
    }

    /// Exact interplanar spacing d_{hkl} (Angstrom).
    #[cfg(test)]
    #[inline]
    pub fn d_spacing(&self, h: i32, k: i32, l: i32) -> f64 {
        1.0 / self.inv_d_squared(h, k, l).sqrt()
    }

    /// Exact Cauchy-Schwarz integer bounds (h_max, k_max, l_max) covering the full ellipsoid
    /// h^T G^-1 h <= q_max = 1 / d_min^2 for any triclinic unit cell.
    pub fn hkl_bounds(&self, d_min: f64) -> (i32, i32, i32) {
        let inv_d = 1.0 / d_min;
        let h_max = (self.a * inv_d).floor() as i32;
        let k_max = (self.b * inv_d).floor() as i32;
        let l_max = (self.c * inv_d).floor() as i32;
        (h_max.max(0), k_max.max(0), l_max.max(0))
    }

    /// Minimum periodic Cartesian interatomic distance (Angstrom) between two fractional positions.
    pub fn min_periodic_distance(&self, p: [f64; 3], q: [f64; 3]) -> f64 {
        let df = [
            (p[0] - q[0] + 0.5).rem_euclid(1.0) - 0.5,
            (p[1] - q[1] + 0.5).rem_euclid(1.0) - 0.5,
            (p[2] - q[2] + 0.5).rem_euclid(1.0) - 0.5,
        ];
        let g = &self.g;
        let mut best_sq = f64::INFINITY;
        for n0 in -1..=1 {
            let v0 = df[0] + n0 as f64;
            for n1 in -1..=1 {
                let v1 = df[1] + n1 as f64;
                for n2 in -1..=1 {
                    let v2 = df[2] + n2 as f64;
                    let d2 = g[0][0] * v0 * v0
                        + g[1][1] * v1 * v1
                        + g[2][2] * v2 * v2
                        + 2.0 * (g[0][1] * v0 * v1 + g[0][2] * v0 * v2 + g[1][2] * v1 * v2);
                    if d2 < best_sq {
                        best_sq = d2;
                    }
                }
            }
        }
        best_sq.max(0.0).sqrt()
    }
}

/// Normalize signed zero and snap sub-1e-15 off-diagonal metric noise to +0.0.
fn clean_zero(x: f64, scale: f64) -> f64 {
    if x == 0.0 || x.abs() < 1e-15 * scale {
        0.0
    } else {
        x
    }
}

/// Exact cosine for cardinal crystallographic angles (90, 60, 120 deg) to avoid 6.12e-17 drift.
fn cos_deg_exact(deg: f64) -> f64 {
    if (deg - 90.0).abs() < 1e-12 {
        0.0
    } else if (deg - 60.0).abs() < 1e-12 {
        0.5
    } else if (deg - 120.0).abs() < 1e-12 {
        -0.5
    } else {
        libm::cos(deg * PI / 180.0)
    }
}
