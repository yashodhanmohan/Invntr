#![forbid(unsafe_code)]

use bench_protocol::{Request, done, fail};
use bench_science::smiles::MolGraph;
use serde_json::json;

fn main() {
    let req = Request::read();
    let smiles = req
        .str("smiles")
        .unwrap_or_else(|| fail("missing required input 'smiles'", None));
    let mol = MolGraph::parse_smiles(smiles)
        .unwrap_or_else(|e| fail(&format!("SMILES parse error: {e}"), Some("check ring closures, brackets, and atom symbols")));

    let formula = mol.formula();
    let (exact_mass, avg_mass) = mol.masses().unwrap_or_else(|e| fail(&e, None));
    let rdbe = mol.rdbe();
    let heavy_atoms = mol.atoms.iter().filter(|a| a.symbol != "H").count();
    let aromatic_atoms = mol.atoms.iter().filter(|a| a.aromatic).count();
    let rings = mol.ring_count();
    let hbd = mol.hbd();
    let hba = mol.hba();
    let rot_bonds = mol.rotatable_bonds();
    let tpsa = mol.tpsa();

    let lipinski_violations = usize::from(avg_mass > 500.0)
        + usize::from(hbd > 5)
        + usize::from(hba > 10);
    let veber_pass = rot_bonds <= 10 && tpsa <= 140.0;

    done(json!({
        "smiles": smiles.trim(),
        "formula": formula,
        "exact_mass_Da": exact_mass,
        "mw_g_per_mol": avg_mass,
        "rdbe": rdbe,
        "heavy_atoms": heavy_atoms,
        "aromatic_atoms": aromatic_atoms,
        "rings": rings,
        "hbd": hbd,
        "hba": hba,
        "rotatable_bonds": rot_bonds,
        "tpsa_A2": tpsa,
        "lipinski_pass": lipinski_violations == 0,
        "veber_pass": veber_pass,
    }));
}
