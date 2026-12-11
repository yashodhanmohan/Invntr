#![forbid(unsafe_code)]

use bench_protocol::{Request, done, fail};
use bench_science::smiles::MolGraph;
use serde_json::{Value, json};

fn tanimoto_dice(a: &[bool], b: &[bool]) -> (f64, f64) {
    let mut inter = 0usize;
    let mut ca = 0usize;
    let mut cb = 0usize;
    for (&x, &y) in a.iter().zip(b.iter()) {
        if x { ca += 1; }
        if y { cb += 1; }
        if x && y { inter += 1; }
    }
    let union = ca + cb - inter;
    let tan = if union > 0 { inter as f64 / union as f64 } else { 1.0 };
    let dice = if ca + cb > 0 { 2.0 * inter as f64 / (ca + cb) as f64 } else { 1.0 };
    (tan, dice)
}

fn main() {
    let req = Request::read();
    let mols_arr = req
        .inputs
        .get("molecules")
        .and_then(Value::as_array)
        .unwrap_or_else(|| fail("missing required array 'molecules'", Some("pass [{\"name\": ..., \"smiles\": ..., \"activity\": ...}, ...]")));
    if mols_arr.len() < 2 {
        fail("provide at least 2 molecules to compare", None);
    }
    // A whole number from `lo` to `hi`, or the default when left out. 0.1.2 silently used the
    // default for anything else (radius -1 became 2) and divided by zero for n_bits 0.
    let whole = |key: &str, default: u64, lo: u64, hi: u64| -> usize {
        match req.inputs.get(key) {
            None | Some(Value::Null) => default as usize,
            Some(v) => match v.as_u64() {
                Some(x) if (lo..=hi).contains(&x) => x as usize,
                _ => fail(&format!("'{key}' must be a whole number from {lo} to {hi}, got {v}"), None),
            },
        }
    };
    let radius = whole("radius", 2, 0, 10);
    let n_bits = whole("n_bits", 1024, 1, 1 << 20);
    let number = |key: &str, default: f64, lo: f64, hi: f64| -> f64 {
        match req.inputs.get(key) {
            None | Some(Value::Null) => default,
            Some(v) => match v.as_f64() {
                Some(x) if x.is_finite() && x >= lo && x <= hi => x,
                _ => fail(&format!("'{key}' must be a number from {lo} to {hi}, got {v}"), None),
            },
        }
    };
    let cliff_sim = number("cliff_sim_threshold", 0.5, 0.0, 1.0);
    let cliff_delta = number("cliff_delta_threshold", 1.0, 0.0, f64::MAX);

    let mut names = Vec::new();
    let mut fps = Vec::new();
    let mut acts: Vec<Option<f64>> = Vec::new();
    for (idx, item) in mols_arr.iter().enumerate() {
        let name = item.get("name").and_then(Value::as_str).map(String::from).unwrap_or_else(|| format!("mol_{idx}"));
        let smi = item.get("smiles").and_then(Value::as_str).unwrap_or_else(|| fail(&format!("molecule {idx} missing 'smiles'"), None));
        let g = MolGraph::parse_smiles(smi).unwrap_or_else(|e| fail(&format!("molecule '{name}' SMILES error: {e}"), None));
        fps.push(g.circular_fp(radius, n_bits));
        // An activity is a number or left out; 0.1.2 ignored a string such as "5" without notice.
        acts.push(match item.get("activity") {
            None | Some(Value::Null) => None,
            Some(v) => Some(v.as_f64().filter(|x| x.is_finite()).unwrap_or_else(|| {
                fail(&format!("molecule '{name}' has activity {v}, not a number"), Some("give activity as a number, or leave it out"))
            })),
        });
        names.push(name);
    }

    let n = fps.len();
    let mut pairs = Vec::new();
    let mut cliffs = Vec::new();
    let mut sum_tan = 0.0;
    let mut max_tan = 0.0_f64;
    let mut min_tan = 1.0_f64;
    let mut pair_count = 0usize;

    for i in 0..n {
        for j in (i + 1)..n {
            let (tan, dice) = tanimoto_dice(&fps[i], &fps[j]);
            sum_tan += tan;
            max_tan = max_tan.max(tan);
            min_tan = min_tan.min(tan);
            pair_count += 1;
            let delta = match (acts[i], acts[j]) {
                (Some(a), Some(b)) => Some((a - b).abs()),
                _ => None,
            };
            // SALI = |delta| / (1 - T); at T = 1 it has no value (0.1.2 divided by 1e-6 instead).
            let sali = delta.and_then(|d| (tan < 1.0).then(|| d / (1.0 - tan)));
            let is_cliff = delta.map(|d| tan >= cliff_sim && d >= cliff_delta).unwrap_or(false);
            if is_cliff {
                cliffs.push(json!({
                    "a": names[i],
                    "b": names[j],
                    "tanimoto": tan,
                    "delta_activity": delta,
                    "sali": sali,
                }));
            }
            if pairs.len() < 200 {
                pairs.push(json!({
                    "a": names[i],
                    "b": names[j],
                    "tanimoto": tan,
                    "dice": dice,
                    "delta_activity": delta,
                    "activity_cliff": is_cliff,
                }));
            }
        }
    }

    done(json!({
        "molecule_count": n,
        "pair_count": pair_count,
        "pairs_listed": pairs.len(),
        "mean_tanimoto": if pair_count > 0 { sum_tan / pair_count as f64 } else { 0.0 },
        "max_tanimoto": max_tan,
        "min_tanimoto": min_tan,
        "activity_cliff_count": cliffs.len(),
        "activity_cliffs": cliffs,
        "pairs": pairs,
    }));
}
