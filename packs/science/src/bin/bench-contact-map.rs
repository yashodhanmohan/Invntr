#![forbid(unsafe_code)]

use bench_protocol::{Request, done, fail, out};
use bench_scene::{Finish, Lines, Mesh, Scene, sphere};
use bench_science::linalg::dist3;
use bench_science::pdb::{Atom, parse_structure};
use bench_science::read_text_or_file;
use serde_json::json;
use std::collections::BTreeSet;

fn is_polar(a: &Atom) -> bool {
    let e = a.element.to_ascii_uppercase();
    e == "N" || e == "O"
}

fn is_acidic_o(a: &Atom) -> bool {
    (a.res_name == "ASP" || a.res_name == "GLU") && a.element.eq_ignore_ascii_case("O") && a.name != "O"
}

fn is_basic_n(a: &Atom) -> bool {
    (a.res_name == "LYS" || a.res_name == "ARG") && a.element.eq_ignore_ascii_case("N") && a.name != "N"
}

fn main() {
    let req = Request::read();
    let text = read_text_or_file(&req, "structure_text", "structure_file")
        .unwrap_or_else(|e| fail(&e, Some("provide PDB/mmCIF via structure_text or structure_file")));
    let atoms = parse_structure(&text).unwrap_or_else(|e| fail(&e, None));
    let cutoff = req.f64("cutoff_A").unwrap_or(4.5);
    let chain_a = req.str("chain_a").filter(|s| !s.is_empty());
    let chain_b = req.str("chain_b").filter(|s| !s.is_empty());

    let (group_a, group_b): (Vec<&Atom>, Vec<&Atom>) = match (chain_a, chain_b) {
        (Some(ca), Some(cb)) => (
            atoms.iter().filter(|a| !a.is_hetatm && a.chain == ca).collect(),
            atoms.iter().filter(|a| a.chain == cb).collect(),
        ),
        _ => {
            let hets: Vec<&Atom> = atoms.iter().filter(|a| a.is_hetatm && a.res_name != "HOH").collect();
            if !hets.is_empty() {
                (atoms.iter().filter(|a| !a.is_hetatm).collect(), hets)
            } else {
                let mut cs: Vec<String> = atoms.iter().map(|a| a.chain.clone()).collect();
                cs.sort();
                cs.dedup();
                if cs.len() >= 2 {
                    (
                        atoms.iter().filter(|a| a.chain == cs[0]).collect(),
                        atoms.iter().filter(|a| a.chain == cs[1]).collect(),
                    )
                } else {
                    fail(
                        "need at least two chains or a protein + HETATM ligand",
                        Some("specify chain_a and chain_b or include a non-water HETATM ligand"),
                    )
                }
            }
        }
    };

    let mut contacts = Vec::new();
    let mut iface_a = BTreeSet::new();
    let mut iface_b = BTreeSet::new();
    let mut polar_count = 0usize;
    let mut salt_count = 0usize;
    let mut clash_count = 0usize;
    let mut min_dist = f64::INFINITY;
    let mut lines = Lines { name: "Contacts".into(), positions: vec![], color: [255, 220, 60] };

    for &a in &group_a {
        for &b in &group_b {
            let d = dist3(a.coord, b.coord);
            if d < min_dist {
                min_dist = d;
            }
            if d <= cutoff {
                let is_hbond = is_polar(a) && is_polar(b) && d <= 3.5;
                let is_salt = ((is_acidic_o(a) && is_basic_n(b)) || (is_basic_n(a) && is_acidic_o(b))) && d <= 4.0;
                let is_clash = d < 2.0;
                if is_hbond { polar_count += 1; }
                if is_salt { salt_count += 1; }
                if is_clash { clash_count += 1; }
                iface_a.insert((a.chain.clone(), a.res_seq, a.res_name.clone()));
                iface_b.insert((b.chain.clone(), b.res_seq, b.res_name.clone()));
                lines.positions.push([a.coord[0] as f32, a.coord[1] as f32, a.coord[2] as f32]);
                lines.positions.push([b.coord[0] as f32, b.coord[1] as f32, b.coord[2] as f32]);
                if contacts.len() < 200 {
                    contacts.push(json!({
                        "a": format!("{}:{}{}:{}", a.chain, a.res_name, a.res_seq, a.name),
                        "b": format!("{}:{}{}:{}", b.chain, b.res_name, b.res_seq, b.name),
                        "distance_A": d,
                        "hbond_candidate": is_hbond,
                        "salt_bridge": is_salt,
                        "clash": is_clash,
                    }));
                }
            }
        }
    }

    let mut scene = Scene::new("Interface contacts", "Å");
    let mut ma = Mesh::new("Group A");
    ma.finish = Some(Finish { metallic: 0.1, roughness: 0.5 });
    for &a in group_a.iter().take(400) {
        sphere(&mut ma, [a.coord[0] as f32, a.coord[1] as f32, a.coord[2] as f32], 0.6, [70, 140, 220], 6, 10);
    }
    let mut mb = Mesh::new("Group B");
    mb.finish = Some(Finish { metallic: 0.2, roughness: 0.4 });
    for &b in group_b.iter().take(400) {
        sphere(&mut mb, [b.coord[0] as f32, b.coord[1] as f32, b.coord[2] as f32], 0.6, [230, 120, 60], 6, 10);
    }
    scene.meshes.push(ma);
    scene.meshes.push(mb);
    if !lines.positions.is_empty() {
        scene.lines.push(lines);
    }
    if let Ok(glb) = scene.to_glb() {
        let _ = std::fs::write(out("scene.glb"), glb);
    }

    done(json!({
        "contact_count": contacts.len(),
        "interface_residues_a": iface_a.len(),
        "interface_residues_b": iface_b.len(),
        "hbond_candidates": polar_count,
        "salt_bridges": salt_count,
        "clash_count": clash_count,
        "min_distance_A": if min_dist.is_finite() { json!(min_dist) } else { json!(null) },
        "contacts": contacts,
    }));
}
