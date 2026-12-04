//! Ring perception for drawing: which bonds sit in a ring and the smallest ring through a bond.

use std::collections::{BTreeMap, VecDeque};

use crate::{AtomId, BondId, Molecule};

/// Above this many bonds, ring searches are skipped (drawing still works, rings are not shaded
/// inward): keeps hostile inputs from going quadratic.
const MAX_RING_SEARCH_BONDS: usize = 5_000;

/// The atoms of the smallest ring containing `bond`, in ring order starting at its first atom;
/// `None` for chain bonds.
pub fn smallest_ring(m: &Molecule, adj: &BTreeMap<AtomId, Vec<(BondId, AtomId)>>, bond: BondId) -> Option<Vec<AtomId>> {
    if m.bond_count() > MAX_RING_SEARCH_BONDS {
        return None;
    }
    let b = m.bond(bond).ok()?;
    // Shortest path from a to b that does not use the bond itself.
    let mut prev: BTreeMap<AtomId, AtomId> = BTreeMap::new();
    let mut queue = VecDeque::from([b.a]);
    prev.insert(b.a, b.a);
    while let Some(x) = queue.pop_front() {
        if x == b.b {
            break;
        }
        for (via, n) in adj.get(&x).map(Vec::as_slice).unwrap_or_default() {
            if *via == bond || prev.contains_key(n) {
                continue;
            }
            prev.insert(*n, x);
            queue.push_back(*n);
        }
    }
    if !prev.contains_key(&b.b) {
        return None;
    }
    let mut path = vec![b.b];
    let mut x = b.b;
    while x != b.a {
        x = *prev.get(&x)?;
        path.push(x);
    }
    path.reverse();
    Some(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Atom, BondOrder, Element};

    #[test]
    fn finds_the_six_ring_and_skips_chains() {
        let mut m = Molecule::new();
        let ids: Vec<AtomId> = (0..7).map(|i| m.add_atom(Atom::new(Element::C, [i as f64, 0.0])).unwrap()).collect();
        let mut ring_bond = None;
        for i in 0..6 {
            let b = m.add_bond(ids[i], ids[(i + 1) % 6], BondOrder::Single).unwrap();
            ring_bond.get_or_insert(b);
        }
        let tail = m.add_bond(ids[0], ids[6], BondOrder::Single).unwrap();
        let adj = m.adjacency();
        assert_eq!(smallest_ring(&m, &adj, ring_bond.unwrap()).map(|r| r.len()), Some(6));
        assert_eq!(smallest_ring(&m, &adj, tail), None);
    }
}
