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
    let radius = req.inputs.get("radius").and_then(Value::as_u64).unwrap_or(2) as usize;
    let n_bits = req.inputs.get("n_bits").and_then(Value::as_u64).unwrap_or(1024) as usize;
    let cliff_sim = req.f64("cliff_sim_threshold").unwrap_or(0.5);
    let cliff_delta = req.f64("cliff_delta_threshold").unwrap_or(1.0);

    let mut names = Vec::new();
    let mut fps = Vec::new();
    let mut acts: Vec<Option<f64>> = Vec::new();
    for (idx, item) in mols_arr.iter().enumerate() {
        let name = item.get("name").and_then(Value::as_str).map(String::from).unwrap_or_else(|| format!("mol_{idx}"));
        let smi = item.get("smiles").and_then(Value::as_str).unwrap_or_else(|| fail(&format!("molecule {idx} missing 'smiles'"), None));
        let g = MolGraph::parse_smiles(smi).unwrap_or_else(|e| fail(&format!("molecule '{name}' SMILES error: {e}"), None));
        fps.push(g.circular_fp(radius, n_bits));
        names.push(name);
        acts.push(item.get("activity").and_then(Value::as_f64));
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
            let sali = delta.map(|d| d / (1.0 - tan).max(1e-6));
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
        "mean_tanimoto": if pair_count > 0 { sum_tan / pair_count as f64 } else { 0.0 },
        "max_tanimoto": max_tan,
        "min_tanimoto": min_tan,
        "activity_cliff_count": cliffs.len(),
        "activity_cliffs": cliffs,
        "pairs": pairs,
    }));
}
