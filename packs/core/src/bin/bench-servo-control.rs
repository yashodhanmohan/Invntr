#![forbid(unsafe_code)]

use bench_core_instruments::{LineSeries, finite_json, write_line_plot};
use bench_protocol::{Request, done, fail, out};
use serde_json::{Value, json};

fn main() {
    let req = Request::read();
    let j = req.f64("inertia_kg_m2").unwrap_or(0.005);
    let b = req.f64("viscous_damping_Nm_s_per_rad").unwrap_or(0.01);
    let kp = req.f64("kp").unwrap_or(5.0);
    let ki = req.f64("ki").unwrap_or(0.0);
    let kd = req.f64("kd").unwrap_or(0.3);
    let tau_max = req.f64("max_torque_Nm").unwrap_or(1e9);
    let tau_load = req.f64("load_torque_Nm").unwrap_or(0.0);
    let target = req.f64("target_rad").unwrap_or(1.0);
    let duration = req.f64("duration_s").unwrap_or(2.0);
    let dt = req.f64("dt_s").unwrap_or(0.0005);

    if j <= 0.0 || duration <= 0.0 || tau_max <= 0.0 {
        fail("inertia, duration, and max_torque must be positive", None);
    }
    if b < 0.0 {
        fail("viscous damping must not be negative", None);
    }
    if !(1e-5..=0.01).contains(&dt) {
        // 0.1.2 clamped dt into this range without saying so.
        fail(&format!("dt_s must be between 1e-5 and 0.01 s, not {dt}"), Some("pick a step well below the closed loop's time constant"));
    }
    if duration / dt > 2.0e7 {
        fail(
            &format!("duration_s / dt_s = {:.3e} steps is more than 2e7", duration / dt),
            Some("shorten duration_s or lengthen dt_s"),
        );
    }

    let steps = (duration / dt).ceil() as usize;
    let mut theta = 0.0_f64;
    let mut omega = 0.0_f64;
    let mut integ = 0.0_f64;

    let mut ts = Vec::with_capacity(steps + 1);
    let mut ys = Vec::with_capacity(steps + 1);
    let mut peak_val = 0.0_f64;
    let mut peak_torque = 0.0_f64;
    let mut sat_steps = 0usize;
    let mut energy_j = 0.0_f64;

    let sgn = if target >= 0.0 { 1.0 } else { -1.0 };
    let t_abs = target.abs();

    let mut t10: Option<f64> = None;
    let mut t90: Option<f64> = None;
    let mut last_outside_2pct = 0.0_f64;

    let mut csv = String::from("t_s,position_rad,velocity_rad_s,torque_Nm\n");
    let stride = (steps / 400).max(1);

    for k in 0..=steps {
        let t = k as f64 * dt;
        let err = target - theta;
        let raw_tau = kp * err + ki * integ - kd * omega;
        let tau = raw_tau.clamp(-tau_max, tau_max);
        let saturated = (raw_tau - tau).abs() > 1e-12;
        if saturated {
            sat_steps += 1;
        }
        peak_torque = peak_torque.max(tau.abs());
        if sgn * theta > peak_val {
            peak_val = sgn * theta;
        }
        if t_abs > 1e-12 {
            let prog = sgn * theta / t_abs;
            if t10.is_none() && prog >= 0.1 { t10 = Some(t); }
            if t90.is_none() && prog >= 0.9 { t90 = Some(t); }
            if (theta - target).abs() > 0.02 * t_abs {
                last_outside_2pct = t;
            }
        }
        if k % stride == 0 || k == steps {
            ts.push(t);
            ys.push(theta);
            csv.push_str(&format!("{t:.6},{theta:.8},{omega:.8},{tau:.8}\n"));
        }
        if k == steps {
            break;
        }

        // RK4 integration of (theta, omega) with constant-over-step controller + anti-windup
        let deriv = |th: f64, om: f64, intg: f64| -> (f64, f64, f64) {
            let e = target - th;
            let u_raw = kp * e + ki * intg - kd * om;
            let u = u_raw.clamp(-tau_max, tau_max);
            let di = if (u_raw - u).abs() > 1e-12 && e * u_raw > 0.0 { 0.0 } else { e };
            let acc = (u - b * om - tau_load) / j;
            (om, acc, di)
        };
        let (k1t, k1w, k1i) = deriv(theta, omega, integ);
        let (k2t, k2w, k2i) = deriv(theta + 0.5 * dt * k1t, omega + 0.5 * dt * k1w, integ + 0.5 * dt * k1i);
        let (k3t, k3w, k3i) = deriv(theta + 0.5 * dt * k2t, omega + 0.5 * dt * k2w, integ + 0.5 * dt * k2i);
        let (k4t, k4w, k4i) = deriv(theta + dt * k3t, omega + dt * k3w, integ + dt * k3i);
        theta += dt / 6.0 * (k1t + 2.0 * k2t + 2.0 * k3t + k4t);
        omega += dt / 6.0 * (k1w + 2.0 * k2w + 2.0 * k3w + k4w);
        integ += dt / 6.0 * (k1i + 2.0 * k2i + 2.0 * k3i + k4i);
        energy_j += (tau * omega).abs() * dt;
        if !theta.is_finite() || !omega.is_finite() {
            fail(&format!("the response blew up at t = {t:.4} s"), Some("check the gains' signs, or shorten dt_s"));
        }
    }

    let _ = std::fs::write(out("response.csv"), csv);
    write_line_plot(
        &out("plot.png"),
        700,
        400,
        &[
            LineSeries { xs: ts.clone(), ys, color: [31, 119, 180], dashed: false },
            LineSeries { xs: vec![0.0, duration], ys: vec![target, target], color: [214, 39, 40], dashed: true },
        ],
        false,
    );

    let overshoot_pct = if t_abs > 1e-12 {
        ((peak_val - t_abs) / t_abs * 100.0).max(0.0)
    } else {
        0.0
    };
    let rise_time = match (t10, t90) {
        (Some(a), Some(b_t)) => Some(b_t - a),
        _ => None,
    };
    // The closed loop J th'' + (b + kd) th' + kp th = kp target is second order only without
    // integral action; with ki != 0 it is third order and these two numbers would not describe it.
    // They also ignore torque saturation.
    let (wn, zeta) = if ki == 0.0 && kp > 0.0 {
        let wn = (kp / j).sqrt();
        (Value::from(wn), Value::from((b + kd) / (2.0 * j * wn)))
    } else {
        (Value::Null, Value::Null)
    };
    let mut warnings: Vec<String> = Vec::new();
    // Settled means inside the 2 % band at the last step: then the settling time is the last time
    // it was outside. If it is outside at the end, it never settled in this run.
    let settled = t_abs > 1e-12 && (theta - target).abs() <= 0.02 * t_abs;
    let settling = if t_abs <= 1e-12 || settled { Value::from(last_outside_2pct) } else { Value::Null };
    if t_abs > 1e-12 && !settled {
        warnings.push(format!(
            "still outside the 2 % band at the end ({duration} s): settling_time_2pct_s is null and steady_state_error_rad is only the error at the end"
        ));
    }
    if sat_steps > 0 {
        warnings.push("the torque saturated: closed_loop_wn_rad_s and closed_loop_zeta describe the unsaturated loop only".into());
    }
    done(json!({
        "target_rad": target,
        "final_position_rad": theta,
        "steady_state_error_rad": target - theta,
        "overshoot_pct": overshoot_pct,
        "rise_time_s": rise_time.map(finite_json).unwrap_or(Value::Null),
        "settling_time_2pct_s": settling,
        "settled": if t_abs > 1e-12 { Value::from(settled) } else { Value::Null },
        "peak_torque_Nm": peak_torque,
        "saturation_pct": sat_steps as f64 / (steps + 1) as f64 * 100.0,
        "mechanical_energy_J": energy_j,
        "closed_loop_wn_rad_s": wn,
        "closed_loop_zeta": zeta,
        "warnings": warnings,
    }));
}
