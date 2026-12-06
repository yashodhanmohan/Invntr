use crate::complex::{clean_zero, lin_to_db, parse_complex, parse_mat2, snap_zero, Mat2, C64};
use crate::convert::{renormalize_s, s_from_abcd, validate_z0};
use serde_json::{json, Value};
use std::f64::consts::{LN_10, PI};

const C0_MPS: f64 = 299_792_458.0;

/// Redheffer star product of two 2-port scattering matrices at a common real reference impedance.
pub fn redheffer_star(a: Mat2, b: Mat2) -> Result<Mat2, String> {
    let denom = C64::ONE - a.m22 * b.m11;
    if !denom.is_finite() || denom.abs() < 1e-14 {
        return Err(format!(
            "singular Redheffer cascade: internal resonance 1 - S22_A * S11_B = {:.3e}",
            denom.abs()
        ));
    }
    let s11 = a.m11 + (a.m12 * b.m11 * a.m21).checked_div(denom)?;
    let s12 = (a.m12 * b.m12).checked_div(denom)?;
    let s21 = (b.m21 * a.m21).checked_div(denom)?;
    let s22 = b.m22 + (b.m21 * a.m22 * b.m12).checked_div(denom)?;
    Ok(Mat2::new(s11, s12, s21, s22))
}

fn opt_f64(obj: &serde_json::Map<String, Value>, key: &str, ctx: &str) -> Result<Option<f64>, String> {
    match obj.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => {
            let x = v
                .as_f64()
                .ok_or_else(|| format!("{ctx}.{key}: expected a finite number"))?;
            if !x.is_finite() {
                return Err(format!("{ctx}.{key}: value must be finite"));
            }
            Ok(Some(x))
        }
    }
}

fn build_block_s(
    block: &Value,
    idx: usize,
    z0_sys: f64,
    global_freq_hz: Option<f64>,
    warnings: &mut Vec<String>,
) -> Result<(Mat2, Value), String> {
    let ctx = format!("blocks[{idx}]");
    let obj = block
        .as_object()
        .ok_or_else(|| format!("{ctx}: expected JSON object"))?;
    let kind = obj
        .get("type")
        .and_then(Value::as_str)
        .ok_or_else(|| {
            format!(
                "{ctx}: missing string field 'type' (expected s_matrix, tline, series_z, shunt_y, attenuator_t, attenuator_pi, or transformer)"
            )
        })?;

    let z0c = C64::from_re(z0_sys);

    match kind {
        "s_matrix" => {
            let mval = obj
                .get("matrix")
                .ok_or_else(|| format!("{ctx}: s_matrix block requires 'matrix'"))?;
            let mut s = parse_mat2(mval, &format!("{ctx}.matrix"))?;
            let z01 = match obj.get("z0_port1") {
                Some(v) if !v.is_null() => parse_complex(v, &format!("{ctx}.z0_port1"))?,
                _ => z0c,
            };
            let z02 = match obj.get("z0_port2") {
                Some(v) if !v.is_null() => parse_complex(v, &format!("{ctx}.z0_port2"))?,
                _ => z01,
            };
            validate_z0(z01, &format!("{ctx}.z0_port1"))?;
            validate_z0(z02, &format!("{ctx}.z0_port2"))?;
            if z01.im.abs() > 1e-12 || z02.im.abs() > 1e-12 {
                warnings.push(format!(
                    "{ctx}: complex reference impedance detected on s_matrix block: renormalizing to real Z0 = {z0_sys} ohm under Kurokawa (1965) / Frickey (1994) power-wave convention (S_kk = 0 at conjugate match Z_L = Z0k*; per Marks & Williams 1995, direct S-cascade requires conjugate interface impedances)"
                ));
            }
            if (z01 - z0c).abs() > 1e-14 || (z02 - z0c).abs() > 1e-14 {
                s = renormalize_s(s, z01, z02, z0c, z0c)?;
            }
            Ok((s, json!({"index": idx, "type": "s_matrix"})))
        }
        "tline" => {
            let zc = match obj.get("zc_ohm") {
                Some(v) if !v.is_null() => parse_complex(v, &format!("{ctx}.zc_ohm"))?,
                _ => z0c,
            };
            validate_z0(zc, &format!("{ctx}.zc_ohm"))?;

            let theta_deg_opt = opt_f64(obj, "theta_deg", &ctx)?;
            let length_m_opt = opt_f64(obj, "length_m", &ctx)?;

            let (alpha_l, beta_l) = match (theta_deg_opt, length_m_opt) {
                (Some(theta_deg), None) => {
                    let alpha_np = opt_f64(obj, "alpha_l_np", &ctx)?;
                    let loss_db = opt_f64(obj, "loss_db", &ctx)?;
                    if alpha_np.is_some() && loss_db.is_some() {
                        return Err(format!(
                            "{ctx}: specify either 'alpha_l_np' or 'loss_db', not both"
                        ));
                    }
                    let al = if let Some(a) = alpha_np {
                        if a < 0.0 {
                            return Err(format!("{ctx}.alpha_l_np must be >= 0"));
                        }
                        a
                    } else if let Some(db) = loss_db {
                        if db < 0.0 {
                            return Err(format!("{ctx}.loss_db must be >= 0"));
                        }
                        db * LN_10 / 20.0
                    } else {
                        0.0
                    };
                    (al, theta_deg * PI / 180.0)
                }
                (None, Some(length_m)) => {
                    if length_m < 0.0 {
                        return Err(format!("{ctx}.length_m must be >= 0"));
                    }
                    let freq = opt_f64(obj, "frequency_hz", &ctx)?
                        .or(global_freq_hz)
                        .ok_or_else(|| {
                            format!(
                                "{ctx}: physical tline ('length_m') requires 'frequency_hz' on the block or top-level inputs"
                            )
                        })?;
                    if freq <= 0.0 {
                        return Err(format!("{ctx}.frequency_hz must be > 0"));
                    }
                    let vp_opt = opt_f64(obj, "phase_velocity_mps", &ctx)?;
                    let er_opt = opt_f64(obj, "er_eff", &ctx)?;
                    if vp_opt.is_some() && er_opt.is_some() {
                        return Err(format!(
                            "{ctx}: specify either 'phase_velocity_mps' or 'er_eff', not both"
                        ));
                    }
                    let vp = if let Some(v) = vp_opt {
                        if v <= 0.0 {
                            return Err(format!("{ctx}.phase_velocity_mps must be > 0"));
                        }
                        v
                    } else if let Some(er) = er_opt {
                        if er <= 0.0 {
                            return Err(format!("{ctx}.er_eff must be > 0"));
                        }
                        C0_MPS / er.sqrt()
                    } else {
                        C0_MPS
                    };
                    let alpha_np_m = opt_f64(obj, "alpha_np_per_m", &ctx)?;
                    let alpha_db_m = opt_f64(obj, "alpha_db_per_m", &ctx)?;
                    if alpha_np_m.is_some() && alpha_db_m.is_some() {
                        return Err(format!(
                            "{ctx}: specify either 'alpha_np_per_m' or 'alpha_db_per_m', not both"
                        ));
                    }
                    let alpha_per_m = if let Some(a) = alpha_np_m {
                        if a < 0.0 {
                            return Err(format!("{ctx}.alpha_np_per_m must be >= 0"));
                        }
                        a
                    } else if let Some(db) = alpha_db_m {
                        if db < 0.0 {
                            return Err(format!("{ctx}.alpha_db_per_m must be >= 0"));
                        }
                        db * LN_10 / 20.0
                    } else {
                        0.0
                    };
                    (alpha_per_m * length_m, 2.0 * PI * freq * length_m / vp)
                }
                (Some(_), Some(_)) => {
                    return Err(format!(
                        "{ctx}: tline accepts either 'theta_deg' or 'length_m', not both"
                    ));
                }
                (None, None) => {
                    return Err(format!(
                        "{ctx}: tline requires either 'theta_deg' or 'length_m'"
                    ));
                }
            };

            let gl = C64::new(alpha_l, beta_l);
            let ch = gl.cosh();
            let sh = gl.sinh();
            let abcd = Mat2::new(ch, zc * sh, sh.checked_div(zc)?, ch);
            let s = s_from_abcd(abcd, z0c, z0c)?;
            Ok((
                s,
                json!({
                    "index": idx,
                    "type": "tline",
                    "zc_ohm": zc.to_json(),
                    "alpha_l_np": clean_zero(alpha_l),
                    "theta_deg": clean_zero(beta_l * 180.0 / PI),
                }),
            ))
        }
        "series_z" => {
            let zv = obj
                .get("z_ohm")
                .ok_or_else(|| format!("{ctx}: series_z block requires 'z_ohm'"))?;
            let zs = parse_complex(zv, &format!("{ctx}.z_ohm"))?;
            if zs.re < -1e-12 {
                warnings.push(format!(
                    "{ctx}: series_z has negative resistance Re(Z) = {:.6e} ohm (active element)",
                    zs.re
                ));
            }
            let abcd = Mat2::new(C64::ONE, zs, C64::ZERO, C64::ONE);
            let s = s_from_abcd(abcd, z0c, z0c)?;
            Ok((
                s,
                json!({
                    "index": idx,
                    "type": "series_z",
                    "z_ohm": zs.to_json(),
                }),
            ))
        }
        "shunt_y" => {
            let y_opt = obj.get("y_per_ohm").filter(|v| !v.is_null());
            let z_opt = obj.get("z_ohm").filter(|v| !v.is_null());
            let yp = match (y_opt, z_opt) {
                (Some(yv), None) => parse_complex(yv, &format!("{ctx}.y_per_ohm"))?,
                (None, Some(zv)) => parse_complex(zv, &format!("{ctx}.z_ohm"))?.inv()?,
                (Some(_), Some(_)) => {
                    return Err(format!(
                        "{ctx}: shunt_y accepts either 'y_per_ohm' or 'z_ohm', not both"
                    ));
                }
                (None, None) => {
                    return Err(format!(
                        "{ctx}: shunt_y requires 'y_per_ohm' or 'z_ohm'"
                    ));
                }
            };
            if yp.re < -1e-12 {
                warnings.push(format!(
                    "{ctx}: shunt_y has negative conductance Re(Y) = {:.6e} 1/ohm (active element)",
                    yp.re
                ));
            }
            let abcd = Mat2::new(C64::ONE, C64::ZERO, yp, C64::ONE);
            let s = s_from_abcd(abcd, z0c, z0c)?;
            Ok((
                s,
                json!({
                    "index": idx,
                    "type": "shunt_y",
                    "y_per_ohm": yp.to_json(),
                }),
            ))
        }
        "attenuator_t" | "attenuator_pi" => {
            let atten_db = opt_f64(obj, "attenuation_db", &ctx)?
                .ok_or_else(|| format!("{ctx}: {kind} requires 'attenuation_db' >= 0"))?;
            if atten_db < 0.0 {
                return Err(format!("{ctx}.attenuation_db must be >= 0 (got {atten_db})"));
            }
            let z_match = opt_f64(obj, "z_match_ohm", &ctx)?.unwrap_or(z0_sys);
            if z_match <= 0.0 {
                return Err(format!("{ctx}.z_match_ohm must be > 0 (got {z_match})"));
            }
            let k = libm::pow(10.0, atten_db / 20.0);
            if (k - 1.0).abs() < 1e-14 {
                let s = Mat2::new(C64::ZERO, C64::ONE, C64::ONE, C64::ZERO);
                return Ok((
                    s,
                    json!({
                        "index": idx,
                        "type": kind,
                        "attenuation_db": 0.0,
                        "z_match_ohm": z_match,
                        "r_series_ohm": 0.0,
                        "r_shunt_ohm": Value::Null,
                    }),
                ));
            }
            let (abcd, r_series, r_shunt) = if kind == "attenuator_t" {
                let r1 = z_match * (k - 1.0) / (k + 1.0);
                let r2 = z_match * 2.0 * k / (k * k - 1.0);
                let m_ser = Mat2::new(C64::ONE, C64::from_re(r1), C64::ZERO, C64::ONE);
                let m_sh = Mat2::new(C64::ONE, C64::ZERO, C64::from_re(1.0 / r2), C64::ONE);
                (m_ser.mul(m_sh).mul(m_ser), r1, r2)
            } else {
                let r1 = z_match * (k + 1.0) / (k - 1.0);
                let r2 = z_match * (k * k - 1.0) / (2.0 * k);
                let m_sh = Mat2::new(C64::ONE, C64::ZERO, C64::from_re(1.0 / r1), C64::ONE);
                let m_ser = Mat2::new(C64::ONE, C64::from_re(r2), C64::ZERO, C64::ONE);
                (m_sh.mul(m_ser).mul(m_sh), r2, r1)
            };
            let s = s_from_abcd(abcd, z0c, z0c)?;
            Ok((
                s,
                json!({
                    "index": idx,
                    "type": kind,
                    "attenuation_db": clean_zero(atten_db),
                    "z_match_ohm": z_match,
                    "r_series_ohm": clean_zero(r_series),
                    "r_shunt_ohm": clean_zero(r_shunt),
                }),
            ))
        }
        "transformer" => {
            let n = opt_f64(obj, "turns_ratio", &ctx)?
                .ok_or_else(|| format!("{ctx}: transformer requires nonzero 'turns_ratio' n (V1 = n V2)"))?;
            if n.abs() < 1e-12 {
                return Err(format!("{ctx}.turns_ratio must be nonzero"));
            }
            let abcd = Mat2::new(C64::from_re(n), C64::ZERO, C64::ZERO, C64::from_re(1.0 / n));
            let s = s_from_abcd(abcd, z0c, z0c)?;
            Ok((
                s,
                json!({
                    "index": idx,
                    "type": "transformer",
                    "turns_ratio": n,
                }),
            ))
        }
        other => Err(format!(
            "{ctx}: unsupported block type '{other}' (expected s_matrix, tline, series_z, shunt_y, attenuator_t, attenuator_pi, or transformer)"
        )),
    }
}

pub fn run_cascade(inputs: &Value) -> Result<(Value, Vec<String>), String> {
    let mut warnings = Vec::new();
    let z0_sys = match inputs.get("z0_ohm") {
        Some(v) if !v.is_null() => {
            let z = v
                .as_f64()
                .ok_or_else(|| "z0_ohm must be a finite positive real number".to_string())?;
            if !z.is_finite() || z <= 0.0 {
                return Err(format!("z0_ohm must be finite and > 0 (got {z})"));
            }
            z
        }
        _ => 50.0,
    };

    let global_freq_hz = match inputs.get("frequency_hz") {
        Some(v) if !v.is_null() => {
            let f = v
                .as_f64()
                .ok_or_else(|| "frequency_hz must be a finite positive number".to_string())?;
            if !f.is_finite() || f <= 0.0 {
                return Err(format!("frequency_hz must be finite and > 0 (got {f})"));
            }
            Some(f)
        }
        _ => None,
    };

    let blocks = inputs
        .get("blocks")
        .and_then(Value::as_array)
        .ok_or_else(|| "mode 'cascade' requires a non-empty 'blocks' array".to_string())?;
    if blocks.is_empty() {
        return Err("mode 'cascade' requires at least one block in 'blocks'".into());
    }

    let mut acc = Mat2::new(C64::ZERO, C64::ONE, C64::ONE, C64::ZERO);
    let mut summaries = Vec::with_capacity(blocks.len());

    for (idx, block) in blocks.iter().enumerate() {
        let (s_blk, summary) = build_block_s(block, idx, z0_sys, global_freq_hz, &mut warnings)?;
        acc = redheffer_star(acc, s_blk)?;
        summaries.push(summary);
    }

    let (lam_min, lam_max, unitarity_err) = acc.passivity_metrics();
    let is_passive = lam_min >= -1e-11;
    let is_lossless = unitarity_err <= 1e-10;
    let is_reciprocal = (acc.m12 - acc.m21).abs() <= 1e-11;
    if !is_passive {
        warnings.push(format!(
            "active cascaded network: min eigenvalue of (I - S^H S) is {:.6e} < 0",
            lam_min
        ));
    }

    let acc_clean = acc.snap(1.0);
    let s11_mag = snap_zero(acc_clean.m11.abs(), 1.0);
    let s21_mag = snap_zero(acc_clean.m21.abs(), 1.0);
    let s12_mag = snap_zero(acc_clean.m12.abs(), 1.0);
    let s22_mag = snap_zero(acc_clean.m22.abs(), 1.0);

    let return_loss_in_db = lin_to_db(s11_mag * s11_mag).map(|x| snap_zero(-x, 1.0));
    let return_loss_out_db = lin_to_db(s22_mag * s22_mag).map(|x| snap_zero(-x, 1.0));
    let insertion_loss_db = lin_to_db(s21_mag * s21_mag).map(|x| snap_zero(-x, 1.0));

    let out = json!({
        "mode": "cascade",
        "z0_ohm": z0_sys,
        "block_count": blocks.len(),
        "s_matrix": acc_clean.to_json_prefixed_scaled("s11", "s12", "s21", "s22", 1.0),
        "s11_mag": s11_mag,
        "s11_deg": if s11_mag == 0.0 { 0.0 } else { snap_zero(acc_clean.m11.arg_deg(), 1.0) },
        "s21_mag": s21_mag,
        "s21_deg": if s21_mag == 0.0 { 0.0 } else { snap_zero(acc_clean.m21.arg_deg(), 1.0) },
        "s12_mag": s12_mag,
        "s12_deg": if s12_mag == 0.0 { 0.0 } else { snap_zero(acc_clean.m12.arg_deg(), 1.0) },
        "s22_mag": s22_mag,
        "s22_deg": if s22_mag == 0.0 { 0.0 } else { snap_zero(acc_clean.m22.arg_deg(), 1.0) },
        "return_loss_in_db": return_loss_in_db,
        "return_loss_out_db": return_loss_out_db,
        "insertion_loss_db": insertion_loss_db,
        "is_passive": is_passive,
        "is_lossless": is_lossless,
        "is_reciprocal": is_reciprocal,
        "unitarity_error": snap_zero(unitarity_err, 1.0),
        "passivity_min_eig": snap_zero(lam_min, 1.0),
        "passivity_max_eig": snap_zero(lam_max, 1.0),
        "blocks_summary": summaries,
    });

    Ok((out, warnings))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quarter_wave_transformer_and_ideal_transformer_are_unitary() {
        // Two cascaded quarter-wave sections of identical Zc = 70.710678 ohm = half-wave = transparent!
        let inp = json!({
            "mode": "cascade",
            "z0_ohm": 50.0,
            "blocks": [
                {"type": "tline", "zc_ohm": 70.71067811865476, "theta_deg": 90.0},
                {"type": "tline", "zc_ohm": 70.71067811865476, "theta_deg": 90.0}
            ]
        });
        let (out, warnings) = run_cascade(&inp).unwrap();
        assert!(warnings.is_empty());
        assert!(out["s11_mag"].as_f64().unwrap() < 1e-13);
        assert!((out["s21_mag"].as_f64().unwrap() - 1.0).abs() < 1e-13);
        assert!(out["is_lossless"].as_bool().unwrap());
        assert!(out["unitarity_error"].as_f64().unwrap() < 1e-13);
    }

    #[test]
    fn matched_t_and_pi_attenuators_cascade_additively() {
        let inp = json!({
            "mode": "cascade",
            "z0_ohm": 50.0,
            "blocks": [
                {"type": "attenuator_t", "attenuation_db": 6.0},
                {"type": "attenuator_pi", "attenuation_db": 10.0}
            ]
        });
        let (out, warnings) = run_cascade(&inp).unwrap();
        assert!(warnings.is_empty());
        assert!(out["s11_mag"].as_f64().unwrap() < 1e-13);
        assert!((out["insertion_loss_db"].as_f64().unwrap() - 16.0).abs() < 1e-12);
        assert!(out["is_passive"].as_bool().unwrap());
        assert!(!out["is_lossless"].as_bool().unwrap());
    }

    #[test]
    fn redheffer_matches_direct_abcd_product() {
        // Series Z + shunt Y + transformer + lossy tline
        let inp = json!({
            "mode": "cascade",
            "z0_ohm": 50.0,
            "blocks": [
                {"type": "series_z", "z_ohm": {"re": 10.0, "im": 25.0}},
                {"type": "shunt_y", "y_per_ohm": {"re": 0.005, "im": -0.015}},
                {"type": "transformer", "turns_ratio": 1.5},
                {"type": "tline", "zc_ohm": 75.0, "theta_deg": 60.0, "loss_db": 1.2}
            ]
        });
        let (out, _) = run_cascade(&inp).unwrap();
        // Independently multiply ABCD matrices.
        let z0 = C64::from_re(50.0);
        let m1 = Mat2::new(C64::ONE, C64::new(10.0, 25.0), C64::ZERO, C64::ONE);
        let m2 = Mat2::new(C64::ONE, C64::ZERO, C64::new(0.005, -0.015), C64::ONE);
        let m3 = Mat2::new(C64::from_re(1.5), C64::ZERO, C64::ZERO, C64::from_re(1.0 / 1.5));
        let gl = C64::new(1.2 * LN_10 / 20.0, 60.0 * PI / 180.0);
        let m4 = Mat2::new(gl.cosh(), gl.sinh().scale(75.0), gl.sinh().scale(1.0 / 75.0), gl.cosh());
        let s_ref = s_from_abcd(m1.mul(m2).mul(m3).mul(m4), z0, z0).unwrap();

        assert!((out["s11_mag"].as_f64().unwrap() - s_ref.m11.abs()).abs() < 1e-12);
        assert!((out["s21_mag"].as_f64().unwrap() - s_ref.m21.abs()).abs() < 1e-12);
        assert!((out["s12_mag"].as_f64().unwrap() - s_ref.m12.abs()).abs() < 1e-12);
        assert!((out["s22_mag"].as_f64().unwrap() - s_ref.m22.abs()).abs() < 1e-12);
    }

    #[test]
    fn s_matrix_block_with_complex_z0_emits_warning() {
        let inp = json!({
            "mode": "cascade",
            "z0_ohm": 50.0,
            "blocks": [
                {
                    "type": "s_matrix",
                    "z0_port1": {"re": 50.0, "im": 20.0},
                    "z0_port2": 50.0,
                    "matrix": {"s11": 0.0, "s12": 1.0, "s21": 1.0, "s22": 0.0}
                }
            ]
        });
        let (out, warnings) = run_cascade(&inp).unwrap();
        assert!(
            warnings.iter().any(|w| w.contains("complex reference impedance") && w.contains("Kurokawa")),
            "expected complex reference impedance warning in cascade, got: {warnings:?}"
        );
        assert!(out["is_lossless"].as_bool().unwrap());
    }
}
