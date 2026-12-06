use crate::complex::{clean_zero, parse_complex, snap_zero, C64};
use serde_json::{json, Value};
use std::f64::consts::PI;

const C0_MPS: f64 = 299_792_458.0;

fn mod_half(mut x: f64) -> f64 {
    x -= 0.5 * libm::floor(2.0 * x);
    if (0.5 - x).abs() < 1e-13 || x.abs() < 1e-13 {
        0.0
    } else {
        x
    }
}

fn opt_pos_f64(inputs: &Value, key: &str) -> Result<Option<f64>, String> {
    match inputs.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => {
            let x = v
                .as_f64()
                .ok_or_else(|| format!("{key} must be a finite positive number"))?;
            if !x.is_finite() || x <= 0.0 {
                return Err(format!("{key} must be finite and > 0 (got {x})"));
            }
            Ok(Some(x))
        }
    }
}

fn component_from_reactance(x_ohm: f64, omega: Option<f64>) -> Value {
    if !x_ohm.is_finite() {
        return json!({
            "kind": "open",
            "reactance_ohm": Value::Null,
            "inductance_h": Value::Null,
            "capacitance_f": Value::Null,
        });
    }
    if x_ohm.abs() < 1e-12 {
        return json!({
            "kind": "short",
            "reactance_ohm": 0.0,
            "inductance_h": Value::Null,
            "capacitance_f": Value::Null,
        });
    }
    if x_ohm > 0.0 {
        json!({
            "kind": "inductor",
            "reactance_ohm": clean_zero(x_ohm),
            "inductance_h": omega.map(|w| clean_zero(x_ohm / w)),
            "capacitance_f": Value::Null,
        })
    } else {
        json!({
            "kind": "capacitor",
            "reactance_ohm": clean_zero(x_ohm),
            "inductance_h": Value::Null,
            "capacitance_f": omega.map(|w| clean_zero(-1.0 / (w * x_ohm))),
        })
    }
}

fn component_from_susceptance(b_per_ohm: f64, omega: Option<f64>) -> Value {
    if b_per_ohm.abs() < 1e-14 {
        return json!({
            "kind": "open",
            "susceptance_per_ohm": 0.0,
            "reactance_ohm": Value::Null,
            "inductance_h": Value::Null,
            "capacitance_f": Value::Null,
        });
    }
    let x_ohm = -1.0 / b_per_ohm;
    if b_per_ohm > 0.0 {
        json!({
            "kind": "capacitor",
            "susceptance_per_ohm": clean_zero(b_per_ohm),
            "reactance_ohm": clean_zero(x_ohm),
            "inductance_h": Value::Null,
            "capacitance_f": omega.map(|w| clean_zero(b_per_ohm / w)),
        })
    } else {
        json!({
            "kind": "inductor",
            "susceptance_per_ohm": clean_zero(b_per_ohm),
            "reactance_ohm": clean_zero(x_ohm),
            "inductance_h": omega.map(|w| clean_zero(-1.0 / (w * b_per_ohm))),
            "capacitance_f": Value::Null,
        })
    }
}

fn solve_l_section(inputs: &Value, warnings: &mut Vec<String>) -> Result<Value, String> {
    let z_load = parse_complex(
        inputs
            .get("z_load_ohm")
            .ok_or_else(|| "l_section matching requires 'z_load_ohm'".to_string())?,
        "z_load_ohm",
    )?;
    if z_load.re <= 1e-15 {
        return Err(format!(
            "z_load_ohm must have positive real part Re(Z_L) > 0 (got {:.6e} ohm)",
            z_load.re
        ));
    }
    let z_source = match inputs.get("z_source_ohm").filter(|v| !v.is_null()) {
        Some(v) => parse_complex(v, "z_source_ohm")?,
        None => C64::from_re(opt_pos_f64(inputs, "z0_ohm")?.unwrap_or(50.0)),
    };
    if z_source.re <= 1e-15 {
        return Err(format!(
            "z_source_ohm must have positive real part Re(Z_S) > 0 (got {:.6e} ohm)",
            z_source.re
        ));
    }

    let freq_hz = opt_pos_f64(inputs, "frequency_hz")?;
    let omega = freq_hz.map(|f| 2.0 * PI * f);
    let topology = inputs
        .get("topology")
        .and_then(Value::as_str)
        .unwrap_or("auto");
    if !matches!(topology, "auto" | "shunt_first" | "series_first") {
        return Err(format!(
            "invalid l_section topology '{topology}'; expected auto, shunt_first, or series_first"
        ));
    }

    let (rs, xs) = (z_source.re, z_source.im);
    let (rl, xl) = (z_load.re, z_load.im);
    let mut solutions = Vec::new();

    // shunt_first (Orfanidis "normal"): shunt across source, series toward load.
    if topology == "auto" || topology == "shunt_first" {
        let q_sq = rs / rl - 1.0 + (xs * xs) / (rs * rl);
        if q_sq >= -1e-12 {
            let q = q_sq.max(0.0).sqrt();
            let signs: &[f64] = if q < 1e-12 { &[1.0] } else { &[1.0, -1.0] };
            for &sig in signs {
                let b_sh = (xs - sig * rs * q) / z_source.norm_sq();
                let x_ser = -(xl + sig * rl * q);
                let z_branch = z_load + C64::new(0.0, x_ser);
                let y_in = z_branch.inv()? + C64::new(0.0, b_sh);
                let z_in = y_in.inv()?;
                let err = (z_in - z_source.conj()).abs();
                solutions.push(json!({
                    "topology": "shunt_first",
                    "loaded_q": snap_zero(q, 1.0),
                    "shunt_element": component_from_susceptance(b_sh, omega),
                    "series_element": component_from_reactance(x_ser, omega),
                    "shunt_susceptance_per_ohm": snap_zero(b_sh, 1.0 / z_source.abs().max(1.0)),
                    "shunt_reactance_ohm": if b_sh.abs() < 1e-14 { Value::Null } else { json!(clean_zero(-1.0 / b_sh)) },
                    "series_reactance_ohm": snap_zero(x_ser, z_load.abs().max(1.0)),
                    "zin_match_error_ohm": snap_zero(err, z_source.abs().max(1.0)),
                }));
            }
        }
    }

    // series_first (Orfanidis "reversed"): series toward source, shunt across load.
    if topology == "auto" || topology == "series_first" {
        let q_sq = rl / rs - 1.0 + (xl * xl) / (rs * rl);
        if q_sq >= -1e-12 {
            let q = q_sq.max(0.0).sqrt();
            let signs: &[f64] = if q < 1e-12 { &[1.0] } else { &[1.0, -1.0] };
            for &sig in signs {
                let b_sh = (xl - sig * rl * q) / z_load.norm_sq();
                let x_ser = -(xs + sig * rs * q);
                let y_par = z_load.inv()? + C64::new(0.0, b_sh);
                let z_in = C64::new(0.0, x_ser) + y_par.inv()?;
                let err = (z_in - z_source.conj()).abs();
                solutions.push(json!({
                    "topology": "series_first",
                    "loaded_q": snap_zero(q, 1.0),
                    "shunt_element": component_from_susceptance(b_sh, omega),
                    "series_element": component_from_reactance(x_ser, omega),
                    "shunt_susceptance_per_ohm": snap_zero(b_sh, 1.0 / z_load.abs().max(1.0)),
                    "shunt_reactance_ohm": if b_sh.abs() < 1e-14 { Value::Null } else { json!(clean_zero(-1.0 / b_sh)) },
                    "series_reactance_ohm": snap_zero(x_ser, z_source.abs().max(1.0)),
                    "zin_match_error_ohm": snap_zero(err, z_source.abs().max(1.0)),
                }));
            }
        }
    }

    if solutions.is_empty() {
        return Err(format!(
            "no reactive L-section solution exists for topology '{topology}' with Z_S = {:.4}+{:.4}j ohm and Z_L = {:.4}+{:.4}j ohm",
            rs, xs, rl, xl
        ));
    }
    if freq_hz.is_none() {
        warnings.push("frequency_hz not supplied: returning reactances/susceptances only (L and C set to null)".into());
    }

    Ok(json!({
        "mode": "match",
        "match_type": "l_section",
        "z_source_ohm": z_source.to_json(),
        "z_load_ohm": z_load.to_json(),
        "frequency_hz": freq_hz,
        "solution_count": solutions.len(),
        "solutions": solutions,
    }))
}

fn wavelength_m(inputs: &Value) -> Result<Option<f64>, String> {
    let Some(freq) = opt_pos_f64(inputs, "frequency_hz")? else {
        return Ok(None);
    };
    let vp_opt = opt_pos_f64(inputs, "phase_velocity_mps")?;
    let er_opt = opt_pos_f64(inputs, "er_eff")?;
    if vp_opt.is_some() && er_opt.is_some() {
        return Err("specify either 'phase_velocity_mps' or 'er_eff', not both".into());
    }
    let vp = if let Some(v) = vp_opt {
        v
    } else if let Some(er) = er_opt {
        C0_MPS / er.sqrt()
    } else {
        C0_MPS
    };
    Ok(Some(vp / freq))
}

fn stub_len_from_susceptance(b_stub: f64, open: bool) -> f64 {
    let beta_l = if open {
        // y_stub = +j tan(beta * l) = j b_stub
        libm::atan(b_stub)
    } else {
        // y_stub = -j cot(beta * l) = j b_stub => cot(beta * l) = -b_stub
        libm::atan2(1.0, -b_stub)
    };
    mod_half(beta_l / (2.0 * PI))
}

fn stub_len_from_reactance(x_stub: f64, open: bool) -> f64 {
    let beta_l = if open {
        // z_stub = -j cot(beta * l) = j x_stub => cot(beta * l) = -x_stub
        libm::atan2(1.0, -x_stub)
    } else {
        // z_stub = +j tan(beta * l) = j x_stub
        libm::atan(x_stub)
    };
    mod_half(beta_l / (2.0 * PI))
}

fn solve_single_stub(inputs: &Value) -> Result<Value, String> {
    let z0 = opt_pos_f64(inputs, "z0_ohm")?.unwrap_or(50.0);
    let z_load = parse_complex(
        inputs
            .get("z_load_ohm")
            .ok_or_else(|| "single_stub matching requires 'z_load_ohm'".to_string())?,
        "z_load_ohm",
    )?;
    if z_load.re <= 1e-15 {
        return Err(format!(
            "z_load_ohm must have Re(Z_L) > 0 (got {:.6e} ohm)",
            z_load.re
        ));
    }
    let cfg = inputs
        .get("stub_config")
        .and_then(Value::as_str)
        .unwrap_or("shunt_short");
    let (is_shunt, is_open) = match cfg {
        "shunt_short" => (true, false),
        "shunt_open" => (true, true),
        "series_short" => (false, false),
        "series_open" => (false, true),
        other => {
            return Err(format!(
                "invalid stub_config '{other}'; expected shunt_short, shunt_open, series_short, or series_open"
            ));
        }
    };

    let lam_m = wavelength_m(inputs)?;
    let zl_norm = z_load.scale(1.0 / z0);
    let gamma_l = (zl_norm - C64::ONE).checked_div(zl_norm + C64::ONE)?;
    let g_mag = gamma_l.abs();
    let g_ang = gamma_l.arg_rad();

    let mut pairs: Vec<(f64, f64, f64)> = Vec::new();
    if g_mag < 1e-14 {
        let l_zero = if is_shunt == is_open { 0.0 } else { 0.25 };
        pairs.push((0.0, l_zero, 0.0));
    } else {
        let delta_ang = if is_shunt {
            libm::acos((-g_mag).clamp(-1.0, 1.0))
        } else {
            libm::acos(g_mag.clamp(-1.0, 1.0))
        };
        for &sig in &[1.0_f64, -1.0_f64] {
            let d_lam = mod_half((g_ang + sig * delta_ang) / (4.0 * PI));
            let rot = C64::from_polar_rad(1.0, -4.0 * PI * d_lam);
            let gd = gamma_l * rot;
            let (l_lam, residual) = if is_shunt {
                let yd = (C64::ONE - gd).checked_div(C64::ONE + gd)?;
                let b_stub = -yd.im;
                let l_lam = stub_len_from_susceptance(b_stub, is_open);
                let y_in = yd + C64::new(0.0, b_stub);
                let gamma_in = (C64::ONE - y_in).checked_div(C64::ONE + y_in)?;
                (l_lam, gamma_in.abs())
            } else {
                let zd = (C64::ONE + gd).checked_div(C64::ONE - gd)?;
                let x_stub = -zd.im;
                let l_lam = stub_len_from_reactance(x_stub, is_open);
                let z_in = zd + C64::new(0.0, x_stub);
                let gamma_in = (z_in - C64::ONE).checked_div(z_in + C64::ONE)?;
                (l_lam, gamma_in.abs())
            };
            pairs.push((d_lam, l_lam, residual));
        }
    }
    pairs.sort_by(|a, b| a.0.total_cmp(&b.0));

    let solutions: Vec<Value> = pairs
        .into_iter()
        .map(|(d_lam, l_lam, res)| {
            json!({
                "d_over_lambda": clean_zero(d_lam),
                "l_over_lambda": clean_zero(l_lam),
                "distance_from_load_lambda": clean_zero(d_lam),
                "stub_length_lambda": clean_zero(l_lam),
                "distance_from_load_m": lam_m.map(|lm| snap_zero(d_lam * lm, lm)),
                "stub_length_m": lam_m.map(|lm| snap_zero(l_lam * lm, lm)),
                "gamma_in_residual": snap_zero(res, 1.0),
            })
        })
        .collect();

    Ok(json!({
        "mode": "match",
        "match_type": "single_stub",
        "stub_config": cfg,
        "z0_ohm": z0,
        "z_load_ohm": z_load.to_json(),
        "wavelength_m": lam_m.map(clean_zero),
        "solution_count": solutions.len(),
        "solutions": solutions,
    }))
}

fn solve_double_stub(inputs: &Value, warnings: &mut Vec<String>) -> Result<Value, String> {
    let z0 = opt_pos_f64(inputs, "z0_ohm")?.unwrap_or(50.0);
    let z_load = parse_complex(
        inputs
            .get("z_load_ohm")
            .ok_or_else(|| "double_stub matching requires 'z_load_ohm'".to_string())?,
        "z_load_ohm",
    )?;
    if z_load.re <= 1e-15 {
        return Err(format!(
            "z_load_ohm must have Re(Z_L) > 0 (got {:.6e} ohm)",
            z_load.re
        ));
    }
    let d_sep = opt_pos_f64(inputs, "d_sep_lambda")?
        .ok_or_else(|| "double_stub matching requires 'd_sep_lambda' > 0 (e.g. 0.125 or 0.375)".to_string())?;
    let beta_d = 2.0 * PI * d_sep;
    let sin_bd = libm::sin(beta_d);
    let cos_bd = libm::cos(beta_d);
    let sin2 = sin_bd * sin_bd;
    if sin2 < 1e-10 {
        return Err(format!(
            "double_stub separation d_sep_lambda = {d_sep:.6} is a half-wavelength multiple (sin(beta*d) = 0); stubs collapse to the same electrical plane"
        ));
    }

    let term1 = inputs
        .get("stub1_termination")
        .and_then(Value::as_str)
        .unwrap_or("short");
    let term2 = inputs
        .get("stub2_termination")
        .and_then(Value::as_str)
        .unwrap_or("short");
    let open1 = match term1 {
        "short" => false,
        "open" => true,
        o => return Err(format!("invalid stub1_termination '{o}'; expected short or open")),
    };
    let open2 = match term2 {
        "short" => false,
        "open" => true,
        o => return Err(format!("invalid stub2_termination '{o}'; expected short or open")),
    };

    let y_norm = C64::from_re(z0).checked_div(z_load)?;
    let gl = y_norm.re;
    let bl = y_norm.im;
    let g_max = 1.0 / sin2;

    if gl > g_max + 1e-12 {
        let d_max = libm::asin((1.0 / gl.sqrt()).clamp(-1.0, 1.0)) / (2.0 * PI);
        return Err(format!(
            "double-stub forbidden region: normalized load conductance g_L = {gl:.6} exceeds g_max = 1/sin^2(2*pi*d_sep/lambda) = {g_max:.6} (max feasible separation in (0, 0.25] is d_max/lambda = {d_max:.6})"
        ));
    }
    if (g_max - gl).abs() < 1e-6 * g_max {
        warnings.push("load sits on the double-stub forbidden-region boundary (g_L ~= g_max): degenerate single solution with narrow bandwidth".into());
    }

    let lam_m = wavelength_m(inputs)?;
    let cot_bd = cos_bd / sin_bd;
    let rad = (gl * (g_max - gl)).max(0.0).sqrt();
    let signs: &[f64] = if rad < 1e-12 { &[1.0] } else { &[1.0, -1.0] };

    let mut pairs: Vec<(f64, f64, f64, f64, f64)> = Vec::new();
    for &sig in signs {
        let b_eff = cot_bd + sig * rad;
        let b_stub1 = b_eff - bl;
        let yb = C64::new(gl, b_eff);
        let num = yb.scale(cos_bd) + C64::new(0.0, sin_bd);
        let den = C64::from_re(cos_bd) + C64::I * yb.scale(sin_bd);
        let y_line = num.checked_div(den)?;
        let b_stub2 = -y_line.im;

        let l1 = stub_len_from_susceptance(b_stub1, open1);
        let l2 = stub_len_from_susceptance(b_stub2, open2);
        let y_in = y_line + C64::new(0.0, b_stub2);
        let gamma_in = (C64::ONE - y_in).checked_div(C64::ONE + y_in)?;
        pairs.push((l1, l2, b_stub1, b_stub2, gamma_in.abs()));
    }
    pairs.sort_by(|a, b| a.0.total_cmp(&b.0));

    let solutions: Vec<Value> = pairs
        .into_iter()
        .map(|(l1, l2, b1, b2, res)| {
            json!({
                "l1_over_lambda": clean_zero(l1),
                "l2_over_lambda": clean_zero(l2),
                "stub_at_load_lambda": clean_zero(l1),
                "stub_at_source_lambda": clean_zero(l2),
                "stub_at_load_m": lam_m.map(|lm| snap_zero(l1 * lm, lm)),
                "stub_at_source_m": lam_m.map(|lm| snap_zero(l2 * lm, lm)),
                "stub_at_load_susceptance_norm": snap_zero(b1, 1.0),
                "stub_at_source_susceptance_norm": snap_zero(b2, 1.0),
                "gamma_in_residual": snap_zero(res, 1.0),
            })
        })
        .collect();

    Ok(json!({
        "mode": "match",
        "match_type": "double_stub",
        "z0_ohm": z0,
        "z_load_ohm": z_load.to_json(),
        "d_sep_lambda": clean_zero(d_sep),
        "g_load_norm": snap_zero(gl, 1.0),
        "b_load_norm": snap_zero(bl, y_norm.abs().max(1.0)),
        "g_max_norm": clean_zero(g_max),
        "stub1_termination": term1,
        "stub2_termination": term2,
        "wavelength_m": lam_m.map(clean_zero),
        "solution_count": solutions.len(),
        "solutions": solutions,
    }))
}

pub fn run_match(inputs: &Value) -> Result<(Value, Vec<String>), String> {
    let mut warnings = Vec::new();
    let match_type = inputs
        .get("match_type")
        .and_then(Value::as_str)
        .ok_or_else(|| {
            "mode 'match' requires 'match_type' in [\"l_section\", \"single_stub\", \"double_stub\"]".to_string()
        })?;
    let val = match match_type {
        "l_section" => solve_l_section(inputs, &mut warnings)?,
        "single_stub" => solve_single_stub(inputs)?,
        "double_stub" => solve_double_stub(inputs, &mut warnings)?,
        other => {
            return Err(format!(
                "invalid match_type '{other}'; expected l_section, single_stub, or double_stub"
            ));
        }
    };
    Ok((val, warnings))
}
