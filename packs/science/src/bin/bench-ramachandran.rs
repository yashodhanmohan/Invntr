#![forbid(unsafe_code)]
//! Backbone dihedral angles (phi, psi, omega) from N, CA and C atoms, with a coarse
//! classification into rectangular phi/psi boxes. See instruments/ramachandran/NOTES.md.

use bench_protocol::{Request, done, fail, out};
use bench_scene::{Mesh, Rgb, Scene, cylinder, sphere};
use bench_science::linalg::{dihedral_checked, dist3};
use bench_science::pdb::parse_single_model;
use bench_science::read_text_or_file;
use serde_json::{Value, json};

/// Longest C(i-1)-N(i) distance read as a peptide bond. The bond is about 1.33 Å; anything
/// longer than 2 Å is a chain break (missing residues), and no phi or omega is computed across it.
/// The 2 Å threshold is a convention of this instrument.
const MAX_PEPTIDE_A: f64 = 2.0;

struct Residue {
    chain: String,
    res_seq: i32,
    icode: String,
    res_name: String,
    n: Option<[f64; 3]>,
    ca: Option<[f64; 3]>,
    c: Option<[f64; 3]>,
}

impl Residue {
    fn label(&self) -> String {
        format!("{}:{}{}{}", self.chain, self.res_name, self.res_seq, self.icode)
    }
}

/// True when `x` lies in `[lo, hi]`, reading the angle +180 also as -180 (the same direction),
/// so a box that reaches -180 contains a reported +180.
fn within(x: f64, lo: f64, hi: f64) -> bool {
    (lo..=hi).contains(&x) || (x == 180.0 && lo <= -180.0)
}

/// Coarse boxes written for this instrument; they come from no reference and are not
/// MolProbity's contours (see NOTES.md).
fn classify_rama(phi: f64, psi: f64) -> (&'static str, &'static str) {
    let ss = if within(phi, -100.0, -30.0) && within(psi, -70.0, -10.0) {
        "helix"
    } else if within(phi, -180.0, -50.0) && within(psi, 80.0, 180.0) {
        "sheet"
    } else if within(phi, 30.0, 100.0) && within(psi, 0.0, 80.0) {
        "left_helix"
    } else {
        "coil"
    };
    let status = if ss == "helix" || ss == "sheet" {
        "favored"
    } else if (within(phi, -180.0, -20.0) && within(psi, -90.0, 180.0)) || (within(phi, 20.0, 110.0) && within(psi, -20.0, 90.0)) {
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
        "glycine" => [150, 150, 220],
        _ => [225, 65, 60],
    }
}

fn main() {
    let req = Request::read();
    let text = read_text_or_file(&req, "structure_text", "structure_file")
        .unwrap_or_else(|e| fail(&e, Some("provide PDB/mmCIF via structure_text or structure_file")));
    let structure = parse_single_model(&text).unwrap_or_else(|e| fail(&e, None));
    // A bond angle within 1 degree of 0 or 180 makes the dihedral undefined (convention).
    let min_sin = 1f64.to_radians().sin();

    // Residues of ATOM records in file order, keyed by chain, number and insertion code.
    let mut list: Vec<Residue> = Vec::new();
    for a in structure.atoms.iter().filter(|a| !a.is_hetatm) {
        let same = list.last().is_some_and(|r| r.chain == a.chain && r.res_seq == a.res_seq && r.icode == a.icode);
        if !same {
            if list.iter().any(|r| r.chain == a.chain && r.res_seq == a.res_seq && r.icode == a.icode) {
                fail(
                    &format!("residue {}:{}{}{} is listed in two separate places in the file", a.chain, a.res_name, a.res_seq, a.icode),
                    Some("each residue's atoms must be together, as the PDB format requires"),
                );
            }
            list.push(Residue { chain: a.chain.clone(), res_seq: a.res_seq, icode: a.icode.clone(), res_name: a.res_name.clone(), n: None, ca: None, c: None });
        }
        let r = list.last_mut().unwrap();
        match a.name.as_str() {
            "N" => r.n = Some(a.coord),
            "CA" => r.ca = Some(a.coord),
            "C" => r.c = Some(a.coord),
            _ => {}
        }
    }
    if list.is_empty() {
        fail("no ATOM records found", Some("the backbone atoms N, CA and C must be ATOM records"));
    }

    let mut rows = Vec::new();
    let mut degenerate: Vec<Value> = Vec::new();
    let (mut favored, mut allowed, mut outlier, mut helix, mut sheet, mut glycine) = (0usize, 0usize, 0usize, 0usize, 0usize, 0usize);
    let mut chain_breaks = 0usize;

    let mut scene = Scene::new("Ramachandran validation", "Å");
    let mut mesh = Mesh::new("Backbone");

    // Previous residue joined to `i` by a peptide bond: same chain, the next one in file order,
    // and C(i-1)-N(i) no longer than MAX_PEPTIDE_A.
    let bonded = |i: usize, j: usize| -> bool {
        let (a, b) = (&list[i], &list[j]);
        a.chain == b.chain && matches!((a.c, b.n), (Some(c), Some(n)) if dist3(c, n) <= MAX_PEPTIDE_A)
    };
    for i in 1..list.len() {
        if list[i].chain == list[i - 1].chain && list[i - 1].c.is_some() && list[i].n.is_some() && !bonded(i - 1, i) {
            chain_breaks += 1;
        }
    }

    for i in 0..list.len() {
        let cur = &list[i];
        let prev = if i > 0 && bonded(i - 1, i) { Some(&list[i - 1]) } else { None };
        let next = if i + 1 < list.len() && bonded(i, i + 1) { Some(&list[i + 1]) } else { None };

        let mut angle = |name: &str, pts: Option<[[f64; 3]; 4]>| -> Option<f64> {
            let p = pts?;
            match dihedral_checked(p[0], p[1], p[2], p[3], min_sin) {
                Ok(v) => Some(v),
                Err(reason) => {
                    degenerate.push(json!({"residue": cur.label(), "angle": name, "reason": reason}));
                    None
                }
            }
        };
        let phi = angle("phi", match (prev.and_then(|p| p.c), cur.n, cur.ca, cur.c) {
            (Some(a), Some(b), Some(c), Some(d)) => Some([a, b, c, d]),
            _ => None,
        });
        let psi = angle("psi", match (cur.n, cur.ca, cur.c, next.and_then(|p| p.n)) {
            (Some(a), Some(b), Some(c), Some(d)) => Some([a, b, c, d]),
            _ => None,
        });
        let omega = angle("omega", match (prev.and_then(|p| p.ca), prev.and_then(|p| p.c), cur.n, cur.ca) {
            (Some(a), Some(b), Some(c), Some(d)) => Some([a, b, c, d]),
            _ => None,
        });

        let mut col: Rgb = [160, 170, 185];
        if let (Some(ph), Some(ps)) = (phi, psi) {
            let (ss, box_status) = classify_rama(ph, ps);
            let st = if cur.res_name == "GLY" { "glycine" } else { box_status };
            match st {
                "favored" => favored += 1,
                "allowed" => allowed += 1,
                "glycine" => glycine += 1,
                _ => outlier += 1,
            }
            if ss == "helix" {
                helix += 1;
            }
            if ss == "sheet" {
                sheet += 1;
            }
            col = status_color(st);
            rows.push(json!({
                "residue": cur.label(),
                "phi_deg": ph,
                "psi_deg": ps,
                "omega_deg": omega,
                "secondary_structure": ss,
                "status": st,
            }));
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
    let degenerate_residues = {
        let mut r: Vec<&str> = degenerate.iter().filter(|d| d["angle"] != "omega").filter_map(|d| d["residue"].as_str()).collect();
        r.dedup();
        r.len()
    };

    let eval_n = rows.len();
    if eval_n == 0 {
        let why = if degenerate.is_empty() {
            "no residue has phi and psi: each needs N, CA and C, a bonded residue before it and one after it in the same chain".to_string()
        } else {
            format!("no residue has a defined phi and psi; first degenerate angle: {} {} ({})", degenerate[0]["residue"].as_str().unwrap_or(""), degenerate[0]["angle"].as_str().unwrap_or(""), degenerate[0]["reason"].as_str().unwrap_or(""))
        };
        fail(&why, Some("give at least three consecutive residues with N, CA and C and ordinary bond geometry"));
    }

    scene.meshes.push(mesh);
    if let Ok(glb) = scene.to_glb() {
        let _ = std::fs::write(out("scene.glb"), glb);
    }

    let assessed = favored + allowed + outlier;
    let pct = |c: usize, of: usize| if of > 0 { json!(c as f64 / of as f64 * 100.0) } else { Value::Null };
    let first_phi = rows.first().and_then(|r| r["phi_deg"].as_f64());
    let first_psi = rows.first().and_then(|r| r["psi_deg"].as_f64());

    done(json!({
        "evaluated_residues": eval_n,
        "assessed_residues": assessed,
        "glycine_residues": glycine,
        "favored_pct": pct(favored, assessed),
        "allowed_pct": pct(allowed, assessed),
        "outlier_pct": pct(outlier, assessed),
        "helix_pct": pct(helix, eval_n),
        "sheet_pct": pct(sheet, eval_n),
        "first_phi_deg": first_phi,
        "first_psi_deg": first_psi,
        "degenerate_residues": degenerate_residues,
        "chain_breaks": chain_breaks,
        "alt_locations_dropped": structure.alt_dropped,
        "degenerate": degenerate,
        "residues": rows,
    }));
}
