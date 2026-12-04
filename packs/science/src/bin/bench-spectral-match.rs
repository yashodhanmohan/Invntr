#![forbid(unsafe_code)]

use bench_protocol::{Request, done, fail};
use serde_json::{Value, json};

fn parse_peaks(v: &Value, name: &str) -> Vec<(f64, f64)> {
    let arr = v
        .as_array()
        .unwrap_or_else(|| fail(&format!("'{name}' must be [[mz, intensity], ...]"), None));
    let mut out = Vec::new();
    for item in arr {
        if let Some(p) = item.as_array() {
            if p.len() == 2 {
                if let (Some(mz), Some(i)) = (p[0].as_f64(), p[1].as_f64()) {
                    if mz.is_finite() && i.is_finite() && i > 0.0 {
                        out.push((mz, i));
                    }
                }
            }
        }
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
    let tol_da = req.f64("tol_da").unwrap_or(0.01);

    let (cos, matched, inten_cov) = greedy_cosine(&q, &r, tol_da, None);
    let peak_cov = if q.is_empty() { 0.0 } else { matched as f64 / q.len() as f64 };

    let shift = match (req.f64("query_precursor_mz"), req.f64("ref_precursor_mz")) {
        (Some(qp), Some(rp)) => Some(qp - rp),
        _ => None,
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
    }));
}
