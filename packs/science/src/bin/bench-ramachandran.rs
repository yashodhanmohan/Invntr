#![forbid(unsafe_code)]

use bench_protocol::{Request, done, fail, out};
use bench_scene::{Mesh, Rgb, Scene, cylinder, sphere};
use bench_science::linalg::dihedral_deg;
use bench_science::pdb::parse_structure;
use bench_science::read_text_or_file;
use serde_json::json;
use std::collections::BTreeMap;

struct ResBackbone {
    chain: String,
    res_seq: i32,
    res_name: String,
    n: Option<[f64; 3]>,
    ca: Option<[f64; 3]>,
    c: Option<[f64; 3]>,
}

fn classify_rama(phi: f64, psi: f64, res_name: &str) -> (&'static str, &'static str) {
    // Simplified canonical Ramachandran regions
    let ss = if (-100.0..=-30.0).contains(&phi) && (-70.0..=-10.0).contains(&psi) {
        "helix"
    } else if (-180.0..=-50.0).contains(&phi) && (80.0..=180.0).contains(&psi) {
        "sheet"
    } else if (30.0..=100.0).contains(&phi) && (0.0..=80.0).contains(&psi) {
        "left_helix"
    } else {
        "coil"
    };
    let status = if res_name == "GLY" {
        "favored"
    } else if ss == "helix" || ss == "sheet" {
        "favored"
    } else if ((-180.0..=-20.0).contains(&phi) && (-90.0..=180.0).contains(&psi))
        || ((20.0..=110.0).contains(&phi) && (-20.0..=90.0).contains(&psi))
    {
        "allowed"
    } else {
        "outlier"
    };
    (ss, status)
}

fn status_color(status: &str) -> Rgb {
    match status {
        "favored" => [60, 190, 110],
        "allowed" => [240, 200, 60],
        _ => [225, 65, 60],
    }
}

fn main() {
    let req = Request::read();
    let text = read_text_or_file(&req, "structure_text", "structure_file")
        .unwrap_or_else(|e| fail(&e, Some("provide PDB/mmCIF via structure_text or structure_file")));
    let atoms = parse_structure(&text).unwrap_or_else(|e| fail(&e, None));

    let mut by_res: BTreeMap<(String, i32), ResBackbone> = BTreeMap::new();
    for a in &atoms {
        if a.is_hetatm {
            continue;
        }
        let entry = by_res.entry((a.chain.clone(), a.res_seq)).or_insert_with(|| ResBackbone {
            chain: a.chain.clone(),
            res_seq: a.res_seq,
            res_name: a.res_name.clone(),
            n: None,
            ca: None,
            c: None,
        });
        match a.name.as_str() {
            "N" => entry.n = Some(a.coord),
            "CA" => entry.ca = Some(a.coord),
            "C" => entry.c = Some(a.coord),
            _ => {}
        }
    }
    let list: Vec<ResBackbone> = by_res.into_values().collect();
    if list.len() < 3 {
        fail("need at least 3 residues with N, CA, C backbone atoms", None);
    }

    let mut rows = Vec::new();
    let mut favored = 0usize;
    let mut allowed = 0usize;
    let mut outlier = 0usize;
    let mut helix = 0usize;
    let mut sheet = 0usize;

    let mut scene = Scene::new("Ramachandran validation", "Å");
    let mut mesh = Mesh::new("Backbone");

    for i in 0..list.len() {
        let cur = &list[i];
        let prev = if i > 0 && list[i - 1].chain == cur.chain { Some(&list[i - 1]) } else { None };
        let next = if i + 1 < list.len() && list[i + 1].chain == cur.chain { Some(&list[i + 1]) } else { None };

        let phi = match (prev.and_then(|p| p.c), cur.n, cur.ca, cur.c) {
            (Some(c0), Some(n1), Some(ca1), Some(c1)) => Some(dihedral_deg(c0, n1, ca1, c1)),
            _ => None,
        };
        let psi = match (cur.n, cur.ca, cur.c, next.and_then(|p| p.n)) {
            (Some(n1), Some(ca1), Some(c1), Some(n2)) => Some(dihedral_deg(n1, ca1, c1, n2)),
            _ => None,
        };
        let omega = match (prev.and_then(|p| p.ca), prev.and_then(|p| p.c), cur.n, cur.ca) {
            (Some(ca0), Some(c0), Some(n1), Some(ca1)) => Some(dihedral_deg(ca0, c0, n1, ca1)),
            _ => None,
        };

        let mut col: Rgb = [160, 170, 185];
        if let (Some(ph), Some(ps)) = (phi, psi) {
            if ph.is_finite() && ps.is_finite() {
                let (ss, st) = classify_rama(ph, ps, &cur.res_name);
                match st {
                    "favored" => favored += 1,
                    "allowed" => allowed += 1,
                    _ => outlier += 1,
                }
                if ss == "helix" { helix += 1; }
                if ss == "sheet" { sheet += 1; }
                col = status_color(st);
                rows.push(json!({
                    "residue": format!("{}:{}{}", cur.chain, cur.res_name, cur.res_seq),
                    "phi_deg": ph,
                    "psi_deg": ps,
                    "omega_deg": omega.filter(|v| v.is_finite()),
                    "secondary_structure": ss,
                    "status": st,
                }));
            }
        }
        if let Some(ca) = cur.ca {
            let p = [ca[0] as f32, ca[1] as f32, ca[2] as f32];
            sphere(&mut mesh, p, 0.65, col, 8, 10);
            if let Some(p_ca) = prev.and_then(|p| p.ca) {
                let q = [p_ca[0] as f32, p_ca[1] as f32, p_ca[2] as f32];
                cylinder(&mut mesh, q, p, 0.3, col, 8);
            }
        }
    }
    scene.meshes.push(mesh);
    if let Ok(glb) = scene.to_glb() {
        let _ = std::fs::write(out("scene.glb"), glb);
    }

    let eval_n = rows.len();
    let pct = |c: usize| if eval_n > 0 { c as f64 / eval_n as f64 * 100.0 } else { 0.0 };
    let first_phi = rows.first().and_then(|r| r["phi_deg"].as_f64());
    let first_psi = rows.first().and_then(|r| r["psi_deg"].as_f64());

    done(json!({
        "evaluated_residues": eval_n,
        "favored_pct": pct(favored),
        "allowed_pct": pct(allowed),
        "outlier_pct": pct(outlier),
        "helix_pct": pct(helix),
        "sheet_pct": pct(sheet),
        "first_phi_deg": first_phi,
        "first_psi_deg": first_psi,
        "residues": rows,
    }));
}
