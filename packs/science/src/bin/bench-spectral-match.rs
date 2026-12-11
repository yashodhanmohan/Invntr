#![forbid(unsafe_code)]

use bench_protocol::{Request, done, fail};
use serde_json::{Value, json};

/// Every peak must be [m/z above 0, intensity 0 or more]; 0.1.2 skipped any other peak without
/// saying so. Zero-intensity peaks add nothing to a cosine and are left out. A list with no peak
/// above zero has no cosine and is refused.
fn parse_peaks(v: &Value, name: &str) -> Vec<(f64, f64)> {
    let arr = v
        .as_array()
        .unwrap_or_else(|| fail(&format!("'{name}' must be [[mz, intensity], ...]"), None));
    let mut out = Vec::new();
    for (idx, item) in arr.iter().enumerate() {
        let parsed = item.as_array().filter(|p| p.len() == 2).and_then(|p| Some((p[0].as_f64()?, p[1].as_f64()?)));
        match parsed {
            Some((mz, i)) if mz.is_finite() && mz > 0.0 && i.is_finite() && i >= 0.0 => {
                if i > 0.0 {
                    out.push((mz, i));
                }
            }
            _ => fail(
                &format!("{name} peak {idx} is {item}, not [m/z above 0, intensity 0 or more]"),
                Some("give peaks as [[mz, intensity], ...]"),
            ),
        }
    }
    if out.is_empty() {
        fail(
            &format!("'{name}' has no peak with intensity above 0, so there is no cosine to compute"),
            Some("give at least one peak with a positive intensity"),
        );
    }
    out
}

fn greedy_cosine(q: &[(f64, f64)], r: &[(f64, f64)], tol_da: f64, shift: Option<f64>) -> (f64, usize, f64) {
    let q_norm = q.iter().map(|p| p.1 * p.1).sum::<f64>().sqrt();
    let r_norm = r.iter().map(|p| p.1 * p.1).sum::<f64>().sqrt();
    if q_norm == 0.0 || r_norm == 0.0 {
        return (0.0, 0, 0.0);
    }
    let mut pairs: Vec<(f64, usize, usize)> = Vec::new();
    for (i, &(qmz, qi)) in q.iter().enumerate() {
        for (j, &(rmz, ri)) in r.iter().enumerate() {
            let direct = (qmz - rmz).abs() <= tol_da;
            let shifted = shift.map(|dm| ((qmz - rmz) - dm).abs() <= tol_da).unwrap_or(false);
            if direct || shifted {
                pairs.push((qi * ri, i, j));
            }
        }
    }
    pairs.sort_by(|a, b| b.0.total_cmp(&a.0));
    let mut used_q = vec![false; q.len()];
    let mut used_r = vec![false; r.len()];
    let mut dot = 0.0;
    let mut matched = 0usize;
    let mut q_explained_i = 0.0;
    for (prod, i, j) in pairs {
        if !used_q[i] && !used_r[j] {
            used_q[i] = true;
            used_r[j] = true;
            dot += prod;
            matched += 1;
            q_explained_i += q[i].1;
        }
    }
    let q_total_i: f64 = q.iter().map(|p| p.1).sum();
    let inten_cov = if q_total_i > 0.0 { q_explained_i / q_total_i } else { 0.0 };
    ((dot / (q_norm * r_norm)).clamp(0.0, 1.0), matched, inten_cov)
}

fn main() {
    let req = Request::read();
    let q = parse_peaks(
        req.inputs.get("query_peaks").unwrap_or_else(|| fail("missing query_peaks", None)),
        "query_peaks",
    );
    let r = parse_peaks(
        req.inputs.get("ref_peaks").unwrap_or_else(|| fail("missing ref_peaks", None)),
        "ref_peaks",
    );
    let tol_da = match req.inputs.get("tol_da") {
        None | Some(Value::Null) => 0.01,
        Some(v) => match v.as_f64() {
            Some(t) if t.is_finite() && t >= 0.0 => t,
            _ => fail(&format!("tol_da must be a number, 0 or more, got {v}"), None),
        },
    };
    let precursor = |key: &str| match req.inputs.get(key) {
        None | Some(Value::Null) => None,
        Some(v) => match v.as_f64() {
            Some(x) if x.is_finite() && x > 0.0 => Some(x),
            _ => fail(&format!("{key} must be a number above 0, got {v}"), None),
        },
    };

    let (cos, matched, inten_cov) = greedy_cosine(&q, &r, tol_da, None);
    let peak_cov = matched as f64 / q.len() as f64;

    // Both precursors or neither: with one, the shift is unknown. 0.1.2 then silently reported the
    // plain cosine as the modified one.
    let shift = match (precursor("query_precursor_mz"), precursor("ref_precursor_mz")) {
        (Some(qp), Some(rp)) => Some(qp - rp),
        (None, None) => None,
        _ => fail(
            "give both query_precursor_mz and ref_precursor_mz, or neither",
            Some("the modified cosine needs the difference of the two precursor m/z"),
        ),
    };
    let (mod_cos, mod_matched, mod_inten_cov) = if let Some(dm) = shift {
        greedy_cosine(&q, &r, tol_da, Some(dm))
    } else {
        (cos, matched, inten_cov)
    };

    done(json!({
        "cosine_similarity": cos,
        "modified_cosine": mod_cos,
        "matched_peaks": matched,
        "modified_matched_peaks": mod_matched,
        "peak_coverage": peak_cov,
        "intensity_coverage": inten_cov,
        "modified_intensity_coverage": mod_inten_cov,
        "precursor_shift_Da": shift,
        "query_peak_count": q.len(),
        "ref_peak_count": r.len(),
    }));
}
