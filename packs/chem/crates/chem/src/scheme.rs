//! Reaction schemes: arrows, plus signs and text on the page, and what they mean. Fragments
//! (connected pieces of the drawing) are sorted by where they sit along the arrow: before its
//! tail are reactants, over its shaft reagents, past its head products. Text over or under the
//! arrow is the conditions.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::{AtomId, ChemError, Composition, Element, Molecule, Point, dist, layout, parse_smiles, segment_distance, write_molfile, write_smiles};

/// Most graphics one scheme may hold.
pub const MAX_GRAPHICS: usize = 10_000;
/// Longest text on the page.
pub const MAX_TEXT: usize = 2_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct GraphicId(pub u32);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ArrowKind {
    /// →
    #[default]
    Forward,
    /// ⇌
    Equilibrium,
    /// ⇒ (retrosynthesis)
    Retro,
}

impl ArrowKind {
    pub fn parse(s: &str) -> Option<ArrowKind> {
        match s.to_ascii_lowercase().as_str() {
            "forward" | "->" | "reaction" => Some(ArrowKind::Forward),
            "equilibrium" | "<=>" => Some(ArrowKind::Equilibrium),
            "retro" | "retrosynthetic" | "=>" => Some(ArrowKind::Retro),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            ArrowKind::Forward => "forward",
            ArrowKind::Equilibrium => "equilibrium",
            ArrowKind::Retro => "retro",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum Graphic {
    Arrow {
        tail: Point,
        head: Point,
        kind: ArrowKind,
    },
    Plus {
        at: Point,
    },
    /// Centred on `at`.
    Text {
        at: Point,
        text: String,
    },
}

impl Graphic {
    fn finite(&self) -> bool {
        let ok = |p: &Point| p[0].is_finite() && p[1].is_finite() && p[0].abs() < 1e7 && p[1].abs() < 1e7;
        match self {
            Graphic::Arrow { tail, head, .. } => ok(tail) && ok(head),
            Graphic::Plus { at } | Graphic::Text { at, .. } => ok(at),
        }
    }

    pub fn translate(&mut self, d: Point) {
        let mv = |p: &mut Point| *p = [p[0] + d[0], p[1] + d[1]];
        match self {
            Graphic::Arrow { tail, head, .. } => {
                mv(tail);
                mv(head);
            }
            Graphic::Plus { at } | Graphic::Text { at, .. } => mv(at),
        }
    }

    /// Points that bound it (text uses an estimate of its width).
    pub fn extent(&self) -> Vec<Point> {
        match self {
            Graphic::Arrow { tail, head, .. } => vec![*tail, *head],
            Graphic::Plus { at } => vec![[at[0] - 0.25, at[1] - 0.25], [at[0] + 0.25, at[1] + 0.25]],
            Graphic::Text { at, text } => {
                let half = text.lines().map(|l| l.chars().count()).max().unwrap_or(1) as f64 * 0.21 / 2.0;
                let lines = text.lines().count().max(1) as f64;
                vec![[at[0] - half, at[1] - 0.3 * lines], [at[0] + half, at[1] + 0.3 * lines]]
            }
        }
    }

    /// Distance from `p` (0 inside a text's box).
    pub fn distance(&self, p: Point) -> f64 {
        match self {
            Graphic::Arrow { tail, head, .. } => segment_distance(p, *tail, *head),
            Graphic::Plus { at } => dist(p, *at),
            Graphic::Text { .. } => {
                let e = self.extent();
                let (lo, hi) = (e[0], e[1]);
                let dx = (lo[0] - p[0]).max(p[0] - hi[0]).max(0.0);
                let dy = (lo[1] - p[1]).max(p[1] - hi[1]).max(0.0);
                dx.hypot(dy)
            }
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "SchemeFile", into = "SchemeFile")]
pub struct Scheme {
    graphics: BTreeMap<GraphicId, Graphic>,
    next: u32,
}

#[derive(Serialize, Deserialize)]
struct SchemeFile {
    graphics: Vec<GraphicRecord>,
}

#[derive(Serialize, Deserialize)]
struct GraphicRecord {
    id: GraphicId,
    #[serde(flatten)]
    graphic: Graphic,
}

impl From<Scheme> for SchemeFile {
    fn from(s: Scheme) -> SchemeFile {
        SchemeFile { graphics: s.graphics.into_iter().map(|(id, graphic)| GraphicRecord { id, graphic }).collect() }
    }
}

impl TryFrom<SchemeFile> for Scheme {
    type Error = ChemError;

    fn try_from(f: SchemeFile) -> Result<Scheme, ChemError> {
        if f.graphics.len() > MAX_GRAPHICS {
            return Err(ChemError::TooLarge(MAX_GRAPHICS));
        }
        let mut s = Scheme::default();
        for r in f.graphics {
            if !r.graphic.finite() {
                return Err(ChemError::Invalid(format!("graphic {} has a position that is not a number", r.id.0)));
            }
            if let Graphic::Text { text, .. } = &r.graphic
                && text.chars().count() > MAX_TEXT
            {
                return Err(ChemError::Invalid(format!("text {} is too long", r.id.0)));
            }
            if s.graphics.insert(r.id, r.graphic).is_some() {
                return Err(ChemError::Invalid(format!("graphic id {} is used twice", r.id.0)));
            }
        }
        s.next = s.graphics.keys().next_back().map_or(0, |id| id.0.saturating_add(1));
        Ok(s)
    }
}

impl Scheme {
    pub fn is_empty(&self) -> bool {
        self.graphics.is_empty()
    }

    pub fn iter(&self) -> impl Iterator<Item = (GraphicId, &Graphic)> {
        self.graphics.iter().map(|(id, g)| (*id, g))
    }

    pub fn get(&self, id: GraphicId) -> Result<&Graphic, ChemError> {
        self.graphics.get(&id).ok_or_else(|| ChemError::Invalid(format!("no graphic {}", id.0)))
    }

    pub fn get_mut(&mut self, id: GraphicId) -> Result<&mut Graphic, ChemError> {
        self.graphics.get_mut(&id).ok_or_else(|| ChemError::Invalid(format!("no graphic {}", id.0)))
    }

    pub fn add(&mut self, g: Graphic) -> Result<GraphicId, ChemError> {
        if self.graphics.len() >= MAX_GRAPHICS {
            return Err(ChemError::TooLarge(MAX_GRAPHICS));
        }
        if !g.finite() {
            return Err(ChemError::Invalid("graphic position must be finite".into()));
        }
        if let Graphic::Text { text, .. } = &g
            && text.chars().count() > MAX_TEXT
        {
            return Err(ChemError::Invalid(format!("text longer than {MAX_TEXT} characters")));
        }
        if let Graphic::Arrow { tail, head, .. } = &g
            && dist(*tail, *head) < 0.2
        {
            return Err(ChemError::Invalid("an arrow needs some length".into()));
        }
        let id = GraphicId(self.next);
        self.next = self.next.checked_add(1).ok_or(ChemError::TooLarge(MAX_GRAPHICS))?;
        self.graphics.insert(id, g);
        Ok(id)
    }

    pub fn remove(&mut self, id: GraphicId) -> Result<Graphic, ChemError> {
        self.graphics.remove(&id).ok_or_else(|| ChemError::Invalid(format!("no graphic {}", id.0)))
    }

    /// The nearest graphic within `radius` of `p`.
    pub fn at(&self, p: Point, radius: f64) -> Option<GraphicId> {
        self.graphics.iter().map(|(id, g)| (*id, g.distance(p))).filter(|(_, d)| *d <= radius).min_by(|a, b| a.1.total_cmp(&b.1)).map(|(id, _)| id)
    }

    pub fn arrows(&self) -> impl Iterator<Item = (GraphicId, Point, Point, ArrowKind)> + '_ {
        self.graphics.iter().filter_map(|(id, g)| match g {
            Graphic::Arrow { tail, head, kind } => Some((*id, *tail, *head, *kind)),
            _ => None,
        })
    }
}

// ----------------------------------------------------------------------------------- Meaning

/// A reaction read off the page.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Reaction {
    pub arrow: Option<GraphicId>,
    pub reactants: Vec<Vec<AtomId>>,
    pub agents: Vec<Vec<AtomId>>,
    pub products: Vec<Vec<AtomId>>,
    /// Text over or under the arrow, top to bottom.
    pub conditions: Vec<String>,
}

/// Element balance between the two sides: positive counts are atoms the products have that the
/// reactants lack, negative the other way.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Balance {
    /// Weighted by the coefficients, which may be fractions.
    pub difference: BTreeMap<Element, f64>,
    pub charge: f64,
}

/// Counts closer to zero than this are zero (coefficients like 1.5 still sum exactly).
const BALANCE_EPS: f64 = 1e-6;

fn count(v: f64) -> String {
    let r = (v * 1000.0).round() / 1000.0;
    if r.fract() == 0.0 { format!("{r:.0}") } else { format!("{r}") }
}

impl Balance {
    pub fn balanced(&self) -> bool {
        self.difference.values().all(|v| v.abs() < BALANCE_EPS) && self.charge.abs() < BALANCE_EPS
    }

    /// For example "products have 2 H and 1 O fewer".
    pub fn describe(&self) -> String {
        if self.balanced() {
            return "balanced".into();
        }
        let part = |more: bool| -> Vec<String> {
            self.difference
                .iter()
                .filter(|(_, v)| if more { **v >= BALANCE_EPS } else { **v <= -BALANCE_EPS })
                .map(|(e, v)| format!("{} {}", count(v.abs()), e.symbol()))
                .collect()
        };
        let (more, fewer) = (part(true), part(false));
        let mut out = Vec::new();
        if !more.is_empty() {
            out.push(format!("products have {} more", more.join(", ")));
        }
        if !fewer.is_empty() {
            out.push(format!("products have {} fewer", fewer.join(", ")));
        }
        if self.charge.abs() >= BALANCE_EPS {
            let sign = if self.charge > 0.0 { "+" } else { "-" };
            out.push(format!("charge differs by {sign}{}", count(self.charge.abs())));
        }
        out.join("; ")
    }
}

fn centroid(m: &Molecule, part: &[AtomId]) -> Point {
    let pts: Vec<Point> = part.iter().filter_map(|a| m.atom(*a).ok()).map(|a| a.pos).collect();
    let n = pts.len().max(1) as f64;
    let s = pts.iter().fold([0.0, 0.0], |s, p| [s[0] + p[0], s[1] + p[1]]);
    [s[0] / n, s[1] / n]
}

/// Read the reaction: the arrow with the most molecules lined up along it (ties: the leftmost),
/// and the fragments around it. `None` without an arrow.
pub fn interpret(m: &Molecule, scheme: &Scheme) -> Option<Reaction> {
    let centres: Vec<Point> = m.components().iter().map(|p| centroid(m, p)).collect();
    let in_line = |tail: Point, head: Point| -> usize {
        let d = [head[0] - tail[0], head[1] - tail[1]];
        let l = d[0].hypot(d[1]).max(1e-9);
        // Perpendicular distance from the arrow's line.
        centres.iter().filter(|c| ((c[0] - tail[0]) * d[1] - (c[1] - tail[1]) * d[0]).abs() / l < 3.0).count()
    };
    let (id, tail, head, _) = scheme.arrows().max_by(|a, b| in_line(a.1, a.2).cmp(&in_line(b.1, b.2)).then(b.1[0].total_cmp(&a.1[0])))?;
    let d = [head[0] - tail[0], head[1] - tail[1]];
    let len2 = (d[0] * d[0] + d[1] * d[1]).max(1e-12);
    let along = |p: Point| ((p[0] - tail[0]) * d[0] + (p[1] - tail[1]) * d[1]) / len2;
    let mut r = Reaction { arrow: Some(id), ..Reaction::default() };
    let mut parts: Vec<(f64, Vec<AtomId>)> = m.components().into_iter().map(|p| (centroid(m, &p)[0], p)).collect();
    parts.sort_by(|a, b| a.0.total_cmp(&b.0));
    for (_, part) in parts {
        let t = along(centroid(m, &part));
        if t < 0.0 {
            r.reactants.push(part);
        } else if t > 1.0 {
            r.products.push(part);
        } else {
            r.agents.push(part);
        }
    }
    let mut texts: Vec<(f64, String)> = scheme
        .iter()
        .filter_map(|(_, g)| match g {
            Graphic::Text { at, text } => {
                let t = along(*at);
                ((0.0..=1.0).contains(&t) && segment_distance(*at, tail, head) < 2.0).then(|| (-at[1], text.clone()))
            }
            _ => None,
        })
        .collect();
    texts.sort_by(|a, b| a.0.total_cmp(&b.0));
    r.conditions = texts.into_iter().map(|t| t.1).collect();
    Some(r)
}

/// The balance with every compound counted once.
pub fn balance(m: &Molecule, r: &Reaction) -> Balance {
    balance_with(m, r, &[], &[])
}

/// The balance with stoichiometric coefficients: `reactants[i]` and `products[i]` multiply the
/// i-th reactant and product (missing, non-finite or non-positive ones count as 1).
pub fn balance_with(m: &Molecule, r: &Reaction, reactants: &[f64], products: &[f64]) -> Balance {
    let side = |parts: &[Vec<AtomId>], coefs: &[f64]| -> (BTreeMap<Element, f64>, f64) {
        let mut counts: BTreeMap<Element, f64> = BTreeMap::new();
        let mut charge = 0.0;
        for (i, part) in parts.iter().enumerate() {
            let k = coefs.get(i).copied().filter(|c| c.is_finite() && *c > 0.0).unwrap_or(1.0);
            let c = Composition::of(m, part);
            for (e, n) in c.counts {
                *counts.entry(e).or_insert(0.0) += k * n as f64;
            }
            charge += k * c.charge as f64;
        }
        (counts, charge)
    };
    let ((left, lq), (right, rq)) = (side(&r.reactants, reactants), side(&r.products, products));
    let elements: BTreeSet<Element> = left.keys().chain(right.keys()).copied().collect();
    let difference = elements.into_iter().map(|e| (e, right.get(&e).unwrap_or(&0.0) - left.get(&e).unwrap_or(&0.0))).collect();
    Balance { difference, charge: rq - lq }
}

/// `reactants>agents>products`, each side canonical SMILES joined by `.`.
pub fn reaction_smiles(m: &Molecule, r: &Reaction) -> String {
    let side = |parts: &[Vec<AtomId>]| parts.iter().map(|p| write_smiles(&m.subset(p))).collect::<Vec<_>>().join(".");
    format!("{}>{}>{}", side(&r.reactants), side(&r.agents), side(&r.products))
}

/// An MDL RXN (V2000) file: reactants then products, each as a MOL block. Agents are left out,
/// as the format has no place for them.
pub fn write_rxn(m: &Molecule, r: &Reaction, name: &str) -> Result<String, ChemError> {
    let mut out = format!(
        "$RXN\n{}\n  PotionCraft\n\n{:>3}{:>3}\n",
        name.chars().filter(|c| !c.is_control()).take(80).collect::<String>(),
        r.reactants.len(),
        r.products.len()
    );
    for part in r.reactants.iter().chain(r.products.iter()) {
        out.push_str("$MOL\n");
        out.push_str(&write_molfile(&m.subset(part), "")?);
    }
    Ok(out)
}

/// Lay out reaction SMILES (`A.B>C>D`) as a scheme: reactants, an arrow with the agents over it,
/// products. Returns the molecule and the scheme, starting at x = 0.
pub fn read_reaction_smiles(text: &str) -> Result<(Molecule, Scheme), ChemError> {
    let core = text.split_whitespace().next().unwrap_or("");
    let sides: Vec<&str> = core.split('>').collect();
    let [reactants, agents, products] = sides.as_slice() else {
        return Err(ChemError::Parse("reaction SMILES has three parts: reactants>agents>products".into()));
    };
    let mut m = Molecule::new();
    let mut scheme = Scheme::default();
    let mut x = 0.0f64;
    let place = |m: &mut Molecule, smiles: &str, x: &mut f64, y: f64, scheme: &mut Scheme, plus: bool| -> Result<(), ChemError> {
        let mut first = true;
        for piece in smiles.split('.').filter(|p| !p.is_empty()) {
            if !first && plus {
                scheme.add(Graphic::Plus { at: [*x, y] })?;
            }
            first = false;
            let parsed = parse_smiles(piece)?;
            let mut part = parsed.molecule.clone();
            layout(&mut part);
            crate::stereo::apply_smiles_stereo(&mut part, &parsed)?;
            if let Some((lo, hi)) = part.bounds() {
                // Atom positions do not include their labels: leave room for a label each side.
                part.translate([*x + 1.0 - lo[0], y - (lo[1] + hi[1]) / 2.0]);
                *x += hi[0] - lo[0] + 2.0;
            }
            m.merge(&part)?;
        }
        Ok(())
    };
    place(&mut m, reactants, &mut x, 0.0, &mut scheme, true)?;
    // The arrow is long enough for the agents drawn over it.
    let mut agents_mol = Molecule::new();
    let mut ax = 0.0;
    place(&mut agents_mol, agents, &mut ax, 0.0, &mut Scheme::default(), false)?;
    let arrow_len = (ax + 0.8).max(3.0);
    let tail = [x + 0.4, 0.0];
    let head = [x + 0.4 + arrow_len, 0.0];
    if let Some((lo, hi)) = agents_mol.bounds() {
        let w = hi[0] - lo[0];
        agents_mol.translate([tail[0] + (arrow_len - w) / 2.0 - lo[0], 0.7 - lo[1]]);
        m.merge(&agents_mol)?;
    }
    scheme.add(Graphic::Arrow { tail, head, kind: ArrowKind::Forward })?;
    x = head[0] + 0.4;
    place(&mut m, products, &mut x, 0.0, &mut scheme, true)?;
    Ok((m, scheme))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn esterification_reads_back_and_is_balanced_except_water() {
        let (m, scheme) = read_reaction_smiles("CC(=O)O.OCC>[H+]>CC(=O)OCC").unwrap();
        let r = interpret(&m, &scheme).unwrap();
        assert_eq!((r.reactants.len(), r.agents.len(), r.products.len()), (2, 1, 1));
        assert_eq!(reaction_smiles(&m, &r), "CC(=O)O.CCO>[H+]>CCOC(C)=O");
        let b = balance(&m, &r);
        assert!(!b.balanced());
        assert_eq!(b.describe(), "products have 2 H, 1 O fewer");
        // With water on the right it balances.
        let (m, scheme) = read_reaction_smiles("CC(=O)O.OCC>>CC(=O)OCC.O").unwrap();
        let r = interpret(&m, &scheme).unwrap();
        assert!(balance(&m, &r).balanced());
        let rxn = write_rxn(&m, &r, "esterification").unwrap();
        assert!(rxn.starts_with("$RXN"));
        assert_eq!(rxn.matches("$MOL").count(), 4);
    }

    #[test]
    fn conditions_are_the_text_over_the_arrow() {
        let mut m = Molecule::new();
        m.merge(&crate::read_smiles("CCO").unwrap()).unwrap();
        let mut s = Scheme::default();
        s.add(Graphic::Arrow { tail: [3.0, 0.0], head: [6.0, 0.0], kind: ArrowKind::Forward }).unwrap();
        s.add(Graphic::Text { at: [4.5, -0.5], text: "reflux, 2 h".into() }).unwrap();
        s.add(Graphic::Text { at: [4.5, 0.5], text: "H2SO4".into() }).unwrap();
        s.add(Graphic::Text { at: [20.0, 0.5], text: "elsewhere".into() }).unwrap();
        // A stray arrow elsewhere on the page is not the reaction arrow.
        s.add(Graphic::Arrow { tail: [-10.0, -8.0], head: [-7.0, -8.0], kind: ArrowKind::Forward }).unwrap();
        let r = interpret(&m, &s).unwrap();
        assert_eq!(r.conditions, vec!["H2SO4".to_string(), "reflux, 2 h".to_string()]);
        assert_eq!(r.reactants.len(), 1);
    }

    #[test]
    fn hostile_schemes_are_errors() {
        let mut s = Scheme::default();
        assert!(s.add(Graphic::Arrow { tail: [0.0, 0.0], head: [0.0, 0.0], kind: ArrowKind::Forward }).is_err());
        assert!(s.add(Graphic::Plus { at: [f64::NAN, 0.0] }).is_err());
        assert!(s.add(Graphic::Text { at: [0.0, 0.0], text: "x".repeat(MAX_TEXT + 1) }).is_err());
        assert!(read_reaction_smiles("CCO").is_err());
        assert!(read_reaction_smiles("C>C>C>C").is_err());
        assert!(serde_json::from_str::<Scheme>(r#"{"graphics":[{"id":0,"type":"plus","at":[0,0]},{"id":0,"type":"plus","at":[1,1]}]}"#).is_err());
    }
}
