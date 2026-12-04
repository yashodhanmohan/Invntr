#![forbid(unsafe_code)]

use bench_protocol::{Request, done, fail, out};
use bench_scene::{Legend, Mesh, Rgb, Scene, cylinder, sphere};
use bench_science::pdb::{ca_atoms, parse_structure};
use bench_science::read_text_or_file;
use serde_json::json;

fn alphafold_color(plddt: f64) -> Rgb {
    if plddt >= 90.0 {
        [0, 83, 214] // Very high (dark blue)
    } else if plddt >= 70.0 {
        [101, 203, 243] // Confident (light blue)
    } else if plddt >= 50.0 {
        [255, 219, 19] // Low (yellow)
    } else {
        [255, 125, 69] // Very low / disordered (orange)
    }
}

fn spans<F: Fn(f64) -> bool>(res: &[(i32, f64)], pred: F) -> Vec<(i32, i32, usize)> {
    let mut out = Vec::new();
    let mut start: Option<i32> = None;
    let mut prev: i32 = 0;
    let mut count = 0usize;
    for &(r, v) in res {
        if pred(v) {
            if start.is_none() {
                start = Some(r);
                count = 1;
            } else {
                count += 1;
            }
            prev = r;
        } else if let Some(s) = start.take() {
            out.push((s, prev, count));
            count = 0;
        }
    }
    if let Some(s) = start {
        out.push((s, prev, count));
    }
    out
}

fn main() {
    let req = Request::read();
    let text = read_text_or_file(&req, "structure_text", "structure_file")
        .unwrap_or_else(|e| fail(&e, Some("pass AlphaFold PDB/mmCIF via structure_text or structure_file")));
    let atoms = parse_structure(&text).unwrap_or_else(|e| fail(&e, None));
    let chain_filter = req.str("chain").filter(|s| !s.trim().is_empty());
    let cas = ca_atoms(&atoms, chain_filter);
    if cas.is_empty() {
        fail("no CA atoms found in structure", Some("ensure the file contains standard protein ATOM records"));
    }

    let max_raw = cas.iter().map(|a| a.b_factor).fold(0.0_f64, f64::max);
    let scale = if max_raw <= 1.0 && max_raw > 0.0 { 100.0 } else { 1.0 };

    let vals: Vec<f64> = cas.iter().map(|a| a.b_factor * scale).collect();
    let n = vals.len();
    let mean = vals.iter().sum::<f64>() / n as f64;
    let mut sorted = vals.clone();
    sorted.sort_by(|a, b| a.total_cmp(b));
    let median = if n % 2 == 1 { sorted[n / 2] } else { 0.5 * (sorted[n / 2 - 1] + sorted[n / 2]) };
    let min_v = sorted[0];
    let max_v = sorted[n - 1];

    let vh = vals.iter().filter(|&&v| v >= 90.0).count();
    let conf = vals.iter().filter(|&&v| (70.0..90.0).contains(&v)).count();
    let low = vals.iter().filter(|&&v| (50.0..70.0).contains(&v)).count();
    let dis = vals.iter().filter(|&&v| v < 50.0).count();

    let res_pairs: Vec<(i32, f64)> = cas.iter().zip(vals.iter()).map(|(a, &v)| (a.res_seq, v)).collect();
    let dis_spans = spans(&res_pairs, |v| v < 50.0);
    let dom_spans = spans(&res_pairs, |v| v >= 70.0);

    // 3D pLDDT-colored backbone scene (matte vertex colors with legend)
    let mut scene = Scene::new("AlphaFold pLDDT", "Å");
    scene.legend = Some(Legend {
        title: "pLDDT confidence".into(),
        unit: "score".into(),
        min: 0.0,
        max: 100.0,
        bands: 4,
    });
    let mut mesh = Mesh::new("Backbone pLDDT");
    for (i, a) in cas.iter().enumerate() {
        let p = [a.coord[0] as f32, a.coord[1] as f32, a.coord[2] as f32];
        let c = alphafold_color(vals[i]);
        sphere(&mut mesh, p, 0.7, c, 8, 12);
        if i > 0 && cas[i - 1].chain == a.chain {
            let q = [
                cas[i - 1].coord[0] as f32,
                cas[i - 1].coord[1] as f32,
                cas[i - 1].coord[2] as f32,
            ];
            cylinder(&mut mesh, q, p, 0.35, c, 10);
        }
    }
    scene.meshes.push(mesh);
    if let Ok(glb) = scene.to_glb() {
        let _ = std::fs::write(out("scene.glb"), glb);
    }

    let _ = vals.len();
    done(json!({
        "residue_count": n,
        "mean_plddt": mean,
        "median_plddt": median,
        "min_plddt": min_v,
        "max_plddt": max_v,
        "very_high_pct": vh as f64 / n as f64 * 100.0,
        "confident_pct": conf as f64 / n as f64 * 100.0,
        "low_pct": low as f64 / n as f64 * 100.0,
        "disordered_pct": dis as f64 / n as f64 * 100.0,
        "disordered_region_count": dis_spans.len(),
        "confident_domain_count": dom_spans.len(),
        "disordered_regions": dis_spans.iter().map(|&(s, e, len)| json!({"start": s, "end": e, "length": len})).collect::<Vec<_>>(),
        "confident_domains": dom_spans.iter().map(|&(s, e, len)| json!({"start": s, "end": e, "length": len})).collect::<Vec<_>>(),
    }));
}
