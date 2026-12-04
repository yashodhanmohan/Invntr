//! SMILES input (OpenSMILES): organic-subset and bracket atoms (isotope, aromatic lowercase,
//! chirality, hydrogen count, charge, class), bonds `- = # : / \`, branches, ring closures
//! (`1`–`9`, `%nn`) and `.` between pieces. Aromatic input is kekulized. The parse gives atoms
//! without positions; [`crate::layout`] places them. Chirality and double-bond directions are
//! returned as written, for the stereo step.

use std::collections::BTreeMap;

use crate::{Atom, AtomId, BondId, BondOrder, ChemError, Element, MAX_ATOMS, Molecule, atom_valence};

/// Longest SMILES accepted.
pub const MAX_SMILES_LEN: usize = 100_000;

/// `@` (anticlockwise) or `@@` (clockwise), looking from the first neighbour, in written order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WrittenChirality {
    pub atom: AtomId,
    pub clockwise: bool,
    /// Neighbours in SMILES order; `None` is the bracket's implicit hydrogen.
    pub neighbors: Vec<Option<AtomId>>,
}

/// A `/` or `\` on a single bond, written from `from` to `to`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WrittenDirection {
    pub bond: BondId,
    pub from: AtomId,
    pub to: AtomId,
    /// `/` is "up", `\` is "down".
    pub up: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ParsedSmiles {
    pub molecule: Molecule,
    pub chirality: Vec<WrittenChirality>,
    pub directions: Vec<WrittenDirection>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Sym {
    None,
    Single,
    Double,
    Triple,
    Aromatic,
    Up,
    Down,
}

/// An open ring closure: the atom, the bond symbol written at the opening, and the slot in that
/// atom's chirality neighbour list waiting for the partner.
type OpenRing = (AtomId, Sym, Option<(usize, usize)>);

struct Parser<'a> {
    s: &'a [u8],
    i: usize,
    out: ParsedSmiles,
    aromatic: BTreeMap<AtomId, bool>,
    /// Open ring closures: digit → (atom, bond symbol written at the opening, slot in that atom's
    /// chirality neighbour list).
    rings: BTreeMap<u32, OpenRing>,
    /// Index into `out.chirality` for atoms with `@`.
    chiral_index: BTreeMap<AtomId, usize>,
}

fn err(at: usize, msg: impl Into<String>) -> ChemError {
    ChemError::Parse(format!("SMILES position {}: {}", at + 1, msg.into()))
}

impl<'a> Parser<'a> {
    fn peek(&self) -> Option<u8> {
        self.s.get(self.i).copied()
    }

    fn bump(&mut self) -> Option<u8> {
        let c = self.peek();
        self.i += usize::from(c.is_some());
        c
    }

    fn number(&mut self) -> Option<u32> {
        let start = self.i;
        while self.peek().is_some_and(|c| c.is_ascii_digit()) && self.i - start < 6 {
            self.i += 1;
        }
        std::str::from_utf8(self.s.get(start..self.i)?).ok()?.parse().ok()
    }

    fn add_atom(&mut self, atom: Atom, aromatic: bool) -> Result<AtomId, ChemError> {
        if self.out.molecule.atom_count() >= MAX_ATOMS {
            return Err(ChemError::TooLarge(MAX_ATOMS));
        }
        let id = self.out.molecule.add_atom(atom)?;
        self.aromatic.insert(id, aromatic);
        Ok(id)
    }

    /// Note `n` as the next neighbour of chiral atom `a`; returns the slot when it is a
    /// placeholder for a ring closure not yet resolved.
    fn note_neighbor(&mut self, a: AtomId, n: Option<AtomId>) -> Option<(usize, usize)> {
        let ci = *self.chiral_index.get(&a)?;
        let c = self.out.chirality.get_mut(ci)?;
        c.neighbors.push(n);
        Some((ci, c.neighbors.len() - 1))
    }

    fn bond(&mut self, a: AtomId, b: AtomId, sym: Sym) -> Result<(), ChemError> {
        let both_aromatic = self.aromatic.get(&a) == Some(&true) && self.aromatic.get(&b) == Some(&true);
        let order = match sym {
            Sym::Double => BondOrder::Double,
            Sym::Triple => BondOrder::Triple,
            Sym::Aromatic => BondOrder::Aromatic,
            Sym::None if both_aromatic => BondOrder::Aromatic,
            _ => BondOrder::Single,
        };
        if a == b || self.out.molecule.bond_between(a, b).is_some() {
            return Err(err(self.i, "an atom bonded to itself or twice to the same atom"));
        }
        let id = self.out.molecule.add_bond(a, b, order)?;
        if matches!(sym, Sym::Up | Sym::Down) {
            self.out.directions.push(WrittenDirection { bond: id, from: a, to: b, up: sym == Sym::Up });
        }
        Ok(())
    }

    fn bond_symbol(&mut self) -> Result<Sym, ChemError> {
        Ok(match self.peek() {
            Some(b'-') => Sym::Single,
            Some(b'=') => Sym::Double,
            Some(b'#') => Sym::Triple,
            Some(b':') => Sym::Aromatic,
            Some(b'/') => Sym::Up,
            Some(b'\\') => Sym::Down,
            Some(b'$') => return Err(err(self.i, "quadruple bonds are not supported")),
            _ => return Ok(Sym::None),
        })
        .inspect(|_| {
            self.i += 1;
        })
    }

    fn organic_atom(&mut self) -> Result<Option<(Atom, bool)>, ChemError> {
        let c = match self.peek() {
            Some(c) => c,
            None => return Ok(None),
        };
        let two = self.s.get(self.i..self.i + 2);
        let (sym, len, aromatic) = match (c, two) {
            (b'C', Some(b"Cl")) => ("Cl", 2, false),
            (b'B', Some(b"Br")) => ("Br", 2, false),
            (b'B' | b'C' | b'N' | b'O' | b'P' | b'S' | b'F' | b'I', _) => (std::str::from_utf8(&self.s[self.i..self.i + 1]).unwrap_or("C"), 1, false),
            (b'b' | b'c' | b'n' | b'o' | b'p' | b's', _) => (std::str::from_utf8(&self.s[self.i..self.i + 1]).unwrap_or("c"), 1, true),
            (b'*', _) => return Err(err(self.i, "wildcard atoms (*) are not supported")),
            _ => return Ok(None),
        };
        let element = Element::from_symbol(sym).ok_or_else(|| err(self.i, format!("unknown element {sym}")))?;
        self.i += len;
        Ok(Some((Atom::new(element, [0.0, 0.0]), aromatic)))
    }

    /// `[` isotope? symbol chirality? hcount? charge? class? `]`
    fn bracket_atom(&mut self) -> Result<(Atom, bool, Option<bool>, u8), ChemError> {
        let open = self.i;
        self.i += 1;
        let isotope = if self.peek().is_some_and(|c| c.is_ascii_digit()) {
            let v = self.number().ok_or_else(|| err(self.i, "bad isotope"))?;
            Some(u16::try_from(v).ok().filter(|v| (1..=300).contains(v)).ok_or_else(|| err(self.i, "isotope out of range"))?)
        } else {
            None
        };
        // Element symbol: an uppercase letter and an optional lowercase one, or an aromatic
        // lowercase symbol (c, n, o, p, s, b, se, as, te).
        let start = self.i;
        let first = self.bump().ok_or_else(|| err(self.i, "unterminated bracket atom"))?;
        let (element, aromatic) = if first.is_ascii_uppercase() {
            let two = self.peek().filter(u8::is_ascii_lowercase).map(|c| format!("{}{}", first as char, c as char));
            match two.as_deref().and_then(Element::from_symbol) {
                Some(e) => {
                    self.i += 1;
                    (e, false)
                }
                None => (Element::from_symbol(&(first as char).to_string()).ok_or_else(|| err(start, "unknown element"))?, false),
            }
        } else if first.is_ascii_lowercase() {
            let pair = self.peek().map(|c| format!("{}{}", first as char, c as char));
            match pair.as_deref() {
                Some("se" | "as" | "te") => {
                    self.i += 1;
                    (Element::from_symbol(pair.as_deref().unwrap_or("se")).ok_or_else(|| err(start, "unknown element"))?, true)
                }
                _ => match first {
                    b'b' | b'c' | b'n' | b'o' | b'p' | b's' => {
                        (Element::from_symbol(&(first as char).to_string()).ok_or_else(|| err(start, "unknown element"))?, true)
                    }
                    _ => return Err(err(start, "unknown aromatic element")),
                },
            }
        } else {
            return Err(err(start, "expected an element symbol"));
        };
        let mut chiral = None;
        if self.peek() == Some(b'@') {
            self.i += 1;
            chiral = Some(false);
            if self.peek() == Some(b'@') {
                self.i += 1;
                chiral = Some(true);
            } else if self.s.get(self.i..self.i + 2).is_some_and(|t| t == b"TH" || t == b"AL" || t == b"SP" || t == b"TB" || t == b"OH") {
                return Err(err(self.i, "extended chirality classes (@TH, @SP…) are not supported"));
            }
        }
        let mut h = 0u8;
        if self.peek() == Some(b'H') {
            self.i += 1;
            h = 1;
            if self.peek().is_some_and(|c| c.is_ascii_digit()) {
                h = self.number().and_then(|v| u8::try_from(v).ok()).filter(|v| *v <= 8).ok_or_else(|| err(self.i, "hydrogen count out of range"))?;
            }
        }
        let mut charge: i32 = 0;
        while let Some(c @ (b'+' | b'-')) = self.peek() {
            self.i += 1;
            let sign = if c == b'+' { 1 } else { -1 };
            if self.peek().is_some_and(|d| d.is_ascii_digit()) {
                let v = self.number().and_then(|v| i32::try_from(v).ok()).filter(|v| *v <= 8).ok_or_else(|| err(self.i, "charge out of range"))?;
                charge += sign * v;
                break;
            }
            charge += sign;
        }
        if self.peek() == Some(b':') {
            self.i += 1;
            self.number();
        }
        if self.bump() != Some(b']') {
            return Err(err(open, "unterminated bracket atom"));
        }
        let charge = i8::try_from(charge).ok().filter(|q| (-8..=8).contains(q)).ok_or_else(|| err(open, "charge out of range"))?;
        let mut atom = Atom::new(element, [0.0, 0.0]);
        atom.isotope = isotope;
        atom.charge = charge;
        atom.hydrogens = Some(h);
        Ok((atom, aromatic, chiral, h))
    }

    fn parse(mut self) -> Result<ParsedSmiles, ChemError> {
        let mut prev: Option<AtomId> = None;
        let mut branches: Vec<Option<AtomId>> = Vec::new();
        let mut pending = Sym::None;
        while let Some(c) = self.peek() {
            match c {
                b' ' | b'\t' | b'\n' | b'\r' => break,
                b'(' => {
                    if prev.is_none() {
                        return Err(err(self.i, "a branch must follow an atom"));
                    }
                    if branches.len() > 10_000 {
                        return Err(err(self.i, "branches nested too deeply"));
                    }
                    branches.push(prev);
                    self.i += 1;
                }
                b')' => {
                    prev = branches.pop().ok_or_else(|| err(self.i, "unmatched )"))?;
                    self.i += 1;
                }
                b'.' => {
                    prev = None;
                    self.i += 1;
                }
                b'-' | b'=' | b'#' | b':' | b'/' | b'\\' | b'$' => {
                    if pending != Sym::None {
                        return Err(err(self.i, "two bond symbols in a row"));
                    }
                    pending = self.bond_symbol()?;
                }
                b'0'..=b'9' | b'%' => {
                    let at = self.i;
                    let digit = if c == b'%' {
                        self.i += 1;
                        let d = self.s.get(self.i..self.i + 2).and_then(|t| std::str::from_utf8(t).ok()).and_then(|t| t.parse::<u32>().ok());
                        self.i += 2;
                        d.ok_or_else(|| err(at, "% needs two digits"))?
                    } else {
                        self.i += 1;
                        u32::from(c - b'0')
                    };
                    let a = prev.ok_or_else(|| err(at, "a ring closure must follow an atom"))?;
                    match self.rings.remove(&digit) {
                        Some((other, open_sym, slot)) => {
                            let sym = if pending != Sym::None { pending } else { open_sym };
                            if pending != Sym::None
                                && open_sym != Sym::None
                                && pending != open_sym
                                && !matches!((pending, open_sym), (Sym::Up | Sym::Down, Sym::Up | Sym::Down))
                            {
                                return Err(err(at, "the two ends of a ring closure disagree on the bond"));
                            }
                            self.bond(other, a, sym)?;
                            if let Some((ci, si)) = slot
                                && let Some(n) = self.out.chirality.get_mut(ci).and_then(|c| c.neighbors.get_mut(si))
                            {
                                *n = Some(a);
                            }
                            self.note_neighbor(a, Some(other));
                        }
                        None => {
                            // The partner is filled in when the ring closes.
                            let slot = self.note_neighbor(a, None);
                            self.rings.insert(digit, (a, pending, slot));
                        }
                    }
                    pending = Sym::None;
                }
                b'[' => {
                    let (atom, aromatic, chiral, h) = self.bracket_atom()?;
                    let id = self.add_atom(atom, aromatic)?;
                    if let Some(clockwise) = chiral {
                        self.chiral_index.insert(id, self.out.chirality.len());
                        self.out.chirality.push(WrittenChirality { atom: id, clockwise, neighbors: Vec::new() });
                    }
                    self.link(prev, id, pending)?;
                    if chiral.is_some() && h > 0 {
                        self.note_neighbor(id, None);
                    }
                    pending = Sym::None;
                    prev = Some(id);
                }
                _ => match self.organic_atom()? {
                    Some((atom, aromatic)) => {
                        let id = self.add_atom(atom, aromatic)?;
                        self.link(prev, id, pending)?;
                        pending = Sym::None;
                        prev = Some(id);
                    }
                    None => return Err(err(self.i, format!("unexpected `{}`", c as char))),
                },
            }
        }
        if let Some(rest) = self.s.get(self.i..)
            && rest.iter().any(|c| !c.is_ascii_whitespace())
            && !rest.starts_with(b" ")
        {
            return Err(err(self.i, "unexpected text"));
        }
        if !branches.is_empty() {
            return Err(err(self.i, "unclosed ("));
        }
        if let Some(d) = self.rings.keys().next() {
            return Err(err(self.i, format!("ring closure {d} is never closed")));
        }
        if pending != Sym::None {
            return Err(err(self.i, "a bond with nothing after it"));
        }
        // Placeholders for implicit H must precede ring/following neighbours only when the H
        // was noted at the atom; chirality lists keep `None` for it.
        let mut out = self.out;
        // Bracket atoms whose hydrogen count matches the valence rule become automatic, so a
        // later edit (adding a bond) updates their hydrogens like any other atom.
        let fixed: Vec<AtomId> = out.molecule.atoms().filter(|(_, a)| a.hydrogens.is_some()).map(|(id, _)| id).collect();
        crate::kekulize(&mut out.molecule)?;
        for id in fixed {
            let Ok(h) = out.molecule.atom(id).map(|a| a.hydrogens) else { continue };
            if let Ok(a) = out.molecule.atom_mut(id) {
                a.hydrogens = None;
            }
            if atom_valence(&out.molecule, id).hydrogens != h.unwrap_or(0)
                && let Ok(a) = out.molecule.atom_mut(id)
            {
                a.hydrogens = h;
            }
        }
        Ok(out)
    }

    fn link(&mut self, prev: Option<AtomId>, id: AtomId, sym: Sym) -> Result<(), ChemError> {
        if let Some(p) = prev {
            self.bond(p, id, sym)?;
            self.note_neighbor(p, Some(id));
            self.note_neighbor(id, Some(p));
        } else if sym != Sym::None {
            return Err(err(self.i, "a bond with nothing before it"));
        }
        Ok(())
    }
}

/// Parse SMILES into atoms and bonds (no positions yet) with the stereo marks as written.
pub fn parse_smiles(text: &str) -> Result<ParsedSmiles, ChemError> {
    let text = text.trim();
    if text.is_empty() {
        return Err(ChemError::Parse("empty SMILES".into()));
    }
    if text.len() > MAX_SMILES_LEN {
        return Err(ChemError::Parse(format!("SMILES longer than {MAX_SMILES_LEN} characters")));
    }
    // Reaction SMILES and CX extensions are not molecules.
    let core = text.split_whitespace().next().unwrap_or(text);
    if core.contains('>') {
        return Err(ChemError::Parse("that is reaction SMILES (contains >)".into()));
    }
    Parser { s: core.as_bytes(), i: 0, out: ParsedSmiles::default(), aromatic: BTreeMap::new(), rings: BTreeMap::new(), chiral_index: BTreeMap::new() }.parse()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Composition, write_smiles};

    fn formula(s: &str) -> String {
        Composition::whole(&parse_smiles(s).unwrap().molecule).formula()
    }

    #[test]
    fn common_molecules() {
        assert_eq!(formula("CCO"), "C2H6O");
        assert_eq!(formula("CC(=O)Oc1ccccc1C(=O)O"), "C9H8O4");
        assert_eq!(formula("CN1C=NC2=C1C(=O)N(C(=O)N2C)C"), "C8H10N4O2");
        assert_eq!(formula("Cn1cnc2c1c(=O)n(C)c(=O)n2C"), "C8H10N4O2");
        assert_eq!(formula("c1ccc2ccccc2c1"), "C10H8");
        assert_eq!(formula("c1cc[nH]c1"), "C4H5N");
        assert_eq!(formula("[NH4+].[Cl-]"), "ClH4N");
        assert_eq!(formula("C[C@@H](C(=O)O)N"), "C3H7NO2");
        assert_eq!(formula("F/C=C/F"), "C2H2F2");
        assert_eq!(formula("[13CH4]"), "CH4");
        assert_eq!(formula("C%10CC%10"), "C3H6");
        assert_eq!(formula("OS(=O)(=O)O"), "H2O4S");
    }

    #[test]
    fn round_trips_through_canonical_smiles() {
        for s in ["CC(=O)Oc1ccccc1C(=O)O", "c1ccc2ccccc2c1", "c1cc[nH]c1", "O=C1CCCCC1", "C#N", "c1ccncc1", "[O-][N+](=O)c1ccccc1"] {
            let m = parse_smiles(s).unwrap().molecule;
            let canon = write_smiles(&m);
            let again = write_smiles(&parse_smiles(&canon).unwrap().molecule);
            assert_eq!(canon, again, "{s}");
        }
    }

    #[test]
    fn stereo_marks_are_recorded() {
        let p = parse_smiles("N[C@@H](C)C(=O)O").unwrap();
        assert_eq!(p.chirality.len(), 1);
        let c = &p.chirality[0];
        assert!(c.clockwise);
        // from N, implicit H, then CH3, then the carboxyl carbon
        assert_eq!(c.neighbors, vec![Some(AtomId(0)), None, Some(AtomId(2)), Some(AtomId(3))]);
        let p = parse_smiles("F/C=C\\F").unwrap();
        assert_eq!(p.directions.len(), 2);
        assert!(p.directions[0].up && !p.directions[1].up);
    }

    #[test]
    fn hostile_input_is_an_error() {
        for bad in [
            "", "C(", "C)", "C1CC", "(C)", "C==C", "[C", "[Xx]", "C%1", "=C", "C=", "c1cccc1", "C$C", "*C", "[C@TH1H]", "CC>>CC", "[C+99]", "[999C]", "C1C1",
            "C(C(C(C",
        ] {
            assert!(parse_smiles(bad).is_err(), "{bad:?}");
        }
        let huge = "C".repeat(MAX_SMILES_LEN + 1);
        assert!(parse_smiles(&huge).is_err());
        let deep = format!("C{}", "(C".repeat(20_000));
        assert!(parse_smiles(&deep).is_err());
    }
}
