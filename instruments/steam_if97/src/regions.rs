//! Exact IAPWS-IF97 basic equations (Regions 1, 2, 2-metastable, 3, 4, 5)
//! and boundary equations from IAPWS R7-97(2012).

use crate::constants::*;

/// Thermodynamic state properties at a single-phase (or saturated single-phase) point.
#[derive(Debug, Clone)]
pub struct StateProps {
    pub p_mpa: f64,
    pub t_k: f64,
    pub rho_kg_m3: f64,
    pub v_m3_per_kg: f64,
    pub h_kj_per_kg: f64,
    pub u_kj_per_kg: f64,
    pub s_kj_per_kg_k: f64,
    pub g_kj_per_kg: f64,
    pub f_kj_per_kg: f64,
    pub cp_kj_per_kg_k: Option<f64>,
    pub cv_kj_per_kg_k: Option<f64>,
    pub w_m_per_s: Option<f64>,
    pub kappa_t_per_mpa: Option<f64>,
    pub alpha_p_per_k: Option<f64>,
    pub mu_jt_k_per_mpa: Option<f64>,
    pub z: f64,
    /// Analytical (dp/drho)_T in MPa / (kg/m^3), used by Region 3 Newton solvers.
    pub dp_drho_mpa: f64,
}

#[inline]
fn pow_d0(x: f64, k: i32) -> f64 {
    if k == 0 {
        1.0
    } else {
        x.powi(k)
    }
}

#[inline]
fn pow_d1(x: f64, k: i32) -> f64 {
    match k {
        0 => 0.0,
        1 => 1.0,
        _ => (k as f64) * x.powi(k - 1),
    }
}

#[inline]
fn pow_d2(x: f64, k: i32) -> f64 {
    match k {
        0 | 1 => 0.0,
        2 => 2.0,
        _ => ((k * (k - 1)) as f64) * x.powi(k - 2),
    }
}

/// Boundary B23 pressure in MPa from temperature in K — Section 4, Eq. (5).
pub fn b23_p_from_t(t_k: f64) -> f64 {
    let th = t_k;
    B23_N[0] + B23_N[1] * th + B23_N[2] * th * th
}

/// Boundary B23 temperature in K from pressure in MPa — Section 4, Eq. (6).
pub fn b23_t_from_p(p_mpa: f64) -> f64 {
    B23_N[3] + ((p_mpa - B23_N[4]) / B23_N[2]).sqrt()
}

/// Region 4 saturation pressure in MPa from temperature in K — Section 8.1, Eq. (30).
pub fn region4_psat(t_k: f64) -> f64 {
    let n = &R4_N;
    let th = t_k + n[8] / (t_k - n[9]);
    let a = th * th + n[0] * th + n[1];
    let b = n[2] * th * th + n[3] * th + n[4];
    let c = n[5] * th * th + n[6] * th + n[7];
    let disc = (b * b - 4.0 * a * c).max(0.0).sqrt();
    let ratio = (2.0 * c) / (-b + disc);
    ratio.powi(4)
}

/// Region 4 saturation temperature in K from pressure in MPa — Section 8.2, Eq. (31).
pub fn region4_tsat(p_mpa: f64) -> f64 {
    let n = &R4_N;
    let beta = p_mpa.powf(0.25);
    let b2 = beta * beta;
    let e = b2 + n[2] * beta + n[5];
    let f = n[0] * b2 + n[3] * beta + n[6];
    let g = n[1] * b2 + n[4] * beta + n[7];
    let disc_d = (f * f - 4.0 * e * g).max(0.0).sqrt();
    let d = (2.0 * g) / (-f - disc_d);
    let sum = n[9] + d;
    let disc_t = (sum * sum - 4.0 * (n[8] + n[9] * d)).max(0.0).sqrt();
    (sum - disc_t) * 0.5
}

/// Region 1 basic equation (compressed liquid) — Section 5.1, Eq. (7), Tables 2–4.
pub fn region1(p_mpa: f64, t_k: f64) -> StateProps {
    let pi = p_mpa / R1_P_STAR;
    let tau = R1_T_STAR / t_k;
    let a = 7.1 - pi;
    let b = tau - 1.222;

    let mut gam = 0.0;
    let mut gam_pi = 0.0;
    let mut gam_pipi = 0.0;
    let mut gam_tau = 0.0;
    let mut gam_tautau = 0.0;
    let mut gam_pitau = 0.0;

    for &(ii, jj, ni) in &R1_TERMS {
        let a0 = pow_d0(a, ii);
        let a1 = pow_d1(a, ii);
        let a2 = pow_d2(a, ii);
        let b0 = pow_d0(b, jj);
        let b1 = pow_d1(b, jj);
        let b2 = pow_d2(b, jj);

        gam += ni * a0 * b0;
        gam_pi -= ni * a1 * b0;
        gam_pipi += ni * a2 * b0;
        gam_tau += ni * a0 * b1;
        gam_tautau += ni * a0 * b2;
        gam_pitau -= ni * a1 * b1;
    }

    let rt = R_KJ * t_k;
    let v = (rt / (1000.0 * R1_P_STAR)) * gam_pi;
    let rho = 1.0 / v;
    let h = rt * tau * gam_tau;
    let u = rt * (tau * gam_tau - pi * gam_pi);
    let s = R_KJ * (tau * gam_tau - gam);
    let g = rt * gam;
    let f = rt * (gam - pi * gam_pi);
    let cp = R_KJ * (-tau * tau * gam_tautau);
    let diff = gam_pi - tau * gam_pitau;
    let cv = R_KJ * (-tau * tau * gam_tautau + diff * diff / gam_pipi);
    let w2 = 1000.0 * rt * (gam_pi * gam_pi) / (diff * diff / (tau * tau * gam_tautau) - gam_pipi);
    let w = if w2 >= 0.0 { Some(w2.sqrt()) } else { None };
    let kappa_t = -gam_pipi / (R1_P_STAR * gam_pi);
    let alpha_p = (1.0 - tau * gam_pitau / gam_pi) / t_k;
    let mu_jt = 1000.0 * v * (t_k * alpha_p - 1.0) / cp;
    let z = (1000.0 * p_mpa * v) / rt;
    let dp_drho_mpa = 1.0 / (rho * rho * v * kappa_t);

    StateProps {
        p_mpa,
        t_k,
        rho_kg_m3: rho,
        v_m3_per_kg: v,
        h_kj_per_kg: h,
        u_kj_per_kg: u,
        s_kj_per_kg_k: s,
        g_kj_per_kg: g,
        f_kj_per_kg: f,
        cp_kj_per_kg_k: Some(cp),
        cv_kj_per_kg_k: Some(cv),
        w_m_per_s: w,
        kappa_t_per_mpa: Some(kappa_t),
        alpha_p_per_k: Some(alpha_p),
        mu_jt_k_per_mpa: Some(mu_jt),
        z,
        dp_drho_mpa,
    }
}

/// Shared evaluator for Gibbs free-energy formulations split into ideal + residual parts
/// (Region 2, Region 2 metastable vapor, and Region 5).
fn eval_gibbs_ideal_residual(
    p_mpa: f64,
    t_k: f64,
    p_star: f64,
    t_star: f64,
    tau_shift: f64,
    ideal: &[(i32, f64)],
    residual: &[(i32, i32, f64)],
) -> StateProps {
    let pi = p_mpa / p_star;
    let tau = t_star / t_k;

    let mut gam_o = pi.ln();
    let mut gam_o_tau = 0.0;
    let mut gam_o_tautau = 0.0;
    for &(ji, ni) in ideal {
        gam_o += ni * pow_d0(tau, ji);
        gam_o_tau += ni * pow_d1(tau, ji);
        gam_o_tautau += ni * pow_d2(tau, ji);
    }

    let ts = tau - tau_shift;
    let mut gam_r = 0.0;
    let mut gam_r_pi = 0.0;
    let mut gam_r_pipi = 0.0;
    let mut gam_r_tau = 0.0;
    let mut gam_r_tautau = 0.0;
    let mut gam_r_pitau = 0.0;

    for &(ii, ji, ni) in residual {
        let p0 = pow_d0(pi, ii);
        let p1 = pow_d1(pi, ii);
        let p2 = pow_d2(pi, ii);
        let t0 = pow_d0(ts, ji);
        let t1 = pow_d1(ts, ji);
        let t2 = pow_d2(ts, ji);

        gam_r += ni * p0 * t0;
        gam_r_pi += ni * p1 * t0;
        gam_r_pipi += ni * p2 * t0;
        gam_r_tau += ni * p0 * t1;
        gam_r_tautau += ni * p0 * t2;
        gam_r_pitau += ni * p1 * t1;
    }

    let rt = R_KJ * t_k;
    let one_plus_pi_grpi = 1.0 + pi * gam_r_pi;
    let v = (rt / (1000.0 * p_mpa)) * one_plus_pi_grpi;
    let rho = 1.0 / v;
    let h = rt * tau * (gam_o_tau + gam_r_tau);
    let u = rt * (tau * (gam_o_tau + gam_r_tau) - one_plus_pi_grpi);
    let s = R_KJ * (tau * (gam_o_tau + gam_r_tau) - (gam_o + gam_r));
    let g = rt * (gam_o + gam_r);
    let f = rt * (gam_o + gam_r - one_plus_pi_grpi);

    let cp_dimless = -tau * tau * (gam_o_tautau + gam_r_tautau);
    let cp = R_KJ * cp_dimless;
    let numer = one_plus_pi_grpi - tau * pi * gam_r_pitau;
    let denom = 1.0 - pi * pi * gam_r_pipi;
    let cv = if denom.abs() > 1e-15 {
        Some(R_KJ * (cp_dimless - (numer * numer) / denom))
    } else {
        None
    };

    let w_denom = denom + (numer * numer) / (tau * tau * (gam_o_tautau + gam_r_tautau));
    let w2 = 1000.0 * rt * (one_plus_pi_grpi * one_plus_pi_grpi) / w_denom;
    let w = if w_denom > 0.0 && w2 >= 0.0 {
        Some(w2.sqrt())
    } else {
        None
    };

    let kappa_t = if one_plus_pi_grpi.abs() > 1e-15 {
        Some(denom / (p_mpa * one_plus_pi_grpi))
    } else {
        None
    };
    let alpha_p = if one_plus_pi_grpi.abs() > 1e-15 {
        Some(numer / (t_k * one_plus_pi_grpi))
    } else {
        None
    };
    let mu_jt = alpha_p.map(|ap| 1000.0 * v * (t_k * ap - 1.0) / cp);
    let z = one_plus_pi_grpi;
    let dp_drho_mpa = match kappa_t {
        Some(kt) if kt.abs() > 1e-18 => 1.0 / (rho * rho * v * kt),
        _ => 0.0,
    };

    StateProps {
        p_mpa,
        t_k,
        rho_kg_m3: rho,
        v_m3_per_kg: v,
        h_kj_per_kg: h,
        u_kj_per_kg: u,
        s_kj_per_kg_k: s,
        g_kj_per_kg: g,
        f_kj_per_kg: f,
        cp_kj_per_kg_k: Some(cp),
        cv_kj_per_kg_k: cv,
        w_m_per_s: w,
        kappa_t_per_mpa: kappa_t,
        alpha_p_per_k: alpha_p,
        mu_jt_k_per_mpa: mu_jt,
        z,
        dp_drho_mpa,
    }
}

/// Region 2 basic equation (superheated vapor / steam) — Section 6.1, Eq. (15), Tables 10–14.
pub fn region2(p_mpa: f64, t_k: f64) -> StateProps {
    eval_gibbs_ideal_residual(
        p_mpa,
        t_k,
        R2_P_STAR,
        R2_T_STAR,
        0.5,
        &R2_IDEAL,
        &R2_RESIDUAL,
    )
}

/// Region 2 supplementary equation for metastable vapor — Section 6.2, Eq. (18), Tables 10(a), 16–17.
pub fn region2_metastable(p_mpa: f64, t_k: f64) -> StateProps {
    let mut ideal = R2_IDEAL;
    ideal[0].1 = R2M_N0_1;
    ideal[1].1 = R2M_N0_2;
    eval_gibbs_ideal_residual(
        p_mpa,
        t_k,
        R2_P_STAR,
        R2_T_STAR,
        0.5,
        &ideal,
        &R2M_RESIDUAL,
    )
}

fn region3_sum(rho_kg_m3: f64, t_k: f64) -> (f64, f64, f64, f64, f64, f64) {
    let delta = rho_kg_m3 / RHO_CRIT;
    let tau = T_CRIT / t_k;

    let mut phi = R3_N1 * delta.ln();
    let mut phi_d = R3_N1 / delta;
    let mut phi_dd = -R3_N1 / (delta * delta);
    let mut phi_t = 0.0;
    let mut phi_tt = 0.0;
    let mut phi_dt = 0.0;

    for &(ii, jj, ni) in &R3_TERMS {
        let d0 = pow_d0(delta, ii);
        let d1 = pow_d1(delta, ii);
        let d2 = pow_d2(delta, ii);
        let t0 = pow_d0(tau, jj);
        let t1 = pow_d1(tau, jj);
        let t2 = pow_d2(tau, jj);

        phi += ni * d0 * t0;
        phi_d += ni * d1 * t0;
        phi_dd += ni * d2 * t0;
        phi_t += ni * d0 * t1;
        phi_tt += ni * d0 * t2;
        phi_dt += ni * d1 * t1;
    }
    (phi, phi_d, phi_dd, phi_t, phi_tt, phi_dt)
}

/// Region 3 basic equation (dense / supercritical fluid) — Section 7, Eq. (28), Tables 30–32.
pub fn region3(rho_kg_m3: f64, t_k: f64) -> StateProps {
    let delta = rho_kg_m3 / RHO_CRIT;
    let tau = T_CRIT / t_k;
    let (phi, phi_d, phi_dd, phi_t, phi_tt, phi_dt) = region3_sum(rho_kg_m3, t_k);

    let rt = R_KJ * t_k;
    let v = 1.0 / rho_kg_m3;
    let d_phid = delta * phi_d;
    let p_mpa = rho_kg_m3 * rt * d_phid / 1000.0;
    let u = rt * tau * phi_t;
    let s = R_KJ * (tau * phi_t - phi);
    let h = rt * (tau * phi_t + d_phid);
    let f = rt * phi;
    let g = rt * (phi + d_phid);
    let cv = R_KJ * (-tau * tau * phi_tt);

    let d1 = 2.0 * d_phid + delta * delta * phi_dd;
    let dp_drho_mpa = (rt / 1000.0) * d1;
    let cross = d_phid - delta * tau * phi_dt;

    // Guard near-critical / spinodal points where (dp/drho)_T -> 0.
    let (cp, kappa_t, alpha_p) = if d1 > 1e-12 {
        let cp_val = R_KJ * (-tau * tau * phi_tt + (cross * cross) / d1);
        let kt_val = 1.0 / (rho_kg_m3 * dp_drho_mpa);
        let ap_val = cross / (t_k * d1);
        (Some(cp_val), Some(kt_val), Some(ap_val))
    } else {
        (None, None, None)
    };
    let mu_jt = match (cp, alpha_p) {
        (Some(cp_val), Some(ap_val)) if cp_val.abs() > 1e-15 => {
            Some(1000.0 * v * (t_k * ap_val - 1.0) / cp_val)
        }
        _ => None,
    };

    let w2 = 1000.0 * rt * (d1 - (cross * cross) / (tau * tau * phi_tt));
    let w = if w2 >= 0.0 { Some(w2.sqrt()) } else { None };
    let z = d_phid;

    StateProps {
        p_mpa,
        t_k,
        rho_kg_m3,
        v_m3_per_kg: v,
        h_kj_per_kg: h,
        u_kj_per_kg: u,
        s_kj_per_kg_k: s,
        g_kj_per_kg: g,
        f_kj_per_kg: f,
        cp_kj_per_kg_k: cp,
        cv_kj_per_kg_k: Some(cv),
        w_m_per_s: w,
        kappa_t_per_mpa: kappa_t,
        alpha_p_per_k: alpha_p,
        mu_jt_k_per_mpa: mu_jt,
        z,
        dp_drho_mpa,
    }
}

/// Values and analytic (rho, T) Jacobian for Region 3 used by 2D Newton polishing
/// of (p, h) and (p, s) inversions near the critical point.
/// Returns (p_mpa, h, s, dp_drho, dp_dt, dh_drho, dh_dt, ds_drho, ds_dt).
pub fn region3_with_partials(rho_kg_m3: f64, t_k: f64) -> (f64, f64, f64, f64, f64, f64, f64, f64, f64) {
    let delta = rho_kg_m3 / RHO_CRIT;
    let tau = T_CRIT / t_k;
    let (phi, phi_d, phi_dd, phi_t, phi_tt, phi_dt) = region3_sum(rho_kg_m3, t_k);

    let rt = R_KJ * t_k;
    let d_phid = delta * phi_d;
    let p_mpa = rho_kg_m3 * rt * d_phid / 1000.0;
    let h = rt * (tau * phi_t + d_phid);
    let s = R_KJ * (tau * phi_t - phi);
    let cv = R_KJ * (-tau * tau * phi_tt);

    let dp_drho = (rt / 1000.0) * (2.0 * d_phid + delta * delta * phi_dd);
    let dp_dt = (rho_kg_m3 * R_KJ / 1000.0) * (d_phid - delta * tau * phi_dt);
    let ds_drho = -1000.0 * dp_dt / (rho_kg_m3 * rho_kg_m3);
    let ds_dt = cv / t_k;
    let dh_drho = 1000.0 * (dp_drho - t_k * dp_dt / rho_kg_m3) / rho_kg_m3;
    let dh_dt = cv + 1000.0 * dp_dt / rho_kg_m3;

    (p_mpa, h, s, dp_drho, dp_dt, dh_drho, dh_dt, ds_drho, ds_dt)
}

/// Region 5 basic equation (2007/2012 revised high-temperature steam, 0 < p <= 50 MPa)
/// — Section 9, Eq. (32), Tables 37–41.
pub fn region5(p_mpa: f64, t_k: f64) -> StateProps {
    eval_gibbs_ideal_residual(
        p_mpa,
        t_k,
        R5_P_STAR,
        R5_T_STAR,
        0.0,
        &R5_IDEAL,
        &R5_RESIDUAL,
    )
}
