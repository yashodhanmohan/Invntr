use crate::complex::{db_to_lin, lin_to_db, parse_complex, snap_zero, Mat2, C64};
use serde_json::{json, Value};

pub fn gamma_in(s: Mat2, gamma_l: C64) -> Result<C64, String> {
    let denom = C64::ONE - s.m22 * gamma_l;
    if denom.abs() < 1e-14 {
        return Err("singular input reflection: 1 - S22 * Gamma_L = 0".into());
    }
    let delta = s.det();
    (s.m11 - delta * gamma_l).checked_div(denom)
}

pub fn gamma_out(s: Mat2, gamma_s: C64) -> Result<C64, String> {
    let denom = C64::ONE - s.m11 * gamma_s;
    if denom.abs() < 1e-14 {
        return Err("singular output reflection: 1 - S11 * Gamma_S = 0".into());
    }
    let delta = s.det();
    (s.m22 - delta * gamma_s).checked_div(denom)
}

fn closest_to_origin(center: C64, radius: f64) -> C64 {
    let mag = center.abs();
    if mag < 1e-15 {
        C64::from_re(radius)
    } else {
        let dir = center.scale(1.0 / mag);
        center - dir.scale(radius)
    }
}

/// Compute constant operating, available, or unilateral power gain circle.
pub fn compute_gain_circle(
    s: Mat2,
    spec: &Value,
    unconditionally_stable: bool,
    warnings: &mut Vec<String>,
) -> Result<Value, String> {
    let obj = spec
        .as_object()
        .ok_or_else(|| "gain_circle must be a JSON object with 'type' and 'gain_db'".to_string())?;
    let kind = obj
        .get("type")
        .and_then(Value::as_str)
        .ok_or_else(|| {
            "gain_circle.type must be one of 'operating', 'available', 'unilateral_input', 'unilateral_output'".to_string()
        })?;
    let gain_db = obj
        .get("gain_db")
        .and_then(Value::as_f64)
        .ok_or_else(|| "gain_circle.gain_db must be a finite number".to_string())?;
    if !gain_db.is_finite() {
        return Err("gain_circle.gain_db must be finite".into());
    }
    let g_lin = db_to_lin(gain_db);
    if !g_lin.is_finite() || g_lin <= 0.0 {
        return Err("gain_circle.gain_db produced non-positive linear gain".into());
    }

    match kind {
        "operating" | "available" => {
            let s21_sq = s.m21.norm_sq();
            if s21_sq < 1e-30 {
                return Err(format!(
                    "{kind} gain circle undefined because |S21| = 0"
                ));
            }
            let g_norm = g_lin / s21_sq;
            let delta = s.det();
            let d1 = s.m11.norm_sq() - delta.norm_sq();
            let d2 = s.m22.norm_sq() - delta.norm_sq();
            let c1 = s.m11 - delta * s.m22.conj();
            let c2 = s.m22 - delta * s.m11.conj();
            let s12s21_sq = (s.m12 * s.m21).norm_sq();
            let k_term = 1.0 - s.m11.norm_sq() - s.m22.norm_sq() + delta.norm_sq();
            let disc = g_norm * g_norm * s12s21_sq - g_norm * k_term + 1.0;

            if disc < -1e-10 {
                return Err(format!(
                    "{kind} gain {gain_db:.4} dB is unachievable (discriminant = {disc:.6e} < 0; exceeds MAG)"
                ));
            }
            let disc_clamped = disc.max(0.0);

            let (c_term, d_term, plane) = if kind == "operating" {
                (c2, d2, "gamma_l")
            } else {
                (c1, d1, "gamma_s")
            };
            let denom = 1.0 + g_norm * d_term;
            if denom.abs() < 1e-14 {
                return Err(format!(
                    "{kind} gain circle is degenerate (1 + g*D = {:.3e})",
                    denom
                ));
            }
            let center = c_term.conj().scale(g_norm / denom);
            let radius = disc_clamped.sqrt() / denom.abs();
            let min_gamma = closest_to_origin(center, radius);
            if !unconditionally_stable {
                warnings.push(format!(
                    "{kind} gain circle computed for a conditionally stable network: verify chosen termination lies inside the stable region"
                ));
            }
            if min_gamma.abs() >= 1.0 - 1e-12 && unconditionally_stable {
                return Err(format!(
                    "{kind} gain circle has no passive termination inside |Gamma| < 1"
                ));
            }
            let paired = if kind == "operating" {
                gamma_in(s, min_gamma).ok().map(|g| g.conj().to_json_scaled(1.0))
            } else {
                gamma_out(s, min_gamma).ok().map(|g| g.conj().to_json_scaled(1.0))
            };

            Ok(json!({
                "type": kind,
                "plane": plane,
                "gain_db": snap_zero(gain_db, 1.0),
                "gain_linear": snap_zero(g_lin, 1.0),
                "normalized_gain": snap_zero(g_norm, 1.0),
                "center": center.to_json_scaled(1.0),
                "radius": snap_zero(radius, 1.0),
                "closest_to_origin": min_gamma.to_json_scaled(1.0),
                "paired_conjugate_match": paired,
            }))
        }
        "unilateral_input" | "unilateral_output" => {
            if s.m12.abs() > 1e-10 {
                warnings.push(format!(
                    "unilateral gain circle requested for bilateral network (|S12| = {:.4e}); unilateral approximation ignores reverse feedback",
                    s.m12.abs()
                ));
            }
            let (sii, plane) = if kind == "unilateral_input" {
                (s.m11, "gamma_s")
            } else {
                (s.m22, "gamma_l")
            };
            let sii_sq = sii.norm_sq();
            if sii_sq >= 1.0 - 1e-14 {
                return Err(format!(
                    "{kind} gain circle requires |Sii| < 1 for passive stability (got |Sii| = {:.6})",
                    sii.abs()
                ));
            }
            let g_max = 1.0 / (1.0 - sii_sq);
            let g_norm = g_lin * (1.0 - sii_sq);
            if g_norm > 1.0 + 1e-10 {
                let g_max_db = lin_to_db(g_max).unwrap_or(0.0);
                return Err(format!(
                    "{kind} gain {gain_db:.4} dB exceeds unilateral maximum {g_max_db:.4} dB"
                ));
            }
            let g_clamped = g_norm.min(1.0);
            let denom = 1.0 - (1.0 - g_clamped) * sii_sq;
            let center = sii.conj().scale(g_clamped / denom);
            let radius = (1.0 - g_clamped).max(0.0).sqrt() * (1.0 - sii_sq) / denom;
            let min_gamma = closest_to_origin(center, radius);

            Ok(json!({
                "type": kind,
                "plane": plane,
                "gain_db": snap_zero(gain_db, 1.0),
                "gain_linear": snap_zero(g_lin, 1.0),
                "normalized_gain": snap_zero(g_clamped, 1.0),
                "max_unilateral_stage_gain_db": lin_to_db(g_max).map(|x| snap_zero(x, 1.0)),
                "center": center.to_json_scaled(1.0),
                "radius": snap_zero(radius, 1.0),
                "closest_to_origin": min_gamma.to_json_scaled(1.0),
            }))
        }
        other => Err(format!(
            "unsupported gain_circle.type '{other}'; expected operating, available, unilateral_input, or unilateral_output"
        )),
    }
}

/// Compute noise figure at optional gamma_s and constant noise figure circle for target_f_db >= f_min_db.
pub fn compute_noise_analysis(
    noise_val: &Value,
    z0_ohm: f64,
    gamma_s_opt: Option<C64>,
) -> Result<Value, String> {
    let obj = noise_val
        .as_object()
        .ok_or_else(|| "noise must be a JSON object with f_min_db, gamma_opt, and rn_ohm (or rn_norm)".to_string())?;

    let f_min_db = obj
        .get("f_min_db")
        .and_then(Value::as_f64)
        .ok_or_else(|| "noise.f_min_db must be a finite number >= 0".to_string())?;
    if !f_min_db.is_finite() || f_min_db < 0.0 {
        return Err(format!(
            "noise.f_min_db must be finite and >= 0 dB (got {f_min_db})"
        ));
    }
    let f_min = db_to_lin(f_min_db);

    let rn_ohm_opt = obj.get("rn_ohm").and_then(Value::as_f64);
    let rn_norm_opt = obj.get("rn_norm").and_then(Value::as_f64);
    let (rn_norm, rn_ohm) = match (rn_ohm_opt, rn_norm_opt) {
        (Some(ro), None) => {
            if !ro.is_finite() || ro <= 0.0 {
                return Err(format!("noise.rn_ohm must be finite and > 0 (got {ro})"));
            }
            (ro / z0_ohm, ro)
        }
        (None, Some(rn)) => {
            if !rn.is_finite() || rn <= 0.0 {
                return Err(format!("noise.rn_norm must be finite and > 0 (got {rn})"));
            }
            (rn, rn * z0_ohm)
        }
        (Some(_), Some(_)) => {
            return Err("noise: specify either 'rn_ohm' or 'rn_norm', not both".into());
        }
        (None, None) => {
            return Err("noise: requires either 'rn_ohm' or 'rn_norm' (> 0)".into());
        }
    };

    let gamma_opt = parse_complex(
        obj.get("gamma_opt")
            .ok_or_else(|| "noise.gamma_opt is required".to_string())?,
        "noise.gamma_opt",
    )?;
    if gamma_opt.abs() >= 1.0 - 1e-12 {
        return Err(format!(
            "noise.gamma_opt must lie inside the passive Smith chart (|Gamma_opt| < 1, got {:.6})",
            gamma_opt.abs()
        ));
    }

    let one_plus_opt_sq = (C64::ONE + gamma_opt).norm_sq();
    let f_at_gamma_s = if let Some(gs) = gamma_s_opt {
        if gs.abs() >= 1.0 - 1e-12 {
            return Err(format!(
                "gamma_source must satisfy |Gamma_S| < 1 for noise figure calculation (got {:.6})",
                gs.abs()
            ));
        }
        let f_lin = f_min
            + 4.0 * rn_norm * (gs - gamma_opt).norm_sq()
                / ((1.0 - gs.norm_sq()) * one_plus_opt_sq);
        Some(json!({
            "f_linear": snap_zero(f_lin, 1.0),
            "f_db": lin_to_db(f_lin).map(|x| snap_zero(x, 1.0)),
        }))
    } else {
        None
    };

    let circle = if let Some(tf_val) = obj.get("target_f_db").filter(|v| !v.is_null()) {
        let tf_db = tf_val
            .as_f64()
            .ok_or_else(|| "noise.target_f_db must be a finite number".to_string())?;
        if !tf_db.is_finite() {
            return Err("noise.target_f_db must be finite".into());
        }
        if tf_db < f_min_db - 1e-12 {
            return Err(format!(
                "noise.target_f_db ({tf_db:.4} dB) cannot be less than f_min_db ({f_min_db:.4} dB)"
            ));
        }
        let f_target = db_to_lin(tf_db.max(f_min_db));
        let n_param = ((f_target - f_min).max(0.0) * one_plus_opt_sq) / (4.0 * rn_norm);
        let center = gamma_opt.scale(1.0 / (1.0 + n_param));
        let radius = (n_param * n_param + n_param * (1.0 - gamma_opt.norm_sq()))
            .max(0.0)
            .sqrt()
            / (1.0 + n_param);
        Some(json!({
            "target_f_db": snap_zero(tf_db, 1.0),
            "target_f_linear": snap_zero(f_target, 1.0),
            "noise_circle_n": snap_zero(n_param, 1.0),
            "center": center.to_json_scaled(1.0),
            "radius": snap_zero(radius, 1.0),
        }))
    } else {
        None
    };

    Ok(json!({
        "f_min_db": snap_zero(f_min_db, 1.0),
        "f_min_linear": snap_zero(f_min, 1.0),
        "rn_ohm": snap_zero(rn_ohm, z0_ohm),
        "rn_norm": snap_zero(rn_norm, 1.0),
        "gamma_opt": gamma_opt.to_json_scaled(1.0),
        "at_gamma_source": f_at_gamma_s,
        "circle": circle,
    }))
}
