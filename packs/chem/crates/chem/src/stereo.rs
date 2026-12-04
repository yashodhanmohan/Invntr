//! Stereochemistry from a 2D drawing: tetrahedral centres (from wedged and hashed bonds) with
//! their CIP label (R/S), and double bonds with theirs (E/Z); plus the reverse direction for
//! SMILES input, turning `@`/`@@` into wedges and `/` `\` into the right double-bond geometry.
//!
//! Handedness comes from a signed volume: each neighbour gets a 3D vector (its 2D offset, raised
//! toward the viewer for a wedge and away for a hash; an implicit hydrogen points opposite the
//! others). CIP priorities compare substituents sphere by sphere over the hierarchical digraph,
//! with duplicate atoms for double and triple bonds.

use std::collections::{BTreeMap, BTreeSet};

use crate::{AtomId, BondId, BondOrder, BondStereo, ChemError, Molecule, ParsedSmiles, Point, atom_valence};

/// How deep CIP comparison looks before calling two substituents equal.
const CIP_DEPTH: usize = 12;
/// Atoms per sphere before CIP gives up on a branch (hostile, huge molecules).
const CIP_SPHERE_CAP: usize = 4_096;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
pub enum Cip {
    R,
    S,
    E,
    Z,
}

impl Cip {
    pub fn label(self) -> &'static str {
        match self {
            Cip::R => "R",
            Cip::S => "S",
            Cip::E => "E",
            Cip::Z => "Z",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Stereo {
    /// Stereocentres the drawing defines (a wedge or hash at the atom, four different
    /// substituents), with their label.
    pub centers: BTreeMap<AtomId, Cip>,
    /// Double bonds with two different substituents at each end, outside small rings.
    pub double_bonds: BTreeMap<BondId, Cip>,
}

type V3 = [f64; 3];

fn sub3(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn cross(a: V3, b: V3) -> V3 {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

fn dot(a: V3, b: V3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// Signed volume of four substituent vectors (the fourth seen as the reference): negative when
/// 1 → 2 → 3 run clockwise with 4 pointing away from the viewer.
fn volume(v: [V3; 4]) -> f64 {
    dot(sub3(v[0], v[3]), cross(sub3(v[1], v[3]), sub3(v[2], v[3])))
}

/// 3D vectors from atom `c` to each of `around` (None = an implicit hydrogen).
fn vectors(m: &Molecule, c: AtomId, around: &[Option<AtomId>]) -> Option<Vec<V3>> {
    let pc = m.atom(c).ok()?.pos;
    let mut out: Vec<Option<V3>> = Vec::with_capacity(around.len());
    for n in around {
        match n {
            Some(n) => {
                let pn = m.atom(*n).ok()?.pos;
                let (dx, dy) = (pn[0] - pc[0], pn[1] - pc[1]);
                let len = dx.hypot(dy).max(1e-9);
                let z = match m.bond_between(c, *n).and_then(|b| m.bond(b).ok()) {
                    Some(b) if b.a == c && b.stereo == BondStereo::Wedge => 1.0,
                    Some(b) if b.a == c && b.stereo == BondStereo::Hash => -1.0,
                    _ => 0.0,
                };
                out.push(Some([dx / len, dy / len, z]));
            }
            None => out.push(None),
        }
    }
    // An implicit hydrogen points opposite the sum of the drawn bonds.
    let sum = out.iter().flatten().fold([0.0; 3], |s, v| [s[0] + v[0], s[1] + v[1], s[2] + v[2]]);
    let h = [-sum[0], -sum[1], if sum[2].abs() < 1e-9 { 0.0 } else { -sum[2] }];
    let h = if h[0].abs() + h[1].abs() + h[2].abs() < 1e-9 { [0.0, 0.0, -1.0] } else { h };
    Some(out.into_iter().map(|v| v.unwrap_or(h)).collect())
}

/// The neighbours of `c` plus `None` for an implicit hydrogen, when `c` could be a tetrahedral
/// centre (four in total).
fn tetrahedral_neighbors(m: &Molecule, c: AtomId) -> Option<Vec<Option<AtomId>>> {
    m.atom(c).ok()?;
    let nbrs = m.neighbors(c);
    if nbrs.iter().any(|(b, _)| m.bond(*b).is_ok_and(|x| x.order != BondOrder::Single)) {
        return None;
    }
    let h = atom_valence(m, c).hydrogens as usize;
    if nbrs.len() + h != 4 || h > 1 || nbrs.len() < 3 {
        return None;
    }
    let mut v: Vec<Option<AtomId>> = nbrs.iter().map(|(_, n)| Some(*n)).collect();
    if h == 1 {
        v.push(None);
    }
    Some(v)
}

// ------------------------------------------------------------------------------------------ CIP

/// One node of the hierarchical digraph: an atom reached from `parent`, or a duplicate (atomic
/// number only, no branches) standing in for the far end of a multiple bond.
#[derive(Clone, Copy)]
struct Node {
    atom: Option<AtomId>,
    z: u8,
    mass: u16,
    parent: Option<AtomId>,
    duplicate: bool,
}

fn node_children(m: &Molecule, n: &Node) -> Vec<Node> {
    let mut out = Vec::new();
    let Some(a) = n.atom else { return out };
    if n.duplicate {
        return out;
    }
    for (b, x) in m.neighbors(a) {
        if Some(x) == n.parent {
            // The bond back to the parent still adds duplicates for its extra order.
            let order = m.bond(b).map(|b| b.order).unwrap_or(BondOrder::Single);
            if let Ok(px) = m.atom(x) {
                for _ in 1..multiplicity(order) {
                    out.push(Node { atom: Some(x), z: px.element.number(), mass: 0, parent: Some(a), duplicate: true });
                }
            }
            continue;
        }
        let Ok(atom) = m.atom(x) else { continue };
        let order = m.bond(b).map(|b| b.order).unwrap_or(BondOrder::Single);
        out.push(Node { atom: Some(x), z: atom.element.number(), mass: atom.isotope.unwrap_or(0), parent: Some(a), duplicate: false });
        for _ in 1..multiplicity(order) {
            out.push(Node { atom: Some(x), z: atom.element.number(), mass: 0, parent: Some(a), duplicate: true });
        }
    }
    for _ in 0..atom_valence(m, a).hydrogens {
        out.push(Node { atom: None, z: 1, mass: 0, parent: Some(a), duplicate: true });
    }
    out
}

fn multiplicity(o: BondOrder) -> usize {
    match o {
        BondOrder::Double => 2,
        BondOrder::Triple => 3,
        BondOrder::Single | BondOrder::Aromatic => 1,
    }
}

/// Per sphere, the (atomic number, mass) of every node, in hierarchical order.
type BranchKey = Vec<Vec<(u8, u16)>>;

/// The comparison key of a branch: for each sphere, each node's children (atomic number then
/// mass, highest first) in the order of their parents' own ranking.
fn branch_key(m: &Molecule, center: AtomId, root: Option<AtomId>) -> BranchKey {
    let Some(root) = root else { return vec![vec![(1, 0)]] };
    let Ok(atom) = m.atom(root) else { return Vec::new() };
    let mut key = vec![vec![(atom.element.number(), atom.isotope.unwrap_or(0))]];
    let mut sphere = vec![Node { atom: Some(root), z: atom.element.number(), mass: atom.isotope.unwrap_or(0), parent: Some(center), duplicate: false }];
    for _ in 0..CIP_DEPTH {
        // Each node's children, sorted highest first; nodes ordered by their own (z, children).
        let mut groups: Vec<(u8, u16, Vec<Node>)> = sphere
            .iter()
            .map(|n| {
                let mut kids = node_children(m, n);
                // Pad to three so a missing branch compares as atomic number 0 (a phantom).
                kids.sort_by_key(|k| std::cmp::Reverse((k.z, k.mass)));
                (n.z, n.mass, kids)
            })
            .collect();
        groups.sort_by(|a, b| {
            let ka: Vec<(u8, u16)> = a.2.iter().map(|k| (k.z, k.mass)).collect();
            let kb: Vec<(u8, u16)> = b.2.iter().map(|k| (k.z, k.mass)).collect();
            (b.0, b.1, kb).cmp(&(a.0, a.1, ka))
        });
        let level: Vec<(u8, u16)> = groups
            .iter()
            .flat_map(|g| {
                let mut v: Vec<(u8, u16)> = g.2.iter().map(|k| (k.z, k.mass)).collect();
                v.resize(3.max(v.len()), (0, 0));
                v
            })
            .collect();
        let next: Vec<Node> = groups.into_iter().flat_map(|g| g.2).collect();
        if level.iter().all(|x| x.0 == 0) {
            break;
        }
        key.push(level);
        if next.is_empty() || next.len() > CIP_SPHERE_CAP {
            break;
        }
        sphere = next;
    }
    key
}

/// Substituents of `center` from highest to lowest CIP priority, or `None` when two tie.
pub fn cip_order(m: &Molecule, center: AtomId, around: &[Option<AtomId>]) -> Option<Vec<Option<AtomId>>> {
    let mut keyed: Vec<(BranchKey, Option<AtomId>)> = around.iter().map(|n| (branch_key(m, center, *n), *n)).collect();
    keyed.sort_by(|a, b| b.0.cmp(&a.0));
    for w in keyed.windows(2) {
        if let [x, y] = w
            && x.0 == y.0
        {
            return None;
        }
    }
    Some(keyed.into_iter().map(|k| k.1).collect())
}

// ------------------------------------------------------------------------------------ Perception

/// R/S of one atom, from the wedges and hashes at it.
pub(crate) fn centre(m: &Molecule, c: AtomId) -> Option<Cip> {
    let around = tetrahedral_neighbors(m, c)?;
    let order = cip_order(m, c, &around)?;
    let v = vectors(m, c, &order)?;
    let (Some(a), Some(b), Some(cc), Some(d)) = (v.first(), v.get(1), v.get(2), v.get(3)) else { return None };
    let vol = volume([*a, *b, *cc, *d]);
    if vol.abs() < 1e-6 {
        return None;
    }
    Some(if vol < 0.0 { Cip::R } else { Cip::S })
}

/// R/S of every centre defined by a wedge or hash starting at it, and E/Z of every stereogenic
/// double bond outside rings of eight or fewer.
pub fn perceive(m: &Molecule) -> Stereo {
    let mut out = Stereo::default();
    let wedged: BTreeSet<AtomId> = m.bonds().filter(|(_, b)| b.stereo != BondStereo::None).map(|(_, b)| b.a).collect();
    for c in wedged {
        if let Some(label) = centre(m, c) {
            out.centers.insert(c, label);
        }
    }
    let small_rings: Vec<Vec<AtomId>> = crate::rings(m).into_iter().filter(|r| r.len() <= 8).collect();
    for (bid, bond) in m.bonds() {
        if bond.order != BondOrder::Double {
            continue;
        }
        if small_rings.iter().any(|r| r.contains(&bond.a) && r.contains(&bond.b)) {
            continue;
        }
        let (Some(ha), Some(hb)) = (top_substituent(m, bond.a, bond.b), top_substituent(m, bond.b, bond.a)) else { continue };
        let (Ok(pa), Ok(pb), Ok(sa), Ok(sb)) =
            (m.atom(bond.a).map(|x| x.pos), m.atom(bond.b).map(|x| x.pos), m.atom(ha).map(|x| x.pos), m.atom(hb).map(|x| x.pos))
        else {
            continue;
        };
        let side = |p: Point| (pb[0] - pa[0]) * (p[1] - pa[1]) - (pb[1] - pa[1]) * (p[0] - pa[0]);
        let (s1, s2) = (side(sa), side(sb));
        if s1.abs() < 1e-6 || s2.abs() < 1e-6 {
            continue;
        }
        out.double_bonds.insert(bid, if s1 * s2 > 0.0 { Cip::Z } else { Cip::E });
    }
    out
}

/// The higher-priority substituent on `x` (away from the double-bond partner `other`), or None
/// when `x` has no drawn substituent or two equal ones.
fn top_substituent(m: &Molecule, x: AtomId, other: AtomId) -> Option<AtomId> {
    let subs: Vec<AtomId> = m.neighbors(x).iter().map(|(_, n)| *n).filter(|n| *n != other).collect();
    let h = atom_valence(m, x).hydrogens as usize;
    match (subs.len(), h) {
        (1, 1) => subs.first().copied(),
        (2, 0) => {
            let around: Vec<Option<AtomId>> = subs.iter().map(|s| Some(*s)).collect();
            cip_order(m, x, &around)?.first().copied().flatten()
        }
        _ => None,
    }
}

// --------------------------------------------------------------------------------- SMILES input

/// After layout: wedge one bond at each `@`/`@@` centre so the drawing has the written
/// handedness, and flip substituents so double bonds match their `/` `\` marks.
pub fn apply_smiles_stereo(m: &mut Molecule, parsed: &ParsedSmiles) -> Result<(), ChemError> {
    let mut used: BTreeSet<BondId> = BTreeSet::new();
    for c in &parsed.chirality {
        if c.neighbors.len() != 4 {
            continue;
        }
        // `@@`: looking from the first neighbour, the other three run clockwise, which is a
        // positive volume with the first neighbour as the reference.
        let want_positive = c.clockwise;
        let order = [c.neighbors[1], c.neighbors[2], c.neighbors[3], c.neighbors[0]];
        // Prefer wedging a bond to a non-ring atom that is not itself a centre.
        let centres: BTreeSet<AtomId> = parsed.chirality.iter().map(|x| x.atom).collect();
        let mut candidates: Vec<(BondId, AtomId)> = m
            .neighbors(c.atom)
            .into_iter()
            .filter(|(b, _)| !used.contains(b) && m.bond(*b).is_ok_and(|x| x.order == BondOrder::Single && x.stereo == BondStereo::None))
            .collect();
        candidates.sort_by_key(|(_, n)| (centres.contains(n), m.neighbors(*n).len() > 1, *n));
        let Some((bond, _)) = candidates.first().copied() else { continue };
        m.set_bond_stereo(bond, BondStereo::Wedge, c.atom)?;
        let v = vectors(m, c.atom, &order).unwrap_or_default();
        let positive = match (v.first(), v.get(1), v.get(2), v.get(3)) {
            (Some(a), Some(b), Some(cc), Some(d)) => volume([*a, *b, *cc, *d]) > 0.0,
            _ => continue,
        };
        if positive != want_positive {
            m.set_bond_stereo(bond, BondStereo::Hash, c.atom)?;
        }
        used.insert(bond);
    }
    // Double bonds: each end's written side (+1 above, −1 below) for one marked substituent.
    let mut side: BTreeMap<AtomId, (AtomId, i8)> = BTreeMap::new();
    for d in &parsed.directions {
        let up: i8 = if d.up { 1 } else { -1 };
        // `S/X`: the bond rises from S to X, so S is below X; `X/S`: S is above X.
        side.entry(d.to).or_insert((d.from, -up));
        side.entry(d.from).or_insert((d.to, up));
    }
    let doubles: Vec<(BondId, AtomId, AtomId)> = m.bonds().filter(|(_, b)| b.order == BondOrder::Double).map(|(id, b)| (id, b.a, b.b)).collect();
    for (_, a, b) in doubles {
        let (Some(&(sa, ua)), Some(&(sb, ub))) = (side.get(&a), side.get(&b)) else { continue };
        if sa == b || sb == a {
            continue;
        }
        let want_cis = ua == ub;
        let (Ok(pa), Ok(pb), Ok(qa), Ok(qb)) = (m.atom(a).map(|x| x.pos), m.atom(b).map(|x| x.pos), m.atom(sa).map(|x| x.pos), m.atom(sb).map(|x| x.pos))
        else {
            continue;
        };
        let s = |p: Point| (pb[0] - pa[0]) * (p[1] - pa[1]) - (pb[1] - pa[1]) * (p[0] - pa[0]);
        let is_cis = s(qa) * s(qb) > 0.0;
        if is_cis != want_cis {
            reflect_side(m, a, b);
        }
    }
    Ok(())
}

/// Mirror everything on `b`'s side of the bond a–b across the bond's line (no-op in a ring).
fn reflect_side(m: &mut Molecule, a: AtomId, b: AtomId) {
    let mut seen = BTreeSet::from([b]);
    let mut stack = vec![b];
    while let Some(x) = stack.pop() {
        for (_, y) in m.neighbors(x) {
            if y == a {
                if x != b {
                    return;
                }
                continue;
            }
            if seen.insert(y) {
                stack.push(y);
            }
        }
    }
    let (Ok(pa), Ok(pb)) = (m.atom(a).map(|x| x.pos), m.atom(b).map(|x| x.pos)) else { return };
    let d = [pb[0] - pa[0], pb[1] - pa[1]];
    let l2 = (d[0] * d[0] + d[1] * d[1]).max(1e-12);
    for x in seen {
        if let Ok(atom) = m.atom_mut(x) {
            let v = [atom.pos[0] - pa[0], atom.pos[1] - pa[1]];
            let t = (v[0] * d[0] + v[1] * d[1]) / l2;
            let foot = [pa[0] + d[0] * t, pa[1] + d[1] * t];
            atom.pos = [2.0 * foot[0] - atom.pos[0], 2.0 * foot[1] - atom.pos[1]];
        }
    }
}

/// The handedness sign SMILES needs at `c` for neighbours in written order (None = implicit
/// H): `Some(true)` for `@@`, `Some(false)` for `@`, `None` when the drawing does not define it.
pub fn written_chirality(m: &Molecule, c: AtomId, written: &[Option<AtomId>]) -> Option<bool> {
    if written.len() != 4 {
        return None;
    }
    let (Some(first), Some(n1), Some(n2), Some(n3)) = (written.first(), written.get(1), written.get(2), written.get(3)) else { return None };
    let v = vectors(m, c, &[*n1, *n2, *n3, *first])?;
    let vol = volume([*v.first()?, *v.get(1)?, *v.get(2)?, *v.get(3)?]);
    (vol.abs() > 1e-6).then_some(vol > 0.0)
}

/// Atoms where a wedge or hash defines handedness (for SMILES output).
pub fn defined_centers(m: &Molecule) -> BTreeSet<AtomId> {
    m.bonds()
        .filter(|(_, b)| b.stereo != BondStereo::None)
        .map(|(_, b)| b.a)
        .filter(|c| tetrahedral_neighbors(m, *c).is_some_and(|around| cip_order(m, *c, &around).is_some()))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{layout, parse_smiles, write_smiles};

    fn read(s: &str) -> Molecule {
        let p = parse_smiles(s).unwrap();
        let mut m = p.molecule.clone();
        layout(&mut m);
        apply_smiles_stereo(&mut m, &p).unwrap();
        m
    }

    fn centre_labels(s: &str) -> Vec<&'static str> {
        perceive(&read(s)).centers.values().map(|c| c.label()).collect()
    }

    #[test]
    fn amino_acids_and_lactic_acid() {
        // L-alanine is S, D-alanine is R; L-cysteine is R (sulfur outranks the carboxyl)
        assert_eq!(centre_labels("N[C@@H](C)C(=O)O"), vec!["S"]);
        assert_eq!(centre_labels("N[C@H](C)C(=O)O"), vec!["R"]);
        assert_eq!(centre_labels("N[C@@H](CS)C(=O)O"), vec!["R"]);
        // (S)-lactic acid
        assert_eq!(centre_labels("C[C@H](O)C(=O)O"), vec!["S"]);
        // the same molecule written from the other end (an even permutation keeps the symbol)
        assert_eq!(centre_labels("OC(=O)[C@H](C)O"), vec!["S"]);
        assert_eq!(centre_labels("OC(=O)[C@@H](C)O"), vec!["R"]);
    }

    #[test]
    fn written_order_does_not_change_the_label() {
        // (R)-2-butanol, three ways
        assert_eq!(centre_labels("C[C@@H](O)CC"), vec!["R"]);
        assert_eq!(centre_labels("CC[C@@H](C)O"), vec!["R"]);
        assert_eq!(centre_labels("O[C@H](C)CC"), vec!["R"]);
    }

    #[test]
    fn symmetric_atoms_are_not_centres() {
        assert!(perceive(&read("CC(C)O")).centers.is_empty());
        let m = read("C[C@@H](C)O");
        assert!(perceive(&m).centers.is_empty());
    }

    #[test]
    fn double_bonds_e_and_z() {
        let e = perceive(&read("F/C=C/F"));
        assert_eq!(e.double_bonds.values().map(|c| c.label()).collect::<Vec<_>>(), vec!["E"]);
        let z = perceive(&read("F/C=C\\F"));
        assert_eq!(z.double_bonds.values().map(|c| c.label()).collect::<Vec<_>>(), vec!["Z"]);
        let z = perceive(&read("C(/F)=C/F"));
        assert_eq!(z.double_bonds.values().map(|c| c.label()).collect::<Vec<_>>(), vec!["Z"]);
        // (E)-but-2-enoic acid (crotonic acid)
        let e = perceive(&read("C/C=C/C(=O)O"));
        assert_eq!(e.double_bonds.values().map(|c| c.label()).collect::<Vec<_>>(), vec!["E"]);
        // no stereo on a terminal alkene or in a small ring
        assert!(perceive(&read("C=CC")).double_bonds.is_empty());
        assert!(perceive(&read("C1=CCCCC1")).double_bonds.is_empty());
    }

    #[test]
    fn canonical_smiles_keeps_stereo() {
        for s in ["N[C@@H](C)C(=O)O", "C[C@H](O)C(=O)O", "F/C=C/F", "F/C=C\\F", "C/C=C/C(=O)O"] {
            let m = read(s);
            let out = write_smiles(&m);
            let back = read(&out);
            let (a, b) = (perceive(&m), perceive(&back));
            assert_eq!(a.centers.values().collect::<Vec<_>>(), b.centers.values().collect::<Vec<_>>(), "{s} → {out}");
            assert_eq!(a.double_bonds.values().collect::<Vec<_>>(), b.double_bonds.values().collect::<Vec<_>>(), "{s} → {out}");
        }
    }
}
