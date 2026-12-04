#![forbid(unsafe_code)]
//! Fraunhofer (far-field) diffraction at normal incidence: single slit, double slit, N-slit
//! grating and circular aperture. Scalar theory, one wavelength, intensity relative to the
//! central peak.
//!
//!   single slit   I/I0 = (sin b / b)^2,                      b = pi a sin(t) / lambda
//!   N slits       I/I0 = (sin b / b)^2 (sin N g / (N sin g))^2,  g = pi d sin(t) / lambda
//!   circle        I/I0 = (2 J1(x) / x)^2,                    x = pi D sin(t) / lambda
//!
//! Nothing is tabled: the Bessel functions are computed here (Bessel's integral by the trapezoid
//! rule, Hankel's expansion past x = 60) and every zero, side maximum and half-power point is
//! found by bisection.

use bench_protocol::{Request, done, fail, out};
use bench_science::finite_json;
use serde_json::{Map, Value, json};
use std::f64::consts::PI;
use std::fmt::Write as _;

/// (sin b / b)^2.
fn sinc2(b: f64) -> f64 {
    if b.abs() < 1e-4 {
        let b2 = b * b;
        1.0 - b2 / 3.0 + 2.0 * b2 * b2 / 45.0
    } else {
        let s = b.sin() / b;
        s * s
    }
}

/// (sin(N g) / (N sin g))^2 at u = d sin(t) / lambda (the order number), g = pi u.
fn array_factor(u: f64, n: f64) -> f64 {
    let g = PI * (u - u.round());
    if (n * g).abs() < 1e-4 {
        1.0 - (n * n - 1.0) * g * g / 3.0
    } else {
        let s = (n * g).sin() / (n * g.sin());
        s * s
    }
}

/// J_n(x) for x >= 0. Up to x = 60: Bessel's integral (1/2pi) int cos(n t - x sin t) dt over a
/// full period by the trapezoid rule, which is exact to rounding once the point count is well
/// past x (the aliases are J_{256-n}(x) and beyond). Past 60: Hankel's asymptotic expansion,
/// whose terms fall below 1e-17 long before they turn.
fn bessel_j(n: u32, x: f64) -> f64 {
    let nf = n as f64;
    if x <= 60.0 {
        const M: usize = 256;
        let mut s = 0.0;
        for k in 0..M {
            let t = 2.0 * PI * k as f64 / M as f64;
            s += (nf * t - x * t.sin()).cos();
        }
        s / M as f64
    } else {
        let mu = 4.0 * nf * nf;
        let (mut p, mut q) = (0.0, 0.0);
        let mut term = 1.0_f64;
        let mut k = 0usize;
        loop {
            match k % 4 {
                0 => p += term,
                1 => q += term,
                2 => p -= term,
                _ => q -= term,
            }
            k += 1;
            let odd = (2 * k - 1) as f64;
            let next = term * (mu - odd * odd) / (k as f64 * 8.0 * x);
            if next.abs() < 1e-17 || next.abs() > term.abs() || k > 60 {
                break;
            }
            term = next;
        }
        let chi = x - (nf / 2.0 + 0.25) * PI;
        (2.0 / (PI * x)).sqrt() * (p * chi.cos() - q * chi.sin())
    }
}

/// (2 J1(x) / x)^2, the Airy pattern.
fn airy(x: f64) -> f64 {
    let x = x.abs();
    if x < 1e-4 {
        1.0 - x * x / 4.0
    } else {
        let a = 2.0 * bessel_j(1, x) / x;
        a * a
    }
}

/// The root of f in [a, b], f changing sign there; halved until the floats run out.
fn bisect(f: impl Fn(f64) -> f64, mut a: f64, mut b: f64) -> f64 {
    let mut fa = f(a);
    for _ in 0..200 {
        let m = 0.5 * (a + b);
        if m == a || m == b {
            break;
        }
        let fm = f(m);
        if (fm > 0.0) == (fa > 0.0) {
            a = m;
            fa = fm;
        } else {
            b = m;
        }
    }
    0.5 * (a + b)
}

/// The first `count` positive zeros of J_n, by a sign scan in steps of 0.25 (zeros are about pi
/// apart) and bisection.
fn bessel_zeros(n: u32, count: usize) -> Vec<f64> {
    let mut zs = vec![];
    let mut x0 = 0.5 + n as f64;
    let mut f0 = bessel_j(n, x0);
    while zs.len() < count {
        let x1 = x0 + 0.25;
        let f1 = bessel_j(n, x1);
        if (f0 > 0.0) != (f1 > 0.0) {
            zs.push(bisect(|x| bessel_j(n, x), x0, x1));
        }
        x0 = x1;
        f0 = f1;
    }
    zs
}

/// The integer x is within 1e-9 of, if any (so that d/a = 5 is 5 whatever the floats say).
fn near_int(x: f64) -> Option<f64> {
    let r = x.round();
    ((x - r).abs() < 1e-9 * x.abs().max(1.0)).then_some(r)
}

/// Angle in degrees of sin(t) = s; s a hair past 1 from rounding counts as grazing.
fn deg(s: f64) -> f64 {
    s.min(1.0).asin().to_degrees()
}

/// Position on a flat screen at distance l (m), in mm: l tan(t). Infinite at grazing.
fn screen_mm(s: f64, l: f64) -> f64 {
    if s >= 1.0 { f64::INFINITY } else { 1e3 * l * s / (1.0 - s * s).sqrt() }
}

fn pos(req: &Request, k: &str, unit: &str) -> f64 {
    match req.f64(k) {
        Some(x) if x.is_finite() && x > 0.0 => x,
        Some(x) => fail(&format!("input '{k}' must be a positive number of {unit}, got {x}"), Some(&format!("write {k} as a number above 0, in {unit}"))),
        None => fail(&format!("input '{k}' is missing"), Some(&format!("give {k} as a positive number of {unit}"))),
    }
}

fn opt_pos(req: &Request, k: &str, unit: &str) -> Option<f64> {
    match req.inputs.get(k) {
        None | Some(Value::Null) => None,
        Some(_) => Some(pos(req, k, unit)),
    }
}

fn int(req: &Request, k: &str, lo: f64, hi: f64) -> f64 {
    match req.f64(k) {
        Some(x) if x.fract() == 0.0 && x >= lo && x <= hi => x,
        Some(x) => fail(&format!("input '{k}' must be a whole number from {lo} to {hi}, got {x}"), Some(&format!("write {k} as an integer between {lo} and {hi}"))),
        None => fail(&format!("input '{k}' is missing"), Some(&format!("give {k} as an integer between {lo} and {hi}"))),
    }
}

/// What a geometry hands back for the pattern file and the common checks.
struct Pattern {
    intensity: Box<dyn Fn(f64) -> f64>,
    envelope: Option<Box<dyn Fn(f64) -> f64>>,
    /// sin(t) the pattern file runs to when the caller sets no angle.
    sin_auto: f64,
    /// Extra samples (sin t >= 0) where the pattern is narrower than the grid.
    refine: Vec<f64>,
    /// Full width of the aperture (m), for the far-field check.
    width: f64,
    /// Smallest feature (m), for the scalar-theory check.
    feature: f64,
}

fn maximum(name: &str, s: f64, l: f64, intensity: f64) -> Map<String, Value> {
    let mut m = Map::new();
    m.insert("name".into(), json!(name));
    m.insert("sin_theta".into(), finite_json(s));
    m.insert("angle_deg".into(), finite_json(deg(s)));
    m.insert("position_mm".into(), finite_json(screen_mm(s, l)));
    m.insert("intensity_rel".into(), finite_json(intensity));
    m
}

/// Two point sources `sep` apart against the Rayleigh limit `limit` (both rad).
fn rayleigh_verdict(v: &mut Map<String, Value>, sep: Option<f64>, limit: Option<f64>) {
    let Some(sep) = sep else { return };
    let Some(limit) = limit else {
        fail("separation_urad cannot be judged: the aperture is narrower than the first zero needs (no dark fringe exists)", Some("use an aperture wider than one wavelength, or drop separation_urad"));
    };
    v.insert("resolved".into(), json!(sep >= limit));
    v.insert("resolution_margin".into(), finite_json(sep / limit));
}

fn single_slit(v: &mut Map<String, Value>, maxima: &mut Vec<Value>, warnings: &mut Vec<String>, lam: f64, a: f64, l: f64, sep: Option<f64>) -> Pattern {
    let r = lam / a;
    let zeros: Vec<f64> = (1..=5).map(|k| k as f64 * r).filter(|s| *s <= 1.0).collect();
    v.insert("zeros_deg".into(), json!(zeros.iter().map(|s| deg(*s)).collect::<Vec<_>>()));
    let mut limit = None;
    if let Some(&s) = zeros.first() {
        v.insert("first_zero_deg".into(), finite_json(deg(s)));
        v.insert("first_zero_mm".into(), finite_json(screen_mm(s, l)));
        v.insert("central_peak_width_mm".into(), finite_json(2.0 * screen_mm(s, l)));
        v.insert("rayleigh_limit_deg".into(), finite_json(deg(s)));
        v.insert("rayleigh_limit_urad".into(), finite_json(s.asin() * 1e6));
        limit = Some(s.asin());
    } else {
        warnings.push("the slit is narrower than one wavelength: sin t = lambda/a exceeds 1, so there is no dark fringe and the central peak fills the half-space".into());
    }
    maxima.push(Value::Object(maximum("central", 0.0, l, 1.0)));
    // Side maxima: d/db (sin b / b)^2 = 0 away from the zeros is tan b = b, one root in
    // (k pi, (k + 1/2) pi); there sin^2 b / b^2 = 1 / (1 + b^2).
    for k in 1..=5 {
        let b = bisect(|b| b.sin() - b * b.cos(), k as f64 * PI, (k as f64 + 0.5) * PI);
        let rel = 1.0 / (1.0 + b * b);
        let s = b / PI * r;
        if k == 1 {
            v.insert("first_side_max_beta_over_pi".into(), finite_json(b / PI));
            v.insert("first_side_max_rel".into(), finite_json(rel));
            if s <= 1.0 {
                v.insert("first_side_max_deg".into(), finite_json(deg(s)));
            }
        }
        if s <= 1.0 {
            let mut m = maximum(&format!("side {k}"), s, l, rel);
            m.insert("beta_over_pi".into(), finite_json(b / PI));
            maxima.push(Value::Object(m));
        }
    }
    let bh = bisect(|b| sinc2(b) - 0.5, 1.0, 2.0);
    v.insert("central_fwhm_lambda_over_width".into(), finite_json(2.0 * bh / PI));
    if bh / PI * r <= 1.0 {
        v.insert("central_fwhm_deg".into(), finite_json(2.0 * deg(bh / PI * r)));
    }
    rayleigh_verdict(v, sep, limit);
    Pattern { intensity: Box::new(move |s: f64| sinc2(PI * s / r)), envelope: None, sin_auto: 3.5 * r, refine: vec![], width: a, feature: a }
}

fn circular(v: &mut Map<String, Value>, maxima: &mut Vec<Value>, warnings: &mut Vec<String>, lam: f64, dia: f64, l: f64, sep: Option<f64>) -> Pattern {
    let r = lam / dia;
    // Dark rings: J1(x) = 0. Bright rings: d/dx (J1(x)/x) = -J2(x)/x = 0.
    let dark = bessel_zeros(1, 5);
    let bright = bessel_zeros(2, 5);
    let j11 = dark[0];
    v.insert("first_zero_lambda_over_D".into(), finite_json(j11 / PI));
    v.insert("first_ring_lambda_over_D".into(), finite_json(bright[0] / PI));
    v.insert("first_ring_peak_rel".into(), finite_json(airy(bright[0])));
    // Rayleigh's formula: the share of the light inside x is 1 - J0(x)^2 - J1(x)^2.
    let inside = |x: f64| 1.0 - bessel_j(0, x).powi(2) - bessel_j(1, x).powi(2);
    v.insert("airy_disc_energy_fraction".into(), finite_json(inside(j11)));
    let mut rings = vec![];
    let mut zeros = vec![];
    for (k, &z) in dark.iter().enumerate() {
        let s = z / PI * r;
        if s <= 1.0 {
            zeros.push(deg(s));
            rings.push(json!({"name": format!("dark {}", k + 1), "lambda_over_D": z / PI, "angle_deg": deg(s), "radius_mm": finite_json(screen_mm(s, l)), "energy_inside_fraction": inside(z)}));
        }
    }
    v.insert("zeros_deg".into(), json!(zeros));
    v.insert("dark_rings".into(), json!(rings));
    let s1 = j11 / PI * r;
    let mut limit = None;
    if s1 <= 1.0 {
        v.insert("first_zero_deg".into(), finite_json(deg(s1)));
        v.insert("first_zero_mm".into(), finite_json(screen_mm(s1, l)));
        v.insert("central_peak_width_mm".into(), finite_json(2.0 * screen_mm(s1, l)));
        v.insert("rayleigh_limit_deg".into(), finite_json(deg(s1)));
        v.insert("rayleigh_limit_urad".into(), finite_json(s1.asin() * 1e6));
        limit = Some(s1.asin());
    } else {
        warnings.push("the aperture is narrower than 1.22 wavelengths: there is no dark ring and the central disc fills the half-space".into());
    }
    maxima.push(Value::Object(maximum("central", 0.0, l, 1.0)));
    for (k, &z) in bright.iter().enumerate() {
        let s = z / PI * r;
        if s <= 1.0 {
            let mut m = maximum(&format!("ring {}", k + 1), s, l, airy(z));
            m.insert("lambda_over_D".into(), finite_json(z / PI));
            maxima.push(Value::Object(m));
        }
    }
    let xh = bisect(|x| airy(x) - 0.5, 1.0, 2.5);
    v.insert("central_fwhm_lambda_over_width".into(), finite_json(2.0 * xh / PI));
    if xh / PI * r <= 1.0 {
        v.insert("central_fwhm_deg".into(), finite_json(2.0 * deg(xh / PI * r)));
    }
    rayleigh_verdict(v, sep, limit);
    Pattern { intensity: Box::new(move |s: f64| airy(PI * s / r)), envelope: None, sin_auto: 3.5 * r, refine: vec![], width: dia, feature: dia }
}

fn slits(v: &mut Map<String, Value>, maxima: &mut Vec<Value>, lam: f64, a: f64, d: f64, n: f64, m: f64, l: f64, dlam: Option<f64>) -> Pattern {
    if a > d * (1.0 + 1e-12) {
        fail(
            &format!("slit_width_um ({} um) is larger than slit_spacing_um ({} um): the slits would overlap", a * 1e6, d * 1e6),
            Some("make slit_width_um at most slit_spacing_um (spacing is centre to centre)"),
        );
    }
    let r = lam / d;
    let max_order = near_int(d / lam).unwrap_or((d / lam).floor());
    if m > max_order {
        fail(
            &format!("order {m} does not exist: d sin t = m lambda needs m <= d/lambda = {:.4}", d / lam),
            Some(&format!("use order <= {max_order}, a wider slit_spacing_um or a shorter wavelength_nm")),
        );
    }
    v.insert("slits".into(), json!(n));
    v.insert("order".into(), json!(m));
    v.insert("max_order".into(), json!(max_order));
    v.insert("peak_gain_over_single_slit".into(), json!(n * n));
    v.insert("secondary_maxima_between_orders".into(), json!(n - 2.0));
    // Paraxial spacing of the principal maxima on the screen, lambda L / d.
    v.insert("fringe_spacing_mm".into(), finite_json(1e3 * lam * l / d));

    // Orders the slit envelope removes: m a / d a whole number >= 1.
    let is_missing = |k: f64| k >= 1.0 && near_int(k * a / d).is_some_and(|q| q >= 1.0);
    let missing: Vec<f64> = (1..=(max_order.min(1000.0) as u64)).map(|k| k as f64).filter(|k| is_missing(*k)).take(20).collect();
    v.insert("missing_orders".into(), json!(missing));
    // Bright fringes inside the central envelope peak: |m| < d/a, and no further than grazing.
    let ratio = d / a;
    let inner = match near_int(ratio) {
        Some(q) => q - 1.0,
        None => ratio.floor(),
    }
    .min(max_order);
    v.insert("fringes_in_central_peak".into(), json!(2.0 * inner + 1.0));
    if lam / a <= 1.0 {
        v.insert("envelope_first_zero_deg".into(), finite_json(deg(lam / a)));
    }

    // Minima next to the centre: sin t = k lambda / (N d), k not a multiple of N.
    let zeros: Vec<f64> = (1..=(5.0 * n) as u64 + 5).map(|k| k as f64).filter(|k| k % n != 0.0).map(|k| k * r / n).filter(|s| *s <= 1.0).take(5).map(deg).collect();
    v.insert("zeros_deg".into(), json!(zeros));
    if let Some(z) = zeros.first() {
        v.insert("first_zero_deg".into(), finite_json(*z));
        v.insert("first_zero_mm".into(), finite_json(screen_mm(r / n, l)));
    }

    // The order asked about.
    let sm = (m * r).min(1.0);
    let cos = (1.0 - sm * sm).sqrt();
    v.insert("order_angle_deg".into(), finite_json(deg(sm)));
    v.insert("order_position_mm".into(), finite_json(screen_mm(sm, l)));
    v.insert("order_missing".into(), json!(is_missing(m)));
    v.insert("order_peak_rel".into(), finite_json(if is_missing(m) { 0.0 } else { sinc2(PI * a * m / d) }));
    v.insert("resolving_power".into(), json!(m * n));
    v.insert("min_resolvable_nm".into(), finite_json(if m > 0.0 { lam * 1e9 / (m * n) } else { f64::NAN }));
    v.insert("free_spectral_range_nm".into(), finite_json(if m > 0.0 { lam * 1e9 / m } else { f64::NAN }));
    // d sin t = m lambda differentiated: dt/dlambda = m / (d cos t).
    v.insert("dispersion_deg_per_nm".into(), finite_json(if cos > 0.0 { (m / (d * cos) * 1e-9).to_degrees() } else { f64::NAN }));
    // To the minimum next to the order: sin t = (m + 1/N) lambda / d.
    let s2 = (m + 1.0 / n) * r;
    v.insert("order_halfwidth_deg".into(), finite_json(if s2 <= 1.0 { deg(s2) - deg(sm) } else { f64::NAN }));

    for k in 0..=(max_order.min(12.0) as u64) {
        let k = k as f64;
        let s = (k * r).min(1.0);
        let mut row = maximum(&format!("m = {k}"), s, l, if is_missing(k) { 0.0 } else { sinc2(PI * a * k / d) });
        row.insert("order".into(), json!(k));
        row.insert("missing".into(), json!(is_missing(k)));
        maxima.push(Value::Object(row));
    }

    // Rayleigh for a grating: two lines dlambda apart are just resolved when m N = lambda / dlambda.
    if let Some(dl) = dlam {
        let need = lam / dl;
        v.insert("required_resolving_power".into(), finite_json(need));
        v.insert("min_slits_to_resolve".into(), finite_json((need / m - 1e-9).ceil().max(2.0)));
        v.insert("resolved".into(), json!(m * n >= need));
        v.insert("resolution_margin".into(), finite_json(m * n / need));
    }

    let sin_auto = (2.2 * lam / a).max((m + 0.5) * r);
    // The principal maxima are lambda / (N d) wide in sin t: sample each one on its own scale.
    let w = r / n;
    let mut refine = vec![];
    let top = sin_auto.min(1.0);
    for k in 0..=200u32 {
        let c = k as f64 * r;
        if c > 1.0 + 3.0 * w {
            break;
        }
        for j in -12..=12 {
            let s = c + j as f64 * w / 4.0;
            if (0.0..=1.0).contains(&s) {
                refine.push(s);
            }
        }
    }
    let _ = top;
    let width = (n - 1.0) * d + a;
    Pattern {
        intensity: Box::new(move |s: f64| sinc2(PI * a * s / lam) * array_factor(d * s / lam, n)),
        envelope: Some(Box::new(move |s: f64| sinc2(PI * a * s / lam))),
        sin_auto,
        refine,
        width,
        feature: a,
    }
}

fn main() {
    let req = Request::read();
    let kind = req.str("aperture").unwrap_or("single_slit").to_string();
    let lam = pos(&req, "wavelength_nm", "nm") * 1e-9;
    let l = pos(&req, "screen_distance_m", "m");
    let focused = req.bool("focused").unwrap_or(false);
    let points = int(&req, "points", 11.0, 200001.0) as usize;
    let query = match req.inputs.get("query_angle_deg") {
        None | Some(Value::Null) => None,
        Some(q) => match q.as_f64() {
            Some(q) if q.abs() <= 90.0 => Some(q),
            _ => fail(&format!("query_angle_deg must be an angle from -90 to 90 deg, got {q}"), Some("write the angle from the axis in degrees, for example 1.5")),
        },
    };
    let angle_max = opt_pos(&req, "angle_max_deg", "deg");
    if angle_max.is_some_and(|a| a > 90.0) {
        fail("angle_max_deg must be at most 90 deg", Some("write the largest angle from the axis to plot, at most 90"));
    }
    let dlam = opt_pos(&req, "delta_wavelength_nm", "nm").map(|x| x * 1e-9);
    let sep = opt_pos(&req, "separation_urad", "urad").map(|x| x * 1e-6);

    let mut v = Map::new();
    let mut maxima = vec![];
    let mut warnings: Vec<String> = vec![];
    v.insert("aperture".into(), json!(kind));

    let multi = matches!(kind.as_str(), "double_slit" | "grating");
    if multi && sep.is_some() {
        fail("separation_urad asks whether two point sources are resolved, which applies to single_slit and circular", Some("drop separation_urad, or use delta_wavelength_nm to ask whether two wavelengths are resolved"));
    }
    if !multi && dlam.is_some() {
        fail("delta_wavelength_nm asks whether two wavelengths are resolved, which applies to double_slit and grating", Some("drop delta_wavelength_nm, or use separation_urad to ask whether two point sources are resolved"));
    }

    let pat = match kind.as_str() {
        "single_slit" => {
            let a = pos(&req, "slit_width_um", "um") * 1e-6;
            single_slit(&mut v, &mut maxima, &mut warnings, lam, a, l, sep)
        }
        "circular" => {
            let dia = pos(&req, "diameter_mm", "mm") * 1e-3;
            circular(&mut v, &mut maxima, &mut warnings, lam, dia, l, sep)
        }
        "double_slit" | "grating" => {
            let a = pos(&req, "slit_width_um", "um") * 1e-6;
            let d = pos(&req, "slit_spacing_um", "um") * 1e-6;
            let n = int(&req, "slits", 2.0, 1e7);
            if kind == "double_slit" && n != 2.0 {
                fail(&format!("aperture 'double_slit' has 2 slits, but slits = {n}"), Some("use aperture = \"grating\" for more than two slits, or leave slits at 2"));
            }
            let m = int(&req, "order", 0.0, 1e6);
            slits(&mut v, &mut maxima, lam, a, d, n, m, l, dlam)
        }
        other => fail(&format!("unknown aperture '{other}'"), Some("use \"single_slit\", \"double_slit\", \"grating\" or \"circular\"")),
    };

    // Is the screen in the far field? Fresnel number of the whole aperture, (W/2)^2 / (lambda L).
    let fresnel = (pat.width / 2.0).powi(2) / (lam * l);
    v.insert("fresnel_number".into(), finite_json(fresnel));
    v.insert("far_field_distance_m".into(), finite_json(2.0 * pat.width * pat.width / lam));
    if !focused && fresnel > 0.1 {
        warnings.push(format!(
            "the screen is not in the far field (Fresnel number {fresnel:.3}, wanted well below 1): the Fraunhofer pattern holds only past about {:.4} m, or in the focal plane of a lens (then set focused = true)",
            2.0 * pat.width * pat.width / lam
        ));
    }
    if pat.feature < 2.0 * lam {
        warnings.push("the opening is under two wavelengths across: scalar diffraction theory is only a rough guide there".into());
    }

    if let Some(q) = query {
        let s = q.to_radians().sin().abs();
        v.insert("intensity_at_query_rel".into(), finite_json((pat.intensity)(s)));
    }

    // The pattern against angle, both sides of the axis.
    let sin_max = match angle_max {
        Some(a) => a.to_radians().sin(),
        None => pat.sin_auto.min(1.0),
    };
    let t_max = sin_max.min(1.0).asin();
    let mut angles: Vec<f64> = (0..points).map(|i| -t_max + 2.0 * t_max * i as f64 / (points - 1) as f64).collect();
    for &s in &pat.refine {
        if s <= sin_max {
            let t = s.asin();
            angles.push(t);
            angles.push(-t);
        }
    }
    angles.sort_by(|a, b| a.total_cmp(b));
    angles.dedup();
    let mut csv = String::from(if pat.envelope.is_some() { "angle_deg,sin_theta,position_mm,intensity_rel,envelope_rel\n" } else { "angle_deg,sin_theta,position_mm,intensity_rel\n" });
    for &t in &angles {
        let s = t.sin();
        let y = screen_mm(s.abs(), l) * s.signum();
        let y = if y.is_finite() { format!("{y}") } else { String::new() };
        let _ = write!(csv, "{},{},{},{}", t.to_degrees(), s, y, (pat.intensity)(s.abs()));
        if let Some(e) = &pat.envelope {
            let _ = write!(csv, ",{}", e(s.abs()));
        }
        csv.push('\n');
    }
    if let Err(e) = std::fs::write(out("pattern.csv"), csv) {
        fail(&format!("cannot write out/pattern.csv: {e}"), None);
    }
    let mut mcsv = String::from("name,sin_theta,angle_deg,position_mm,intensity_rel\n");
    for m in &maxima {
        let cell = |k: &str| m[k].as_f64().map(|x| format!("{x}")).unwrap_or_default();
        let _ = writeln!(mcsv, "{},{},{},{},{}", m["name"].as_str().unwrap_or(""), cell("sin_theta"), cell("angle_deg"), cell("position_mm"), cell("intensity_rel"));
    }
    if let Err(e) = std::fs::write(out("maxima.csv"), mcsv) {
        fail(&format!("cannot write out/maxima.csv: {e}"), None);
    }

    v.insert("maxima".into(), Value::Array(maxima));
    v.insert("angle_max_deg".into(), finite_json(t_max.to_degrees()));
    v.insert("pattern_points".into(), json!(angles.len()));
    v.insert("warnings".into(), json!(warnings));
    done(Value::Object(v));
}
