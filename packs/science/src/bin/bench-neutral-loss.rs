#![forbid(unsafe_code)]

use bench_protocol::{Request, done, fail};
use bench_science::iupac::{element, parse_formula};
use serde_json::{Value, json};

/// The losses screened: (formula as printed, name). Masses are computed from the formula with the
/// NIST monoisotopic masses in `iupac` (0.1.2 carried 6-decimal masses; they differ from these by
/// at most 5.7e-7 Da, see check/expected.py).
const LOSSES: &[(&str, &str)] = &[
    ("CH4", "methane"),
    ("NH3", "ammonia"),
    ("H2O", "water"),
    ("HF", "hydrogen fluoride"),
    ("HCN", "hydrogen cyanide"),
    ("CO", "carbon monoxide"),
    ("C2H4", "ethylene"),
    ("CH2O", "formaldehyde"),
    ("CH3NH2", "methylamine"),
    ("CH3OH", "methanol"),
    ("H2S", "hydrogen sulfide"),
    ("HCl", "hydrogen chloride"),
    ("C2H2O", "ketene / acetyl"),
    ("C3H6", "propene"),
    ("CHNO", "isocyanic acid"),
    ("CO2", "carbon dioxide"),
    ("C2H4O", "acetaldehyde"),
    ("HCOOH", "formic acid"),
    ("C2H5OH", "ethanol"),
    ("CH3COOH", "acetic acid"),
    ("SO2", "sulfur dioxide"),
    ("SO3", "sulfate (SO3)"),
    ("HPO3", "metaphosphate"),
    ("H3PO4", "phosphoric acid"),
    ("C5H8O4", "pentose"),
    ("C6H10O4", "deoxyhexose"),
    ("C6H10O5", "hexose"),
    ("C6H8O6", "glucuronide"),
];

fn loss_mass(formula: &str) -> f64 {
    let counts = parse_formula(formula).expect("table formula parses");
    counts.iter().map(|(s, &n)| element(s).expect("table element").mono_mass * n as f64).sum()
}

fn main() {
    let req = Request::read();
    let precursor_mz = req
        .f64("precursor_mz")
        .unwrap_or_else(|| fail("missing required input 'precursor_mz'", Some("provide the singly charged precursor m/z")));
    if !(precursor_mz.is_finite() && precursor_mz > 0.0) {
        fail(&format!("precursor_mz must be above 0, got {precursor_mz}"), None);
    }
    let tol_da = match req.inputs.get("tol_da") {
        None | Some(Value::Null) => 0.01,
        Some(v) => match v.as_f64() {
            Some(t) if t.is_finite() && t > 0.0 => t,
            _ => fail(&format!("tol_da must be a number above 0, got {v}"), None),
        },
    };
    let arr = req
        .inputs
        .get("peaks")
        .and_then(Value::as_array)
        .unwrap_or_else(|| fail("missing required input 'peaks'", Some("provide [[mz, intensity], ...]")));

    // Every peak must be [m/z above 0, intensity 0 or more]. 0.1.2 skipped malformed peaks.
    let mut peaks = Vec::with_capacity(arr.len());
    for (idx, item) in arr.iter().enumerate() {
        let pair = item.as_array().filter(|p| p.len() == 2);
        let parsed = pair.and_then(|p| Some((p[0].as_f64()?, p[1].as_f64()?)));
        match parsed {
            Some((mz, i)) if mz.is_finite() && mz > 0.0 && i.is_finite() && i >= 0.0 => peaks.push((mz, i)),
            _ => fail(
                &format!("peak {idx} is {item}, not [m/z above 0, intensity 0 or more]"),
                Some("give peaks as [[mz, intensity], ...]"),
            ),
        }
    }

    let table: Vec<(&str, &str, f64)> = LOSSES.iter().map(|&(f, n)| (f, n, loss_mass(f))).collect();

    // Matches in peak order, then table order. For each: (peak index, table index, error in Da).
    let mut found: Vec<(usize, usize, f64)> = Vec::new();
    for (pi, &(mz, _)) in peaks.iter().enumerate() {
        let obs_loss = precursor_mz - mz;
        if obs_loss <= 0.5 {
            continue;
        }
        for (ti, &(_, _, m)) in table.iter().enumerate() {
            let err = obs_loss - m;
            if err.abs() <= tol_da {
                found.push((pi, ti, err));
            }
        }
    }

    // The top loss: on the most intense matching fragment; among the losses matching that
    // fragment, the closest in mass; still tied, the first (peak order, then table order).
    let mut top: Option<(usize, usize, f64)> = None;
    for &(pi, ti, err) in &found {
        let better = match top {
            None => true,
            Some((tp, _, te)) => peaks[pi].1 > peaks[tp].1 || (peaks[pi].1 == peaks[tp].1 && err.abs() < te.abs()),
        };
        if better {
            top = Some((pi, ti, err));
        }
    }
    let top_ambiguous = top.map(|(tp, _, _)| found.iter().filter(|m| m.0 == tp).count() > 1);

    let matches: Vec<Value> = found
        .iter()
        .map(|&(pi, ti, err)| {
            let (f, n, m) = table[ti];
            json!({
                "fragment_mz": peaks[pi].0,
                "intensity": peaks[pi].1,
                "observed_loss_Da": precursor_mz - peaks[pi].0,
                "formula": f,
                "name": n,
                "exact_loss_Da": m,
                "error_mDa": err * 1000.0,
            })
        })
        .collect();

    done(json!({
        "precursor_mz": precursor_mz,
        "match_count": matches.len(),
        "top_loss_formula": top.map(|(_, ti, _)| table[ti].0),
        "top_loss_ambiguous": top_ambiguous,
        "matches": matches,
    }));
}
