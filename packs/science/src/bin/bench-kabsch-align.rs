#![forbid(unsafe_code)]
//! Least-squares superposition of the CA atoms of two structures (Kabsch's problem, solved with
//! Horn's quaternion method, proper rotations only).
//!
//! What it is not: TM-align or the TM-score program. Those search for the superposition that
//! maximises the TM-score. The TM-score and GDT-TS reported here are those of the one RMSD-optimal
//! superposition, so they are lower bounds of the real scores. The `tm_score` instrument searches.

use bench_protocol::{Request, done, fail};
use bench_scene::{Finish, Mesh, Scene, cylinder, sphere};
use bench_science::linalg::{add3, dist3, horn_superpose, mat3_vec};
use bench_science::pdb::{Atom, ca_atoms, parse_structure};
use bench_science::read_text_or_file;
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet};

fn select(atoms: &[Atom], chain: Option<&str>, which: &str) -> Vec<Atom> {
    let ca = ca_atoms(atoms, chain);
    if ca.is_empty() {
        fail(
            &format!("no CA atoms in the {which} structure{}", chain.map(|c| format!(" for chain '{c}'")).unwrap_or_default()),
            Some("give a protein structure with ATOM records named CA, and a chain ID that exists in it"),
        );
    }
    if chain.is_none() {
        let chains: BTreeSet<&str> = ca.iter().map(|a| a.chain.as_str()).collect();
        if chains.len() > 1 {
            fail(
                &format!("the {which} structure has CA atoms in {} chains ({}); residue numbers repeat between chains", chains.len(), chains.into_iter().collect::<Vec<_>>().join(", ")),
                Some("give 'chain' to choose one chain"),
            );
        }
    }
    ca
}

fn main() {
    let req = Request::read();
    let mob_txt = read_text_or_file(&req, "mobile_text", "mobile_file")
        .unwrap_or_else(|e| fail(&e, Some("provide mobile structure via mobile_text or mobile_file")));
    let ref_txt = read_text_or_file(&req, "reference_text", "reference_file")
        .unwrap_or_else(|e| fail(&e, Some("provide reference structure via reference_text or reference_file")));
    let mob_atoms = parse_structure(&mob_txt).unwrap_or_else(|e| fail(&e, None));
    let ref_atoms = parse_structure(&ref_txt).unwrap_or_else(|e| fail(&e, None));
    let chain = req.str("chain").filter(|s| !s.trim().is_empty());
    let pair_by = req.str("pair_by").unwrap_or("residue_number");
    if pair_by != "residue_number" && pair_by != "order" {
        fail(&format!("pair_by must be \"residue_number\" or \"order\", got \"{pair_by}\""), None);
    }

    let mob_ca = select(&mob_atoms, chain, "mobile");
    let ref_ca = select(&ref_atoms, chain, "reference");
    let mut warnings: Vec<String> = Vec::new();

    let (mob_pts, ref_pts): (Vec<[f64; 3]>, Vec<[f64; 3]>) = if pair_by == "residue_number" {
        let key = |a: &Atom| (a.res_seq, a.icode.clone());
        let index = |ca: &[Atom], which: &str| -> BTreeMap<(i32, String), [f64; 3]> {
            let mut m = BTreeMap::new();
            for a in ca {
                if m.insert(key(a), a.coord).is_some() {
                    fail(
                        &format!("residue {}{} appears twice among the {which} CA atoms (several models, or repeated records)", a.res_seq, a.icode),
                        Some("give one model with one CA per residue"),
                    );
                }
            }
            m
        };
        let mob_by = index(&mob_ca, "mobile");
        let _ = index(&ref_ca, "reference");
        let mut mp = Vec::new();
        let mut rp = Vec::new();
        for a in &ref_ca {
            if let Some(&mc) = mob_by.get(&key(a)) {
                mp.push(mc);
                rp.push(a.coord);
            }
        }
        if mp.len() < 3 {
            fail(
                &format!("only {} residues have the same number (and insertion code) in both structures; at least 3 are needed", mp.len()),
                Some("if the two structures are numbered differently but match residue for residue, set pair_by to \"order\""),
            );
        }
        (mp, rp)
    } else {
        if mob_ca.len() != ref_ca.len() {
            warnings.push(format!("pair_by order: the structures have {} and {} CA atoms; only the first {} of each are paired", mob_ca.len(), ref_ca.len(), mob_ca.len().min(ref_ca.len())));
        }
        let k = mob_ca.len().min(ref_ca.len());
        if k < 3 {
            fail("need at least 3 CA atoms in both structures", None);
        }
        (mob_ca[..k].iter().map(|a| a.coord).collect(), ref_ca[..k].iter().map(|a| a.coord).collect())
    };
    let n = mob_pts.len();
    if mob_pts.iter().chain(ref_pts.iter()).flatten().any(|x| !x.is_finite()) {
        fail("non-finite coordinate in the paired CA atoms", None);
    }

    // A set whose paired atoms all sit at one point has no orientation to fit.
    let spread = |pts: &[[f64; 3]]| {
        let c = pts.iter().fold([0.0; 3], |a, p| add3(a, *p)).map(|v| v / pts.len() as f64);
        pts.iter().map(|p| dist3(*p, c).powi(2)).sum::<f64>()
    };
    for (pts, which) in [(&mob_pts, "mobile"), (&ref_pts, "reference")] {
        if !(spread(pts) > 0.0) {
            fail(&format!("all paired CA atoms of the {which} structure sit at one point: there is nothing to superpose"), Some("check the coordinates"));
        }
    }
    let sup = horn_superpose(&mob_pts, &ref_pts).unwrap_or_else(|e| fail(&e, None));
    // Horn's two largest eigenvalues coincide when more than one rotation fits best (collinear
    // points, or a set with a symmetry the pairing does not break).
    let rotation_unique = sup.lambda[0] - sup.lambda[1] > 1e-9 * sup.spread;
    if !rotation_unique {
        warnings.push("the best rotation is not unique (for example, the CA atoms are collinear): RMSD is still exact, but 'rotation' and 'translation_A' are one of many equally good answers".into());
    }
    // The same fit to the mirror image of the mobile set (x -> -x). A proper rotation can never
    // undo a reflection, so a much better mirrored fit means one structure has the wrong handedness.
    let mirrored: Vec<[f64; 3]> = mob_pts.iter().map(|p| [-p[0], p[1], p[2]]).collect();
    let rmsd_reflected = horn_superpose(&mirrored, &ref_pts).unwrap_or_else(|e| fail(&e, None)).rmsd;
    let mirror_suspected = rmsd_reflected < 0.5 * sup.rmsd && sup.rmsd - rmsd_reflected > 0.05;
    if mirror_suspected {
        warnings.push(format!(
            "the mirror image of the mobile structure fits much better (RMSD {rmsd_reflected:.4} Å against {:.4} Å): one structure may have the wrong handedness (a mirrored model, or a flipped coordinate axis)",
            sup.rmsd
        ));
    }

    let aligned: Vec<[f64; 3]> = mob_pts.iter().map(|&p| add3(mat3_vec(sup.rot, p), sup.trans)).collect();
    let dists: Vec<f64> = aligned.iter().zip(ref_pts.iter()).map(|(&a, &b)| dist3(a, b)).collect();
    // TM-score (Zhang & Skolnick 2004) and GDT-TS of this superposition, normalised by the
    // reference length L; d0 = 1.24 (L - 15)^(1/3) - 1.8 Å, not below 0.5 Å.
    let l = ref_ca.len();
    let d0 = if l > 15 { (1.24 * ((l as f64) - 15.0).cbrt() - 1.8).max(0.5) } else { 0.5 };
    let tm = dists.iter().map(|&d| 1.0 / (1.0 + (d / d0) * (d / d0))).sum::<f64>() / l as f64;
    let frac = |t: f64| dists.iter().filter(|&&d| d <= t).count() as f64 / l as f64;
    let gdt = 0.25 * (frac(1.0) + frac(2.0) + frac(4.0) + frac(8.0));
    let max_dev = dists.iter().copied().fold(0.0_f64, f64::max);
    if n < l {
        warnings.push(format!("{n} of the {l} reference residues are paired; TM-score and GDT-TS count the unpaired ones as misses"));
    }

    let mut scene = Scene::new("Kabsch superposition", "Å");
    let mut m_ref = Mesh::new("Reference");
    m_ref.finish = Some(Finish { metallic: 0.1, roughness: 0.5 });
    let mut m_mob = Mesh::new("Aligned mobile");
    m_mob.finish = Some(Finish { metallic: 0.2, roughness: 0.4 });
    let f = |p: [f64; 3]| [p[0] as f32, p[1] as f32, p[2] as f32];
    for i in 0..n {
        sphere(&mut m_ref, f(ref_pts[i]), 0.55, [70, 140, 220], 8, 10);
        sphere(&mut m_mob, f(aligned[i]), 0.55, [240, 150, 50], 8, 10);
        if i > 0 {
            cylinder(&mut m_ref, f(ref_pts[i - 1]), f(ref_pts[i]), 0.3, [70, 140, 220], 8);
            cylinder(&mut m_mob, f(aligned[i - 1]), f(aligned[i]), 0.3, [240, 150, 50], 8);
        }
    }
    scene.meshes.push(m_ref);
    scene.meshes.push(m_mob);
    if let Ok(glb) = scene.to_glb() {
        let _ = std::fs::write(bench_protocol::out("scene.glb"), glb);
    }

    done(json!({
        "aligned_residues": n,
        "reference_residues": l,
        "mobile_residues": mob_ca.len(),
        "pair_by": pair_by,
        "rmsd_A": sup.rmsd,
        "max_deviation_A": max_dev,
        "tm_score_at_rmsd_fit": tm,
        "gdt_ts_at_rmsd_fit": gdt,
        "d0_A": d0,
        "rmsd_if_reflected_A": rmsd_reflected,
        "mirror_image_suspected": mirror_suspected,
        "rotation_unique": rotation_unique,
        "rotation": sup.rot,
        "translation_A": sup.trans,
        "warnings": warnings,
    }));
}
