#![forbid(unsafe_code)]
//! bench-vle-flash: vapour-liquid equilibrium of an ideal mixture.
//!
//! Model: Raoult's law, y_i P = x_i Psat_i(T), with every Psat_i from an Antoine equation whose
//! coefficients are inputs (log P = A - B / (T + C), log10 or ln, in the caller's own pressure and
//! temperature units). Nothing is tabulated here: the only constants are unit definitions
//! (1 atm = 101 325 Pa, 1 mmHg taken as 1/760 atm, 0 degC = 273.15 K, all exact by definition).
//!
//! What it computes
//! - at a temperature: bubble pressure sum(x_i Psat_i) and dew pressure 1 / sum(y_i / Psat_i);
//! - at a pressure: bubble and dew temperature (bisection between the pure boiling points, where
//!   both residuals are monotonic, down to neighbouring floats);
//! - at both: the isothermal flash by Rachford-Rice, sum z_i (K_i - 1) / (1 + b (K_i - 1)) = 0,
//!   with x_i = z_i / (1 + b (K_i - 1)), y_i = K_i x_i;
//! - relative volatility Psat_i / Psat_ref;
//! - for a binary, the T-x-y (at P) and P-x-y (at T) curves as csv.
//!
//! Not modelled: activity coefficients, vapour non-ideality, azeotropes, a second liquid phase.

use bench_protocol::{Request, done, fail, out};
use bench_science::finite_json;
use serde_json::{Map, Value, json};
use std::fmt::Write as _;

/// Exact by definition.
const ATM_KPA: f64 = 101.325;
const ZERO_C_K: f64 = 273.15;
/// Sum of mole fractions must be 1 within this; then it is normalised exactly.
const SUM_TOL: f64 = 1e-6;
/// |P_bubble / P - 1| below this is "at the bubble point" (likewise the dew point).
const SAT_TOL: f64 = 1e-12;

struct Comp {
    name: String,
    a: f64,
    b: f64,
    c: f64,
    t_min: Option<f64>,
    t_max: Option<f64>,
}

struct Sys {
    comps: Vec<Comp>,
    /// ln(10) for the log10 form, 1 for the ln form.
    scale: f64,
    /// One Antoine pressure unit in kPa.
    p_unit_kpa: f64,
    /// Antoine temperature = T_K - t_off.
    t_off: f64,
    t_unit: &'static str,
}

impl Sys {
    /// Saturation pressure in kPa. Below the pole of the Antoine equation (T + C <= 0) the
    /// physical limit is zero; the solvers use that, the reported points are checked separately.
    fn psat(&self, i: usize, t_k: f64) -> f64 {
        let c = &self.comps[i];
        let d = t_k - self.t_off + c.c;
        if d <= 0.0 {
            return 0.0;
        }
        (self.scale * (c.a - c.b / d)).exp() * self.p_unit_kpa
    }

    /// Pure-component boiling temperature in K at p_kpa, from the Antoine equation inverted.
    fn tsat(&self, i: usize, p_kpa: f64) -> Result<f64, String> {
        let c = &self.comps[i];
        let logp = (p_kpa / self.p_unit_kpa).ln() / self.scale;
        let den = c.a - logp;
        if den <= 0.0 {
            return Err(format!(
                "the Antoine equation of '{}' never reaches {p_kpa} kPa: its pressure stays below {:.6e} kPa",
                c.name,
                (self.scale * c.a).exp() * self.p_unit_kpa
            ));
        }
        Ok(c.b / den - c.c + self.t_off)
    }

    fn psats(&self, t_k: f64) -> Vec<f64> {
        (0..self.comps.len()).map(|i| self.psat(i, t_k)).collect()
    }

    /// Fails when T is at or below an Antoine pole, or a pressure is not a usable number.
    fn check_point(&self, t_k: f64, what: &str) -> Vec<f64> {
        if !(t_k.is_finite() && t_k > 0.0) {
            fail(
                &format!("{what} came out at {t_k} K, not above absolute zero"),
                Some("check C and antoine_temperature_unit: with C in the wrong unit the Antoine equation boils below 0 K"),
            );
        }
        for (i, c) in self.comps.iter().enumerate() {
            let d = t_k - self.t_off + c.c;
            if d <= 0.0 {
                fail(
                    &format!(
                        "{what} ({t_k} K) is at or below the pole of the Antoine equation of '{}': T + C = {d} {u}, it must be positive",
                        c.name,
                        u = self.t_unit
                    ),
                    Some("check C and antoine_temperature_unit (C is given in the same unit as the Antoine temperature), or raise the temperature"),
                );
            }
            let p = self.psat(i, t_k);
            if !p.is_finite() || p <= 0.0 {
                fail(
                    &format!("the Antoine pressure of '{}' at {t_k} K is not a usable number ({p} kPa)", c.name),
                    Some("check A, B, C, antoine_log and the units: the exponent A - B/(T + C) is out of range"),
                );
            }
        }
        self.psats(t_k)
    }

    /// Notes for every validity range (given per component in the Antoine temperature unit) that
    /// the temperature falls outside.
    fn range_warnings(&self, t_k: f64, what: &str, warnings: &mut Vec<String>) {
        let t = t_k - self.t_off;
        for c in &self.comps {
            let low = c.t_min.is_some_and(|m| t < m);
            let high = c.t_max.is_some_and(|m| t > m);
            if low || high {
                warnings.push(format!(
                    "{what} {:.2} {u} is {} the Antoine range of '{}' ({} to {} {u}): extrapolated",
                    t,
                    if low { "below" } else { "above" },
                    c.name,
                    c.t_min.map_or("-".into(), |v| format!("{v}")),
                    c.t_max.map_or("-".into(), |v| format!("{v}")),
                    u = self.t_unit
                ));
            }
        }
    }

    fn has_ranges(&self) -> bool {
        self.comps.iter().any(|c| c.t_min.is_some() || c.t_max.is_some())
    }

    /// Bubble (liquid = w) or dew (vapour = w) temperature at p_kpa. Both residuals are monotonic
    /// in T between the lowest and highest pure boiling point of the components present.
    fn sat_temperature(&self, w: &[f64], p_kpa: f64, dew: bool) -> Result<f64, String> {
        let mut lo = f64::INFINITY;
        let mut hi = f64::NEG_INFINITY;
        for i in 0..w.len() {
            if w[i] > 0.0 {
                let t = self.tsat(i, p_kpa)?;
                lo = lo.min(t);
                hi = hi.max(t);
            }
        }
        if !lo.is_finite() || !hi.is_finite() {
            return Err("no pure boiling point could be computed at this pressure".into());
        }
        // Positive residual means "too hot" for the bubble point and "too cold" for the dew point.
        let resid = |t: f64| -> f64 {
            let mut s = 0.0;
            for i in 0..w.len() {
                if w[i] > 0.0 {
                    let ps = self.psat(i, t);
                    s += if dew { if ps > 0.0 { w[i] * p_kpa / ps } else { f64::INFINITY } } else { w[i] * ps / p_kpa };
                }
            }
            s - 1.0
        };
        for _ in 0..300 {
            let mid = 0.5 * (lo + hi);
            if mid <= lo || mid >= hi {
                break;
            }
            let r = resid(mid);
            let too_hot = if dew { r < 0.0 } else { r > 0.0 };
            if too_hot { hi = mid } else { lo = mid }
        }
        Ok(0.5 * (lo + hi))
    }
}

fn bubble_p(x: &[f64], ps: &[f64]) -> (f64, Vec<f64>) {
    let p: f64 = x.iter().zip(ps).map(|(x, ps)| x * ps).sum();
    (p, x.iter().zip(ps).map(|(x, ps)| x * ps / p).collect())
}

fn dew_p(y: &[f64], ps: &[f64]) -> (f64, Vec<f64>) {
    let s: f64 = y.iter().zip(ps).map(|(y, ps)| y / ps).sum();
    let p = 1.0 / s;
    (p, y.iter().zip(ps).map(|(y, ps)| y * p / ps).collect())
}

/// Rachford-Rice residual: decreasing in b on [0, 1] when every K is positive.
fn rr(z: &[f64], k: &[f64], b: f64) -> f64 {
    z.iter().zip(k).map(|(z, k)| z * (k - 1.0) / (1.0 + b * (k - 1.0))).sum()
}

struct Flash {
    phase: &'static str,
    beta: Option<f64>,
    x: Option<Vec<f64>>,
    y: Option<Vec<f64>>,
}

fn flash(z: &[f64], k: &[f64]) -> Flash {
    let f0 = rr(z, k, 0.0); // P_bubble / P - 1
    let f1 = rr(z, k, 1.0); // 1 - P / P_dew
    let incipient_y = || {
        let s: f64 = z.iter().zip(k).map(|(z, k)| z * k).sum();
        z.iter().zip(k).map(|(z, k)| z * k / s).collect::<Vec<_>>()
    };
    let incipient_x = || {
        let s: f64 = z.iter().zip(k).map(|(z, k)| z / k).sum();
        z.iter().zip(k).map(|(z, k)| z / k / s).collect::<Vec<_>>()
    };
    if f0.abs() <= SAT_TOL && f1.abs() <= SAT_TOL {
        // A pure component (or equal volatilities) on its boiling line: T and P do not fix the split.
        return Flash { phase: "saturated: vapour fraction not fixed by T and P", beta: None, x: Some(z.to_vec()), y: Some(z.to_vec()) };
    }
    if f0.abs() <= SAT_TOL {
        return Flash { phase: "bubble point", beta: Some(0.0), x: Some(z.to_vec()), y: Some(incipient_y()) };
    }
    if f1.abs() <= SAT_TOL {
        return Flash { phase: "dew point", beta: Some(1.0), x: Some(incipient_x()), y: Some(z.to_vec()) };
    }
    if f0 < 0.0 {
        return Flash { phase: "subcooled liquid", beta: Some(0.0), x: Some(z.to_vec()), y: None };
    }
    if f1 > 0.0 {
        return Flash { phase: "superheated vapour", beta: Some(1.0), x: None, y: Some(z.to_vec()) };
    }
    let (mut lo, mut hi) = (0.0_f64, 1.0_f64);
    for _ in 0..300 {
        let mid = 0.5 * (lo + hi);
        if mid <= lo || mid >= hi {
            break;
        }
        if rr(z, k, mid) > 0.0 { lo = mid } else { hi = mid }
    }
    let b = 0.5 * (lo + hi);
    let x: Vec<f64> = z.iter().zip(k).map(|(z, k)| z / (1.0 + b * (k - 1.0))).collect();
    let y: Vec<f64> = x.iter().zip(k).map(|(x, k)| x * k).collect();
    Flash { phase: "two-phase", beta: Some(b), x: Some(x), y: Some(y) }
}

fn arr(v: &[f64]) -> Value {
    Value::Array(v.iter().map(|x| finite_json(*x)).collect())
}

fn opt_arr(v: &Option<Vec<f64>>) -> Value {
    v.as_ref().map_or(Value::Null, |v| arr(v))
}

fn num_field(o: &Map<String, Value>, key: &str, who: &str) -> f64 {
    match o.get(key).and_then(Value::as_f64) {
        Some(x) if x.is_finite() => x,
        _ => fail(
            &format!("{who}: Antoine coefficient '{key}' is missing or not a number"),
            Some("each component is an object like {\"name\": \"benzene\", \"A\": 6.9, \"B\": 1211.0, \"C\": 220.8}"),
        ),
    }
}

fn opt_field(o: &Map<String, Value>, key: &str, who: &str) -> Option<f64> {
    match o.get(key) {
        None | Some(Value::Null) => None,
        Some(v) => match v.as_f64() {
            Some(x) if x.is_finite() => Some(x),
            _ => fail(&format!("{who}: '{key}' must be a number, got {v}"), Some("give the validity limit in the Antoine temperature unit, or leave it out")),
        },
    }
}

fn fractions(req: &Request, n: usize) -> Vec<f64> {
    let Some(raw) = req.inputs.get("z").filter(|v| !v.is_null()) else {
        if n == 1 {
            return vec![1.0];
        }
        fail("missing input 'z': the mole fractions of the mixture", Some(&format!("give one mole fraction per component, {n} numbers that sum to 1, e.g. z=[0.5, 0.5]")));
    };
    let Some(a) = raw.as_array() else {
        fail("input 'z' must be a list of mole fractions", Some("e.g. z=[0.4, 0.6]"));
    };
    if a.len() != n {
        fail(&format!("input 'z' has {} mole fractions but there are {n} components", a.len()), Some("give one mole fraction per component, in the same order"));
    }
    let mut z = Vec::with_capacity(n);
    for (i, v) in a.iter().enumerate() {
        match v.as_f64() {
            Some(x) if x.is_finite() && (0.0..=1.0).contains(&x) => z.push(x),
            _ => fail(&format!("z[{i}] must be a mole fraction between 0 and 1, got {v}"), Some("mole fractions are plain numbers from 0 to 1 (not percent)")),
        }
    }
    let s: f64 = z.iter().sum();
    if (s - 1.0).abs() > SUM_TOL {
        let fixed: Vec<String> = if s > 0.0 { z.iter().map(|x| format!("{:.6}", x / s)).collect() } else { vec![] };
        fail(
            &format!("the mole fractions in 'z' sum to {s}, not 1"),
            Some(&if fixed.is_empty() { "give mole fractions that sum to 1".to_string() } else { format!("if only the scale is off, write z=[{}]", fixed.join(", ")) }),
        );
    }
    z.iter().map(|x| x / s).collect()
}

fn main() {
    let req = Request::read();

    // --- the Antoine convention -------------------------------------------------------------
    let scale = match req.str("antoine_log").unwrap_or("log10") {
        "log10" => std::f64::consts::LN_10,
        "ln" => 1.0,
        other => fail(&format!("antoine_log must be \"log10\" or \"ln\", got \"{other}\""), Some("log10 for log10(P) = A - B/(T + C), ln for ln(P) = A - B/(T + C)")),
    };
    let p_unit_kpa = match req.str("antoine_pressure_unit").unwrap_or("mmHg") {
        "mmHg" => ATM_KPA / 760.0,
        "kPa" => 1.0,
        "bar" => 100.0,
        "Pa" => 1e-3,
        "atm" => ATM_KPA,
        other => fail(&format!("antoine_pressure_unit must be mmHg, kPa, bar, Pa or atm, got \"{other}\""), Some("the pressure unit the Antoine coefficients were fitted in")),
    };
    let (t_off, t_unit) = match req.str("antoine_temperature_unit").unwrap_or("C") {
        "C" => (ZERO_C_K, "degC"),
        "K" => (0.0, "K"),
        other => fail(&format!("antoine_temperature_unit must be \"C\" or \"K\", got \"{other}\""), Some("the temperature unit the Antoine coefficients were fitted in")),
    };

    // --- components -------------------------------------------------------------------------
    let Some(list) = req.inputs.get("components").and_then(Value::as_array) else {
        fail(
            "missing input 'components': a list of Antoine coefficients, one object per component",
            Some("components=[{\"name\": \"light\", \"A\": 5, \"B\": 1500, \"C\": 0}, {\"name\": \"heavy\", \"A\": 4, \"B\": 1500, \"C\": 0}]"),
        );
    };
    if list.is_empty() || list.len() > 20 {
        fail(&format!("'components' must hold 1 to 20 components, got {}", list.len()), Some("give one object {name, A, B, C} per component"));
    }
    let mut comps: Vec<Comp> = Vec::with_capacity(list.len());
    for (i, v) in list.iter().enumerate() {
        let who = format!("components[{i}]");
        let Some(o) = v.as_object() else {
            fail(&format!("{who} must be an object with A, B and C, got {v}"), Some("e.g. {\"name\": \"water\", \"A\": 8.07131, \"B\": 1730.63, \"C\": 233.426}"));
        };
        let mut name = o.get("name").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()).map(String::from).unwrap_or_else(|| format!("component {}", i + 1));
        if comps.iter().any(|c| c.name == name) {
            name = format!("{name} ({})", i + 1);
        }
        let (a, b, c) = (num_field(o, "A", &who), num_field(o, "B", &who), num_field(o, "C", &who));
        if b <= 0.0 {
            fail(&format!("{who} ('{name}'): B must be positive, got {b}"), Some("with log P = A - B/(T + C) a vapour pressure that rises with temperature needs B > 0"));
        }
        let (t_min, t_max) = (opt_field(o, "T_min", &who), opt_field(o, "T_max", &who));
        if let (Some(lo), Some(hi)) = (t_min, t_max) {
            if lo >= hi {
                fail(&format!("{who} ('{name}'): T_min {lo} must be below T_max {hi}"), Some("the validity range of the Antoine fit, in the Antoine temperature unit"));
            }
        }
        comps.push(Comp { name, a, b, c, t_min, t_max });
    }
    let n = comps.len();
    let sys = Sys { comps, scale, p_unit_kpa, t_off, t_unit };
    let z = fractions(&req, n);

    let reference = match req.inputs.get("reference_component").filter(|v| !v.is_null()) {
        None => n - 1,
        Some(v) => match v.as_u64() {
            Some(k) if k >= 1 && (k as usize) <= n => k as usize - 1,
            _ => fail(&format!("reference_component must be a whole number from 1 to {n} (the position in 'components'), got {v}"), Some("leave it out to use the last component")),
        },
    };

    // --- state ------------------------------------------------------------------------------
    let t_in = req.f64("temperature_K");
    let p_in = req.f64("pressure_kPa");
    if let Some(t) = t_in {
        if !(t.is_finite() && t > 0.0) {
            fail(&format!("temperature_K must be above 0 K, got {t}"), Some("an absolute temperature in kelvin: 25 degC is 298.15"));
        }
    }
    if let Some(p) = p_in {
        if !(p.is_finite() && p > 0.0) {
            fail(&format!("pressure_kPa must be above 0 kPa, got {p}"), Some("an absolute pressure in kPa: 1 atm is 101.325"));
        }
    }
    if t_in.is_none() && p_in.is_none() {
        fail(
            "give temperature_K, pressure_kPa or both",
            Some("temperature_K alone: bubble and dew pressure. pressure_kPa alone: bubble and dew temperature. Both: also the flash at that state."),
        );
    }
    let points = match req.inputs.get("curve_points").and_then(Value::as_u64) {
        Some(k) if (2..=2001).contains(&k) => k as usize,
        None => 41,
        Some(k) => fail(&format!("curve_points must be between 2 and 2001, got {k}"), Some("41 is plenty for a plot")),
    };

    let mut warnings: Vec<String> = vec![];
    let mut v = Map::new();
    v.insert("n_components".into(), json!(n));
    v.insert("names".into(), json!(sys.comps.iter().map(|c| c.name.clone()).collect::<Vec<_>>()));
    v.insert("z".into(), arr(&z));
    v.insert("mode".into(), json!(match (t_in, p_in) { (Some(_), Some(_)) => "flash at T and P", (Some(_), None) => "at temperature", _ => "at pressure" }));
    v.insert("reference_component".into(), json!(sys.comps[reference].name));
    let mut files: Vec<&str> = vec![];
    let alpha = |ps: &[f64]| -> Vec<f64> { ps.iter().map(|p| p / ps[reference]).collect() };

    // Per-component table (shown in the window, written as csv).
    let mut table: Vec<Map<String, Value>> = (0..n)
        .map(|i| {
            let mut m = Map::new();
            m.insert("z".into(), finite_json(z[i]));
            m
        })
        .collect();

    // --- at the given temperature -------------------------------------------------------------
    if let Some(t) = t_in {
        let ps = sys.check_point(t, "temperature_K");
        sys.range_warnings(t, "temperature", &mut warnings);
        let (pb, yb) = bubble_p(&z, &ps);
        let (pd, xd) = dew_p(&z, &ps);
        let al = alpha(&ps);
        v.insert("psat_kPa".into(), arr(&ps));
        v.insert("bubble_pressure_kPa".into(), finite_json(pb));
        v.insert("y_at_bubble_pressure".into(), arr(&yb));
        v.insert("dew_pressure_kPa".into(), finite_json(pd));
        v.insert("x_at_dew_pressure".into(), arr(&xd));
        v.insert("relative_volatility".into(), arr(&al));
        v.insert("relative_volatility_at_K".into(), finite_json(t));
        for i in 0..n {
            table[i].insert("psat_kPa".into(), finite_json(ps[i]));
            table[i].insert("relative_volatility".into(), finite_json(al[i]));
        }
        if n == 2 {
            // P-x-y at this temperature: the bubble line P(x1) and the vapour y1 in equilibrium.
            let mut s = String::from("x1,P_kPa,y1\n");
            for j in 0..points {
                let x1 = j as f64 / (points - 1) as f64;
                let (p, y) = bubble_p(&[x1, 1.0 - x1], &ps);
                let _ = writeln!(s, "{x1:.6},{p:.9e},{:.9}", y[0]);
            }
            if std::fs::write(out("pxy.csv"), s).is_ok() {
                files.push("pxy.csv");
            }
        }
    }

    // --- at the given pressure ----------------------------------------------------------------
    if let Some(p) = p_in {
        let hint = "lower pressure_kPa, or check A and antoine_pressure_unit";
        let tb = sys.sat_temperature(&z, p, false).unwrap_or_else(|e| fail(&e, Some(hint)));
        let td = sys.sat_temperature(&z, p, true).unwrap_or_else(|e| fail(&e, Some(hint)));
        let psb = sys.check_point(tb, "the bubble temperature");
        let psd = sys.check_point(td, "the dew temperature");
        sys.range_warnings(tb, "bubble temperature", &mut warnings);
        sys.range_warnings(td, "dew temperature", &mut warnings);
        let yb: Vec<f64> = (0..n).map(|i| z[i] * psb[i] / p).collect();
        let xd: Vec<f64> = (0..n).map(|i| z[i] * p / psd[i]).collect();
        let boil: Vec<f64> = (0..n).map(|i| sys.tsat(i, p).unwrap_or(f64::NAN)).collect();
        v.insert("bubble_temperature_K".into(), finite_json(tb));
        v.insert("y_at_bubble_temperature".into(), arr(&yb));
        v.insert("dew_temperature_K".into(), finite_json(td));
        v.insert("x_at_dew_temperature".into(), arr(&xd));
        v.insert("boiling_range_K".into(), finite_json(td - tb));
        v.insert("pure_boiling_temperature_K".into(), arr(&boil));
        v.insert("relative_volatility_at_bubble".into(), arr(&alpha(&psb)));
        v.insert("relative_volatility_at_dew".into(), arr(&alpha(&psd)));
        if t_in.is_none() {
            let al = alpha(&psb);
            v.insert("relative_volatility".into(), arr(&al));
            v.insert("relative_volatility_at_K".into(), finite_json(tb));
            for i in 0..n {
                table[i].insert("relative_volatility".into(), finite_json(al[i]));
            }
        }
        for i in 0..n {
            table[i].insert("boiling_temperature_K".into(), finite_json(boil[i]));
        }
        if n == 2 {
            // T-x-y at this pressure: bubble temperature against x1, with the vapour y1 in
            // equilibrium (so T against y1 is the dew line).
            let mut s = String::from("x1,T_K,y1\n");
            let mut ok = true;
            for j in 0..points {
                let x1 = j as f64 / (points - 1) as f64;
                match sys.sat_temperature(&[x1, 1.0 - x1], p, false) {
                    Ok(t) => {
                        let _ = writeln!(s, "{x1:.6},{t:.9},{:.9}", x1 * sys.psat(0, t) / p);
                    }
                    Err(_) => ok = false,
                }
            }
            if ok && std::fs::write(out("txy.csv"), s).is_ok() {
                files.push("txy.csv");
            }
        }
    }

    // --- flash at T and P ---------------------------------------------------------------------
    if let (Some(t), Some(p)) = (t_in, p_in) {
        let ps = sys.psats(t);
        let k: Vec<f64> = ps.iter().map(|ps| ps / p).collect();
        let f = flash(&z, &k);
        v.insert("k_values".into(), arr(&k));
        v.insert("phase".into(), json!(f.phase));
        v.insert("vapor_fraction".into(), f.beta.map_or(Value::Null, finite_json));
        v.insert("x".into(), opt_arr(&f.x));
        v.insert("y".into(), opt_arr(&f.y));
        if let (Some(b), Some(x), Some(y)) = (f.beta, &f.x, &f.y) {
            let bal = (0..n).map(|i| (z[i] - (1.0 - b) * x[i] - b * y[i]).abs()).fold(0.0, f64::max);
            if f.phase == "two-phase" {
                v.insert("material_balance_residual".into(), finite_json(bal));
                v.insert("sum_x".into(), finite_json(x.iter().sum()));
                v.insert("sum_y".into(), finite_json(y.iter().sum()));
            }
        }
        for i in 0..n {
            table[i].insert("k_value".into(), finite_json(k[i]));
            table[i].insert("x".into(), f.x.as_ref().map_or(Value::Null, |x| finite_json(x[i])));
            table[i].insert("y".into(), f.y.as_ref().map_or(Value::Null, |y| finite_json(y[i])));
        }
    }

    let mut notes: Vec<String> = vec![];
    if n != 2 {
        notes.push(format!("T-x-y and P-x-y curves are written for two components only; this mixture has {n}"));
    }
    if !sys.has_ranges() {
        notes.push("no Antoine validity range (T_min, T_max) was given for any component: extrapolation is not checked".into());
    }

    // --- components.csv and the table ---------------------------------------------------------
    let cols = ["z", "psat_kPa", "boiling_temperature_K", "relative_volatility", "k_value", "x", "y"];
    let mut s = String::from("component,z,psat_kPa,boiling_temperature_K,relative_volatility,k_value,x,y\n");
    let mut rows = Map::new();
    for i in 0..n {
        let name = &sys.comps[i].name;
        let _ = write!(s, "\"{}\"", name.replace('"', "'"));
        for c in cols {
            match table[i].get(c).and_then(Value::as_f64) {
                Some(x) => {
                    let _ = write!(s, ",{x:.9e}");
                }
                None => s.push(','),
            }
        }
        s.push('\n');
        rows.insert(name.clone(), Value::Object(table[i].clone()));
    }
    if std::fs::write(out("components.csv"), s).is_ok() {
        files.push("components.csv");
    }
    v.insert("components".into(), Value::Object(rows));
    v.insert("files".into(), json!(files));

    // Every warning is a temperature outside a given Antoine range; null when no range was given.
    v.insert("antoine_in_range".into(), if sys.has_ranges() { json!(warnings.is_empty()) } else { Value::Null });
    v.insert("warnings".into(), json!(warnings));
    v.insert("notes".into(), json!(notes));
    v.insert(
        "model".into(),
        json!("Raoult's law (ideal liquid, ideal vapour) with Antoine vapour pressures given as inputs; no activity coefficients, no azeotropes"),
    );
    done(Value::Object(v));
}
