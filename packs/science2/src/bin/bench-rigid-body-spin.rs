#![forbid(unsafe_code)]
//! Torque-free rotation of a rigid body: Euler's equations in the principal body frame,
//!   I1 w1' = (I2 - I3) w2 w3,  I2 w2' = (I3 - I1) w3 w1,  I3 w3' = (I1 - I2) w1 w2,
//! integrated by classical RK4. Reports the conserved energy and |L| and how well RK4 kept them,
//! the polhode period (closed form, Landau & Lifshitz Mechanics section 37, Jacobi elliptic
//! functions; and measured from the time history), the body-frame precession rate of an
//! axisymmetric body (I3 - I1)/I1 w3, and the stability of steady spin about each principal axis
//! (linearised closed form, and a perturbed RK4 probe that measures the growth or wobble rate).

use bench_protocol::{Request, done, fail, out};
use bench_science::finite_json;
use serde_json::{Map, Value, json};
use std::f64::consts::PI;
use std::fmt::Write as _;

type V3 = [f64; 3];

fn euler(i: V3, w: V3) -> V3 {
    [(i[1] - i[2]) * w[1] * w[2] / i[0], (i[2] - i[0]) * w[2] * w[0] / i[1], (i[0] - i[1]) * w[0] * w[1] / i[2]]
}

fn axpy(w: V3, h: f64, k: V3) -> V3 {
    [w[0] + h * k[0], w[1] + h * k[1], w[2] + h * k[2]]
}

fn rk4(i: V3, w: V3, h: f64) -> V3 {
    let k1 = euler(i, w);
    let k2 = euler(i, axpy(w, 0.5 * h, k1));
    let k3 = euler(i, axpy(w, 0.5 * h, k2));
    let k4 = euler(i, axpy(w, h, k3));
    [
        w[0] + h / 6.0 * (k1[0] + 2.0 * k2[0] + 2.0 * k3[0] + k4[0]),
        w[1] + h / 6.0 * (k1[1] + 2.0 * k2[1] + 2.0 * k3[1] + k4[1]),
        w[2] + h / 6.0 * (k1[2] + 2.0 * k2[2] + 2.0 * k3[2] + k4[2]),
    ]
}

fn energy(i: V3, w: V3) -> f64 {
    0.5 * (i[0] * w[0] * w[0] + i[1] * w[1] * w[1] + i[2] * w[2] * w[2])
}

fn ang_mom(i: V3, w: V3) -> f64 {
    // Scaled by the largest moment so that very small or very large moments do not under- or overflow.
    let s = i[0].max(i[1]).max(i[2]);
    s * ((i[0] / s * w[0]).powi(2) + (i[1] / s * w[1]).powi(2) + (i[2] / s * w[2]).powi(2)).sqrt()
}

fn norm(w: V3) -> f64 {
    (w[0] * w[0] + w[1] * w[1] + w[2] * w[2]).sqrt()
}

fn angle_deg(a: V3, b: V3) -> f64 {
    let c = (a[0] * b[0] + a[1] * b[1] + a[2] * b[2]) / (norm(a) * norm(b));
    c.clamp(-1.0, 1.0).acos().to_degrees()
}

/// Complete elliptic integral of the first kind K(m), m = k^2 in [0, 1), by the AGM.
fn ellip_k(m: f64) -> Option<f64> {
    if !(0.0..1.0).contains(&m) {
        return None;
    }
    let (mut a, mut b) = (1.0_f64, (1.0 - m).sqrt());
    for _ in 0..64 {
        let an = 0.5 * (a + b);
        b = (a * b).sqrt();
        a = an;
        if (a - b).abs() <= 1e-16 * a {
            break;
        }
    }
    Some(PI / (2.0 * a))
}

/// Polhode period by Landau & Lifshitz section 37 with sorted moments s0 <= s1 <= s2.
/// Returns (period, regime) where regime names the sorted axis the polhode circles.
fn polhode_period(s: V3, e: f64, m2: f64) -> (Option<f64>, &'static str) {
    if (s[2] - s[0]).abs() <= 1e-12 * s[2] {
        return (None, "sphere");
    }
    let d = m2 - 2.0 * e * s[1];
    if d.abs() <= 1e-12 * m2 {
        // With two equal moments this is spin in the plane of the equal pair: it does not move.
        let pair = (s[1] - s[0]).abs() <= 1e-12 * s[2] || (s[2] - s[1]).abs() <= 1e-12 * s[2];
        return (None, if pair { "steady" } else { "separatrix" });
    }
    let (lam2, k2, regime) = if d > 0.0 {
        ((s[2] - s[1]) * (m2 - 2.0 * e * s[0]) / (s[0] * s[1] * s[2]), (s[1] - s[0]) * (2.0 * e * s[2] - m2) / ((s[2] - s[1]) * (m2 - 2.0 * e * s[0])), "largest")
    } else {
        ((s[1] - s[0]) * (2.0 * e * s[2] - m2) / (s[0] * s[1] * s[2]), (s[2] - s[1]) * (m2 - 2.0 * e * s[0]) / ((s[1] - s[0]) * (2.0 * e * s[2] - m2)), "smallest")
    };
    if !(lam2 > 0.0) || !lam2.is_finite() {
        return (None, "steady");
    }
    let k2 = if k2.is_finite() { k2.max(0.0) } else { return (None, regime) };
    match ellip_k(k2) {
        Some(k) => (Some(4.0 * k / lam2.sqrt()), regime),
        None => (None, regime),
    }
}

/// Times at which `f` changes sign between samples (linear interpolation).
fn crossing(t0: f64, h: f64, a: f64, b: f64) -> Option<f64> {
    if a * b < 0.0 { Some(t0 + h * a / (a - b)) } else { None }
}

fn num(req: &Request, k: &str) -> f64 {
    match req.f64(k) {
        Some(x) if x.is_finite() => x,
        Some(_) => fail(&format!("{k} is not a finite number"), Some(&format!("write {k} as an ordinary number"))),
        None => fail(&format!("{k} is missing or not a number"), Some(&format!("write {k} as a number, e.g. {k}=1.0"))),
    }
}

struct Probe {
    kind: &'static str,
    rate_closed: Option<f64>,
    rate_measured: Option<f64>,
    amplification: f64,
    wobble_amplification_closed: Option<f64>,
}

/// Steady spin `omega` about axis `a`, kicked by `eps * omega` along the next axis.
fn probe(i: V3, a: usize, omega: f64, eps: f64) -> Probe {
    let j = (a + 1) % 3;
    let k = (a + 2) % 3;
    // Only ratios of the moments matter: work with moments scaled to the largest.
    let big = i[0].max(i[1]).max(i[2]);
    let i: V3 = [i[0] / big, i[1] / big, i[2] / big];
    let scale = 1.0_f64;
    let q = (i[a] - i[j]) * (i[a] - i[k]) / (i[j] * i[k]);
    let tol = 1e-12 * scale * scale / (i[j] * i[k]);
    let (kind, rate) = if q > tol {
        ("stable", omega * q.sqrt())
    } else if q < -tol {
        ("unstable", omega * (-q).sqrt())
    } else {
        ("neutral", 0.0)
    };
    let duration = match kind {
        "stable" => 20.0 * PI / rate,
        "unstable" => 12.0 / rate,
        _ => 20.0 * PI / omega,
    };
    let n = 20000usize;
    let h = duration / n as f64;
    let mut w = [0.0; 3];
    w[a] = omega;
    w[j] = eps * omega;
    let perp = |w: V3| (w[j] * w[j] + w[k] * w[k]).sqrt();
    let mut amp_max = perp(w);
    let mut crosses: Vec<f64> = Vec::new();
    let (lo, hi) = (100.0 * eps * omega, 1000.0 * eps * omega);
    let (mut t_lo, mut t_hi) = (None, None);
    for s in 0..n {
        let t = s as f64 * h;
        let nw = rk4(i, w, h);
        if let Some(tc) = crossing(t, h, w[j], nw[j]) {
            crosses.push(tc);
        }
        let (p0, p1) = (perp(w), perp(nw));
        if t_lo.is_none() && p0 < lo && p1 >= lo {
            t_lo = Some(t + h * (lo.ln() - p0.ln()) / (p1.ln() - p0.ln()));
        }
        if t_hi.is_none() && p0 < hi && p1 >= hi {
            t_hi = Some(t + h * (hi.ln() - p0.ln()) / (p1.ln() - p0.ln()));
        }
        amp_max = amp_max.max(p1);
        w = nw;
    }
    let rate_measured = match kind {
        "stable" if crosses.len() >= 2 => Some(PI * (crosses.len() - 1) as f64 / (crosses[crosses.len() - 1] - crosses[0])),
        "unstable" => match (t_lo, t_hi) {
            (Some(a), Some(b)) if b > a => Some(10f64.ln() / (b - a)),
            _ => None,
        },
        _ => None,
    };
    // Linearised wobble: w_j = eps cos(pt), w_k = eps sqrt(I_j (I_a - I_j) / (I_k (I_a - I_k))) sin(pt).
    let wobble_amplification_closed = if kind == "stable" { Some(((i[j] * (i[a] - i[j])) / (i[k] * (i[a] - i[k]))).sqrt().max(1.0)) } else { None };
    Probe { kind, rate_closed: Some(rate), rate_measured, amplification: amp_max / (eps * omega), wobble_amplification_closed }
}

fn main() {
    let req = Request::read();
    let body = req.str("body").unwrap_or("moments").to_string();
    let i: V3 = match body.as_str() {
        "moments" => [num(&req, "I1_kg_m2"), num(&req, "I2_kg_m2"), num(&req, "I3_kg_m2")],
        "box" => {
            let m = num(&req, "mass_kg");
            let (x, y, z) = (num(&req, "size_x_m"), num(&req, "size_y_m"), num(&req, "size_z_m"));
            if !(m > 0.0) || !(x > 0.0) || !(y > 0.0) || !(z > 0.0) {
                fail("box mass and sizes must be positive", Some("give mass_kg, size_x_m, size_y_m, size_z_m above zero"));
            }
            [m * (y * y + z * z) / 12.0, m * (x * x + z * z) / 12.0, m * (x * x + y * y) / 12.0]
        }
        other => fail(&format!("body '{other}' is not known"), Some("write body='\"moments\"' (give I1..I3) or body='\"box\"' (give mass_kg and size_x_m..size_z_m)")),
    };
    for (n, x) in i.iter().enumerate() {
        if !(*x > 0.0) || !x.is_finite() {
            fail(&format!("principal moment I{} must be positive and finite, got {x}", n + 1), Some("give each principal moment of inertia above zero, in kg m^2"));
        }
    }
    let w0: V3 = [num(&req, "omega1_rad_per_s"), num(&req, "omega2_rad_per_s"), num(&req, "omega3_rad_per_s")];
    let omega0 = norm(w0);
    if !(omega0 > 0.0) {
        fail("the angular velocity is zero: nothing rotates", Some("give at least one of omega1_rad_per_s, omega2_rad_per_s, omega3_rad_per_s a nonzero value"));
    }
    let duration = num(&req, "duration_s");
    if !(duration > 0.0) {
        fail("duration_s must be above zero", Some("write duration_s=60"));
    }
    let steps_f = num(&req, "steps");
    if !(steps_f >= 100.0) || steps_f > 2.0e6 || steps_f.fract() != 0.0 {
        fail("steps must be a whole number from 100 to 2000000", Some("write steps=60000"));
    }
    let n = steps_f as usize;
    let eps = num(&req, "perturbation");
    if !(eps >= 1e-12 && eps <= 1e-5) {
        fail("perturbation must be between 1e-12 and 1e-5 (a fraction of the spin rate)", Some("write perturbation=1e-6"));
    }
    let h = duration / n as f64;
    let rate_scale = omega0 * (i[0] - i[1]).abs().max((i[1] - i[2]).abs()).max((i[2] - i[0]).abs()) / i[0].min(i[1]).min(i[2]);

    let mut warnings: Vec<String> = Vec::new();
    let imax = i[0].max(i[1]).max(i[2]);
    let isum = i[0] + i[1] + i[2];
    if 2.0 * imax > isum * (1.0 + 1e-12) {
        warnings.push("the moments break the triangle rule (largest <= sum of the other two): no real body has them".into());
    }
    if rate_scale * h > 0.05 {
        warnings.push(format!("the step is coarse ({:.3} rad of the fastest body-frame rate per step): raise steps", rate_scale * h));
    }

    // Sorted order of the moments (stable for ties), and the intermediate axis.
    let mut order = [0usize, 1, 2];
    order.sort_by(|a, b| i[*a].partial_cmp(&i[*b]).unwrap_or(std::cmp::Ordering::Equal).then(a.cmp(b)));
    let sorted: V3 = [i[order[0]], i[order[1]], i[order[2]]];
    let mid = order[1];

    let e0 = energy(i, w0);
    let l0 = ang_mom(i, w0);

    // Main time history.
    let stride = (n / 4000).max(1);
    let mut csv = String::from("t_s,omega1_rad_per_s,omega2_rad_per_s,omega3_rad_per_s,energy_J,angular_momentum_kg_m2_per_s,axis_deviation_deg\n");
    let row = |csv: &mut String, t: f64, w: V3| {
        let _ = writeln!(csv, "{t:.9e},{:.12e},{:.12e},{:.12e},{:.15e},{:.15e},{:.9e}", w[0], w[1], w[2], energy(i, w), ang_mom(i, w), angle_deg(w, w0));
    };
    row(&mut csv, 0.0, w0);
    let mut w = w0;
    let (mut de_max, mut dl_max, mut dw_max, mut dev_max) = (0.0_f64, 0.0_f64, 0.0_f64, 0.0_f64);
    let mut crosses: Vec<f64> = Vec::new();
    let mut wmin = w0;
    let mut wmax = w0;
    for s in 0..n {
        let t = s as f64 * h;
        let nw = rk4(i, w, h);
        if !nw.iter().all(|x| x.is_finite()) {
            fail("the integration blew up (non-finite angular velocity)", Some("raise steps or shorten duration_s"));
        }
        if let Some(tc) = crossing(t, h, w[mid], nw[mid]) {
            crosses.push(tc);
        }
        w = nw;
        de_max = de_max.max((energy(i, w) - e0).abs() / e0);
        dl_max = dl_max.max((ang_mom(i, w) - l0).abs() / l0);
        dw_max = dw_max.max(norm([w[0] - w0[0], w[1] - w0[1], w[2] - w0[2]]));
        dev_max = dev_max.max(angle_deg(w, w0));
        for c in 0..3 {
            wmin[c] = wmin[c].min(w[c]);
            wmax[c] = wmax[c].max(w[c]);
        }
        if (s + 1) % stride == 0 || s + 1 == n {
            row(&mut csv, (s + 1) as f64 * h, w);
        }
    }
    if de_max > 1e-6 || dl_max > 1e-6 {
        warnings.push(format!("RK4 drift is large (energy {de_max:.2e}, |L| {dl_max:.2e}): raise steps"));
    }

    // Closed forms.
    // The period depends only on ratios of the moments: scale them to the largest (no under/overflow).
    let big = sorted[2];
    let (t_closed, regime) = polhode_period([sorted[0] / big, sorted[1] / big, 1.0], e0 / big, (l0 / big) * (l0 / big));
    let t_measured = if crosses.len() >= 2 { Some(2.0 * (crosses[crosses.len() - 1] - crosses[0]) / (crosses.len() - 1) as f64) } else { None };
    if t_closed.is_some_and(|t| t > duration) {
        warnings.push("the history is shorter than one polhode period: raise duration_s to measure it".into());
    }
    let near = |a: f64, b: f64| (a - b).abs() <= 1e-12 * a.abs().max(b.abs());
    // Axisymmetric: the unique axis c, the pair a.
    let sym = if near(i[0], i[1]) && near(i[1], i[2]) {
        Some((2usize, 0usize))
    } else if near(i[0], i[1]) {
        Some((2, 0))
    } else if near(i[1], i[2]) {
        Some((0, 1))
    } else if near(i[0], i[2]) {
        Some((1, 0))
    } else {
        None
    };
    let body_precession = sym.map(|(c, a)| (i[c] - i[a]) / i[a] * w0[c]);
    let space_precession = sym.filter(|_| !(near(i[0], i[1]) && near(i[1], i[2]))).map(|(_, a)| l0 / i[a]);
    let regime_axis = match regime {
        "largest" => Some(order[2] + 1),
        "smallest" => Some(order[0] + 1),
        _ => None,
    };

    // Stability of steady spin about each principal axis, at the same spin rate.
    let mut stab = Map::new();
    let mut stab_csv = String::from("axis,moment_kg_m2,kind,rate_closed_rad_per_s,rate_measured_rad_per_s,amplification,wobble_amplification_closed\n");
    let mut unstable_axis = Value::Null;
    let mut kinds = ["neutral"; 3];
    for a in 0..3 {
        let p = probe(i, a, omega0, eps);
        kinds[a] = p.kind;
        if p.kind == "unstable" {
            unstable_axis = json!(a + 1);
        }
        let _ = writeln!(
            stab_csv,
            "{},{:.12e},{},{},{},{:.9e},{}",
            a + 1,
            i[a],
            p.kind,
            p.rate_closed.map(|x| format!("{x:.12e}")).unwrap_or_default(),
            p.rate_measured.map(|x| format!("{x:.12e}")).unwrap_or_default(),
            p.amplification,
            p.wobble_amplification_closed.map(|x| format!("{x:.12e}")).unwrap_or_default()
        );
        stab.insert(
            format!("axis_{}", a + 1),
            json!({
                "name": format!("axis {} (I = {:.6})", a + 1, i[a]),
                "moment_kg_m2": i[a],
                "kind": p.kind,
                "ok": p.kind != "unstable",
                "rate_closed_rad_per_s": p.rate_closed.map(finite_json).unwrap_or(Value::Null),
                "rate_measured_rad_per_s": p.rate_measured.map(finite_json).unwrap_or(Value::Null),
                "amplification": finite_json(p.amplification),
                "wobble_amplification_closed": p.wobble_amplification_closed.map(finite_json).unwrap_or(Value::Null),
            }),
        );
    }
    // The principal axis the spin starts nearest to (largest |omega_i|).
    let mut nearest = 0usize;
    for a in 1..3 {
        if w0[a].abs() > w0[nearest].abs() {
            nearest = a;
        }
    }
    let start_off_deg = (w0[nearest].abs() / omega0).clamp(-1.0, 1.0).acos().to_degrees();
    let spin_stable = kinds[nearest] != "unstable";
    if !spin_stable {
        warnings.push(format!(
            "spin starts {start_off_deg:.3} deg from axis {} , the intermediate axis: it flips over and back (tennis-racket effect){}",
            nearest + 1,
            t_closed.map(|t| format!(", every {:.4} s", t / 2.0)).unwrap_or_default()
        ));
    }
    let _ = std::fs::write(out("trace.csv"), &csv);
    let _ = std::fs::write(out("stability.csv"), &stab_csv);

    let fj = |x: Option<f64>| x.map(finite_json).unwrap_or(Value::Null);
    done(json!({
        "body": body,
        "I1_kg_m2": finite_json(i[0]),
        "I2_kg_m2": finite_json(i[1]),
        "I3_kg_m2": finite_json(i[2]),
        "omega0_rad_per_s": finite_json(omega0),
        "energy_J": finite_json(e0),
        "angular_momentum_kg_m2_per_s": finite_json(l0),
        "energy_drift_rel": finite_json(de_max),
        "angular_momentum_drift_rel": finite_json(dl_max),
        "omega1_final_rad_per_s": finite_json(w[0]),
        "omega2_final_rad_per_s": finite_json(w[1]),
        "omega3_final_rad_per_s": finite_json(w[2]),
        "omega_min_rad_per_s": [finite_json(wmin[0]), finite_json(wmin[1]), finite_json(wmin[2])],
        "omega_max_rad_per_s": [finite_json(wmax[0]), finite_json(wmax[1]), finite_json(wmax[2])],
        "omega_max_change_rad_per_s": finite_json(dw_max),
        "max_axis_deviation_deg": finite_json(dev_max),
        "polhode_period_s": fj(t_closed),
        "polhode_period_measured_s": fj(t_measured),
        "polhode_period_rel_error": fj(match (t_closed, t_measured) { (Some(a), Some(b)) => Some((b - a).abs() / a), _ => None }),
        "precession_rate_rad_per_s": fj(t_closed.map(|t| 2.0 * PI / t)),
        "precession_rate_measured_rad_per_s": fj(t_measured.map(|t| 2.0 * PI / t)),
        "body_precession_rate_rad_per_s": fj(body_precession),
        "space_precession_rate_rad_per_s": fj(space_precession),
        "polhode_circles_axis": regime_axis.map(|a| json!(a)).unwrap_or(Value::Null),
        "regime": regime,
        "nearest_axis": nearest + 1,
        "start_off_axis_deg": finite_json(start_off_deg),
        "unstable_axis": unstable_axis,
        "spin_stable": spin_stable,
        "stability": stab,
        "steps": n,
        "step_s": finite_json(h),
        "duration_s": finite_json(duration),
        "warnings": warnings,
        "trace_file": "out/trace.csv",
        "stability_file": "out/stability.csv",
    }));
}
