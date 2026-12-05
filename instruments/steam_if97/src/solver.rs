//! Region routing, domain validation, and numerical inversions for IAPWS-IF97.

use crate::constants::*;
use crate::regions::{
    b23_p_from_t, b23_t_from_p, region1, region2, region2_metastable, region3,
    region3_with_partials, region4_psat, region4_tsat, region5, StateProps,
};
use serde_json::{json, Map, Value};

#[derive(Debug, Clone)]
pub struct SolverError {
    pub error: String,
    pub hint: Option<String>,
}

impl SolverError {
    fn new(error: impl Into<String>) -> Self {
        Self {
            error: error.into(),
            hint: None,
        }
    }

    fn with_hint(error: impl Into<String>, hint: impl Into<String>) -> Self {
        Self {
            error: error.into(),
            hint: Some(hint.into()),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum R3Branch {
    Liquid,
    Vapor,
    Supercritical,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum IsobarVar {
    Enthalpy,
    Entropy,
}

impl IsobarVar {
    fn pick(self, s: &StateProps) -> f64 {
        match self {
            IsobarVar::Enthalpy => s.h_kj_per_kg,
            IsobarVar::Entropy => s.s_kj_per_kg_k,
        }
    }

    fn deriv_t(self, s: &StateProps) -> Option<f64> {
        match self {
            IsobarVar::Enthalpy => s.cp_kj_per_kg_k,
            IsobarVar::Entropy => s.cp_kj_per_kg_k.map(|cp| cp / s.t_k),
        }
    }

    fn input_name(self) -> &'static str {
        match self {
            IsobarVar::Enthalpy => "h_kJ_per_kg",
            IsobarVar::Entropy => "s_kJ_per_kg_K",
        }
    }

    fn unit(self) -> &'static str {
        match self {
            IsobarVar::Enthalpy => "kJ/kg",
            IsobarVar::Entropy => "kJ/(kg K)",
        }
    }
}

fn req_num(inputs: &Map<String, Value>, key: &str) -> Result<f64, SolverError> {
    let v = inputs
        .get(key)
        .and_then(|x| x.as_f64())
        .ok_or_else(|| SolverError::new(format!("missing required input '{key}' for this mode")))?;
    if !v.is_finite() {
        return Err(SolverError::new(format!("input '{key}' must be finite")));
    }
    Ok(v)
}

fn opt_num(inputs: &Map<String, Value>, key: &str) -> Result<Option<f64>, SolverError> {
    match inputs.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => {
            let x = v
                .as_f64()
                .ok_or_else(|| SolverError::new(format!("input '{key}' must be a number")))?;
            if !x.is_finite() {
                return Err(SolverError::new(format!("input '{key}' must be finite")));
            }
            Ok(Some(x))
        }
    }
}

fn opt_bool(inputs: &Map<String, Value>, key: &str, default: bool) -> Result<bool, SolverError> {
    match inputs.get(key) {
        None | Some(Value::Null) => Ok(default),
        Some(v) => v
            .as_bool()
            .ok_or_else(|| SolverError::new(format!("input '{key}' must be a boolean"))),
    }
}

/// Evaluate Region 3 density rho(p, T) on the requested thermodynamic branch,
/// strictly avoiding the subcritical spinodal loop where (dp/drho)_T < 0.
pub fn region3_rho_from_pt(
    p_target_mpa: f64,
    t_k: f64,
    branch: R3Branch,
) -> Result<StateProps, SolverError> {
    if (t_k - T_CRIT).abs() <= 1e-12 && (p_target_mpa - P_CRIT).abs() <= 1e-11 {
        return Ok(region3(RHO_CRIT, T_CRIT));
    }

    // Build a dense non-uniform grid on [5, 820] kg/m^3 with 1 kg/m^3 resolution around rho_c.
    // Staying <= 820 avoids the unphysical polynomial downturn beyond ~850 kg/m^3 (> 140 MPa).
    let mut grid = Vec::with_capacity(380);
    for k in (5..200).step_by(5) {
        grid.push(k as f64);
    }
    for k in 200..=450 {
        grid.push(k as f64);
    }
    for k in (455..=820).step_by(5) {
        grid.push(k as f64);
    }

    let (mut lo, mut hi) = match branch {
        R3Branch::Supercritical => {
            let mut found = None;
            let mut prev = region3(grid[0], t_k);
            for &r in &grid[1..] {
                let cur = region3(r, t_k);
                if prev.p_mpa <= p_target_mpa && p_target_mpa <= cur.p_mpa {
                    found = Some((prev.rho_kg_m3, cur.rho_kg_m3));
                    break;
                }
                prev = cur;
            }
            found.ok_or_else(|| {
                SolverError::new(format!(
                    "Region 3 supercritical density solver could not bracket p_MPa = {p_target_mpa} MPa at T_K = {t_k} K"
                ))
            })?
        }
        R3Branch::Liquid => {
            // Find the rightmost unstable point (dp/drho <= 0) inside the subcritical dome
            // (<= 650 kg/m^3), refine the liquid spinodal, then walk upward on dp/drho > 0.
            let mut spin_idx = None;
            for idx in (0..grid.len() - 1).rev() {
                if grid[idx] > 650.0 {
                    continue;
                }
                if region3(grid[idx], t_k).dp_drho_mpa <= 0.0 {
                    spin_idx = Some(idx);
                    break;
                }
            }
            let (start_idx, mut prev) = if let Some(idx) = spin_idx {
                let spin = bisect_spinodal(grid[idx], grid[idx + 1], t_k, true);
                (idx + 1, region3(spin, t_k))
            } else {
                // Ultra-close to T_c where discrete grid misses tiny dp/drho <= 0 pocket.
                let idx = grid.partition_point(|&r| r < RHO_CRIT);
                (idx + 1, region3(grid[idx], t_k))
            };

            let mut bracket = None;
            for &r in &grid[start_idx..] {
                let cur = region3(r, t_k);
                if cur.dp_drho_mpa <= 0.0 {
                    break;
                }
                if prev.p_mpa <= p_target_mpa && p_target_mpa <= cur.p_mpa {
                    bracket = Some((prev.rho_kg_m3, cur.rho_kg_m3));
                    break;
                }
                prev = cur;
            }
            bracket.ok_or_else(|| {
                SolverError::new(format!(
                    "Region 3 liquid branch could not bracket p_MPa = {p_target_mpa} MPa at T_K = {t_k} K"
                ))
            })?
        }
        R3Branch::Vapor => {
            // Walk upward from rho_min = 5 while (dp/drho)_T > 0 until the vapor spinodal.
            let mut idx = 0;
            let mut lo_st = region3(grid[0], t_k);
            let mut bracket = None;
            while idx + 1 < grid.len() {
                idx += 1;
                let hi_st = region3(grid[idx], t_k);
                if hi_st.dp_drho_mpa <= 0.0 {
                    let spin = bisect_spinodal(grid[idx - 1], grid[idx], t_k, false);
                    let spin_st = region3(spin, t_k);
                    if lo_st.p_mpa <= p_target_mpa && p_target_mpa <= spin_st.p_mpa {
                        bracket = Some((lo_st.rho_kg_m3, spin));
                    }
                    break;
                }
                if lo_st.p_mpa <= p_target_mpa && p_target_mpa <= hi_st.p_mpa {
                    bracket = Some((lo_st.rho_kg_m3, hi_st.rho_kg_m3));
                    break;
                }
                lo_st = hi_st;
            }
            bracket.ok_or_else(|| {
                SolverError::new(format!(
                    "Region 3 vapor branch could not bracket p_MPa = {p_target_mpa} MPa at T_K = {t_k} K"
                ))
            })?
        }
    };

    // Safeguarded Newton-Raphson inside [lo, hi].
    let mut rho = 0.5 * (lo + hi);
    let mut best = region3(rho, t_k);
    let mut stall_count = 0u32;
    let mut prev_err = (best.p_mpa - p_target_mpa).abs();

    for iter in 0..80 {
        let f = best.p_mpa - p_target_mpa;
        if f.abs() <= 1e-13 * p_target_mpa.max(1.0) || (hi - lo) <= 1e-13 * rho.max(1.0) {
            return Ok(best);
        }
        if f < 0.0 {
            lo = rho;
        } else {
            hi = rho;
        }

        let mut next_rho = if best.dp_drho_mpa > 1e-14 && stall_count < 2 && iter % 15 != 14 {
            rho - f / best.dp_drho_mpa
        } else {
            0.5 * (lo + hi)
        };
        if !(next_rho > lo && next_rho < hi) {
            next_rho = 0.5 * (lo + hi);
        }

        rho = next_rho;
        best = region3(rho, t_k);
        let err = (best.p_mpa - p_target_mpa).abs();
        if err > 0.5 * prev_err {
            stall_count += 1;
        } else {
            stall_count = 0;
        }
        prev_err = err;
    }

    Ok(best)
}

/// Find spinodal endpoint where dp/drho = 0 inside [a, b].
/// If `rising_right` is true, dp/drho <= 0 at `a` and > 0 at `b` (liquid spinodal).
/// Otherwise dp/drho > 0 at `a` and <= 0 at `b` (vapor spinodal).
fn bisect_spinodal(mut a: f64, mut b: f64, t_k: f64, rising_right: bool) -> f64 {
    for _ in 0..50 {
        let mid = 0.5 * (a + b);
        let dp = region3(mid, t_k).dp_drho_mpa;
        if rising_right {
            if dp > 0.0 {
                b = mid;
            } else {
                a = mid;
            }
        } else if dp > 0.0 {
            a = mid;
        } else {
            b = mid;
        }
    }
    if rising_right {
        b
    } else {
        a
    }
}

/// Compute saturated liquid and saturated vapor states at temperature T_K in [273.15, 647.096].
fn saturation_states_at_t(t_k: f64, p_sat_mpa: f64) -> Result<(StateProps, StateProps), SolverError> {
    if t_k <= T_B13 {
        Ok((region1(p_sat_mpa, t_k), region2(p_sat_mpa, t_k)))
    } else if t_k < T_CRIT {
        let liq = region3_rho_from_pt(p_sat_mpa, t_k, R3Branch::Liquid)?;
        let vap = region3_rho_from_pt(p_sat_mpa, t_k, R3Branch::Vapor)?;
        Ok((liq, vap))
    } else {
        let crit = region3(RHO_CRIT, T_CRIT);
        Ok((crit.clone(), crit))
    }
}

fn add_near_critical_warning(p_mpa: f64, t_k: f64, warnings: &mut Vec<String>) {
    if (t_k - T_CRIT).abs() < 1.0 && (p_mpa - P_CRIT).abs() < 0.5 {
        warnings.push(
            "state is within 1 K and 0.5 MPa of the critical point (647.096 K, 22.064 MPa), where cp, kappa_T, alpha_p, and w vary rapidly and IAPWS-IF97 uncertainties increase sharply (Section 12)"
                .into(),
        );
    }
}

fn add_region_warnings(region: u8, p_mpa: f64, t_k: f64, warnings: &mut Vec<String>) {
    if region == 1 && t_k < T_TRIPLE {
        warnings.push(
            "temperature T_K is between 273.15 K and 273.16 K: below the melting line of ice Ih at low pressure this corresponds to metastable subcooled liquid (IAPWS R7-97(2012) Section 5.1)"
                .into(),
        );
    }
    if region == 5 {
        warnings.push(
            "Region 5 (1073.15 K < T_K <= 2273.15 K) applies only to pure undissociated water; thermal dissociation at very high temperature and low pressure is not included (IAPWS R7-97(2012) Section 9)"
                .into(),
        );
    }
    add_near_critical_warning(p_mpa, t_k, warnings);
}

fn base_map(mode: &str, region: u8, phase: &str, p_mpa: f64, t_k: f64) -> Map<String, Value> {
    let mut m = Map::new();
    m.insert("mode".into(), json!(mode));
    m.insert("region".into(), json!(region));
    m.insert("phase".into(), json!(phase));
    m.insert("p_MPa".into(), json!(p_mpa));
    m.insert("p_Pa".into(), json!(p_mpa * 1e6));
    m.insert("T_K".into(), json!(t_k));
    m
}

fn insert_single_phase_props(m: &mut Map<String, Value>, st: &StateProps) {
    m.insert("rho_kg_m3".into(), json!(st.rho_kg_m3));
    m.insert("v_m3_per_kg".into(), json!(st.v_m3_per_kg));
    m.insert("h_kJ_per_kg".into(), json!(st.h_kj_per_kg));
    m.insert("u_kJ_per_kg".into(), json!(st.u_kj_per_kg));
    m.insert("s_kJ_per_kg_K".into(), json!(st.s_kj_per_kg_k));
    m.insert("g_kJ_per_kg".into(), json!(st.g_kj_per_kg));
    m.insert("f_kJ_per_kg".into(), json!(st.f_kj_per_kg));
    m.insert("cp_kJ_per_kg_K".into(), json!(st.cp_kj_per_kg_k));
    m.insert("cv_kJ_per_kg_K".into(), json!(st.cv_kj_per_kg_k));
    m.insert("w_m_per_s".into(), json!(st.w_m_per_s));
    m.insert("kappa_T_per_MPa".into(), json!(st.kappa_t_per_mpa));
    m.insert("alpha_p_per_K".into(), json!(st.alpha_p_per_k));
    m.insert("mu_JT_K_per_MPa".into(), json!(st.mu_jt_k_per_mpa));
    m.insert("Z".into(), json!(st.z));
}

fn insert_null_sat_fields(m: &mut Map<String, Value>, t_k: f64, p_mpa: f64) {
    let p_sat_min = region4_psat(T_MIN);
    let p_sat = if (T_MIN..=T_CRIT).contains(&t_k) {
        Some(region4_psat(t_k))
    } else {
        None
    };
    let t_sat = if (p_sat_min..=P_CRIT).contains(&p_mpa) {
        Some(region4_tsat(p_mpa))
    } else {
        None
    };
    let p_b23 = if (T_B13..=T_B23_MAX).contains(&t_k) {
        Some(b23_p_from_t(t_k))
    } else {
        None
    };
    m.insert("quality".into(), Value::Null);
    m.insert("p_sat_MPa".into(), json!(p_sat));
    m.insert("T_sat_K".into(), json!(t_sat));
    m.insert("p_B23_MPa".into(), json!(p_b23));
    for key in [
        "v_liquid_m3_per_kg",
        "v_vapor_m3_per_kg",
        "rho_liquid_kg_m3",
        "rho_vapor_kg_m3",
        "h_liquid_kJ_per_kg",
        "h_vapor_kJ_per_kg",
        "h_fg_kJ_per_kg",
        "u_liquid_kJ_per_kg",
        "u_vapor_kJ_per_kg",
        "s_liquid_kJ_per_kg_K",
        "s_vapor_kJ_per_kg_K",
        "s_fg_kJ_per_kg_K",
        "equilibrium_moisture",
    ] {
        m.insert(key.into(), Value::Null);
    }
}

fn finalize(mut m: Map<String, Value>, warnings: Vec<String>) -> Value {
    m.insert("warnings".into(), json!(warnings));
    m.insert("all_ok".into(), json!(true));
    Value::Object(m)
}

fn single_phase_result(
    mode: &str,
    region: u8,
    phase: &str,
    st: &StateProps,
    eq_moisture: Option<f64>,
    mut warnings: Vec<String>,
) -> Value {
    add_region_warnings(region, st.p_mpa, st.t_k, &mut warnings);
    let mut m = base_map(mode, region, phase, st.p_mpa, st.t_k);
    insert_single_phase_props(&mut m, st);
    insert_null_sat_fields(&mut m, st.t_k, st.p_mpa);
    if let Some(y) = eq_moisture {
        m.insert("equilibrium_moisture".into(), json!(y));
    }
    finalize(m, warnings)
}

fn two_phase_result(
    mode: &str,
    p_sat_mpa: f64,
    t_sat_k: f64,
    liq: &StateProps,
    vap: &StateProps,
    quality: Option<f64>,
    mut warnings: Vec<String>,
) -> Value {
    let at_crit = (t_sat_k - T_CRIT).abs() <= 1e-9;
    let phase = if at_crit {
        "critical_point"
    } else {
        match quality {
            Some(x) if x == 0.0 => "saturated_liquid",
            Some(x) if x == 1.0 => "saturated_vapor",
            _ => "two_phase",
        }
    };
    add_near_critical_warning(p_sat_mpa, t_sat_k, &mut warnings);

    let mut m = base_map(mode, 4, phase, p_sat_mpa, t_sat_k);

    if at_crit {
        insert_single_phase_props(&mut m, liq);
        m.insert("quality".into(), json!(quality));
    } else if let Some(x) = quality {
        let v = (1.0 - x) * liq.v_m3_per_kg + x * vap.v_m3_per_kg;
        let rho = 1.0 / v;
        let h = (1.0 - x) * liq.h_kj_per_kg + x * vap.h_kj_per_kg;
        let u = (1.0 - x) * liq.u_kj_per_kg + x * vap.u_kj_per_kg;
        let s = (1.0 - x) * liq.s_kj_per_kg_k + x * vap.s_kj_per_kg_k;
        let g = (1.0 - x) * liq.g_kj_per_kg + x * vap.g_kj_per_kg;
        let f = u - t_sat_k * s;
        let z = (1000.0 * p_sat_mpa * v) / (R_KJ * t_sat_k);

        m.insert("rho_kg_m3".into(), json!(rho));
        m.insert("v_m3_per_kg".into(), json!(v));
        m.insert("h_kJ_per_kg".into(), json!(h));
        m.insert("u_kJ_per_kg".into(), json!(u));
        m.insert("s_kJ_per_kg_K".into(), json!(s));
        m.insert("g_kJ_per_kg".into(), json!(g));
        m.insert("f_kJ_per_kg".into(), json!(f));
        m.insert("Z".into(), json!(z));
        m.insert("quality".into(), json!(x));

        let deriv_src = if x == 0.0 {
            Some(liq)
        } else if x == 1.0 {
            Some(vap)
        } else {
            None
        };
        if let Some(src) = deriv_src {
            m.insert("cp_kJ_per_kg_K".into(), json!(src.cp_kj_per_kg_k));
            m.insert("cv_kJ_per_kg_K".into(), json!(src.cv_kj_per_kg_k));
            m.insert("w_m_per_s".into(), json!(src.w_m_per_s));
            m.insert("kappa_T_per_MPa".into(), json!(src.kappa_t_per_mpa));
            m.insert("alpha_p_per_K".into(), json!(src.alpha_p_per_k));
            m.insert("mu_JT_K_per_MPa".into(), json!(src.mu_jt_k_per_mpa));
        } else {
            for k in [
                "cp_kJ_per_kg_K",
                "cv_kJ_per_kg_K",
                "w_m_per_s",
                "kappa_T_per_MPa",
                "alpha_p_per_K",
                "mu_JT_K_per_MPa",
            ] {
                m.insert(k.into(), Value::Null);
            }
        }
    } else {
        for k in [
            "rho_kg_m3",
            "v_m3_per_kg",
            "h_kJ_per_kg",
            "u_kJ_per_kg",
            "s_kJ_per_kg_K",
            "g_kJ_per_kg",
            "f_kJ_per_kg",
            "cp_kJ_per_kg_K",
            "cv_kJ_per_kg_K",
            "w_m_per_s",
            "kappa_T_per_MPa",
            "alpha_p_per_K",
            "mu_JT_K_per_MPa",
            "Z",
            "quality",
        ] {
            m.insert(k.into(), Value::Null);
        }
    }

    let p_b23 = if (T_B13..=T_B23_MAX).contains(&t_sat_k) {
        Some(b23_p_from_t(t_sat_k))
    } else {
        None
    };

    m.insert("p_sat_MPa".into(), json!(p_sat_mpa));
    m.insert("T_sat_K".into(), json!(t_sat_k));
    m.insert("p_B23_MPa".into(), json!(p_b23));
    m.insert("v_liquid_m3_per_kg".into(), json!(liq.v_m3_per_kg));
    m.insert("v_vapor_m3_per_kg".into(), json!(vap.v_m3_per_kg));
    m.insert("rho_liquid_kg_m3".into(), json!(liq.rho_kg_m3));
    m.insert("rho_vapor_kg_m3".into(), json!(vap.rho_kg_m3));
    m.insert("h_liquid_kJ_per_kg".into(), json!(liq.h_kj_per_kg));
    m.insert("h_vapor_kJ_per_kg".into(), json!(vap.h_kj_per_kg));
    m.insert(
        "h_fg_kJ_per_kg".into(),
        json!(vap.h_kj_per_kg - liq.h_kj_per_kg),
    );
    m.insert("u_liquid_kJ_per_kg".into(), json!(liq.u_kj_per_kg));
    m.insert("u_vapor_kJ_per_kg".into(), json!(vap.u_kj_per_kg));
    m.insert("s_liquid_kJ_per_kg_K".into(), json!(liq.s_kj_per_kg_k));
    m.insert("s_vapor_kJ_per_kg_K".into(), json!(vap.s_kj_per_kg_k));
    m.insert(
        "s_fg_kJ_per_kg_K".into(),
        json!(vap.s_kj_per_kg_k - liq.s_kj_per_kg_k),
    );
    m.insert("equilibrium_moisture".into(), Value::Null);

    finalize(m, warnings)
}

fn validate_pt_domain(p_mpa: f64, t_k: f64) -> Result<(), SolverError> {
    if !(T_MIN..=T_MAX).contains(&t_k) {
        return Err(SolverError::new(format!(
            "input 'T_K' must be between {T_MIN} K and {T_MAX} K, got {t_k} K"
        )));
    }
    if p_mpa <= 0.0 {
        return Err(SolverError::new(format!(
            "input 'p_MPa' must be strictly greater than 0 MPa, got {p_mpa} MPa"
        )));
    }
    if t_k > T_B25 {
        if p_mpa > P_MAX_5 {
            return Err(SolverError::new(format!(
                "for T_K > {T_B25} K (Region 5), input 'p_MPa' must be at most {P_MAX_5} MPa (IAPWS R7-97(2012) Section 9), got {p_mpa} MPa"
            )));
        }
    } else if p_mpa > P_MAX_123 {
        return Err(SolverError::new(format!(
            "input 'p_MPa' must be at most {P_MAX_123} MPa, got {p_mpa} MPa"
        )));
    }
    Ok(())
}

fn solve_pt(p_mpa: f64, t_k: f64, metastable: bool) -> Result<Value, SolverError> {
    validate_pt_domain(p_mpa, t_k)?;

    if metastable {
        if !(P_TRIPLE_MPA..=P_MAX_META).contains(&p_mpa) {
            return Err(SolverError::new(format!(
                "for metastable=true (Eq. 18), input 'p_MPa' must be between {P_TRIPLE_MPA} MPa and {P_MAX_META} MPa (IAPWS R7-97(2012) Section 6.2), got {p_mpa} MPa"
            )));
        }
        let t_sat = region4_tsat(p_mpa);
        if t_k > t_sat + 1e-9 {
            return Err(SolverError::with_hint(
                format!(
                    "input 'T_K' = {t_k} K is above saturation temperature {t_sat:.6} K at {p_mpa} MPa; not a subcooled metastable vapor"
                ),
                "pass metastable=false for stable superheated steam in Region 2",
            ));
        }
        let st = region2_metastable(p_mpa, t_k);
        let liq = region1(p_mpa, t_sat);
        let vap = region2(p_mpa, t_sat);
        let h_fg = vap.h_kj_per_kg - liq.h_kj_per_kg;
        let y_eq = (vap.h_kj_per_kg - st.h_kj_per_kg) / h_fg;
        if y_eq > Y_MAX_META {
            return Err(SolverError::new(format!(
                "metastable vapor Eq. (18) is valid only up to 5% equilibrium moisture (y_eq <= 0.05); at T_K = {t_k} K and p_MPa = {p_mpa} MPa, y_eq = {:.4} (Section 6.2)",
                y_eq
            )));
        }
        let mut warnings = vec![];
        if (t_k - t_sat).abs() <= 1e-9 {
            warnings.push("state lies on the saturated-vapor line evaluated with Eq. (18)".into());
        }
        return Ok(single_phase_result(
            "pt",
            2,
            "metastable_vapor",
            &st,
            Some(y_eq.max(0.0)),
            warnings,
        ));
    }

    if t_k > T_B25 {
        let st = region5(p_mpa, t_k);
        return Ok(single_phase_result(
            "pt",
            5,
            "superheated_vapor",
            &st,
            None,
            vec![],
        ));
    }

    if t_k <= T_B13 {
        let p_sat = region4_psat(t_k);
        if (p_mpa - p_sat).abs() <= 1e-7 * p_sat {
            return Err(SolverError::with_hint(
                format!(
                    "input (p_MPa = {p_mpa} MPa, T_K = {t_k} K) lies on the saturation line (p_sat = {p_sat:.9} MPa), where phase is ambiguous"
                ),
                "use mode=\"sat_t\" or mode=\"sat_p\" with optional quality in [0, 1]",
            ));
        }
        if p_mpa > p_sat {
            let st = region1(p_mpa, t_k);
            return Ok(single_phase_result(
                "pt",
                1,
                "compressed_liquid",
                &st,
                None,
                vec![],
            ));
        }
        let st = region2(p_mpa, t_k);
        return Ok(single_phase_result(
            "pt",
            2,
            "superheated_vapor",
            &st,
            None,
            vec![],
        ));
    }

    // 623.15 K < T_K <= 1073.15 K
    let in_r3 = t_k <= T_B23_MAX && p_mpa >= b23_p_from_t(t_k);
    if !in_r3 {
        let st = region2(p_mpa, t_k);
        let phase = if p_mpa >= P_CRIT {
            "supercritical"
        } else {
            "superheated_vapor"
        };
        return Ok(single_phase_result("pt", 2, phase, &st, None, vec![]));
    }

    // Region 3
    if (t_k - T_CRIT).abs() <= 1e-9 && (p_mpa - P_CRIT).abs() <= 1e-7 {
        let st = region3(RHO_CRIT, T_CRIT);
        return Ok(single_phase_result(
            "pt",
            3,
            "critical_point",
            &st,
            None,
            vec![],
        ));
    }

    if t_k < T_CRIT {
        let p_sat = region4_psat(t_k);
        if (p_mpa - p_sat).abs() <= 1e-7 * p_sat {
            return Err(SolverError::with_hint(
                format!(
                    "input (p_MPa = {p_mpa} MPa, T_K = {t_k} K) lies on the saturation line (p_sat = {p_sat:.9} MPa), where phase is ambiguous"
                ),
                "use mode=\"sat_t\" or mode=\"sat_p\" with optional quality in [0, 1]",
            ));
        }
        if p_mpa > p_sat {
            let st = region3_rho_from_pt(p_mpa, t_k, R3Branch::Liquid)?;
            return Ok(single_phase_result(
                "pt",
                3,
                "compressed_liquid",
                &st,
                None,
                vec![],
            ));
        }
        let st = region3_rho_from_pt(p_mpa, t_k, R3Branch::Vapor)?;
        return Ok(single_phase_result(
            "pt",
            3,
            "superheated_vapor",
            &st,
            None,
            vec![],
        ));
    }

    let st = region3_rho_from_pt(p_mpa, t_k, R3Branch::Supercritical)?;
    let phase = if p_mpa >= P_CRIT {
        "supercritical"
    } else {
        "superheated_vapor"
    };
    Ok(single_phase_result("pt", 3, phase, &st, None, vec![]))
}

fn solve_sat_t(t_k: f64, quality: Option<f64>) -> Result<Value, SolverError> {
    if !(T_MIN..=T_CRIT).contains(&t_k) {
        return Err(SolverError::new(format!(
            "for mode=\"sat_t\", input 'T_K' must be between {T_MIN} K and {T_CRIT} K (critical temperature), got {t_k} K"
        )));
    }
    if let Some(x) = quality {
        if !(0.0..=1.0).contains(&x) {
            return Err(SolverError::new(format!(
                "input 'quality' must be between 0 and 1, got {x}"
            )));
        }
    }
    let p_sat = region4_psat(t_k);
    let (liq, vap) = saturation_states_at_t(t_k, p_sat)?;
    Ok(two_phase_result("sat_t", p_sat, t_k, &liq, &vap, quality, vec![]))
}

fn solve_sat_p(p_mpa: f64, quality: Option<f64>) -> Result<Value, SolverError> {
    let p_sat_min = region4_psat(T_MIN);
    if !(p_sat_min..=P_CRIT).contains(&p_mpa) {
        return Err(SolverError::new(format!(
            "for mode=\"sat_p\", input 'p_MPa' must be between {p_sat_min:.9} MPa (273.15 K) and {P_CRIT} MPa (critical pressure), got {p_mpa} MPa"
        )));
    }
    if let Some(x) = quality {
        if !(0.0..=1.0).contains(&x) {
            return Err(SolverError::new(format!(
                "input 'quality' must be between 0 and 1, got {x}"
            )));
        }
    }
    let t_sat = if (p_mpa - P_CRIT).abs() <= 1e-12 {
        T_CRIT
    } else {
        region4_tsat(p_mpa).clamp(T_MIN, T_CRIT)
    };
    let (liq, vap) = saturation_states_at_t(t_sat, p_mpa)?;
    Ok(two_phase_result("sat_p", p_mpa, t_sat, &liq, &vap, quality, vec![]))
}

/// Invert p -> rho(p, T) at fixed T within a single-phase Gibbs region where
/// density increases strictly monotonically with pressure.
fn invert_p_from_t_rho<F>(
    calc: F,
    t_k: f64,
    rho_target: f64,
    mut p_lo: f64,
    mut p_hi: f64,
) -> Result<StateProps, SolverError>
where
    F: Fn(f64, f64) -> StateProps,
{
    let mut s_lo = calc(p_lo, t_k);
    while s_lo.rho_kg_m3 > rho_target && p_lo > 1e-15 {
        p_hi = p_lo;
        p_lo *= 0.1;
        s_lo = calc(p_lo, t_k);
    }
    if s_lo.rho_kg_m3 > rho_target {
        return Err(SolverError::new(format!(
            "input 'rho_kg_m3' = {rho_target} kg/m^3 is below minimum bracketable density at T_K = {t_k} K"
        )));
    }

    let mut p = 0.5 * (p_lo + p_hi);
    // Start near ideal-gas pressure if inside bracket for fast vapor convergence.
    let p_ig = rho_target * R_KJ * t_k / 1000.0;
    if p_ig > p_lo && p_ig < p_hi {
        p = p_ig;
    }

    let mut st = calc(p, t_k);
    for iter in 0..80 {
        let err = (st.rho_kg_m3 - rho_target).abs();
        if err <= 1e-12 * rho_target || (p_hi - p_lo) <= 1e-14 * p.max(1e-12) {
            return Ok(st);
        }
        if st.rho_kg_m3 < rho_target {
            p_lo = p;
        } else {
            p_hi = p;
        }
        // d(rho)/dp = rho * kappa_T
        let drho_dp = st
            .kappa_t_per_mpa
            .map(|kt| st.rho_kg_m3 * kt)
            .unwrap_or(0.0);
        let mut next_p = if drho_dp > 1e-18 && iter % 12 != 11 {
            p - (st.rho_kg_m3 - rho_target) / drho_dp
        } else {
            0.5 * (p_lo + p_hi)
        };
        if !(next_p > p_lo && next_p < p_hi) {
            next_p = 0.5 * (p_lo + p_hi);
        }
        p = next_p;
        st = calc(p, t_k);
    }
    Ok(st)
}

fn solve_t_rho(t_k: f64, rho_target: f64) -> Result<Value, SolverError> {
    if !(T_MIN..=T_MAX).contains(&t_k) {
        return Err(SolverError::new(format!(
            "input 'T_K' must be between {T_MIN} K and {T_MAX} K, got {t_k} K"
        )));
    }
    if rho_target <= 0.0 {
        return Err(SolverError::new(format!(
            "input 'rho_kg_m3' must be strictly greater than 0 kg/m^3, got {rho_target} kg/m^3"
        )));
    }

    if t_k > T_B25 {
        let st_max = region5(P_MAX_5, t_k);
        if rho_target > st_max.rho_kg_m3 * (1.0 + 1e-12) {
            return Err(SolverError::new(format!(
                "for T_K = {t_k} K (Region 5 ceiling {P_MAX_5} MPa), input 'rho_kg_m3' must be at most {:.6} kg/m^3, got {rho_target} kg/m^3",
                st_max.rho_kg_m3
            )));
        }
        let st = if rho_target >= st_max.rho_kg_m3 {
            st_max
        } else {
            invert_p_from_t_rho(region5, t_k, rho_target, (rho_target * R_KJ * t_k / 1000.0).min(P_MAX_5 * 0.5).max(1e-12), P_MAX_5)?
        };
        return Ok(single_phase_result("t_rho", 5, "superheated_vapor", &st, None, vec![]));
    }

    if t_k < T_CRIT {
        let p_sat = region4_psat(t_k);
        let (liq, vap) = saturation_states_at_t(t_k, p_sat)?;
        if rho_target >= vap.rho_kg_m3 && rho_target <= liq.rho_kg_m3 {
            let v_target = 1.0 / rho_target;
            let x = ((v_target - liq.v_m3_per_kg) / (vap.v_m3_per_kg - liq.v_m3_per_kg))
                .clamp(0.0, 1.0);
            return Ok(two_phase_result(
                "t_rho",
                p_sat,
                t_k,
                &liq,
                &vap,
                Some(x),
                vec![],
            ));
        }

        if t_k <= T_B13 {
            if rho_target > liq.rho_kg_m3 {
                let st_max = region1(P_MAX_123, t_k);
                if rho_target > st_max.rho_kg_m3 * (1.0 + 1e-12) {
                    return Err(SolverError::new(format!(
                        "for T_K = {t_k} K (ceiling {P_MAX_123} MPa), input 'rho_kg_m3' must be at most {:.6} kg/m^3, got {rho_target} kg/m^3",
                        st_max.rho_kg_m3
                    )));
                }
                let st = if rho_target >= st_max.rho_kg_m3 {
                    st_max
                } else {
                    invert_p_from_t_rho(region1, t_k, rho_target, p_sat, P_MAX_123)?
                };
                return Ok(single_phase_result(
                    "t_rho",
                    1,
                    "compressed_liquid",
                    &st,
                    None,
                    vec![],
                ));
            } else {
                let p_guess = (rho_target * R_KJ * t_k / 1000.0).min(p_sat * 0.5).max(1e-14);
                let st = invert_p_from_t_rho(region2, t_k, rho_target, p_guess, p_sat)?;
                return Ok(single_phase_result(
                    "t_rho",
                    2,
                    "superheated_vapor",
                    &st,
                    None,
                    vec![],
                ));
            }
        }
    }

    // 623.15 K < T_K <= 1073.15 K (and outside two-phase dome when T_K < T_CRIT)
    if t_k > T_B23_MAX {
        let st_max = region2(P_MAX_123, t_k);
        if rho_target > st_max.rho_kg_m3 * (1.0 + 1e-12) {
            return Err(SolverError::new(format!(
                "for T_K = {t_k} K (ceiling {P_MAX_123} MPa), input 'rho_kg_m3' must be at most {:.6} kg/m^3, got {rho_target} kg/m^3",
                st_max.rho_kg_m3
            )));
        }
        let st = if rho_target >= st_max.rho_kg_m3 {
            st_max
        } else {
            let p_guess = (rho_target * R_KJ * t_k / 1000.0).min(P_MAX_123 * 0.5).max(1e-14);
            invert_p_from_t_rho(region2, t_k, rho_target, p_guess, P_MAX_123)?
        };
        let phase = if st.p_mpa >= P_CRIT {
            "supercritical"
        } else {
            "superheated_vapor"
        };
        return Ok(single_phase_result("t_rho", 2, phase, &st, None, vec![]));
    }

    // 623.15 K < T_K <= 863.15 K: Region 2 vs Region 3 split along B23.
    let p_b23 = b23_p_from_t(t_k);
    let r2_b23 = region2(p_b23, t_k);
    if rho_target <= r2_b23.rho_kg_m3 {
        let p_guess = (rho_target * R_KJ * t_k / 1000.0).min(p_b23 * 0.5).max(1e-14);
        let st = invert_p_from_t_rho(region2, t_k, rho_target, p_guess, p_b23)?;
        let phase = if st.p_mpa >= P_CRIT {
            "supercritical"
        } else {
            "superheated_vapor"
        };
        return Ok(single_phase_result("t_rho", 2, phase, &st, None, vec![]));
    }

    let max_branch = if t_k < T_CRIT {
        R3Branch::Liquid
    } else {
        R3Branch::Supercritical
    };
    let st_max_r3 = region3_rho_from_pt(P_MAX_123, t_k, max_branch)?;
    if rho_target > st_max_r3.rho_kg_m3 * (1.0 + 1e-12) {
        return Err(SolverError::new(format!(
            "for T_K = {t_k} K (ceiling {P_MAX_123} MPa), input 'rho_kg_m3' must be at most {:.6} kg/m^3, got {rho_target} kg/m^3",
            st_max_r3.rho_kg_m3
        )));
    }
    let st = if rho_target >= st_max_r3.rho_kg_m3 {
        st_max_r3
    } else {
        region3(rho_target, t_k)
    };
    let phase = if (t_k - T_CRIT).abs() <= 1e-9 && (rho_target - RHO_CRIT).abs() <= 1e-6 {
        "critical_point"
    } else if t_k >= T_CRIT && st.p_mpa >= P_CRIT {
        "supercritical"
    } else if t_k < T_CRIT && st.p_mpa > region4_psat(t_k) {
        "compressed_liquid"
    } else {
        "superheated_vapor"
    };
    Ok(single_phase_result("t_rho", 3, phase, &st, None, vec![]))
}

#[derive(Clone)]
enum IsobarSeg {
    Single {
        region: u8,
        branch: Option<R3Branch>,
        t_lo: f64,
        t_hi: f64,
        s_lo: StateProps,
        s_hi: StateProps,
    },
    Dome {
        p_sat: f64,
        t_sat: f64,
        liq: StateProps,
        vap: StateProps,
    },
}

impl IsobarSeg {
    fn bounds(&self, var: IsobarVar) -> (f64, f64) {
        match self {
            IsobarSeg::Single { s_lo, s_hi, .. } => (var.pick(s_lo), var.pick(s_hi)),
            IsobarSeg::Dome { liq, vap, .. } => (var.pick(liq), var.pick(vap)),
        }
    }
}

fn eval_on_isobar(region: u8, branch: Option<R3Branch>, p_mpa: f64, t_k: f64) -> Result<StateProps, SolverError> {
    match region {
        1 => Ok(region1(p_mpa, t_k)),
        2 => Ok(region2(p_mpa, t_k)),
        3 => region3_rho_from_pt(p_mpa, t_k, branch.unwrap_or(R3Branch::Supercritical)),
        5 => Ok(region5(p_mpa, t_k)),
        _ => Err(SolverError::new(format!("internal: invalid region {region}"))),
    }
}

fn build_isobar_segments(p_mpa: f64) -> Result<Vec<IsobarSeg>, SolverError> {
    let p_sat_min = region4_psat(T_MIN);
    let p_b13 = region4_psat(T_B13);
    let mut segs = Vec::new();

    if p_mpa < p_sat_min {
        segs.push(IsobarSeg::Single {
            region: 2,
            branch: None,
            t_lo: T_MIN,
            t_hi: T_B25,
            s_lo: region2(p_mpa, T_MIN),
            s_hi: region2(p_mpa, T_B25),
        });
        segs.push(IsobarSeg::Single {
            region: 5,
            branch: None,
            t_lo: T_B25,
            t_hi: T_MAX,
            s_lo: region5(p_mpa, T_B25),
            s_hi: region5(p_mpa, T_MAX),
        });
    } else if p_mpa < p_b13 {
        let t_sat = region4_tsat(p_mpa).clamp(T_MIN, T_B13);
        let liq = region1(p_mpa, t_sat);
        let vap = region2(p_mpa, t_sat);
        segs.push(IsobarSeg::Single {
            region: 1,
            branch: None,
            t_lo: T_MIN,
            t_hi: t_sat,
            s_lo: region1(p_mpa, T_MIN),
            s_hi: liq.clone(),
        });
        segs.push(IsobarSeg::Dome {
            p_sat: p_mpa,
            t_sat,
            liq,
            vap: vap.clone(),
        });
        segs.push(IsobarSeg::Single {
            region: 2,
            branch: None,
            t_lo: t_sat,
            t_hi: T_B25,
            s_lo: vap,
            s_hi: region2(p_mpa, T_B25),
        });
        segs.push(IsobarSeg::Single {
            region: 5,
            branch: None,
            t_lo: T_B25,
            t_hi: T_MAX,
            s_lo: region5(p_mpa, T_B25),
            s_hi: region5(p_mpa, T_MAX),
        });
    } else if p_mpa < P_CRIT {
        let t_sat = region4_tsat(p_mpa).clamp(T_B13, T_CRIT);
        let t_23 = b23_t_from_p(p_mpa).max(t_sat);
        let r3_b13 = region3_rho_from_pt(p_mpa, T_B13, R3Branch::Liquid)?;
        let liq = region3_rho_from_pt(p_mpa, t_sat, R3Branch::Liquid)?;
        let vap = region3_rho_from_pt(p_mpa, t_sat, R3Branch::Vapor)?;
        let r3_23 = region3_rho_from_pt(p_mpa, t_23, R3Branch::Supercritical)?;
        segs.push(IsobarSeg::Single {
            region: 1,
            branch: None,
            t_lo: T_MIN,
            t_hi: T_B13,
            s_lo: region1(p_mpa, T_MIN),
            s_hi: region1(p_mpa, T_B13),
        });
        segs.push(IsobarSeg::Single {
            region: 3,
            branch: Some(R3Branch::Liquid),
            t_lo: T_B13,
            t_hi: t_sat,
            s_lo: r3_b13,
            s_hi: liq.clone(),
        });
        segs.push(IsobarSeg::Dome {
            p_sat: p_mpa,
            t_sat,
            liq,
            vap: vap.clone(),
        });
        segs.push(IsobarSeg::Single {
            region: 3,
            branch: Some(R3Branch::Vapor),
            t_lo: t_sat,
            t_hi: t_23,
            s_lo: vap,
            s_hi: r3_23,
        });
        segs.push(IsobarSeg::Single {
            region: 2,
            branch: None,
            t_lo: t_23,
            t_hi: T_B25,
            s_lo: region2(p_mpa, t_23),
            s_hi: region2(p_mpa, T_B25),
        });
        segs.push(IsobarSeg::Single {
            region: 5,
            branch: None,
            t_lo: T_B25,
            t_hi: T_MAX,
            s_lo: region5(p_mpa, T_B25),
            s_hi: region5(p_mpa, T_MAX),
        });
    } else {
        // Supercritical pressure P_CRIT <= p_mpa <= 100 MPa.
        let t_23 = b23_t_from_p(p_mpa);
        segs.push(IsobarSeg::Single {
            region: 1,
            branch: None,
            t_lo: T_MIN,
            t_hi: T_B13,
            s_lo: region1(p_mpa, T_MIN),
            s_hi: region1(p_mpa, T_B13),
        });
        let r3_b13 = region3_rho_from_pt(p_mpa, T_B13, R3Branch::Liquid)?;
        let r3_23 = region3_rho_from_pt(p_mpa, t_23, R3Branch::Supercritical)?;
        // Note: between 623.15 K and T_CRIT at p >= P_CRIT, Liquid branch stays strictly above liquid spinodal.
        segs.push(IsobarSeg::Single {
            region: 3,
            branch: Some(R3Branch::Liquid),
            t_lo: T_B13,
            t_hi: t_23,
            s_lo: r3_b13,
            s_hi: r3_23,
        });
        segs.push(IsobarSeg::Single {
            region: 2,
            branch: None,
            t_lo: t_23,
            t_hi: T_B25,
            s_lo: region2(p_mpa, t_23),
            s_hi: region2(p_mpa, T_B25),
        });
        if p_mpa <= P_MAX_5 {
            segs.push(IsobarSeg::Single {
                region: 5,
                branch: None,
                t_lo: T_B25,
                t_hi: T_MAX,
                s_lo: region5(p_mpa, T_B25),
                s_hi: region5(p_mpa, T_MAX),
            });
        }
    }

    Ok(segs)
}

fn solve_isobar_segment(
    var: IsobarVar,
    target: f64,
    region: u8,
    branch_hint: Option<R3Branch>,
    p_mpa: f64,
    mut t_lo: f64,
    mut t_hi: f64,
    s_lo: &StateProps,
    s_hi: &StateProps,
) -> Result<StateProps, SolverError> {
    if (var.pick(s_lo) - target).abs() <= 1e-12 * target.abs().max(1.0) {
        return Ok(s_lo.clone());
    }
    if (var.pick(s_hi) - target).abs() <= 1e-12 * target.abs().max(1.0) {
        return Ok(s_hi.clone());
    }

    let r3_branch_at = |t_k: f64| -> Option<R3Branch> {
        if region != 3 {
            return None;
        }
        if t_k >= T_CRIT {
            Some(R3Branch::Supercritical)
        } else {
            match branch_hint {
                Some(R3Branch::Vapor) => Some(R3Branch::Vapor),
                _ => Some(R3Branch::Liquid),
            }
        }
    };

    let mut t = 0.5 * (t_lo + t_hi);
    let mut best = eval_on_isobar(region, r3_branch_at(t), p_mpa, t)?;
    let mut prev_err = (var.pick(&best) - target).abs();
    let mut stall = 0u32;

    for iter in 0..80 {
        let val = var.pick(&best);
        let f = val - target;
        if f.abs() <= 1e-12 * target.abs().max(1.0) || (t_hi - t_lo) <= 1e-12 * t {
            break;
        }
        if f < 0.0 {
            t_lo = t;
        } else {
            t_hi = t;
        }
        let deriv = var.deriv_t(&best).unwrap_or(0.0);
        let mut next_t = if deriv > 1e-12 && stall < 2 && iter % 15 != 14 {
            t - f / deriv
        } else {
            0.5 * (t_lo + t_hi)
        };
        if !(next_t > t_lo && next_t < t_hi) {
            next_t = 0.5 * (t_lo + t_hi);
        }
        t = next_t;
        best = eval_on_isobar(region, r3_branch_at(t), p_mpa, t)?;
        let err = (var.pick(&best) - target).abs();
        if err > 0.5 * prev_err {
            stall += 1;
        } else {
            stall = 0;
        }
        prev_err = err;
    }

    // In Region 3, follow up with 2D Newton polishing in (rho, T) so even states
    // right beside the critical point converge to < 1e-12 despite cp -> infinity.
    if region == 3 {
        let mut rho = best.rho_kg_m3;
        let mut tk = best.t_k;
        let p_scale = p_mpa.max(1.0);
        let y_scale = target.abs().max(1.0);
        let mut norm = ((best.p_mpa - p_mpa) / p_scale).hypot((var.pick(&best) - target) / y_scale);
        if norm > 1e-12 {
            for _ in 0..20 {
                let (p, h, s, dp_dr, dp_dt, dh_dr, dh_dt, ds_dr, ds_dt) =
                    region3_with_partials(rho, tk);
                let (y, dy_dr, dy_dt) = match var {
                    IsobarVar::Enthalpy => (h, dh_dr, dh_dt),
                    IsobarVar::Entropy => (s, ds_dr, ds_dt),
                };
                let f1 = p - p_mpa;
                let f2 = y - target;
                let cur_norm = (f1 / p_scale).hypot(f2 / y_scale);
                if cur_norm < 1e-13 {
                    break;
                }
                let det = dp_dr * dy_dt - dp_dt * dy_dr;
                if det.abs() <= 1e-18 {
                    break;
                }
                let dr = -(dy_dt * f1 - dp_dt * f2) / det;
                let dt = -(-dy_dr * f1 + dp_dr * f2) / det;
                // Damped step accepting only strict residual reduction inside [623.15, 863.15].
                let mut alpha = 1.0;
                let mut accepted = false;
                for _ in 0..8 {
                    let nr = rho + alpha * dr;
                    let nt = tk + alpha * dt;
                    if nr > 1.0 && nr < 1000.0 && (T_B13..=T_B23_MAX).contains(&nt) {
                        let cand = region3(nr, nt);
                        let cn = ((cand.p_mpa - p_mpa) / p_scale)
                            .hypot((var.pick(&cand) - target) / y_scale);
                        if cn < norm {
                            rho = nr;
                            tk = nt;
                            norm = cn;
                            best = cand;
                            accepted = true;
                            break;
                        }
                    }
                    alpha *= 0.5;
                }
                if !accepted {
                    break;
                }
            }
        }
    }

    Ok(best)
}

fn phase_label_for_single(region: u8, p_mpa: f64, t_k: f64) -> &'static str {
    match region {
        1 => "compressed_liquid",
        2 | 5 => {
            if p_mpa >= P_CRIT {
                "supercritical"
            } else {
                "superheated_vapor"
            }
        }
        3 => {
            if (t_k - T_CRIT).abs() <= 1e-8 && (p_mpa - P_CRIT).abs() <= 1e-8 {
                "critical_point"
            } else if t_k >= T_CRIT && p_mpa >= P_CRIT {
                "supercritical"
            } else if t_k < T_CRIT && p_mpa > region4_psat(t_k) {
                "compressed_liquid"
            } else {
                "superheated_vapor"
            }
        }
        _ => "unknown",
    }
}

fn solve_isobar_var(mode: &str, p_mpa: f64, var: IsobarVar, target: f64) -> Result<Value, SolverError> {
    if p_mpa <= 0.0 || p_mpa > P_MAX_123 {
        return Err(SolverError::new(format!(
            "input 'p_MPa' must be in (0, {P_MAX_123}] MPa, got {p_mpa} MPa"
        )));
    }
    let segs = build_isobar_segments(p_mpa)?;
    let y_min = segs.first().unwrap().bounds(var).0;
    let y_max = segs.last().unwrap().bounds(var).1;
    let max_t = if p_mpa <= P_MAX_5 { T_MAX } else { T_B25 };

    let tol_edge = 1e-9 * y_max.abs().max(1.0);
    if target < y_min - tol_edge || target > y_max + tol_edge {
        return Err(SolverError::new(format!(
            "at p_MPa = {p_mpa} MPa (valid T_K in [{T_MIN}, {max_t}] K), input '{}' must be between {:.6} {} and {:.6} {}, got {target} {}",
            var.input_name(),
            y_min,
            var.unit(),
            y_max,
            var.unit(),
            var.unit()
        )));
    }
    let clamped = target.clamp(y_min, y_max);

    for (idx, seg) in segs.iter().enumerate() {
        let (lo, hi) = seg.bounds(var);
        if clamped >= lo && clamped <= hi {
            match seg {
                IsobarSeg::Dome {
                    p_sat,
                    t_sat,
                    liq,
                    vap,
                } => {
                    let denom = hi - lo;
                    let x = if denom.abs() > 1e-15 {
                        ((clamped - lo) / denom).clamp(0.0, 1.0)
                    } else {
                        0.5
                    };
                    return Ok(two_phase_result(
                        mode,
                        *p_sat,
                        *t_sat,
                        liq,
                        vap,
                        Some(x),
                        vec![],
                    ));
                }
                IsobarSeg::Single {
                    region,
                    branch,
                    t_lo,
                    t_hi,
                    s_lo,
                    s_hi,
                } => {
                    let st = solve_isobar_segment(
                        var, clamped, *region, *branch, p_mpa, *t_lo, *t_hi, s_lo, s_hi,
                    )?;
                    let phase = phase_label_for_single(*region, st.p_mpa, st.t_k);
                    return Ok(single_phase_result(mode, *region, phase, &st, None, vec![]));
                }
            }
        }
        // Handle tiny IF97 boundary seam discontinuities (<= 0.14 kJ/kg or 0.0002 kJ/(kg K))
        if idx + 1 < segs.len() {
            let next_lo = segs[idx + 1].bounds(var).0;
            if clamped > hi && clamped < next_lo {
                let pick_next = (next_lo - clamped) < (clamped - hi);
                let chosen = if pick_next { &segs[idx + 1] } else { seg };
                match chosen {
                    IsobarSeg::Dome {
                        p_sat,
                        t_sat,
                        liq,
                        vap,
                    } => {
                        let x = if pick_next { 0.0 } else { 1.0 };
                        return Ok(two_phase_result(
                            mode,
                            *p_sat,
                            *t_sat,
                            liq,
                            vap,
                            Some(x),
                            vec![],
                        ));
                    }
                    IsobarSeg::Single {
                        region, s_lo, s_hi, ..
                    } => {
                        let st = if pick_next { s_lo } else { s_hi };
                        let phase = phase_label_for_single(*region, st.p_mpa, st.t_k);
                        return Ok(single_phase_result(mode, *region, phase, st, None, vec![]));
                    }
                }
            }
        }
    }

    Err(SolverError::new(format!(
        "could not locate segment on p_MPa = {p_mpa} MPa for {} = {target} {}",
        var.input_name(),
        var.unit()
    )))
}

fn validate_finite_json(v: &Value) -> Result<(), SolverError> {
    match v {
        Value::Number(n) => {
            if n.as_f64().is_none_or(|x| !x.is_finite()) {
                return Err(SolverError::new(
                    "computed a non-finite floating-point value (NaN or Infinity)",
                ));
            }
        }
        Value::Array(a) => {
            for item in a {
                validate_finite_json(item)?;
            }
        }
        Value::Object(o) => {
            for val in o.values() {
                validate_finite_json(val)?;
            }
        }
        _ => {}
    }
    Ok(())
}

/// Dispatch request inputs to the requested IAPWS-IF97 mode and validate finite output.
pub fn dispatch(inputs: &Map<String, Value>) -> Result<Value, SolverError> {
    let mode = inputs
        .get("mode")
        .and_then(|v| v.as_str())
        .unwrap_or("pt");

    let out = match mode {
        "pt" => {
            let p_mpa = req_num(inputs, "p_MPa")?;
            let t_k = req_num(inputs, "T_K")?;
            let metastable = opt_bool(inputs, "metastable", false)?;
            solve_pt(p_mpa, t_k, metastable)?
        }
        "t_rho" => {
            let t_k = req_num(inputs, "T_K")?;
            let rho = req_num(inputs, "rho_kg_m3")?;
            solve_t_rho(t_k, rho)?
        }
        "sat_t" => {
            let t_k = req_num(inputs, "T_K")?;
            let quality = opt_num(inputs, "quality")?;
            solve_sat_t(t_k, quality)?
        }
        "sat_p" => {
            let p_mpa = req_num(inputs, "p_MPa")?;
            let quality = opt_num(inputs, "quality")?;
            solve_sat_p(p_mpa, quality)?
        }
        "ph" => {
            let p_mpa = req_num(inputs, "p_MPa")?;
            let h = req_num(inputs, "h_kJ_per_kg")?;
            solve_isobar_var("ph", p_mpa, IsobarVar::Enthalpy, h)?
        }
        "ps" => {
            let p_mpa = req_num(inputs, "p_MPa")?;
            let s = req_num(inputs, "s_kJ_per_kg_K")?;
            solve_isobar_var("ps", p_mpa, IsobarVar::Entropy, s)?
        }
        other => {
            return Err(SolverError::new(format!(
                "unknown mode '{other}'; expected one of: pt, t_rho, sat_t, sat_p, ph, ps"
            )));
        }
    };

    validate_finite_json(&out)?;
    Ok(out)
}
