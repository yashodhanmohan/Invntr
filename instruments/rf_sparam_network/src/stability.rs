use crate::circles::{compute_gain_circle, compute_noise_analysis, gamma_in, gamma_out};
use crate::complex::{lin_to_db, parse_complex, parse_mat2, snap_zero, C64};
use serde_json::{json, Value};

fn stability_circle(c_term: C64, d_term: f64, s12s21_abs: f64, sii_abs: f64) -> Value {
    if d_term.abs() < 1e-14 {
        return json!({
            "degenerate": true,
            "center": Value::Null,
            "radius": Value::Null,
            "d_parameter": snap_zero(d_term, 1.0),
            "stable_region": if sii_abs < 1.0 { "contains_origin" } else { "excludes_origin" },
        });
    }
    let center = c_term.conj().scale(1.0 / d_term);
    let radius = s12s21_abs / d_term.abs();
    // Eq. (13.5.10)-(13.5.11): stable region is outside circle if D > 0, inside if D < 0.
    // Equivalent to: origin (Gamma = 0) is stable iff |S_ii| < 1.
    let stable_region = if d_term > 0.0 { "outside" } else { "inside" };
    json!({
        "degenerate": false,
        "center": center.to_json_scaled(1.0),
        "radius": snap_zero(radius, 1.0),
        "d_parameter": snap_zero(d_term, 1.0),
        "stable_region": stable_region,
    })
}

fn point_in_stable_region(gamma: C64, c_term: C64, d_term: f64, s12s21_abs: f64, sii_abs: f64) -> bool {
    if d_term.abs() < 1e-14 {
        return sii_abs < 1.0;
    }
    let center = c_term.conj().scale(1.0 / d_term);
    let radius = s12s21_abs / d_term.abs();
    let dist = (gamma - center).abs();
    if d_term > 0.0 {
        dist > radius
    } else {
        dist < radius
    }
}

pub fn run_stability_gain(inputs: &Value) -> Result<(Value, Vec<String>), String> {
    let mut warnings = Vec::new();

    let mat_val = inputs
        .get("matrix")
        .ok_or_else(|| "mode 'stability_gain' requires 'matrix' (2x2 S-matrix)".to_string())?;
    let s = parse_mat2(mat_val, "matrix")?;

    let z0_ohm = match inputs.get("z0_ohm") {
        Some(v) if !v.is_null() => {
            let z = v
                .as_f64()
                .ok_or_else(|| "z0_ohm must be a finite positive number".to_string())?;
            if !z.is_finite() || z <= 0.0 {
                return Err(format!("z0_ohm must be finite and > 0 (got {z})"));
            }
            z
        }
        _ => 50.0,
    };

    let require_unconditional_mag = inputs
        .get("require_unconditional_mag")
        .and_then(Value::as_bool)
        .unwrap_or(false);

    let delta = s.det();
    let delta_abs = delta.abs();
    let s11_sq = s.m11.norm_sq();
    let s22_sq = s.m22.norm_sq();
    let delta_sq = delta.norm_sq();
    let s12s21_abs = (s.m12 * s.m21).abs();

    let b1 = 1.0 + s11_sq - s22_sq - delta_sq;
    let b2 = 1.0 + s22_sq - s11_sq - delta_sq;
    let c1 = s.m11 - delta * s.m22.conj();
    let c2 = s.m22 - delta * s.m11.conj();
    let d1 = s11_sq - delta_sq;
    let d2 = s22_sq - delta_sq;

    let is_unilateral = s12s21_abs < 1e-14;
    let rollett_k = if is_unilateral {
        None
    } else {
        Some((1.0 - s11_sq - s22_sq + delta_sq) / (2.0 * s12s21_abs))
    };

    // Edwards & Sinsky (1992) geometric stability factors mu (load / mu_1) and mu' (source / mu_2).
    let mu_denom = c2.abs() + s12s21_abs;
    let mu = if mu_denom > 1e-15 {
        Some((1.0 - s11_sq) / mu_denom)
    } else {
        None
    };
    let mu_prime_denom = c1.abs() + s12s21_abs;
    let mu_prime = if mu_prime_denom > 1e-15 {
        Some((1.0 - s22_sq) / mu_prime_denom)
    } else {
        None
    };

    let unconditionally_stable = if is_unilateral {
        s11_sq < 1.0 && s22_sq < 1.0
    } else {
        rollett_k.unwrap_or(0.0) > 1.0 && delta_abs < 1.0 && b1 > 0.0 && b2 > 0.0
    };

    if !unconditionally_stable {
        warnings.push(format!(
            "conditionally unstable two-port (K = {}, |Delta| = {:.4}, mu = {}): MAG is undefined; use MSG or stability circles",
            rollett_k.map(|k| format!("{k:.4}")).unwrap_or_else(|| "inf".into()),
            delta_abs,
            mu.map(|m| format!("{m:.4}")).unwrap_or_else(|| "inf".into()),
        ));
    }

    if require_unconditional_mag && !unconditionally_stable {
        return Err(format!(
            "cannot compute finite MAG: two-port is conditionally unstable (K = {}, |Delta| = {:.6}, mu = {})",
            rollett_k.map(|k| format!("{k:.6}")).unwrap_or_else(|| "inf".into()),
            delta_abs,
            mu.map(|m| format!("{m:.6}")).unwrap_or_else(|| "inf".into()),
        ));
    }

    // Passivity check: E = I - S^H S.
    let (lam_min, lam_max, unitarity_err) = s.passivity_metrics();
    let is_passive = lam_min >= -1e-11;
    let is_lossless = unitarity_err <= 1e-10;
    if !is_passive {
        warnings.push(format!(
            "active network: min eigenvalue of (I - S^H S) is {:.6e} < 0",
            lam_min
        ));
    }

    // Maximum Stable Gain (MSG) = |S21 / S12|.
    let msg_linear = if s.m12.abs() > 1e-15 {
        Some(s.m21.abs() / s.m12.abs())
    } else {
        None
    };
    let msg_db = msg_linear.and_then(lin_to_db);

    // Unilateral maximum transducer gain G_Tu,max and unilateral figure of merit U.
    let (g_tu_max_lin, g_tu_max_db, unilateral_u_mag) = if s11_sq < 1.0 && s22_sq < 1.0 {
        let gtu = s.m21.norm_sq() / ((1.0 - s11_sq) * (1.0 - s22_sq));
        let u_val = (s.m12 * s.m21 * s.m11 * s.m22).abs() / ((1.0 - s11_sq) * (1.0 - s22_sq));
        (Some(gtu), lin_to_db(gtu), Some(u_val))
    } else {
        (None, None, None)
    };

    // Simultaneous conjugate match (Gamma_Ms, Gamma_ML) and MAG (only when unconditionally stable).
    let (mag_linear, mag_db, gamma_ms, gamma_ml) = if unconditionally_stable {
        if is_unilateral {
            let gms = s.m11.conj();
            let gml = s.m22.conj();
            (g_tu_max_lin, g_tu_max_db, Some(gms), Some(gml))
        } else {
            let k = rollett_k.unwrap();
            let mag = (s.m21.abs() / s.m12.abs()) * (k - (k * k - 1.0).max(0.0).sqrt());
            let gms = if c1.abs() > 1e-15 {
                let rad = (b1 * b1 - 4.0 * c1.norm_sq()).max(0.0).sqrt();
                let num = if b1 >= 0.0 { b1 - rad } else { b1 + rad };
                C64::from_re(num).checked_div(c1.scale(2.0)).ok()
            } else {
                Some(C64::ZERO)
            };
            let gml = if c2.abs() > 1e-15 {
                let rad = (b2 * b2 - 4.0 * c2.norm_sq()).max(0.0).sqrt();
                let num = if b2 >= 0.0 { b2 - rad } else { b2 + rad };
                C64::from_re(num).checked_div(c2.scale(2.0)).ok()
            } else {
                Some(C64::ZERO)
            };
            (Some(mag), lin_to_db(mag), gms, gml)
        }
    } else {
        (None, None, None, None)
    };

    let source_circle = stability_circle(c1, d1, s12s21_abs, s.m22.abs());
    let load_circle = stability_circle(c2, d2, s12s21_abs, s.m11.abs());

    // Optional terminations (gamma_source, gamma_load) -> gamma_in, gamma_out, G_T, G_P, G_A.
    let gamma_s_opt = match inputs.get("gamma_source").filter(|v| !v.is_null()) {
        Some(v) => Some(parse_complex(v, "gamma_source")?),
        None => None,
    };
    let gamma_l_opt = match inputs.get("gamma_load").filter(|v| !v.is_null()) {
        Some(v) => Some(parse_complex(v, "gamma_load")?),
        None => None,
    };

    if let Some(gs) = gamma_s_opt {
        if gs.abs() >= 1.0 - 1e-12 {
            return Err(format!(
                "gamma_source must represent a passive source termination (|Gamma_S| < 1, got {:.6})",
                gs.abs()
            ));
        }
    }
    if let Some(gl) = gamma_l_opt {
        if gl.abs() >= 1.0 - 1e-12 {
            return Err(format!(
                "gamma_load must represent a passive load termination (|Gamma_L| < 1, got {:.6})",
                gl.abs()
            ));
        }
    }

    let g_in = match gamma_l_opt {
        Some(gl) => Some(gamma_in(s, gl)?),
        None => None,
    };
    let g_out = match gamma_s_opt {
        Some(gs) => Some(gamma_out(s, gs)?),
        None => None,
    };

    let g_p_lin = match (gamma_l_opt, g_in) {
        (Some(gl), Some(gin)) => {
            if gin.norm_sq() >= 1.0 - 1e-12 {
                warnings.push("load termination places input in unstable region (|Gamma_in| >= 1); operating gain G_P is undefined".into());
                None
            } else {
                let den = (1.0 - gin.norm_sq()) * (C64::ONE - s.m22 * gl).norm_sq();
                Some(s.m21.norm_sq() * (1.0 - gl.norm_sq()) / den)
            }
        }
        _ => None,
    };

    let g_a_lin = match (gamma_s_opt, g_out) {
        (Some(gs), Some(gout)) => {
            if gout.norm_sq() >= 1.0 - 1e-12 {
                warnings.push("source termination places output in unstable region (|Gamma_out| >= 1); available gain G_A is undefined".into());
                None
            } else {
                let den = (C64::ONE - s.m11 * gs).norm_sq() * (1.0 - gout.norm_sq());
                Some(s.m21.norm_sq() * (1.0 - gs.norm_sq()) / den)
            }
        }
        _ => None,
    };

    let g_t_lin = match (gamma_s_opt, gamma_l_opt, g_in) {
        (Some(gs), Some(gl), Some(gin)) => {
            let den = (C64::ONE - gs * gin).norm_sq() * (C64::ONE - s.m22 * gl).norm_sq();
            if den < 1e-30 {
                return Err("singular transducer gain: |1 - Gamma_S * Gamma_in| = 0 (oscillation condition)".into());
            }
            Some(s.m21.norm_sq() * (1.0 - gs.norm_sq()) * (1.0 - gl.norm_sq()) / den)
        }
        _ => None,
    };

    let terminations = if gamma_s_opt.is_some() || gamma_l_opt.is_some() {
        json!({
            "gamma_source": gamma_s_opt.map(|g| g.to_json_scaled(1.0)),
            "gamma_load": gamma_l_opt.map(|g| g.to_json_scaled(1.0)),
            "gamma_source_stable": gamma_s_opt.map(|gs| point_in_stable_region(gs, c1, d1, s12s21_abs, s.m22.abs())),
            "gamma_load_stable": gamma_l_opt.map(|gl| point_in_stable_region(gl, c2, d2, s12s21_abs, s.m11.abs())),
            "gamma_in": g_in.map(|g| g.to_json_scaled(1.0)),
            "gamma_out": g_out.map(|g| g.to_json_scaled(1.0)),
            "gt_linear": g_t_lin.map(|x| snap_zero(x, 1.0)),
            "gt_db": g_t_lin.and_then(lin_to_db).map(|x| snap_zero(x, 1.0)),
            "gp_linear": g_p_lin.map(|x| snap_zero(x, 1.0)),
            "gp_db": g_p_lin.and_then(lin_to_db).map(|x| snap_zero(x, 1.0)),
            "ga_linear": g_a_lin.map(|x| snap_zero(x, 1.0)),
            "ga_db": g_a_lin.and_then(lin_to_db).map(|x| snap_zero(x, 1.0)),
        })
    } else {
        Value::Null
    };

    let gain_circle = match inputs.get("gain_circle").filter(|v| !v.is_null()) {
        Some(spec) => Some(compute_gain_circle(s, spec, unconditionally_stable, &mut warnings)?),
        None => None,
    };

    let noise = match inputs.get("noise").filter(|v| !v.is_null()) {
        Some(nv) => Some(compute_noise_analysis(nv, z0_ohm, gamma_s_opt)?),
        None => None,
    };

    let s_frob = s.frobenius_norm();
    let delta_scale = (s_frob * s_frob).max(1.0);
    let delta_clean = delta.snap(delta_scale);

    let out = json!({
        "mode": "stability_gain",
        "z0_ohm": z0_ohm,
        "rollett_k": rollett_k.map(|x| snap_zero(x, 1.0)),
        "delta": delta_clean.to_json_scaled(delta_scale),
        "delta_mag": snap_zero(delta_clean.abs(), delta_scale),
        "b1": snap_zero(b1, 1.0),
        "b2": snap_zero(b2, 1.0),
        "mu": mu.map(|x| snap_zero(x, 1.0)),
        "mu_prime": mu_prime.map(|x| snap_zero(x, 1.0)),
        "unconditionally_stable": unconditionally_stable,
        "is_unilateral": is_unilateral,
        "source_stability_circle": source_circle,
        "load_stability_circle": load_circle,
        "gamma_match_source": gamma_ms.map(|g| g.to_json_scaled(1.0)),
        "gamma_match_load": gamma_ml.map(|g| g.to_json_scaled(1.0)),
        "mag_linear": mag_linear.map(|x| snap_zero(x, 1.0)),
        "mag_db": mag_db.map(|x| snap_zero(x, 1.0)),
        "msg_linear": msg_linear.map(|x| snap_zero(x, 1.0)),
        "msg_db": msg_db.map(|x| snap_zero(x, 1.0)),
        "unilateral_max_gain_linear": g_tu_max_lin.map(|x| snap_zero(x, 1.0)),
        "unilateral_max_gain_db": g_tu_max_db.map(|x| snap_zero(x, 1.0)),
        "unilateral_figure_of_merit": unilateral_u_mag.map(|x| snap_zero(x, 1.0)),
        "terminations": terminations,
        "gain_circle": gain_circle,
        "noise": noise,
        "is_passive": is_passive,
        "is_lossless": is_lossless,
        "unitarity_error": snap_zero(unitarity_err, 1.0),
        "passivity_min_eig": snap_zero(lam_min, 1.0),
        "passivity_max_eig": snap_zero(lam_max, 1.0),
        // Flattened convenience scalars for selftests & downstream piping
        "gt_db": g_t_lin.and_then(lin_to_db).map(|x| snap_zero(x, 1.0)),
        "gp_db": g_p_lin.and_then(lin_to_db).map(|x| snap_zero(x, 1.0)),
        "ga_db": g_a_lin.and_then(lin_to_db).map(|x| snap_zero(x, 1.0)),
    });

    Ok((out, warnings))
}
