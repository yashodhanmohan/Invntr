//! Equilibrium and frozen thermodynamic derivatives from matrix solutions.
//!
//! Implements NASA RP-1311 Part I Sections 2.5 and 2.6 (Tables 2.3 and 2.4):
//! temperature and pressure derivative linear systems, frozen and equilibrium
//! specific heats $c_{p,f}, c_{p,e}, c_{v,e}$, isentropic exponent $\gamma_s$,
//! and equilibrium sonic velocity $a$.

use crate::linalg::solve_linear;
use crate::thermo::{ThermoProps, R_KMOL, R_MOL};

#[derive(Debug, Clone)]
pub struct ThermoDerivatives {
    pub dlnv_dlnt_p: f64,
    pub dlnv_dlnp_t: f64,
    /// Frozen specific heat at constant pressure, kJ/(kg K).
    pub cp_frozen: f64,
    /// Equilibrium specific heat at constant pressure, kJ/(kg K).
    pub cp_eq: f64,
    /// Equilibrium specific heat at constant volume, kJ/(kg K).
    pub cv_eq: f64,
    /// Isentropic exponent $\gamma_s = -(\partial \ln P / \partial \ln V)_s$.
    pub gamma_s: f64,
    /// Equilibrium velocity of sound, m/s.
    pub sonic_velocity: f64,
}

/// Compute equilibrium and frozen thermodynamic derivatives at a converged state.
///
/// Arguments:
/// - `n_elem`: number of active chemical elements $l$.
/// - `gas_stoich`: `gas_stoich[j][k]` = stoichiometric count $a_{kj}$ of element $k$ in gas $j$.
/// - `gas_n`: gas species abundances $n_j$ in kmol/kg.
/// - `gas_props`: standard-state dimensionless properties at `t_k` for each gas species.
/// - `cond_stoich`: stoichiometric counts $a_{kc}$ for active condensed species $c = 0..N_C$.
/// - `cond_n`: condensed species abundances $n_c$ in kmol/kg.
/// - `cond_props`: standard-state dimensionless properties at `t_k` for active condensed species.
/// - `n_gas`: total gas moles $n = \sum n_j$ in kmol/kg.
/// - `t_k`: equilibrium temperature in K.
#[allow(clippy::too_many_arguments)]
pub fn compute_derivatives(
    n_elem: usize,
    gas_stoich: &[Vec<f64>],
    gas_n: &[f64],
    gas_props: &[ThermoProps],
    cond_stoich: &[Vec<f64>],
    cond_n: &[f64],
    cond_props: &[ThermoProps],
    n_gas: f64,
    t_k: f64,
) -> Result<ThermoDerivatives, String> {
    let n_c = cond_n.len();
    let dim = n_elem + n_c + 1;
    let mut mat = vec![0.0_f64; dim * dim];
    let mut rhs_t = vec![0.0_f64; dim];
    let mut rhs_p = vec![0.0_f64; dim];

    let mut sum_a_n = vec![0.0_f64; n_elem];
    let mut sum_a_n_h = vec![0.0_f64; n_elem];
    let mut sum_n_h = 0.0_f64;
    let mut sum_n_h2 = 0.0_f64;
    let mut sum_n_gas = 0.0_f64;
    let mut cp_frozen_r = 0.0_f64;

    for j in 0..gas_n.len() {
        let nj = gas_n[j];
        if nj <= 0.0 {
            continue;
        }
        let h_rt = gas_props[j].h_rt;
        let cp_r = gas_props[j].cp_r;
        let stoich = &gas_stoich[j];

        sum_n_gas += nj;
        sum_n_h += nj * h_rt;
        sum_n_h2 += nj * h_rt * h_rt;
        cp_frozen_r += nj * cp_r;

        for k in 0..n_elem {
            let akj = stoich[k];
            if akj == 0.0 {
                continue;
            }
            let akj_nj = akj * nj;
            sum_a_n[k] += akj_nj;
            sum_a_n_h[k] += akj_nj * h_rt;
            for i in 0..n_elem {
                let aij = stoich[i];
                if aij != 0.0 {
                    mat[k * dim + i] += akj_nj * aij;
                }
            }
        }
    }

    for c in 0..n_c {
        cp_frozen_r += cond_n[c] * cond_props[c].cp_r;
        let row_c = n_elem + c;
        for k in 0..n_elem {
            let akc = cond_stoich[c][k];
            mat[k * dim + row_c] = akc;
            mat[row_c * dim + k] = akc;
        }
        rhs_t[row_c] = -cond_props[c].h_rt;
        rhs_p[row_c] = 0.0;
    }

    let row_n = n_elem + n_c;
    for k in 0..n_elem {
        mat[k * dim + row_n] = sum_a_n[k];
        mat[row_n * dim + k] = sum_a_n[k];
        rhs_t[k] = -sum_a_n_h[k];
        rhs_p[k] = sum_a_n[k];
    }
    mat[row_n * dim + row_n] = sum_n_gas - n_gas;
    rhs_t[row_n] = -sum_n_h;
    rhs_p[row_n] = sum_n_gas;

    // Symmetrically scale condensed-phase rows/columns to match the gas element-block magnitude
    // so row equilibration and per-element ridge regularization remain well-conditioned even when
    // vapor pressure is tiny (e.g. humid N2/Ar at 260-300 K).
    let mut cond_scale = vec![1.0_f64; n_c];
    for c in 0..n_c {
        let mut sc = 0.0_f64;
        for k in 0..n_elem {
            let akc = cond_stoich[c][k].abs();
            if akc > 0.0 {
                sc = sc.max(mat[k * dim + k].abs() / akc);
            }
        }
        if sc > 1e-30 {
            cond_scale[c] = sc;
        }
        let row_c = n_elem + c;
        for k in 0..n_elem {
            mat[k * dim + row_c] *= cond_scale[c];
            mat[row_c * dim + k] *= cond_scale[c];
        }
        rhs_t[row_c] *= cond_scale[c];
        rhs_p[row_c] *= cond_scale[c];
    }

    // Solve temperature and pressure derivative systems (RP-1311 Tables 2.3-2.4).
    // If the element-multiplier block is rank-deficient (e.g., pure frozen species or
    // condensed H2O + inert carrier gas at low T where trace dissociation is below f64 precision),
    // apply a per-element scaled diagonal ridge 1e-11 * |A_{kk}| so the nullspace is anchored
    // without swamping trace elements and the consistent RHS yields the exact frozen limit.
    let (mut sol_t, mut sol_p) = match (solve_linear(dim, &mat, &rhs_t), solve_linear(dim, &mat, &rhs_p)) {
        (Ok(st), Ok(sp)) => (st, sp),
        _ => {
            let mut reg_mat = mat.clone();
            for k in 0..n_elem {
                let diag = mat[k * dim + k].abs();
                if diag > 0.0 {
                    reg_mat[k * dim + k] += 1e-11 * diag;
                }
            }
            (
                solve_linear(dim, &reg_mat, &rhs_t)?,
                solve_linear(dim, &reg_mat, &rhs_p)?,
            )
        }
    };
    for c in 0..n_c {
        sol_t[n_elem + c] *= cond_scale[c];
        sol_p[n_elem + c] *= cond_scale[c];
    }

    let dlnn_dlnt_p = sol_t[row_n];
    let dlnn_dlnp_t = sol_p[row_n];

    let dlnv_dlnt_p = 1.0 + dlnn_dlnt_p;
    let dlnv_dlnp_t = -1.0 + dlnn_dlnp_t;

    // RP-1311 Eq. (2.59): c_{p,e} / R in kmol/kg
    let mut cp_eq_r = cp_frozen_r + sum_n_h2 + sum_n_h * dlnn_dlnt_p;
    for i in 0..n_elem {
        cp_eq_r += sum_a_n_h[i] * sol_t[i];
    }
    for c in 0..n_c {
        cp_eq_r += cond_props[c].h_rt * sol_t[n_elem + c];
    }

    let cp_frozen = cp_frozen_r * R_MOL;
    let cp_eq = cp_eq_r * R_MOL;

    // RP-1311 Eq. (2.70): c_v = c_p + n R (dlnV/dlnT)_P^2 / (dlnV/dlnP)_T
    let cv_eq = cp_eq + (n_gas * R_MOL) * (dlnv_dlnt_p * dlnv_dlnt_p) / dlnv_dlnp_t;

    if cv_eq <= 0.0 || !cv_eq.is_finite() || dlnv_dlnp_t >= 0.0 {
        return Err(format!(
            "unphysical thermodynamic derivatives: cp_eq={cp_eq:.4e}, cv_eq={cv_eq:.4e}, dlnV/dlnP={dlnv_dlnp_t:.4e}"
        ));
    }

    // RP-1311 Eqs. (2.73) and (2.74)
    let gamma_s = -(cp_eq / cv_eq) / dlnv_dlnp_t;
    let a2 = gamma_s * n_gas * R_KMOL * t_k;
    if a2 <= 0.0 || !a2.is_finite() {
        return Err(format!(
            "non-positive squared sonic velocity ({a2:.4e} m^2/s^2)"
        ));
    }

    Ok(ThermoDerivatives {
        dlnv_dlnt_p,
        dlnv_dlnp_t,
        cp_frozen,
        cp_eq,
        cv_eq,
        gamma_s,
        sonic_velocity: a2.sqrt(),
    })
}
