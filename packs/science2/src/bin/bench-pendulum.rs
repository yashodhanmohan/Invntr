#![forbid(unsafe_code)]
//! Rigid pendulum at any amplitude, with optional viscous damping, released from rest:
//!
//!   theta'' + 2 zeta w0 theta' + w0^2 sin(theta) = 0,   w0 = sqrt(g / L)
//!
//! Exact period without damping: T = T0 * 2 K(k) / pi with k = sin(a / 2) and T0 = 2 pi sqrt(L / g).
//! Since K(k) = pi / (2 AGM(1, sqrt(1 - k^2))), T / T0 = 1 / AGM(1, cos(a / 2)): no table, no series.
//!
//! The time history is a fixed-step classical RK4. Zero crossings (period) and turning points
//! (amplitude decay) are located inside a step by cubic Hermite interpolation, which has the same
//! order as the integrator, so the readings are not limited by the sampling.
//!
//! Energies are per kilogram of bob (point mass on a massless rod), tension is over the weight.

use bench_protocol::{Request, done, fail, out};
use bench_science::finite_json;
use serde_json::{Value, json};
use std::f64::consts::PI;
use std::fmt::Write as _;

/// Standard acceleration of gravity, exact by definition (3rd CGPM, 1901).
const G_STANDARD: f64 = 9.80665;

/// Arithmetic-geometric mean of two positive numbers (quadratic convergence).
fn agm(a0: f64, b0: f64) -> f64 {
    let (mut a, mut b) = (a0, b0);
    for _ in 0..64 {
        if (a - b).abs() <= 1e-15 * a.abs() {
            break;
        }
        let m = 0.5 * (a + b);
        b = (a * b).sqrt();
        a = m;
    }
    0.5 * (a + b)
}

/// A number input, or its default when absent. Anything that is not a finite number is refused.
fn num(req: &Request, key: &str, default: f64) -> f64 {
    match req.inputs.get(key) {
        None | Some(Value::Null) => default,
        Some(v) => v.as_f64().filter(|x| x.is_finite()).unwrap_or_else(|| {
            fail(&format!("input '{key}' must be a finite number, got {v}"), Some(&format!("write a number, for example {key}={default}")))
        }),
    }
}

/// Cubic Hermite interpolant on one step: values y0, y1 and slopes d0, d1 at s = 0 and s = 1.
fn hermite(s: f64, y0: f64, d0: f64, y1: f64, d1: f64, h: f64) -> f64 {
    let s2 = s * s;
    let s3 = s2 * s;
    (2.0 * s3 - 3.0 * s2 + 1.0) * y0 + (s3 - 2.0 * s2 + s) * h * d0 + (3.0 * s2 - 2.0 * s3) * y1 + (s3 - s2) * h * d1
}

/// Where the Hermite interpolant crosses zero in the step (y0 and y1 of opposite sign), by bisection.
fn hermite_root(y0: f64, d0: f64, y1: f64, d1: f64, h: f64) -> f64 {
    if y1 == 0.0 {
        return 1.0;
    }
    let (mut lo, mut hi) = (0.0_f64, 1.0_f64);
    for _ in 0..60 {
        let mid = 0.5 * (lo + hi);
        if (hermite(mid, y0, d0, y1, d1, h) > 0.0) == (y0 > 0.0) {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    0.5 * (lo + hi)
}

fn main() {
    let req = Request::read();
    let length = num(&req, "length_m", 1.0);
    let g = num(&req, "gravity_m_per_s2", G_STANDARD);
    let amp_deg = num(&req, "amplitude_deg", 30.0);
    let zeta = num(&req, "damping_ratio", 0.0);
    let periods = num(&req, "periods", 10.0);
    let spp = num(&req, "steps_per_period", 2000.0);
    let tol_pct = num(&req, "small_angle_tolerance_pct", 1.0);

    if length <= 0.0 {
        fail(&format!("length_m must be above 0 m, got {length}"), Some("write the distance from the pivot to the bob, for example length_m=1.0"));
    }
    if g <= 0.0 {
        fail(&format!("gravity_m_per_s2 must be above 0 m/s^2, got {g}"), Some("write the local gravity, for example gravity_m_per_s2=9.80665 (Moon: 1.62)"));
    }
    if amp_deg <= 0.0 || amp_deg >= 180.0 {
        fail(
            &format!("amplitude_deg must be above 0 and below 180 deg, got {amp_deg}"),
            Some("write the release angle from the vertical, for example amplitude_deg=30; at 180 deg the pendulum balances upright and the period is infinite"),
        );
    }
    if zeta < 0.0 || zeta > 5.0 {
        fail(&format!("damping_ratio must be between 0 and 5, got {zeta}"), Some("write the fraction of critical damping, for example damping_ratio=0.02 (0 for none)"));
    }
    if periods < 1.0 || periods > 1000.0 || periods.fract() != 0.0 {
        fail(&format!("periods must be a whole number from 1 to 1000, got {periods}"), Some("write how many exact periods to simulate, for example periods=10"));
    }
    if spp < 100.0 || spp > 20000.0 || spp.fract() != 0.0 {
        fail(&format!("steps_per_period must be a whole number from 100 to 20000, got {spp}"), Some("write the RK4 steps in one exact period, for example steps_per_period=2000"));
    }
    if tol_pct < 1e-4 || tol_pct > 50.0 {
        fail(&format!("small_angle_tolerance_pct must be between 0.0001 and 50 %, got {tol_pct}"), Some("write the period error you accept from T0 = 2 pi sqrt(L/g), for example small_angle_tolerance_pct=1"));
    }

    // Closed forms.
    let a = amp_deg.to_radians();
    let w0 = (g / length).sqrt();
    let t0 = 2.0 * PI / w0;
    let mean = agm(1.0, (0.5 * a).cos());
    let ratio = 1.0 / mean;
    let t_exact = t0 * ratio;
    // (T0 - T) / T: negative, the small-angle formula always reads short.
    let err_pct = (mean - 1.0) * 100.0;
    let small_angle_ok = err_pct.abs() <= tol_pct;
    // Largest amplitude at which the small-angle period stays inside the tolerance: 1 - AGM = tol.
    let limit_deg = {
        let (mut lo, mut hi) = (0.0_f64, PI);
        for _ in 0..80 {
            let mid = 0.5 * (lo + hi);
            if 1.0 - agm(1.0, (0.5 * mid).cos()) < tol_pct / 100.0 {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        (0.5 * (lo + hi)).to_degrees()
    };
    let e0 = 2.0 * g * length * (0.5 * a).sin().powi(2); // g L (1 - cos a), J/kg
    let bottom_speed = 2.0 * (g * length).sqrt() * (0.5 * a).sin(); // sqrt(2 g L (1 - cos a))

    // RK4 time history.
    let n_steps = (periods * spp) as usize;
    let h = t_exact / spp;
    let c = 2.0 * zeta * w0;
    let w2 = w0 * w0;
    if c * h > 1.0 {
        let need = (c * t_exact).ceil();
        fail(
            &format!("the step is too coarse for this damping: 2 zeta w0 h = {:.3}, RK4 needs it at or below 1", c * h),
            Some(&format!("raise steps_per_period to at least {need}, or lower damping_ratio")),
        );
    }
    let acc = |th: f64, om: f64| -c * om - w2 * th.sin();
    let energy = |th: f64, om: f64| 0.5 * length * length * om * om + 2.0 * g * length * (0.5 * th).sin().powi(2);

    let stride = n_steps.div_ceil(4000).max(1);
    let mut csv = String::with_capacity(64 * (n_steps / stride + 4));
    csv.push_str("t_s,theta_deg,omega_rad_per_s,energy_J_per_kg\n");
    let _ = writeln!(csv, "{:.9e},{:.9e},{:.9e},{:.9e}", 0.0, amp_deg, 0.0, e0);

    let (mut th, mut om) = (a, 0.0_f64);
    let mut crossings: Vec<f64> = vec![];
    let mut peaks: Vec<(f64, f64)> = vec![(0.0, a)];
    let mut first_pass_speed: Option<f64> = None;
    let mut drift = 0.0_f64;
    let mut e_end = e0;
    for i in 0..n_steps {
        let t = i as f64 * h;
        let k1o = acc(th, om);
        let (k2t, k2o) = (om + 0.5 * h * k1o, acc(th + 0.5 * h * om, om + 0.5 * h * k1o));
        let (k3t, k3o) = (om + 0.5 * h * k2o, acc(th + 0.5 * h * k2t, om + 0.5 * h * k2o));
        let (k4t, k4o) = (om + h * k3o, acc(th + h * k3t, om + h * k3o));
        let th1 = th + h / 6.0 * (om + 2.0 * k2t + 2.0 * k3t + k4t);
        let om1 = om + h / 6.0 * (k1o + 2.0 * k2o + 2.0 * k3o + k4o);
        if !th1.is_finite() || !om1.is_finite() {
            fail("the integration blew up", Some("raise steps_per_period"));
        }
        let a1 = acc(th1, om1);
        if (th > 0.0 && th1 <= 0.0) || (th < 0.0 && th1 >= 0.0) {
            let s = hermite_root(th, om, th1, om1, h);
            crossings.push(t + s * h);
            if first_pass_speed.is_none() {
                first_pass_speed = Some(length * hermite(s, om, k1o, om1, a1, h).abs());
            }
        }
        if (om > 0.0 && om1 <= 0.0) || (om < 0.0 && om1 >= 0.0) {
            let s = hermite_root(om, k1o, om1, a1, h);
            peaks.push((t + s * h, hermite(s, th, om, th1, om1, h)));
        }
        th = th1;
        om = om1;
        e_end = energy(th, om);
        drift = drift.max((e_end - e0).abs());
        if (i + 1) % stride == 0 || i + 1 == n_steps {
            let _ = writeln!(csv, "{:.9e},{:.9e},{:.9e},{:.9e}", (i + 1) as f64 * h, th.to_degrees(), om, e_end);
        }
    }
    if let Err(e) = std::fs::write(out("trace.csv"), &csv) {
        fail(&format!("cannot write out/trace.csv: {e}"), None);
    }
    let mut pk = String::from("t_s,theta_deg,amplitude_deg\n");
    for (t, x) in &peaks {
        let _ = writeln!(pk, "{:.9e},{:.9e},{:.9e}", t, x.to_degrees(), x.abs().to_degrees());
    }
    if let Err(e) = std::fs::write(out("peaks.csv"), &pk) {
        fail(&format!("cannot write out/peaks.csv: {e}"), None);
    }

    // Readings from the trace.
    let damped = zeta > 0.0;
    let rk4_period = (crossings.len() >= 2).then(|| 2.0 * (crossings[crossings.len() - 1] - crossings[0]) / (crossings.len() - 1) as f64);
    let rk4_rel = if damped { None } else { rk4_period.map(|p| (p - t_exact).abs() / t_exact) };
    let drift_rel = if damped { None } else { Some(drift / e0) };
    let (t_last, a_last) = peaks[peaks.len() - 1];
    let a_last = a_last.abs();
    let decay = (damped && peaks.len() >= 2 && a_last > 0.0 && t_last > 0.0).then(|| (a / a_last).ln() / t_last);
    let ratio_per_cycle = match (decay, rk4_period) {
        (Some(d), Some(p)) => Some((-d * p).exp()),
        _ => None,
    };
    let bottom_tension = first_pass_speed.map(|v| 1.0 + v * v / (g * length));

    let mut warnings: Vec<String> = vec![];
    if !small_angle_ok {
        warnings.push(format!(
            "T0 = 2 pi sqrt(L/g) reads {:.3} % short of the exact period at {amp_deg} deg; it stays within {tol_pct} % only up to {limit_deg:.2} deg",
            err_pct.abs()
        ));
    }
    if rk4_rel.is_some_and(|r| r > 1e-6) {
        warnings.push(format!("the RK4 period is off the exact one by {:.2e} (relative): raise steps_per_period", rk4_rel.unwrap_or(0.0)));
    }
    if drift_rel.is_some_and(|r| r > 1e-6) {
        warnings.push(format!("the energy drifts by {:.2e} (relative) with no damping: raise steps_per_period", drift_rel.unwrap_or(0.0)));
    }
    if zeta >= 1.0 {
        warnings.push("damping_ratio is 1 or more: the pendulum creeps back without swinging, so the trace gives no period and no decay rate".into());
    } else if damped && peaks.len() < 3 {
        warnings.push("fewer than two turning points after release: raise periods to read a decay rate".into());
    }
    if amp_deg > 90.0 {
        warnings.push("above 90 deg this holds for a rigid rod only: a string goes slack".into());
    }

    let opt = |x: Option<f64>| x.map(finite_json).unwrap_or(Value::Null);
    done(json!({
        "small_angle_period_s": finite_json(t0),
        "exact_period_s": finite_json(t_exact),
        "period_ratio": finite_json(ratio),
        "small_angle_error_pct": finite_json(err_pct),
        "small_angle_ok": small_angle_ok,
        "small_angle_limit_deg": finite_json(limit_deg),
        "natural_frequency_rad_per_s": finite_json(w0),
        "rk4_period_s": opt(rk4_period),
        "rk4_period_rel_error": opt(rk4_rel),
        "energy_initial_J_per_kg": finite_json(e0),
        "energy_drift_rel": opt(drift_rel),
        "energy_final_fraction": finite_json(e_end / e0),
        "bottom_speed_m_per_s": finite_json(bottom_speed),
        "rk4_bottom_speed_m_per_s": opt(first_pass_speed),
        "bottom_tension_over_weight": opt(bottom_tension),
        "decay_rate_per_s": opt(decay),
        "decay_rate_theory_per_s": if damped { finite_json(zeta * w0) } else { Value::Null },
        "damping_ratio_measured": opt(decay.map(|d| d / w0)),
        "amplitude_ratio_per_cycle": opt(ratio_per_cycle),
        "half_amplitude_time_s": opt(decay.filter(|d| *d > 0.0).map(|d| std::f64::consts::LN_2 / d)),
        "damped_period_small_angle_s": if damped && zeta < 1.0 { finite_json(t0 / (1.0 - zeta * zeta).sqrt()) } else { Value::Null },
        "quality_factor": if damped { finite_json(0.5 / zeta) } else { Value::Null },
        "amplitude_final_deg": finite_json(a_last.to_degrees()),
        "turning_points": peaks.len(),
        "steps": n_steps,
        "step_s": finite_json(h),
        "duration_s": finite_json(n_steps as f64 * h),
        "warnings": warnings,
        "trace_file": "trace.csv",
        "peaks_file": "peaks.csv",
    }));
}
