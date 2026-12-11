#![forbid(unsafe_code)]

use bench_protocol::{Request, done, fail};
use serde_json::{Value, json};

/// The state fractions and their base-10 logarithms. State k has lost k protons; its weight
/// relative to the fully protonated state is 10^(k pH - pKa_1 - ... - pKa_k). The fractions are
/// the weights over their sum, as in 0.1.2; the logarithms are worked from the exponents, so a
/// fraction too small for a float (below 1e-308) still has an exact logarithm.
fn fractions(pkas: &[f64], ph: f64) -> (Vec<f64>, Vec<f64>) {
    let mut log_terms = Vec::with_capacity(pkas.len() + 1);
    log_terms.push(0.0_f64);
    let mut cum_pka = 0.0;
    for (k, &pka) in pkas.iter().enumerate() {
        cum_pka += pka;
        log_terms.push((k + 1) as f64 * ph - cum_pka);
    }
    let max_lt = log_terms.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let weights: Vec<f64> = log_terms.iter().map(|&lt| 10_f64.powf(lt - max_lt)).collect();
    let sum_w: f64 = weights.iter().sum();
    let log_sum = sum_w.log10();
    let frac = weights.into_iter().map(|w| w / sum_w).collect();
    let logf = log_terms.iter().map(|&lt| (lt - max_lt) - log_sum).collect();
    (frac, logf)
}

fn main() {
    let req = Request::read();
    let pkas: Vec<f64> = req
        .inputs
        .get("pkas")
        .and_then(Value::as_array)
        .unwrap_or_else(|| fail("missing required array 'pkas'", Some("e.g. pkas=[4.76] or [2.34, 9.60]")))
        .iter()
        .map(|v| v.as_f64().filter(|x| x.is_finite()).unwrap_or_else(|| fail(&format!("pkas holds {v}, not a number"), None)))
        .collect();
    if pkas.is_empty() {
        fail("pkas must contain at least one pKa value", None);
    }
    // The k-th value is the constant for losing the k-th proton. 0.1.2 sorted the list without
    // saying so; a list out of order is now refused, so the model is always the one asked for.
    if let Some(i) = (1..pkas.len()).find(|&i| pkas[i] < pkas[i - 1]) {
        fail(
            &format!("pkas must be in rising order (pKa1 first), but {} comes after {}", pkas[i], pkas[i - 1]),
            Some("give the stepwise macroscopic pKa values from the most acidic up, e.g. glycine [2.34, 9.60]"),
        );
    }

    let max_charge = match req.inputs.get("max_charge") {
        None | Some(Value::Null) => 0,
        Some(v) => match v.as_i64() {
            Some(q) if q.abs() <= 1000 => q as i32,
            _ => fail(&format!("max_charge must be a whole number from -1000 to 1000, got {v}"), None),
        },
    };
    let ph = match req.inputs.get("ph") {
        None | Some(Value::Null) => 7.4,
        Some(v) => v.as_f64().filter(|x| x.is_finite()).unwrap_or_else(|| fail(&format!("ph must be a number, got {v}"), None)),
    };
    let logp = match req.inputs.get("logp") {
        None | Some(Value::Null) => None,
        Some(v) => Some(v.as_f64().filter(|x| x.is_finite()).unwrap_or_else(|| fail(&format!("logp must be a number, got {v}"), None))),
    };

    let (frac, logf) = fractions(&pkas, ph);
    let mut net_charge = 0.0;
    let mut mean_k = 0.0;
    let mut mean_k2 = 0.0;
    let mut dominant_idx = 0usize;
    let mut max_f = -1.0;
    let mut warnings: Vec<String> = Vec::new();

    let mut species = Vec::new();
    for (k, &f) in frac.iter().enumerate() {
        let q = max_charge - k as i32;
        net_charge += f * q as f64;
        mean_k += f * k as f64;
        mean_k2 += f * (k as f64).powi(2);
        // Ties go to the more protonated state (the first in the list).
        if f > max_f {
            max_f = f;
            dominant_idx = k;
        }
        species.push(json!({
            "deprotonations": k,
            "charge": q,
            "fraction": f,
            "percent": f * 100.0,
        }));
    }
    // The uncharged state, if there is one: k = max_charge, which exists when 0 <= max_charge <= n.
    let neutral_idx = (max_charge >= 0 && (max_charge as usize) < frac.len()).then_some(max_charge as usize);
    let neutral_frac = neutral_idx.map(|k| frac[k]).unwrap_or(0.0);
    if neutral_idx.is_none() {
        warnings.push(format!(
            "no state is uncharged: the charges run from {} to {}, so the uncharged fraction is 0 and there is no logD",
            max_charge,
            max_charge - pkas.len() as i32
        ));
    }
    // Molar buffer capacity of the compound alone, beta / C_tot = ln(10) * Var(k).
    let var_k = (mean_k2 - mean_k * mean_k).max(0.0);
    let buffer_capacity = std::f64::consts::LN_10 * var_k;
    let logd = match (logp, neutral_idx) {
        (Some(lp), Some(k)) => Some(lp + logf[k]),
        _ => None,
    };

    done(json!({
        "ph": ph,
        "net_charge": net_charge,
        "dominant_charge": max_charge - dominant_idx as i32,
        "neutral_fraction": neutral_frac,
        "buffer_capacity": buffer_capacity,
        "logd": logd,
        "species": species,
        "warnings": warnings,
    }));
}
