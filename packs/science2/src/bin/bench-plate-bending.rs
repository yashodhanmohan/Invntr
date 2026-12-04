#![forbid(unsafe_code)]
//! Thin rectangular plate, simply supported on all four edges, by the Navier double sine series
//! (Kirchhoff theory, small deflections).
//!
//! The plate lies on 0 <= x <= a, 0 <= y <= b. A load q(x, y) = sum q_mn sin(m pi x/a) sin(n pi y/b)
//! gives w = sum q_mn / (pi^4 D (m^2/a^2 + n^2/b^2)^2) sin sin, D = E h^3 / (12 (1 - nu^2)),
//! Mx = -D (w_xx + nu w_yy), My = -D (w_yy + nu w_xx), Mxy = -D (1 - nu) w_xy, surface stress 6 M / h^2.
//! Three loads, all centred, so only odd harmonics appear: a uniform pressure, one half sine wave
//! of pressure in each direction (the one-term closed form), and a force at the centre, either a
//! true point or spread evenly over a rectangle.

use bench_protocol::{Request, done, fail, out};
use bench_science::finite_json;
use serde_json::{Value, json};
use std::f64::consts::PI;
use std::fmt::Write as _;

#[derive(Clone, Copy, PartialEq)]
enum Load {
    Uniform,
    Sinusoidal,
    Point,
}

/// sin(m pi / 2) for odd m: +1, -1, +1, ...
fn s_half(m: usize) -> f64 {
    if (m / 2) % 2 == 0 { 1.0 } else { -1.0 }
}

/// The factor of the load's sine series along one side (length `len`, patch width `patch`),
/// for the odd harmonic m. The two factors and the amplitude multiply to q_mn.
fn factor(load: Load, m: usize, len: f64, patch: f64) -> f64 {
    let mf = m as f64;
    match load {
        // 1 = sum over odd m of 4/(pi m) sin(m pi x / len)
        Load::Uniform => 4.0 / (PI * mf),
        Load::Sinusoidal => {
            if m == 1 {
                1.0
            } else {
                0.0
            }
        }
        // a unit force per unit width spread evenly over `patch`, centred: (2/len) sin(m pi/2) sinc(m pi patch / (2 len))
        Load::Point => {
            let z = mf * PI * patch / (2.0 * len);
            let sinc = if z.abs() < 1e-6 { 1.0 - z * z / 6.0 } else { z.sin() / z };
            2.0 / len * s_half(m) * sinc
        }
    }
}

/// Sine and cosine of m pi t on a grid of g points over 0..1, exact at the ends and the middle.
fn basis(g: usize, harmonics: &[usize]) -> (Vec<Vec<f64>>, Vec<Vec<f64>>) {
    let mut s = vec![vec![0.0; harmonics.len()]; g];
    let mut c = vec![vec![0.0; harmonics.len()]; g];
    for i in 0..g {
        let t = i as f64 / (g - 1) as f64;
        for (k, &m) in harmonics.iter().enumerate() {
            if i == 0 {
                c[i][k] = 1.0;
            } else if i == g - 1 {
                c[i][k] = -1.0; // cos(m pi), m odd
            } else if 2 * i == g - 1 {
                s[i][k] = s_half(m);
            } else {
                let arg = m as f64 * PI * t;
                s[i][k] = arg.sin();
                c[i][k] = arg.cos();
            }
        }
    }
    (s, c)
}

/// f[i][j] = sum over k, l of w[k][l] wx[k] wy[l] bx[i][k] by[j][l].
fn synth(w: &[Vec<f64>], wx: &[f64], wy: &[f64], bx: &[Vec<f64>], by: &[Vec<f64>]) -> Vec<Vec<f64>> {
    let g = bx.len();
    let (kx, ly) = (wx.len(), wy.len());
    let mut t = vec![vec![0.0; g]; kx];
    for k in 0..kx {
        for j in 0..g {
            let mut sum = 0.0;
            for l in 0..ly {
                sum += w[k][l] * wy[l] * by[j][l];
            }
            t[k][j] = sum * wx[k];
        }
    }
    let mut f = vec![vec![0.0; g]; g];
    for i in 0..g {
        for j in 0..g {
            let mut sum = 0.0;
            for k in 0..kx {
                sum += bx[i][k] * t[k][j];
            }
            f[i][j] = sum;
        }
    }
    f
}

fn num(req: &Request, key: &str, default: f64) -> f64 {
    match req.inputs.get(key) {
        None | Some(Value::Null) => default,
        Some(v) => match v.as_f64() {
            Some(x) if x.is_finite() => x,
            _ => fail(&format!("input '{key}' must be a finite number, got {v}"), Some(&format!("{key}={default}"))),
        },
    }
}

fn csv_num(x: f64) -> String {
    if x.is_finite() { format!("{x:.9e}") } else { String::new() }
}

fn main() {
    let req = Request::read();

    // ---- inputs, in SI ----
    let a = num(&req, "a_m", 1.0);
    let b = num(&req, "b_m", 1.0);
    let h = num(&req, "h_mm", 10.0) * 1e-3;
    let e = num(&req, "E_GPa", 200.0) * 1e9;
    let nu = num(&req, "nu", 0.3);
    let pressure = num(&req, "pressure_kPa", 10.0) * 1e3;
    let force = num(&req, "force_N", 1000.0);
    let patch_x = num(&req, "patch_x_mm", 0.0) * 1e-3;
    let patch_y = num(&req, "patch_y_mm", 0.0) * 1e-3;
    let allow = num(&req, "allow_MPa", 0.0) * 1e6;
    let terms_in = num(&req, "terms", 399.0);
    let grid_in = num(&req, "grid", 41.0);
    let load = match req.str("load").unwrap_or("uniform") {
        "uniform" => Load::Uniform,
        "sinusoidal" => Load::Sinusoidal,
        "point" => Load::Point,
        other => fail(&format!("load '{other}' is not known"), Some("load=\"uniform\", \"sinusoidal\" or \"point\"")),
    };

    if !(a > 0.0 && b > 0.0) {
        fail("the sides a_m and b_m must be greater than 0 m", Some("a_m=1.0 b_m=1.5"));
    }
    if h <= 0.0 {
        fail("the thickness h_mm must be greater than 0 mm", Some("h_mm=10"));
    }
    if e <= 0.0 {
        fail("Young's modulus E_GPa must be greater than 0 GPa", Some("E_GPa=200 (steel), 70 (aluminium)"));
    }
    if !(0.0..0.5).contains(&nu) {
        fail("Poisson's ratio nu must be at least 0 and below 0.5", Some("nu=0.3"));
    }
    if !(1.0..=1999.0).contains(&terms_in) || terms_in.fract() != 0.0 {
        fail("terms must be a whole number from 1 to 1999", Some("terms=399"));
    }
    if !(5.0..=201.0).contains(&grid_in) || grid_in.fract() != 0.0 {
        fail("grid must be a whole number from 5 to 201", Some("grid=41"));
    }
    if allow < 0.0 {
        fail("allow_MPa must be 0 (no stress check) or a positive stress in MPa", Some("allow_MPa=160"));
    }
    let amp = match load {
        Load::Uniform | Load::Sinusoidal => {
            if pressure == 0.0 {
                fail("pressure_kPa is 0: there is no load on the plate", Some("pressure_kPa=10"));
            }
            pressure
        }
        Load::Point => {
            if force == 0.0 {
                fail("force_N is 0: there is no load on the plate", Some("force_N=1000"));
            }
            if patch_x < 0.0 || patch_y < 0.0 {
                fail("patch_x_mm and patch_y_mm cannot be negative", Some("patch_x_mm=50 patch_y_mm=50, or both 0 for a true point"));
            }
            if (patch_x == 0.0) != (patch_y == 0.0) {
                fail(
                    "give both patch_x_mm and patch_y_mm, or neither: a load on a line is not handled",
                    Some("patch_x_mm=50 patch_y_mm=50, or both 0 for a true point"),
                );
            }
            if patch_x > a * (1.0 + 1e-12) || patch_y > b * (1.0 + 1e-12) {
                fail("the load patch is larger than the plate", Some("patch_x_mm at most a_m*1000, patch_y_mm at most b_m*1000"));
            }
            force
        }
    };
    let true_point = load == Load::Point && patch_x == 0.0;

    // Only odd harmonics carry a centred load; an even top harmonic adds nothing.
    let mut nmax = terms_in as usize;
    if nmax % 2 == 0 {
        nmax -= 1;
    }
    if load == Load::Sinusoidal {
        nmax = 1;
    }
    let mut g = grid_in as usize;
    if g % 2 == 0 {
        g += 1; // the centre must be a grid point
    }

    let d = e * h * h * h / (12.0 * (1.0 - nu * nu));
    let short = a.min(b);

    // ---- series coefficients ----
    let harm: Vec<usize> = (1..=nmax).step_by(2).collect();
    let kn = harm.len();
    let fx: Vec<f64> = harm.iter().map(|&m| factor(load, m, a, patch_x)).collect();
    let fy: Vec<f64> = harm.iter().map(|&n| factor(load, n, b, patch_y)).collect();
    let mut w = vec![vec![0.0; kn]; kn];
    for k in 0..kn {
        let ma = harm[k] as f64 / a;
        for l in 0..kn {
            let nb = harm[l] as f64 / b;
            let s = ma * ma + nb * nb;
            w[k][l] = amp * fx[k] * fy[l] / (PI.powi(4) * d * s * s);
        }
    }

    // Centre values with every harmonic up to `top`: deflection, Mx, My.
    let centre = |top: usize| -> (f64, f64, f64) {
        let count = harm.iter().take_while(|&&m| m <= top).count();
        let (mut sw, mut sa, mut sb) = (0.0, 0.0, 0.0);
        // small terms first
        for k in (0..count).rev() {
            let m = harm[k] as f64;
            let sm = s_half(harm[k]);
            let (mut rw, mut ra, mut rb) = (0.0, 0.0, 0.0);
            for l in (0..count).rev() {
                let n = harm[l] as f64;
                let t = w[k][l] * s_half(harm[l]);
                rw += t;
                ra += t * m * m;
                rb += t * n * n;
            }
            sw += sm * rw;
            sa += sm * ra;
            sb += sm * rb;
        }
        let mx = d * PI * PI * (sa / (a * a) + nu * sb / (b * b));
        let my = d * PI * PI * (sb / (b * b) + nu * sa / (a * a));
        (sw, mx, my)
    };

    let mut levels = Vec::new();
    let mut n = 1usize;
    while n < nmax {
        levels.push(n);
        n = 2 * n + 1;
    }
    levels.push(nmax);
    let mut convergence = Vec::new();
    let mut conv_csv = String::from("terms,deflection_centre_mm,moment_x_centre_N_m_per_m,moment_y_centre_N_m_per_m\n");
    let mut last = (0.0, 0.0, 0.0);
    for &top in &levels {
        let (cw, cmx, cmy) = centre(top);
        last = (cw, cmx, cmy);
        let (mx_v, my_v) = if true_point { (f64::NAN, f64::NAN) } else { (cmx, cmy) };
        convergence.push(json!({
            "terms": top,
            "deflection_centre_mm": finite_json(cw * 1e3),
            "moment_x_centre_N_m_per_m": finite_json(mx_v),
            "moment_y_centre_N_m_per_m": finite_json(my_v),
        }));
        let _ = writeln!(conv_csv, "{top},{},{},{}", csv_num(cw * 1e3), csv_num(mx_v), csv_num(my_v));
    }
    let (w_c, mx_c, my_c) = last;

    // What the upper half of the harmonics changed: an upper bound on what is still missing.
    let (trunc_w, trunc_m) = if nmax >= 3 {
        let mut half = nmax / 2;
        if half % 2 == 0 {
            half -= 1;
        }
        let (hw, hmx, hmy) = centre(half.max(1));
        let tw = ((w_c - hw) / w_c).abs();
        let tm = ((mx_c - hmx) / mx_c).abs().max(((my_c - hmy) / my_c).abs());
        (tw, if true_point { f64::NAN } else { tm })
    } else if load == Load::Sinusoidal {
        (0.0, 0.0)
    } else {
        (f64::NAN, f64::NAN)
    };

    // ---- fields on the grid ----
    let (sx, cx) = basis(g, &harm);
    let (sy, cy) = basis(g, &harm);
    let ones = vec![1.0; kn];
    let hm: Vec<f64> = harm.iter().map(|&m| m as f64).collect();
    let hm2: Vec<f64> = hm.iter().map(|m| m * m).collect();
    let f_w = synth(&w, &ones, &ones, &sx, &sy);
    let f_a = synth(&w, &hm2, &ones, &sx, &sy);
    let f_b = synth(&w, &ones, &hm2, &sx, &sy);
    let f_c = synth(&w, &hm, &hm, &cx, &cy);
    let to_stress = 6.0 / (h * h);
    let mid = (g - 1) / 2;

    let mut field_csv = String::from("x_m,y_m,deflection_mm,moment_x_N_m_per_m,moment_y_N_m_per_m,moment_xy_N_m_per_m,von_mises_MPa\n");
    let (mut w_max, mut w_at) = (0.0f64, (a / 2.0, b / 2.0));
    let (mut m_max, mut m_at) = (0.0f64, (a / 2.0, b / 2.0));
    let mut vm_max = 0.0f64;
    for i in 0..g {
        let x = a * i as f64 / (g - 1) as f64;
        for j in 0..g {
            let y = b * j as f64 / (g - 1) as f64;
            let wv = f_w[i][j];
            let mut mx = d * PI * PI * (f_a[i][j] / (a * a) + nu * f_b[i][j] / (b * b));
            let mut my = d * PI * PI * (f_b[i][j] / (b * b) + nu * f_a[i][j] / (a * a));
            let mut mxy = -d * (1.0 - nu) * PI * PI / (a * b) * f_c[i][j];
            // Under a true point force the moment series does not converge at the load itself.
            if true_point && i == mid && j == mid {
                mx = f64::NAN;
                my = f64::NAN;
                mxy = f64::NAN;
            }
            let vm = to_stress * (mx * mx - mx * my + my * my + 3.0 * mxy * mxy).sqrt();
            if wv.abs() > w_max.abs() {
                w_max = wv;
                w_at = (x, y);
            }
            if mx.is_finite() {
                let mean = 0.5 * (mx + my);
                let rad = (0.25 * (mx - my) * (mx - my) + mxy * mxy).sqrt();
                let p = (mean + rad).abs().max((mean - rad).abs());
                if p > m_max {
                    m_max = p;
                    m_at = (x, y);
                }
                vm_max = vm_max.max(vm);
            }
            let _ = writeln!(
                field_csv,
                "{},{},{},{},{},{},{}",
                csv_num(x),
                csv_num(y),
                csv_num(wv * 1e3),
                csv_num(mx),
                csv_num(my),
                csv_num(mxy),
                csv_num(vm * 1e-6)
            );
        }
    }
    let twist_corner = (d * (1.0 - nu) * PI * PI / (a * b) * f_c[0][0]).abs();
    let corner_force = 2.0 * twist_corner;

    if std::fs::write(out("deflection.csv"), field_csv).is_err() || std::fs::write(out("convergence.csv"), conv_csv).is_err() {
        fail("cannot write the csv files under out/", None);
    }

    // ---- coefficients in the textbook form (s = shorter side) ----
    let (c_w, c_m, c_r, total, basis_text) = match load {
        Load::Uniform => (
            d / (amp * short.powi(4)),
            1.0 / (amp * short * short),
            1.0 / (amp * short * short),
            amp * a * b,
            "deflection w D/(q s^4), moments M/(q s^2), corner force R/(q s^2); s = shorter side",
        ),
        Load::Sinusoidal => (
            d / (amp * short.powi(4)),
            1.0 / (amp * short * short),
            1.0 / (amp * short * short),
            amp * a * b * 4.0 / (PI * PI),
            "deflection w D/(q0 s^4), moments M/(q0 s^2), corner force R/(q0 s^2); s = shorter side",
        ),
        Load::Point => (d / (amp * short * short), 1.0 / amp, 1.0 / amp, amp, "deflection w D/(P s^2), moments M/P, corner force R/P; s = shorter side"),
    };
    let (m_short, m_long) = if a <= b { (mx_c, my_c) } else { (my_c, mx_c) };
    let nan_if_point = |x: f64| if true_point { f64::NAN } else { x };

    // ---- checks ----
    let mut warnings: Vec<String> = Vec::new();
    let mut notes: Vec<String> = Vec::new();
    let w_over_h = w_max.abs() / h;
    let h_over_s = h / short;
    let small_ok = w_over_h <= 0.5;
    if !small_ok {
        warnings.push(format!(
            "deflection is {:.2} of the thickness (limit 0.5): membrane stretching is ignored, so the real plate deflects less and the linear numbers are not valid",
            w_over_h
        ));
    }
    let thin_ok = h_over_s <= 0.1;
    if !thin_ok {
        warnings.push(format!("thickness is {:.3} of the shorter side (limit 0.1): shear deformation is ignored, the real plate deflects more", h_over_s));
    }
    let conv_w_ok = trunc_w.is_finite() && trunc_w <= 1e-4;
    let conv_m_ok = true_point || (trunc_m.is_finite() && trunc_m <= 1e-3);
    if !trunc_w.is_finite() {
        warnings.push("one harmonic is too few to tell whether the series has settled; use terms of 3 or more (399 is the default)".to_string());
    } else {
        if !conv_w_ok {
            warnings.push(format!("the deflection series has not settled: the upper half of the harmonics still changed it by {:.1e} (limit 1e-4); raise terms", trunc_w));
        }
        if !conv_m_ok {
            warnings.push(format!("the moment series has not settled: the upper half of the harmonics still changed it by {:.1e} (limit 1e-3); raise terms", trunc_m));
        }
    }
    let stress_ok = if allow > 0.0 && !true_point {
        let pass = vm_max <= allow;
        if !pass {
            warnings.push(format!("von Mises stress {:.1} MPa exceeds allow_MPa {:.1} MPa", vm_max * 1e-6, allow * 1e-6));
        }
        Some(pass)
    } else {
        None
    };
    if true_point {
        notes.push("a true point force gives unbounded moments in thin-plate theory: moments and stresses are null; set patch_x_mm and patch_y_mm to the size of the contact".into());
    }
    if load == Load::Point && !true_point {
        let need = 4.0 * (a / patch_x).max(b / patch_y);
        if (nmax as f64) < need {
            notes.push(format!("the patch is small against the plate: use terms of at least {:.0} to resolve it", need.ceil()));
        }
    }
    let ok = small_ok && thin_ok && conv_w_ok && conv_m_ok && stress_ok.unwrap_or(true);

    done(json!({
        "ok": ok,
        "warnings": warnings,
        "notes": notes,
        "checks": {
            "small_deflection": small_ok,
            "thin_plate": thin_ok,
            "deflection_series_settled": conv_w_ok,
            "moment_series_settled": conv_m_ok,
            "stress_within_allowable": stress_ok,
        },
        "flexural_rigidity_N_m": finite_json(d),
        "load_total_N": finite_json(total),
        "deflection_centre_mm": finite_json(w_c * 1e3),
        "deflection_max_mm": finite_json(w_max * 1e3),
        "deflection_max_at_m": [finite_json(w_at.0), finite_json(w_at.1)],
        "deflection_coeff": finite_json(w_c * c_w),
        "moment_x_centre_N_m_per_m": finite_json(nan_if_point(mx_c)),
        "moment_y_centre_N_m_per_m": finite_json(nan_if_point(my_c)),
        "moment_coeff_short_span": finite_json(nan_if_point(m_short * c_m)),
        "moment_coeff_long_span": finite_json(nan_if_point(m_long * c_m)),
        "moment_max_N_m_per_m": finite_json(nan_if_point(m_max)),
        "moment_max_at_m": if true_point { Value::Null } else { json!([m_at.0, m_at.1]) },
        "stress_max_MPa": finite_json(nan_if_point(m_max * to_stress * 1e-6)),
        "von_mises_max_MPa": finite_json(nan_if_point(vm_max * 1e-6)),
        "twist_corner_N_m_per_m": finite_json(twist_corner),
        "corner_force_N": finite_json(corner_force),
        "corner_force_coeff": finite_json(corner_force * c_r),
        "deflection_over_thickness": finite_json(w_over_h),
        "span_over_deflection": finite_json(short / w_max.abs()),
        "thickness_over_span": finite_json(h_over_s),
        "terms_used": nmax,
        "harmonics_per_side": kn,
        "grid_used": g,
        "truncation_rel_deflection": finite_json(trunc_w),
        "truncation_rel_moment": finite_json(trunc_m),
        "coeff_basis": basis_text,
        "convergence": convergence,
        "files": ["deflection.csv", "convergence.csv"],
    }));
}
