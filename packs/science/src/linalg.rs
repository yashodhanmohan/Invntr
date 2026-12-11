//! Small pure-Rust linear algebra: 3D vectors, 3x3 symmetric Jacobi eigensolver,
//! Kabsch optimal 3D superposition, and dense Gaussian elimination for Ridge / Gauss-Newton.

pub fn dot3(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

pub fn sub3(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

pub fn add3(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

pub fn cross3(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

pub fn norm3(a: [f64; 3]) -> f64 {
    dot3(a, a).sqrt()
}

pub fn dist3(a: [f64; 3], b: [f64; 3]) -> f64 {
    norm3(sub3(a, b))
}

/// Dihedral angle in degrees (-180..=180) defined by four 3D points.
pub fn dihedral_deg(p0: [f64; 3], p1: [f64; 3], p2: [f64; 3], p3: [f64; 3]) -> f64 {
    let b0 = sub3(p0, p1);
    let b1 = sub3(p2, p1);
    let b2 = sub3(p3, p2);
    let b1_len = norm3(b1);
    if b1_len < 1e-12 {
        return f64::NAN;
    }
    let b1u = [b1[0] / b1_len, b1[1] / b1_len, b1[2] / b1_len];
    let v = sub3(b0, [dot3(b0, b1u) * b1u[0], dot3(b0, b1u) * b1u[1], dot3(b0, b1u) * b1u[2]]);
    let w = sub3(b2, [dot3(b2, b1u) * b1u[0], dot3(b2, b1u) * b1u[1], dot3(b2, b1u) * b1u[2]]);
    let x = dot3(v, w);
    let y = dot3(cross3(b1u, v), w);
    y.atan2(x).to_degrees()
}

/// Jacobi eigensolver for a symmetric 4x4 matrix (used for Horn's quaternion Kabsch alignment).
/// Returns `(eigenvalues, eigenvectors_as_columns)` sorted descending by eigenvalue.
pub fn jacobi_4x4(mut a: [[f64; 4]; 4]) -> ([f64; 4], [[f64; 4]; 4]) {
    let mut v = [[0.0; 4]; 4];
    for i in 0..4 {
        v[i][i] = 1.0;
    }
    for _ in 0..80 {
        let mut p = 0;
        let mut q = 1;
        let mut max_val = a[0][1].abs();
        for i in 0..4 {
            for j in (i + 1)..4 {
                if a[i][j].abs() > max_val {
                    max_val = a[i][j].abs();
                    p = i;
                    q = j;
                }
            }
        }
        if max_val < 1e-15 {
            break;
        }
        let app = a[p][p];
        let aqq = a[q][q];
        let apq = a[p][q];
        let tau = (aqq - app) / (2.0 * apq);
        let t = if tau >= 0.0 {
            1.0 / (tau + (1.0 + tau * tau).sqrt())
        } else {
            -1.0 / (-tau + (1.0 + tau * tau).sqrt())
        };
        let c = 1.0 / (1.0 + t * t).sqrt();
        let s = t * c;

        a[p][p] = app - t * apq;
        a[q][q] = aqq + t * apq;
        a[p][q] = 0.0;
        a[q][p] = 0.0;

        for r in 0..4 {
            if r != p && r != q {
                let arp = a[r][p];
                let arq = a[r][q];
                a[r][p] = c * arp - s * arq;
                a[p][r] = a[r][p];
                a[r][q] = s * arp + c * arq;
                a[q][r] = a[r][q];
            }
        }
        for r in 0..4 {
            let vrp = v[r][p];
            let vrq = v[r][q];
            v[r][p] = c * vrp - s * vrq;
            v[r][q] = s * vrp + c * vrq;
        }
    }

    let mut order = [0, 1, 2, 3];
    order.sort_by(|&i, &j| a[j][j].partial_cmp(&a[i][i]).unwrap_or(std::cmp::Ordering::Equal));
    let mut vals = [0.0; 4];
    let mut vecs = [[0.0; 4]; 4];
    for (col, &idx) in order.iter().enumerate() {
        vals[col] = a[idx][idx];
        for r in 0..4 {
            vecs[r][col] = v[r][idx];
        }
    }
    (vals, vecs)
}

/// Horn (1987) closed-form quaternion Kabsch alignment: finds proper rotation R and translation t
/// minimizing sum || R * mobile[i] + t - reference[i] ||^2.
pub fn kabsch(mobile: &[[f64; 3]], reference: &[[f64; 3]]) -> Result<([[f64; 3]; 3], [f64; 3], f64), String> {
    let n = mobile.len();
    if n != reference.len() || n < 3 {
        return Err("Kabsch alignment requires equal-length point sets with at least 3 points".into());
    }
    let mut cm = [0.0; 3];
    let mut cr = [0.0; 3];
    for i in 0..n {
        for k in 0..3 {
            cm[k] += mobile[i][k];
            cr[k] += reference[i][k];
        }
    }
    for k in 0..3 {
        cm[k] /= n as f64;
        cr[k] /= n as f64;
    }

    // Cross-covariance M = sum (m_i - cm) (r_i - cr)^T
    let mut s = [[0.0; 3]; 3];
    for i in 0..n {
        let p = sub3(mobile[i], cm);
        let q = sub3(reference[i], cr);
        for a in 0..3 {
            for b in 0..3 {
                s[a][b] += p[a] * q[b];
            }
        }
    }

    let (sxx, sxy, sxz) = (s[0][0], s[0][1], s[0][2]);
    let (syx, syy, syz) = (s[1][0], s[1][1], s[1][2]);
    let (szx, szy, szz) = (s[2][0], s[2][1], s[2][2]);

    // Horn's 4x4 symmetric matrix N
    let nmat = [
        [sxx + syy + szz, syz - szy, szx - sxz, sxy - syx],
        [syz - szy, sxx - syy - szz, sxy + syx, szx + sxz],
        [szx - sxz, sxy + syx, -sxx + syy - szz, syz + szy],
        [sxy - syx, szx + sxz, syz + szy, -sxx - syy + szz],
    ];
    let (_vals, vecs) = jacobi_4x4(nmat);
    let q = [vecs[0][0], vecs[1][0], vecs[2][0], vecs[3][0]];
    let qn = (q[0] * q[0] + q[1] * q[1] + q[2] * q[2] + q[3] * q[3]).sqrt();
    let (w, x, y, z) = (q[0] / qn, q[1] / qn, q[2] / qn, q[3] / qn);

    let rot = [
        [
            1.0 - 2.0 * (y * y + z * z),
            2.0 * (x * y - w * z),
            2.0 * (x * z + w * y),
        ],
        [
            2.0 * (x * y + w * z),
            1.0 - 2.0 * (x * x + z * z),
            2.0 * (y * z - w * x),
        ],
        [
            2.0 * (x * z - w * y),
            2.0 * (y * z + w * x),
            1.0 - 2.0 * (x * x + y * y),
        ],
    ];

    let rcm = mat3_vec(rot, cm);
    let trans = sub3(cr, rcm);

    let mut sq = 0.0;
    for i in 0..n {
        let aligned = add3(mat3_vec(rot, mobile[i]), trans);
        let d = sub3(aligned, reference[i]);
        sq += dot3(d, d);
    }
    let rmsd = (sq / n as f64).sqrt();
    Ok((rot, trans, rmsd))
}

pub fn mat3_vec(m: [[f64; 3]; 3], v: [f64; 3]) -> [f64; 3] {
    [
        m[0][0] * v[0] + m[0][1] * v[1] + m[0][2] * v[2],
        m[1][0] * v[0] + m[1][1] * v[1] + m[1][2] * v[2],
        m[2][0] * v[0] + m[2][1] * v[1] + m[2][2] * v[2],
    ]
}

/// Solve dense linear system A x = b via Gaussian elimination with partial pivoting.
pub fn solve_linear(mut a: Vec<Vec<f64>>, mut b: Vec<f64>) -> Result<Vec<f64>, String> {
    let n = b.len();
    if a.len() != n || a.iter().any(|row| row.len() != n) {
        return Err("matrix dimensions mismatch".into());
    }
    for col in 0..n {
        let mut pivot = col;
        let mut max_v = a[col][col].abs();
        for row in (col + 1)..n {
            if a[row][col].abs() > max_v {
                max_v = a[row][col].abs();
                pivot = row;
            }
        }
        if max_v < 1e-14 {
            return Err("singular or near-singular matrix".into());
        }
        if pivot != col {
            a.swap(col, pivot);
            b.swap(col, pivot);
        }
        let diag = a[col][col];
        for row in (col + 1)..n {
            let factor = a[row][col] / diag;
            a[row][col] = 0.0;
            for k in (col + 1)..n {
                a[row][k] -= factor * a[col][k];
            }
            b[row] -= factor * b[col];
        }
    }
    let mut x = vec![0.0; n];
    for i in (0..n).rev() {
        let mut sum = b[i];
        for j in (i + 1)..n {
            sum -= a[i][j] * x[j];
        }
        x[i] = sum / a[i][i];
    }
    Ok(x)
}

/// Invert a small symmetric positive-definite / invertible matrix via Gauss-Jordan.
pub fn invert_matrix(a: &[Vec<f64>]) -> Result<Vec<Vec<f64>>, String> {
    let n = a.len();
    let mut inv = vec![vec![0.0; n]; n];
    for col in 0..n {
        let mut e = vec![0.0; n];
        e[col] = 1.0;
        let sol = solve_linear(a.to_vec(), e)?;
        for row in 0..n {
            inv[row][col] = sol[row];
        }
    }
    Ok(inv)
}

/// Jacobi eigensolver for a symmetric 4x4 matrix that stops on an off-diagonal size relative to the
/// matrix and says when it did not converge. Eigenvalues descending, eigenvectors as columns.
/// (`jacobi_4x4` above is left as it is: other instruments' readings depend on its exact bits.)
pub fn jacobi_4x4_checked(mut a: [[f64; 4]; 4]) -> Result<([f64; 4], [[f64; 4]; 4]), String> {
    let mut v = [[0.0; 4]; 4];
    for i in 0..4 {
        v[i][i] = 1.0;
    }
    let scale = a.iter().flatten().map(|x| x * x).sum::<f64>().sqrt();
    if !scale.is_finite() {
        return Err("non-finite numbers in the superposition matrix".into());
    }
    let tol = 1e-15 * scale.max(f64::MIN_POSITIVE);
    let mut converged = false;
    for _ in 0..500 {
        let (mut p, mut q, mut max_val) = (0, 1, 0.0);
        for i in 0..4 {
            for j in (i + 1)..4 {
                if a[i][j].abs() > max_val {
                    max_val = a[i][j].abs();
                    p = i;
                    q = j;
                }
            }
        }
        if max_val <= tol {
            converged = true;
            break;
        }
        let (app, aqq, apq) = (a[p][p], a[q][q], a[p][q]);
        let tau = (aqq - app) / (2.0 * apq);
        let t = if tau >= 0.0 { 1.0 / (tau + (1.0 + tau * tau).sqrt()) } else { -1.0 / (-tau + (1.0 + tau * tau).sqrt()) };
        let c = 1.0 / (1.0 + t * t).sqrt();
        let s = t * c;
        a[p][p] = app - t * apq;
        a[q][q] = aqq + t * apq;
        a[p][q] = 0.0;
        a[q][p] = 0.0;
        for r in 0..4 {
            if r != p && r != q {
                let (arp, arq) = (a[r][p], a[r][q]);
                a[r][p] = c * arp - s * arq;
                a[p][r] = a[r][p];
                a[r][q] = s * arp + c * arq;
                a[q][r] = a[r][q];
            }
        }
        for r in 0..4 {
            let (vrp, vrq) = (v[r][p], v[r][q]);
            v[r][p] = c * vrp - s * vrq;
            v[r][q] = s * vrp + c * vrq;
        }
    }
    if !converged {
        return Err("the eigenvalue iteration of the superposition did not converge".into());
    }
    let mut order = [0, 1, 2, 3];
    order.sort_by(|&i, &j| a[j][j].partial_cmp(&a[i][i]).unwrap_or(std::cmp::Ordering::Equal));
    let mut vals = [0.0; 4];
    let mut vecs = [[0.0; 4]; 4];
    for (col, &idx) in order.iter().enumerate() {
        vals[col] = a[idx][idx];
        for r in 0..4 {
            vecs[r][col] = v[r][idx];
        }
    }
    Ok((vals, vecs))
}

/// Result of [`horn_superpose`].
pub struct Superposition {
    pub rot: [[f64; 3]; 3],
    pub trans: [f64; 3],
    pub rmsd: f64,
    /// Horn's two largest eigenvalues: equal (to rounding) when the best rotation is not unique,
    /// as for collinear points.
    pub lambda: [f64; 2],
    /// Sum of squared distances of both centred sets from their centroids.
    pub spread: f64,
}

/// Horn (1987, J. Opt. Soc. Am. A 4, 629) closed-form least-squares superposition: the proper
/// rotation R and translation t minimising sum |R m_i + t - r_i|^2, from the eigenvector of the
/// largest eigenvalue of his 4x4 matrix N. RMSD from the residuals of the fitted coordinates.
pub fn horn_superpose(mobile: &[[f64; 3]], reference: &[[f64; 3]]) -> Result<Superposition, String> {
    let n = mobile.len();
    if n != reference.len() || n < 3 {
        return Err("superposition needs two equal-length point sets of at least 3 points".into());
    }
    let mut cm = [0.0; 3];
    let mut cr = [0.0; 3];
    for i in 0..n {
        for k in 0..3 {
            cm[k] += mobile[i][k];
            cr[k] += reference[i][k];
        }
    }
    for k in 0..3 {
        cm[k] /= n as f64;
        cr[k] /= n as f64;
    }
    let mut s = [[0.0; 3]; 3];
    let mut spread = 0.0;
    for i in 0..n {
        let p = sub3(mobile[i], cm);
        let q = sub3(reference[i], cr);
        spread += dot3(p, p) + dot3(q, q);
        for a in 0..3 {
            for b in 0..3 {
                s[a][b] += p[a] * q[b];
            }
        }
    }
    let (sxx, sxy, sxz) = (s[0][0], s[0][1], s[0][2]);
    let (syx, syy, syz) = (s[1][0], s[1][1], s[1][2]);
    let (szx, szy, szz) = (s[2][0], s[2][1], s[2][2]);
    let nmat = [
        [sxx + syy + szz, syz - szy, szx - sxz, sxy - syx],
        [syz - szy, sxx - syy - szz, sxy + syx, szx + sxz],
        [szx - sxz, sxy + syx, -sxx + syy - szz, syz + szy],
        [sxy - syx, szx + sxz, syz + szy, -sxx - syy + szz],
    ];
    let (vals, vecs) = jacobi_4x4_checked(nmat)?;
    let q = [vecs[0][0], vecs[1][0], vecs[2][0], vecs[3][0]];
    let qn = (q[0] * q[0] + q[1] * q[1] + q[2] * q[2] + q[3] * q[3]).sqrt();
    let (w, x, y, z) = (q[0] / qn, q[1] / qn, q[2] / qn, q[3] / qn);
    let rot = [
        [1.0 - 2.0 * (y * y + z * z), 2.0 * (x * y - w * z), 2.0 * (x * z + w * y)],
        [2.0 * (x * y + w * z), 1.0 - 2.0 * (x * x + z * z), 2.0 * (y * z - w * x)],
        [2.0 * (x * z - w * y), 2.0 * (y * z + w * x), 1.0 - 2.0 * (x * x + y * y)],
    ];
    let trans = sub3(cr, mat3_vec(rot, cm));
    let mut sq = 0.0;
    for i in 0..n {
        let d = sub3(add3(mat3_vec(rot, mobile[i]), trans), reference[i]);
        sq += dot3(d, d);
    }
    Ok(Superposition { rot, trans, rmsd: (sq / n as f64).sqrt(), lambda: [vals[0], vals[1]], spread })
}

#[cfg(test)]
mod tests {
    use super::horn_superpose;

    #[test]
    fn mirror_image_rmsd_is_twice_root_smallest_moment() {
        // Centred set with scatter diag(18, 8, 2), n = 6, and its mirror x -> -x: the best proper
        // rotation leaves 4 * 2 of squared distance, RMSD = 2 sqrt(2/6).
        let p: Vec<[f64; 3]> = vec![[3., 0., 0.], [-3., 0., 0.], [0., 2., 0.], [0., -2., 0.], [0., 0., 1.], [0., 0., -1.]];
        let m: Vec<[f64; 3]> = p.iter().map(|v| [-v[0], v[1], v[2]]).collect();
        let s = horn_superpose(&m, &p).unwrap();
        assert!((s.rmsd - 2.0 * (2.0f64 / 6.0).sqrt()).abs() < 1e-12, "{}", s.rmsd);
        let det = s.rot[0][0] * (s.rot[1][1] * s.rot[2][2] - s.rot[1][2] * s.rot[2][1])
            - s.rot[0][1] * (s.rot[1][0] * s.rot[2][2] - s.rot[1][2] * s.rot[2][0])
            + s.rot[0][2] * (s.rot[1][0] * s.rot[2][1] - s.rot[1][1] * s.rot[2][0]);
        assert!((det - 1.0).abs() < 1e-12, "proper rotation, det {det}");
    }

    #[test]
    fn collinear_points_have_a_degenerate_top_eigenvalue() {
        let p: Vec<[f64; 3]> = vec![[0., 0., 0.], [1.5, 0., 0.], [3., 0., 0.], [6., 0., 0.]];
        let m: Vec<[f64; 3]> = p.iter().map(|v| [2.0, v[0] + 1.0, 5.0]).collect();
        let s = horn_superpose(&m, &p).unwrap();
        assert!(s.rmsd < 1e-9);
        assert!(s.lambda[0] - s.lambda[1] <= 1e-9 * s.spread);
    }
}
