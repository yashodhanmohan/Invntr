//! Abbreviated groups (Ph, OMe, Boc, …) and structure templates (naphthalene, indole, …), and
//! putting them on a drawing.
//!
//! A group's SMILES starts at its attachment atom. Clicking an atom with a group makes that atom
//! the attachment atom (an O for OMe, the ipso carbon for Ph) and lays the rest out away from
//! the atom's other bonds. A template instead hangs off the clicked atom by a new bond, the way
//! ring templates do. Groups are expanded into real atoms; the abbreviation is how you ask for
//! them, not how they are stored.

use std::f64::consts::PI;

use crate::{AtomId, ChemError, Element, Molecule, Point, read_smiles};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Replaces the clicked atom.
    Group,
    /// Bonds to the clicked atom.
    Template,
}

#[derive(Clone, Copy, Debug)]
pub struct Group {
    /// What you type: `OMe`, `Boc`, `naphthalene`.
    pub name: &'static str,
    /// Other spellings that mean the same.
    pub aliases: &'static [&'static str],
    /// Starts at the attachment atom.
    pub smiles: &'static str,
    pub kind: Kind,
    /// Plain-words description.
    pub about: &'static str,
}

const fn g(name: &'static str, aliases: &'static [&'static str], smiles: &'static str, about: &'static str) -> Group {
    Group { name, aliases, smiles, kind: Kind::Group, about }
}

const fn t(name: &'static str, smiles: &'static str, about: &'static str) -> Group {
    Group { name, aliases: &[], smiles, kind: Kind::Template, about }
}

/// Every group and template, groups first, in the order a chemist reaches for them.
pub const GROUPS: &[Group] = &[
    g("Me", &[], "C", "methyl"),
    g("Et", &[], "CC", "ethyl"),
    g("nPr", &["Pr"], "CCC", "n-propyl"),
    g("iPr", &[], "C(C)C", "isopropyl"),
    g("nBu", &["Bu"], "CCCC", "n-butyl"),
    g("tBu", &[], "C(C)(C)C", "tert-butyl"),
    g("Cy", &[], "C1CCCCC1", "cyclohexyl"),
    g("Ph", &[], "c1ccccc1", "phenyl"),
    g("Bn", &[], "Cc1ccccc1", "benzyl"),
    g("PMB", &[], "Cc1ccc(OC)cc1", "4-methoxybenzyl"),
    g("Ac", &[], "C(C)=O", "acetyl"),
    g("Bz", &[], "C(=O)c1ccccc1", "benzoyl"),
    g("Piv", &[], "C(=O)C(C)(C)C", "pivaloyl"),
    g("Boc", &[], "C(=O)OC(C)(C)C", "tert-butoxycarbonyl"),
    g("Cbz", &["Z"], "C(=O)OCc1ccccc1", "benzyloxycarbonyl"),
    g("Fmoc", &[], "C(=O)OCC1c2ccccc2-c2ccccc12", "9-fluorenylmethoxycarbonyl"),
    g("Ts", &["Tos"], "S(=O)(=O)c1ccc(C)cc1", "tosyl"),
    g("Ms", &[], "S(C)(=O)=O", "mesyl"),
    g("Tf", &[], "S(=O)(=O)C(F)(F)F", "triflyl"),
    g("TMS", &[], "[Si](C)(C)C", "trimethylsilyl"),
    g("TBS", &["TBDMS"], "[Si](C)(C)C(C)(C)C", "tert-butyldimethylsilyl"),
    g("TIPS", &[], "[Si](C(C)C)(C(C)C)C(C)C", "triisopropylsilyl"),
    g("THP", &[], "C1CCCCO1", "tetrahydropyran-2-yl"),
    g("Bpin", &[], "B1OC(C)(C)C(C)(C)O1", "pinacolatoboryl"),
    g("OH", &[], "O", "hydroxy"),
    g("OMe", &[], "OC", "methoxy"),
    g("OEt", &[], "OCC", "ethoxy"),
    g("OtBu", &[], "OC(C)(C)C", "tert-butoxy"),
    g("OPh", &[], "Oc1ccccc1", "phenoxy"),
    g("OBn", &[], "OCc1ccccc1", "benzyloxy"),
    g("OAc", &[], "OC(C)=O", "acetoxy"),
    g("OTs", &[], "OS(=O)(=O)c1ccc(C)cc1", "tosyloxy"),
    g("OMs", &[], "OS(C)(=O)=O", "mesyloxy"),
    g("OTf", &[], "OS(=O)(=O)C(F)(F)F", "triflyloxy"),
    g("SH", &[], "S", "sulfanyl"),
    g("SMe", &[], "SC", "methylsulfanyl"),
    g("NH2", &[], "N", "amino"),
    g("NHMe", &[], "NC", "methylamino"),
    g("NMe2", &[], "N(C)C", "dimethylamino"),
    g("NHAc", &[], "NC(C)=O", "acetamido"),
    g("NHBoc", &[], "NC(=O)OC(C)(C)C", "Boc-amino"),
    g("NO2", &[], "[N+](=O)[O-]", "nitro"),
    g("CN", &[], "C#N", "cyano"),
    g("CHO", &[], "C=O", "formyl"),
    g("CO2H", &["COOH"], "C(=O)O", "carboxy"),
    g("CO2Me", &["COOMe"], "C(=O)OC", "methoxycarbonyl"),
    g("CO2Et", &["COOEt"], "C(=O)OCC", "ethoxycarbonyl"),
    g("CONH2", &[], "C(N)=O", "carbamoyl"),
    g("CF3", &[], "C(F)(F)F", "trifluoromethyl"),
    g("SO2Me", &[], "S(C)(=O)=O", "methylsulfonyl"),
    g("SO3H", &[], "S(=O)(=O)O", "sulfo"),
    t("pyridine", "c1ccncc1", "pyridin-4-yl"),
    t("pyrimidine", "c1cncnc1", "pyrimidin-5-yl"),
    t("furan", "c1ccco1", "furan-2-yl"),
    t("thiophene", "c1cccs1", "thiophen-2-yl"),
    t("pyrrole", "n1cccc1", "pyrrol-1-yl"),
    t("imidazole", "n1ccnc1", "imidazol-1-yl"),
    t("naphthalene", "c1ccc2ccccc2c1", "naphthalen-2-yl"),
    t("indole", "c1c[nH]c2ccccc12", "indol-3-yl"),
    t("quinoline", "c1ccc2ncccc2c1", "quinolin-6-yl"),
    t("benzimidazole", "c1nc2ccccc2[nH]1", "benzimidazol-2-yl"),
    t("purine", "n1cnc2cncnc21", "purin-9-yl"),
    t("piperidine", "N1CCCCC1", "piperidin-1-yl"),
    t("piperazine", "N1CCNCC1", "piperazin-1-yl"),
    t("morpholine", "N1CCOCC1", "morpholin-4-yl"),
    t("cyclohexane", "C1CCCCC1", "cyclohexyl"),
    t("adamantane", "C12CC3CC(CC(C3)C1)C2", "adamantan-1-yl"),
    t("steroid", "C1CCC2C(C1)CCC1C2CCC2CCCC21", "steroid skeleton (gonane), bonded at C3"),
];

/// The group or template called `name` (case-sensitive first, then any case).
pub fn find(name: &str) -> Option<&'static Group> {
    let n = name.trim();
    GROUPS
        .iter()
        .find(|g| g.name == n || g.aliases.contains(&n))
        .or_else(|| GROUPS.iter().find(|g| g.name.eq_ignore_ascii_case(n) || g.aliases.iter().any(|a| a.eq_ignore_ascii_case(n))))
}

fn sub(a: Point, b: Point) -> Point {
    [a[0] - b[0], a[1] - b[1]]
}

fn angle(v: Point) -> f64 {
    v[1].atan2(v[0])
}

/// The ideal gaps between `n` bonds around an atom, smallest first.
fn ideal_gaps(n: usize, linear: bool) -> Vec<f64> {
    match n {
        0 | 1 => vec![],
        2 if linear => vec![PI, PI],
        2 => vec![2.0 * PI / 3.0, 4.0 * PI / 3.0],
        _ => vec![2.0 * PI / n as f64; n],
    }
}

/// How far a set of bond directions is from evenly spread (0 = ideal).
fn spread_penalty(mut angles: Vec<f64>, linear: bool) -> f64 {
    let n = angles.len();
    if n < 2 {
        return 0.0;
    }
    for a in &mut angles {
        *a = a.rem_euclid(2.0 * PI);
    }
    angles.sort_by(f64::total_cmp);
    let mut gaps: Vec<f64> = angles.windows(2).map(|w| w.get(1).copied().unwrap_or(0.0) - w.first().copied().unwrap_or(0.0)).collect();
    gaps.push(2.0 * PI - (angles.last().copied().unwrap_or(0.0) - angles.first().copied().unwrap_or(0.0)));
    gaps.sort_by(f64::total_cmp);
    gaps.iter().zip(ideal_gaps(n, linear)).map(|(g, i)| (g - i).powi(2)).sum()
}

/// A turn (and maybe a mirror) of a group about its attachment atom.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Turn {
    theta: f64,
    mirror: bool,
}

impl Turn {
    /// Where offset `v` from the attachment atom at `p` lands.
    pub(crate) fn apply(self, p: Point, v: Point) -> Point {
        let v = if self.mirror { [v[0], -v[1]] } else { v };
        let (s, c) = self.theta.sin_cos();
        [p[0] + v[0] * c - v[1] * s, p[1] + v[0] * s + v[1] * c]
    }

    /// Try every 15° turn, mirrored and not; keep the one with the most even bonds at the
    /// attachment atom `p` and the fewest clashes with the drawing. `existing` are the drawing's
    /// bonds at `p` and `group_dirs` the group's, as offsets; `rest` are the group's other atoms
    /// as offsets from `p`, and `others` the drawing's atoms.
    pub(crate) fn best(p: Point, existing: &[Point], group_dirs: &[Point], rest: &[Point], others: &[Point], linear: bool) -> Turn {
        let mut best: Option<(f64, Turn)> = None;
        for mirror in [false, true] {
            for k in 0..24 {
                let t = Turn { theta: k as f64 * PI / 12.0, mirror };
                let dirs: Vec<f64> = existing.iter().map(|d| angle(*d)).chain(group_dirs.iter().map(|d| angle(sub(t.apply(p, *d), p)))).collect();
                let spread = spread_penalty(dirs, linear);
                let clash: f64 =
                    rest.iter().map(|v| t.apply(p, *v)).map(|q| others.iter().map(|o| (0.9 - crate::dist(q, *o)).max(0.0).powi(2)).sum::<f64>()).sum();
                let score = spread + 10.0 * clash;
                if best.is_none_or(|(s, _)| score < s - 1e-9) {
                    best = Some((score, t));
                }
            }
        }
        best.map_or(Turn { theta: 0.0, mirror: false }, |(_, t)| t)
    }
}

/// The group laid out alone, with the atom that bonds to the drawing.
fn fragment(group: &Group) -> Result<(Molecule, AtomId), ChemError> {
    let smiles = match group.kind {
        Kind::Group => group.smiles.to_string(),
        // A stand-in atom for the clicked one, bonded to the template's first atom.
        Kind::Template => format!("C{}", group.smiles),
    };
    let m = read_smiles(&smiles)?;
    let anchor = m.atoms().next().map(|(id, _)| id).ok_or_else(|| ChemError::Invalid("empty group".into()))?;
    Ok((m, anchor))
}

/// Put `group` on atom `target`: a group replaces it, a template bonds to it. Returns the new
/// atoms (and `target`, for a group).
pub fn attach(m: &mut Molecule, target: AtomId, group: &Group) -> Result<Vec<AtomId>, ChemError> {
    let (frag, anchor) = fragment(group)?;
    let p = m.atom(target)?.pos;
    let existing: Vec<Point> = m.neighbors(target).iter().filter_map(|(_, n)| m.atom(*n).ok()).map(|a| sub(a.pos, p)).collect();
    let fa = frag.atom(anchor)?.pos;
    let group_dirs: Vec<Point> = frag.neighbors(anchor).iter().filter_map(|(_, n)| frag.atom(*n).ok()).map(|a| sub(a.pos, fa)).collect();
    // A triple bond at the attachment atom makes it linear (nitriles, alkynes).
    let triple = |mol: &Molecule, at: AtomId| mol.neighbors(at).iter().filter_map(|(b, _)| mol.bond(*b).ok()).any(|b| b.order == crate::BondOrder::Triple);
    let linear = triple(&frag, anchor) || triple(m, target);
    let others: Vec<Point> = m.atoms().filter(|(id, _)| *id != target).map(|(_, a)| a.pos).collect();
    let rest: Vec<Point> = frag.atoms().filter(|(id, _)| *id != anchor).map(|(_, a)| sub(a.pos, fa)).collect();
    let turn = Turn::best(p, &existing, &group_dirs, &rest, &others, linear);
    let place = |v: Point| turn.apply(p, v);

    let mut map = std::collections::BTreeMap::new();
    map.insert(anchor, target);
    if group.kind == Kind::Group {
        let a = frag.atom(anchor)?.clone();
        let t = m.atom_mut(target)?;
        t.element = a.element;
        t.charge = a.charge;
        t.isotope = None;
        t.hydrogens = None;
    }
    let mut out = if group.kind == Kind::Group { vec![target] } else { Vec::new() };
    for (id, a) in frag.atoms() {
        if id == anchor {
            continue;
        }
        let mut atom = a.clone();
        atom.pos = place(sub(a.pos, fa));
        let new = m.add_atom(atom)?;
        map.insert(id, new);
        out.push(new);
    }
    for (_, b) in frag.bonds() {
        let (Some(&x), Some(&y)) = (map.get(&b.a), map.get(&b.b)) else { continue };
        m.add_bond(x, y, b.order)?;
    }
    Ok(out)
}

/// The group or template on its own: its attachment atom capped with hydrogen, so `Ph` is
/// benzene and `imidazole` (written from N1) is 1H-imidazole.
pub fn alone(group: &Group) -> Result<Molecule, ChemError> {
    let mut m = read_smiles(&format!("[H]{}", group.smiles))?;
    // The cap is an explicit H atom; take it off and let valence count it.
    let cap = m.atoms().next().filter(|(_, a)| a.element == Element::H).map(|(id, _)| id);
    if let Some(h) = cap {
        m.remove_atom(h)?;
    }
    Ok(m)
}

/// Put `group` on empty space, centred on `at`.
pub fn place(m: &mut Molecule, at: Point, group: &Group) -> Result<Vec<AtomId>, ChemError> {
    let mut frag = alone(group)?;
    let Some((lo, hi)) = frag.bounds() else { return Ok(Vec::new()) };
    frag.translate([at[0] - (lo[0] + hi[0]) / 2.0, at[1] - (lo[1] + hi[1]) / 2.0]);
    Ok(m.merge(&frag)?.into_values().collect())
}

/// Formula of the group as drawn on its own (`Ph` → C6H6 is wrong for a substituent, so the
/// attachment hydrogen is taken off): C6H5 for Ph, CH3O for OMe.
pub fn formula(group: &Group) -> String {
    let Ok(m) = alone(group) else { return String::new() };
    let mut c = crate::Composition::whole(&m);
    if group.kind == Kind::Group
        && let Some(h) = c.counts.get_mut(&Element::H)
    {
        *h = h.saturating_sub(1);
        if *h == 0 {
            c.counts.remove(&Element::H);
        }
    }
    c.formula()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{BondOrder, Composition, read_smiles, write_smiles};

    #[test]
    fn every_entry_reads_and_names_are_unique() {
        let mut seen = std::collections::BTreeSet::new();
        for g in GROUPS {
            assert!(alone(g).is_ok(), "{} alone", g.name);
            let mut m = read_smiles("CC").unwrap();
            assert!(attach(&mut m, AtomId(1), g).is_ok(), "{} attached", g.name);
            assert!(m.atoms().all(|(id, _)| !crate::atom_valence(&m, id).over_valent), "{} over-valent", g.name);
            for n in std::iter::once(&g.name).chain(g.aliases) {
                assert!(seen.insert(n.to_ascii_lowercase()), "duplicate name {n}");
            }
        }
        assert_eq!(find("ome").map(|g| g.name), Some("OMe"));
        assert_eq!(find("COOH").map(|g| g.name), Some("CO2H"));
        assert!(find("unobtainium").is_none());
        assert_eq!(formula(find("Ph").unwrap()), "C6H5");
        assert_eq!(formula(find("Boc").unwrap()), "C5H9O2");
    }

    /// Draw `base`, put `group` on its atom `at`, return canonical SMILES.
    fn put(base: &str, at: u32, group: &str) -> (Molecule, String) {
        let mut m = read_smiles(base).unwrap();
        attach(&mut m, AtomId(at), find(group).unwrap()).unwrap();
        let s = write_smiles(&m);
        (m, s)
    }

    #[test]
    fn groups_replace_the_atom() {
        // the methyl of toluene becomes OMe: anisole... with the ring carbon kept
        let (_, s) = put("Cc1ccccc1", 0, "OMe");
        assert_eq!(s, write_smiles(&read_smiles("COc1ccccc1").unwrap()));
        let (_, s) = put("CCNC", 3, "Boc");
        assert_eq!(s, write_smiles(&read_smiles("CCNC(=O)OC(C)(C)C").unwrap()));
        let (_, s) = put("CC", 1, "Ph");
        assert_eq!(s, write_smiles(&read_smiles("Cc1ccccc1").unwrap()));
        let (m, _) = put("CC", 1, "NO2");
        assert_eq!(Composition::whole(&m).formula(), "CH3NO2"); // nitromethane: the clicked C became the N
    }

    #[test]
    fn templates_bond_to_the_atom() {
        let (m, s) = put("CC", 1, "naphthalene");
        assert_eq!(s, write_smiles(&read_smiles("CCc1ccc2ccccc2c1").unwrap()));
        let (_, s) = put("CC", 1, "morpholine");
        assert_eq!(s, write_smiles(&read_smiles("CCN1CCOCC1").unwrap()), "through N");
        let (_, s) = put("CC", 1, "indole");
        assert_eq!(s, write_smiles(&read_smiles("CCc1c[nH]c2ccccc12").unwrap()), "at C3");
        assert!(m.bonds().all(|(_, b)| b.order != BondOrder::Aromatic), "kekulé bonds only");
    }

    #[test]
    fn bonds_spread_evenly_and_do_not_clash() {
        // OMe on the end of a chain: C–O–C bent near 120°, not straight
        let (m, _) = put("CC", 1, "OMe");
        let o = AtomId(1);
        let dirs: Vec<Point> = m.neighbors(o).iter().map(|(_, n)| sub(m.atom(*n).unwrap().pos, m.atom(o).unwrap().pos)).collect();
        let a = (angle(dirs[0]) - angle(dirs[1])).abs().rem_euclid(2.0 * PI);
        let a = a.min(2.0 * PI - a);
        assert!((a - 2.0 * PI / 3.0).abs() < 0.2, "C–O–C angle {}", a.to_degrees());
        // tBu on a crowded ring atom: no atom lands on another
        let (m, _) = put("Cc1ccccc1C", 0, "tBu");
        let pts: Vec<Point> = m.atoms().map(|(_, a)| a.pos).collect();
        for (i, p) in pts.iter().enumerate() {
            for q in pts.iter().skip(i + 1) {
                assert!(crate::dist(*p, *q) > 0.5, "atoms overlap");
            }
        }
    }

    #[test]
    fn placing_on_space_is_the_parent_compound() {
        let mut m = Molecule::new();
        place(&mut m, [5.0, 5.0], find("Ph").unwrap()).unwrap();
        assert_eq!(Composition::whole(&m).formula(), "C6H6");
        let (lo, hi) = m.bounds().unwrap();
        assert!(((lo[0] + hi[0]) / 2.0 - 5.0).abs() < 1e-9);
        let mut m = Molecule::new();
        place(&mut m, [0.0, 0.0], find("imidazole").unwrap()).unwrap();
        assert_eq!(write_smiles(&m), write_smiles(&read_smiles("c1c[nH]cn1").unwrap()));
    }
}
