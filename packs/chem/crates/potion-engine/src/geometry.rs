//! Drawing geometry: where a new bond goes, how a dragged bond snaps, and how ring templates
//! are placed on empty space, on an atom or on a bond.

use std::f64::consts::PI;

use bench_chem::{Atom, AtomId, BondId, BondOrder, Element, Molecule, Point, dist};

/// A new end lands on an existing atom closer than this (bond lengths).
pub const MERGE_RADIUS: f64 = 0.3;

/// Snap steps for dragged bonds.
const SNAP_DEGREES: f64 = 15.0;

fn polar(angle: f64) -> Point {
    [angle.cos(), angle.sin()]
}

fn angle_of(from: Point, to: Point) -> f64 {
    (to[1] - from[1]).atan2(to[0] - from[0])
}

fn add(a: Point, b: Point) -> Point {
    [a[0] + b[0], a[1] + b[1]]
}

fn scale(a: Point, k: f64) -> Point {
    [a[0] * k, a[1] * k]
}

/// Nearest other atom to `p`, ignoring `skip`.
fn clearance(m: &Molecule, p: Point, skip: &[AtomId]) -> f64 {
    m.atoms().filter(|(id, _)| !skip.contains(id)).map(|(_, a)| dist(a.pos, p)).fold(f64::MAX, f64::min)
}

/// The direction (unit vector) a new bond from `atom` should take: up-right from a lone atom,
/// 120° from a single neighbour (zig-zag, away from crowding), else the middle of the widest gap.
pub fn next_direction(m: &Molecule, atom: AtomId) -> Point {
    let Ok(here) = m.atom(atom).map(|a| a.pos) else { return polar(PI / 6.0) };
    let mut angles: Vec<f64> = m.neighbors(atom).iter().filter_map(|(_, n)| m.atom(*n).ok()).map(|n| angle_of(here, n.pos)).collect();
    match angles.len() {
        0 => polar(PI / 6.0),
        1 => {
            let base = angles[0];
            let (left, right) = (base - 2.0 * PI / 3.0, base + 2.0 * PI / 3.0);
            // `left`/`right` turn relative to the heading neighbour → here.
            let neighbor = m.neighbors(atom).first().map(|(_, n)| *n);
            let prior_turn = neighbor.and_then(|n| {
                let np = m.atom(n).ok()?.pos;
                let (_, back) = m.neighbors(n).into_iter().find(|(_, x)| *x != atom)?;
                let bp = m.atom(back).ok()?.pos;
                let turn = (np[0] - bp[0]) * (here[1] - np[1]) - (np[1] - bp[1]) * (here[0] - np[0]);
                (turn.abs() > 1e-9).then_some(turn.signum())
            });
            // Zig-zag: turn the other way from the last turn; a fresh chain stays near horizontal.
            let (pick, other) = match prior_turn {
                Some(t) if t > 0.0 => (right, left),
                Some(_) => (left, right),
                None if polar(left)[1].abs() <= polar(right)[1].abs() => (left, right),
                None => (right, left),
            };
            // Unless that runs into another atom and the other side is clear.
            let room = |a: f64| clearance(m, add(here, polar(a)), &[atom]);
            if room(pick) < 0.6 && room(other) > room(pick) { polar(other) } else { polar(pick) }
        }
        _ => {
            angles.sort_by(f64::total_cmp);
            let mut best = (0.0, angles[0]);
            for (i, a) in angles.iter().enumerate() {
                let next = if i + 1 < angles.len() { angles[i + 1] } else { angles[0] + 2.0 * PI };
                let gap = next - a;
                if gap > best.0 {
                    best = (gap, a + gap / 2.0);
                }
            }
            polar(best.1)
        }
    }
}

/// Where a bond dragged from `from` toward `raw` ends: one bond length at the nearest 15°, or
/// on an existing atom when the pointer is over one.
pub fn snap_endpoint(m: &Molecule, from: Point, raw: Point, skip: Option<AtomId>) -> (Point, Option<AtomId>) {
    if let Some(hit) = m.atom_at(raw, MERGE_RADIUS).filter(|id| Some(*id) != skip)
        && let Ok(a) = m.atom(hit)
    {
        return (a.pos, Some(hit));
    }
    let step = SNAP_DEGREES.to_radians();
    let a = (angle_of(from, raw) / step).round() * step;
    (add(from, polar(a)), None)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Template {
    Benzene,
    Cyclopropane,
    Cyclobutane,
    Cyclopentane,
    Cyclohexane,
    Cycloheptane,
}

impl Template {
    pub const ALL: [Template; 6] =
        [Template::Benzene, Template::Cyclopropane, Template::Cyclobutane, Template::Cyclopentane, Template::Cyclohexane, Template::Cycloheptane];

    pub fn id(self) -> &'static str {
        match self {
            Template::Benzene => "benzene",
            Template::Cyclopropane => "cyclopropane",
            Template::Cyclobutane => "cyclobutane",
            Template::Cyclopentane => "cyclopentane",
            Template::Cyclohexane => "cyclohexane",
            Template::Cycloheptane => "cycloheptane",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Template::Benzene => "Benzene",
            Template::Cyclopropane => "Cyclopropane",
            Template::Cyclobutane => "Cyclobutane",
            Template::Cyclopentane => "Cyclopentane",
            Template::Cyclohexane => "Cyclohexane",
            Template::Cycloheptane => "Cycloheptane",
        }
    }

    pub fn parse(s: &str) -> Option<Template> {
        Template::ALL.into_iter().find(|t| t.id() == s.to_ascii_lowercase())
    }

    pub fn size(self) -> usize {
        match self {
            Template::Cyclopropane => 3,
            Template::Cyclobutane => 4,
            Template::Cyclopentane => 5,
            Template::Benzene | Template::Cyclohexane => 6,
            Template::Cycloheptane => 7,
        }
    }

    fn aromatic(self) -> bool {
        self == Template::Benzene
    }
}

/// Where a template goes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Anchor {
    /// Centred on a point, a vertex at the top.
    Point(Point),
    /// Sharing one atom, the ring on its open side.
    Atom(AtomId),
    /// Sharing a bond, the ring on the side with fewer atoms.
    Bond(BondId),
}

/// Ring vertices for `n` atoms with unit bonds, starting at `first` and turning toward `center`.
fn ring_points(n: usize, center: Point, first: Point) -> Vec<Point> {
    let r = 1.0 / (2.0 * (PI / n as f64).sin());
    let start = angle_of(center, first);
    (0..n).map(|i| add(center, scale(polar(start + 2.0 * PI * i as f64 / n as f64), r))).collect()
}

/// Add a ring; returns its atom ids in ring order. New vertices that land on existing atoms
/// merge with them, so drawing a ring next to a ring fuses them.
pub fn place_template(m: &mut Molecule, t: Template, anchor: Anchor) -> crate::Result<Vec<AtomId>> {
    let n = t.size();
    let r = 1.0 / (2.0 * (PI / n as f64).sin());
    // Existing atoms the ring reuses, by vertex index.
    let mut fixed: Vec<Option<AtomId>> = vec![None; n];
    let points = match anchor {
        Anchor::Point(c) => ring_points(n, c, add(c, [0.0, r])),
        Anchor::Atom(a) => {
            let p = m.atom(a)?.pos;
            let dir = next_direction(m, a);
            fixed[0] = Some(a);
            ring_points(n, add(p, scale(dir, r)), p)
        }
        Anchor::Bond(b) => {
            let bond = m.bond(b)?.clone();
            let (pa, pb) = (m.atom(bond.a)?.pos, m.atom(bond.b)?.pos);
            let mid = scale(add(pa, pb), 0.5);
            let (dx, dy) = (pb[0] - pa[0], pb[1] - pa[1]);
            let len = dx.hypot(dy).max(1e-9);
            let normal = [-dy / len, dx / len];
            // Apothem: distance from the bond's midpoint to the ring centre.
            let apothem = r * (PI / n as f64).cos();
            let left = add(mid, scale(normal, apothem));
            let right = add(mid, scale(normal, -apothem));
            let crowd = |c: Point| m.atoms().filter(|(id, _)| *id != bond.a && *id != bond.b).filter(|(_, at)| dist(at.pos, c) < r + 0.6).count();
            let center = if crowd(left) <= crowd(right) { left } else { right };
            let pts = ring_points(n, center, pa);
            // Walk the ring so vertex 1 is the bond's other atom.
            let forward = dist(pts.get(1).copied().unwrap_or(pa), pb) < 1e-6;
            fixed[0] = Some(bond.a);
            let pts: Vec<Point> = if forward { pts } else { std::iter::once(pa).chain(pts.iter().skip(1).rev().copied()).collect() };
            fixed[1] = Some(bond.b);
            pts
        }
    };

    let mut ids = Vec::with_capacity(n);
    for (i, p) in points.iter().enumerate() {
        let id = match fixed[i] {
            Some(id) => id,
            None => match m.atom_at(*p, MERGE_RADIUS) {
                Some(existing) => existing,
                None => m.add_atom(Atom::new(Element::C, *p))?,
            },
        };
        ids.push(id);
    }
    for i in 0..n {
        let (a, b) = (ids[i], ids[(i + 1) % n]);
        if a != b && m.bond_between(a, b).is_none() {
            m.add_bond(a, b, BondOrder::Single)?;
        }
    }
    if t.aromatic() {
        // Alternate double bonds, skipping atoms that already have one.
        for i in 0..n {
            let (a, b) = (ids[i], ids[(i + 1) % n]);
            let Some(bond) = m.bond_between(a, b) else { continue };
            let has_double = |x: AtomId| m.neighbors(x).iter().any(|(bid, _)| m.bond(*bid).is_ok_and(|bd| bd.order != BondOrder::Single));
            if m.bond(bond)?.order == BondOrder::Single && !has_double(a) && !has_double(b) {
                m.bond_mut(bond)?.order = BondOrder::Double;
            }
        }
    }
    Ok(ids)
}

#[cfg(test)]
mod tests {
    use super::*;
    use bench_chem::{Composition, write_smiles};

    #[test]
    fn chains_zig_zag() {
        let mut m = Molecule::new();
        let mut last = m.add_atom(Atom::new(Element::C, [0.0, 0.0])).unwrap();
        for _ in 0..3 {
            let p = m.atom(last).unwrap().pos;
            let d = next_direction(&m, last);
            let next = m.add_atom(Atom::new(Element::C, add(p, d))).unwrap();
            m.add_bond(last, next, BondOrder::Single).unwrap();
            last = next;
        }
        let ys: Vec<f64> = m.atoms().map(|(_, a)| (a.pos[1] * 100.0).round() / 100.0).collect();
        assert_eq!(ys, vec![0.0, 0.5, 0.0, 0.5]);
        // The third substituent on a middle atom goes opposite the other two.
        let d = next_direction(&m, AtomId(1));
        assert!(d[1] > 0.99, "{d:?}");
    }

    #[test]
    fn snapping_rounds_angles_and_finds_atoms() {
        let mut m = Molecule::new();
        let a = m.add_atom(Atom::new(Element::C, [0.0, 0.0])).unwrap();
        let b = m.add_atom(Atom::new(Element::C, [3.0, 0.0])).unwrap();
        let (p, hit) = snap_endpoint(&m, [0.0, 0.0], [2.0, 0.1], Some(a));
        assert_eq!(hit, None);
        assert!((p[0] - 1.0).abs() < 1e-9 && p[1].abs() < 1e-9);
        assert_eq!(snap_endpoint(&m, [0.0, 0.0], [3.1, 0.1], Some(a)).1, Some(b));
    }

    #[test]
    fn benzene_on_empty_space() {
        let mut m = Molecule::new();
        place_template(&mut m, Template::Benzene, Anchor::Point([0.0, 0.0])).unwrap();
        assert_eq!(Composition::whole(&m).formula(), "C6H6");
        assert_eq!(write_smiles(&m), "c1ccccc1");
        assert!((m.median_bond_length() - 1.0).abs() < 1e-9);
    }

    #[test]
    fn rings_fuse_on_a_bond_to_make_naphthalene() {
        let mut m = Molecule::new();
        place_template(&mut m, Template::Benzene, Anchor::Point([0.0, 0.0])).unwrap();
        // A single bond of the first ring.
        let shared = m.bonds().find(|(_, b)| b.order == BondOrder::Single).map(|(id, _)| id).unwrap();
        place_template(&mut m, Template::Benzene, Anchor::Bond(shared)).unwrap();
        assert_eq!(m.atom_count(), 10);
        assert_eq!(m.bond_count(), 11);
        assert_eq!(Composition::whole(&m).formula(), "C10H8");
    }

    #[test]
    fn ring_on_an_atom_makes_a_substituent() {
        let mut m = Molecule::new();
        let a = m.add_atom(Atom::new(Element::C, [0.0, 0.0])).unwrap();
        place_template(&mut m, Template::Benzene, Anchor::Atom(a)).unwrap();
        assert_eq!(m.atom_count(), 6);
        let c = m.add_atom(Atom::new(Element::C, [-1.0, 0.0])).unwrap();
        m.add_bond(a, c, BondOrder::Single).unwrap();
        assert_eq!(Composition::whole(&m).formula(), "C7H8");
    }
}
