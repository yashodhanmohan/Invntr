//! Drug-likeness numbers for a molecule: calculated logP and molar refractivity (Wildman–Crippen
//! atom contributions), topological polar surface area (Ertl), Lipinski hydrogen-bond donors and
//! acceptors, rotatable bonds, ring counts and the rule-of-five and Veber checks.
//!
//! The logP and MR table is `data/crippen.txt` (see ATTRIBUTION.md): SMARTS atom types tried in
//! file order, the first that matches an atom gives its contribution; hydrogens are typed too.
//! TPSA uses the published contributions of nitrogen and oxygen types (sulfur and phosphorus are
//! left out, as in the original method).

use std::sync::OnceLock;

use serde::Serialize;

use crate::smarts::{Bond, MatchGraph, Pattern};
use crate::{BondOrder, Composition, Element, Molecule, perceive_aromaticity, smallest_ring};

const CRIPPEN: &str = include_str!("../data/crippen.txt");

/// One atom type of the logP/MR table.
pub struct AtomType {
    pub id: String,
    pub pattern: Pattern,
    pub logp: f64,
    pub mr: f64,
}

/// The table, parsed once. Lines that do not parse are skipped (the test checks there are none).
pub fn crippen_types() -> &'static [AtomType] {
    static TYPES: OnceLock<Vec<AtomType>> = OnceLock::new();
    TYPES.get_or_init(|| parse_table(CRIPPEN).0)
}

/// Parsed types, and the lines that did not parse.
fn parse_table(text: &str) -> (Vec<AtomType>, Vec<String>) {
    let mut out = Vec::new();
    let mut bad = Vec::new();
    for line in text.lines() {
        if line.starts_with('#') || line.trim().is_empty() {
            continue;
        }
        let f: Vec<&str> = line.split('\t').collect();
        let (Some(id), Some(smarts), Some(logp)) = (f.first(), f.get(1), f.get(2)) else {
            bad.push(line.to_string());
            continue;
        };
        let mr = f.get(3).and_then(|v| v.trim().parse::<f64>().ok()).unwrap_or(0.0);
        match (Pattern::parse(smarts), logp.trim().parse::<f64>()) {
            (Ok(pattern), Ok(logp)) => out.push(AtomType { id: id.trim().to_string(), pattern, logp, mr }),
            _ => bad.push(line.to_string()),
        }
    }
    (out, bad)
}

/// Per-node atom type (index into [`crippen_types`]), `None` when nothing matches.
pub fn crippen_typing(g: &MatchGraph) -> Vec<Option<usize>> {
    let types = crippen_types();
    (0..g.nodes.len()).map(|n| types.iter().position(|t| g.matches_at(&t.pattern, n))).collect()
}

/// Calculated logP and molar refractivity.
pub fn crippen(m: &Molecule) -> (f64, f64) {
    let g = MatchGraph::new(m);
    let types = crippen_types();
    crippen_typing(&g).into_iter().flatten().filter_map(|i| types.get(i)).fold((0.0, 0.0), |(l, r), t| (l + t.logp, r + t.mr))
}

/// Topological polar surface area in Å², from nitrogen and oxygen atoms.
pub fn tpsa(m: &Molecule) -> f64 {
    tpsa_detail(m).0
}

/// TPSA and the number of N and O atoms whose type is not in the contribution table: their
/// share is estimated from the degree and hydrogen count (30.5 − 8.2·degree + 1.5·H for N,
/// 28.5 − 8.6·degree + 1.5·H for O, not below 0), a rule of this code, not of the published
/// table. Water and NH₄⁺ are two such atoms.
pub fn tpsa_detail(m: &Molecule) -> (f64, usize) {
    let mut estimated = 0usize;
    let g = MatchGraph::new(m);
    let adj = m.adjacency();
    let mut total = 0.0;
    for (n, node) in g.nodes.iter().enumerate() {
        let Some(atom) = node.atom else { continue };
        if node.element != Element::N && node.element != Element::O {
            continue;
        }
        let h = g.hydrogens(n) as u32;
        let heavy: Vec<Bond> = g.neighbors(n).iter().filter(|(x, _)| g.nodes.get(*x).is_some_and(|a| a.element != Element::H)).map(|(_, b)| *b).collect();
        let count = |k: Bond| heavy.iter().filter(|b| **b == k).count() as u32;
        let (single, double, triple, arom) = (count(Bond::Single), count(Bond::Double), count(Bond::Triple), count(Bond::Aromatic));
        let degree = heavy.len() as u32;
        let charge = node.charge;
        let in3 = adj.get(&atom).into_iter().flatten().any(|(bid, _)| smallest_ring(m, &adj, *bid).is_some_and(|r| r.len() == 3));
        let tabled = if node.element == Element::N { tpsa_n(degree, h, charge, single, double, triple, arom, in3) } else { tpsa_o(degree, h, charge, single, double, arom, in3) };
        total += match tabled {
            Some(v) => v,
            None => {
                estimated += 1;
                if node.element == Element::N { (30.5 - f64::from(degree) * 8.2 + f64::from(h) * 1.5).max(0.0) } else { (28.5 - f64::from(degree) * 8.6 + f64::from(h) * 1.5).max(0.0) }
            }
        };
    }
    (total, estimated)
}

#[allow(clippy::too_many_arguments)]
fn tpsa_n(degree: u32, h: u32, charge: i8, single: u32, double: u32, triple: u32, arom: u32, in3: bool) -> Option<f64> {
    Some(match (degree, h, charge) {
        (1, 0, 0) if triple == 1 => 23.79,
        (1, 1, 0) if double == 1 => 23.85,
        (1, 2, 0) if single == 1 => 26.02,
        (1, 2, 1) if double == 1 => 25.59,
        (1, 3, 1) if single == 1 => 27.64,
        (2, 0, 0) if single == 1 && double == 1 => 12.36,
        (2, 0, 0) if triple == 1 && double == 1 => 13.60,
        (2, 1, 0) if single == 2 && in3 => 21.94,
        (2, 1, 0) if single == 2 => 12.03,
        (2, 0, 1) if triple == 1 && single == 1 => 4.36,
        (2, 1, 1) if double == 1 && single == 1 => 13.97,
        (2, 2, 1) if single == 2 => 16.61,
        (2, 0, 0) if arom == 2 => 12.89,
        (2, 1, 0) if arom == 2 => 15.79,
        (2, 1, 1) if arom == 2 => 14.14,
        (3, 0, 0) if single == 3 && in3 => 3.01,
        (3, 0, 0) if single == 3 => 3.24,
        (3, 0, 0) if single == 1 && double == 2 => 11.68,
        (3, 0, 1) if single == 2 && double == 1 => 3.01,
        (3, 1, 1) if single == 3 => 4.44,
        (3, 0, 0) if arom == 3 => 4.41,
        (3, 0, 0) if single == 1 && arom == 2 => 4.93,
        (3, 0, 0) if double == 1 && arom == 2 => 8.39,
        (3, 0, 1) if arom == 3 => 4.10,
        (3, 0, 1) if single == 1 && arom == 2 => 3.88,
        (4, 0, 1) if single == 4 => 0.0,
        _ => return None,
    })
}

fn tpsa_o(degree: u32, h: u32, charge: i8, single: u32, double: u32, arom: u32, in3: bool) -> Option<f64> {
    Some(match (degree, h, charge) {
        (1, 0, 0) if double == 1 => 17.07,
        (1, 1, 0) if single == 1 => 20.23,
        (1, 0, -1) if single == 1 => 23.06,
        (2, 0, 0) if single == 2 && in3 => 12.53,
        (2, 0, 0) if single == 2 => 9.23,
        (2, 0, 0) if arom == 2 => 13.14,
        _ => return None,
    })
}

/// Rotatable bonds, strict: single, not in a ring, between two atoms with other heavy neighbours,
/// neither end on a triple bond or a CX₃ / C(CH₃)₃ rotor, and not an amide-like C(=X)–N/O/S bond.
pub fn rotatable_bonds(m: &Molecule) -> usize {
    let arom = perceive_aromaticity(m);
    let adj = m.adjacency();
    let heavy = |a| adj.get(&a).map_or(0, |v| v.iter().filter(|(_, n)| m.atom(*n).is_ok_and(|x| x.element != Element::H)).count());
    let element = |a| m.atom(a).map(|x| x.element).ok();
    let has_triple = |a| adj.get(&a).into_iter().flatten().any(|(b, _)| m.bond(*b).is_ok_and(|b| b.order == BondOrder::Triple));
    let symmetric_rotor = |a| {
        if element(a) != Some(Element::C) {
            return false;
        }
        let nbrs: Vec<_> = adj.get(&a).into_iter().flatten().map(|(_, n)| *n).collect();
        let halogen = |e| nbrs.iter().filter(|n| element(**n) == Some(e)).count() >= 3;
        let methyls = nbrs.iter().filter(|n| element(**n) == Some(Element::C) && heavy(**n) == 1).count() >= 3;
        halogen(Element::F) || halogen(Element::CL) || halogen(Element::BR) || methyls
    };
    // C with three heavy neighbours, double-bonded to N, O or S (charged N for amidinium).
    // Aliphatic only: a C=N inside an aromatic ring is not a carbonyl.
    let carbonyl_like = |a, charged: bool| {
        element(a) == Some(Element::C)
            && !arom.atoms.contains(&a)
            && heavy(a) == 3
            && adj.get(&a).into_iter().flatten().any(|(b, n)| {
                !arom.bonds.contains(b)
                    && m.bond(*b).is_ok_and(|b| b.order == BondOrder::Double)
                    && m.atom(*n).is_ok_and(|x| {
                        if charged { x.element == Element::N && x.charge > 0 } else { [Element::N, Element::O, Element::S].contains(&x.element) }
                    })
            })
    };
    let hetero_end = |a| match element(a) {
        Some(Element::N) => true,
        Some(Element::O) => !arom.atoms.contains(&a),
        Some(Element::S) => !arom.atoms.contains(&a) && heavy(a) > 1,
        _ => false,
    };
    let amide_like = |x, y| (carbonyl_like(x, false) && hetero_end(y)) || (carbonyl_like(x, true) && element(y) == Some(Element::N) && heavy(y) > 1);
    m.bonds()
        .filter(|(bid, b)| {
            b.order == BondOrder::Single
                && !arom.bonds.contains(bid)
                && smallest_ring(m, &adj, *bid).is_none()
                && heavy(b.a) > 1
                && heavy(b.b) > 1
                && !has_triple(b.a)
                && !has_triple(b.b)
                && !symmetric_rotor(b.a)
                && !symmetric_rotor(b.b)
                && !amide_like(b.a, b.b)
                && !amide_like(b.b, b.a)
        })
        .count()
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Descriptors {
    pub weight: f64,
    pub logp: f64,
    /// Molar refractivity, cm³/mol.
    pub mr: f64,
    /// Topological polar surface area, Å².
    pub tpsa: f64,
    /// N and O atoms whose TPSA share was estimated, not taken from the table ([`tpsa_detail`]);
    /// when not 0, `tpsa` is not Ertl's value.
    pub tpsa_estimated_atoms: usize,
    /// Hydrogens on N and O (Lipinski).
    pub hbd: usize,
    /// N and O atoms (Lipinski).
    pub hba: usize,
    pub rotatable_bonds: usize,
    pub heavy_atoms: usize,
    pub rings: usize,
    pub aromatic_rings: usize,
    /// sp3 carbons over all carbons.
    pub fraction_csp3: f64,
    pub formal_charge: i64,
    /// Rule-of-five breaches: MW > 500, logP > 5, donors > 5, acceptors > 10.
    pub lipinski_violations: usize,
    /// Rotatable bonds ≤ 10 and TPSA ≤ 140 Å².
    pub veber: bool,
}

pub fn describe(m: &Molecule) -> Descriptors {
    let (logp, mr) = crippen(m);
    let (tpsa, tpsa_estimated_atoms) = tpsa_detail(m);
    let g = MatchGraph::new(m);
    let arom = perceive_aromaticity(m);
    let mut hbd = 0;
    let mut hba = 0;
    let mut carbons = 0usize;
    let mut sp3 = 0usize;
    for (n, node) in g.nodes.iter().enumerate() {
        if node.atom.is_none() {
            continue;
        }
        if node.element == Element::N || node.element == Element::O {
            hba += 1;
            hbd += g.hydrogens(n);
        }
        if node.element == Element::C {
            carbons += 1;
            if !node.aromatic && g.neighbors(n).iter().all(|(_, b)| *b == Bond::Single) {
                sp3 += 1;
            }
        }
    }
    let heavy_atoms = m.atoms().filter(|(_, a)| a.element != Element::H).count();
    let rings = (m.bond_count() + m.components().len()).saturating_sub(m.atom_count());
    let ring_list = crate::rings(m);
    let aromatic_rings = ring_list.iter().filter(|r| r.iter().all(|a| arom.atoms.contains(a))).count();
    let comp = Composition::whole(m);
    let weight = comp.weight();
    let rotatable = rotatable_bonds(m);
    let lipinski_violations = [weight > 500.0, logp > 5.0, hbd > 5, hba > 10].into_iter().filter(|x| *x).count();
    Descriptors {
        weight,
        logp,
        mr,
        tpsa,
        tpsa_estimated_atoms,
        hbd,
        hba,
        rotatable_bonds: rotatable,
        heavy_atoms,
        rings,
        aromatic_rings,
        fraction_csp3: if carbons == 0 { 0.0 } else { sp3 as f64 / carbons as f64 },
        formal_charge: comp.charge,
        lipinski_violations,
        veber: rotatable <= 10 && tpsa <= 140.0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_table_line_parses() {
        let (types, bad) = parse_table(CRIPPEN);
        assert!(bad.is_empty(), "unparsed lines: {bad:?}");
        assert!(types.len() > 100, "{}", types.len());
        assert!(CRIPPEN.contains("BSD license"), "the table keeps its licence header");
    }
}
