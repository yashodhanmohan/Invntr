#![forbid(unsafe_code)]
//! Heavy-atom contacts between two groups of one model: two chains, or a protein and its
//! non-water HETATM groups. See instruments/contact_map/NOTES.md.

use bench_protocol::{Request, done, fail, out};
use bench_scene::{Finish, Lines, Mesh, Scene, sphere};
use bench_science::linalg::dist3;
use bench_science::pdb::{Atom, parse_single_model};
use bench_science::read_text_or_file;
use serde_json::json;
use std::collections::BTreeSet;

fn is_polar(a: &Atom) -> bool {
    let e = a.element.to_ascii_uppercase();
    e == "N" || e == "O"
}

/// Side-chain carboxylate oxygen of Asp or Glu.
fn is_acidic_o(a: &Atom) -> bool {
    matches!((a.res_name.as_str(), a.name.as_str()), ("ASP", "OD1" | "OD2") | ("GLU", "OE1" | "OE2"))
}

/// Side-chain nitrogen of Lys (NZ) or Arg (NE, NH1, NH2).
fn is_basic_n(a: &Atom) -> bool {
    matches!((a.res_name.as_str(), a.name.as_str()), ("LYS", "NZ") | ("ARG", "NE" | "NH1" | "NH2"))
}

fn is_water(a: &Atom) -> bool {
    matches!(a.res_name.as_str(), "HOH" | "WAT" | "H2O" | "DOD")
}

/// Atoms that take part: no hydrogen or deuterium, no water.
fn heavy(a: &Atom) -> bool {
    !a.element.eq_ignore_ascii_case("H") && !a.element.eq_ignore_ascii_case("D") && !is_water(a)
}

fn main() {
    let req = Request::read();
    let text = read_text_or_file(&req, "structure_text", "structure_file")
        .unwrap_or_else(|e| fail(&e, Some("provide PDB/mmCIF via structure_text or structure_file")));
    let structure = parse_single_model(&text).unwrap_or_else(|e| fail(&e, None));
    let atoms = structure.atoms;
    let cutoff = req.f64("cutoff_A").unwrap_or(4.5);
    if !(cutoff.is_finite() && cutoff > 0.0) {
        fail(&format!("cutoff_A must be a finite distance above 0 Å, got {cutoff}"), None);
    }
    let chain_a = req.str("chain_a").filter(|s| !s.is_empty());
    let chain_b = req.str("chain_b").filter(|s| !s.is_empty());

    let (group_a, group_b, mode): (Vec<&Atom>, Vec<&Atom>, &str) = match (chain_a, chain_b) {
        (Some(ca), Some(cb)) => {
            if ca == cb {
                fail("chain_a and chain_b are the same chain", Some("give two different chain IDs: contacts are counted between two groups, never inside one"));
            }
            let pick = |c: &str| -> Vec<&Atom> {
                let g: Vec<&Atom> = atoms.iter().filter(|a| heavy(a) && a.chain == c).collect();
                if g.is_empty() {
                    fail(&format!("chain '{c}' has no heavy atoms other than water in the structure"), Some("check the chain IDs"));
                }
                g
            };
            (pick(ca), pick(cb), "chains")
        }
        (Some(_), None) | (None, Some(_)) => {
            fail("give both chain_a and chain_b, or neither", Some("with neither, the protein is compared with its non-water HETATM groups, or the first two chains with each other"))
        }
        (None, None) => {
            let hets: Vec<&Atom> = atoms.iter().filter(|a| a.is_hetatm && heavy(a)).collect();
            if !hets.is_empty() {
                (atoms.iter().filter(|a| !a.is_hetatm && heavy(a)).collect(), hets, "protein_vs_hetero")
            } else {
                let mut cs: Vec<String> = atoms.iter().filter(|a| heavy(a)).map(|a| a.chain.clone()).collect();
                cs.sort();
                cs.dedup();
                if cs.len() >= 2 {
                    (
                        atoms.iter().filter(|a| heavy(a) && a.chain == cs[0]).collect(),
                        atoms.iter().filter(|a| heavy(a) && a.chain == cs[1]).collect(),
                        "first_two_chains",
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
    if group_a.is_empty() || group_b.is_empty() {
        fail("one of the two groups has no heavy atoms", Some("a protein + ligand file needs ATOM records as well as HETATM records"));
    }

    let mut contacts = Vec::new();
    let mut contact_count = 0usize;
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
                contact_count += 1;
                let is_hbond = is_polar(a) && is_polar(b) && d <= 3.5;
                let is_salt = ((is_acidic_o(a) && is_basic_n(b)) || (is_basic_n(a) && is_acidic_o(b))) && d <= 4.0;
                let is_clash = d < 2.0;
                if is_hbond { polar_count += 1; }
                if is_salt { salt_count += 1; }
                if is_clash { clash_count += 1; }
                iface_a.insert((a.chain.clone(), a.res_seq, a.icode.clone(), a.res_name.clone()));
                iface_b.insert((b.chain.clone(), b.res_seq, b.icode.clone(), b.res_name.clone()));
                lines.positions.push([a.coord[0] as f32, a.coord[1] as f32, a.coord[2] as f32]);
                lines.positions.push([b.coord[0] as f32, b.coord[1] as f32, b.coord[2] as f32]);
                if contacts.len() < 200 {
                    contacts.push(json!({
                        "a": format!("{}:{}{}{}:{}", a.chain, a.res_name, a.res_seq, a.icode, a.name),
                        "b": format!("{}:{}{}{}:{}", b.chain, b.res_name, b.res_seq, b.icode, b.name),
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
        "mode": mode,
        "contact_count": contact_count,
        "contacts_listed": contacts.len(),
        "interface_residues_a": iface_a.len(),
        "interface_residues_b": iface_b.len(),
        "hbond_candidates": polar_count,
        "salt_bridges": salt_count,
        "clash_count": clash_count,
        "min_distance_A": if min_dist.is_finite() { json!(min_dist) } else { json!(null) },
        "contacts": contacts,
    }));
}
