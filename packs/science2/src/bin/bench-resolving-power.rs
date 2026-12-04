#![forbid(unsafe_code)]
//! Mass resolving power, three jobs in one instrument:
//!
//! - `peak`: a profile peak (m/z and intensity lists) -> apex, half-height crossings, FWHM,
//!   resolving power m/FWHM, the width at 10 % height, asymmetry. The apex comes from the local
//!   quartic through the five samples around the highest one, the crossings from the local cubic
//!   through the four samples around each crossing; no peak shape is assumed.
//! - `separate`: two formulas (monoisotopic masses from the element table of bench_science) or two
//!   m/z values -> the mass difference and the resolving power m/dm needed to separate them; with an
//!   analyser resolving power, the sum of the two equal peaks: valley, apparent peak positions.
//! - `scaling`: how the resolving power moves with m/z on an Orbitrap (R ~ (m/z)^-1/2), an FT-ICR
//!   (R ~ (m/z)^-1), a quadrupole at constant peak width (R ~ m/z) and a time-of-flight analyser
//!   with a fixed time spread (t = L sqrt(m / 2 z e U), R = t / 2 dt).
//!
//! Peak shapes are written in units of the FWHM: Gaussian exp(-4 ln2 d^2), Lorentzian 1/(1+4 d^2).

use bench_protocol::{Request, done, fail, out};
use bench_science::finite_json as fj;
use bench_science::iupac::{ELECTRON_MASS, format_hill, formula_masses, parse_formula};
use serde_json::{Value, json};
use std::f64::consts::LN_2;
use std::fmt::Write as _;

/// Elementary charge in coulomb (exact since the 2019 SI).
const E_CHARGE: f64 = 1.602176634e-19;
/// The dalton in kilogram (CODATA 2018).
const DALTON_KG: f64 = 1.66053906660e-27;

#[derive(Clone, Copy, PartialEq)]
enum Shape {
    Gaussian,
    Lorentzian,
}

impl Shape {
    fn read(req: &Request) -> Shape {
        match req.str("shape").unwrap_or("gaussian") {
            "gaussian" => Shape::Gaussian,
            "lorentzian" => Shape::Lorentzian,
            other => fail(&format!("shape \"{other}\" is not known"), Some("write shape=\"gaussian\" or shape=\"lorentzian\"")),
        }
    }
    fn name(self) -> &'static str {
        match self {
            Shape::Gaussian => "gaussian",
            Shape::Lorentzian => "lorentzian",
        }
    }
    /// Height of a peak of unit height, `d` FWHM away from its centre.
    fn at(self, d: f64) -> f64 {
        match self {
            Shape::Gaussian => (-4.0 * LN_2 * d * d).exp(),
            Shape::Lorentzian => 1.0 / (1.0 + 4.0 * d * d),
        }
    }
    /// Separation (in FWHM) at which each of two equal peaks stands at `frac` of its height at the midpoint.
    fn separation_for_midpoint(self, frac: f64) -> f64 {
        match self {
            Shape::Gaussian => ((1.0 / frac).ln() / LN_2).sqrt(),
            Shape::Lorentzian => (1.0 / frac - 1.0).sqrt(),
        }
    }
    /// Smallest separation (in FWHM) at which the sum of two equal peaks has two maxima:
    /// the second derivative of the sum at the midpoint changes sign there
    /// (Gaussian: 2 sigma; Lorentzian: 2 gamma / sqrt 3).
    fn separation_for_two_maxima(self) -> f64 {
        match self {
            Shape::Gaussian => 1.0 / (2.0 * LN_2).sqrt(),
            Shape::Lorentzian => 1.0 / 3f64.sqrt(),
        }
    }
}

fn positive(req: &Request, key: &str, what: &str, example: &str) -> f64 {
    match req.f64(key) {
        Some(x) if x.is_finite() && x > 0.0 => x,
        Some(x) => fail(&format!("{key} = {x} must be greater than zero ({what})"), Some(example)),
        None => fail(&format!("{key} is missing ({what})"), Some(example)),
    }
}

fn numbers(req: &Request, key: &str) -> Vec<f64> {
    let Some(a) = req.inputs.get(key).and_then(Value::as_array) else {
        fail(
            &format!("mode \"peak\" needs the list '{key}'"),
            Some("pass the profile as two lists of equal length, e.g. mz='[499.99,500.00,500.01]' intensity='[10,90,12]'"),
        )
    };
    a.iter()
        .enumerate()
        .map(|(i, v)| match v.as_f64() {
            Some(x) if x.is_finite() => x,
            _ => fail(&format!("{key}[{i}] is not a finite number"), Some("every entry of the list must be a number")),
        })
        .collect()
}

/// The polynomial through the points (xs, ys), evaluated at x (Neville's scheme).
fn lagrange(xs: &[f64], ys: &[f64], x: f64) -> f64 {
    let n = xs.len();
    let mut p = ys.to_vec();
    for k in 1..n {
        for i in 0..n - k {
            p[i] = ((x - xs[i + k]) * p[i] + (xs[i] - x) * p[i + 1]) / (xs[i] - xs[i + k]);
        }
    }
    p[0]
}

/// Maximum of a function with one maximum on [a, b] (golden section): (place, height).
fn golden_max(f: impl Fn(f64) -> f64, mut a: f64, mut b: f64) -> (f64, f64) {
    let g = (5f64.sqrt() - 1.0) / 2.0;
    let mut c = b - g * (b - a);
    let mut d = a + g * (b - a);
    let (mut fc, mut fd) = (f(c), f(d));
    for _ in 0..200 {
        if fc > fd {
            b = d;
            d = c;
            fd = fc;
            c = b - g * (b - a);
            fc = f(c);
        } else {
            a = c;
            c = d;
            fc = fd;
            d = a + g * (b - a);
            fd = f(d);
        }
    }
    let m = 0.5 * (a + b);
    (m, f(m))
}

// ---------------------------------------------------------------------------------------------
// The analyser: how its resolving power depends on m/z.

struct Analyser {
    kind: String,
    r_ref: Option<f64>,
    mz_ref: f64,
    length_m: f64,
    volt: f64,
    dt_s: f64,
}

impl Analyser {
    fn read(req: &Request) -> Analyser {
        let kind = req.str("analyser").unwrap_or("constant").to_string();
        if !["constant", "orbitrap", "fticr", "quadrupole", "tof"].contains(&kind.as_str()) {
            fail(
                &format!("analyser \"{kind}\" is not known"),
                Some("write analyser=\"constant\", \"orbitrap\", \"fticr\", \"quadrupole\" or \"tof\""),
            );
        }
        let r_ref = match req.f64("resolving_power") {
            None => None,
            Some(r) if r.is_finite() && r > 0.0 && r <= 1e9 => Some(r),
            Some(r) => fail(
                &format!("resolving_power = {r} must lie between 0 and 1e9 (m/FWHM, no unit)"),
                Some("write the FWHM resolving power of the analyser, e.g. resolving_power=140000"),
            ),
        };
        let (mut length_m, mut volt, mut dt_s) = (1.0, 20000.0, 1e-9);
        if kind == "tof" {
            length_m = positive(req, "flight_length_m", "effective flight path in m", "e.g. flight_length_m=1.5");
            volt = positive(req, "accel_voltage_V", "accelerating voltage in V", "e.g. accel_voltage_V=20000");
            dt_s = 1e-9 * positive(req, "time_spread_ns", "FWHM of the arrival-time spread in ns", "e.g. time_spread_ns=1");
        }
        let mz_ref = if kind == "constant" || kind == "tof" { req.f64("reference_mz").filter(|m| m.is_finite() && *m > 0.0).unwrap_or(200.0) } else { positive(req, "reference_mz", "the m/z at which resolving_power is quoted", "e.g. reference_mz=200") };
        Analyser { kind, r_ref, mz_ref, length_m, volt, dt_s }
    }
    /// d ln R / d ln (m/z).
    fn exponent(&self) -> f64 {
        match self.kind.as_str() {
            "orbitrap" => -0.5,
            "fticr" => -1.0,
            "quadrupole" => 1.0,
            "tof" => 0.5,
            _ => 0.0,
        }
    }
    fn law(&self) -> &'static str {
        match self.kind.as_str() {
            "orbitrap" => "Orbitrap at a fixed transient: axial frequency ~ (m/z)^-1/2, so R ~ (m/z)^-1/2",
            "fticr" => "FT-ICR at a fixed transient: cyclotron frequency ~ (m/z)^-1, so R ~ (m/z)^-1",
            "quadrupole" => "quadrupole at constant peak width: R ~ m/z",
            "tof" => "time of flight with a fixed time spread: t = L sqrt(m / 2 z e U), R = t / (2 dt) ~ (m/z)^1/2",
            _ => "resolving power taken as the same at every m/z",
        }
    }
    /// Flight time in seconds of an ion of this m/z (Da per elementary charge).
    fn flight_time_s(&self, mz: f64) -> f64 {
        self.length_m * (mz * DALTON_KG / (2.0 * E_CHARGE * self.volt)).sqrt()
    }
    /// The FWHM resolving power at this m/z, when the inputs say enough to know it.
    fn at(&self, mz: f64) -> Option<f64> {
        if self.kind == "tof" {
            return Some(self.flight_time_s(mz) / (2.0 * self.dt_s));
        }
        Some(self.r_ref? * (mz / self.mz_ref).powf(self.exponent()))
    }
}

// ---------------------------------------------------------------------------------------------
// peak: FWHM and resolving power of a profile peak.

fn peak(req: &Request) -> ! {
    let mz = numbers(req, "mz");
    let raw = numbers(req, "intensity");
    let n = mz.len();
    if n != raw.len() {
        fail(&format!("mz has {n} entries and intensity has {}", raw.len()), Some("the two lists must pair up one to one"));
    }
    if n < 5 {
        fail(&format!("the profile has {n} samples; at least 5 are needed"), Some("pass the profile-mode samples of one peak, both sides down to below half height"));
    }
    if n > 200_000 {
        fail(&format!("the profile has {n} samples; the limit is 200000"), Some("cut the window to the one peak to be measured"));
    }
    if mz[0] <= 0.0 {
        fail(&format!("mz[0] = {} must be greater than zero", mz[0]), Some("m/z values are positive"));
    }
    for i in 1..n {
        if mz[i] <= mz[i - 1] {
            fail(
                &format!("mz must increase strictly: mz[{i}] = {} is not above mz[{}] = {}", mz[i], i - 1, mz[i - 1]),
                Some("sort the profile by m/z and drop repeated points"),
            );
        }
    }
    let baseline = req.f64("baseline").filter(|b| b.is_finite()).unwrap_or(0.0);
    let y: Vec<f64> = raw.iter().map(|v| v - baseline).collect();
    let mut imax = 0;
    for i in 1..n {
        if y[i] > y[imax] {
            imax = i;
        }
    }
    if y[imax] <= 0.0 {
        fail("no sample rises above the baseline", Some("lower baseline, or pass the window that holds the peak"));
    }
    if imax == 0 || imax == n - 1 {
        fail(
            "the highest sample is the first or the last one: the peak is cut off",
            Some("pass a window that holds both sides of the peak down to below half height"),
        );
    }
    // Local coordinate: differences of nearly equal m/z values keep their digits.
    let x0 = mz[imax];
    let x: Vec<f64> = mz.iter().map(|m| m - x0).collect();
    let mut warnings: Vec<String> = Vec::new();

    let (lo, hi) = (imax.saturating_sub(2), (imax + 2).min(n - 1));
    let (ax, ay) = golden_max(|t| lagrange(&x[lo..=hi], &y[lo..=hi], t), x[imax - 1], x[imax + 1]);
    // The quartic passes through the highest sample, so its maximum is at least that sample up to rounding.
    let (apex_x, apex_y) = if ay.is_finite() && ay >= y[imax] * (1.0 - 1e-9) && ay <= 1.2 * y[imax] {
        (ax, ay.max(y[imax]))
    } else {
        warnings.push("the samples around the top are too ragged to interpolate: the apex is the highest sample".into());
        (0.0, y[imax])
    };

    // The crossing of `level` on one side of the apex: the local cubic through four samples, by bisection.
    let cross = |level: f64, left: bool| -> Option<f64> {
        let i = if left { (0..imax).rev().find(|&i| y[i] < level)? } else { (imax..n - 1).find(|&i| y[i + 1] < level)? };
        let (lo, hi) = (i.saturating_sub(1), (i + 2).min(n - 1));
        let g = |t: f64| lagrange(&x[lo..=hi], &y[lo..=hi], t) - level;
        let (mut a, mut b) = (x[i], x[i + 1]);
        for _ in 0..100 {
            let m = 0.5 * (a + b);
            if (g(m) < 0.0) == left {
                a = m;
            } else {
                b = m;
            }
        }
        Some(0.5 * (a + b))
    };
    let (Some(left), Some(right)) = (cross(0.5 * apex_y, true), cross(0.5 * apex_y, false)) else {
        fail(
            "the profile does not fall below half of the apex height on both sides",
            Some("widen the m/z window, or raise baseline if the peak sits on a background"),
        )
    };
    let fwhm = right - left;
    if !(fwhm > 0.0) {
        fail("the half-height crossings coincide", Some("pass a profile with several samples across the peak"));
    }
    let apex_mz = x0 + apex_x;
    let across = x.iter().filter(|&&t| t >= left && t <= right).count();
    if across < 5 {
        warnings.push(format!("only {across} samples lie across the FWHM: the width is good to a few percent at best"));
    }
    let wide = match (cross(0.1 * apex_y, true), cross(0.1 * apex_y, false)) {
        (Some(l), Some(r)) => Some(r - l),
        _ => None,
    };
    if wide.is_none() {
        warnings.push("the profile does not fall below 10 % of the apex on both sides: no 10 % width".into());
    }
    // Centroid over the whole window (trapezoids), in the local coordinate.
    let (mut area, mut moment) = (0.0, 0.0);
    for i in 0..n - 1 {
        let h = x[i + 1] - x[i];
        area += 0.5 * h * (y[i] + y[i + 1]);
        moment += 0.5 * h * (x[i] * y[i] + x[i + 1] * y[i + 1]);
    }
    let centroid = if area > 0.0 { fj(x0 + moment / area) } else { Value::Null };

    let mut csv = String::from("mz,intensity_above_baseline,relative_to_apex\n");
    for i in 0..n {
        let _ = writeln!(csv, "{},{},{}", mz[i], y[i], y[i] / apex_y);
    }
    let _ = std::fs::write(out("profile.csv"), csv);

    done(json!({
        "mode": "peak",
        "apex_mz": fj(apex_mz),
        "apex_intensity": fj(apex_y),
        "half_height_left_mz": fj(x0 + left),
        "half_height_right_mz": fj(x0 + right),
        "fwhm_mDa": fj(1000.0 * fwhm),
        "resolving_power": fj(apex_mz / fwhm),
        "sigma_equivalent_mDa": fj(1000.0 * fwhm / (2.0 * (2.0 * LN_2).sqrt())),
        "width_10pct_mDa": wide.map_or(Value::Null, |w| fj(1000.0 * w)),
        "width_10pct_over_fwhm": wide.map_or(Value::Null, |w| fj(w / fwhm)),
        "asymmetry": fj((right - apex_x) / (apex_x - left)),
        "centroid_mz": centroid,
        "samples_across_fwhm": across,
        "sample_count": n,
        "warnings": warnings,
        "notes": [
            "resolving_power = apex m/z over FWHM; apex from the quartic through 5 samples, crossings from the cubic through 4",
            format!("width_10pct_over_fwhm is sqrt(ln 10 / ln 2) = {:.4} for a Gaussian and 3 for a Lorentzian", (10f64.ln() / LN_2).sqrt()),
        ],
    }))
}

// ---------------------------------------------------------------------------------------------
// separate: the resolving power two species need, and what a given analyser shows of them.

fn species(req: &Request, which: &str, charge: i64) -> (f64, String) {
    let (fkey, mkey) = (format!("formula_{which}"), format!("mz_{which}"));
    if let Some(f) = req.str(&fkey).filter(|f| !f.trim().is_empty()) {
        let counts = parse_formula(f).unwrap_or_else(|e| fail(&format!("{fkey}: {e}"), Some("write a plain formula such as C2H4 or C6H12O6 (no brackets, no charges)")));
        if counts.is_empty() {
            fail(&format!("{fkey} = \"{f}\" holds no atoms"), Some("write a plain formula such as C2H4"));
        }
        let (mono, _) = formula_masses(&counts).unwrap_or_else(|e| fail(&format!("{fkey}: {e}"), None));
        let mz = if charge == 0 { mono } else { (mono - charge as f64 * ELECTRON_MASS) / charge.unsigned_abs() as f64 };
        if !(mz > 0.0) {
            fail(&format!("{fkey} = \"{f}\" gives no positive m/z"), None);
        }
        return (mz, format_hill(&counts));
    }
    match req.f64(&mkey) {
        Some(m) if m.is_finite() && m > 0.0 && m <= 1e7 => (m, format!("m/z {m}")),
        Some(m) if m > 1e7 => fail(&format!("{mkey} = {m} is above the 1e7 Da limit"), Some("give m/z values up to 1e7; the mean of larger numbers is not resolved by a 64-bit float")),
        Some(m) => fail(&format!("{mkey} = {m} must be greater than zero (Da)"), Some("m/z values are positive")),
        None => fail(
            &format!("mode \"separate\" needs {fkey} or {mkey}"),
            Some("give two species, e.g. formula_a=\"CO\" formula_b=\"N2\", or mz_a=27.9949 mz_b=28.0061"),
        ),
    }
}

fn separate(req: &Request) -> ! {
    let charge = match req.inputs.get("charge") {
        None | Some(Value::Null) => 0,
        Some(v) => match v.as_f64() {
            Some(c) if c.fract() == 0.0 && c.abs() <= 50.0 => c as i64,
            _ => fail(&format!("charge = {v} is not a whole number between -50 and 50"), Some("write the ion charge as a whole number, e.g. charge=1; 0 compares neutral masses")),
        },
    };
    if !(-50..=50).contains(&charge) {
        fail(&format!("charge = {charge} must lie between -50 and 50"), Some("write the ion charge as a whole number; 0 compares neutral masses"));
    }
    let shape = Shape::read(req);
    let (ma, la) = species(req, "a", charge);
    let (mb, lb) = species(req, "b", charge);
    let mean = 0.5 * (ma + mb);
    let dm = (mb - ma).abs();
    if dm <= 1e-12 * mean {
        fail(
            "the two species have the same mass: no resolving power separates them",
            Some("isomers need chromatography, ion mobility or fragmentation; give two species of different formula"),
        );
    }
    let needed = mean / dm;
    let ten = shape.separation_for_midpoint(0.05);
    let criterion = req.str("criterion").unwrap_or("fwhm");
    if criterion != "fwhm" && criterion != "valley_10pct" {
        fail(&format!("criterion \"{criterion}\" is not known"), Some("write criterion=\"fwhm\" or criterion=\"valley_10pct\""));
    }
    let needed_here = if criterion == "fwhm" { needed } else { needed * ten };
    let analyser = Analyser::read(req);
    let mut warnings: Vec<String> = Vec::new();
    let mut v = json!({
        "mode": "separate",
        "species_a": la,
        "species_b": lb,
        "charge": charge,
        "shape": shape.name(),
        "criterion": criterion,
        "mz_a": fj(ma),
        "mz_b": fj(mb),
        "mean_mz": fj(mean),
        "delta_mDa": fj(1000.0 * dm),
        "delta_ppm": fj(1e6 * dm / mean),
        "required_resolving_power": fj(needed),
        "required_resolving_power_10pct_valley": fj(needed * ten),
        "valley_10pct_over_fwhm_factor": fj(ten),
        "resolved": Value::Null,
    });
    let o = v.as_object_mut().expect("an object");

    if let Some(r) = analyser.at(mean).filter(|r| r.is_finite() && *r > 0.0) {
        // Two equal peaks of the same width, the FWHM at the mean m/z. Distances in FWHM.
        let fwhm = mean / r;
        let sep = dm / fwhm;
        let half = 0.5 * sep;
        let sum = |d: f64| shape.at(d - half) + shape.at(d + half);
        let mid = sum(0.0);
        let two = sep > shape.separation_for_two_maxima();
        // The summed profile peaks between the midpoint and each centre: the neighbour pulls it in.
        let (top_at, top) = if two { golden_max(sum, 0.0, half) } else { (0.0, mid) };
        let pull = (half - top_at) * fwhm;
        if !two {
            warnings.push("the two peaks merge into one maximum at the mean m/z: one peak is seen, at the wrong mass for both".into());
        }
        let ok = if criterion == "fwhm" { sep >= 1.0 } else { mid <= 0.1 };
        o.insert("resolving_power".into(), fj(r));
        o.insert("fwhm_mDa".into(), fj(1000.0 * fwhm));
        o.insert("separation_in_fwhm".into(), fj(sep));
        o.insert("valley_over_single_peak".into(), fj(mid));
        o.insert("sum_at_centre_over_single_peak".into(), fj(1.0 + shape.at(sep)));
        o.insert("summed_maximum_over_single_peak".into(), fj(top));
        o.insert("valley_percent_of_maximum".into(), fj(100.0 * mid / top));
        o.insert("two_maxima".into(), json!(two));
        o.insert("peak_pull_mDa".into(), fj(1000.0 * pull));
        o.insert("peak_pull_ppm".into(), fj(1e6 * pull / mean));
        o.insert("resolving_power_margin".into(), fj(r / needed_here));
        o.insert("resolved_fwhm".into(), json!(sep >= 1.0));
        o.insert("resolved_10pct_valley".into(), json!(mid <= 0.1));
        o.insert("resolved".into(), json!(ok));
        if !ok {
            warnings.push(format!("resolving power {:.0} at m/z {:.4} is below the {:.0} this pair needs ({criterion})", r, mean, needed_here));
        }

        let (start, end, steps) = (ma.min(mb) - 2.5 * fwhm, ma.max(mb) + 2.5 * fwhm, 800);
        let mut csv = String::from("mz,peak_a,peak_b,sum\n");
        for i in 0..=steps {
            let m = start + (end - start) * i as f64 / steps as f64;
            let (pa, pb) = (shape.at((m - ma) / fwhm), shape.at((m - mb) / fwhm));
            let _ = writeln!(csv, "{m},{pa},{pb},{}", pa + pb);
        }
        let _ = std::fs::write(out("doublet.csv"), csv);
    }
    o.insert("warnings".into(), json!(warnings));
    o.insert(
        "notes".into(),
        json!([
            "required_resolving_power = mean m/z over the mass difference: the two peaks then stand one FWHM apart",
            "the doublet is two peaks of equal height and equal width (the FWHM at the mean m/z); heights are in units of one peak",
            analyser.law(),
        ]),
    );
    done(v)
}

// ---------------------------------------------------------------------------------------------
// scaling: the resolving power at another m/z.

fn scaling(req: &Request) -> ! {
    let analyser = Analyser::read(req);
    let target = positive(req, "target_mz", "the m/z at which the resolving power is wanted, in Da", "e.g. target_mz=800");
    let Some(r) = analyser.at(target) else {
        fail(
            "resolving_power is missing: the scaling starts from a resolving power quoted at reference_mz",
            Some("e.g. analyser=\"orbitrap\" resolving_power=140000 reference_mz=200 target_mz=800"),
        )
    };
    if !r.is_finite() || r <= 0.0 {
        fail("the resolving power at target_mz is not a finite positive number", Some("check target_mz and the analyser inputs"));
    }
    let tof = analyser.kind == "tof";
    let (from, to) = (analyser.mz_ref.min(target) / 4.0, analyser.mz_ref.max(target) * 4.0);
    let mut csv = String::from("mz,resolving_power,fwhm_mDa\n");
    for i in 0..=40 {
        let m = from * (to / from).powf(i as f64 / 40.0);
        if let Some(ri) = analyser.at(m).filter(|x| x.is_finite() && *x > 0.0) {
            let _ = writeln!(csv, "{m},{ri},{}", 1000.0 * m / ri);
        }
    }
    let _ = std::fs::write(out("scaling.csv"), csv);
    done(json!({
        "mode": "scaling",
        "analyser": analyser.kind,
        "target_mz": fj(target),
        "resolving_power": fj(r),
        "fwhm_mDa": fj(1000.0 * target / r),
        "scaling_exponent": analyser.exponent(),
        "reference_mz": if tof { Value::Null } else { fj(analyser.mz_ref) },
        "reference_resolving_power": if tof { Value::Null } else { analyser.r_ref.map_or(Value::Null, fj) },
        "ratio_to_reference": if tof { Value::Null } else { analyser.r_ref.map_or(Value::Null, |r0| fj(r / r0)) },
        "flight_time_us": if tof { fj(1e6 * analyser.flight_time_s(target)) } else { Value::Null },
        "resolved": Value::Null,
        "warnings": Vec::<String>::new(),
        "notes": [analyser.law()],
    }))
}

fn main() {
    let req = Request::read();
    match req.str("mode").unwrap_or("separate") {
        "peak" => peak(&req),
        "separate" => separate(&req),
        "scaling" => scaling(&req),
        other => fail(&format!("mode \"{other}\" is not known"), Some("write mode=\"peak\", \"separate\" or \"scaling\"")),
    }
}
