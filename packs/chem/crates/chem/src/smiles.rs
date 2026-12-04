//! SMILES output (OpenSMILES): a depth-first walk with ring-closure digits, branches in
//! parentheses and pieces joined by `.`. By default the output is canonical (atoms ordered by
//! [`canonical_ranks`]) and aromatic rings are written in lowercase, so one molecule always gives
//! one string however it was drawn.

use std::collections::{BTreeMap, BTreeSet};

use crate::aromatic::{Aromaticity, perceive, rings};
use crate::canon::canonical_ranks;
use crate::{AtomId, BondId, BondOrder, Molecule, atom_valence};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SmilesOptions {
    /// Lowercase aromatic atoms (`c1ccccc1`) instead of Kekulé form (`C1=CC=CC=C1`).
    pub aromatic: bool,
    /// Canonical atom order; otherwise atoms are visited in id order.
    pub canonical: bool,
}

impl Default for SmilesOptions {
    fn default() -> Self {
        SmilesOptions { aromatic: true, canonical: true }
    }
}

/// Canonical, aromatic SMILES.
pub fn write_smiles(m: &Molecule) -> String {
    write_smiles_with(m, SmilesOptions::default())
}

/// Above this many atoms the output is not canonical: ranking is quadratic in the worst case.
const MAX_CANONICAL_ATOMS: usize = 2_000;

pub fn write_smiles_with(m: &Molecule, opts: SmilesOptions) -> String {
    let opts = SmilesOptions { canonical: opts.canonical && m.atom_count() <= MAX_CANONICAL_ATOMS, ..opts };
    let adj = m.adjacency();
    let arom = if opts.aromatic { perceive(m) } else { Aromaticity::default() };
    let ranks: BTreeMap<AtomId, u32> = if opts.canonical {
        let ring_atoms: BTreeSet<AtomId> = rings(m).into_iter().flatten().collect();
        canonical_ranks(m, &arom.atoms, &ring_atoms)
    } else {
        m.atoms().map(|(id, _)| (id, id.0)).collect()
    };
    let centres = crate::stereo::defined_centers(m);
    let double_bonds: BTreeSet<BondId> = crate::stereo::perceive(m).double_bonds.keys().copied().collect();
    let mut parts: Vec<(u32, String)> = m
        .components()
        .iter()
        .map(|part| {
            let lowest = part.iter().filter_map(|a| ranks.get(a)).min().copied().unwrap_or(0);
            (
                lowest,
                Writer {
                    m,
                    adj: &adj,
                    arom: &arom,
                    ranks: &ranks,
                    children: BTreeMap::new(),
                    closures: BTreeMap::new(),
                    open: BTreeMap::new(),
                    out: String::new(),
                    centres: &centres,
                    double_bonds: &double_bonds,
                    directions: BTreeMap::new(),
                    parent: BTreeMap::new(),
                }
                .component(part),
            )
        })
        .collect();
    if opts.canonical {
        // Fragment order must not depend on drawing order either.
        parts.sort_by(|a, b| a.1.cmp(&b.1));
    } else {
        parts.sort_by_key(|p| p.0);
    }
    parts.into_iter().map(|p| p.1).collect::<Vec<_>>().join(".")
}

type Adjacency = BTreeMap<AtomId, Vec<(BondId, AtomId)>>;

struct Writer<'a> {
    m: &'a Molecule,
    adj: &'a Adjacency,
    arom: &'a Aromaticity,
    ranks: &'a BTreeMap<AtomId, u32>,
    /// Tree children of each atom, in output order
    children: BTreeMap<AtomId, Vec<(BondId, AtomId)>>,
    /// Ring-closure bonds at each atom: (bond, other atom)
    closures: BTreeMap<AtomId, Vec<(BondId, AtomId)>>,
    /// Ring digit assigned to an open closure bond
    open: BTreeMap<BondId, u32>,
    out: String,
    /// Stereo centres the drawing defines, and double bonds with E/Z.
    centres: &'a BTreeSet<AtomId>,
    double_bonds: &'a BTreeSet<BondId>,
    /// `/` or `\` for single bonds next to stereo double bonds.
    directions: BTreeMap<BondId, &'static str>,
    parent: BTreeMap<AtomId, AtomId>,
}

impl<'a> Writer<'a> {
    fn neighbors(&self, a: AtomId) -> &'a [(BondId, AtomId)] {
        self.adj.get(&a).map(Vec::as_slice).unwrap_or_default()
    }

    fn rank(&self, a: AtomId) -> u32 {
        self.ranks.get(&a).copied().unwrap_or(u32::MAX)
    }

    fn component(mut self, part: &[AtomId]) -> String {
        // Start at the lowest-ranked atom; ties (non-canonical mode) go to terminal atoms first.
        let Some(start) = part.iter().copied().min_by_key(|a| (self.rank(*a), self.neighbors(*a).len(), *a)) else {
            return String::new();
        };
        self.span(start);
        self.plan_directions();
        self.emit(start);
        self.out
    }

    /// Depth-first spanning tree, iterative (molecules can be long chains). Bonds left out of the
    /// tree are ring closures, recorded at both ends.
    fn span(&mut self, start: AtomId) {
        let mut visited = BTreeSet::new();
        let mut tree = BTreeSet::new();
        let mut order = Vec::new();
        let mut stack = vec![(start, None::<(BondId, AtomId)>)];
        while let Some((a, from)) = stack.pop() {
            if !visited.insert(a) {
                continue;
            }
            order.push(a);
            if let Some((b, parent)) = from {
                tree.insert(b);
                self.children.entry(parent).or_default().push((b, a));
                self.parent.insert(a, parent);
            }
            let mut next: Vec<(BondId, AtomId)> = self.neighbors(a).iter().copied().filter(|(_, n)| !visited.contains(n)).collect();
            // Highest rank pushed first, so the lowest is walked first.
            next.sort_by_key(|(_, n)| std::cmp::Reverse(self.rank(*n)));
            stack.extend(next.into_iter().map(|(b, n)| (n, Some((b, a)))));
        }
        for a in &order {
            let mut ring: Vec<(BondId, AtomId)> = self.neighbors(*a).iter().copied().filter(|(b, _)| !tree.contains(b)).collect();
            ring.sort_by_key(|(_, n)| self.rank(*n));
            if !ring.is_empty() {
                self.closures.insert(*a, ring);
            }
        }
        // Branches: the child with the smallest subtree goes in parentheses first, the main
        // chain continues last; ties by rank.
        let sizes = subtree_sizes(&self.children, start);
        for list in self.children.values_mut() {
            list.sort_by_key(|(_, n)| (sizes.get(n).copied().unwrap_or(0), self.ranks.get(n).copied().unwrap_or(u32::MAX)));
        }
    }

    /// For each stereo double bond a=b, mark one tree bond at each end with `/` or `\\` so the
    /// written sides match the drawing: a substituent's written side is its side of the line
    /// a→b, so cis pairs share a side and trans pairs do not.
    fn plan_directions(&mut self) {
        for db in self.double_bonds.iter().copied() {
            let Ok(bond) = self.m.bond(db) else { continue };
            let (a, b) = (bond.a, bond.b);
            let (Ok(pa), Ok(pb)) = (self.m.atom(a).map(|x| x.pos), self.m.atom(b).map(|x| x.pos)) else { continue };
            let mut planned: Vec<(BondId, &'static str)> = Vec::new();
            for x in [a, b] {
                let other = if x == a { b } else { a };
                // A tree bond from x to a substituent (ring closures can't carry the mark).
                let pick = self.neighbors(x).iter().copied().find(|(sb, s)| {
                    *s != other
                        && (self.parent.get(s) == Some(&x) || self.parent.get(&x) == Some(s))
                        && self.m.bond(*sb).is_ok_and(|q| q.order == BondOrder::Single)
                });
                let Some((sb, sub)) = pick else {
                    planned.clear();
                    break;
                };
                let Ok(ps) = self.m.atom(sub).map(|q| q.pos) else { break };
                let side = (pb[0] - pa[0]) * (ps[1] - pa[1]) - (pb[1] - pa[1]) * (ps[0] - pa[0]);
                let up = side > 0.0;
                // `X/S` puts S above X; `S/X` puts S below.
                let x_first = self.parent.get(&sub) == Some(&x);
                let slash = if x_first { up } else { !up };
                planned.push((sb, if slash { "/" } else { "\\" }));
            }
            if planned.len() == 2 && planned.iter().all(|(b, sym)| self.directions.get(b).is_none_or(|have| have == sym)) {
                self.directions.extend(planned);
            }
        }
    }

    fn bond_symbol(&self, b: BondId) -> &'static str {
        if let Some(d) = self.directions.get(&b) {
            return d;
        }
        let Ok(bond) = self.m.bond(b) else { return "" };
        if self.arom.bonds.contains(&b) {
            return "";
        }
        match bond.order {
            BondOrder::Double => "=",
            BondOrder::Triple => "#",
            BondOrder::Aromatic => ":",
            // A single bond between two aromatic atoms (biphenyl) must be explicit.
            BondOrder::Single if self.arom.atoms.contains(&bond.a) && self.arom.atoms.contains(&bond.b) => "-",
            BondOrder::Single => "",
        }
    }

    /// `@@` (true) or `@` (false) for atom `a` in the order its neighbours are written: the
    /// atom before it, its implicit hydrogen, its ring closures, then its branches and chain.
    fn written_chirality(&self, a: AtomId, via: Option<BondId>) -> Option<bool> {
        let mut order: Vec<Option<AtomId>> = Vec::new();
        if let Some(b) = via
            && let Some(p) = self.m.bond(b).ok().and_then(|x| x.other(a))
        {
            order.push(Some(p));
        }
        if atom_valence(self.m, a).hydrogens == 1 {
            order.push(None);
        }
        for (_, n) in self.closures.get(&a).into_iter().flatten() {
            order.push(Some(*n));
        }
        for (_, n) in self.children.get(&a).into_iter().flatten() {
            order.push(Some(*n));
        }
        crate::stereo::written_chirality(self.m, a, &order)
    }

    fn emit(&mut self, start: AtomId) {
        // Explicit stack of work items so deep chains cannot overflow the call stack.
        enum Work {
            Atom(AtomId, Option<BondId>),
            Text(&'static str),
        }
        let mut work = vec![Work::Atom(start, None)];
        while let Some(item) = work.pop() {
            let (a, via) = match item {
                Work::Text(t) => {
                    self.out.push_str(t);
                    continue;
                }
                Work::Atom(a, via) => (a, via),
            };
            if let Some(b) = via {
                self.out.push_str(self.bond_symbol(b));
            }
            let chirality = if self.centres.contains(&a) { self.written_chirality(a, via) } else { None };
            self.out.push_str(&atom_text(self.m, a, self.arom, chirality));
            for (b, _) in self.closures.get(&a).cloned().unwrap_or_default() {
                let digit = match self.open.remove(&b) {
                    Some(d) => d,
                    None => {
                        self.out.push_str(self.bond_symbol(b));
                        let d = (1..).find(|d| !self.open.values().any(|v| v == d)).unwrap_or(1);
                        self.open.insert(b, d);
                        d
                    }
                };
                if digit < 10 {
                    self.out.push_str(&digit.to_string());
                } else {
                    self.out.push_str(&format!("%{digit}"));
                }
            }
            let kids = self.children.get(&a).cloned().unwrap_or_default();
            // Push in reverse: the last child continues the chain, earlier ones are branches.
            for (i, (b, n)) in kids.iter().enumerate().rev() {
                let branch = i + 1 < kids.len();
                if branch {
                    work.push(Work::Text(")"));
                }
                work.push(Work::Atom(*n, Some(*b)));
                if branch {
                    work.push(Work::Text("("));
                }
            }
        }
    }
}

/// Atoms below each atom in the spanning tree (itself included), computed without recursion.
fn subtree_sizes(children: &BTreeMap<AtomId, Vec<(BondId, AtomId)>>, root: AtomId) -> BTreeMap<AtomId, usize> {
    let mut order = vec![root];
    let mut i = 0;
    while let Some(a) = order.get(i).copied() {
        order.extend(children.get(&a).into_iter().flatten().map(|(_, n)| *n));
        i += 1;
    }
    let mut size: BTreeMap<AtomId, usize> = BTreeMap::new();
    for a in order.iter().rev() {
        let s = 1 + children.get(a).into_iter().flatten().map(|(_, n)| size.get(n).copied().unwrap_or(0)).sum::<usize>();
        size.insert(*a, s);
    }
    size
}

/// Hydrogens a SMILES reader gives a bare atom: for aliphatic atoms the lowest normal valence
/// that fits, less the bond orders.
fn reader_hydrogens(m: &Molecule, id: AtomId, arom: &Aromaticity) -> Option<u32> {
    let atom = m.atom(id).ok()?;
    let aromatic = arom.atoms.contains(&id);
    if aromatic {
        // Readers give a bare aromatic carbon one hydrogen per missing connection up to three
        // (c in benzene: 1, c(=O) or a ring junction: 0) and bare n, o, s, p, b none: a pyrrole
        // nitrogen must be written [nH].
        let degree = m.neighbors(id).len() as u32;
        return Some(if atom.element.number() == 6 { 3u32.saturating_sub(degree) } else { 0 });
    }
    let mut used = 0u32;
    for (b, _) in m.neighbors(id) {
        let bond = m.bond(b).ok()?;
        used += match bond.order {
            BondOrder::Double => 2,
            BondOrder::Triple => 3,
            _ => 1,
        };
    }
    atom.element.valences().iter().map(|v| u32::from(*v)).find(|v| *v >= used).map(|v| v - used)
}

fn atom_text(m: &Molecule, id: AtomId, arom: &Aromaticity, chirality: Option<bool>) -> String {
    let Ok(atom) = m.atom(id) else { return String::new() };
    let aromatic = arom.atoms.contains(&id);
    let h = u32::from(atom_valence(m, id).hydrogens);
    let symbol = if aromatic { atom.element.symbol().to_ascii_lowercase() } else { atom.element.symbol().to_string() };
    let aromatic_subset = matches!(atom.element.number(), 5 | 6 | 7 | 8 | 15 | 16);
    let organic = if aromatic { aromatic_subset } else { atom.element.organic_subset() };
    let bare = chirality.is_none() && organic && atom.charge == 0 && atom.isotope.is_none() && reader_hydrogens(m, id, arom) == Some(h);
    if bare {
        return symbol;
    }
    let mut s = String::from("[");
    if let Some(iso) = atom.isotope {
        s.push_str(&iso.to_string());
    }
    s.push_str(&symbol);
    match chirality {
        Some(true) => s.push_str("@@"),
        Some(false) => s.push('@'),
        None => {}
    }
    match h {
        0 => {}
        1 => s.push('H'),
        n => s.push_str(&format!("H{n}")),
    }
    match atom.charge {
        0 => {}
        1 => s.push('+'),
        -1 => s.push('-'),
        q if q > 0 => s.push_str(&format!("+{q}")),
        q => s.push_str(&format!("-{}", q.unsigned_abs())),
    }
    s.push(']');
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Atom, Element};

    fn build(atoms: &[&str], bonds: &[(u32, u32, BondOrder)]) -> Molecule {
        let mut m = Molecule::new();
        for (i, s) in atoms.iter().enumerate() {
            m.add_atom(Atom::new(Element::from_symbol(s).unwrap(), [i as f64, 0.0])).unwrap();
        }
        for (a, b, o) in bonds {
            m.add_bond(AtomId(*a), AtomId(*b), *o).unwrap();
        }
        m
    }

    use BondOrder::{Double as D, Single as S, Triple as T};

    const KEKULE: SmilesOptions = SmilesOptions { aromatic: false, canonical: false };

    #[test]
    fn chains_and_branches() {
        assert_eq!(write_smiles(&build(&["C", "C", "O"], &[(0, 1, S), (1, 2, S)])), "CCO");
        assert_eq!(write_smiles(&build(&["O", "C", "C"], &[(0, 1, S), (1, 2, S)])), "CCO");
        assert_eq!(write_smiles(&build(&["C", "C", "O", "O"], &[(0, 1, S), (1, 2, D), (1, 3, S)])), "CC(=O)O");
        assert_eq!(write_smiles(&build(&["C", "C", "N"], &[(0, 1, S), (1, 2, T)])), "CC#N");
        assert_eq!(write_smiles(&build(&["C", "C", "C", "C"], &[(0, 1, S), (1, 2, S), (1, 3, S)])), "CC(C)C");
    }

    #[test]
    fn rings_close_with_digits() {
        let benzene = build(&["C"; 6], &[(0, 1, D), (1, 2, S), (2, 3, D), (3, 4, S), (4, 5, D), (5, 0, S)]);
        assert_eq!(write_smiles(&benzene), "c1ccccc1");
        assert_eq!(write_smiles_with(&benzene, KEKULE), "C1=CC=CC=C1");
        let cyclohexane = build(&["C"; 6], &[(0, 1, S), (1, 2, S), (2, 3, S), (3, 4, S), (4, 5, S), (5, 0, S)]);
        assert_eq!(write_smiles(&cyclohexane), "C1CCCCC1");
    }

    #[test]
    fn canonical_whatever_the_drawing_order() {
        // Toluene drawn two ways: methyl first, or ring first with the methyl last.
        let a = build(&["C", "C", "C", "C", "C", "C", "C"], &[(0, 1, S), (1, 2, D), (2, 3, S), (3, 4, D), (4, 5, S), (5, 6, D), (6, 1, S)]);
        let b = build(&["C", "C", "C", "C", "C", "C", "C"], &[(0, 1, S), (1, 2, D), (2, 3, S), (3, 4, D), (4, 5, S), (5, 0, D), (3, 6, S)]);
        assert_eq!(write_smiles(&a), write_smiles(&b));
        assert_eq!(write_smiles(&a), "Cc1ccccc1");
    }

    #[test]
    fn fused_rings_use_two_digits() {
        let m = build(&["C"; 10], &[(0, 1, S), (1, 2, S), (2, 3, S), (3, 4, S), (4, 5, S), (5, 0, S), (5, 6, S), (6, 7, S), (7, 8, S), (8, 9, S), (9, 0, S)]);
        let s = write_smiles(&m);
        assert_eq!(s.chars().filter(|c| c.is_ascii_digit()).count(), 4, "{s}");
        assert_eq!(s.chars().filter(|c| *c == 'C').count(), 10, "{s}");
    }

    #[test]
    fn pyrrole_and_biphenyl() {
        let pyrrole = build(&["N", "C", "C", "C", "C"], &[(0, 1, S), (1, 2, D), (2, 3, S), (3, 4, D), (4, 0, S)]);
        assert_eq!(write_smiles(&pyrrole), "c1cc[nH]c1");
        let mut bonds = Vec::new();
        for (base, link) in [(0u32, 0u32), (6, 6)] {
            for i in 0..6 {
                bonds.push((base + i, base + (i + 1) % 6, if i % 2 == 0 { D } else { S }));
            }
            let _ = link;
        }
        bonds.push((0, 6, S));
        let s = write_smiles(&build(&["C"; 12], &bonds));
        assert_eq!(s, "c1ccc(cc1)-c1ccccc1");
    }

    #[test]
    fn substituted_aromatic_atoms_stay_bare() {
        let caffeine = crate::parse_smiles("CN1C=NC2=C1C(=O)N(C(=O)N2C)C").unwrap().molecule;
        let s = write_smiles(&caffeine);
        assert!(!s.contains('['), "{s}");
        let again = crate::parse_smiles(&s).unwrap().molecule;
        assert_eq!(crate::Composition::whole(&again).formula(), "C8H10N4O2");
    }

    #[test]
    fn brackets_for_charges_isotopes_and_odd_elements() {
        let mut m = build(&["N"], &[]);
        m.atom_mut(AtomId(0)).unwrap().charge = 1;
        assert_eq!(write_smiles(&m), "[NH4+]");
        let mut m = build(&["C"], &[]);
        m.atom_mut(AtomId(0)).unwrap().isotope = Some(13);
        assert_eq!(write_smiles(&m), "[13CH4]");
        assert_eq!(write_smiles(&build(&["Na", "Cl"], &[])), "Cl.[Na]");
    }

    #[test]
    fn long_chains_do_not_overflow_the_stack() {
        let n = 20_000;
        let names = vec!["C"; n];
        let bonds: Vec<(u32, u32, BondOrder)> = (0..n as u32 - 1).map(|i| (i, i + 1, S)).collect();
        assert_eq!(write_smiles_with(&build(&names, &bonds), KEKULE).len(), n);
    }
}
