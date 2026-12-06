use crate::complex::{parse_complex, parse_mat2, snap_zero, Mat2, C64};
use serde_json::{json, Value};

/// Validate complex reference impedance: Re(Z0) > 0 is required for Kurokawa (1965) power waves.
pub fn validate_z0(z0: C64, label: &str) -> Result<f64, String> {
    if !z0.is_finite() {
        return Err(format!("{label}: reference impedance must be finite"));
    }
    if z0.re <= 1e-15 {
        return Err(format!(
            "{label}: reference impedance must satisfy Re(Z0) > 0 for power-wave definitions (got Re(Z0) = {:.6e} ohm)",
            z0.re
        ));
    }
    Ok(z0.re)
}

/// Kurokawa (1965) power-wave S-matrix from Z-matrix for arbitrary complex Z01, Z02 (Re(Z0k) > 0).
/// S = K_R^{-1} (Z - G^H) (Z + G)^{-1} K_R, where G = diag(Z01, Z02), K_R = diag(sqrt(R01), sqrt(R02)).
pub fn s_from_z(z: Mat2, z01: C64, z02: C64) -> Result<Mat2, String> {
    let r1 = validate_z0(z01, "z0_port1")?;
    let r2 = validate_z0(z02, "z0_port2")?;
    let g = Mat2::diag(z01, z02);
    let g_conj = Mat2::diag(z01.conj(), z02.conj());
    let kr = Mat2::diag(C64::from_re(r1.sqrt()), C64::from_re(r2.sqrt()));
    let kr_inv = Mat2::diag(C64::from_re(1.0 / r1.sqrt()), C64::from_re(1.0 / r2.sqrt()));
    let inv_sum = z.add(g).inv("Z -> S conversion (Z + Z0 is singular)")?;
    Ok(kr_inv.mul(z.sub(g_conj)).mul(inv_sum).mul(kr))
}

/// Impedance matrix Z from Kurokawa power-wave S-matrix for arbitrary complex Z01, Z02 (Re(Z0k) > 0).
/// Z = K_R^{-1} (G^H + G S) (I - S)^{-1} K_R.
pub fn z_from_s(s: Mat2, z01: C64, z02: C64) -> Result<Mat2, String> {
    let r1 = validate_z0(z01, "z0_port1")?;
    let r2 = validate_z0(z02, "z0_port2")?;
    let g = Mat2::diag(z01, z02);
    let g_conj = Mat2::diag(z01.conj(), z02.conj());
    let kr = Mat2::diag(C64::from_re(r1.sqrt()), C64::from_re(r2.sqrt()));
    let kr_inv = Mat2::diag(C64::from_re(1.0 / r1.sqrt()), C64::from_re(1.0 / r2.sqrt()));
    let inv_ims = Mat2::IDENTITY
        .sub(s)
        .inv("S -> Z conversion (I - S is singular; open-circuit boundary)")?;
    Ok(kr_inv.mul(g_conj.add(g.mul(s))).mul(inv_ims).mul(kr))
}

/// Kurokawa power-wave S-matrix directly from admittance matrix Y (avoids Z = Y^{-1} singularity).
/// S = K_R^{-1} (I - G^H Y) (I + G Y)^{-1} K_R.
pub fn s_from_y(y: Mat2, z01: C64, z02: C64) -> Result<Mat2, String> {
    let r1 = validate_z0(z01, "z0_port1")?;
    let r2 = validate_z0(z02, "z0_port2")?;
    let g = Mat2::diag(z01, z02);
    let g_conj = Mat2::diag(z01.conj(), z02.conj());
    let kr = Mat2::diag(C64::from_re(r1.sqrt()), C64::from_re(r2.sqrt()));
    let kr_inv = Mat2::diag(C64::from_re(1.0 / r1.sqrt()), C64::from_re(1.0 / r2.sqrt()));
    let num = Mat2::IDENTITY.sub(g_conj.mul(y));
    let den_inv = Mat2::IDENTITY
        .add(g.mul(y))
        .inv("Y -> S conversion (I + Z0 Y is singular)")?;
    Ok(kr_inv.mul(num).mul(den_inv).mul(kr))
}

/// Admittance matrix Y directly from Kurokawa power-wave S-matrix.
/// Y = K_R^{-1} (I - S) (G^H + G S)^{-1} K_R.
pub fn y_from_s(s: Mat2, z01: C64, z02: C64) -> Result<Mat2, String> {
    let r1 = validate_z0(z01, "z0_port1")?;
    let r2 = validate_z0(z02, "z0_port2")?;
    let g = Mat2::diag(z01, z02);
    let g_conj = Mat2::diag(z01.conj(), z02.conj());
    let kr = Mat2::diag(C64::from_re(r1.sqrt()), C64::from_re(r2.sqrt()));
    let kr_inv = Mat2::diag(C64::from_re(1.0 / r1.sqrt()), C64::from_re(1.0 / r2.sqrt()));
    let den_inv = g_conj
        .add(g.mul(s))
        .inv("S -> Y conversion (Z0* + Z0 S is singular; short-circuit boundary)")?;
    Ok(kr_inv.mul(Mat2::IDENTITY.sub(s)).mul(den_inv).mul(kr))
}

/// Scattering transfer matrix T defined by [b1; a1] = T [a2; b2], so cascading gives T = T1 * T2.
pub fn t_from_s(s: Mat2) -> Result<Mat2, String> {
    if !s.m21.is_finite() || s.m21.abs() < 1e-14 {
        return Err(
            "S -> T (and ABCD) conversion is singular because |S21| < 1e-14 (zero forward transmission)"
                .into(),
        );
    }
    let delta = s.det();
    Ok(Mat2::new(
        (-delta).checked_div(s.m21)?,
        s.m11.checked_div(s.m21)?,
        (-s.m22).checked_div(s.m21)?,
        C64::ONE.checked_div(s.m21)?,
    ))
}

/// Scattering matrix S from wave transfer matrix T ([b1; a1] = T [a2; b2]).
pub fn s_from_t(t: Mat2) -> Result<Mat2, String> {
    if !t.m22.is_finite() || t.m22.abs() < 1e-14 {
        return Err(format!(
            "T -> S conversion is singular because |T22| = {:.3e}",
            t.m22.abs()
        ));
    }
    Ok(Mat2::new(
        t.m12.checked_div(t.m22)?,
        t.det().checked_div(t.m22)?,
        C64::ONE.checked_div(t.m22)?,
        (-t.m21).checked_div(t.m22)?,
    ))
}

/// Kurokawa power-wave S-matrix directly from ABCD chain matrix (V1 = A V2 + B I2', I1 = C V2 + D I2',
/// where I2' = -I2 leaves port 2). Valid for arbitrary complex Z01, Z02 with Re(Z0k) > 0.
pub fn s_from_abcd(abcd: Mat2, z01: C64, z02: C64) -> Result<Mat2, String> {
    let r1 = validate_z0(z01, "z0_port1")?;
    let r2 = validate_z0(z02, "z0_port2")?;
    let a = abcd.m11;
    let b = abcd.m12;
    let c = abcd.m21;
    let d = abcd.m22;
    let denom = a * z02 + b + c * z01 * z02 + d * z01;
    if !denom.is_finite() || denom.abs() < 1e-14 {
        return Err(format!(
            "ABCD -> S conversion is singular (|A Z02 + B + C Z01 Z02 + D Z01| = {:.3e})",
            denom.abs()
        ));
    }
    let scale = C64::from_re(2.0 * (r1 * r2).sqrt());
    let s11 = (a * z02 + b - c * z01.conj() * z02 - d * z01.conj()).checked_div(denom)?;
    let s12 = (scale * abcd.det()).checked_div(denom)?;
    let s21 = scale.checked_div(denom)?;
    let s22 = (-a * z02.conj() + b - c * z01 * z02.conj() + d * z01).checked_div(denom)?;
    Ok(Mat2::new(s11, s12, s21, s22))
}

/// ABCD chain matrix from wave transfer matrix T via ABCD = M1^{-1} T M2^{-1}.
fn abcd_from_t(t: Mat2, z01: C64, z02: C64) -> Result<Mat2, String> {
    let r1 = validate_z0(z01, "z0_port1")?;
    let r2 = validate_z0(z02, "z0_port2")?;
    let s1 = 1.0 / r1.sqrt();
    let s2 = 0.5 / r2.sqrt();
    let m1_inv = Mat2::new(
        z01.scale(s1),
        z01.conj().scale(s1),
        C64::from_re(-s1),
        C64::from_re(s1),
    );
    let m2_inv = Mat2::new(
        C64::from_re(s2),
        (-z02).scale(s2),
        C64::from_re(s2),
        z02.conj().scale(s2),
    );
    Ok(m1_inv.mul(t).mul(m2_inv))
}

/// ABCD chain matrix directly from Kurokawa (1965) / Frickey (1994) power-wave S-matrix via ABCD = M1^{-1} T M2^{-1}.
#[cfg_attr(not(test), allow(dead_code))]
pub fn abcd_from_s(s: Mat2, z01: C64, z02: C64) -> Result<Mat2, String> {
    let t = t_from_s(s)?;
    abcd_from_t(t, z01, z02)
}

/// Kurokawa (1965) / Frickey (1994) power-wave port-impedance renormalization:
/// transforms S referenced to (z01, z02) into S' referenced to (z01_new, z02_new).
/// Uses the direct wave transformation S' = (D_ba + D_bb S)(D_aa + D_ab S)^{-1}, which stays
/// well-conditioned even when Z or Y is singular (e.g., thru, open, short, series/shunt elements).
pub fn renormalize_s(
    s: Mat2,
    z01: C64,
    z02: C64,
    z01_new: C64,
    z02_new: C64,
) -> Result<Mat2, String> {
    let r1 = validate_z0(z01, "z0_port1")?;
    let r2 = validate_z0(z02, "z0_port2")?;
    let r1p = validate_z0(z01_new, "target_z0_port1")?;
    let r2p = validate_z0(z02_new, "target_z0_port2")?;

    let k1 = 0.5 / (r1 * r1p).sqrt();
    let k2 = 0.5 / (r2 * r2p).sqrt();

    let d_aa = Mat2::diag((z01.conj() + z01_new).scale(k1), (z02.conj() + z02_new).scale(k2));
    let d_ab = Mat2::diag((z01 - z01_new).scale(k1), (z02 - z02_new).scale(k2));
    let d_ba = Mat2::diag(
        (z01.conj() - z01_new.conj()).scale(k1),
        (z02.conj() - z02_new.conj()).scale(k2),
    );
    let d_bb = Mat2::diag(
        (z01 + z01_new.conj()).scale(k1),
        (z02 + z02_new.conj()).scale(k2),
    );

    let denom_inv = d_aa
        .add(d_ab.mul(s))
        .inv("complex port-impedance renormalization (D_aa + D_ab S is singular)")?;
    Ok(d_ba.add(d_bb.mul(s)).mul(denom_inv))
}

fn push_unique_warning(warnings: &mut Vec<String>, msg: String) {
    if !warnings.contains(&msg) {
        warnings.push(msg);
    }
}

fn mat_or_null(
    res: Result<Mat2, String>,
    k11: &str,
    k12: &str,
    k21: &str,
    k22: &str,
    floor_scale: f64,
    warnings: &mut Vec<String>,
) -> Value {
    match res {
        Ok(m) => m.to_json_prefixed_scaled(k11, k12, k21, k22, floor_scale),
        Err(msg) => {
            push_unique_warning(warnings, msg);
            Value::Null
        }
    }
}

fn abcd_or_null(res: Result<Mat2, String>, z_scale: f64, warnings: &mut Vec<String>) -> Value {
    match res {
        Ok(m) => {
            let ad_scale = m.m11.abs().max(m.m22.abs()).max(1.0);
            let b_scale = m.m12.abs().max(z_scale);
            let c_scale = m.m21.abs().max(1.0 / z_scale.max(1e-12));
            json!({
                "a": m.m11.to_json_scaled(ad_scale),
                "b": m.m12.to_json_scaled(b_scale),
                "c": m.m21.to_json_scaled(c_scale),
                "d": m.m22.to_json_scaled(ad_scale),
            })
        }
        Err(msg) => {
            push_unique_warning(warnings, msg);
            Value::Null
        }
    }
}

pub fn run_convert(inputs: &Value) -> Result<(Value, Vec<String>), String> {
    let mut warnings = Vec::new();

    let from = inputs
        .get("from")
        .and_then(Value::as_str)
        .ok_or_else(|| "mode 'convert' requires 'from' in [\"s\", \"z\", \"y\", \"abcd\", \"t\"]".to_string())?;
    let mat_val = inputs
        .get("matrix")
        .ok_or_else(|| "mode 'convert' requires 'matrix' (2x2 complex entries)".to_string())?;
    let input_mat = parse_mat2(mat_val, "matrix")?;

    let z01 = match inputs.get("z0_port1") {
        Some(v) if !v.is_null() => parse_complex(v, "z0_port1")?,
        _ => C64::from_re(50.0),
    };
    let z02 = match inputs.get("z0_port2") {
        Some(v) if !v.is_null() => parse_complex(v, "z0_port2")?,
        _ => z01,
    };
    validate_z0(z01, "z0_port1")?;
    validate_z0(z02, "z0_port2")?;

    if z01.im.abs() > 1e-12 || z02.im.abs() > 1e-12 {
        push_unique_warning(
            &mut warnings,
            "complex reference impedance detected: using Kurokawa (1965) / Frickey (1994) power-wave convention (S_kk = 0 at conjugate match Z_L = Z0k*; per Marks & Williams 1995, direct S-cascade requires conjugate interface impedances)".into(),
        );
    }

    // Convert input representation into canonical Kurokawa power-wave S at (z01, z02).
    let s_base = match from {
        "s" => input_mat,
        "z" => s_from_z(input_mat, z01, z02)?,
        "y" => s_from_y(input_mat, z01, z02)?,
        "abcd" => s_from_abcd(input_mat, z01, z02)?,
        "t" => s_from_t(input_mat)?,
        other => {
            return Err(format!(
                "invalid 'from' representation '{other}'; expected one of s, z, y, abcd, t"
            ));
        }
    };

    // Optional port-impedance renormalization.
    let target_z01_opt = match inputs.get("target_z0_port1") {
        Some(v) if !v.is_null() => Some(parse_complex(v, "target_z0_port1")?),
        _ => None,
    };
    let target_z02_opt = match inputs.get("target_z0_port2") {
        Some(v) if !v.is_null() => Some(parse_complex(v, "target_z0_port2")?),
        _ => None,
    };
    let renormalized = target_z01_opt.is_some() || target_z02_opt.is_some();
    let (out_z01, out_z02, s_out) = if renormalized {
        let tz1 = target_z01_opt.unwrap_or(z01);
        let tz2 = target_z02_opt.unwrap_or_else(|| target_z01_opt.unwrap_or(z02));
        validate_z0(tz1, "target_z0_port1")?;
        validate_z0(tz2, "target_z0_port2")?;
        if (tz1.im.abs() > 1e-12 || tz2.im.abs() > 1e-12)
            && !(z01.im.abs() > 1e-12 || z02.im.abs() > 1e-12)
        {
            push_unique_warning(
                &mut warnings,
                "complex target reference impedance detected: renormalized S follows Kurokawa (1965) / Frickey (1994) power-wave convention".into(),
            );
        }
        let s_renorm = renormalize_s(s_base, z01, z02, tz1, tz2)?;
        (tz1, tz2, s_renorm)
    } else {
        (z01, z02, s_base)
    };

    // Derive Z, Y, T, ABCD at output reference impedances (Z, Y, ABCD are invariant to Z0;
    // computing from s_out at (out_z01, out_z02) also checks consistency).
    let z_res = if from == "z" {
        Ok(input_mat)
    } else {
        z_from_s(s_out, out_z01, out_z02)
    };
    let y_res = if from == "y" {
        Ok(input_mat)
    } else {
        y_from_s(s_out, out_z01, out_z02)
    };
    let t_res = if from == "t" && !renormalized {
        Ok(input_mat)
    } else {
        t_from_s(s_out)
    };
    let abcd_res = if from == "abcd" {
        Ok(input_mat)
    } else {
        match &t_res {
            Ok(t) => abcd_from_t(*t, out_z01, out_z02),
            Err(msg) => Err(msg.clone()),
        }
    };

    let (lam_min, lam_max, unitarity_err) = s_out.passivity_metrics();
    let is_passive = lam_min >= -1e-11;
    let is_lossless = unitarity_err <= 1e-10;
    let is_reciprocal = (s_out.m12 - s_out.m21).abs() <= 1e-11;
    if !is_passive {
        push_unique_warning(
            &mut warnings,
            format!(
                "active network: min eigenvalue of (I - S^H S) is {:.6e} < 0",
                lam_min
            ),
        );
    }

    let z_scale = out_z01.abs().max(out_z02.abs());
    let y_scale = 1.0 / out_z01.abs().min(out_z02.abs()).max(1e-12);
    let z_json = mat_or_null(z_res, "z11", "z12", "z21", "z22", z_scale, &mut warnings);
    let y_json = mat_or_null(y_res, "y11", "y12", "y21", "y22", y_scale, &mut warnings);
    let abcd_json = abcd_or_null(abcd_res, z_scale, &mut warnings);
    let t_json = mat_or_null(t_res, "t11", "t12", "t21", "t22", 1.0, &mut warnings);

    let s_clean = s_out.snap(1.0);
    let s11_mag = snap_zero(s_clean.m11.abs(), 1.0);
    let s21_mag = snap_zero(s_clean.m21.abs(), 1.0);
    let s12_mag = snap_zero(s_clean.m12.abs(), 1.0);
    let s22_mag = snap_zero(s_clean.m22.abs(), 1.0);

    let out = json!({
        "mode": "convert",
        "wave_convention": "kurokawa_1965_power_waves",
        "t_convention": "b1_a1_equals_T_a2_b2",
        "renormalized": renormalized,
        "z0_port1_ohm": out_z01.to_json(),
        "z0_port2_ohm": out_z02.to_json(),
        "s_matrix": s_clean.to_json_prefixed_scaled("s11", "s12", "s21", "s22", 1.0),
        "z_matrix_ohm": z_json,
        "y_matrix_per_ohm": y_json,
        "abcd_matrix": abcd_json,
        "t_matrix": t_json,
        "s11_mag": s11_mag,
        "s11_deg": if s11_mag == 0.0 { 0.0 } else { snap_zero(s_clean.m11.arg_deg(), 1.0) },
        "s21_mag": s21_mag,
        "s21_deg": if s21_mag == 0.0 { 0.0 } else { snap_zero(s_clean.m21.arg_deg(), 1.0) },
        "s12_mag": s12_mag,
        "s12_deg": if s12_mag == 0.0 { 0.0 } else { snap_zero(s_clean.m12.arg_deg(), 1.0) },
        "s22_mag": s22_mag,
        "s22_deg": if s22_mag == 0.0 { 0.0 } else { snap_zero(s_clean.m22.arg_deg(), 1.0) },
        "is_passive": is_passive,
        "is_lossless": is_lossless,
        "is_reciprocal": is_reciprocal,
        "unitarity_error": snap_zero(unitarity_err, 1.0),
        "passivity_min_eig": snap_zero(lam_min, 1.0),
        "passivity_max_eig": snap_zero(lam_max, 1.0),
    });

    Ok((out, warnings))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn approx_mat(a: Mat2, b: Mat2, tol: f64) {
        assert!((a.m11 - b.m11).abs() < tol, "m11: {:?} vs {:?}", a.m11, b.m11);
        assert!((a.m12 - b.m12).abs() < tol, "m12: {:?} vs {:?}", a.m12, b.m12);
        assert!((a.m21 - b.m21).abs() < tol, "m21: {:?} vs {:?}", a.m21, b.m21);
        assert!((a.m22 - b.m22).abs() < tol, "m22: {:?} vs {:?}", a.m22, b.m22);
    }

    #[test]
    fn roundtrip_all_representations_complex_unequal_z0() {
        // Reciprocal passive T-network with arbitrary complex unequal port impedances.
        let z = Mat2::new(
            C64::new(60.0, 25.0),
            C64::new(35.0, -12.0),
            C64::new(35.0, -12.0),
            C64::new(85.0, -30.0),
        );
        let z01 = C64::new(50.0, 15.0);
        let z02 = C64::new(75.0, -20.0);

        let s = s_from_z(z, z01, z02).unwrap();
        // Reciprocity theorem (Kurokawa 1965): Z12 = Z21 => S12 = S21 even for complex unequal Z0.
        assert!((s.m12 - s.m21).abs() < 1e-14);

        let z_rt = z_from_s(s, z01, z02).unwrap();
        approx_mat(z, z_rt, 1e-11);

        let y = y_from_s(s, z01, z02).unwrap();
        let s_from_y_rt = s_from_y(y, z01, z02).unwrap();
        approx_mat(s, s_from_y_rt, 1e-12);
        approx_mat(z.mul(y), Mat2::IDENTITY, 1e-12);

        let abcd = abcd_from_s(s, z01, z02).unwrap();
        // Reciprocal network has det(ABCD) = 1.
        assert!((abcd.det() - C64::ONE).abs() < 1e-12);
        let s_from_abcd_rt = s_from_abcd(abcd, z01, z02).unwrap();
        approx_mat(s, s_from_abcd_rt, 1e-12);

        let t = t_from_s(s).unwrap();
        let s_from_t_rt = s_from_t(t).unwrap();
        approx_mat(s, s_from_t_rt, 1e-12);

        // Commutative renormalization diagram: Z -> S(Z0) -> S'(Z0') == Z -> S'(Z0').
        let z01p = C64::new(25.0, -18.0);
        let z02p = C64::new(110.0, 40.0);
        let s_renorm = renormalize_s(s, z01, z02, z01p, z02p).unwrap();
        let s_direct = s_from_z(z, z01p, z02p).unwrap();
        approx_mat(s_renorm, s_direct, 1e-12);
    }

    #[test]
    fn kurokawa_conjugate_match_zero_reflection() {
        // Two-port decoupled loads Z11 = Z01*, Z22 = Z02* must yield S = 0 under Kurokawa power waves.
        let z01 = C64::new(40.0, 30.0);
        let z02 = C64::new(75.0, -25.0);
        let z = Mat2::diag(z01.conj(), z02.conj());
        let s = s_from_z(z, z01, z02).unwrap();
        approx_mat(s, Mat2::diag(C64::ZERO, C64::ZERO), 1e-14);
    }

    #[test]
    fn rejects_non_positive_real_z0() {
        let s = Mat2::new(C64::ZERO, C64::ONE, C64::ONE, C64::ZERO);
        assert!(z_from_s(s, C64::new(0.0, 50.0), C64::from_re(50.0)).is_err());
        assert!(z_from_s(s, C64::new(-10.0, 5.0), C64::from_re(50.0)).is_err());
    }

    #[test]
    fn convert_zero_s21_emits_single_singular_warning() {
        let inp = json!({
            "mode": "convert",
            "from": "s",
            "z0_port1": 50.0,
            "z0_port2": 50.0,
            "matrix": {"s11": 0.5, "s12": 0.0, "s21": 0.0, "s22": 0.5}
        });
        let (out, warnings) = run_convert(&inp).unwrap();
        assert!(out["abcd_matrix"].is_null());
        assert!(out["t_matrix"].is_null());
        assert!(!out["z_matrix_ohm"].is_null());
        assert!(!out["y_matrix_per_ohm"].is_null());
        assert_eq!(
            warnings.len(),
            1,
            "expected exactly one singular S21=0 warning, got: {warnings:?}"
        );
        assert!(
            warnings[0].contains("singular") && warnings[0].contains("|S21|"),
            "unexpected warning text: {}",
            warnings[0]
        );
    }
}
