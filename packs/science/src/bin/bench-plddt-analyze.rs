#![forbid(unsafe_code)]

use bench_protocol::{Request, done, fail, out};
use bench_scene::{Legend, Mesh, Rgb, Scene, cylinder, sphere};
use bench_science::pdb::parse_single_model;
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

type Key = (String, i32, String);
/// One run of residues: chain, first residue (number, insertion code), last residue, count.
type Span = (String, (i32, String), (i32, String), usize);

/// Whether residue `b` directly follows residue `a` in the same chain: the next number, or the
/// same number with another insertion code (52, 52A, 53 is one run).
fn follows(a: &Key, b: &Key) -> bool {
    a.0 == b.0 && (a.1.checked_add(1) == Some(b.1) || (a.1 == b.1 && a.2 != b.2))
}

/// Runs of consecutive residues whose value passes `pred`. A run ends at a residue that fails,
/// at a chain change and at a gap in the numbering.
fn spans<F: Fn(f64) -> bool>(res: &[(Key, f64)], pred: F) -> Vec<Span> {
    let mut out: Vec<Span> = Vec::new();
    let mut open: Option<(Span, Key)> = None;
    for (key, v) in res {
        if open.as_ref().is_some_and(|(_, last)| !follows(last, key)) {
            out.push(open.take().unwrap().0);
        }
        if pred(*v) {
            open = Some(match open.take() {
                Some(((c, first, _, n), _)) => ((c, first, (key.1, key.2.clone()), n + 1), key.clone()),
                None => ((key.0.clone(), (key.1, key.2.clone()), (key.1, key.2.clone()), 1), key.clone()),
            });
        } else if let Some((s, _)) = open.take() {
            out.push(s);
        }
    }
    if let Some((s, _)) = open {
        out.push(s);
    }
    out
}

fn main() {
    let req = Request::read();
    let text = read_text_or_file(&req, "structure_text", "structure_file")
        .unwrap_or_else(|e| fail(&e, Some("pass AlphaFold PDB/mmCIF via structure_text or structure_file")));
    let structure = parse_single_model(&text).unwrap_or_else(|e| fail(&e, None));
    let chain_filter = req.str("chain").filter(|s| !s.trim().is_empty());
    let cas: Vec<_> = structure
        .atoms
        .iter()
        .filter(|a| !a.is_hetatm && a.name == "CA" && chain_filter.is_none_or(|c| a.chain == c))
        .collect();
    if cas.is_empty() {
        match chain_filter {
            Some(c) => fail(&format!("no CA atoms in chain '{c}'"), Some("check the chain ID")),
            None => fail("no CA atoms found in structure", Some("ensure the file contains standard protein ATOM records")),
        }
    }
    if let Some(a) = cas.iter().find(|a| !a.b_factor.is_finite()) {
        fail(
            &format!("the CA of {}{}{} in chain {} has no B-factor, where the pLDDT is stored", a.res_name, a.res_seq, a.icode, a.chain),
            Some("give the model file as written by AlphaFold or ColabFold, with pLDDT in the B-factor column"),
        );
    }
    if let Some(a) = cas.iter().find(|a| !(0.0..=100.0).contains(&a.b_factor)) {
        fail(
            &format!("the CA of {}{}{} in chain {} has B-factor {}, outside 0 to 100: this is not a pLDDT", a.res_name, a.res_seq, a.icode, a.chain, a.b_factor),
            Some("pLDDT runs from 0 to 100 (or 0 to 1); a crystal structure's B-factors are not confidence scores"),
        );
    }

    // pLDDT written as a fraction (0 to 1, as some tools do) is read as a percentage.
    let max_raw = cas.iter().map(|a| a.b_factor).fold(0.0_f64, f64::max);
    let scale = if max_raw <= 1.0 && max_raw > 0.0 { 100.0 } else { 1.0 };

    // `+ 0.0` reads a B-factor written as -0.00 as +0, so no reading is ever -0.
    let vals: Vec<f64> = cas.iter().map(|a| a.b_factor * scale + 0.0).collect();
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

    let res_pairs: Vec<(Key, f64)> =
        cas.iter().zip(vals.iter()).map(|(a, &v)| ((a.chain.clone(), a.res_seq, a.icode.clone()), v)).collect();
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

    done(json!({
        "residue_count": n,
        "input_scale": if scale == 100.0 { "fraction" } else { "percent" },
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
        "disordered_regions": dis_spans.iter().map(|(c, s, e, len)| json!({"chain": c, "start": s.0, "start_icode": s.1, "end": e.0, "end_icode": e.1, "length": len})).collect::<Vec<_>>(),
        "confident_domains": dom_spans.iter().map(|(c, s, e, len)| json!({"chain": c, "start": s.0, "start_icode": s.1, "end": e.0, "end_icode": e.1, "length": len})).collect::<Vec<_>>(),
    }));
}
