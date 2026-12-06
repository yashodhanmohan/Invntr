//! Inner Gordon-McBride reduced Newton-Raphson solver for fixed active phases.
//!
//! Implements NASA RP-1311 Part I Sections 2.3.2 (TP/HP), 2.4.2 (UV), 3.2 (trace
//! sizing), 3.3 (under-relaxation damping $\lambda$), and 3.6 (singularity reset).

use crate::linalg::solve_linear;
use crate::thermo::{Species, P_STD_PA, R_KMOL};

/// Constant $R' = R / P^\circ$ in $\mathrm{bar\cdot m^3/(kmol\cdot K)}$ (RP-1311 Eq. 2.35).
pub const R_PRIME: f64 = R_KMOL / P_STD_PA;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EquilMode {
    Tp,
    Hp,
    Uv,
}

pub struct InnerSpec<'a> {
    pub mode: EquilMode,
    pub b0: &'a [f64],
    pub gas_species: &'a [&'a Species],
    pub gas_stoich: &'a [Vec<f64>],
    pub active_cond: &'a [&'a Species],
    pub cond_stoich: &'a [Vec<f64>],
    pub p_bar: f64,
    pub rho_kg_m3: f64,
    pub h0_over_r: f64,
    pub u0_over_r: f64,
    pub max_iterations: usize,
}

#[derive(Debug, Clone)]
pub struct NewtonState {
    pub t_k: f64,
    pub ln_n: f64,
    pub ln_nj: Vec<f64>,
    pub cond_n: Vec<f64>,
    pub pi: Vec<f64>,
    pub iterations: usize,
}

/// Check whether the active condensed phases can completely absorb the system's elemental mass
/// `b0` with strictly positive condensed moles (`A_c^T n_c^* = b0`, `n_c^* > 0`).
fn can_completely_condense(b0: &[f64], cond_stoich: &[Vec<f64>]) -> bool {
    let n_c = cond_stoich.len();
    let n_elem = b0.len();
    if n_c == 0 || n_elem == 0 {
        return false;
    }
    let b0_max = b0.iter().copied().fold(0.0_f64, f64::max);
    if b0_max <= 0.0 {
        return false;
    }
    // Solve (A_c A_c^T) x = A_c b0 (n_c x n_c SPD Gram matrix).
    let mut gram = vec![0.0_f64; n_c * n_c];
    let mut rhs = vec![0.0_f64; n_c];
    for c1 in 0..n_c {
        let mut r = 0.0_f64;
        for k in 0..n_elem {
            r += cond_stoich[c1][k] * b0[k];
        }
        rhs[c1] = r;
        for c2 in 0..n_c {
            let mut g = 0.0_f64;
            for k in 0..n_elem {
                g += cond_stoich[c1][k] * cond_stoich[c2][k];
            }
            gram[c1 * n_c + c2] = g;
        }
    }
    let Ok(x) = solve_linear(n_c, &gram, &rhs) else {
        return false;
    };
    if x.iter().any(|&v| !v.is_finite() || v <= 0.0) {
        return false;
    }
    for k in 0..n_elem {
        let mut recon = 0.0_f64;
        for c in 0..n_c {
            recon += cond_stoich[c][k] * x[c];
        }
        if (recon - b0[k]).abs() > 1e-9 * b0_max {
            return false;
        }
    }
    true
}

/// Run the damped reduced Newton-Raphson solver to convergence for the given active species set.
pub fn run_inner_newton(spec: &InnerSpec<'_>, st: &mut NewtonState) -> Result<(), String> {
    let n_elem = spec.b0.len();
    let n_g = spec.gas_species.len();
    let n_c = spec.active_cond.len();

    // Per-species stoichiometric upper bound b_ref[j] = min_{k: a_{kj} > 0} (b0[k] / a_{kj}).
    // Scaling internal pruning and convergence checks by min(b_ref[j], n_gas) keeps trace
    // elements (e.g. 1e-12 mol S) fully resolved while cleanly pruning sub-f64 dissociation
    // noise of major elements (e.g. H2/O2 in low-T H2O + N2/Ar).
    let mut b_ref = vec![0.0_f64; n_g];
    let mut ln_b_ref = vec![0.0_f64; n_g];
    for j in 0..n_g {
        let mut lim = f64::INFINITY;
        for k in 0..n_elem {
            let akj = spec.gas_stoich[j][k];
            if akj > 0.0 {
                let cand = spec.b0[k] / akj;
                if cand < lim {
                    lim = cand;
                }
            }
        }
        b_ref[j] = if lim.is_finite() && lim > 0.0 {
            lim
        } else {
            1e-30
        };
        ln_b_ref[j] = libm::log(b_ref[j]);
    }

    // Internal solver pruning thresholds are strictly decoupled from output reporting
    // `trace_threshold`: stage 1 uses -ln(1e-8) (RP-1311 Sec. 3.2), stage 2 tightens to
    // -ln(2.5e-13) = 29.0 relative to min(b_ref[j], n_gas), keeping active species cleanly
    // above the 1e-14 linear-solver pivot cutoff while pruning sub-f64 noise well below the
    // default 1e-12 output reporting threshold.
    let base_size = 18.420681_f64; // -ln(1e-8)
    let target_size = 29.0_f64; // ~ -ln(2.54e-13)

    let mut tsize = base_size;
    let mut stage2 = false;
    let mut singular_resets = 0usize;
    let mut prev_pi = st.pi.clone();

    let is_uv = spec.mode == EquilMode::Uv;
    let var_t = spec.mode != EquilMode::Tp;
    let dim = match spec.mode {
        EquilMode::Tp => n_elem + n_c + 1,
        EquilMode::Hp => n_elem + n_c + 2,
        EquilMode::Uv => n_elem + n_c + 1,
    };
    let idx_n = if !is_uv { Some(n_elem + n_c) } else { None };
    let idx_t = match spec.mode {
        EquilMode::Tp => None,
        EquilMode::Hp => Some(n_elem + n_c + 1),
        EquilMode::Uv => Some(n_elem + n_c),
    };

    let mut nj = vec![0.0_f64; n_g];
    let mut mu_g = vec![0.0_f64; n_g];
    let mut gas_props = Vec::with_capacity(n_g);
    let mut cond_props = Vec::with_capacity(n_c);

    for _ in 0..spec.max_iterations {
        st.iterations += 1;
        gas_props.clear();
        for sp in spec.gas_species {
            gas_props.push(sp.standard_props(st.t_k)?);
        }
        cond_props.clear();
        for sp in spec.active_cond {
            cond_props.push(sp.standard_props(st.t_k)?);
        }

        let mut n_cur = if is_uv {
            let mut s = 0.0_f64;
            for j in 0..n_g {
                let ref_ln = ln_b_ref[j].min(st.ln_n);
                if st.ln_nj[j] - ref_ln > -tsize {
                    s += libm::exp(st.ln_nj[j]);
                }
            }
            if s > 1e-30 {
                st.ln_n = libm::log(s);
                s
            } else {
                libm::exp(st.ln_n)
            }
        } else {
            libm::exp(st.ln_n)
        };

        let mut sum_nj = 0.0_f64;
        for j in 0..n_g {
            let ref_ln = ln_b_ref[j].min(st.ln_n);
            if st.ln_nj[j] - ref_ln > -tsize {
                let v = libm::exp(st.ln_nj[j]);
                nj[j] = v;
                sum_nj += v;
            } else {
                nj[j] = 0.0;
            }
        }
        if is_uv && sum_nj > 1e-30 {
            n_cur = sum_nj;
            st.ln_n = libm::log(n_cur);
        }

        let ln_p_bar = if is_uv {
            libm::log(spec.rho_kg_m3 * R_PRIME * st.t_k)
        } else {
            libm::log(spec.p_bar)
        };

        for j in 0..n_g {
            mu_g[j] = if is_uv {
                gas_props[j].g_rt + st.ln_nj[j] + ln_p_bar
            } else {
                gas_props[j].g_rt + (st.ln_nj[j] - st.ln_n) + ln_p_bar
            };
        }

        let mut mat = vec![0.0_f64; dim * dim];
        let mut rhs = vec![0.0_f64; dim];
        let mut b_cur = vec![0.0_f64; n_elem];
        let mut e_cur = 0.0_f64;
        let mut c_cur = 0.0_f64;

        for j in 0..n_g {
            let v = nj[j];
            if v == 0.0 {
                continue;
            }
            let e_j = if is_uv { gas_props[j].u_rt } else { gas_props[j].h_rt };
            let c_j = if is_uv { gas_props[j].cv_r } else { gas_props[j].cp_r };
            let muj = mu_g[j];
            let stoich = &spec.gas_stoich[j];

            e_cur += v * e_j;
            c_cur += v * c_j;

            for k in 0..n_elem {
                let akj = stoich[k];
                if akj == 0.0 {
                    continue;
                }
                let akj_v = akj * v;
                b_cur[k] += akj_v;
                rhs[k] += akj_v * muj;
                for i in 0..n_elem {
                    let aij = stoich[i];
                    if aij != 0.0 {
                        mat[k * dim + i] += akj_v * aij;
                    }
                }
                if let Some(rn) = idx_n {
                    mat[k * dim + rn] += akj_v;
                    mat[rn * dim + k] += akj_v;
                }
                if let Some(rt) = idx_t {
                    mat[k * dim + rt] += akj_v * e_j;
                    mat[rt * dim + k] += akj_v * e_j;
                }
            }
            if let Some(rn) = idx_n {
                rhs[rn] += v * muj;
                if let Some(rt) = idx_t {
                    mat[rn * dim + rt] += v * e_j;
                    mat[rt * dim + rn] += v * e_j;
                }
            }
            if let Some(rt) = idx_t {
                mat[rt * dim + rt] += v * e_j * e_j;
                rhs[rt] += v * e_j * muj;
            }
        }

        for c in 0..n_c {
            let nc = st.cond_n[c];
            let e_c = if is_uv { cond_props[c].u_rt } else { cond_props[c].h_rt };
            let c_c = if is_uv { cond_props[c].cv_r } else { cond_props[c].cp_r };
            e_cur += nc * e_c;
            c_cur += nc * c_c;
            let rc = n_elem + c;
            for k in 0..n_elem {
                let akc = spec.cond_stoich[c][k];
                b_cur[k] += akc * nc;
                mat[k * dim + rc] = akc;
                mat[rc * dim + k] = akc;
            }
            rhs[rc] = cond_props[c].g_rt;
            if let Some(rt) = idx_t {
                mat[rc * dim + rt] = e_c;
                mat[rt * dim + rc] = e_c;
            }
        }

        for k in 0..n_elem {
            rhs[k] += spec.b0[k] - b_cur[k];
        }
        if let Some(rn) = idx_n {
            mat[rn * dim + rn] = sum_nj - n_cur;
            rhs[rn] += n_cur - sum_nj;
        }
        if let Some(rt) = idx_t {
            mat[rt * dim + rt] += c_cur;
            let e0_rt = if is_uv {
                spec.u0_over_r / st.t_k
            } else {
                spec.h0_over_r / st.t_k
            };
            rhs[rt] += e0_rt - e_cur;
        }

        // Symmetrically scale condensed-phase rows/columns to match the gas element-block
        // magnitude so row equilibration and per-element ridge regularization stay
        // well-conditioned even when equilibrium vapor pressure is tiny (e.g. humid N2/Ar
        // at 260-300 K).
        let mut cond_scale = vec![1.0_f64; n_c];
        for c in 0..n_c {
            let mut sc = 0.0_f64;
            for k in 0..n_elem {
                let akc = spec.cond_stoich[c][k].abs();
                if akc > 0.0 {
                    sc = sc.max(mat[k * dim + k].abs() / akc);
                }
            }
            if sc > 1e-30 {
                cond_scale[c] = sc;
            }
            let rc = n_elem + c;
            for j in 0..dim {
                mat[rc * dim + j] *= cond_scale[c];
                mat[j * dim + rc] *= cond_scale[c];
            }
            rhs[rc] *= cond_scale[c];
        }

        let mut sol = match solve_linear(dim, &mat, &rhs) {
            Ok(s) => s,
            Err(err) => {
                // If an element has completely dropped out of all active gas AND condensed
                // species (e.g. after an aggressive transient step), re-seed only gas species
                // carrying that missing element without disturbing other elements.
                let uncovered: Vec<usize> = (0..n_elem)
                    .filter(|&k| {
                        mat[k * dim + k].abs() < 1e-300
                            && (0..n_c).all(|c| spec.cond_stoich[c][k].abs() < 1e-12)
                    })
                    .collect();
                if !uncovered.is_empty() && singular_resets < 2 {
                    singular_resets += 1;
                    for j in 0..n_g {
                        if uncovered.iter().any(|&k| spec.gas_stoich[j][k] > 0.0) {
                            let floor_ln = libm::log((1e-4 * b_ref[j]).max(1e-300));
                            if st.ln_nj[j] < floor_ln {
                                st.ln_nj[j] = floor_ln;
                            }
                        }
                    }
                    continue;
                }

                // Rank-deficient element block (RP-1311 Sec. 3.6, e.g. pure CO2/H2O or
                // condensed H2O + inert carrier gas at low T where H2/O2 dissociation is below
                // f64 precision): solve the shifted system for delta_pi = pi - prev_pi with a
                // per-element scaled diagonal ridge 1e-11 * |A_{kk}| so the nullspace component
                // stays anchored to prev_pi, trace elements are never swamped, and the full-rank
                // subspace converges to machine precision with zero bias at convergence.
                let mut reg_mat = mat.clone();
                let mut reg_rhs = rhs.clone();
                for i in 0..dim {
                    let mut mp = 0.0_f64;
                    for k in 0..n_elem {
                        mp += mat[i * dim + k] * prev_pi[k];
                    }
                    reg_rhs[i] -= mp;
                }
                for k in 0..n_elem {
                    let diag = mat[k * dim + k].abs();
                    if diag > 0.0 {
                        reg_mat[k * dim + k] += 1e-12 * diag;
                    }
                }
                match solve_linear(dim, &reg_mat, &reg_rhs) {
                    Ok(mut delta) => {
                        for k in 0..n_elem {
                            delta[k] += prev_pi[k];
                        }
                        delta
                    }
                    Err(_) => {
                        // In constant-(T,P) mode with active condensed phase(s), a remaining
                        // singularity at the gas-moles column means all gas species lie in the
                        // stoichiometric span of the stable condensed phase(s) (Gibbs phase rule):
                        // if active condensed phases can absorb all elemental mass b0, the gas
                        // phase condenses completely (n -> 0).
                        if n_c > 0
                            && spec.mode == EquilMode::Tp
                            && can_completely_condense(spec.b0, spec.cond_stoich)
                        {
                            return Err("complete condensation: no significant gas phase remains; ideal-gas EOS is not applicable".to_string());
                        }
                        return Err(err);
                    }
                }
            }
        };
        for c in 0..n_c {
            sol[n_elem + c] *= cond_scale[c];
        }

        let pi = &sol[0..n_elem];
        let d_cond = &sol[n_elem..n_elem + n_c];
        let dln_n = idx_n.map_or(0.0, |i| sol[i]);
        let dln_t = idx_t.map_or(0.0, |i| sol[i]);

        // Back-substitute gas species logarithmic corrections (Eq. 2.18 / 2.40)
        let mut dln_nj = vec![0.0_f64; n_g];
        let mut max_major = (5.0 * dln_t.abs()).max(5.0 * dln_n.abs());
        let mut lam2 = 1.0_f64;

        for j in 0..n_g {
            let mut dot = 0.0_f64;
            for i in 0..n_elem {
                dot += spec.gas_stoich[j][i] * pi[i];
            }
            let e_j = if is_uv { gas_props[j].u_rt } else { gas_props[j].h_rt };
            let d = -mu_g[j] + dot + dln_n + e_j * dln_t;
            dln_nj[j] = d;

            let ref_ln = ln_b_ref[j].min(st.ln_n);
            let rel = st.ln_nj[j] - ref_ln;
            if rel > -base_size {
                if d.abs() > max_major {
                    max_major = d.abs();
                }
            } else {
                let diff = d - dln_n;
                if diff > 0.0 {
                    let num = -rel - 9.2103404;
                    if num > 0.0 {
                        let cand = num / diff;
                        if cand < lam2 {
                            lam2 = cand;
                        }
                    }
                }
            }
        }

        let lam1 = if max_major > 0.0 { 2.0 / max_major } else { 1.0 };
        let mut lam = 1.0_f64.min(lam1).min(lam2);
        let mut hit_t_bound = false;
        if var_t && dln_t != 0.0 {
            let ln_t_cur = libm::log(st.t_k);
            let t_new = libm::exp(ln_t_cur + lam * dln_t);
            if t_new < 50.0 {
                lam = ((libm::log(50.0) - ln_t_cur) / dln_t).clamp(1e-6, lam);
                hit_t_bound = st.t_k <= 55.0 && dln_t < -1e-3;
            } else if t_new > 25000.0 {
                lam = ((libm::log(25000.0) - ln_t_cur) / dln_t).clamp(1e-6, lam);
                hit_t_bound = st.t_k >= 24000.0 && dln_t > 1e-3;
            }
        }
        if hit_t_bound {
            return Err(format!(
                "equilibrium temperature driven outside the valid NASA-9 model domain [200, 6000] K (last T={:.2} K)",
                st.t_k
            ));
        }
        if !lam.is_finite() || lam <= 0.0 {
            lam = 1e-4;
        }

        for j in 0..n_g {
            st.ln_nj[j] = (st.ln_nj[j] + lam * dln_nj[j]).clamp(-300.0, 50.0);
        }
        for c in 0..n_c {
            st.cond_n[c] += lam * d_cond[c];
        }
        if !is_uv {
            st.ln_n = (st.ln_n + lam * dln_n).clamp(-80.0, 30.0);
        }
        if var_t {
            st.t_k = libm::exp(libm::log(st.t_k) + lam * dln_t);
        }
        st.pi.copy_from_slice(pi);

        if n_c > 0 && !is_uv && st.ln_n < -32.2 && dln_n < 0.0 {
            return Err("complete condensation: no significant gas phase remains; ideal-gas EOS is not applicable".to_string());
        }

        // Convergence checks (RP-1311 Eqs. 3.5-3.6, tightened for 10+ digit precision and
        // per-element relative conservation across both major and trace elements)
        let n_scale = (sum_nj + st.cond_n.iter().map(|v| v.abs()).sum::<f64>()).max(1e-15);
        let max_gas_chg = (0..n_g)
            .map(|j| nj[j] * dln_nj[j].abs() / b_ref[j].min(n_scale).max(1e-30))
            .fold(0.0_f64, f64::max);
        let max_cond_chg = d_cond
            .iter()
            .map(|v| v.abs() / n_scale)
            .fold(0.0_f64, f64::max);
        let n_chg = n_cur * dln_n.abs() / n_scale;
        let max_rel_b_err = (0..n_elem)
            .map(|k| (spec.b0[k] - b_cur[k]).abs() / spec.b0[k].max(1e-30))
            .fold(0.0_f64, f64::max);
        let pi_chg = (0..n_elem)
            .map(|i| (pi[i] - prev_pi[i]).abs() / pi[i].abs().max(1.0))
            .fold(0.0_f64, f64::max);
        prev_pi.copy_from_slice(pi);

        let tol = if stage2 { 1e-10 } else { 1e-7 };
        let converged = lam >= 0.999999
            && max_gas_chg < tol
            && max_cond_chg < tol
            && n_chg < tol
            && max_rel_b_err <= tol
            && (!var_t || dln_t.abs() < tol)
            && (!stage2 || pi_chg < 1e-7);

        if converged {
            if !stage2 {
                stage2 = true;
                tsize = target_size;
                continue;
            }
            return Ok(());
        }
    }

    Err(format!(
        "Newton-Raphson equilibrium did not converge within {} iterations (last T={:.2} K)",
        spec.max_iterations, st.t_k
    ))
}
