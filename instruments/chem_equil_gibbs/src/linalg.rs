//! Dense linear system solver with scaled partial pivoting for reduced
//! Gordon-McBride equilibrium and thermodynamic derivative matrices.

/// Solve `a * x = b` for an `n x n` dense matrix `a` (row-major) and right-hand side `b`.
///
/// Uses row-equilibrated (scaled) partial pivoting so strongly scaled element-balance
/// and condensed-phase rows remain well-conditioned. Returns `Err` if a pivot is
/// numerically singular.
pub fn solve_linear(n: usize, a_in: &[f64], b_in: &[f64]) -> Result<Vec<f64>, String> {
    if n == 0 {
        return Ok(Vec::new());
    }
    if a_in.len() != n * n || b_in.len() != n {
        return Err("linear system dimension mismatch".to_string());
    }

    let mut a = a_in.to_vec();
    let mut b = b_in.to_vec();
    let mut scale = vec![0.0_f64; n];

    for i in 0..n {
        let mut max_row = 0.0_f64;
        for j in 0..n {
            let v = a[i * n + j].abs();
            if !v.is_finite() {
                return Err("non-finite entry in linear system matrix".to_string());
            }
            if v > max_row {
                max_row = v;
            }
        }
        if max_row < 1e-300 {
            return Err(format!("singular matrix: zero row {i}"));
        }
        scale[i] = max_row;
    }

    for k in 0..n {
        // Choose pivot row with largest scaled magnitude in column k
        let mut pivot_row = k;
        let mut best_ratio = 0.0_f64;
        for i in k..n {
            let ratio = a[i * n + k].abs() / scale[i];
            if ratio > best_ratio {
                best_ratio = ratio;
                pivot_row = i;
            }
        }

        if best_ratio < 1e-14 || a[pivot_row * n + k].abs() < 1e-300 {
            return Err(format!(
                "singular matrix at column {k} (scaled pivot {best_ratio:.3e})"
            ));
        }

        if pivot_row != k {
            for j in k..n {
                a.swap(k * n + j, pivot_row * n + j);
            }
            b.swap(k, pivot_row);
            scale.swap(k, pivot_row);
        }

        let pivot = a[k * n + k];
        for i in (k + 1)..n {
            let factor = a[i * n + k] / pivot;
            if factor == 0.0 {
                continue;
            }
            a[i * n + k] = 0.0;
            for j in (k + 1)..n {
                a[i * n + j] -= factor * a[k * n + j];
            }
            b[i] -= factor * b[k];
        }
    }

    // Back substitution
    let mut x = vec![0.0_f64; n];
    for i in (0..n).rev() {
        let mut sum = b[i];
        for j in (i + 1)..n {
            sum -= a[i * n + j] * x[j];
        }
        let val = sum / a[i * n + i];
        if !val.is_finite() {
            return Err(format!("non-finite solution component at index {i}"));
        }
        x[i] = val;
    }

    Ok(x)
}

/// Check whether adding a candidate condensed stoichiometry vector `cand` (length `n_elem`)
/// remains linearly independent of the currently active condensed stoichiometry vectors `active`.
///
/// Prevents singular condensed-phase blocks in the Gibbs iteration matrix (RP-1311 Sec. 3.6).
pub fn is_stoich_independent(active: &[Vec<f64>], cand: &[f64]) -> bool {
    let n_elem = cand.len();
    if active.len() >= n_elem {
        return false;
    }
    // Build orthonormal basis via modified Gram-Schmidt
    let mut basis: Vec<Vec<f64>> = Vec::with_capacity(active.len());
    for row in active {
        let mut v = row.clone();
        for u in &basis {
            let dot: f64 = v.iter().zip(u.iter()).map(|(a, b)| a * b).sum();
            for (vi, ui) in v.iter_mut().zip(u.iter()) {
                *vi -= dot * ui;
            }
        }
        let norm = v.iter().map(|x| x * x).sum::<f64>().sqrt();
        if norm > 1e-10 {
            for vi in &mut v {
                *vi /= norm;
            }
            basis.push(v);
        }
    }

    let mut v = cand.to_vec();
    let orig_norm = v.iter().map(|x| x * x).sum::<f64>().sqrt();
    if orig_norm < 1e-12 {
        return false;
    }
    for u in &basis {
        let dot: f64 = v.iter().zip(u.iter()).map(|(a, b)| a * b).sum();
        for (vi, ui) in v.iter_mut().zip(u.iter()) {
            *vi -= dot * ui;
        }
    }
    let rem_norm = v.iter().map(|x| x * x).sum::<f64>().sqrt();
    rem_norm / orig_norm > 1e-8
}
