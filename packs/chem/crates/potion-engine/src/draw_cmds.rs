//! Drawing commands: atoms, bonds, elements, charges, hydrogens and ring templates.

use bench_chem::{Atom, AtomId, BondOrder, BondStereo, Element, Molecule, Point};
use serde_json::{Value as J, json};

use crate::commands::{CommandSpec, always, atom_param, atoms_param, bad, bond_param, bonds_param, has_atoms, i64p, point, strp};
use crate::geometry::{Anchor, MERGE_RADIUS, Template, next_direction, place_template};
use crate::{Result, Session, cmd};

pub(crate) fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(
            "draw.atom",
            "Add Atom",
            [],
            None,
            "{at: [x, y], element?='C'}: add a lone atom; coordinates are in bond lengths, y up. Returns {atom}",
            always,
            draw_atom
        ),
        cmd!(
            "draw.bond",
            "Add Bond",
            [],
            None,
            "{from?: atom, at?: [x,y], to?: atom, toAt?: [x,y], order?='single', element?='C', stereo?: wedge|hash}: bond from atom `from` (or a new atom at `at`) to atom `to` (or a new atom at `toAt`, or one bond length in the best open direction). An end within 0.3 of an existing atom joins it. `stereo` wedges a single bond with its narrow end at the start. Returns {bond, a, b}",
            always,
            draw_bond
        ),
        cmd!(
            "draw.chain",
            "Add Chain",
            [],
            None,
            "{from?: atom, at?: [x,y], length: 1..50, element?='C'}: grow a zig-zag chain of `length` new atoms. Returns {atoms}",
            always,
            draw_chain
        ),
        cmd!(
            "atom.setElement",
            "Set Element",
            [],
            None,
            "{element: symbol, atoms?|atom?}: change atoms to an element (default the selected atoms)",
            has_atoms,
            set_element
        ),
        cmd!("atom.setCharge", "Set Charge", [], None, "{charge: -8..8, atoms?|atom?}: set formal charge", has_atoms, set_charge),
        cmd!("atom.increaseCharge", "Increase Charge", ["Structure"], Some("Plus"), "{atoms?|atom?}: formal charge +1", has_atoms, inc_charge),
        cmd!("atom.decreaseCharge", "Decrease Charge", ["Structure"], Some("Minus"), "{atoms?|atom?}: formal charge −1", has_atoms, dec_charge),
        cmd!(
            "atom.setHydrogens",
            "Set Hydrogens",
            [],
            None,
            "{count: 0..8 | null, atoms?|atom?}: fix the hydrogen count, or null to count from valence",
            has_atoms,
            set_hydrogens
        ),
        cmd!("atom.setIsotope", "Set Isotope", [], None, "{mass: 1..300 | null, atoms?|atom?}: label an isotope by mass number", has_atoms, set_isotope),
        cmd!("bond.setOrder", "Set Bond Order", [], None, "{order: single|double|triple|aromatic, bonds?|bond?}", has_atoms, set_order),
        cmd!("bond.cycleOrder", "Cycle Bond Order", [], None, "{bond}: single → double → triple → single", has_atoms, cycle_order),
        cmd!(
            "bond.setStereo",
            "Set Bond Stereo",
            [],
            None,
            "{bond, stereo: wedge|hash|none, atom?}: wedge or hash a single bond with its narrow end at `atom` (default the bond's first atom); `flip: true` swaps the narrow end",
            has_atoms,
            set_stereo
        ),
        cmd!(
            "template.add",
            "Add Ring",
            [],
            None,
            "{name: benzene|cyclopropane|cyclobutane|cyclopentane|cyclohexane|cycloheptane, at?: [x,y] | atom? | bond?}: place a ring centred on a point, sharing an atom, or fused on a bond. Returns {atoms}",
            always,
            add_template
        ),
        cmd!(
            "group.add",
            "Add Group",
            [],
            None,
            "{name, atom? | at?: [x,y]}: an abbreviated group (Ph, OMe, Boc, CO2H, …) replaces `atom` (it becomes the attachment atom) or a template (naphthalene, indole, …) bonds to it; with `at`, placed on its own. See group.list. Returns {atoms}",
            always,
            add_group
        ),
        cmd!("group.list", "Groups", [], None, "{}: every abbreviated group and template: name, aliases, kind, SMILES, formula", always, list_groups),
        cmd!("draw.molfile", "Paste MOL", [], None, "{text}: add the structure in MOL (V2000) text to the drawing", always, draw_molfile),
        cmd!(
            "draw.smiles",
            "Insert SMILES",
            [],
            None,
            "{text, at?: [x,y]}: add the molecule(s) in a SMILES string, laid out in 2D, centred on `at` or right of the drawing. Returns {atoms}",
            always,
            draw_smiles
        ),
    ]
}

fn element_param(cmd: &str, p: &J) -> Result<Element> {
    match strp(p, "element") {
        None => Ok(Element::C),
        Some(sym) => Element::from_symbol(sym.trim()).ok_or_else(|| bad(cmd, format!("`{sym}` is not an element symbol"))),
    }
}

fn order_param(cmd: &str, p: &J) -> Result<BondOrder> {
    match p.get("order") {
        None | Some(J::Null) => Ok(BondOrder::Single),
        Some(J::Number(n)) => BondOrder::parse(&n.to_string()).ok_or_else(|| bad(cmd, "`order` must be 1, 2, 3 or 4 (aromatic)")),
        Some(J::String(s)) => BondOrder::parse(s).ok_or_else(|| bad(cmd, "`order` must be single, double, triple or aromatic")),
        _ => Err(bad(cmd, "`order` must be single, double, triple or aromatic")),
    }
}

/// The atom at `p` if one is within reach, else a new atom of `element` there.
fn atom_at_or_new(m: &mut Molecule, p: Point, element: Element) -> Result<AtomId> {
    match m.atom_at(p, MERGE_RADIUS) {
        Some(id) => Ok(id),
        None => Ok(m.add_atom(Atom::new(element, p))?),
    }
}

fn draw_atom(s: &mut Session, p: &J) -> Result<J> {
    let at = point(p, "at").ok_or_else(|| bad("draw.atom", "`at` must be [x, y]"))?;
    let element = element_param("draw.atom", p)?;
    s.edit("Add Atom", |s| {
        let id = s.doc.molecule.add_atom(Atom::new(element, at))?;
        Ok(json!({"atom": id.0}))
    })
}

fn draw_bond(s: &mut Session, p: &J) -> Result<J> {
    const CMD: &str = "draw.bond";
    let from = atom_param(s, CMD, p, "from")?;
    let to = atom_param(s, CMD, p, "to")?;
    let at = point(p, "at");
    let to_at = point(p, "toAt");
    if from.is_none() && at.is_none() {
        return Err(bad(CMD, "give `from` (an atom id) or `at` ([x, y])"));
    }
    let order = order_param(CMD, p)?;
    let element = element_param(CMD, p)?;
    let stereo = match strp(p, "stereo") {
        None => BondStereo::None,
        Some(v) => BondStereo::parse(v).ok_or_else(|| bad(CMD, "`stereo` must be wedge, hash or none"))?,
    };
    s.edit("Add Bond", |s| {
        let m = &mut s.doc.molecule;
        let a = match (from, at) {
            (Some(a), _) => a,
            (None, Some(pt)) => atom_at_or_new(m, pt, Element::C)?,
            (None, None) => return Err(bad(CMD, "give `from` or `at`")),
        };
        let b = match (to, to_at) {
            (Some(b), _) => b,
            (None, Some(pt)) => atom_at_or_new(m, pt, element)?,
            (None, None) => {
                let here = m.atom(a)?.pos;
                let d = next_direction(m, a);
                atom_at_or_new(m, [here[0] + d[0], here[1] + d[1]], element)?
            }
        };
        if a == b {
            return Err(bad(CMD, "both ends are the same atom"));
        }
        let bond = m.add_bond(a, b, order)?;
        if stereo != BondStereo::None {
            m.set_bond_stereo(bond, stereo, a)?;
        }
        Ok(json!({"bond": bond.0, "a": a.0, "b": b.0}))
    })
}

fn draw_chain(s: &mut Session, p: &J) -> Result<J> {
    const CMD: &str = "draw.chain";
    let from = atom_param(s, CMD, p, "from")?;
    let at = point(p, "at");
    let length = i64p(p, "length").filter(|n| (1..=50).contains(n)).ok_or_else(|| bad(CMD, "`length` must be 1 to 50"))?;
    let element = element_param(CMD, p)?;
    if from.is_none() && at.is_none() {
        return Err(bad(CMD, "give `from` (an atom id) or `at` ([x, y])"));
    }
    s.edit("Add Chain", |s| {
        let m = &mut s.doc.molecule;
        let mut last = match (from, at) {
            (Some(a), _) => a,
            (None, Some(pt)) => atom_at_or_new(m, pt, element)?,
            (None, None) => return Err(bad(CMD, "give `from` or `at`")),
        };
        let mut atoms = Vec::new();
        // With `at`, the start atom is the first of the chain.
        if from.is_none() {
            atoms.push(last.0);
        }
        while atoms.len() < length as usize {
            let here = m.atom(last)?.pos;
            let d = next_direction(m, last);
            let next = m.add_atom(Atom::new(element, [here[0] + d[0], here[1] + d[1]]))?;
            m.add_bond(last, next, BondOrder::Single)?;
            atoms.push(next.0);
            last = next;
        }
        Ok(json!({"atoms": atoms}))
    })
}

fn each_atom(s: &mut Session, cmd: &'static str, label: &str, p: &J, f: impl Fn(&mut Atom) -> Result<()>) -> Result<J> {
    let ids = atoms_param(s, cmd, p)?;
    if ids.is_empty() {
        return Err(bad(cmd, "no atoms: give `atoms` or `atom`, or select atoms"));
    }
    s.edit(label, |s| {
        for id in &ids {
            f(s.doc.molecule.atom_mut(*id)?)?;
        }
        Ok(json!({"atoms": ids.iter().map(|a| a.0).collect::<Vec<_>>()}))
    })
}

fn set_element(s: &mut Session, p: &J) -> Result<J> {
    let el = strp(p, "element").and_then(|e| Element::from_symbol(e.trim())).ok_or_else(|| bad("atom.setElement", "`element` must be an element symbol"))?;
    each_atom(s, "atom.setElement", "Set Element", p, |a| {
        a.element = el;
        a.hydrogens = None;
        Ok(())
    })
}

fn set_charge(s: &mut Session, p: &J) -> Result<J> {
    let q = i64p(p, "charge").filter(|q| (-8..=8).contains(q)).ok_or_else(|| bad("atom.setCharge", "`charge` must be -8 to 8"))?;
    each_atom(s, "atom.setCharge", "Set Charge", p, |a| {
        a.charge = q as i8;
        Ok(())
    })
}

fn bump_charge(s: &mut Session, p: &J, cmd: &'static str, d: i8) -> Result<J> {
    each_atom(s, cmd, if d > 0 { "Increase Charge" } else { "Decrease Charge" }, p, |a| {
        let q = a.charge.saturating_add(d);
        if !(-8..=8).contains(&q) {
            return Err(bad(cmd, "charge stays within -8 to 8"));
        }
        a.charge = q;
        Ok(())
    })
}

fn inc_charge(s: &mut Session, p: &J) -> Result<J> {
    bump_charge(s, p, "atom.increaseCharge", 1)
}

fn dec_charge(s: &mut Session, p: &J) -> Result<J> {
    bump_charge(s, p, "atom.decreaseCharge", -1)
}

fn set_hydrogens(s: &mut Session, p: &J) -> Result<J> {
    let count = match p.get("count") {
        Some(J::Null) => None,
        _ => Some(i64p(p, "count").filter(|n| (0..=8).contains(n)).ok_or_else(|| bad("atom.setHydrogens", "`count` must be 0 to 8, or null"))? as u8),
    };
    each_atom(s, "atom.setHydrogens", "Set Hydrogens", p, |a| {
        a.hydrogens = count;
        Ok(())
    })
}

fn set_isotope(s: &mut Session, p: &J) -> Result<J> {
    let mass = match p.get("mass") {
        Some(J::Null) => None,
        _ => Some(i64p(p, "mass").filter(|n| (1..=300).contains(n)).ok_or_else(|| bad("atom.setIsotope", "`mass` must be 1 to 300, or null"))? as u16),
    };
    each_atom(s, "atom.setIsotope", "Set Isotope", p, |a| {
        a.isotope = mass;
        Ok(())
    })
}

fn set_order(s: &mut Session, p: &J) -> Result<J> {
    let order = order_param("bond.setOrder", p)?;
    if p.get("order").is_none() {
        return Err(bad("bond.setOrder", "`order` is required"));
    }
    let ids = bonds_param(s, "bond.setOrder", p)?;
    if ids.is_empty() {
        return Err(bad("bond.setOrder", "no bonds: give `bonds` or `bond`, or select bonds"));
    }
    s.edit("Set Bond Order", |s| {
        for id in &ids {
            let b = s.doc.molecule.bond_mut(*id)?;
            b.order = order;
            // Wedges belong to single bonds only.
            if order != BondOrder::Single {
                b.stereo = BondStereo::None;
            }
        }
        Ok(json!({"bonds": ids.iter().map(|b| b.0).collect::<Vec<_>>(), "order": order.name()}))
    })
}

fn cycle_order(s: &mut Session, p: &J) -> Result<J> {
    let id = bond_param(s, "bond.cycleOrder", p, "bond")?.ok_or_else(|| bad("bond.cycleOrder", "`bond` is required"))?;
    s.edit("Cycle Bond Order", |s| {
        let b = s.doc.molecule.bond_mut(id)?;
        b.order = b.order.cycled();
        if b.order != BondOrder::Single {
            b.stereo = BondStereo::None;
        }
        Ok(json!({"bond": id.0, "order": b.order.name()}))
    })
}

fn set_stereo(s: &mut Session, p: &J) -> Result<J> {
    const CMD: &str = "bond.setStereo";
    let id = bond_param(s, CMD, p, "bond")?.ok_or_else(|| bad(CMD, "`bond` is required"))?;
    let stereo = strp(p, "stereo").and_then(BondStereo::parse).ok_or_else(|| bad(CMD, "`stereo` must be wedge, hash or none"))?;
    let bond = s.molecule().bond(id)?.clone();
    let narrow = match (atom_param(s, CMD, p, "atom")?, p.get("flip").and_then(J::as_bool) == Some(true)) {
        (Some(a), _) => a,
        (None, true) => bond.b,
        (None, false) => bond.a,
    };
    s.edit("Set Bond Stereo", |s| {
        s.doc.molecule.set_bond_stereo(id, stereo, narrow)?;
        Ok(json!({"bond": id.0, "stereo": stereo.name(), "narrow": narrow.0}))
    })
}

fn add_template(s: &mut Session, p: &J) -> Result<J> {
    const CMD: &str = "template.add";
    let name = strp(p, "name").ok_or_else(|| bad(CMD, "`name` is required"))?;
    let t = Template::parse(name).ok_or_else(|| bad(CMD, format!("no ring template `{name}`")))?;
    let anchor = match (point(p, "at"), atom_param(s, CMD, p, "atom")?, bond_param(s, CMD, p, "bond")?) {
        (_, _, Some(b)) => Anchor::Bond(b),
        (_, Some(a), None) => Anchor::Atom(a),
        (Some(pt), None, None) => Anchor::Point(pt),
        (None, None, None) => return Err(bad(CMD, "give `at`, `atom` or `bond`")),
    };
    s.edit(&format!("Add {}", t.label()), |s| {
        let ids = place_template(&mut s.doc.molecule, t, anchor)?;
        Ok(json!({"atoms": ids.iter().map(|a| a.0).collect::<Vec<_>>()}))
    })
}

fn add_group(s: &mut Session, p: &J) -> Result<J> {
    const CMD: &str = "group.add";
    let name = strp(p, "name").ok_or_else(|| bad(CMD, "`name` is required"))?;
    let g = bench_chem::groups::find(name).ok_or_else(|| bad(CMD, format!("no group or template `{name}`; see group.list")))?;
    let target = atom_param(s, CMD, p, "atom")?;
    let at = point(p, "at");
    if target.is_none() && at.is_none() {
        return Err(bad(CMD, "give `atom` or `at`"));
    }
    s.edit(&format!("Add {}", g.name), |s| {
        let ids = match (target, at) {
            (Some(a), _) => bench_chem::groups::attach(&mut s.doc.molecule, a, g)?,
            (None, Some(pt)) => bench_chem::groups::place(&mut s.doc.molecule, pt, g)?,
            (None, None) => Vec::new(),
        };
        Ok(json!({"atoms": ids.iter().map(|a| a.0).collect::<Vec<_>>()}))
    })
}

fn list_groups(_: &mut Session, _: &J) -> Result<J> {
    use bench_chem::groups::{GROUPS, Kind, formula};
    Ok(J::Array(
        GROUPS
            .iter()
            .map(|g| {
                json!({
                    "name": g.name,
                    "aliases": g.aliases,
                    "kind": if g.kind == Kind::Group { "group" } else { "template" },
                    "smiles": g.smiles,
                    "formula": formula(g),
                    "about": g.about,
                })
            })
            .collect(),
    ))
}

fn draw_smiles(s: &mut Session, p: &J) -> Result<J> {
    let text = strp(p, "text").ok_or_else(|| bad("draw.smiles", "`text` is required"))?;
    let m = bench_chem::read_smiles(text)?;
    crate::file_cmds::insert_molecule(s, "Insert SMILES", m, point(p, "at"))
}

fn draw_molfile(s: &mut Session, p: &J) -> Result<J> {
    let text = strp(p, "text").ok_or_else(|| bad("draw.molfile", "`text` is required"))?;
    crate::file_cmds::import_mol_text(s, text)
}
