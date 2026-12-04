#![forbid(unsafe_code)]
//! Step-index optical fibre (weakly guiding LP modes, Gloge 1971) and symmetric slab waveguide.
//!
//! Fibre: NA = sqrt(n1^2 - n2^2), V = 2 pi a NA / lambda, LP_lm cutoffs from the zeros of J
//! (LP_0m: j_{1,m-1} with j_{1,0} = 0; LP_lm, l >= 1: j_{l-1,m}), effective index of every guided
//! mode from u J_{l-1}(u)/J_l(u) = -w K_{l-1}(w)/K_l(w), u^2 + w^2 = V^2, mode-field diameter by
//! Marcuse's fit. Slab: V = (pi d / lambda) NA (half-thickness convention, V = k0 (d/2) NA),
//! TE_m: tan(u - m pi/2) = w/u, TM_m: tan(u - m pi/2) = (n1^2/n2^2) w/u.
//!
//! No table is stored: J_n comes from Bessel's integral, K_n from its integral representation,
//! both by the trapezoid rule (which converges geometrically for these integrands), and the
//! zeros of J by bisection.

use bench_protocol::{Request, done, fail, out};
use bench_science::finite_json;
use serde_json::{Map, Value, json};
use std::f64::consts::PI;
use std::fmt::Write as _;

/// Exact mode enumeration is done up to this V (cost grows like V^3).
const V_ENUM_MAX: f64 = 150.0;
/// Rows of the mode table kept in the readings (the csv holds all of them).
const MODES_IN_READINGS: usize = 12;

/// J_n(x) = (1/pi) int_0^pi cos(n t - x sin t) dt, trapezoid rule. The integrand is periodic and
/// entire, so the error is of the order of J_{2m-n}(x), far below 1e-16 for m = n + x + 40.
fn bessel_j(n: u32, x: f64) -> f64 {
    let nn = n as f64;
    let m = (nn + x.abs()) as usize + 40;
    let h = PI / m as f64;
    let mut s = 0.5 * (1.0 + if n % 2 == 0 { 1.0 } else { -1.0 });
    for k in 1..m {
        let t = k as f64 * h;
        s += (nn * t - x * t.sin()).cos();
    }
    s / m as f64
}

/// ln K_n(x), x > 0, from K_n(x) = int_0^inf exp(-x cosh t) cosh(n t) dt, trapezoid step 0.1
/// (error of the order exp(-pi^2/h)). The exponent is shifted by its maximum so that tiny x with
/// large n (K huge) and large x (K tiny) both stay in range.
fn ln_bessel_k(n: u32, x: f64) -> f64 {
    let nn = n as f64;
    let h = 0.1;
    let expo = |t: f64| -x * t.cosh() + nn * t;
    let mut emax = f64::NEG_INFINITY;
    let mut kmax = 0usize;
    loop {
        let t = kmax as f64 * h;
        let e = expo(t);
        if e > emax {
            emax = e;
        }
        if e < emax - 60.0 || t > 745.0 {
            break;
        }
        kmax += 1;
    }
    let term = |t: f64| (expo(t) - emax).exp() * 0.5 * (1.0 + (-2.0 * nn * t).exp());
    let mut s = 0.5 * term(0.0);
    for k in 1..=kmax {
        s += term(k as f64 * h);
    }
    emax + (h * s).ln()
}

/// w K_{|l-1|}(w) / K_l(w); 0 in the limit w -> 0.
fn w_k_ratio(l: u32, w: f64) -> f64 {
    if !(w > 1e-290) {
        return 0.0;
    }
    let lower = if l == 0 { 1 } else { l - 1 };
    w * (ln_bessel_k(lower, w) - ln_bessel_k(l, w)).exp()
}

/// The zeros of J_l in (0, xmax], ascending. J_l is positive on (0, l], so the scan starts there;
/// consecutive zeros are more than 3 apart, so a step of 0.2 cannot miss one.
fn bessel_j_zeros(l: u32, xmax: f64) -> Vec<f64> {
    let mut zeros = Vec::new();
    let mut a = l as f64;
    let mut fa = if l == 0 { 1.0 } else { bessel_j(l, a) };
    while a < xmax {
        let b = (a + 0.2).min(xmax);
        let fb = bessel_j(l, b);
        if (fa > 0.0) != (fb > 0.0) {
            let (mut lo, mut hi, lo_pos) = (a, b, fa > 0.0);
            for _ in 0..200 {
                let mid = 0.5 * (lo + hi);
                if mid <= lo || mid >= hi {
                    break;
                }
                if (bessel_j(l, mid) > 0.0) == lo_pos {
                    lo = mid;
                } else {
                    hi = mid;
                }
            }
            zeros.push(0.5 * (lo + hi));
        }
        a = b;
        fa = fb;
    }
    zeros
}

/// The root u of the LP_lm characteristic equation between the mode's cutoff `lo` and `hi`
/// (the next zero of J_l, or V if that comes first). On that interval
/// F(u) = u J_{l-1}(u)/J_l(u) + w K_{l-1}(w)/K_l(w) (with J_{-1} = -J_1, K_{-1} = K_1) falls from
/// positive to negative exactly once.
fn solve_lp(l: u32, v: f64, lo: f64, hi: f64) -> f64 {
    let f = |u: f64| {
        let w = (v * v - u * u).max(0.0).sqrt();
        let jm = if l == 0 { -bessel_j(1, u) } else { bessel_j(l - 1, u) };
        u * jm / bessel_j(l, u) + w_k_ratio(l, w)
    };
    let (mut a, mut b) = (lo, hi);
    for _ in 0..200 {
        let mid = 0.5 * (a + b);
        if mid <= a || mid >= b {
            break;
        }
        if f(mid) > 0.0 {
            a = mid;
        } else {
            b = mid;
        }
    }
    0.5 * (a + b)
}

/// Fraction of the mode power carried in the core (Gloge 1971):
/// 1 - (u^2/V^2) (1 - K_l^2 / (K_{l-1} K_{l+1})).
fn core_power_fraction(l: u32, u: f64, w: f64, v: f64) -> f64 {
    if !(w > 1e-290) {
        return if l >= 2 { (l as f64 - 1.0) / l as f64 } else { 0.0 };
    }
    let r = w_k_ratio(l, w) / w; // K_{l-1}/K_l
    let kappa = 1.0 / (r * (r + 2.0 * l as f64 / w)); // K_{l+1} = K_{l-1} + (2l/w) K_l
    1.0 - (u * u) / (v * v) * (1.0 - kappa)
}

/// Marcuse's fit of the Gaussian spot radius of LP01: w0/a = 0.65 + 1.619 V^-1.5 + 2.879 V^-6.
fn marcuse_w0_over_a(v: f64) -> f64 {
    0.65 + 1.619 * v.powf(-1.5) + 2.879 * v.powi(-6)
}

struct LpMode {
    l: u32,
    m: u32,
    cutoff_v: f64,
    u: f64,
    w: f64,
    b: f64,
    n_eff: f64,
    core_fraction: f64,
}

fn lp_mode(l: u32, m: u32, cutoff_v: f64, upper: f64, v: f64, n_clad: f64, na2: f64) -> LpMode {
    let u = solve_lp(l, v, cutoff_v, upper);
    let w = ((v - u) * (v + u)).max(0.0).sqrt();
    let b = (w * w / (v * v)).clamp(0.0, 1.0);
    LpMode { l, m, cutoff_v, u, w, b, n_eff: (n_clad * n_clad + b * na2).sqrt(), core_fraction: core_power_fraction(l, u, w, v) }
}

/// Root of u - m pi/2 - atan(rho w / u) = 0 on (m pi/2, min(V, (m+1) pi/2)): slab mode m.
fn solve_slab(m: usize, v: f64, rho: f64) -> f64 {
    let base = m as f64 * PI / 2.0;
    let (mut a, mut b) = (base, v.min(base + PI / 2.0));
    for _ in 0..200 {
        let mid = 0.5 * (a + b);
        if mid <= a || mid >= b {
            break;
        }
        let w = (v * v - mid * mid).max(0.0).sqrt();
        if mid - base - (rho * w / mid).atan() < 0.0 {
            a = mid;
        } else {
            b = mid;
        }
    }
    0.5 * (a + b)
}

fn num(req: &Request, key: &str, unit: &str) -> f64 {
    match req.inputs.get(key) {
        Some(v) => match v.as_f64() {
            Some(x) if x.is_finite() => x,
            _ => fail(&format!("input '{key}' must be a finite number ({unit})"), Some(&format!("write {key}=<number in {unit}>"))),
        },
        None => fail(&format!("input '{key}' is missing"), Some(&format!("write {key}=<number in {unit}>"))),
    }
}

fn write_csv(name: &str, text: &str) {
    if let Err(e) = std::fs::write(out(name), text) {
        fail(&format!("cannot write out/{name}: {e}"), None);
    }
}

fn main() {
    let req = Request::read();
    let geometry = req.str("geometry").unwrap_or("fiber").to_string();
    let n_core = num(&req, "n_core", "refractive index");
    let n_clad = num(&req, "n_clad", "refractive index");
    let lambda_nm = num(&req, "wavelength_nm", "nm");
    if n_clad < 1.0 {
        fail(&format!("n_clad = {n_clad} is below 1"), Some("give the cladding refractive index, 1 or more (silica is about 1.444 at 1550 nm)"));
    }
    if n_core <= n_clad {
        fail(
            &format!("n_core = {n_core} is not above n_clad = {n_clad}: nothing is guided"),
            Some("the core index must exceed the cladding index, for example n_core=1.4492 n_clad=1.4440"),
        );
    }
    if lambda_nm <= 0.0 {
        fail(&format!("wavelength_nm = {lambda_nm} must be positive"), Some("write the vacuum wavelength in nm, for example wavelength_nm=1550"));
    }
    let lambda_um = lambda_nm / 1000.0;
    let na2 = (n_core - n_clad) * (n_core + n_clad);
    let na = na2.sqrt();
    let acceptance_deg = na.min(1.0).asin().to_degrees();
    let contrast_percent = 100.0 * na2 / (2.0 * n_core * n_core);
    let mut warnings: Vec<String> = Vec::new();
    if contrast_percent > 5.0 && geometry == "fiber" {
        warnings.push(format!(
            "index contrast {contrast_percent:.1} % is not weak: LP modes are an approximation here (scalar theory assumes about 1 % or less)"
        ));
    }

    match geometry.as_str() {
        "fiber" => {
            let a_um = num(&req, "core_radius_um", "um");
            if a_um <= 0.0 {
                fail(&format!("core_radius_um = {a_um} must be positive"), Some("write the core radius in micrometres, for example core_radius_um=4.1"));
            }
            let k0 = 2.0 * PI / lambda_um;
            let v = k0 * a_um * na;
            if !(v.is_finite() && v >= 1e-6) {
                fail(
                    &format!("the V number {v:.3e} is not a finite number of at least 1e-6"),
                    Some("check core_radius_um, wavelength_nm and the two indices (V = 2 pi a NA / lambda; telecom fibre is about 2)"),
                );
            }
            let j01 = bessel_j_zeros(0, 3.0).first().copied().unwrap_or_else(|| fail("internal: first zero of J0 not found", None));
            let j11 = bessel_j_zeros(1, 4.5).first().copied().unwrap_or_else(|| fail("internal: first zero of J1 not found", None));
            let cutoff_nm = 2.0 * PI * a_um * na / j01 * 1000.0;
            let single_mode = v < j01;

            // Guided modes.
            let mut modes: Vec<LpMode> = Vec::new();
            let enumerated = v <= V_ENUM_MAX;
            if enumerated {
                let mut zeros: Vec<Vec<f64>> = vec![bessel_j_zeros(0, v), bessel_j_zeros(1, v)];
                let mut l = 0u32;
                loop {
                    while zeros.len() <= l as usize {
                        let next = zeros.len() as u32;
                        zeros.push(bessel_j_zeros(next, v));
                    }
                    let cutoffs: Vec<f64> = if l == 0 {
                        std::iter::once(0.0).chain(zeros[1].iter().copied()).collect()
                    } else {
                        zeros[l as usize - 1].clone()
                    };
                    let cutoffs: Vec<f64> = cutoffs.into_iter().filter(|c| *c < v).collect();
                    if cutoffs.is_empty() {
                        break;
                    }
                    for (i, c) in cutoffs.iter().enumerate() {
                        let upper = zeros[l as usize].get(i).copied().unwrap_or(v).min(v);
                        modes.push(lp_mode(l, i as u32 + 1, *c, upper, v, n_clad, na2));
                    }
                    l += 1;
                }
            } else {
                modes.push(lp_mode(0, 1, 0.0, j01.min(v), v, n_clad, na2));
                modes.push(lp_mode(1, 1, j01, j11.min(v), v, n_clad, na2));
                warnings.push(format!(
                    "V = {v:.1} is above {V_ENUM_MAX}: modes are not enumerated one by one; the count is the estimate V^2/2 and only LP01 and LP11 are solved"
                ));
            }
            modes.sort_by(|p, q| q.n_eff.total_cmp(&p.n_eff));
            let lp_count = modes.len();
            let mode_count: usize = modes.iter().map(|m| if m.l == 0 { 2 } else { 4 }).sum();
            let lp01 = modes.iter().find(|m| m.l == 0 && m.m == 1).unwrap_or_else(|| fail("internal: LP01 not found", None));
            let lp11 = modes.iter().find(|m| m.l == 1 && m.m == 1);

            // Mode-field diameter (Marcuse), inside the range of the fit only.
            let marcuse_ok = (0.8..=2.5).contains(&v);
            let mfd_um = if marcuse_ok { Some(2.0 * a_um * marcuse_w0_over_a(v)) } else { None };
            if !marcuse_ok {
                warnings.push(format!("V = {v:.3} is outside 0.8 to 2.5, where Marcuse's mode-field fit holds: no mode-field diameter is given"));
            }
            if v < 1.0 {
                warnings.push(format!("V = {v:.3} is low: LP01 is weakly bound (b = {:.2e}) and will leak at any bend", lp01.b));
            }

            // Files: every guided mode; LP01 against wavelength; LP01 radial field.
            let mut csv = String::from("mode,l,m,cutoff_V,u,w,b,n_eff,core_power_fraction,degeneracy\n");
            for m in &modes {
                let _ = writeln!(
                    csv,
                    "LP{}{},{},{},{:.9},{:.9},{:.9},{:.9},{:.9},{:.6},{}",
                    m.l,
                    m.m,
                    m.l,
                    m.m,
                    m.cutoff_v,
                    m.u,
                    m.w,
                    m.b,
                    m.n_eff,
                    m.core_fraction,
                    if m.l == 0 { 2 } else { 4 }
                );
            }
            write_csv("modes.csv", &csv);

            let mut csv = String::from("wavelength_nm,v_number,b_lp01,neff_lp01,mode_field_diameter_um,single_mode\n");
            for i in 0..=80 {
                let lam = lambda_nm * (0.5 + 1.5 * i as f64 / 80.0);
                let vi = v * lambda_nm / lam;
                let mi = lp_mode(0, 1, 0.0, j01.min(vi), vi, n_clad, na2);
                let mfd = if (0.8..=2.5).contains(&vi) { format!("{:.6}", 2.0 * a_um * marcuse_w0_over_a(vi)) } else { String::new() };
                let _ = writeln!(csv, "{:.4},{:.9},{:.9},{:.9},{},{}", lam, vi, mi.b, mi.n_eff, mfd, if vi < j01 { 1 } else { 0 });
            }
            write_csv("dispersion.csv", &csv);

            let mut csv = String::from("r_um,field_lp01,gaussian_marcuse\n");
            let ln_k0w = if lp01.w > 1e-290 { Some(ln_bessel_k(0, lp01.w)) } else { None };
            let j0u = bessel_j(0, lp01.u);
            for i in 0..=120 {
                let rho = 3.0 * i as f64 / 120.0;
                let field = if rho <= 1.0 {
                    bessel_j(0, lp01.u * rho)
                } else {
                    match ln_k0w {
                        Some(lk) => j0u * (ln_bessel_k(0, lp01.w * rho) - lk).exp(),
                        None => j0u,
                    }
                };
                let gauss = mfd_um.map(|d| format!("{:.9}", (-(rho * a_um / (0.5 * d)).powi(2)).exp())).unwrap_or_default();
                let _ = writeln!(csv, "{:.6},{:.9},{}", rho * a_um, field, gauss);
            }
            write_csv("field_lp01.csv", &csv);

            let mut table = Map::new();
            for m in modes.iter().take(MODES_IN_READINGS) {
                table.insert(
                    format!("LP{}{}", m.l, m.m),
                    json!({
                        "l": m.l, "m": m.m,
                        "cutoff_V": finite_json(m.cutoff_v),
                        "b": finite_json(m.b),
                        "n_eff": finite_json(m.n_eff),
                        "core_power_fraction": finite_json(m.core_fraction),
                        "degeneracy": if m.l == 0 { 2 } else { 4 },
                    }),
                );
            }
            let count_or_null = |n: usize| if enumerated { json!(n) } else { Value::Null };
            done(json!({
                "geometry": "fiber",
                "convention": "weakly guiding LP modes; V = 2 pi a NA / lambda with a the core radius; mode_count counts both polarisations and both orientations (LP0m: 2, LPlm with l >= 1: 4)",
                "numerical_aperture": finite_json(na),
                "acceptance_half_angle_deg": finite_json(acceptance_deg),
                "index_contrast_percent": finite_json(contrast_percent),
                "v_number": finite_json(v),
                "single_mode": single_mode,
                "lp11_cutoff_V": finite_json(j01),
                "cutoff_wavelength_nm": finite_json(cutoff_nm),
                "lp_mode_count": count_or_null(lp_count),
                "mode_count": count_or_null(mode_count),
                "mode_count_estimate": finite_json(v * v / 2.0),
                "u_lp01": finite_json(lp01.u),
                "w_lp01": finite_json(lp01.w),
                "b_lp01": finite_json(lp01.b),
                "neff_lp01": finite_json(lp01.n_eff),
                "beta_lp01_per_um": finite_json(k0 * lp01.n_eff),
                "core_power_fraction_lp01": finite_json(lp01.core_fraction),
                "b_lp11": lp11.map(|m| finite_json(m.b)).unwrap_or(Value::Null),
                "neff_lp11": lp11.map(|m| finite_json(m.n_eff)).unwrap_or(Value::Null),
                "mode_field_diameter_um": mfd_um.map(finite_json).unwrap_or(Value::Null),
                "mfd_over_core_diameter": mfd_um.map(|d| finite_json(d / (2.0 * a_um))).unwrap_or(Value::Null),
                "modes": Value::Object(table),
                "modes_listed": lp_count.min(MODES_IN_READINGS),
                "warnings": warnings,
            }));
        }
        "slab" => {
            let d_um = num(&req, "slab_thickness_um", "um");
            if d_um <= 0.0 {
                fail(&format!("slab_thickness_um = {d_um} must be positive"), Some("write the full core thickness in micrometres, for example slab_thickness_um=1.0"));
            }
            let k0 = 2.0 * PI / lambda_um;
            let v = PI * d_um * na / lambda_um;
            if !(v.is_finite() && v >= 1e-6) {
                fail(
                    &format!("the V number {v:.3e} is not a finite number of at least 1e-6"),
                    Some("check slab_thickness_um, wavelength_nm and the two indices (V = pi d NA / lambda)"),
                );
            }
            let count_f = (v / (PI / 2.0)).ceil().max(1.0);
            if count_f > 1.0e6 {
                fail(
                    &format!("V = {v:.3e} gives {count_f:.0} modes per polarisation: too many to list"),
                    Some("use a thinner slab or a longer wavelength (V = pi d NA / lambda below about 1e6)"),
                );
            }
            let count = count_f as usize;
            let single_mode = count == 1;
            let cutoff_nm = 2.0 * d_um * na * 1000.0; // TE1 and TM1 appear at V = pi/2
            let rho_tm = (n_core / n_clad).powi(2);
            let neff_of = |u: f64| {
                let b = (((v - u) * (v + u)).max(0.0) / (v * v)).clamp(0.0, 1.0);
                (b, (n_clad * n_clad + b * na2).sqrt())
            };
            let listed = count.min(5000);
            if listed < count {
                warnings.push(format!("{count} modes per polarisation: only the first {listed} are solved and written to modes.csv"));
            }
            let mut csv = String::from("m,cutoff_V,b_te,n_eff_te,b_tm,n_eff_tm\n");
            let mut table = Map::new();
            let (mut te0, mut tm0) = ((0.0, n_clad), (0.0, n_clad));
            for m in 0..listed {
                let te = neff_of(solve_slab(m, v, 1.0));
                let tm = neff_of(solve_slab(m, v, rho_tm));
                if m == 0 {
                    te0 = te;
                    tm0 = tm;
                }
                let _ = writeln!(csv, "{},{:.9},{:.9},{:.9},{:.9},{:.9}", m, m as f64 * PI / 2.0, te.0, te.1, tm.0, tm.1);
                if m < MODES_IN_READINGS {
                    table.insert(
                        format!("m{m:02}"),
                        json!({
                            "m": m,
                            "cutoff_V": finite_json(m as f64 * PI / 2.0),
                            "b": finite_json(te.0),
                            "n_eff": finite_json(te.1),
                            "b_tm": finite_json(tm.0),
                            "n_eff_tm": finite_json(tm.1),
                        }),
                    );
                }
            }
            write_csv("modes.csv", &csv);

            let mut csv = String::from("wavelength_nm,v_number,b_te0,neff_te0,b_tm0,neff_tm0,single_mode\n");
            for i in 0..=80 {
                let lam = lambda_nm * (0.5 + 1.5 * i as f64 / 80.0);
                let vi = v * lambda_nm / lam;
                let b_of = |u: f64| (((vi - u) * (vi + u)).max(0.0) / (vi * vi)).clamp(0.0, 1.0);
                let (bte, btm) = (b_of(solve_slab(0, vi, 1.0)), b_of(solve_slab(0, vi, rho_tm)));
                let _ = writeln!(
                    csv,
                    "{:.4},{:.9},{:.9},{:.9},{:.9},{:.9},{}",
                    lam,
                    vi,
                    bte,
                    (n_clad * n_clad + bte * na2).sqrt(),
                    btm,
                    (n_clad * n_clad + btm * na2).sqrt(),
                    if vi <= PI / 2.0 { 1 } else { 0 }
                );
            }
            write_csv("dispersion.csv", &csv);

            done(json!({
                "geometry": "slab",
                "convention": "symmetric slab, full core thickness d; V = (pi d / lambda) NA = k0 (d/2) NA; TE_m and TM_m are guided for V > m pi/2, so each polarisation has ceil(V / (pi/2)) modes; mode_count is TE plus TM",
                "numerical_aperture": finite_json(na),
                "acceptance_half_angle_deg": finite_json(acceptance_deg),
                "index_contrast_percent": finite_json(contrast_percent),
                "v_number": finite_json(v),
                "single_mode": single_mode,
                "cutoff_wavelength_nm": finite_json(cutoff_nm),
                "te_mode_count": count,
                "tm_mode_count": count,
                "mode_count": 2 * count,
                "b_te0": finite_json(te0.0),
                "neff_te0": finite_json(te0.1),
                "beta_te0_per_um": finite_json(k0 * te0.1),
                "b_tm0": finite_json(tm0.0),
                "neff_tm0": finite_json(tm0.1),
                "modes": Value::Object(table),
                "modes_listed": listed.min(MODES_IN_READINGS),
                "warnings": warnings,
            }));
        }
        other => fail(&format!("unknown geometry '{other}'"), Some("use geometry=\"fiber\" (step-index fibre) or geometry=\"slab\" (symmetric slab waveguide)")),
    }
}
