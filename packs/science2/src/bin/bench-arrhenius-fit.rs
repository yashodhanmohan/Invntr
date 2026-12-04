#![forbid(unsafe_code)]
//! Arrhenius and Eyring analysis of rate constants measured at several temperatures.
//!
//! Arrhenius: ln k = ln A - Ea/(R T), a straight line of ln k against 1/T.
//! Eyring:    ln(k/T) = ln(kappa kB/h) + dS/R - dH/(R T), a straight line of ln(k/T) against 1/T.
//! Both lines are unweighted least squares; standard errors come from the residuals with n - 2
//! degrees of freedom (none with two points). The prediction at another temperature, its standard
//! error, the shelf life for a reaction order and Q10 follow from the Arrhenius line.

use bench_protocol::{Request, done, fail, out};
use bench_science::finite_json;
use serde_json::{Value, json};
use std::fmt::Write as _;

/// CODATA 2018 / SI 2019, exact by definition.
const K_B: f64 = 1.380649e-23; // J/K
const H_PLANCK: f64 = 6.62607015e-34; // J s
const N_A: f64 = 6.02214076e23; // 1/mol

/// A least-squares line y = intercept + slope x, kept centred on the mean of x.
struct Line {
    n: usize,
    slope: f64,
    x_mean: f64,
    y_mean: f64,
    sxx: f64,
    /// Residual variance, n - 2 degrees of freedom; none with two points.
    s2: Option<f64>,
    /// None when y does not vary.
    r2: Option<f64>,
}

impl Line {
    fn fit(x: &[f64], y: &[f64]) -> Line {
        let n = x.len();
        let nf = n as f64;
        let x_mean = x.iter().sum::<f64>() / nf;
        let y_mean = y.iter().sum::<f64>() / nf;
        let (mut sxx, mut sxy, mut syy) = (0.0, 0.0, 0.0);
        for i in 0..n {
            let (dx, dy) = (x[i] - x_mean, y[i] - y_mean);
            sxx += dx * dx;
            sxy += dx * dy;
            syy += dy * dy;
        }
        let slope = sxy / sxx;
        let ss_res: f64 = (0..n)
            .map(|i| {
                let r = (y[i] - y_mean) - slope * (x[i] - x_mean);
                r * r
            })
            .sum();
        let s2 = if n > 2 { Some(ss_res / (nf - 2.0)) } else { None };
        let r2 = if syy > 0.0 { Some((1.0 - ss_res / syy).clamp(0.0, 1.0)) } else { None };
        Line { n, slope, x_mean, y_mean, sxx, s2, r2 }
    }
    fn at(&self, x: f64) -> f64 {
        self.y_mean + self.slope * (x - self.x_mean)
    }
    fn intercept(&self) -> f64 {
        self.at(0.0)
    }
    fn se_slope(&self) -> Option<f64> {
        self.s2.map(|s2| (s2 / self.sxx).sqrt())
    }
    /// Standard error of the line's value at x (the intercept is x = 0).
    fn se_at(&self, x: f64) -> Option<f64> {
        let d = x - self.x_mean;
        self.s2.map(|s2| (s2 * (1.0 / self.n as f64 + d * d / self.sxx)).sqrt())
    }
}

fn opt_json(x: Option<f64>) -> Value {
    x.map(finite_json).unwrap_or(Value::Null)
}

fn number_list(req: &Request, key: &str, what: &str) -> Vec<f64> {
    let Some(arr) = req.inputs.get(key).and_then(Value::as_array) else {
        fail(&format!("input '{key}' is missing or is not a list"), Some(&format!("write {key} as a list of numbers: {what}")))
    };
    let mut v = Vec::with_capacity(arr.len());
    for (i, x) in arr.iter().enumerate() {
        match x.as_f64() {
            Some(f) if f.is_finite() => v.push(f),
            _ => fail(&format!("item {} of '{key}' is not a number: {x}", i + 1), Some(&format!("every item of {key} must be a plain number: {what}"))),
        }
    }
    v
}

fn main() {
    let req = Request::read();
    let r_gas = N_A * K_B; // J/(mol K)

    let temps = number_list(&req, "temperatures_K", "absolute temperatures in kelvin, e.g. [298.15, 308.15, 318.15]");
    let ks = number_list(&req, "rate_constants", "one rate constant per temperature, e.g. [3.5e-5, 1.4e-4, 5.0e-4]");
    if temps.len() != ks.len() {
        fail(
            &format!("temperatures_K has {} items but rate_constants has {}", temps.len(), ks.len()),
            Some("give one rate constant for each temperature, in the same order"),
        );
    }
    let n = temps.len();
    if n < 2 {
        fail(&format!("{n} point given; a line needs at least two temperatures"), Some("give rate constants at two or more different temperatures"));
    }
    if n > 100_000 {
        fail(&format!("{n} points given; the limit is 100000"), Some("thin the data or average replicates"));
    }
    if let Some(i) = temps.iter().position(|&t| t <= 0.0) {
        fail(
            &format!("temperatures_K item {} is {} K; an absolute temperature is above zero", i + 1, temps[i]),
            Some("give temperatures in kelvin (add 273.15 to degrees Celsius)"),
        );
    }
    if let Some(i) = temps.iter().position(|&t| t > 1.0e5) {
        fail(
            &format!("temperatures_K item {} is {} K; the limit is 100000 K", i + 1, temps[i]),
            Some("give temperatures in kelvin; no rate constant is measured above 1e5 K"),
        );
    }
    if let Some(i) = ks.iter().position(|&k| k <= 0.0) {
        fail(
            &format!("rate_constants item {} is {}; a rate constant must be above zero to take its logarithm", i + 1, ks[i]),
            Some("leave out temperatures where no reaction was measured"),
        );
    }
    let t_lo = temps.iter().copied().fold(f64::INFINITY, f64::min);
    let t_hi = temps.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    if t_hi - t_lo <= 1e-9 * t_hi {
        fail(
            &format!("every temperature is {t_lo} K; the slope against 1/T cannot be found"),
            Some("give rate constants at two or more different temperatures"),
        );
    }

    let t_pred = req.f64("predict_temperature_K").unwrap_or(298.15);
    if !(t_pred > 0.0) || !t_pred.is_finite() {
        fail(&format!("predict_temperature_K is {t_pred}; it must be above zero"), Some("give the temperature in kelvin, e.g. 298.15"));
    }
    let frac = req.f64("shelf_fraction_remaining").unwrap_or(0.9);
    if !(frac > 0.0 && frac < 1.0) {
        fail(
            &format!("shelf_fraction_remaining is {frac}; it must lie between 0 and 1"),
            Some("write 0.9 for the time to lose 10 % (t90), 0.5 for the half-life"),
        );
    }
    let order = match req.inputs.get("reaction_order") {
        None | Some(Value::Null) => 1,
        Some(v) => match v.as_i64().or_else(|| v.as_f64().filter(|f| f.fract() == 0.0 && f.abs() < 1e6).map(|f| f as i64)) {
            Some(o) => o,
            None => fail(&format!("reaction_order is {v}; it must be a whole number"), Some("write 0, 1 or 2 without quotes")),
        },
    };
    if !(0..=2).contains(&order) {
        fail(&format!("reaction_order is {order}; only 0, 1 and 2 are handled"), Some("write 0, 1 or 2"));
    }
    let c0 = req.f64("initial_conc_mol_per_L").unwrap_or(1.0);
    if !(c0 > 0.0) || !c0.is_finite() {
        fail(&format!("initial_conc_mol_per_L is {c0}; it must be above zero"), Some("give the starting concentration in mol/L (it matters for orders 0 and 2)"));
    }
    let kappa = req.f64("transmission_coefficient").unwrap_or(1.0);
    if !(kappa > 0.0) || !kappa.is_finite() {
        fail(&format!("transmission_coefficient is {kappa}; it must be above zero"), Some("write 1 unless a transmission coefficient is known"));
    }
    let r2_min = req.f64("r2_min").unwrap_or(0.98);
    if !(0.0..=1.0).contains(&r2_min) {
        fail(&format!("r2_min is {r2_min}; R2 lies between 0 and 1"), Some("write 0.98, or 0 to accept any fit"));
    }

    // The two lines.
    let x: Vec<f64> = temps.iter().map(|t| 1.0 / t).collect();
    let ln_k: Vec<f64> = ks.iter().map(|k| k.ln()).collect();
    let ln_k_t: Vec<f64> = ks.iter().zip(&temps).map(|(k, t)| (k / t).ln()).collect();
    let arr = Line::fit(&x, &ln_k);
    let eyr = Line::fit(&x, &ln_k_t);

    // Arrhenius.
    let ea = -r_gas * arr.slope; // J/mol
    let ea_se = arr.se_slope().map(|s| r_gas * s);
    let ln_a = arr.intercept();
    let ln_a_se = arr.se_at(0.0);
    let residuals: Vec<f64> = (0..n).map(|i| ln_k[i] - arr.at(x[i])).collect();
    let max_res = residuals.iter().fold(0.0_f64, |m, r| m.max(r.abs()));

    // Eyring: slope = -dH/R, intercept = ln(kappa kB/h) + dS/R.
    let ln_freq = (kappa * K_B / H_PLANCK).ln();
    let dh = -r_gas * eyr.slope; // J/mol
    let dh_se = eyr.se_slope().map(|s| r_gas * s);
    let ds = r_gas * (eyr.intercept() - ln_freq); // J/(mol K)
    let ds_se = eyr.se_at(0.0).map(|s| r_gas * s);
    let xp = 1.0 / t_pred;
    let dg = -r_gas * t_pred * (eyr.at(xp) - ln_freq); // J/mol, equal to dH - T dS
    let dg_se = eyr.se_at(xp).map(|s| r_gas * t_pred * s);

    // Prediction from the Arrhenius line.
    let ln_k_pred = arr.at(xp);
    let k_pred = ln_k_pred.exp();
    let k_pred_rel_se = arr.se_at(xp);
    let q10 = (arr.slope * (1.0 / (t_pred + 10.0) - xp)).exp();
    let (shelf, half) = match order {
        0 => (c0 * (1.0 - frac) / k_pred, c0 / (2.0 * k_pred)),
        1 => (-frac.ln() / k_pred, std::f64::consts::LN_2 / k_pred),
        _ => ((1.0 / frac - 1.0) / (k_pred * c0), 1.0 / (k_pred * c0)),
    };
    let extrapolation = if t_pred < t_lo {
        t_lo - t_pred
    } else if t_pred > t_hi {
        t_pred - t_hi
    } else {
        0.0
    };

    // What a reader should know before trusting the numbers.
    let mut warnings: Vec<String> = vec![];
    let fit_ok = arr.r2.is_none_or(|r2| r2 >= r2_min);
    if let Some(r2) = arr.r2.filter(|r2| *r2 < r2_min) {
        warnings.push(format!("R2 of ln k against 1/T is {r2:.4}, below r2_min = {r2_min}: the Arrhenius plot is curved or scattered"));
    }
    if n == 2 {
        warnings.push("two points: the line passes through both, so there are no standard errors and no check that the plot is straight".into());
    }
    if extrapolation > 0.0 {
        warnings.push(format!(
            "predict_temperature_K = {t_pred} is {extrapolation:.2} K outside the measured range {t_lo} to {t_hi} K: the rate, shelf life and Q10 are extrapolated"
        ));
    }
    if t_hi - t_lo < 10.0 {
        warnings.push(format!("the measured range spans only {:.2} K: the slope, and with it Ea and dH, is weakly fixed", t_hi - t_lo));
    }
    if t_lo < 150.0 {
        warnings.push(format!(
            "the lowest temperature is {t_lo} K: if these are degrees Celsius, add 273.15; in Celsius every result here is wrong"
        ));
    }
    if ea <= 0.0 {
        warnings.push("the rate does not rise with temperature (Ea is zero or negative): not a simple activated step".into());
    }
    if order != 1 {
        warnings.push(format!(
            "reaction_order = {order}: the rate constant is not in 1/s, so A and k carry the concentration unit too, and the Eyring dS and dG assume a standard state of 1 mol/L"
        ));
    }
    if !ln_a.exp().is_finite() {
        warnings.push("the pre-exponential factor overflows a double: read ln_a instead".into());
    }

    // Files: the two linear plots, and the fitted rate over temperature.
    let mut csv = String::from("T_K,inv_T_per_K,k,ln_k,ln_k_fit,residual_ln_k,ln_k_over_T,ln_k_over_T_fit\n");
    for i in 0..n {
        let _ = writeln!(csv, "{},{},{},{},{},{},{},{}", temps[i], x[i], ks[i], ln_k[i], arr.at(x[i]), residuals[i], ln_k_t[i], eyr.at(x[i]));
    }
    if let Err(e) = std::fs::write(out("arrhenius_plot.csv"), csv) {
        fail(&format!("cannot write out/arrhenius_plot.csv: {e}"), None);
    }
    let (c_lo, c_hi) = (t_lo.min(t_pred), t_hi.max(t_pred + 10.0));
    let steps = 60;
    let mut curve = String::from("T_K,k_fit,half_life_s,shelf_life_s\n");
    for j in 0..=steps {
        let t = c_lo + (c_hi - c_lo) * j as f64 / steps as f64;
        let k = arr.at(1.0 / t).exp();
        let (s, h) = match order {
            0 => (c0 * (1.0 - frac) / k, c0 / (2.0 * k)),
            1 => (-frac.ln() / k, std::f64::consts::LN_2 / k),
            _ => ((1.0 / frac - 1.0) / (k * c0), 1.0 / (k * c0)),
        };
        let cell = |v: f64| if v.is_finite() { format!("{v}") } else { String::new() };
        let _ = writeln!(curve, "{},{},{},{}", t, cell(k), cell(h), cell(s));
    }
    if let Err(e) = std::fs::write(out("prediction_curve.csv"), curve) {
        fail(&format!("cannot write out/prediction_curve.csv: {e}"), None);
    }

    // The points against the line, for the table (the csv holds every point).
    let points: Vec<Value> = (0..n.min(200))
        .map(|i| {
            json!({
                "temperature_K": temps[i],
                "k_measured": ks[i],
                "k_fit": finite_json(arr.at(x[i]).exp()),
                "residual_ln_k": finite_json(residuals[i]),
                "within_2_sd": arr.s2.is_none_or(|s2| residuals[i].abs() <= 2.0 * s2.sqrt() + 1e-12),
            })
        })
        .collect();

    done(json!({
        "point_count": n,
        "degrees_of_freedom": n - 2,
        "lowest_temperature_K": t_lo,
        "highest_temperature_K": t_hi,
        "ea_kJ_per_mol": finite_json(ea / 1000.0),
        "ea_se_kJ_per_mol": opt_json(ea_se.map(|s| s / 1000.0)),
        "ln_a": finite_json(ln_a),
        "ln_a_se": opt_json(ln_a_se),
        "log10_a": finite_json(ln_a / std::f64::consts::LN_10),
        "prefactor_per_s": finite_json(ln_a.exp()),
        "r2": opt_json(arr.r2),
        "residual_sd_ln_k": opt_json(arr.s2.map(f64::sqrt)),
        "max_abs_residual_ln_k": finite_json(max_res),
        "dh_kJ_per_mol": finite_json(dh / 1000.0),
        "dh_se_kJ_per_mol": opt_json(dh_se.map(|s| s / 1000.0)),
        "ds_J_per_molK": finite_json(ds),
        "ds_se_J_per_molK": opt_json(ds_se),
        "dg_kJ_per_mol": finite_json(dg / 1000.0),
        "dg_se_kJ_per_mol": opt_json(dg_se.map(|s| s / 1000.0)),
        "eyring_r2": opt_json(eyr.r2),
        "predict_temperature_K": t_pred,
        "k_pred_per_s": finite_json(k_pred),
        "k_pred_rel_se": opt_json(k_pred_rel_se),
        "half_life_s": finite_json(half),
        "shelf_life_s": finite_json(shelf),
        "q10": finite_json(q10),
        "extrapolation_K": extrapolation,
        "fit_ok": fit_ok,
        "warnings": warnings,
        "points": points,
    }));
}
