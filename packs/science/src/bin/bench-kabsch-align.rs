#![forbid(unsafe_code)]

use bench_protocol::{Request, done, fail, out};
use bench_scene::{Finish, Mesh, Scene, cylinder, sphere};
use bench_science::linalg::{add3, dist3, kabsch, mat3_vec};
use bench_science::pdb::{ca_atoms, parse_structure};
use bench_science::read_text_or_file;
use serde_json::json;

fn main() {
    let req = Request::read();
    let mob_txt = read_text_or_file(&req, "mobile_text", "mobile_file")
        .unwrap_or_else(|e| fail(&e, Some("provide mobile structure via mobile_text or mobile_file")));
    let ref_txt = read_text_or_file(&req, "reference_text", "reference_file")
        .unwrap_or_else(|e| fail(&e, Some("provide reference structure via reference_text or reference_file")));

    let mob_atoms = parse_structure(&mob_txt).unwrap_or_else(|e| fail(&e, None));
    let ref_atoms = parse_structure(&ref_txt).unwrap_or_else(|e| fail(&e, None));
    let chain_filter = req.str("chain").filter(|s| !s.trim().is_empty());

    let mob_ca = ca_atoms(&mob_atoms, chain_filter);
    let ref_ca = ca_atoms(&ref_atoms, chain_filter);

    // Pair CA atoms by matching residue sequence number (res_seq), falling back to index if disjoint
    let ref_by_res: std::collections::BTreeMap<i32, [f64; 3]> =
        ref_ca.iter().map(|a| (a.res_seq, a.coord)).collect();
    let mut mob_pts = Vec::new();
    let mut ref_pts = Vec::new();
    for a in &mob_ca {
        if let Some(&rc) = ref_by_res.get(&a.res_seq) {
            mob_pts.push(a.coord);
            ref_pts.push(rc);
        }
    }
    if mob_pts.len() < 3 {
        let n_idx = mob_ca.len().min(ref_ca.len());
        mob_pts = mob_ca[..n_idx].iter().map(|a| a.coord).collect();
        ref_pts = ref_ca[..n_idx].iter().map(|a| a.coord).collect();
    }
    let n = mob_pts.len();
    if n < 3 {
        fail("need at least 3 CA atoms in both structures", None);
    }

    let (rot, trans, rmsd) = kabsch(&mob_pts, &ref_pts).unwrap_or_else(|e| fail(&e, None));

    let aligned: Vec<[f64; 3]> = mob_pts.iter().map(|&p| add3(mat3_vec(rot, p), trans)).collect();
    let dists: Vec<f64> = aligned.iter().zip(ref_pts.iter()).map(|(&a, &b)| dist3(a, b)).collect();

    let d0 = if n > 15 {
        (1.24 * ((n as f64) - 15.0).cbrt() - 1.8).max(0.5)
    } else {
        0.5
    };
    let tm_score = dists.iter().map(|&d| 1.0 / (1.0 + (d / d0).powi(2))).sum::<f64>() / n as f64;
    let frac_lt = |t: f64| dists.iter().filter(|&&d| d <= t).count() as f64 / n as f64;
    let gdt_ts = 0.25 * (frac_lt(1.0) + frac_lt(2.0) + frac_lt(4.0) + frac_lt(8.0));
    let max_dev = dists.iter().copied().fold(0.0_f64, f64::max);

    // Build superposed 3D scene
    let mut scene = Scene::new("Kabsch superposition", "Å");
    let mut m_ref = Mesh::new("Reference");
    m_ref.finish = Some(Finish { metallic: 0.1, roughness: 0.5 });
    let mut m_mob = Mesh::new("Aligned mobile");
    m_mob.finish = Some(Finish { metallic: 0.2, roughness: 0.4 });
    for i in 0..n {
        let pr = [ref_pts[i][0] as f32, ref_pts[i][1] as f32, ref_pts[i][2] as f32];
        let pm = [aligned[i][0] as f32, aligned[i][1] as f32, aligned[i][2] as f32];
        sphere(&mut m_ref, pr, 0.55, [70, 140, 220], 8, 10);
        sphere(&mut m_mob, pm, 0.55, [240, 150, 50], 8, 10);
        if i > 0 {
            let pr0 = [ref_pts[i - 1][0] as f32, ref_pts[i - 1][1] as f32, ref_pts[i - 1][2] as f32];
            let pm0 = [aligned[i - 1][0] as f32, aligned[i - 1][1] as f32, aligned[i - 1][2] as f32];
            cylinder(&mut m_ref, pr0, pr, 0.3, [70, 140, 220], 8);
            cylinder(&mut m_mob, pm0, pm, 0.3, [240, 150, 50], 8);
        }
    }
    scene.meshes.push(m_ref);
    scene.meshes.push(m_mob);
    if let Ok(glb) = scene.to_glb() {
        let _ = std::fs::write(out("scene.glb"), glb);
    }

    done(json!({
        "aligned_residues": n,
        "rmsd_A": rmsd,
        "tm_score": tm_score,
        "gdt_ts": gdt_ts,
        "max_deviation_A": max_dev,
        "rotation": rot,
        "translation_A": trans,
    }));
}
