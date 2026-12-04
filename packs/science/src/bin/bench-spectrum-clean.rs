#![forbid(unsafe_code)]

use bench_protocol::{Request, done, fail, out};
use serde_json::{Value, json};

fn parse_peaks(v: &Value) -> Result<Vec<(f64, f64)>, String> {
    let arr = v.as_array().ok_or("peaks must be an array of [mz, intensity] pairs")?;
    let mut peaks = Vec::with_capacity(arr.len());
    for (idx, item) in arr.iter().enumerate() {
        let pair = item.as_array().ok_or_else(|| format!("peak {idx} must be [mz, intensity]"))?;
        if pair.len() != 2 {
            return Err(format!("peak {idx} must have exactly 2 numbers"));
        }
        let mz = pair[0].as_f64().ok_or_else(|| format!("peak {idx} m/z is not a number"))?;
        let inten = pair[1].as_f64().ok_or_else(|| format!("peak {idx} intensity is not a number"))?;
        if !mz.is_finite() || !inten.is_finite() || mz <= 0.0 || inten < 0.0 {
            return Err(format!("peak {idx} has invalid m/z or intensity"));
        }
        if inten > 0.0 {
            peaks.push((mz, inten));
        }
    }
    Ok(peaks)
}

fn main() {
    let req = Request::read();
    let raw_val = req.inputs.get("peaks").unwrap_or_else(|| {
        fail("missing required input 'peaks'", Some("pass peaks as [[mz, intensity], ...]"))
    });
    let mut peaks = parse_peaks(raw_val).unwrap_or_else(|e| fail(&e, None));
    let input_count = peaks.len();

    let min_mz = req.f64("min_mz").unwrap_or(0.0);
    let max_mz = req.f64("max_mz").unwrap_or(1e9);
    let min_rel = req.f64("min_rel_intensity").unwrap_or(0.01);
    let merge_tol = req.f64("merge_tol_da").unwrap_or(0.01);
    let max_peaks = req.inputs.get("max_peaks").and_then(Value::as_u64).unwrap_or(200) as usize;
    let prec_mz = req.f64("precursor_mz");
    let prec_win = req.f64("precursor_window_da").unwrap_or(1.5);

    // 1. m/z window & optional precursor removal
    peaks.retain(|&(mz, _)| {
        let in_win = mz >= min_mz && mz <= max_mz;
        let near_prec = prec_mz.map(|p| (mz - p).abs() <= prec_win).unwrap_or(false);
        in_win && !near_prec
    });

    // 2. Sort by m/z and merge centroids within merge_tol
    peaks.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut merged: Vec<(f64, f64)> = Vec::new();
    for (mz, inten) in peaks {
        if let Some(last) = merged.last_mut() {
            if (mz - last.0).abs() <= merge_tol {
                let sum = last.1 + inten;
                last.0 = (last.0 * last.1 + mz * inten) / sum;
                last.1 = sum;
                continue;
            }
        }
        merged.push((mz, inten));
    }

    // 3. Noise threshold relative to base peak
    let base_inten = merged.iter().map(|p| p.1).fold(0.0_f64, f64::max);
    if base_inten > 0.0 {
        let cutoff = base_inten * min_rel;
        merged.retain(|&(_, i)| i >= cutoff);
    }

    // 4. Keep top-N by intensity, then sort by m/z
    if merged.len() > max_peaks {
        merged.sort_by(|a, b| b.1.total_cmp(&a.1));
        merged.truncate(max_peaks);
        merged.sort_by(|a, b| a.0.total_cmp(&b.0));
    }

    let base_peak = merged.iter().max_by(|a, b| a.1.total_cmp(&b.1)).copied();
    let total_intensity: f64 = merged.iter().map(|p| p.1).sum();
    let norm_scale = base_peak.map(|p| if p.1 > 0.0 { 100.0 / p.1 } else { 1.0 }).unwrap_or(1.0);

    let mut tsv = String::from("mz\tintensity\trel_intensity_pct\n");
    let mut out_peaks = Vec::with_capacity(merged.len());
    for &(mz, inten) in &merged {
        let rel = inten * norm_scale;
        tsv.push_str(&format!("{mz:.6}\t{inten:.6}\t{rel:.4}\n"));
        out_peaks.push(json!([mz, rel]));
    }
    let _ = std::fs::write(out("cleaned_spectrum.tsv"), tsv);

    done(json!({
        "input_peak_count": input_count,
        "peak_count": merged.len(),
        "removed_count": input_count.saturating_sub(merged.len()),
        "base_peak_mz": base_peak.map(|p| p.0),
        "total_intensity": total_intensity,
        "peaks": out_peaks,
    }));
}
