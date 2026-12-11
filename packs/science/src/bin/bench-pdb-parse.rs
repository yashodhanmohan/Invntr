#![forbid(unsafe_code)]
//! Inventory of one model of a PDB or mmCIF file: chains, residues, sequences, and the
//! mass-weighted centre and radius of gyration of every atom except waters.
//! See instruments/pdb_parse/NOTES.md.

use bench_protocol::{Request, done, fail, out};
use bench_scene::{Finish, Mesh, Rgb, Scene, cylinder, sphere};
use bench_science::pdb::{aa3_to_1, parse_single_model};
use bench_science::read_text_or_file;
use serde_json::json;

const CHAIN_COLORS: &[Rgb] = &[
    [70, 140, 220],
    [230, 130, 60],
    [70, 190, 120],
    [190, 90, 180],
    [220, 190, 60],
];

/// Abridged standard atomic weights, CIAAW (IUPAC Commission on Isotopic Abundances and Atomic
/// Weights), https://www.ciaaw.org/abridged-atomic-weights.htm, read 11 December 2026: the 84
/// elements that have a value there. Deuterium (D), which macromolecular files use as an
/// element, is not on that list: its mass is the 2H isotope mass held in `iupac.rs`.
#[rustfmt::skip]
const ATOMIC_WEIGHTS: &[(&str, f64)] = &[
    ("H", 1.0080), ("He", 4.0026), ("Li", 6.94), ("Be", 9.0122), ("B", 10.81), ("C", 12.011),
    ("N", 14.007), ("O", 15.999), ("F", 18.998), ("Ne", 20.180), ("Na", 22.990), ("Mg", 24.305),
    ("Al", 26.982), ("Si", 28.085), ("P", 30.974), ("S", 32.06), ("Cl", 35.45), ("Ar", 39.95),
    ("K", 39.098), ("Ca", 40.078), ("Sc", 44.956), ("Ti", 47.867), ("V", 50.942), ("Cr", 51.996),
    ("Mn", 54.938), ("Fe", 55.845), ("Co", 58.933), ("Ni", 58.693), ("Cu", 63.546), ("Zn", 65.38),
    ("Ga", 69.723), ("Ge", 72.630), ("As", 74.922), ("Se", 78.971), ("Br", 79.904), ("Kr", 83.798),
    ("Rb", 85.468), ("Sr", 87.62), ("Y", 88.906), ("Zr", 91.222), ("Nb", 92.906), ("Mo", 95.95),
    ("Ru", 101.07), ("Rh", 102.91), ("Pd", 106.42), ("Ag", 107.87), ("Cd", 112.41), ("In", 114.82),
    ("Sn", 118.71), ("Sb", 121.76), ("Te", 127.60), ("I", 126.90), ("Xe", 131.29), ("Cs", 132.91),
    ("Ba", 137.33), ("La", 138.91), ("Ce", 140.12), ("Pr", 140.91), ("Nd", 144.24), ("Sm", 150.36),
    ("Eu", 151.96), ("Gd", 157.25), ("Tb", 158.93), ("Dy", 162.50), ("Ho", 164.93), ("Er", 167.26),
    ("Tm", 168.93), ("Yb", 173.05), ("Lu", 174.97), ("Hf", 178.49), ("Ta", 180.95), ("W", 183.84),
    ("Re", 186.21), ("Os", 190.23), ("Ir", 192.22), ("Pt", 195.08), ("Au", 196.97), ("Hg", 200.59),
    ("Tl", 204.38), ("Pb", 207.2), ("Bi", 208.98), ("Th", 232.04), ("Pa", 231.04), ("U", 238.03),
    ("D", 2.01410177812),
];

fn atomic_weight(el: &str) -> Option<f64> {
    ATOMIC_WEIGHTS.iter().find(|(s, _)| *s == el).map(|&(_, m)| m)
}

fn is_water(res_name: &str) -> bool {
    matches!(res_name, "HOH" | "WAT" | "H2O" | "DOD")
}

fn main() {
    let req = Request::read();
    let text = read_text_or_file(&req, "structure_text", "structure_file")
        .unwrap_or_else(|e| fail(&e, Some("pass PDB/mmCIF via structure_text or structure_file")));
    let structure = parse_single_model(&text).unwrap_or_else(|e| fail(&e, None));
    let atoms = &structure.atoms;

    let mut atom_count = 0usize;
    let mut hetatm_count = 0usize;
    let mut water_count = 0usize;
    let mut total_mass = 0.0;
    let mut com = [0.0; 3];
    let mut lo = [f64::INFINITY; 3];
    let mut hi = [f64::NEG_INFINITY; 3];
    // Chains in file order; residues of each chain in file order, keyed by number + insertion code.
    let mut chains: Vec<(String, Vec<(i32, String, char)>)> = Vec::new();
    let mut ca_by_chain: Vec<(String, Vec<[f32; 3]>)> = Vec::new();
    let mut weighed: Vec<(f64, [f64; 3])> = Vec::new();

    for a in atoms {
        if a.is_hetatm {
            hetatm_count += 1;
        } else {
            atom_count += 1;
            let ci = match chains.iter().position(|(c, _)| *c == a.chain) {
                Some(i) => i,
                None => {
                    chains.push((a.chain.clone(), Vec::new()));
                    chains.len() - 1
                }
            };
            let res = &mut chains[ci].1;
            // Atoms of one residue come together, so the last residue is checked first.
            let known = |r: &(i32, String, char)| r.0 == a.res_seq && r.1 == a.icode;
            if !res.last().is_some_and(known) && !res.iter().any(known) {
                res.push((a.res_seq, a.icode.clone(), aa3_to_1(&a.res_name)));
            }
            if a.name == "CA" {
                match ca_by_chain.iter_mut().find(|(c, _)| *c == a.chain) {
                    Some((_, v)) => v.push([a.coord[0] as f32, a.coord[1] as f32, a.coord[2] as f32]),
                    None => ca_by_chain.push((a.chain.clone(), vec![[a.coord[0] as f32, a.coord[1] as f32, a.coord[2] as f32]])),
                }
            }
        }
        if is_water(&a.res_name) {
            water_count += 1;
            continue;
        }
        let m = atomic_weight(&a.element).unwrap_or_else(|| {
            fail(
                &format!("atom {} {} of {} {}{}: element '{}' has no standard atomic weight in this instrument's table", a.serial, a.name, a.res_name, a.res_seq, a.icode, a.element),
                Some("give the element symbol in columns 77-78 (PDB) or type_symbol (mmCIF); the table holds the 84 elements with a CIAAW abridged weight, and D"),
            )
        });
        weighed.push((m, a.coord));
        total_mass += m;
        for k in 0..3 {
            com[k] += m * a.coord[k];
            lo[k] = lo[k].min(a.coord[k]);
            hi[k] = hi[k].max(a.coord[k]);
        }
    }
    if weighed.is_empty() {
        fail("the structure has only waters", Some("the centre of mass and radius of gyration are over every atom except waters"));
    }
    for k in 0..3 {
        com[k] /= total_mass;
    }
    let mut rg_num = 0.0;
    for &(m, c) in &weighed {
        let d2 = (c[0] - com[0]).powi(2) + (c[1] - com[1]).powi(2) + (c[2] - com[2]).powi(2);
        rg_num += m * d2;
    }
    let rg = (rg_num / total_mass).sqrt();

    // Build 3D backbone scene
    let mut scene = Scene::new("PDB structure", "Å");
    let mut chain_summaries = Vec::new();
    let mut total_residues = 0usize;
    let mut unknown_residues = 0usize;
    for (ci, (cname, res)) in chains.iter().enumerate() {
        let seq: String = res.iter().map(|r| r.2).collect();
        total_residues += res.len();
        unknown_residues += res.iter().filter(|r| r.2 == 'X').count();
        chain_summaries.push(json!({
            "chain": cname,
            "residue_count": res.len(),
            "sequence": seq,
        }));
        if let Some((_, pts)) = ca_by_chain.iter().find(|(c, _)| c == cname) {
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
            sphere(&mut mesh, [a.coord[0] as f32, a.coord[1] as f32, a.coord[2] as f32], 0.6, [150, 180, 210], 6, 10);
        }
        scene.meshes.push(mesh);
    }
    if let Ok(glb) = scene.to_glb() {
        let _ = std::fs::write(out("scene.glb"), glb);
    }

    done(json!({
        "atom_count": atom_count,
        "hetatm_count": hetatm_count,
        "water_atom_count": water_count,
        "chain_count": chains.len(),
        "residue_count": total_residues,
        "unknown_residue_count": unknown_residues,
        "radius_of_gyration_A": rg,
        "center_of_mass_A": com,
        // `+ 0.0` turns a -0 into +0 (and changes nothing else): f64::min/max may return either
        // zero when a coordinate column holds both +0 and -0, and machines differ on which.
        "bbox_size_A": [hi[0] - lo[0] + 0.0, hi[1] - lo[1] + 0.0, hi[2] - lo[2] + 0.0],
        "alt_locations_dropped": structure.alt_dropped,
        "chains": chain_summaries,
    }));
}
