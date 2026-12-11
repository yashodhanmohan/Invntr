//! What a drawing means chemically: implicit hydrogens, valence problems, the molecular formula
//! and masses.

use std::collections::BTreeMap;

use serde::Serialize;

use crate::{AtomId, Element, Molecule};

/// Hydrogens and valence of one atom.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AtomValence {
    /// Hydrogens not drawn as atoms.
    pub hydrogens: u8,
    /// More bonds than any normal valence allows (drawn as a warning).
    pub over_valent: bool,
}

/// Sum of bond orders on `id`, in tenths (aromatic bonds count 1.5).
fn bond_tenths(m: &Molecule, id: AtomId) -> u32 {
    m.bonds().filter(|(_, b)| b.has(id)).map(|(_, b)| b.order.tenths()).sum()
}

/// The valences an atom of this element and charge may take: those of the element with the same
/// electron count (N⁺ behaves like C, O⁻ like F, C⁻ like N).
fn charged_valences(el: Element, charge: i8) -> &'static [u8] {
    let z = i16::from(el.number()) - i16::from(charge);
    u8::try_from(z).ok().and_then(Element::from_number).map_or(&[], Element::valences)
}

pub fn atom_valence(m: &Molecule, id: AtomId) -> AtomValence {
    let Ok(atom) = m.atom(id) else {
        return AtomValence { hydrogens: 0, over_valent: false };
    };
    let used = bond_tenths(m, id).div_ceil(10);
    let allowed = charged_valences(atom.element, atom.charge);
    let auto = allowed.iter().map(|v| u32::from(*v)).find(|v| *v >= used).map_or(0, |v| v - used);
    let hydrogens = atom.hydrogens.unwrap_or_else(|| u8::try_from(auto).unwrap_or(u8::MAX));
    let max = allowed.iter().copied().max().map(u32::from);
    let over_valent = max.is_some_and(|max| used + u32::from(hydrogens) > max);
    AtomValence { hydrogens, over_valent }
}

/// Element counts (hydrogens included), with the net charge. `counts` holds every atom under its
/// element, labelled or not; `labels` says how many of them carry an isotope label (mass number).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Composition {
    pub counts: BTreeMap<Element, u64>,
    pub charge: i64,
    pub labels: BTreeMap<(Element, u16), u64>,
}

impl Composition {
    pub fn of(m: &Molecule, atoms: &[AtomId]) -> Composition {
        let mut c = Composition::default();
        for id in atoms {
            let Ok(a) = m.atom(*id) else { continue };
            *c.counts.entry(a.element).or_default() += 1;
            if let Some(iso) = a.isotope {
                *c.labels.entry((a.element, iso)).or_default() += 1;
            }
            let h = atom_valence(m, *id).hydrogens;
            if h > 0 {
                *c.counts.entry(Element::H).or_default() += u64::from(h);
            }
            c.charge += i64::from(a.charge);
        }
        c
    }

    pub fn whole(m: &Molecule) -> Composition {
        let ids: Vec<AtomId> = m.atoms().map(|(id, _)| id).collect();
        Composition::of(m, &ids)
    }

    /// The Hill formula: C first, then H, then the rest alphabetically; without carbon, all
    /// alphabetically. Charge as a suffix: `H4N+`, `C2H3O2-`, sulfate `O4S-2`. Isotope labels are
    /// not written (`[13CH4]` is `CH4`, as PubChem writes it); see [`Composition::label_text`].
    pub fn formula(&self) -> String {
        let mut out = String::new();
        let mut put = |el: Element, n: u64| {
            out.push_str(el.symbol());
            if n > 1 {
                out.push_str(&n.to_string());
            }
        };
        let has_carbon = self.counts.contains_key(&Element::C);
        let mut rest: Vec<(Element, u64)> = self.counts.iter().map(|(e, n)| (*e, *n)).collect();
        if has_carbon {
            for first in [Element::C, Element::H] {
                if let Some(n) = self.counts.get(&first) {
                    put(first, *n);
                }
            }
            rest.retain(|(e, _)| *e != Element::C && *e != Element::H);
        }
        rest.sort_by(|a, b| a.0.symbol().cmp(b.0.symbol()));
        for (e, n) in rest {
            put(e, n);
        }
        match self.charge {
            0 => {}
            1 => out.push('+'),
            -1 => out.push('-'),
            // Sign before count, so a count never runs into the last subscript (CH2-2, not CH22-).
            q if q > 0 => out.push_str(&format!("+{q}")),
            q => out.push_str(&format!("-{}", q.unsigned_abs())),
        }
        out
    }

    /// Average molecular weight, g/mol, from standard atomic weights. Isotope labels are not
    /// used: a labelled atom counts at its element's weight (check [`Composition::labels`]).
    pub fn weight(&self) -> f64 {
        self.counts.iter().map(|(e, n)| e.weight() * *n as f64).sum()
    }

    /// Monoisotopic mass, Da (electron mass taken off for cations, added for anions); `None` when
    /// an element has no tabulated isotope mass, and `None` for a structure with an isotope label,
    /// since this crate has no table of isotope masses to give the labelled atom its own.
    pub fn exact_mass(&self) -> Option<f64> {
        const ELECTRON: f64 = 0.000_548_579_909;
        if !self.labels.is_empty() {
            return None;
        }
        let mut sum = 0.0;
        for (e, n) in &self.counts {
            sum += e.monoisotopic()? * *n as f64;
        }
        Some(sum - self.charge as f64 * ELECTRON)
    }

    /// The isotope labels, e.g. `13C x1, 2H x2`; empty when there are none.
    pub fn label_text(&self) -> String {
        self.labels.iter().map(|((e, a), n)| format!("{a}{} x{n}", e.symbol())).collect::<Vec<_>>().join(", ")
    }

    /// Elements with no standard atomic weight (CIAAW gives none): their weight is a mass number.
    pub fn without_standard_weight(&self) -> Vec<String> {
        self.counts.keys().filter(|e| !e.has_standard_weight()).map(|e| e.symbol().to_string()).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Atom, BondOrder};

    fn chain(symbols: &[&str], orders: &[BondOrder]) -> Molecule {
        let mut m = Molecule::new();
        let ids: Vec<AtomId> =
            symbols.iter().enumerate().map(|(i, s)| m.add_atom(Atom::new(Element::from_symbol(s).unwrap(), [i as f64, 0.0])).unwrap()).collect();
        for (i, o) in orders.iter().enumerate() {
            m.add_bond(ids[i], ids[i + 1], *o).unwrap();
        }
        m
    }

    #[test]
    fn ethanol() {
        let m = chain(&["C", "C", "O"], &[BondOrder::Single, BondOrder::Single]);
        let c = Composition::whole(&m);
        assert_eq!(c.formula(), "C2H6O");
        assert!((c.weight() - 46.069).abs() < 0.01, "{}", c.weight());
        assert!((c.exact_mass().unwrap() - 46.041_865).abs() < 1e-4);
        assert_eq!(atom_valence(&m, AtomId(2)).hydrogens, 1);
    }

    #[test]
    fn acetonitrile_and_formaldehyde() {
        let m = chain(&["C", "C", "N"], &[BondOrder::Single, BondOrder::Triple]);
        assert_eq!(Composition::whole(&m).formula(), "C2H3N");
        let m = chain(&["C", "O"], &[BondOrder::Double]);
        assert_eq!(Composition::whole(&m).formula(), "CH2O");
    }

    #[test]
    fn lone_atoms_fill_with_hydrogen() {
        assert_eq!(Composition::whole(&chain(&["C"], &[])).formula(), "CH4");
        assert_eq!(Composition::whole(&chain(&["O"], &[])).formula(), "H2O");
        assert_eq!(Composition::whole(&chain(&["Cl"], &[])).formula(), "ClH");
        assert_eq!(Composition::whole(&chain(&["Na"], &[])).formula(), "Na");
    }

    #[test]
    fn charges_follow_the_isoelectronic_element() {
        let mut m = chain(&["N"], &[]);
        m.atom_mut(AtomId(0)).unwrap().charge = 1;
        assert_eq!(Composition::whole(&m).formula(), "H4N+");
        let mut m = chain(&["C", "C", "O"], &[BondOrder::Single, BondOrder::Single]);
        m.atom_mut(AtomId(2)).unwrap().charge = -1;
        assert_eq!(Composition::whole(&m).formula(), "C2H5O-");
        let mut m = chain(&["C"], &[]);
        m.atom_mut(AtomId(0)).unwrap().charge = -2;
        assert_eq!(Composition::whole(&m).formula(), "CH2-2");
    }

    #[test]
    fn hypervalent_sulfur_and_overloaded_carbon() {
        // S with four single bonds takes valence 4: no hydrogens, not over-valent.
        let mut m = chain(&["S"], &[]);
        let s = AtomId(0);
        for i in 0..4 {
            let f = m.add_atom(Atom::new(Element::F, [i as f64, 1.0])).unwrap();
            m.add_bond(s, f, BondOrder::Single).unwrap();
        }
        assert_eq!(atom_valence(&m, s), AtomValence { hydrogens: 0, over_valent: false });
        let mut m = chain(&["C", "C"], &[BondOrder::Triple]);
        let extra = m.add_atom(Atom::new(Element::C, [0.0, 1.0])).unwrap();
        m.add_bond(AtomId(0), extra, BondOrder::Double).unwrap();
        assert!(atom_valence(&m, AtomId(0)).over_valent);
    }

    #[test]
    fn exact_mass_is_none_for_untabulated_elements() {
        let m = chain(&["Tc"], &[]);
        assert_eq!(Composition::whole(&m).exact_mass(), None);
    }
}
