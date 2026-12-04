//! A small SMARTS subset: enough for atom-typing tables (logP and molar refractivity) and simple
//! substructure questions. Patterns are trees anchored at their first atom.
//!
//! Supported: bracket atoms with `#n`, element symbols (upper case aliphatic, lower case
//! aromatic), `*`, `A`, `a`, `H<n>` (total hydrogens), `X<n>` (total connections), `D<n>`
//! (connections), `R` / `!R` (in a ring), charges (`+`, `-`, `+2`, `-0`), and the operators `!`,
//! implicit and `&`, `,` and `;` with SMARTS precedence; bare organic-subset atoms; bonds `-`, `=`,
//! `#`, `:`, `~` and the default (single or aromatic); branches. Ring closures and recursive
//! SMARTS are refused with an error, not misread.
//!
//! Matching runs on a [`MatchGraph`]: the molecule with every hydrogen as its own node, aromatic
//! atoms and bonds from [`crate::perceive_aromaticity`], so `X` and `D` both count hydrogens, the
//! way typing tables expect.

use std::collections::BTreeSet;

use crate::{AtomId, BondOrder, ChemError, Element, Molecule, atom_valence, perceive_aromaticity};

/// Longest pattern accepted.
const MAX_PATTERN_LEN: usize = 500;

#[derive(Clone, Debug, PartialEq)]
enum Prim {
    Any,
    Aliphatic,
    Aromatic,
    Number(u8),
    Element { number: u8, aromatic: bool },
    Hydrogens(u8),
    Connections(u8),
    Degree(u8),
    InRing,
    Charge(i8),
}

#[derive(Clone, Debug, PartialEq)]
enum Expr {
    Prim(Prim),
    Not(Box<Expr>),
    And(Vec<Expr>),
    Or(Vec<Expr>),
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum BondKind {
    Default,
    Single,
    Double,
    Triple,
    Aromatic,
    Any,
}

/// A parsed pattern: atom 0 is the anchor; every later atom hangs off an earlier one.
#[derive(Clone, Debug, PartialEq)]
pub struct Pattern {
    atoms: Vec<Expr>,
    /// For atom i ≥ 1: its parent atom and the bond to it.
    parents: Vec<(usize, BondKind)>,
}

/// A molecule ready for matching: all hydrogens are nodes.
#[derive(Clone, Debug)]
pub struct MatchGraph {
    pub nodes: Vec<Node>,
    /// Neighbours of each node with the bond kind.
    adj: Vec<Vec<(usize, Bond)>>,
    /// Node index of each molecule atom.
    pub index: std::collections::BTreeMap<AtomId, usize>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Node {
    pub element: Element,
    pub aromatic: bool,
    pub charge: i8,
    pub in_ring: bool,
    /// The molecule atom, or `None` for a hydrogen that was only counted.
    pub atom: Option<AtomId>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Bond {
    Single,
    Double,
    Triple,
    Aromatic,
}

impl MatchGraph {
    pub fn new(m: &Molecule) -> MatchGraph {
        let arom = perceive_aromaticity(m);
        let ring_atoms: BTreeSet<AtomId> = crate::rings(m).into_iter().flatten().collect();
        let mut g = MatchGraph { nodes: Vec::new(), adj: Vec::new(), index: Default::default() };
        for (id, a) in m.atoms() {
            g.index.insert(id, g.nodes.len());
            g.nodes.push(Node { element: a.element, aromatic: arom.atoms.contains(&id), charge: a.charge, in_ring: ring_atoms.contains(&id), atom: Some(id) });
            g.adj.push(Vec::new());
        }
        for (bid, b) in m.bonds() {
            let (Some(&x), Some(&y)) = (g.index.get(&b.a), g.index.get(&b.b)) else { continue };
            let kind = if arom.bonds.contains(&bid) || b.order == BondOrder::Aromatic {
                Bond::Aromatic
            } else {
                match b.order {
                    BondOrder::Double => Bond::Double,
                    BondOrder::Triple => Bond::Triple,
                    _ => Bond::Single,
                }
            };
            if let Some(v) = g.adj.get_mut(x) {
                v.push((y, kind));
            }
            if let Some(v) = g.adj.get_mut(y) {
                v.push((x, kind));
            }
        }
        // Counted hydrogens become nodes too.
        for (id, _) in m.atoms() {
            let Some(&x) = g.index.get(&id) else { continue };
            for _ in 0..atom_valence(m, id).hydrogens {
                let h = g.nodes.len();
                g.nodes.push(Node { element: Element::H, aromatic: false, charge: 0, in_ring: false, atom: None });
                g.adj.push(vec![(x, Bond::Single)]);
                if let Some(v) = g.adj.get_mut(x) {
                    v.push((h, Bond::Single));
                }
            }
        }
        g
    }

    pub fn neighbors(&self, n: usize) -> &[(usize, Bond)] {
        self.adj.get(n).map(Vec::as_slice).unwrap_or_default()
    }

    pub fn hydrogens(&self, n: usize) -> usize {
        self.neighbors(n).iter().filter(|(x, _)| self.nodes.get(*x).is_some_and(|a| a.element == Element::H)).count()
    }

    fn atom_matches(&self, n: usize, e: &Expr) -> bool {
        let Some(node) = self.nodes.get(n) else { return false };
        match e {
            Expr::Not(x) => !self.atom_matches(n, x),
            Expr::And(xs) => xs.iter().all(|x| self.atom_matches(n, x)),
            Expr::Or(xs) => xs.iter().any(|x| self.atom_matches(n, x)),
            Expr::Prim(p) => match p {
                Prim::Any => true,
                Prim::Aliphatic => !node.aromatic,
                Prim::Aromatic => node.aromatic,
                Prim::Number(z) => node.element.number() == *z,
                Prim::Element { number, aromatic } => node.element.number() == *number && node.aromatic == *aromatic,
                Prim::Hydrogens(h) => self.hydrogens(n) == usize::from(*h),
                Prim::Connections(x) | Prim::Degree(x) => self.neighbors(n).len() == usize::from(*x),
                Prim::InRing => node.in_ring,
                Prim::Charge(c) => node.charge == *c,
            },
        }
    }

    /// Whether `p` matches with its first atom on node `n`.
    pub fn matches_at(&self, p: &Pattern, n: usize) -> bool {
        let Some(first) = p.atoms.first() else { return false };
        if !self.atom_matches(n, first) {
            return false;
        }
        let mut map = vec![usize::MAX; p.atoms.len()];
        if let Some(m) = map.first_mut() {
            *m = n;
        }
        self.extend(p, &mut map, 1)
    }

    fn extend(&self, p: &Pattern, map: &mut Vec<usize>, i: usize) -> bool {
        if i >= p.atoms.len() {
            return true;
        }
        let (Some(&(parent, bond)), Some(expr)) = (p.parents.get(i - 1), p.atoms.get(i)) else { return false };
        let Some(&from) = map.get(parent) else { return false };
        for &(to, kind) in self.neighbors(from) {
            if map.contains(&to) || !bond_matches(bond, kind) || !self.atom_matches(to, expr) {
                continue;
            }
            if let Some(slot) = map.get_mut(i) {
                *slot = to;
            }
            if self.extend(p, map, i + 1) {
                return true;
            }
        }
        if let Some(slot) = map.get_mut(i) {
            *slot = usize::MAX;
        }
        false
    }

    /// Molecule atoms where `p` matches with its first atom there.
    pub fn find(&self, p: &Pattern) -> Vec<AtomId> {
        self.nodes.iter().enumerate().filter(|(i, _)| self.matches_at(p, *i)).filter_map(|(_, n)| n.atom).collect()
    }
}

fn bond_matches(want: BondKind, have: Bond) -> bool {
    match want {
        BondKind::Default => matches!(have, Bond::Single | Bond::Aromatic),
        BondKind::Single => have == Bond::Single,
        BondKind::Double => have == Bond::Double,
        BondKind::Triple => have == Bond::Triple,
        BondKind::Aromatic => have == Bond::Aromatic,
        BondKind::Any => true,
    }
}

fn err(msg: impl Into<String>) -> ChemError {
    ChemError::Parse(format!("SMARTS: {}", msg.into()))
}

struct Parser<'a> {
    s: &'a [u8],
    i: usize,
}

impl Parser<'_> {
    fn peek(&self) -> Option<u8> {
        self.s.get(self.i).copied()
    }

    fn number(&mut self) -> Option<u32> {
        let start = self.i;
        while self.peek().is_some_and(|c| c.is_ascii_digit()) {
            self.i += 1;
        }
        std::str::from_utf8(self.s.get(start..self.i)?).ok()?.parse().ok()
    }

    fn small(&mut self, what: &str) -> Result<Option<u8>, ChemError> {
        match self.number() {
            None => Ok(None),
            Some(n) => u8::try_from(n).map(Some).map_err(|_| err(format!("{what} {n} is too large"))),
        }
    }

    /// Element symbol at the cursor: two letters when they make one, else one.
    fn element(&mut self) -> Option<(u8, bool)> {
        let c = self.peek()?;
        if c.is_ascii_uppercase() {
            if let Some(d) = self.s.get(self.i + 1).copied().filter(u8::is_ascii_lowercase) {
                let two = [c, d];
                if let Some(e) = std::str::from_utf8(&two).ok().and_then(Element::from_symbol) {
                    self.i += 2;
                    return Some((e.number(), false));
                }
            }
            let e = Element::from_symbol(std::str::from_utf8(&[c]).ok()?)?;
            self.i += 1;
            return Some((e.number(), false));
        }
        let aromatic = match c {
            b'c' => 6,
            b'n' => 7,
            b'o' => 8,
            b's' => 16,
            b'p' => 15,
            _ => return None,
        };
        self.i += 1;
        Some((aromatic, true))
    }

    /// One primitive inside brackets. `first` says whether it opens the bracket (so `H` there is
    /// a hydrogen atom, not a count).
    fn primitive(&mut self, first: bool) -> Result<Prim, ChemError> {
        let c = self.peek().ok_or_else(|| err("unexpected end"))?;
        match c {
            b'*' => {
                self.i += 1;
                Ok(Prim::Any)
            }
            b'#' => {
                self.i += 1;
                let n = self.small("atomic number")?.ok_or_else(|| err("`#` needs a number"))?;
                Ok(Prim::Number(n))
            }
            b'A' if self.s.get(self.i + 1).is_none_or(|d| !d.is_ascii_lowercase()) => {
                self.i += 1;
                Ok(Prim::Aliphatic)
            }
            b'a' => {
                self.i += 1;
                Ok(Prim::Aromatic)
            }
            b'H' if !first => {
                self.i += 1;
                Ok(Prim::Hydrogens(self.small("hydrogen count")?.unwrap_or(1)))
            }
            b'X' => {
                self.i += 1;
                Ok(Prim::Connections(self.small("connection count")?.unwrap_or(1)))
            }
            b'D' => {
                self.i += 1;
                Ok(Prim::Degree(self.small("degree")?.unwrap_or(1)))
            }
            b'R' => {
                self.i += 1;
                if self.number().is_some() {
                    return Err(err("ring counts (R<n>) are not supported"));
                }
                Ok(Prim::InRing)
            }
            b'+' | b'-' => {
                self.i += 1;
                let sign: i8 = if c == b'+' { 1 } else { -1 };
                let n = i8::try_from(self.small("charge")?.unwrap_or(1)).map_err(|_| err("charge too large"))?;
                Ok(Prim::Charge(sign * n))
            }
            b'$' => Err(err("recursive SMARTS are not supported")),
            b'@' => Err(err("chirality is not supported")),
            _ => {
                let (number, aromatic) = self.element().ok_or_else(|| err(format!("unknown atom primitive at {}", self.i)))?;
                Ok(Prim::Element { number, aromatic })
            }
        }
    }

    // Precedence, lowest first: `;`, `,`, `&` (and implicit), `!`.
    fn low_and(&mut self, first: bool) -> Result<Expr, ChemError> {
        let mut parts = vec![self.or(first)?];
        while self.peek() == Some(b';') {
            self.i += 1;
            parts.push(self.or(false)?);
        }
        Ok(if parts.len() == 1 { parts.remove(0) } else { Expr::And(parts) })
    }

    fn or(&mut self, first: bool) -> Result<Expr, ChemError> {
        let mut parts = vec![self.and(first)?];
        while self.peek() == Some(b',') {
            self.i += 1;
            parts.push(self.and(false)?);
        }
        Ok(if parts.len() == 1 { parts.remove(0) } else { Expr::Or(parts) })
    }

    fn and(&mut self, first: bool) -> Result<Expr, ChemError> {
        let mut parts = vec![self.not(first)?];
        loop {
            match self.peek() {
                Some(b'&') => {
                    self.i += 1;
                    parts.push(self.not(false)?);
                }
                Some(b']' | b';' | b',') | None => break,
                Some(_) => parts.push(self.not(false)?),
            }
        }
        Ok(if parts.len() == 1 { parts.remove(0) } else { Expr::And(parts) })
    }

    fn not(&mut self, first: bool) -> Result<Expr, ChemError> {
        if self.peek() == Some(b'!') {
            self.i += 1;
            return Ok(Expr::Not(Box::new(self.not(false)?)));
        }
        Ok(Expr::Prim(self.primitive(first)?))
    }

    fn atom(&mut self) -> Result<Expr, ChemError> {
        match self.peek() {
            Some(b'[') => {
                self.i += 1;
                let e = self.low_and(true)?;
                if self.peek() != Some(b']') {
                    return Err(err(format!("expected `]` at {}", self.i)));
                }
                self.i += 1;
                Ok(e)
            }
            Some(b'*') => {
                self.i += 1;
                Ok(Expr::Prim(Prim::Any))
            }
            Some(b'A') => {
                self.i += 1;
                Ok(Expr::Prim(Prim::Aliphatic))
            }
            Some(b'a') => {
                self.i += 1;
                Ok(Expr::Prim(Prim::Aromatic))
            }
            Some(_) => {
                let start = self.i;
                let (number, aromatic) = self.element().ok_or_else(|| err(format!("unknown atom at {start}")))?;
                let organic = matches!(number, 5 | 6 | 7 | 8 | 9 | 15 | 16 | 17 | 35 | 53);
                if !organic {
                    return Err(err(format!("`{}` needs brackets", String::from_utf8_lossy(self.s.get(start..self.i).unwrap_or_default()))));
                }
                Ok(Expr::Prim(Prim::Element { number, aromatic }))
            }
            None => Err(err("expected an atom")),
        }
    }

    fn bond(&mut self) -> BondKind {
        let k = match self.peek() {
            Some(b'-') => BondKind::Single,
            Some(b'=') => BondKind::Double,
            Some(b'#') => BondKind::Triple,
            Some(b':') => BondKind::Aromatic,
            Some(b'~') => BondKind::Any,
            _ => return BondKind::Default,
        };
        self.i += 1;
        k
    }
}

impl Pattern {
    pub fn parse(text: &str) -> Result<Pattern, ChemError> {
        if text.len() > MAX_PATTERN_LEN {
            return Err(err("pattern too long"));
        }
        let mut p = Parser { s: text.trim().as_bytes(), i: 0 };
        let mut atoms = vec![p.atom()?];
        let mut parents = Vec::new();
        let mut stack: Vec<usize> = Vec::new();
        let mut current = 0usize;
        while let Some(c) = p.peek() {
            match c {
                b'(' => {
                    p.i += 1;
                    stack.push(current);
                }
                b')' => {
                    p.i += 1;
                    current = stack.pop().ok_or_else(|| err("unbalanced `)`"))?;
                }
                b'0'..=b'9' | b'%' => return Err(err("ring closures are not supported")),
                b'.' => return Err(err("disconnected patterns are not supported")),
                _ => {
                    let bond = p.bond();
                    let a = p.atom()?;
                    parents.push((current, bond));
                    atoms.push(a);
                    current = atoms.len() - 1;
                }
            }
        }
        if !stack.is_empty() {
            return Err(err("unbalanced `(`"));
        }
        Ok(Pattern { atoms, parents })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::read_smiles;

    fn hits(smiles: &str, pattern: &str) -> usize {
        let m = read_smiles(smiles).unwrap();
        MatchGraph::new(&m).find(&Pattern::parse(pattern).unwrap()).len()
    }

    #[test]
    fn primitives_and_operators() {
        assert_eq!(hits("CCO", "[CH3]"), 1);
        assert_eq!(hits("CCO", "[CH2X4]"), 1);
        assert_eq!(hits("CCO", "[OH]"), 1);
        assert_eq!(hits("CCO", "[CH3]C"), 1);
        assert_eq!(hits("CCO", "[CH2]O"), 1);
        assert_eq!(hits("c1ccccc1C", "[cH]"), 5);
        assert_eq!(hits("c1ccccc1C", "[CH3]c"), 1);
        assert_eq!(hits("c1ccccc1C", "[c](:a)(:a)-C"), 1);
        assert_eq!(hits("c1ccccc1C", "C"), 1); // aliphatic only
        assert_eq!(hits("c1ccccc1C", "[#6]"), 7);
        assert_eq!(hits("CC(=O)O", "[O]=C"), 1);
        assert_eq!(hits("CC(=O)[O-]", "[OX1;-,-2][!#1;!N;!S]"), 1);
        assert_eq!(hits("C[N+](C)(C)C", "[NH0;+,+2,+3]([A;!#1])([A;!#1])([A;!#1])[A;!#1]"), 1);
        assert_eq!(hits("CC#N", "[N+0]#[A;!#1]"), 1);
        assert_eq!(hits("ClCCBr", "[Cl,Br]"), 2);
        assert_eq!(hits("CCO", "[!#1;!#6]"), 1);
        // hydrogens are nodes: [#1] finds all six H of ethanol
        assert_eq!(MatchGraph::new(&read_smiles("CCO").unwrap()).nodes.iter().filter(|n| n.element == Element::H).count(), 6);
        assert_eq!(hits("C1CC1", "[CR]"), 3);
        assert_eq!(hits("CCC", "[C;!R]"), 3);
    }

    #[test]
    fn refuses_what_it_does_not_understand() {
        for bad in ["", "[CH4", "C1CC1", "[$(CO)]", "C.C", "[Zz]", "Na", "C)", "(C", "[#999]", "[C@H]", &"C".repeat(600)] {
            assert!(Pattern::parse(bad).is_err(), "{bad}");
        }
    }
}
