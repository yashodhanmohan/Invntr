#![forbid(unsafe_code)]

use bench_protocol::{Request, done, fail, out};
use bench_scene::{Finish, Mesh, Rgb, Scene, cylinder, sphere};
use bench_science::pdb::{aa3_to_1, atomic_mass_rough, parse_structure};
use bench_science::read_text_or_file;
use serde_json::json;
use std::collections::BTreeMap;

const CHAIN_COLORS: &[Rgb] = &[
    [70, 140, 220],
    [230, 130, 60],
    [70, 190, 120],
    [190, 90, 180],
    [220, 190, 60],
];

fn main() {
    let req = Request::read();
    let text = read_text_or_file(&req, "structure_text", "structure_file")
        .unwrap_or_else(|e| fail(&e, Some("pass PDB/mmCIF via structure_text or structure_file")));
    let atoms = parse_structure(&text).unwrap_or_else(|e| fail(&e, None));

    let mut atom_count = 0usize;
    let mut hetatm_count = 0usize;
    let mut total_mass = 0.0;
    let mut com = [0.0; 3];
    let mut lo = [f64::INFINITY; 3];
    let mut hi = [f64::NEG_INFINITY; 3];
    let mut chains: BTreeMap<String, BTreeMap<i32, char>> = BTreeMap::new();
    let mut ca_by_chain: BTreeMap<String, Vec<[f32; 3]>> = BTreeMap::new();

    for a in &atoms {
        if a.is_hetatm {
            hetatm_count += 1;
        } else {
            atom_count += 1;
            chains
                .entry(a.chain.clone())
                .or_default()
                .entry(a.res_seq)
                .or_insert_with(|| aa3_to_1(&a.res_name));
            if a.name == "CA" {
                ca_by_chain.entry(a.chain.clone()).or_default().push([
                    a.coord[0] as f32,
                    a.coord[1] as f32,
                    a.coord[2] as f32,
                ]);
            }
        }
        let m = atomic_mass_rough(&a.element);
        total_mass += m;
        for k in 0..3 {
            com[k] += m * a.coord[k];
            lo[k] = lo[k].min(a.coord[k]);
            hi[k] = hi[k].max(a.coord[k]);
        }
    }
    if total_mass > 0.0 {
        for k in 0..3 {
            com[k] /= total_mass;
        }
    }
    let mut rg_num = 0.0;
    for a in &atoms {
        let m = atomic_mass_rough(&a.element);
        let d2 = (a.coord[0] - com[0]).powi(2)
            + (a.coord[1] - com[1]).powi(2)
            + (a.coord[2] - com[2]).powi(2);
        rg_num += m * d2;
    }
    let rg = if total_mass > 0.0 { (rg_num / total_mass).sqrt() } else { 0.0 };

    // Build 3D backbone scene
    let mut scene = Scene::new("PDB structure", "Å");
    let mut chain_summaries = Vec::new();
    let mut total_residues = 0usize;
    for (ci, (cname, res_map)) in chains.iter().enumerate() {
        let seq: String = res_map.values().copied().collect();
        total_residues += res_map.len();
        chain_summaries.push(json!({
            "chain": cname,
            "residue_count": res_map.len(),
            "sequence": seq,
        }));
        if let Some(pts) = ca_by_chain.get(cname) {
            let col = CHAIN_COLORS[ci % CHAIN_COLORS.len()];
            let mut mesh = Mesh::new(&format!("Chain {cname}"));
            mesh.finish = Some(Finish { metallic: 0.15, roughness: 0.45 });
            for &p in pts {
                sphere(&mut mesh, p, 0.65, col, 8, 12);
            }
            for w in pts.windows(2) {
                cylinder(&mut mesh, w[0], w[1], 0.35, col, 10);
            }
            scene.meshes.push(mesh);
        }
    }
    if scene.meshes.is_empty() {
        let mut mesh = Mesh::new("Atoms");
        for a in atoms.iter().take(500) {
            sphere(
                &mut mesh,
                [a.coord[0] as f32, a.coord[1] as f32, a.coord[2] as f32],
                0.6,
                [150, 180, 210],
                6,
                10,
            );
        }
        scene.meshes.push(mesh);
    }
    if let Ok(glb) = scene.to_glb() {
        let _ = std::fs::write(out("scene.glb"), glb);
    }

    done(json!({
        "atom_count": atom_count,
        "hetatm_count": hetatm_count,
        "chain_count": chains.len(),
        "residue_count": total_residues,
        "radius_of_gyration_A": rg,
        "center_of_mass_A": com,
        "bbox_size_A": [hi[0] - lo[0], hi[1] - lo[1], hi[2] - lo[2]],
        "chains": chain_summaries,
    }));
}
