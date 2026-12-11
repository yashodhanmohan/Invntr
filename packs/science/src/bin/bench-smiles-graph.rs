#![forbid(unsafe_code)]

use bench_protocol::{Request, done, fail};
use bench_science::smiles::MolGraph;
use serde_json::json;

fn main() {
    let req = Request::read();
    let smiles = req
        .str("smiles")
        .unwrap_or_else(|| fail("missing required input 'smiles'", None));
    let mol = MolGraph::parse_smiles(smiles).unwrap_or_else(|e| {
        fail(
            &format!("SMILES parse error: {e}"),
            Some("check ring closures, brackets and atom symbols; write pyrrole-type nitrogens as [nH]"),
        )
    });
    let logp = req.f64("logp");
    if let Some(l) = logp {
        if !l.is_finite() {
            fail("'logp' must be a finite number", None);
        }
    }

    let formula = mol.formula();
    // Monoisotopic mass of the neutral atoms (no electron correction), as PubChem reports it for ions.
    let (exact_mass, avg_mass) = mol.masses().unwrap_or_else(|e| fail(&e, None));
    let rdbe = mol.rdbe();
    let heavy_atoms = mol.atoms.iter().filter(|a| a.symbol != "H").count();
    let aromatic_atoms = mol.atoms.iter().filter(|a| a.aromatic).count();
    let rings = mol.ring_count();
    let hbd = mol.hbd();
    let hba = mol.hba();
    let rot_bonds = mol.rotatable_bonds();
    let mut warnings: Vec<String> = Vec::new();
    let tpsa = match mol.tpsa_checked() {
        Ok(t) => Some(t),
        Err(atoms) => {
            warnings.push(format!(
                "no TPSA: these N/O atoms have no Ertl contribution in this instrument: {}. Write charged groups in neutral form where that is the same molecule (nitro as N(=O)=O)",
                atoms.join("; ")
            ));
            None
        }
    };
    if mol.components() > 1 {
        warnings.push("more than one fragment ('.'): every reading is for all fragments together".into());
    }

    // Rule-of-five criteria (Lipinski et al. 1997): MW > 500, HBD > 5, HBA > 10, logP > 5.
    // logP is counted only when the caller gives it; this instrument does not estimate it.
    let lipinski_violations = usize::from(avg_mass > 500.0)
        + usize::from(hbd > 5)
        + usize::from(hba > 10)
        + usize::from(logp.is_some_and(|l| l > 5.0));
    if logp.is_none() {
        warnings.push("rule of five checked on MW, HBD and HBA only: give 'logp' to check the fourth criterion".into());
    }
    let veber_pass = tpsa.map(|t| rot_bonds <= 10 && t <= 140.0);

    done(json!({
        "smiles": smiles.trim(),
        "formula": formula,
        "ion_charge": mol.total_charge(),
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
        "lipinski_violations": lipinski_violations,
        "lipinski_logp_checked": logp.is_some(),
        "lipinski_pass": lipinski_violations == 0,
        "veber_pass": veber_pass,
        "warnings": warnings,
    }));
}
