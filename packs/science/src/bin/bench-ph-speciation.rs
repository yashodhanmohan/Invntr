#![forbid(unsafe_code)]

use bench_protocol::{Request, done, fail};
use serde_json::{Value, json};

fn alphas(pkas: &[f64], ph: f64) -> Vec<f64> {
    // Terms relative to fully protonated species H_n A:
    // term_0 = 1, term_k = 10^(k*pH - sum_{j=0..k} pKa_j)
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
    weights.into_iter().map(|w| w / sum_w).collect()
}

fn main() {
    let req = Request::read();
    let mut pkas: Vec<f64> = req
        .inputs
        .get("pkas")
        .and_then(Value::as_array)
        .unwrap_or_else(|| fail("missing required array 'pkas'", Some("e.g. pkas=[4.76] or [2.34, 9.60]")))
        .iter()
        .map(|v| v.as_f64().unwrap_or_else(|| fail("non-number in pkas", None)))
        .collect();
    if pkas.is_empty() {
        fail("pkas must contain at least one pKa value", None);
    }
    pkas.sort_by(|a, b| a.total_cmp(b));

    let max_charge = req.inputs.get("max_charge").and_then(Value::as_i64).unwrap_or(0) as i32;
    let ph = req.f64("ph").unwrap_or(7.4);
    let logp = req.f64("logp");

    let frac = alphas(&pkas, ph);
    let mut net_charge = 0.0;
    let mut neutral_frac = 0.0;
    let mut mean_k = 0.0;
    let mut mean_k2 = 0.0;
    let mut dominant_idx = 0usize;
    let mut max_f = -1.0;

    let mut species = Vec::new();
    for (k, &f) in frac.iter().enumerate() {
        let q = max_charge - k as i32;
        net_charge += f * q as f64;
        if q == 0 {
            neutral_frac += f;
        }
        mean_k += f * k as f64;
        mean_k2 += f * (k as f64).powi(2);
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
    // Exact molar buffer capacity beta / C_tot = ln(10) * Var(k)
    let var_k = (mean_k2 - mean_k * mean_k).max(0.0);
    let buffer_capacity = std::f64::consts::LN_10 * var_k;
    let logd = logp.map(|lp| {
        if neutral_frac > 1e-30 {
            lp + neutral_frac.log10()
        } else {
            lp - 30.0
        }
    });

    done(json!({
        "ph": ph,
        "net_charge": net_charge,
        "dominant_charge": max_charge - dominant_idx as i32,
        "neutral_fraction": neutral_frac,
        "buffer_capacity": buffer_capacity,
        "logd": logd,
        "species": species,
    }));
}
