//! Aromaticity (Hückel 4n+2 over small rings and pairs of fused rings) and kekulization (turning
//! aromatic bonds into alternating single and double bonds).
//!
//! The electron model is the textbook one: a ring carbon in a double bond gives one π electron
//! (zero for an exocyclic C=O style double bond to a heteroatom); a neutral nitrogen with three
//! connections or a hydrogen (pyrrole), oxygen, sulfur and selenium give two; a pyridine-type
//! nitrogen gives one; a carbanion two; a carbocation zero. Anything else (an sp3 atom) makes the
//! ring non-aromatic.

use std::collections::{BTreeMap, BTreeSet};

use crate::{AtomId, BondId, BondOrder, Element, Molecule, atom_valence, smallest_ring};

/// Kekulization stops after this many search steps (hostile, huge aromatic systems).
const MAX_KEKULE_STEPS: usize = 200_000;

/// The aromatic atoms and bonds of a molecule.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Aromaticity {
    pub atoms: BTreeSet<AtomId>,
    pub bonds: BTreeSet<BondId>,
}

/// Every distinct smallest ring through a ring bond, as atom lists in ring order.
pub fn rings(m: &Molecule) -> Vec<Vec<AtomId>> {
    let adj = m.adjacency();
    let mut seen: BTreeSet<Vec<AtomId>> = BTreeSet::new();
    let mut out = Vec::new();
    for (bid, _) in m.bonds() {
        if let Some(ring) = smallest_ring(m, &adj, bid) {
            let mut key = ring.clone();
            key.sort();
            if seen.insert(key) {
                out.push(ring);
            }
        }
    }
    out
}

fn ring_bonds(m: &Molecule, ring: &[AtomId]) -> Vec<BondId> {
    (0..ring.len()).filter_map(|i| m.bond_between(ring[i], ring[(i + 1) % ring.len()])).collect()
}

/// π electrons atom `a` gives to a ring, or `None` when it cannot be part of an aromatic ring.
/// `in_rings` holds every atom that is in some ring (double bonds into them count as endocyclic).
fn pi_electrons(m: &Molecule, a: AtomId, in_rings: &BTreeSet<AtomId>) -> Option<u32> {
    let atom = m.atom(a).ok()?;
    let nbrs = m.neighbors(a);
    let mut double_in_ring = false;
    let mut double_exo_hetero = false;
    let mut aromatic_bond = false;
    for (b, n) in &nbrs {
        let bond = m.bond(*b).ok()?;
        match bond.order {
            BondOrder::Double => {
                if in_rings.contains(n) {
                    double_in_ring = true;
                } else if m.atom(*n).is_ok_and(|x| matches!(x.element.number(), 7 | 8 | 16)) {
                    double_exo_hetero = true;
                } else {
                    // An exocyclic C=C (fulvene-like) takes the atom out of the π system.
                    return None;
                }
            }
            BondOrder::Triple => return None,
            BondOrder::Aromatic => aromatic_bond = true,
            BondOrder::Single => {}
        }
    }
    let h = u32::from(atom_valence(m, a).hydrogens);
    let degree = nbrs.len() as u32;
    let q = atom.charge;
    match atom.element.number() {
        // carbon (and silicon-free organic subset): sp2 with a double bond, or an ion
        6 => {
            if double_in_ring || (aromatic_bond && degree + h <= 3) {
                Some(1)
            } else if double_exo_hetero {
                Some(0)
            } else if q == -1 && degree + h == 3 {
                Some(2)
            } else if q == 1 && degree + h == 3 {
                Some(0)
            } else {
                None
            }
        }
        // boron: empty p orbital
        5 if degree + h == 3 && q == 0 => Some(0),
        // nitrogen and phosphorus
        7 | 15 => {
            if double_in_ring {
                Some(1)
            } else if (q == 0 && degree + h == 3) || (q == -1 && degree + h == 2) {
                Some(2)
            } else if aromatic_bond && q == 0 && degree == 2 && h == 0 {
                Some(1)
            } else {
                None
            }
        }
        // oxygen, sulfur, selenium
        8 | 16 | 34 => {
            if double_in_ring && q == 1 {
                Some(1)
            } else if q == 0 && degree == 2 && !double_in_ring {
                Some(2)
            } else {
                None
            }
        }
        _ => None,
    }
}

fn huckel(n: u32) -> bool {
    n >= 2 && (n - 2).is_multiple_of(4)
}

/// Which atoms and bonds are aromatic.
pub fn perceive(m: &Molecule) -> Aromaticity {
    let rings = rings(m);
    let in_rings: BTreeSet<AtomId> = rings.iter().flatten().copied().collect();
    let electrons: BTreeMap<AtomId, Option<u32>> = in_rings.iter().map(|a| (*a, pi_electrons(m, *a, &in_rings))).collect();
    let count = |atoms: &[AtomId]| -> Option<u32> { atoms.iter().map(|a| electrons.get(a).copied().flatten()).sum() };
    let mut out = Aromaticity::default();
    let add = |out: &mut Aromaticity, ring: &[AtomId]| {
        out.atoms.extend(ring.iter().copied());
        out.bonds.extend(ring_bonds(m, ring));
    };
    // Rings larger than 8 are left alone (macrocycles), but fused pairs may reach 14.
    let small: Vec<&Vec<AtomId>> = rings.iter().filter(|r| r.len() <= 8).collect();
    for r in &small {
        if count(r).is_some_and(huckel) {
            add(&mut out, r);
        }
    }
    // Two fused rings (sharing exactly one bond) aromatic together: azulene, some heterocycles.
    for (i, a) in small.iter().enumerate() {
        for b in small.iter().skip(i + 1) {
            let shared: Vec<&AtomId> = a.iter().filter(|x| b.contains(x)).collect();
            if shared.len() != 2 {
                continue;
            }
            let union: BTreeSet<AtomId> = a.iter().chain(b.iter()).copied().collect();
            let union: Vec<AtomId> = union.into_iter().collect();
            if a.iter().all(|x| out.atoms.contains(x)) && b.iter().all(|x| out.atoms.contains(x)) {
                continue;
            }
            if count(&union).is_some_and(huckel) {
                add(&mut out, a);
                add(&mut out, b);
            }
        }
    }
    out
}

/// Turn aromatic bonds into alternating single and double bonds. Atoms that need a double bond:
/// aromatic-bonded carbons, and nitrogens with two connections and no hydrogen (pyridine-type).
/// Returns an error when no assignment exists (a SMILES like `c1cccc1` without `[cH-]`).
pub fn kekulize(m: &mut Molecule) -> Result<(), crate::ChemError> {
    let aromatic: Vec<BondId> = m.bonds().filter(|(_, b)| b.order == BondOrder::Aromatic).map(|(id, _)| id).collect();
    if aromatic.is_empty() {
        return Ok(());
    }
    // Every aromatic bond becomes single first, then the matching makes some double.
    for b in &aromatic {
        m.bond_mut(*b)?.order = BondOrder::Single;
    }
    let atoms: BTreeSet<AtomId> = aromatic.iter().filter_map(|b| m.bond(*b).ok()).flat_map(|b| [b.a, b.b]).collect();
    let needs: BTreeSet<AtomId> = atoms
        .iter()
        .copied()
        .filter(|a| {
            let Ok(atom) = m.atom(*a) else { return false };
            let degree = m.neighbors(*a).len() as i32;
            let fixed_h = i32::from(atom.hydrogens.unwrap_or(0));
            let has_double = m.neighbors(*a).iter().any(|(b, _)| m.bond(*b).is_ok_and(|x| x.order != BondOrder::Single));
            if has_double {
                return false;
            }
            match (atom.element, atom.charge) {
                (e, 0) if e == Element::C => degree + fixed_h <= 3,
                (e, 1) if e == Element::N => degree + fixed_h <= 3,
                (e, 0) if e == Element::N || e.number() == 15 => degree + fixed_h == 2,
                (e, 1) if e == Element::O || e == Element::S => degree == 2,
                (e, 0) if e == Element::B => false,
                _ => false,
            }
        })
        .collect();
    // Candidate edges: aromatic bonds between two atoms that need a double bond.
    let mut edges: BTreeMap<AtomId, Vec<(BondId, AtomId)>> = BTreeMap::new();
    for b in &aromatic {
        if let Ok(bond) = m.bond(*b)
            && needs.contains(&bond.a)
            && needs.contains(&bond.b)
        {
            edges.entry(bond.a).or_default().push((*b, bond.b));
            edges.entry(bond.b).or_default().push((*b, bond.a));
        }
    }
    let order: Vec<AtomId> = {
        let mut v: Vec<AtomId> = needs.iter().copied().collect();
        // Fewest options first: chains and ring junctions settle quickly.
        v.sort_by_key(|a| (edges.get(a).map_or(0, Vec::len), *a));
        v
    };
    let mut matched: BTreeMap<AtomId, (BondId, AtomId)> = BTreeMap::new();
    let mut steps = 0usize;
    if !assign(&order, 0, &edges, &mut matched, &mut steps) {
        return Err(crate::ChemError::Invalid("cannot assign alternating double bonds to the aromatic system (an atom needs an explicit H or charge)".into()));
    }
    for (a, (b, _)) in &matched {
        if a < &matched.get(a).map_or(*a, |(_, o)| *o) {
            m.bond_mut(*b)?.order = BondOrder::Double;
        }
    }
    Ok(())
}

/// Backtracking perfect matching over `order`: each atom pairs with one unmatched neighbour.
fn assign(
    order: &[AtomId],
    i: usize,
    edges: &BTreeMap<AtomId, Vec<(BondId, AtomId)>>,
    matched: &mut BTreeMap<AtomId, (BondId, AtomId)>,
    steps: &mut usize,
) -> bool {
    *steps += 1;
    if *steps > MAX_KEKULE_STEPS {
        return false;
    }
    let Some(&a) = order.get(i) else { return true };
    if matched.contains_key(&a) {
        return assign(order, i + 1, edges, matched, steps);
    }
    for (b, n) in edges.get(&a).map(Vec::as_slice).unwrap_or_default() {
        if matched.contains_key(n) {
            continue;
        }
        matched.insert(a, (*b, *n));
        matched.insert(*n, (*b, a));
        if assign(order, i + 1, edges, matched, steps) {
            return true;
        }
        matched.remove(&a);
        matched.remove(n);
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Atom;

    fn ring(symbols: &[&str], orders: &[BondOrder]) -> Molecule {
        let mut m = Molecule::new();
        let n = symbols.len();
        let ids: Vec<AtomId> = symbols
            .iter()
            .enumerate()
            .map(|(i, s)| {
                let t = std::f64::consts::TAU * i as f64 / n as f64;
                m.add_atom(Atom::new(Element::from_symbol(s).unwrap(), [t.cos(), t.sin()])).unwrap()
            })
            .collect();
        for i in 0..n {
            m.add_bond(ids[i], ids[(i + 1) % n], orders[i]).unwrap();
        }
        m
    }

    use BondOrder::{Double as D, Single as S};

    #[test]
    fn benzene_pyridine_pyrrole_furan_are_aromatic() {
        assert_eq!(perceive(&ring(&["C"; 6], &[D, S, D, S, D, S])).atoms.len(), 6);
        assert_eq!(perceive(&ring(&["N", "C", "C", "C", "C", "C"], &[D, S, D, S, D, S])).atoms.len(), 6);
        assert_eq!(perceive(&ring(&["N", "C", "C", "C", "C"], &[S, D, S, D, S])).atoms.len(), 5);
        assert_eq!(perceive(&ring(&["O", "C", "C", "C", "C"], &[S, D, S, D, S])).atoms.len(), 5);
    }

    #[test]
    fn cyclohexene_and_cyclopentadiene_are_not() {
        assert!(perceive(&ring(&["C"; 6], &[D, S, S, S, S, S])).atoms.is_empty());
        assert!(perceive(&ring(&["C"; 5], &[D, S, D, S, S])).atoms.is_empty());
        // cyclooctatetraene: 8 electrons
        assert!(perceive(&ring(&["C"; 8], &[D, S, D, S, D, S, D, S])).atoms.is_empty());
    }

    #[test]
    fn kekulize_benzene_and_pyridine() {
        let mut m = ring(&["C"; 6], &[BondOrder::Aromatic; 6]);
        kekulize(&mut m).unwrap();
        assert_eq!(m.bonds().filter(|(_, b)| b.order == D).count(), 3);
        assert_eq!(perceive(&m).atoms.len(), 6);
        let mut m = ring(&["N", "C", "C", "C", "C", "C"], &[BondOrder::Aromatic; 6]);
        kekulize(&mut m).unwrap();
        assert_eq!(m.bonds().filter(|(_, b)| b.order == D).count(), 3);
    }

    #[test]
    fn kekulize_pyrrole_needs_the_nh() {
        let mut m = ring(&["N", "C", "C", "C", "C"], &[BondOrder::Aromatic; 5]);
        m.atom_mut(AtomId(0)).unwrap().hydrogens = Some(1);
        kekulize(&mut m).unwrap();
        assert_eq!(m.bonds().filter(|(_, b)| b.order == D).count(), 2);
        assert_eq!(crate::Composition::whole(&m).formula(), "C4H5N");
        // Without the H there is no valid assignment.
        let mut bad = ring(&["C"; 5], &[BondOrder::Aromatic; 5]);
        assert!(kekulize(&mut bad).is_err());
    }
}
