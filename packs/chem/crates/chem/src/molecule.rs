//! A drawn molecule: atoms with 2D positions and the bonds between them. Ids are stable for the
//! life of the molecule (agents and undo refer to them), and never reused.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::{ChemError, Element};

/// Most atoms one molecule may hold: hostile files and commands stop here.
pub const MAX_ATOMS: usize = 100_000;

/// A position in drawing units: one unit is one standard bond length, y points up.
pub type Point = [f64; 2];

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct AtomId(pub u32);

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct BondId(pub u32);

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Atom {
    pub element: Element,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub charge: i8,
    /// Mass number, when one isotope is meant.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub isotope: Option<u16>,
    /// Hydrogens fixed by the user; `None` counts them from valence.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hydrogens: Option<u8>,
    pub pos: Point,
}

fn is_zero(v: &i8) -> bool {
    *v == 0
}

impl Atom {
    pub fn new(element: Element, pos: Point) -> Atom {
        Atom { element, charge: 0, isotope: None, hydrogens: None, pos }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum BondOrder {
    Single,
    Double,
    Triple,
    Aromatic,
}

impl BondOrder {
    /// Bond order in tenths of an electron pair (aromatic = 15).
    pub fn tenths(self) -> u32 {
        match self {
            BondOrder::Single => 10,
            BondOrder::Double => 20,
            BondOrder::Triple => 30,
            BondOrder::Aromatic => 15,
        }
    }

    /// The next order a click cycles to: single → double → triple → single.
    pub fn cycled(self) -> BondOrder {
        match self {
            BondOrder::Single | BondOrder::Aromatic => BondOrder::Double,
            BondOrder::Double => BondOrder::Triple,
            BondOrder::Triple => BondOrder::Single,
        }
    }

    pub fn parse(s: &str) -> Option<BondOrder> {
        match s.to_ascii_lowercase().as_str() {
            "1" | "single" => Some(BondOrder::Single),
            "2" | "double" => Some(BondOrder::Double),
            "3" | "triple" => Some(BondOrder::Triple),
            "4" | "1.5" | "aromatic" => Some(BondOrder::Aromatic),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            BondOrder::Single => "single",
            BondOrder::Double => "double",
            BondOrder::Triple => "triple",
            BondOrder::Aromatic => "aromatic",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Bond {
    pub a: AtomId,
    pub b: AtomId,
    pub order: BondOrder,
    /// Wedge or hash on a single bond; the narrow end is at `a`.
    #[serde(default, skip_serializing_if = "BondStereo::is_none")]
    pub stereo: BondStereo,
}

/// How a single bond is drawn out of the page.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum BondStereo {
    #[default]
    None,
    /// Solid wedge: the wide end points toward the viewer.
    Wedge,
    /// Hashed wedge: the wide end points away from the viewer.
    Hash,
}

impl BondStereo {
    pub fn is_none(&self) -> bool {
        *self == BondStereo::None
    }

    pub fn parse(s: &str) -> Option<BondStereo> {
        match s.to_ascii_lowercase().as_str() {
            "none" | "plain" => Some(BondStereo::None),
            "wedge" | "up" => Some(BondStereo::Wedge),
            "hash" | "dash" | "down" => Some(BondStereo::Hash),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            BondStereo::None => "none",
            BondStereo::Wedge => "wedge",
            BondStereo::Hash => "hash",
        }
    }
}

impl Bond {
    /// The atom at the other end from `x`, if `x` is on this bond.
    pub fn other(&self, x: AtomId) -> Option<AtomId> {
        if self.a == x {
            Some(self.b)
        } else if self.b == x {
            Some(self.a)
        } else {
            None
        }
    }

    pub fn has(&self, x: AtomId) -> bool {
        self.a == x || self.b == x
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "MoleculeFile", into = "MoleculeFile")]
pub struct Molecule {
    atoms: BTreeMap<AtomId, Atom>,
    bonds: BTreeMap<BondId, Bond>,
    next_atom: u32,
    next_bond: u32,
}

impl Molecule {
    pub fn new() -> Molecule {
        Molecule::default()
    }

    pub fn is_empty(&self) -> bool {
        self.atoms.is_empty()
    }

    pub fn atom_count(&self) -> usize {
        self.atoms.len()
    }

    pub fn bond_count(&self) -> usize {
        self.bonds.len()
    }

    pub fn atoms(&self) -> impl Iterator<Item = (AtomId, &Atom)> {
        self.atoms.iter().map(|(id, a)| (*id, a))
    }

    pub fn bonds(&self) -> impl Iterator<Item = (BondId, &Bond)> {
        self.bonds.iter().map(|(id, b)| (*id, b))
    }

    pub fn atom(&self, id: AtomId) -> Result<&Atom, ChemError> {
        self.atoms.get(&id).ok_or(ChemError::NoAtom(id.0))
    }

    pub fn atom_mut(&mut self, id: AtomId) -> Result<&mut Atom, ChemError> {
        self.atoms.get_mut(&id).ok_or(ChemError::NoAtom(id.0))
    }

    pub fn bond(&self, id: BondId) -> Result<&Bond, ChemError> {
        self.bonds.get(&id).ok_or(ChemError::NoBond(id.0))
    }

    pub fn bond_mut(&mut self, id: BondId) -> Result<&mut Bond, ChemError> {
        self.bonds.get_mut(&id).ok_or(ChemError::NoBond(id.0))
    }

    pub fn add_atom(&mut self, atom: Atom) -> Result<AtomId, ChemError> {
        if self.atoms.len() >= MAX_ATOMS {
            return Err(ChemError::TooLarge(MAX_ATOMS));
        }
        if !(atom.pos[0].is_finite() && atom.pos[1].is_finite()) {
            return Err(ChemError::Invalid("atom position must be finite".into()));
        }
        let id = AtomId(self.next_atom);
        self.next_atom = self.next_atom.checked_add(1).ok_or(ChemError::TooLarge(MAX_ATOMS))?;
        self.atoms.insert(id, atom);
        Ok(id)
    }

    /// Bond `a` to `b`. Bonding an atom to itself or to a missing atom is an error; bonding two
    /// atoms already bonded sets the existing bond's order and returns it.
    pub fn add_bond(&mut self, a: AtomId, b: AtomId, order: BondOrder) -> Result<BondId, ChemError> {
        self.atom(a)?;
        self.atom(b)?;
        if a == b {
            return Err(ChemError::Invalid("an atom cannot bond to itself".into()));
        }
        if let Some(existing) = self.bond_between(a, b) {
            self.bond_mut(existing)?.order = order;
            return Ok(existing);
        }
        if self.bonds.len() >= MAX_ATOMS * 4 {
            return Err(ChemError::TooLarge(MAX_ATOMS));
        }
        let id = BondId(self.next_bond);
        self.next_bond = self.next_bond.checked_add(1).ok_or(ChemError::TooLarge(MAX_ATOMS))?;
        self.bonds.insert(id, Bond { a, b, order, stereo: BondStereo::None });
        Ok(id)
    }

    /// Wedge or hash `id` with its narrow end at `narrow` (swapping the bond's ends if needed).
    pub fn set_bond_stereo(&mut self, id: BondId, stereo: BondStereo, narrow: AtomId) -> Result<(), ChemError> {
        let b = self.bonds.get_mut(&id).ok_or(ChemError::NoBond(id.0))?;
        if b.b == narrow {
            std::mem::swap(&mut b.a, &mut b.b);
        } else if b.a != narrow {
            return Err(ChemError::Invalid(format!("atom {} is not on bond {}", narrow.0, id.0)));
        }
        if stereo != BondStereo::None && b.order != BondOrder::Single {
            return Err(ChemError::Invalid("only single bonds can be wedged or hashed".into()));
        }
        b.stereo = stereo;
        Ok(())
    }

    /// Remove an atom and every bond on it.
    pub fn remove_atom(&mut self, id: AtomId) -> Result<Atom, ChemError> {
        let atom = self.atoms.remove(&id).ok_or(ChemError::NoAtom(id.0))?;
        self.bonds.retain(|_, b| !b.has(id));
        Ok(atom)
    }

    pub fn remove_bond(&mut self, id: BondId) -> Result<Bond, ChemError> {
        self.bonds.remove(&id).ok_or(ChemError::NoBond(id.0))
    }

    pub fn bond_between(&self, a: AtomId, b: AtomId) -> Option<BondId> {
        self.bonds.iter().find(|(_, bd)| (bd.a == a && bd.b == b) || (bd.a == b && bd.b == a)).map(|(id, _)| *id)
    }

    /// The bonds on `a` and the atoms at their other ends, by bond id.
    pub fn neighbors(&self, a: AtomId) -> Vec<(BondId, AtomId)> {
        self.bonds.iter().filter_map(|(id, b)| b.other(a).map(|o| (*id, o))).collect()
    }

    /// Every atom's bonds, built once for algorithms that walk the graph.
    pub fn adjacency(&self) -> BTreeMap<AtomId, Vec<(BondId, AtomId)>> {
        let mut adj: BTreeMap<AtomId, Vec<(BondId, AtomId)>> = self.atoms.keys().map(|id| (*id, Vec::new())).collect();
        for (id, b) in &self.bonds {
            if let Some(v) = adj.get_mut(&b.a) {
                v.push((*id, b.b));
            }
            if let Some(v) = adj.get_mut(&b.b) {
                v.push((*id, b.a));
            }
        }
        adj
    }

    /// The connected pieces, each as sorted atom ids, ordered by their lowest id.
    pub fn components(&self) -> Vec<Vec<AtomId>> {
        let adj = self.adjacency();
        let mut seen = BTreeSet::new();
        let mut out = Vec::new();
        for start in self.atoms.keys() {
            if !seen.insert(*start) {
                continue;
            }
            let mut part = vec![*start];
            let mut stack = vec![*start];
            while let Some(a) = stack.pop() {
                for (_, n) in adj.get(&a).map(Vec::as_slice).unwrap_or_default() {
                    if seen.insert(*n) {
                        part.push(*n);
                        stack.push(*n);
                    }
                }
            }
            part.sort();
            out.push(part);
        }
        out
    }

    /// The molecule made of only these atoms and the bonds between them (ids kept).
    pub fn subset(&self, ids: &[AtomId]) -> Molecule {
        let keep: BTreeSet<AtomId> = ids.iter().copied().collect();
        Molecule {
            atoms: self.atoms.iter().filter(|(id, _)| keep.contains(id)).map(|(id, a)| (*id, a.clone())).collect(),
            bonds: self.bonds.iter().filter(|(_, b)| keep.contains(&b.a) && keep.contains(&b.b)).map(|(id, b)| (*id, b.clone())).collect(),
            next_atom: self.next_atom,
            next_bond: self.next_bond,
        }
    }

    /// Copy `other` in with fresh ids; returns the new id of each of its atoms.
    pub fn merge(&mut self, other: &Molecule) -> Result<BTreeMap<AtomId, AtomId>, ChemError> {
        if self.atoms.len().saturating_add(other.atoms.len()) > MAX_ATOMS {
            return Err(ChemError::TooLarge(MAX_ATOMS));
        }
        let mut map = BTreeMap::new();
        for (id, a) in &other.atoms {
            map.insert(*id, self.add_atom(a.clone())?);
        }
        for b in other.bonds.values() {
            if let (Some(a), Some(c)) = (map.get(&b.a), map.get(&b.b)) {
                let id = self.add_bond(*a, *c, b.order)?;
                self.bond_mut(id)?.stereo = b.stereo;
            }
        }
        Ok(map)
    }

    /// Lower-left and upper-right corners of the atom positions.
    pub fn bounds(&self) -> Option<(Point, Point)> {
        let mut it = self.atoms.values();
        let first = it.next()?.pos;
        Some(it.fold((first, first), |(lo, hi), a| ([lo[0].min(a.pos[0]), lo[1].min(a.pos[1])], [hi[0].max(a.pos[0]), hi[1].max(a.pos[1])])))
    }

    /// The closest atom within `radius` of `p`.
    pub fn atom_at(&self, p: Point, radius: f64) -> Option<AtomId> {
        self.atoms.iter().map(|(id, a)| (*id, dist(a.pos, p))).filter(|(_, d)| *d <= radius).min_by(|x, y| x.1.total_cmp(&y.1)).map(|(id, _)| id)
    }

    /// The closest bond within `radius` of `p`, measured to the segment.
    pub fn bond_at(&self, p: Point, radius: f64) -> Option<BondId> {
        self.bonds
            .iter()
            .filter_map(|(id, b)| {
                let (a, c) = (self.atoms.get(&b.a)?.pos, self.atoms.get(&b.b)?.pos);
                Some((*id, segment_distance(p, a, c)))
            })
            .filter(|(_, d)| *d <= radius)
            .min_by(|x, y| x.1.total_cmp(&y.1))
            .map(|(id, _)| id)
    }

    /// The median bond length (1.0 when there are no bonds).
    pub fn median_bond_length(&self) -> f64 {
        let mut lengths: Vec<f64> = self
            .bonds
            .values()
            .filter_map(|b| Some(dist(self.atoms.get(&b.a)?.pos, self.atoms.get(&b.b)?.pos)))
            .filter(|l| l.is_finite() && *l > 1e-9)
            .collect();
        if lengths.is_empty() {
            return 1.0;
        }
        lengths.sort_by(f64::total_cmp);
        lengths.get(lengths.len() / 2).copied().unwrap_or(1.0)
    }

    /// Scale every position about the origin.
    pub fn scale(&mut self, k: f64) {
        if k.is_finite() && k > 0.0 {
            for a in self.atoms.values_mut() {
                a.pos = [a.pos[0] * k, a.pos[1] * k];
            }
        }
    }

    pub fn translate(&mut self, d: Point) {
        if d[0].is_finite() && d[1].is_finite() {
            for a in self.atoms.values_mut() {
                a.pos = [a.pos[0] + d[0], a.pos[1] + d[1]];
            }
        }
    }
}

pub fn dist(a: Point, b: Point) -> f64 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

/// Distance from `p` to the segment `a`–`b`.
pub fn segment_distance(p: Point, a: Point, b: Point) -> f64 {
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let len2 = dx * dx + dy * dy;
    if len2 <= 1e-18 {
        return dist(p, a);
    }
    let t = (((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / len2).clamp(0.0, 1.0);
    dist(p, [a[0] + t * dx, a[1] + t * dy])
}

// ------------------------------------------------------------------------------------ File form

/// The saved form: lists with explicit ids, so files diff well and JSON keys stay simple.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct MoleculeFile {
    atoms: Vec<AtomRecord>,
    bonds: Vec<BondRecord>,
}

#[derive(Serialize, Deserialize)]
struct AtomRecord {
    id: AtomId,
    #[serde(flatten)]
    atom: Atom,
}

#[derive(Serialize, Deserialize)]
struct BondRecord {
    id: BondId,
    #[serde(flatten)]
    bond: Bond,
}

impl From<Molecule> for MoleculeFile {
    fn from(m: Molecule) -> MoleculeFile {
        MoleculeFile {
            atoms: m.atoms.into_iter().map(|(id, atom)| AtomRecord { id, atom }).collect(),
            bonds: m.bonds.into_iter().map(|(id, bond)| BondRecord { id, bond }).collect(),
        }
    }
}

impl TryFrom<MoleculeFile> for Molecule {
    type Error = ChemError;

    fn try_from(f: MoleculeFile) -> Result<Molecule, ChemError> {
        if f.atoms.len() > MAX_ATOMS || f.bonds.len() > MAX_ATOMS * 4 {
            return Err(ChemError::TooLarge(MAX_ATOMS));
        }
        let mut m = Molecule::new();
        for r in f.atoms {
            if !(r.atom.pos[0].is_finite() && r.atom.pos[1].is_finite()) {
                return Err(ChemError::Invalid(format!("atom {} has a position that is not a number", r.id.0)));
            }
            if m.atoms.insert(r.id, r.atom).is_some() {
                return Err(ChemError::Invalid(format!("atom id {} is used twice", r.id.0)));
            }
        }
        let mut pairs = BTreeSet::new();
        for r in f.bonds {
            if !m.atoms.contains_key(&r.bond.a) || !m.atoms.contains_key(&r.bond.b) {
                return Err(ChemError::Invalid(format!("bond {} names a missing atom", r.id.0)));
            }
            if r.bond.a == r.bond.b || !pairs.insert((r.bond.a.min(r.bond.b), r.bond.a.max(r.bond.b))) {
                return Err(ChemError::Invalid(format!("bond {} repeats or loops", r.id.0)));
            }
            if m.bonds.insert(r.id, r.bond).is_some() {
                return Err(ChemError::Invalid(format!("bond id {} is used twice", r.id.0)));
            }
        }
        m.next_atom = m.atoms.keys().next_back().map_or(0, |id| id.0.saturating_add(1));
        m.next_bond = m.bonds.keys().next_back().map_or(0, |id| id.0.saturating_add(1));
        Ok(m)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ethanol() -> Molecule {
        let mut m = Molecule::new();
        let c1 = m.add_atom(Atom::new(Element::C, [0.0, 0.0])).unwrap();
        let c2 = m.add_atom(Atom::new(Element::C, [0.866, 0.5])).unwrap();
        let o = m.add_atom(Atom::new(Element::O, [1.732, 0.0])).unwrap();
        m.add_bond(c1, c2, BondOrder::Single).unwrap();
        m.add_bond(c2, o, BondOrder::Single).unwrap();
        m
    }

    #[test]
    fn ids_are_never_reused() {
        let mut m = ethanol();
        m.remove_atom(AtomId(2)).unwrap();
        assert_eq!(m.bond_count(), 1);
        let n = m.add_atom(Atom::new(Element::N, [2.0, 0.0])).unwrap();
        assert_eq!(n, AtomId(3));
    }

    #[test]
    fn bad_bonds_are_errors_not_panics() {
        let mut m = ethanol();
        assert!(m.add_bond(AtomId(0), AtomId(0), BondOrder::Single).is_err());
        assert!(m.add_bond(AtomId(0), AtomId(99), BondOrder::Single).is_err());
        let again = m.add_bond(AtomId(1), AtomId(0), BondOrder::Double).unwrap();
        assert_eq!(again, BondId(0));
        assert_eq!(m.bond(again).unwrap().order, BondOrder::Double);
        assert_eq!(m.bond_count(), 2);
        assert!(m.add_atom(Atom::new(Element::C, [f64::NAN, 0.0])).is_err());
    }

    #[test]
    fn components_split_disconnected_pieces() {
        let mut m = ethanol();
        m.add_atom(Atom::new(Element::from_symbol("Na").unwrap(), [5.0, 0.0])).unwrap();
        assert_eq!(m.components(), vec![vec![AtomId(0), AtomId(1), AtomId(2)], vec![AtomId(3)]]);
    }

    #[test]
    fn json_round_trips_and_rejects_broken_files() {
        let m = ethanol();
        let text = serde_json::to_string(&m).unwrap();
        let back: Molecule = serde_json::from_str(&text).unwrap();
        assert_eq!(back, m);
        let dangling = r#"{"atoms":[{"id":0,"element":"C","pos":[0,0]}],"bonds":[{"id":0,"a":0,"b":7,"order":"single"}]}"#;
        assert!(serde_json::from_str::<Molecule>(dangling).is_err());
        let not_an_element = r#"{"atoms":[{"id":0,"element":"Qq","pos":[0,0]}],"bonds":[]}"#;
        assert!(serde_json::from_str::<Molecule>(not_an_element).is_err());
    }

    #[test]
    fn hit_testing_finds_the_nearest_atom_and_bond() {
        let m = ethanol();
        assert_eq!(m.atom_at([0.05, 0.0], 0.2), Some(AtomId(0)));
        assert_eq!(m.atom_at([0.5, 0.0], 0.2), None);
        assert_eq!(m.bond_at([0.43, 0.25], 0.1), Some(BondId(0)));
    }
}
