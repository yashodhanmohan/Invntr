#![forbid(unsafe_code)]
//! Passive LC ladder filter synthesis.
//!
//! Butterworth or Chebyshev (equal ripple), low-pass, high-pass or band-pass, order n, doubly
//! terminated. The prototype values g_k come from the closed forms (Butterworth:
//! g_k = 2 sin((2k-1) pi / (2n)); Chebyshev: the recurrence of Matthaei, Young and Jones,
//! section 4.05). They are scaled to the cutoff and impedance and mapped to a high-pass or
//! band-pass ladder by the usual frequency transformations.
//!
//! The response is NOT taken from the formula it was designed with: the finished ladder (its
//! inductors and capacitors) is analysed as a circuit, by chaining ABCD matrices between the
//! source and load resistances. The closed form is reported next to it, and the largest gap
//! between the two over the sweep is a reading (`synthesis_error_dB`).

use bench_protocol::{Request, done, fail, out};
use bench_science::finite_json;
use serde_json::{Value, json};
use std::f64::consts::PI;
use std::fmt::Write as _;

// ---------------------------------------------------------------- complex numbers

#[derive(Clone, Copy)]
struct Cx {
    re: f64,
    im: f64,
}

impl Cx {
    fn new(re: f64, im: f64) -> Cx {
        Cx { re, im }
    }
    fn add(self, o: Cx) -> Cx {
        Cx::new(self.re + o.re, self.im + o.im)
    }
    fn sub(self, o: Cx) -> Cx {
        Cx::new(self.re - o.re, self.im - o.im)
    }
    fn mul(self, o: Cx) -> Cx {
        Cx::new(self.re * o.re - self.im * o.im, self.re * o.im + self.im * o.re)
    }
    fn scale(self, k: f64) -> Cx {
        Cx::new(self.re * k, self.im * k)
    }
    fn abs2(self) -> f64 {
        self.re * self.re + self.im * self.im
    }
    fn div(self, o: Cx) -> Cx {
        let d = o.abs2();
        Cx::new((self.re * o.re + self.im * o.im) / d, (self.im * o.re - self.re * o.im) / d)
    }
}

// ---------------------------------------------------------------- design types

#[derive(Clone, Copy, PartialEq)]
enum Family {
    Butterworth,
    Chebyshev,
}

#[derive(Clone, Copy, PartialEq)]
enum Shape {
    Low,
    High,
    Band,
}

/// One rung of the ladder, source side first. `l` and `c` are 0 when the element has none.
struct Element {
    k: usize,
    g: f64,
    series: bool,
    l: f64,
    c: f64,
}

struct Design {
    family: Family,
    shape: Shape,
    n: usize,
    /// Chebyshev ripple factor squared, eps^2 = 10^(Ar/10) - 1.
    eps2: f64,
    /// Low/high-pass: the cutoff. Band-pass: unused.
    fc: f64,
    /// Band-pass edges and the geometric centre.
    f1: f64,
    f2: f64,
    f0: f64,
    rs: f64,
    rl: f64,
    elements: Vec<Element>,
}

// ---------------------------------------------------------------- prototype

/// Butterworth prototype, g_1..g_n; the load g_{n+1} is 1.
fn butterworth_g(n: usize) -> Vec<f64> {
    (1..=n).map(|k| 2.0 * ((2 * k - 1) as f64 * PI / (2 * n) as f64).sin()).collect()
}

/// Chebyshev prototype for a ripple of `ripple_db`: (g_1..g_n, g_{n+1}).
/// Matthaei, Young and Jones, eq. 4.05-2, with 17.37 written as 40 / ln 10.
fn chebyshev_g(n: usize, ripple_db: f64) -> (Vec<f64>, f64) {
    let x = ripple_db * std::f64::consts::LN_10 / 40.0;
    let beta = (1.0 / x.tanh()).ln();
    let gamma = (beta / (2 * n) as f64).sinh();
    let a = |k: usize| ((2 * k - 1) as f64 * PI / (2 * n) as f64).sin();
    let b = |k: usize| gamma * gamma + (k as f64 * PI / n as f64).sin().powi(2);
    let mut g = Vec::with_capacity(n);
    g.push(2.0 * a(1) / gamma);
    for k in 2..=n {
        let prev = g[k - 2];
        g.push(4.0 * a(k - 1) * a(k) / (b(k - 1) * prev));
    }
    let load = if n % 2 == 1 { 1.0 } else { 1.0 / (beta / 4.0).tanh().powi(2) };
    (g, load)
}

// ---------------------------------------------------------------- closed-form response

/// Chebyshev polynomial T_n(x) for x >= 0, and its natural log when it would overflow.
fn ln_cheb(n: usize, x: f64) -> f64 {
    if x <= 1.0 {
        ((n as f64) * x.acos()).cos().abs().ln()
    } else {
        // cosh(y) = e^y (1 + e^-2y) / 2
        let y = n as f64 * x.acosh();
        y + (-2.0 * y).exp().ln_1p() - std::f64::consts::LN_2
    }
}

/// 10 log10(1 + e^(ln_t)), safe when the term is astronomically large.
fn db_one_plus(ln_t: f64) -> f64 {
    if ln_t > 600.0 {
        10.0 * ln_t / std::f64::consts::LN_10
    } else {
        10.0 * (1.0 + ln_t.exp()).log10()
    }
}

/// Attenuation in dB of the ideal response at the normalised low-pass frequency `w` (>= 0).
fn formula_db(family: Family, n: usize, eps2: f64, w: f64) -> f64 {
    if w <= 0.0 {
        // T_n(0)^2 is 1 for even n and 0 for odd n.
        return match family {
            Family::Butterworth => 0.0,
            Family::Chebyshev if n % 2 == 0 => 10.0 * (1.0 + eps2).log10(),
            Family::Chebyshev => 0.0,
        };
    }
    match family {
        Family::Butterworth => db_one_plus(2.0 * n as f64 * w.ln()),
        Family::Chebyshev => db_one_plus(eps2.ln() + 2.0 * ln_cheb(n, w)),
    }
}

impl Design {
    /// The normalised low-pass frequency a real frequency maps to.
    fn normalised(&self, f: f64) -> f64 {
        match self.shape {
            Shape::Low => f / self.fc,
            Shape::High => self.fc / f,
            Shape::Band => ((f * f - self.f0 * self.f0) / (f * (self.f2 - self.f1))).abs(),
        }
    }

    fn formula(&self, f: f64) -> f64 {
        formula_db(self.family, self.n, self.eps2, self.normalised(f))
    }

    /// Circuit analysis of the ladder as built: (attenuation dB, return loss dB, phase deg).
    /// Attenuation is the transducer loss, available source power over power in the load.
    fn analyse(&self, f: f64) -> (f64, f64, f64) {
        let w = 2.0 * PI * f;
        let one = Cx::new(1.0, 0.0);
        let zero = Cx::new(0.0, 0.0);
        let (mut a, mut b, mut c, mut d) = (one, zero, zero, one);
        for e in &self.elements {
            if e.series {
                // Series impedance: an inductor, a capacitor, or the two in series.
                let mut x = 0.0;
                if e.l > 0.0 {
                    x += w * e.l;
                }
                if e.c > 0.0 {
                    x -= 1.0 / (w * e.c);
                }
                let z = Cx::new(0.0, x);
                // [a b; c d] * [1 z; 0 1]
                b = a.mul(z).add(b);
                d = c.mul(z).add(d);
            } else {
                // Shunt admittance: a capacitor, an inductor, or the two in parallel.
                let mut s = 0.0;
                if e.c > 0.0 {
                    s += w * e.c;
                }
                if e.l > 0.0 {
                    s -= 1.0 / (w * e.l);
                }
                let y = Cx::new(0.0, s);
                // [a b; c d] * [1 0; y 1]
                a = a.add(b.mul(y));
                c = c.add(d.mul(y));
            }
        }
        let (rs, rl) = (self.rs, self.rl);
        let den = a.scale(rl).add(b).add(c.scale(rs * rl)).add(d.scale(rs));
        let num = a.scale(rl).add(b).sub(c.scale(rs * rl)).sub(d.scale(rs));
        let att = 10.0 * (den.abs2() / (4.0 * rs * rl)).log10();
        let s11 = num.div(den).abs2();
        let rl_db = if s11 > 0.0 { -10.0 * s11.log10() } else { f64::INFINITY };
        // S21 = 2 sqrt(rs rl) / den, so its phase is minus the phase of den.
        let phase = -den.im.atan2(den.re).to_degrees();
        (att, rl_db, phase)
    }
}

// ---------------------------------------------------------------- text helpers

/// 1.5915e-5 H as "15.915 µH".
fn eng(x: f64, unit: &str) -> String {
    if !(x.is_finite() && x > 0.0) {
        return format!("- {unit}");
    }
    let prefixes = [(1e12, "T"), (1e9, "G"), (1e6, "M"), (1e3, "k"), (1.0, ""), (1e-3, "m"), (1e-6, "µ"), (1e-9, "n"), (1e-12, "p"), (1e-15, "f"), (1e-18, "a")];
    for (scale, p) in prefixes {
        if x >= scale * 0.99995 {
            let v = x / scale;
            let decimals = if v >= 100.0 { 2 } else if v >= 10.0 { 3 } else { 4 };
            return format!("{v:.decimals$} {p}{unit}");
        }
    }
    format!("{x:.4e} {unit}")
}

fn csv_num(x: f64) -> String {
    if x.is_finite() { format!("{x:.10e}") } else { String::new() }
}

fn positive(req: &Request, key: &str, unit: &str) -> Option<f64> {
    let v = req.inputs.get(key)?;
    if v.is_null() {
        return None;
    }
    match v.as_f64() {
        Some(x) if x.is_finite() && x > 0.0 => Some(x),
        _ => fail(&format!("input '{key}' must be a number above 0 {unit}, got {v}"), Some(&format!("write {key} as a positive number in {unit}, or leave it out"))),
    }
}

// ---------------------------------------------------------------- main

fn main() {
    let req = Request::read();

    let family = match req.str("family").unwrap_or("butterworth") {
        "butterworth" => Family::Butterworth,
        "chebyshev" => Family::Chebyshev,
        other => fail(&format!("unknown family '{other}'"), Some("family is \"butterworth\" or \"chebyshev\"")),
    };
    let shape = match req.str("response").unwrap_or("lowpass") {
        "lowpass" => Shape::Low,
        "highpass" => Shape::High,
        "bandpass" => Shape::Band,
        other => fail(&format!("unknown response '{other}'"), Some("response is \"lowpass\", \"highpass\" or \"bandpass\"")),
    };
    let n = match req.inputs.get("order").and_then(Value::as_i64) {
        Some(n) if (1..=25).contains(&n) => n as usize,
        Some(n) => fail(&format!("order must be 1 to 25, got {n}"), Some("write order as a whole number from 1 to 25")),
        None => 3,
    };
    let series_first = match req.str("first_element").unwrap_or("shunt") {
        "shunt" => false,
        "series" => true,
        other => fail(&format!("unknown first_element '{other}'"), Some("first_element is \"shunt\" (pi ladder) or \"series\" (T ladder)")),
    };
    let r0 = positive(&req, "impedance_ohm", "ohm").unwrap_or(50.0);
    let ripple_db = positive(&req, "ripple_dB", "dB").unwrap_or(0.5);
    if family == Family::Chebyshev && !(1e-4..=6.0).contains(&ripple_db) {
        fail(&format!("ripple_dB must be 0.0001 to 6 dB, got {ripple_db}"), Some("typical ripples are 0.01 to 1 dB; for no ripple use family \"butterworth\""));
    }

    // Frequencies.
    let (mut fc, mut f1, mut f2, mut f0) = (0.0, 0.0, 0.0, 0.0);
    match shape {
        Shape::Low | Shape::High => {
            fc = positive(&req, "cutoff_Hz", "Hz").unwrap_or_else(|| fail("cutoff_Hz is missing", Some("write the passband edge, e.g. cutoff_Hz=1e6")));
        }
        Shape::Band => {
            let lo = positive(&req, "band_low_Hz", "Hz");
            let hi = positive(&req, "band_high_Hz", "Hz");
            let centre = positive(&req, "center_Hz", "Hz");
            let bw = positive(&req, "bandwidth_Hz", "Hz");
            match (lo, hi, centre, bw) {
                (Some(lo), Some(hi), None, None) => {
                    if hi <= lo {
                        fail(&format!("band_high_Hz ({hi}) must be above band_low_Hz ({lo})"), Some("swap the two band edges"));
                    }
                    f1 = lo;
                    f2 = hi;
                    f0 = (lo * hi).sqrt();
                }
                (None, None, Some(c), Some(bw)) => {
                    // The centre is the geometric mean of the edges: f1 f2 = f0^2, f2 - f1 = bw.
                    f0 = c;
                    f1 = (bw * bw / 4.0 + c * c).sqrt() - bw / 2.0;
                    f2 = f1 + bw;
                }
                _ => fail(
                    "a band-pass needs its band: either band_low_Hz and band_high_Hz, or center_Hz and bandwidth_Hz",
                    Some("e.g. response='\"bandpass\"' center_Hz=1e9 bandwidth_Hz=1e8 (the centre is the geometric mean of the edges)"),
                ),
            }
            if (f2 - f1) / f0 < 1e-4 {
                fail(&format!("the band is {:.3e} of the centre frequency: too narrow for an LC ladder", (f2 - f1) / f0), Some("keep bandwidth / centre above 0.0001; narrower filters are built from coupled resonators"));
            }
        }
    }

    // Prototype.
    let (g, g_load) = match family {
        Family::Butterworth => (butterworth_g(n), 1.0),
        Family::Chebyshev => chebyshev_g(n, ripple_db),
    };
    let eps2 = match family {
        Family::Butterworth => 1.0,
        Family::Chebyshev => (ripple_db * std::f64::consts::LN_10 / 10.0).exp_m1(),
    };
    if g.iter().any(|x| !(x.is_finite() && *x > 0.0)) || !(g_load.is_finite() && g_load > 0.0) {
        fail("the prototype values did not come out positive and finite", Some("lower the order or raise ripple_dB"));
    }

    // Scale and transform, source side first.
    let mut elements = Vec::with_capacity(n);
    for k in 1..=n {
        let gk = g[k - 1];
        let series = (k % 2 == 1) == series_first;
        let (l, c) = match shape {
            Shape::Low => {
                let w = 2.0 * PI * fc;
                if series { (gk * r0 / w, 0.0) } else { (0.0, gk / (w * r0)) }
            }
            Shape::High => {
                let w = 2.0 * PI * fc;
                if series { (0.0, 1.0 / (gk * r0 * w)) } else { (r0 / (gk * w), 0.0) }
            }
            Shape::Band => {
                let bw = 2.0 * PI * (f2 - f1);
                let w0sq = (2.0 * PI * f0).powi(2);
                if series {
                    // Series arm: L and C in series, resonant at f0.
                    let l = gk * r0 / bw;
                    (l, 1.0 / (w0sq * l))
                } else {
                    // Shunt arm: L and C in parallel, resonant at f0.
                    let c = gk / (bw * r0);
                    (1.0 / (w0sq * c), c)
                }
            }
        };
        elements.push(Element { k, g: gk, series, l, c });
    }
    // g_{n+1} is a resistance after a shunt element and a conductance after a series one.
    let last_series = elements.last().map(|e| e.series).unwrap_or(false);
    let rl = if last_series { r0 / g_load } else { r0 * g_load };

    let design = Design { family, shape, n, eps2, fc, f1, f2, f0, rs: r0, rl, elements };

    // The passband edges, read off the ladder itself.
    let (edge_hz, edge_low_hz) = match shape {
        Shape::Band => (f2, Some(f1)),
        _ => (fc, None),
    };
    let edge_att = design.analyse(edge_hz).0;
    let edge_low_att = edge_low_hz.map(|f| design.analyse(f).0);

    // Half-power (-3.0103 dB) points of the ideal response.
    let w3 = match family {
        Family::Butterworth => Some(1.0),
        Family::Chebyshev if eps2 < 1.0 => Some(((1.0 / eps2.sqrt()).acosh() / n as f64).cosh()),
        Family::Chebyshev => None,
    };
    let (hp_low, hp_high) = match (shape, w3) {
        (_, None) => (None, None),
        (Shape::Low, Some(w)) => (None, Some(fc * w)),
        (Shape::High, Some(w)) => (Some(fc / w), None),
        (Shape::Band, Some(w)) => {
            // f^2 -+ w bw f - f0^2 = 0
            let h = w * (f2 - f1) / 2.0;
            let root = (h * h + f0 * f0).sqrt();
            (Some(root - h), Some(root + h))
        }
    };

    // Sweep.
    let (auto_lo, auto_hi) = match shape {
        Shape::Band => {
            let r = (f2 / f0).powi(6).clamp(1.05, 100.0);
            (f0 / r, f0 * r)
        }
        _ => (fc / 10.0, fc * 10.0),
    };
    let sweep_lo = positive(&req, "sweep_min_Hz", "Hz").unwrap_or(auto_lo);
    let sweep_hi = positive(&req, "sweep_max_Hz", "Hz").unwrap_or(auto_hi);
    if sweep_hi <= sweep_lo {
        fail(&format!("sweep_max_Hz ({sweep_hi}) must be above sweep_min_Hz ({sweep_lo})"), Some("leave both out to sweep a decade either side of the cutoff"));
    }
    let points = match req.inputs.get("points").and_then(Value::as_i64) {
        Some(p) if (11..=5001).contains(&p) => p as usize,
        Some(p) => fail(&format!("points must be 11 to 5001, got {p}"), Some("write points=201")),
        None => 201,
    };
    let mut csv = String::from("f_Hz,attenuation_dB,formula_dB,return_loss_dB,phase_deg\n");
    let mut worst = 0.0_f64;
    let mut compared = 0usize;
    let ratio = (sweep_hi / sweep_lo).ln();
    for i in 0..points {
        let f = sweep_lo * (ratio * i as f64 / (points - 1) as f64).exp();
        let (att, ret, phase) = design.analyse(f);
        let ideal = design.formula(f);
        // Past 250 dB the comparison is of rounding noise, not of the design.
        if att.is_finite() && ideal.is_finite() && ideal < 250.0 {
            worst = worst.max((att - ideal).abs());
            compared += 1;
        }
        let _ = writeln!(csv, "{},{},{},{},{}", csv_num(f), csv_num(att), csv_num(ideal), csv_num(ret), csv_num(phase));
    }
    // The band edges are always part of the comparison.
    for f in [Some(edge_hz), edge_low_hz].into_iter().flatten() {
        let (att, _, _) = design.analyse(f);
        worst = worst.max((att - design.formula(f)).abs());
        compared += 1;
    }
    if let Err(e) = std::fs::write(out("response.csv"), csv) {
        fail(&format!("cannot write out/response.csv: {e}"), None);
    }

    // Elements: table and csv.
    let mut rows = Vec::with_capacity(n);
    let mut ecsv = String::from("k,name,branch,type,g,L_H,C_F,resonance_Hz\n");
    for e in &design.elements {
        let branch = if e.series { "series" } else { "shunt" };
        let (name, kind, value) = match (e.l > 0.0, e.c > 0.0) {
            (true, true) => (
                format!("L{0} C{0}", e.k),
                if e.series { "series LC" } else { "parallel LC" },
                format!("{} {} {}", eng(e.l, "H"), if e.series { "+" } else { "||" }, eng(e.c, "F")),
            ),
            (true, false) => (format!("L{}", e.k), "inductor", eng(e.l, "H")),
            _ => (format!("C{}", e.k), "capacitor", eng(e.c, "F")),
        };
        let res = if e.l > 0.0 && e.c > 0.0 { Some(1.0 / (2.0 * PI * (e.l * e.c).sqrt())) } else { None };
        let opt = |x: f64| if x > 0.0 { finite_json(x) } else { Value::Null };
        let _ = writeln!(
            ecsv,
            "{},{},{},{},{},{},{},{}",
            e.k,
            name,
            branch,
            kind,
            csv_num(e.g),
            if e.l > 0.0 { csv_num(e.l) } else { String::new() },
            if e.c > 0.0 { csv_num(e.c) } else { String::new() },
            res.map(csv_num).unwrap_or_default()
        );
        rows.push(json!({
            "name": name,
            "k": e.k,
            "g": finite_json(e.g),
            "branch": branch,
            "type": kind,
            "L_H": opt(e.l),
            "C_F": opt(e.c),
            "resonance_Hz": res.map(finite_json).unwrap_or(Value::Null),
            "value": value,
        }));
    }
    if let Err(e) = std::fs::write(out("elements.csv"), ecsv) {
        fail(&format!("cannot write out/elements.csv: {e}"), None);
    }

    // Stop frequency.
    let mut warnings: Vec<String> = vec![];
    let mut notes: Vec<String> = vec![];
    let stop_hz = positive(&req, "stop_Hz", "Hz");
    let stop_min = positive(&req, "stop_attenuation_min_dB", "dB");
    let (mut stop_att, mut stop_formula, mut stop_norm, mut order_needed, mut meets) = (Value::Null, Value::Null, Value::Null, Value::Null, Value::Null);
    if let Some(fs) = stop_hz {
        let wn = design.normalised(fs);
        let att = design.analyse(fs).0;
        let ideal = design.formula(fs);
        stop_att = finite_json(att);
        stop_formula = finite_json(ideal);
        stop_norm = finite_json(wn);
        if !att.is_finite() {
            warnings.push(format!("the ladder's attenuation at stop_Hz overflowed; the closed form gives {ideal:.1} dB"));
        }
        if wn <= 1.0 {
            notes.push(format!("stop_Hz = {} lies inside the passband (normalised frequency {wn:.4})", eng(fs, "Hz")));
        }
        if let Some(need) = stop_min {
            let got = if att.is_finite() { att } else { ideal };
            let ok = got >= need;
            meets = json!(ok);
            if wn > 1.0 {
                order_needed = (1..=200).find(|&m| formula_db(family, m, eps2, wn) >= need).map(|m| json!(m)).unwrap_or(Value::Null);
            }
            if !ok {
                let advice = match order_needed.as_u64() {
                    Some(m) => format!("order {m} would reach it"),
                    None => "no order reaches it at this frequency".to_string(),
                };
                warnings.push(format!("attenuation at {} is {got:.2} dB, below the {need:.2} dB asked for; {advice}", eng(fs, "Hz")));
            }
        }
    } else if stop_min.is_some() {
        fail("stop_attenuation_min_dB is given without stop_Hz", Some("add the frequency the attenuation is wanted at, e.g. stop_Hz=3e9"));
    }

    if worst > 1e-6 {
        warnings.push(format!("the ladder as built departs from the closed-form response by {worst:.3e} dB (limit 1e-6 dB): do not trust these element values"));
    }
    if (design.rl - design.rs).abs() > 1e-12 * design.rs {
        notes.push(format!(
            "an even-order Chebyshev ladder needs unequal terminations: load {} for a source of {}",
            eng(design.rl, "ohm"),
            eng(design.rs, "ohm")
        ));
    }
    if family == Family::Chebyshev {
        notes.push("cutoff is the edge of the equal-ripple band, not the half-power point".to_string());
    }
    notes.push("elements are ideal: no loss, no parasitics, no tolerance".to_string());

    let return_loss_min = match family {
        // Worst passband reflection of an equal-ripple filter: |S11|^2 = 1 - 10^(-Ar/10).
        Family::Chebyshev => finite_json(-10.0 * (-(-ripple_db * std::f64::consts::LN_10 / 10.0).exp_m1()).log10()),
        Family::Butterworth => Value::Null,
    };
    let topology = match (series_first, shape) {
        (false, Shape::Band) => "shunt resonator first",
        (true, Shape::Band) => "series resonator first",
        (false, _) => "pi (shunt element first)",
        (true, _) => "T (series element first)",
    };
    let opt = |x: Option<f64>| x.map(finite_json).unwrap_or(Value::Null);
    let all_ok = warnings.is_empty();

    done(json!({
        "family": if family == Family::Butterworth { "butterworth" } else { "chebyshev" },
        "response": match shape { Shape::Low => "lowpass", Shape::High => "highpass", Shape::Band => "bandpass" },
        "order": n,
        "topology": topology,
        "g": g.iter().map(|x| finite_json(*x)).collect::<Vec<_>>(),
        "g_load": finite_json(g_load),
        "ripple_dB": if family == Family::Chebyshev { finite_json(ripple_db) } else { Value::Null },
        "source_ohm": finite_json(design.rs),
        "load_ohm": finite_json(design.rl),
        "elements": rows,
        "cutoff_Hz": if shape == Shape::Band { Value::Null } else { finite_json(fc) },
        "band_low_Hz": if shape == Shape::Band { finite_json(f1) } else { Value::Null },
        "band_high_Hz": if shape == Shape::Band { finite_json(f2) } else { Value::Null },
        "center_Hz": if shape == Shape::Band { finite_json(f0) } else { Value::Null },
        "fractional_bandwidth": if shape == Shape::Band { finite_json((f2 - f1) / f0) } else { Value::Null },
        "edge_attenuation_dB": finite_json(edge_att),
        "edge_low_attenuation_dB": opt(edge_low_att),
        "half_power_low_Hz": opt(hp_low),
        "half_power_high_Hz": opt(hp_high),
        "passband_return_loss_min_dB": return_loss_min,
        "stop_Hz": opt(stop_hz),
        "stop_normalised": stop_norm,
        "stop_attenuation_dB": stop_att,
        "stop_attenuation_formula_dB": stop_formula,
        "stop_attenuation_min_dB": opt(stop_min),
        "meets_stop": meets,
        "order_needed": order_needed,
        "synthesis_error_dB": finite_json(worst),
        "points_compared": compared,
        "sweep_min_Hz": finite_json(sweep_lo),
        "sweep_max_Hz": finite_json(sweep_hi),
        "all_ok": all_ok,
        "warnings": warnings,
        "notes": notes,
        "files": ["response.csv", "elements.csv"],
    }))
}
