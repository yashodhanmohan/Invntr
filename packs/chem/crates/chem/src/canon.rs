//! Canonical atom ranks: the same molecule gets the same ranks whatever order it was drawn in.
//! Ranks start from atom invariants (element, isotope, charge, connections, hydrogens, ring
//! membership, aromaticity), are refined by neighbour ranks until stable, and ties between
//! symmetry-equivalent atoms are broken one at a time.

use std::collections::{BTreeMap, BTreeSet};

use crate::{AtomId, BondOrder, Molecule, atom_valence};

/// Ranks, 0-based and all distinct, for every atom.
pub fn canonical_ranks(m: &Molecule, aromatic_atoms: &BTreeSet<AtomId>, ring_atoms: &BTreeSet<AtomId>) -> BTreeMap<AtomId, u32> {
    let adj = m.adjacency();
    let atoms: Vec<AtomId> = m.atoms().map(|(id, _)| id).collect();
    let invariant = |a: AtomId| {
        let atom = m.atom(a).ok();
        (
            atom.map_or(0, |x| x.element.number()),
            atom.and_then(|x| x.isotope).unwrap_or(0),
            atom.map_or(0, |x| x.charge),
            adj.get(&a).map_or(0, Vec::len),
            atom_valence(m, a).hydrogens,
            ring_atoms.contains(&a),
            aromatic_atoms.contains(&a),
        )
    };
    let mut ranks = dense(&atoms, |a| invariant(*a));
    loop {
        ranks = refine(m, &atoms, &adj, ranks);
        let classes: BTreeSet<u32> = ranks.values().copied().collect();
        if classes.len() == atoms.len() {
            return ranks;
        }
        // Break the lowest tie: double every rank, and pull one tied atom one below its class.
        let Some(tied) = (0..).take(atoms.len()).find(|r| ranks.values().filter(|v| **v == *r).count() > 1) else {
            return ranks;
        };
        let Some(pick) = atoms.iter().copied().find(|a| ranks.get(a) == Some(&tied)) else { return ranks };
        for (a, r) in ranks.iter_mut() {
            *r = *r * 2 + 1;
            if *a == pick {
                *r -= 1;
            }
        }
        ranks = dense(&atoms, |a| ranks.get(a).copied().unwrap_or(0));
    }
}

fn bond_code(o: BondOrder) -> u8 {
    match o {
        BondOrder::Single => 1,
        BondOrder::Double => 2,
        BondOrder::Triple => 3,
        BondOrder::Aromatic => 4,
    }
}

/// Repeat: each atom's key is its rank plus its sorted neighbour ranks (with bond orders),
/// until the number of classes stops growing.
fn refine(m: &Molecule, atoms: &[AtomId], adj: &BTreeMap<AtomId, Vec<(crate::BondId, AtomId)>>, mut ranks: BTreeMap<AtomId, u32>) -> BTreeMap<AtomId, u32> {
    let mut classes = ranks.values().collect::<BTreeSet<_>>().len();
    for _ in 0..atoms.len().max(1) {
        let next = dense(atoms, |a| {
            let mut around: Vec<(u32, u8)> = adj
                .get(a)
                .map(|v| v.iter().map(|(b, n)| (ranks.get(n).copied().unwrap_or(0), m.bond(*b).map_or(0, |x| bond_code(x.order)))).collect())
                .unwrap_or_default();
            around.sort_unstable();
            (ranks.get(a).copied().unwrap_or(0), around)
        });
        let n = next.values().collect::<BTreeSet<_>>().len();
        ranks = next;
        if n == classes {
            break;
        }
        classes = n;
    }
    ranks
}

/// Dense ranks (0, 1, 2…) of atoms ordered by `key`; equal keys share a rank.
fn dense<K: Ord>(atoms: &[AtomId], key: impl Fn(&AtomId) -> K) -> BTreeMap<AtomId, u32> {
    let mut keyed: Vec<(K, AtomId)> = atoms.iter().map(|a| (key(a), *a)).collect();
    keyed.sort_by(|x, y| x.0.cmp(&y.0));
    let mut out = BTreeMap::new();
    let mut rank = 0u32;
    for i in 0..keyed.len() {
        if i > 0 && keyed[i].0 != keyed[i - 1].0 {
            rank += 1;
        }
        out.insert(keyed[i].1, rank);
    }
    out
}
