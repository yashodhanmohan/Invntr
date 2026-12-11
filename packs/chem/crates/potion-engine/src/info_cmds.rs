//! Read-only commands and the inspection agents use to see the drawing: formula, masses,
//! SMILES, MOL and SVG text.

use bench_chem::{Composition, Molecule, atom_valence, write_smiles};
use serde_json::{Value as J, json};

use crate::commands::{CommandSpec, always, atoms_param, f64p, has_atoms};
use crate::{Result, Session, cmd};

pub(crate) fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!("mol.info", "Structure Info", [], None, "{}: formula, molecular weight, exact mass, SMILES and the same for each fragment", always, info_cmd),
        cmd!("mol.smiles", "Copy SMILES", ["Structure"], Some("Ctrl+Shift+C"), "{}: the drawing as SMILES (fragments joined by `.`)", has_atoms, smiles_cmd),
        cmd!("mol.molfile", "MOL Text", [], None, "{}: the drawing as V2000 MOL text", has_atoms, molfile_cmd),
        cmd!("mol.svg", "SVG Text", [], None, "{pxPerBond?=30}: the drawing as SVG text", has_atoms, svg_cmd),
        cmd!(
            "mol.properties",
            "Drug-likeness",
            [],
            None,
            "{atoms?}: per fragment (or only the fragments holding `atoms`): calculated logP and MR (Wildman–Crippen), TPSA (Ertl, N and O; `tpsaEstimatedAtoms` counts N and O atoms outside the table, whose share is estimated), H-bond donors and acceptors (Lipinski), rotatable bonds, rings, aromatic rings, Fsp3, formal charge, rule-of-five violations and the Veber check",
            has_atoms,
            properties_cmd
        ),
    ]
}

fn round(v: f64, places: i32) -> f64 {
    let k = 10f64.powi(places);
    (v * k).round() / k
}

fn summary(m: &Molecule, ids: &[bench_chem::AtomId]) -> J {
    let c = Composition::of(m, ids);
    let sub = m.subset(ids);
    json!({
        "formula": c.formula(),
        "weight": round(c.weight(), 3),
        "exactMass": c.exact_mass().map(|v| round(v, 4)),
        "smiles": write_smiles(&sub),
        "atoms": ids.len(),
    })
}

/// Formula, masses and SMILES of the whole drawing and of each fragment.
pub fn info(m: &Molecule) -> J {
    let all: Vec<_> = m.atoms().map(|(id, _)| id).collect();
    let mut whole = summary(m, &all);
    let fragments: Vec<J> = m.components().iter().map(|part| summary(m, part)).collect();
    let mut warnings: Vec<J> = m
        .atoms()
        .filter(|(id, _)| atom_valence(m, *id).over_valent)
        .map(|(id, a)| json!({"atom": id.0, "message": format!("{} has more bonds than its valence allows", a.element.symbol())}))
        .collect();
    // No isotope mass table: a labelled atom is weighed as its element and has no exact mass.
    warnings.extend(m.atoms().filter_map(|(id, a)| {
        a.isotope.map(|iso| json!({"atom": id.0, "message": format!("isotope label {iso}{}: weight uses the element's standard weight, exact mass not given", a.element.symbol())}))
    }));
    let st = bench_chem::perceive_stereo(m);
    let stereo = json!({
        "centers": st.centers.iter().map(|(a, c)| json!({"atom": a.0, "label": c.label()})).collect::<Vec<_>>(),
        "doubleBonds": st.double_bonds.iter().map(|(b, c)| json!({"bond": b.0, "label": c.label()})).collect::<Vec<_>>(),
    });
    if let Some(o) = whole.as_object_mut() {
        o.insert("stereo".into(), stereo);
        o.insert("bonds".into(), json!(m.bond_count()));
        o.insert("fragments".into(), J::Array(fragments));
        o.insert("warnings".into(), J::Array(warnings));
    }
    whole
}

/// The whole session as JSON: every atom (with counted hydrogens), bond, the selection, the
/// structure info and history.
pub fn inspect(s: &Session) -> J {
    let m = s.molecule();
    json!({
        "name": s.doc.name,
        "path": s.path,
        "modified": s.modified,
        "atoms": m.atoms().map(|(id, a)| {
            let v = atom_valence(m, id);
            json!({"id": id.0, "element": a.element.symbol(), "pos": [round(a.pos[0], 4), round(a.pos[1], 4)], "charge": a.charge,
                   "isotope": a.isotope, "hydrogens": v.hydrogens, "hydrogensFixed": a.hydrogens.is_some(), "overValent": v.over_valent})
        }).collect::<Vec<_>>(),
        "bonds": m.bonds().map(|(id, b)| json!({"id": id.0, "a": b.a.0, "b": b.b.0, "order": b.order.name(), "stereo": b.stereo.name()})).collect::<Vec<_>>(),
        "graphics": s.doc.scheme.iter().map(|(id, g)| {
            let mut v = serde_json::to_value(g).unwrap_or(J::Null);
            if let Some(o) = v.as_object_mut() {
                o.insert("id".into(), json!(id.0));
            }
            v
        }).collect::<Vec<_>>(),
        "selection": {"atoms": s.selection.atoms.iter().map(|a| a.0).collect::<Vec<_>>(), "bonds": s.selection.bonds.iter().map(|b| b.0).collect::<Vec<_>>(), "graphics": s.selection.graphics.iter().map(|g| g.0).collect::<Vec<_>>()},
        "reaction": crate::scheme_cmds::reaction_info(&s.doc),
        "info": info(m),
        "history": s.history(),
        "canUndo": s.can_undo(),
        "canRedo": s.can_redo(),
    })
}

/// Drug-likeness numbers of one fragment, rounded for people.
pub fn properties(m: &Molecule, part: &[bench_chem::AtomId]) -> J {
    let sub = m.subset(part);
    let d = bench_chem::descriptors::describe(&sub);
    json!({
        "formula": Composition::of(m, part).formula(),
        "smiles": write_smiles(&sub),
        "weight": round(d.weight, 3),
        "logP": round(d.logp, 2),
        "mr": round(d.mr, 2),
        "tpsa": round(d.tpsa, 2),
        // N and O atoms outside Ertl's table, whose share of `tpsa` is the code's estimate
        "tpsaEstimatedAtoms": d.tpsa_estimated_atoms,
        "hbd": d.hbd,
        "hba": d.hba,
        "rotatableBonds": d.rotatable_bonds,
        "heavyAtoms": d.heavy_atoms,
        "rings": d.rings,
        "aromaticRings": d.aromatic_rings,
        "fractionCsp3": round(d.fraction_csp3, 3),
        "formalCharge": d.formal_charge,
        "lipinskiViolations": d.lipinski_violations,
        "veber": d.veber,
    })
}

fn properties_cmd(s: &mut Session, p: &J) -> Result<J> {
    let wanted = if p.get("atoms").is_some() || p.get("atom").is_some() { atoms_param(s, "mol.properties", p)? } else { Vec::new() };
    let m = s.molecule();
    let parts: Vec<J> =
        m.components().iter().filter(|part| wanted.is_empty() || part.iter().any(|a| wanted.contains(a))).map(|part| properties(m, part)).collect();
    Ok(json!({"fragments": parts}))
}

fn info_cmd(s: &mut Session, _: &J) -> Result<J> {
    let mut v = info(s.molecule());
    if let (Some(o), Some(r)) = (v.as_object_mut(), crate::scheme_cmds::reaction_info(&s.doc)) {
        o.insert("reaction".into(), r);
    }
    Ok(v)
}

fn smiles_cmd(s: &mut Session, _: &J) -> Result<J> {
    Ok(json!(write_smiles(s.molecule())))
}

fn molfile_cmd(s: &mut Session, _: &J) -> Result<J> {
    Ok(json!(crate::file_cmds::mol_text(s)?))
}

fn svg_cmd(s: &mut Session, p: &J) -> Result<J> {
    let px = f64p(p, "pxPerBond").unwrap_or(30.0).clamp(4.0, 400.0);
    Ok(json!(crate::file_cmds::svg_text(&s.doc, px)))
}
