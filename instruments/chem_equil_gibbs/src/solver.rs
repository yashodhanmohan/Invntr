//! Outer chemical equilibrium driver implementing NASA RP-1311 Sec. 3.4-3.6
//! condensed-phase inclusion/removal, polymorph range switching, and property assembly.

use std::collections::{BTreeMap, HashMap};

use crate::derivatives::compute_derivatives;
use crate::linalg::is_stoich_independent;
use crate::model::{EquilRequest, EquilResult};
use crate::newton::{run_inner_newton, EquilMode, InnerSpec, NewtonState, R_PRIME};
use crate::thermo::{Catalog, Species, ThermoProps, R_MOL};

fn cond_in_range(sp: &Species, t_k: f64, all_cond: &[&Species]) -> bool {
    let Some((tl, th)) = sp.t_bounds() else {
        return false;
    };
    if t_k >= tl - 1e-6 && t_k <= th + 1e-6 {
        return true;
    }
    // Allow standard ambient 298.15 K for lowest-temperature condensed species fitted from 300 K (e.g. C(gr))
    if tl >= 298.15 && tl <= 300.001 && t_k >= 298.0 && t_k < tl {
        let key = sp.formula_key();
        let has_lower = all_cond.iter().any(|other| {
            other.name != sp.name
                && other.formula_key() == key
                && other.t_bounds().is_some_and(|(_, oh)| (oh - tl).abs() < 1.0)
        });
        if !has_lower {
            return true;
        }
    }
    false
}

fn build_stoich(sp: &Species, elem_idx: &HashMap<String, usize>, n_elem: usize) -> Vec<f64> {
    let mut row = vec![0.0_f64; n_elem];
    for (el, cnt) in &sp.formula {
        if let Some(&k) = elem_idx.get(el) {
            row[k] = *cnt;
        }
    }
    row
}

/// Solve a multicomponent chemical equilibrium problem (`tp`, `hp`, or `uv`).
pub fn solve_equilibrium(catalog: &Catalog, req: &EquilRequest) -> Result<EquilResult, String> {
    if req.reactants.is_empty() {
        return Err("at least one reactant must be specified".to_string());
    }

    let mut warnings: Vec<String> = Vec::new();
    let mut elem_kmol: BTreeMap<String, f64> = BTreeMap::new();
    let mut total_mass_kg = 0.0_f64;
    let mut total_h_kj = 0.0_f64;
    let mut total_u_kj = 0.0_f64;

    for r in &req.reactants {
        let sp = catalog
            .find(&r.species)
            .ok_or_else(|| format!("unknown reactant species '{}'", r.species))?;
        let (kmol, mass_kg) = match (r.moles, r.mass) {
            (Some(mol), None) if mol > 0.0 && mol.is_finite() => {
                let km = mol / 1000.0;
                (km, km * sp.molar_mass)
            }
            (None, Some(m)) if m > 0.0 && m.is_finite() => (m / sp.molar_mass, m),
            (Some(_), Some(_)) => {
                return Err(format!(
                    "reactant '{}' must specify either 'moles' or 'mass', not both",
                    r.species
                ));
            }
            _ => {
                return Err(format!(
                    "reactant '{}' must specify a positive finite 'moles' or 'mass'",
                    r.species
                ));
            }
        };
        total_mass_kg += mass_kg;
        for (el, cnt) in &sp.formula {
            *elem_kmol.entry(el.clone()).or_insert(0.0) += kmol * cnt;
        }

        if req.mode == EquilMode::Hp && req.assigned_enthalpy_kj_kg.is_none() {
            let h_j = if let Some(hm) = r.enthalpy_molar {
                hm
            } else {
                let (h, w) = sp.reactant_enthalpy_j_per_mol(r.temperature)?;
                if let Some(msg) = w {
                    warnings.push(msg);
                }
                h
            };
            total_h_kj += kmol * h_j;
        }
        if req.mode == EquilMode::Uv && req.assigned_internal_energy_kj_kg.is_none() {
            let u_j = if let Some(hm) = r.enthalpy_molar {
                if sp.is_gas() {
                    let t = r.temperature.unwrap_or(298.15);
                    hm - R_MOL * t
                } else {
                    hm
                }
            } else {
                let (u, w) = sp.reactant_internal_energy_j_per_mol(r.temperature)?;
                if let Some(msg) = w {
                    warnings.push(msg);
                }
                u
            };
            total_u_kj += kmol * u_j;
        }
    }

    if total_mass_kg <= 0.0 {
        return Err("total reactant mass must be positive".to_string());
    }

    let elements: Vec<String> = elem_kmol.keys().cloned().collect();
    let n_elem = elements.len();
    let elem_idx: HashMap<String, usize> = elements
        .iter()
        .enumerate()
        .map(|(i, e)| (e.clone(), i))
        .collect();
    let b0: Vec<f64> = elements.iter().map(|e| elem_kmol[e] / total_mass_kg).collect();

    let (gas_species, cand_cond) = catalog.select_products(
        &elements,
        req.include_condensed,
        req.product_species.as_deref(),
        req.omit_species.as_deref(),
    )?;

    if gas_species.is_empty() {
        return Err("no gaseous product species available for the reactant elements".to_string());
    }

    let gas_stoich: Vec<Vec<f64>> = gas_species
        .iter()
        .map(|sp| build_stoich(sp, &elem_idx, n_elem))
        .collect();
    let cand_stoich: Vec<Vec<f64>> = cand_cond
        .iter()
        .map(|sp| build_stoich(sp, &elem_idx, n_elem))
        .collect();

    // Verify every element appears in at least one product species
    for (k, el) in elements.iter().enumerate() {
        let covered = gas_stoich.iter().any(|r| r[k] > 0.0) || cand_stoich.iter().any(|r| r[k] > 0.0);
        if !covered {
            return Err(format!(
                "element '{}' is not present in any permitted product species",
                el
            ));
        }
    }

    let p_bar = match req.mode {
        EquilMode::Tp | EquilMode::Hp => req
            .pressure_bar
            .ok_or_else(|| "pressure is required for tp and hp modes".to_string())?,
        EquilMode::Uv => 1.0,
    };
    let rho_kg_m3 = match req.mode {
        EquilMode::Uv => req
            .density_kg_m3
            .ok_or_else(|| "density is required for uv mode".to_string())?,
        _ => 1.0,
    };
    let h0_over_r = match req.mode {
        EquilMode::Hp => {
            let h0 = req
                .assigned_enthalpy_kj_kg
                .unwrap_or(total_h_kj / total_mass_kg);
            h0 / R_MOL
        }
        _ => 0.0,
    };
    let u0_over_r = match req.mode {
        EquilMode::Uv => {
            let u0 = req
                .assigned_internal_energy_kj_kg
                .unwrap_or(total_u_kj / total_mass_kg);
            u0 / R_MOL
        }
        _ => 0.0,
    };

    let t_init = match req.mode {
        EquilMode::Tp => req
            .temperature_k
            .ok_or_else(|| "temperature is required for tp mode".to_string())?,
        EquilMode::Hp | EquilMode::Uv => 3800.0,
    };

    let n_g = gas_species.len();
    let init_ln_nj: Vec<f64> = (0..n_g)
        .map(|j| {
            let mut lim = f64::INFINITY;
            for k in 0..n_elem {
                let akj = gas_stoich[j][k];
                if akj > 0.0 {
                    let cand = b0[k] / akj;
                    if cand < lim {
                        lim = cand;
                    }
                }
            }
            let nj0 = (0.1 / n_g as f64).min(0.1 * lim).max(1e-300);
            libm::log(nj0)
        })
        .collect();
    let mut state = NewtonState {
        t_k: t_init,
        ln_n: libm::log(0.1),
        ln_nj: init_ln_nj.clone(),
        cond_n: Vec::new(),
        pi: vec![0.0; n_elem],
        iterations: 0,
    };

    let mut active_cond_idx: Vec<usize> = Vec::new();
    let mut removed_count: HashMap<usize, usize> = HashMap::new();
    let mut evaporated_names: Vec<String> = Vec::new();

    for _phase_pass in 0..30 {
        let active_cond: Vec<&Species> = active_cond_idx.iter().map(|&i| cand_cond[i]).collect();
        let active_stoich: Vec<Vec<f64>> =
            active_cond_idx.iter().map(|&i| cand_stoich[i].clone()).collect();

        let inner = InnerSpec {
            mode: req.mode,
            b0: &b0,
            gas_species: &gas_species,
            gas_stoich: &gas_stoich,
            active_cond: &active_cond,
            cond_stoich: &active_stoich,
            p_bar,
            rho_kg_m3,
            h0_over_r,
            u0_over_r,
            max_iterations: req.max_iterations,
        };

        if let Err(err) = run_inner_newton(&inner, &mut state) {
            // Single restart from lower T for hp/uv cold mixtures
            if req.mode != EquilMode::Tp && state.iterations <= req.max_iterations + 5 && active_cond_idx.is_empty() {
                state.t_k = 1500.0;
                state.ln_n = libm::log(0.1);
                state.ln_nj = init_ln_nj.clone();
                state.pi.fill(0.0);
                run_inner_newton(&inner, &mut state)?;
            } else {
                return Err(err);
            }
        }

        // 1. Remove condensed species with negative moles (RP-1311 Sec. 3.4)
        if let Some((pos, _)) = state
            .cond_n
            .iter()
            .enumerate()
            .filter(|(_, &nc)| nc < -1e-14)
            .min_by(|a, b| a.1.total_cmp(b.1))
        {
            let idx = active_cond_idx.remove(pos);
            state.cond_n.remove(pos);
            *removed_count.entry(idx).or_insert(0) += 1;
            evaporated_names.push(cand_cond[idx].name.clone());
            continue;
        }

        // 2. Check temperature range of active condensed species in variable-T modes
        if req.mode != EquilMode::Tp {
            let mut switched = false;
            for pos in 0..active_cond_idx.len() {
                let idx = active_cond_idx[pos];
                let sp = cand_cond[idx];
                if !cond_in_range(sp, state.t_k, &cand_cond) {
                    let key = sp.formula_key();
                    if let Some((new_idx, _)) = cand_cond
                        .iter()
                        .enumerate()
                        .find(|&(j, o)| j != idx && o.formula_key() == key && cond_in_range(o, state.t_k, &cand_cond))
                    {
                        active_cond_idx[pos] = new_idx;
                    } else {
                        active_cond_idx.remove(pos);
                        state.cond_n.remove(pos);
                        *removed_count.entry(idx).or_insert(0) += 1;
                    }
                    switched = true;
                    break;
                }
            }
            if switched {
                continue;
            }
        }

        // 3. Test inactive condensed species for Gibbs reduction: dG/dn_c < 0 (RP-1311 Eq. 3.7)
        if req.include_condensed && !cand_cond.is_empty() {
            let mut best: Option<(usize, f64)> = None;
            for (idx, sp) in cand_cond.iter().enumerate() {
                if active_cond_idx.contains(&idx) || removed_count.get(&idx).copied().unwrap_or(0) >= 2 {
                    continue;
                }
                if !cond_in_range(sp, state.t_k, &cand_cond) {
                    continue;
                }
                if !is_stoich_independent(&active_stoich, &cand_stoich[idx]) {
                    continue;
                }
                let props = sp.standard_props(state.t_k)?;
                let mut pi_dot = 0.0_f64;
                for i in 0..n_elem {
                    pi_dot += cand_stoich[idx][i] * state.pi[i];
                }
                let dg = props.g_rt - pi_dot;
                if dg < -1e-7 && best.is_none_or(|(_, bdg)| dg < bdg) {
                    best = Some((idx, dg));
                }
            }
            if let Some((add_idx, _)) = best {
                active_cond_idx.push(add_idx);
                state.cond_n.push(0.0);
                continue;
            }
        }
        break;
    }

    assemble_result(
        req,
        &b0,
        &gas_species,
        &gas_stoich,
        &cand_cond,
        &cand_stoich,
        &active_cond_idx,
        &state,
        p_bar,
        rho_kg_m3,
        &evaporated_names,
        warnings,
    )
}

#[allow(clippy::too_many_arguments)]
fn assemble_result(
    req: &EquilRequest,
    b0: &[f64],
    gas_species: &[&Species],
    gas_stoich: &[Vec<f64>],
    cand_cond: &[&Species],
    cand_stoich: &[Vec<f64>],
    active_cond_idx: &[usize],
    state: &NewtonState,
    p_bar_in: f64,
    rho_in: f64,
    evaporated_names: &[String],
    mut warnings: Vec<String>,
) -> Result<EquilResult, String> {
    let t_k = state.t_k;
    if !t_k.is_finite() || !(200.0..=6000.0).contains(&t_k) {
        return Err(format!(
            "converged equilibrium temperature ({t_k:.2} K) is outside the valid NASA-9 model domain [200, 6000] K"
        ));
    }
    let n_elem = b0.len();
    let n_g = gas_species.len();

    let mut gas_props: Vec<ThermoProps> = Vec::with_capacity(n_g);
    let mut gas_n = vec![0.0_f64; n_g];
    let mut n_gas = 0.0_f64;

    for j in 0..n_g {
        gas_props.push(gas_species[j].standard_props(t_k)?);
        let v = if state.ln_nj[j] > -250.0 {
            libm::exp(state.ln_nj[j])
        } else {
            0.0
        };
        gas_n[j] = v;
        n_gas += v;
    }

    let n_cond_pre: f64 = active_cond_idx
        .iter()
        .enumerate()
        .map(|(pos, _)| state.cond_n[pos].max(0.0))
        .sum();
    if n_gas <= 1e-14
        || !n_gas.is_finite()
        || (n_cond_pre > 0.0 && n_gas / (n_gas + n_cond_pre) < 1e-12)
    {
        return Err("complete condensation: no significant gas phase remains; ideal-gas EOS is not applicable".to_string());
    }

    let p_bar = match req.mode {
        EquilMode::Uv => rho_in * n_gas * R_PRIME * t_k,
        _ => p_bar_in,
    };
    let density = match req.mode {
        EquilMode::Uv => rho_in,
        _ => p_bar / (n_gas * R_PRIME * t_k),
    };

    let active_stoich: Vec<Vec<f64>> = active_cond_idx.iter().map(|&i| cand_stoich[i].clone()).collect();
    let mut cond_props: Vec<ThermoProps> = Vec::with_capacity(active_cond_idx.len());
    let mut cond_n_clean: Vec<f64> = Vec::with_capacity(active_cond_idx.len());
    let mut n_cond_sum = 0.0_f64;

    for (pos, &idx) in active_cond_idx.iter().enumerate() {
        let sp = cand_cond[idx];
        cond_props.push(sp.standard_props(t_k)?);
        let nc = state.cond_n[pos].max(0.0);
        cond_n_clean.push(nc);
        n_cond_sum += nc;
        if nc > 0.0 {
            warnings.push(format!(
                "Condensed phase '{}' precipitated at {:.2} K ({:.6} mol/kg).",
                sp.name, t_k, nc * 1000.0
            ));
        }
    }
    for name in evaporated_names {
        if !active_cond_idx.iter().any(|&i| cand_cond[i].name == *name) {
            warnings.push(format!(
                "Candidate condensed phase '{}' evaporated during iteration and was removed.",
                name
            ));
        }
    }

    let mut h_rt_sum = 0.0_f64;
    let mut u_rt_sum = 0.0_f64;
    let mut s_r_sum = 0.0_f64;
    let mut b_actual = vec![0.0_f64; n_elem];
    let mut gas_mole_fractions = BTreeMap::new();
    let mut gas_moles = BTreeMap::new();
    let mut clipped_count = 0usize;
    let mut extrap_species: Vec<String> = Vec::new();

    for j in 0..n_g {
        let nj = gas_n[j];
        if nj <= 0.0 {
            continue;
        }
        let yj = nj / n_gas;
        let pr = gas_props[j];
        h_rt_sum += nj * pr.h_rt;
        u_rt_sum += nj * pr.u_rt;
        s_r_sum += nj * (pr.s_r - libm::log(yj) - libm::log(p_bar));
        for k in 0..n_elem {
            b_actual[k] += gas_stoich[j][k] * nj;
        }
        if yj >= req.trace_threshold {
            gas_mole_fractions.insert(gas_species[j].name.clone(), yj);
            gas_moles.insert(gas_species[j].name.clone(), nj * 1000.0);
        } else if yj > 1e-30 {
            clipped_count += 1;
        }
        if pr.extrapolated && yj > 1e-6 {
            extrap_species.push(gas_species[j].name.clone());
        }
    }

    let mut condensed_moles = BTreeMap::new();
    for (pos, &idx) in active_cond_idx.iter().enumerate() {
        let nc = cond_n_clean[pos];
        let pr = cond_props[pos];
        h_rt_sum += nc * pr.h_rt;
        u_rt_sum += nc * pr.u_rt;
        s_r_sum += nc * pr.s_r;
        for k in 0..n_elem {
            b_actual[k] += cand_stoich[idx][k] * nc;
        }
        if nc > 0.0 {
            condensed_moles.insert(cand_cond[idx].name.clone(), nc * 1000.0);
            if pr.extrapolated {
                extrap_species.push(cand_cond[idx].name.clone());
            }
        }
    }

    if t_k > 3500.0 {
        warnings.push(format!(
            "Equilibrium temperature ({t_k:.2} K) exceeds 3500 K; neutral-species model omits thermal ionization and free electrons."
        ));
    }
    if !extrap_species.is_empty() {
        warnings.push(format!(
            "NASA-9 polynomial extrapolated at {:.2} K for: {}.",
            t_k,
            extrap_species.join(", ")
        ));
    }
    if req.trace_threshold > 1e-8 && clipped_count > 0 {
        warnings.push(format!(
            "{} minor gas species below trace_threshold ({:.2e}) were omitted from gas_mole_fractions.",
            clipped_count, req.trace_threshold
        ));
    }

    let element_balance_max_residual = (0..n_elem)
        .map(|k| (b_actual[k] - b0[k]).abs() / b0[k].max(1e-30))
        .fold(0.0_f64, f64::max);

    if element_balance_max_residual > 1e-9 {
        warnings.push(format!(
            "Maximum relative element-balance residual ({element_balance_max_residual:.3e}) exceeds 1e-9."
        ));
    }

    let deriv = compute_derivatives(
        n_elem,
        gas_stoich,
        &gas_n,
        &gas_props,
        &active_stoich,
        &cond_n_clean,
        &cond_props,
        n_gas,
        t_k,
    )?;

    let h = h_rt_sum * R_MOL * t_k;
    let u = u_rt_sum * R_MOL * t_k;
    let s = s_r_sum * R_MOL;
    let g = h - t_k * s;

    Ok(EquilResult {
        temperature: t_k,
        pressure: p_bar,
        molar_mass: 1.0 / n_gas,
        molar_mass_total: 1.0 / (n_gas + n_cond_sum),
        density,
        h,
        u,
        s,
        g,
        cp_frozen: deriv.cp_frozen,
        cp_eq: deriv.cp_eq,
        cv_eq: deriv.cv_eq,
        dlnv_dlnt_p: deriv.dlnv_dlnt_p,
        dlnv_dlnp_t: deriv.dlnv_dlnp_t,
        gamma_s: deriv.gamma_s,
        sonic_velocity: deriv.sonic_velocity,
        gas_mole_fractions,
        gas_moles,
        condensed_moles,
        element_balance_max_residual,
        iterations: state.iterations,
        warnings,
    })
}
