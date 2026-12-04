#![forbid(unsafe_code)]

use bench_protocol::{Request, done, fail};
use bench_science::iupac::{element, format_hill, formula_masses, parse_formula, rdbe};
use serde_json::{Value, json};
use std::collections::BTreeMap;

fn convolve_poly(a: &[f64], b: &[f64], max_k: usize) -> Vec<f64> {
    let len = (a.len() + b.len() - 1).min(max_k + 1);
    let mut out = vec![0.0; len];
    for (i, &va) in a.iter().enumerate() {
        if va == 0.0 {
            continue;
        }
        for (j, &vb) in b.iter().enumerate() {
            if i + j < len {
                out[i + j] += va * vb;
            }
        }
    }
    out
}

fn poly_pow(base: &[f64], mut exp: usize, max_k: usize) -> Vec<f64> {
    let mut res = vec![1.0];
    let mut b = base.to_vec();
    while exp > 0 {
        if exp & 1 == 1 {
            res = convolve_poly(&res, &b, max_k);
        }
        exp >>= 1;
        if exp > 0 {
            b = convolve_poly(&b, &b, max_k);
        }
    }
    res
}

fn isotope_envelope(counts: &BTreeMap<String, usize>, max_k: usize) -> Vec<f64> {
    let mut dist = vec![1.0];
    for (sym, &n) in counts {
        let el = element(sym).unwrap();
        let max_off = el.isotopes.iter().map(|&(o, _, _)| o).max().unwrap_or(0);
        let mut poly = vec![0.0; max_off + 1];
        for &(off, _, abund) in el.isotopes {
            poly[off] += abund;
        }
        let p = poly_pow(&poly, n, max_k);
        dist = convolve_poly(&dist, &p, max_k);
    }
    dist
}

fn main() {
    let req = Request::read();
    let max_peaks = req.inputs.get("max_isotopes").and_then(Value::as_u64).unwrap_or(5) as usize;

    if let Some(f) = req.str("formula") {
        let counts = parse_formula(f).unwrap_or_else(|e| fail(&e, Some("use Hill formula like C9H8O4")));
        let hill = format_hill(&counts);
        let (mono, avg) = formula_masses(&counts).unwrap_or_else(|e| fail(&e, None));
        let r = rdbe(&counts);
        let n_count = *counts.get("N").unwrap_or(&0);
        let nitrogen_rule_even = (n_count % 2) == 0;
        let dist = isotope_envelope(&counts, max_peaks);
        let max_p = dist.iter().copied().fold(0.0_f64, f64::max);
        let rel: Vec<f64> = dist.iter().map(|&p| if max_p > 0.0 { p / max_p * 100.0 } else { 0.0 }).collect();
        let peaks: Vec<Value> = dist
            .iter()
            .enumerate()
            .map(|(k, &prob)| {
                json!({
                    "offset": k,
                    "approx_mass_Da": mono + k as f64 * 1.003355,
                    "probability": prob,
                    "rel_intensity_pct": rel[k],
                })
            })
            .collect();

        done(json!({
            "formula": hill,
            "exact_mass_Da": mono,
            "avg_mass_Da": avg,
            "rdbe": r,
            "nitrogen_rule_even_nominal": nitrogen_rule_even,
            "m0_rel_pct": rel.first().copied().unwrap_or(0.0),
            "m1_rel_pct": rel.get(1).copied().unwrap_or(0.0),
            "m2_rel_pct": rel.get(2).copied().unwrap_or(0.0),
            "isotopes": peaks,
        }));
    } else if let Some(target) = req.f64("target_mass") {
        let tol_ppm = req.f64("tol_ppm").unwrap_or(10.0);
        let tol_da = target * tol_ppm * 1e-6;
        let mc = 12.0_f64;
        let mh = 1.00782503223_f64;
        let mn = 14.00307400443_f64;
        let mo = 15.99491461957_f64;
        let max_c = ((target + tol_da) / mc).floor() as usize;
        let mut hits = Vec::new();
        for c in 1..=max_c.min(40) {
            let rem_c = target + tol_da - c as f64 * mc;
            let max_o = (rem_c / mo).floor() as usize;
            for o in 0..=max_o.min(12) {
                let rem_o = rem_c - o as f64 * mo;
                let max_n = (rem_o / mn).floor() as usize;
                for n in 0..=max_n.min(8) {
                    let rem = target - (c as f64 * mc + o as f64 * mo + n as f64 * mn);
                    if rem < -tol_da {
                        continue;
                    }
                    let h = (rem / mh).round();
                    if h < 0.0 {
                        continue;
                    }
                    let hu = h as usize;
                    let m = c as f64 * mc + hu as f64 * mh + n as f64 * mn + o as f64 * mo;
                    let err_da = m - target;
                    if err_da.abs() <= tol_da {
                        let mut counts = BTreeMap::new();
                        counts.insert("C".into(), c);
                        if hu > 0 { counts.insert("H".into(), hu); }
                        if n > 0 { counts.insert("N".into(), n); }
                        if o > 0 { counts.insert("O".into(), o); }
                        let r = rdbe(&counts);
                        if r >= -0.5 && (r * 2.0).round() as i64 % 2 == 0 {
                            hits.push(json!({
                                "formula": format_hill(&counts),
                                "exact_mass_Da": m,
                                "ppm_error": err_da / target * 1e6,
                                "rdbe": r,
                            }));
                        }
                    }
                }
            }
        }
        hits.sort_by(|a, b| {
            a["ppm_error"].as_f64().unwrap_or(0.0).abs().total_cmp(&b["ppm_error"].as_f64().unwrap_or(0.0).abs())
        });
        hits.truncate(20);
        done(json!({
            "target_mass_Da": target,
            "candidate_count": hits.len(),
            "top_formula": hits.first().and_then(|h| h["formula"].as_str()),
            "candidates": hits,
        }));
    } else {
        fail("provide either 'formula' or 'target_mass'", Some("e.g. formula=\"C9H8O4\" or target_mass=180.042259"));
    }
}
