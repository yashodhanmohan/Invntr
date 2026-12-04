//! The object tree to a molecule and a scheme.
//!
//! Nodes become atoms; a nickname node (Ph, OMe, Boc) carries its own expansion as a fragment
//! with connection points, and that expansion is drawn where the label was. Labels the app cannot
//! model (R-groups, element lists, generic names) stay on the page as text, and their bonds are
//! left out. Arrows come either as arrow objects or, in older files, as lines with an arrow type;
//! newer files write both, and the line then names the arrow that replaces it.

use std::collections::HashMap;

use super::{ImportedDrawing, Kind, Obj, display, graphic, node};
use crate::{ArrowKind, Atom, AtomId, BondOrder, BondStereo, ChemError, Cip, Element, Graphic, MAX_TEXT, Point, atom_valence};

/// Bond length used when the file names none and draws no bonds.
const DEFAULT_BOND_POINTS: f64 = 14.4;
/// Deepest nickname inside nickname.
const MAX_NICKNAME_DEPTH: usize = 8;

pub(super) fn convert(root: &Obj) -> Result<ImportedDrawing, ChemError> {
    if root.kind != Kind::Document {
        return Err(ChemError::Parse("not a drawing from another editor".into()));
    }
    let scale = root.p.bond_length.filter(|v| *v > 0.1).or_else(|| median_bond(root)).unwrap_or(DEFAULT_BOND_POINTS);
    let mut c = Ctx { out: ImportedDrawing::default(), scale, hydrogens: Vec::new(), lost: Vec::new(), labels: Vec::new(), expansions: Vec::new() };
    c.out.title = root.p.name.as_deref().map(title).unwrap_or_default();
    c.walk(root)?;
    c.orient_expansions();
    c.fix_hydrogens();
    c.turn_backwards_wedges();
    c.wedge_labelled_centres();
    c.centre();
    Ok(c.out)
}

fn title(name: &str) -> String {
    let name = name.trim();
    match name.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() && ext.len() <= 6 && ext.chars().all(|c| c.is_ascii_alphanumeric()) => stem.to_string(),
        _ => name.to_string(),
    }
}

/// The median drawn bond, in points, for files that do not say.
fn median_bond(root: &Obj) -> Option<f64> {
    fn collect<'a>(o: &'a Obj, pos: &mut HashMap<u32, Point>, bonds: &mut Vec<&'a Obj>) {
        match o.kind {
            Kind::Node => {
                if let Some(p) = o.p.pos {
                    pos.insert(o.id, p);
                }
            }
            Kind::Bond => bonds.push(o),
            _ => {}
        }
        for ch in &o.children {
            collect(ch, pos, bonds);
        }
    }
    let mut pos = HashMap::new();
    let mut bonds = Vec::new();
    collect(root, &mut pos, &mut bonds);
    let mut lengths: Vec<f64> = bonds
        .iter()
        .filter_map(|b| {
            let (a, e) = (pos.get(&b.p.begin?)?, pos.get(&b.p.end?)?);
            let d = (a[0] - e[0]).hypot(a[1] - e[1]);
            (d > 0.1).then_some(d)
        })
        .collect();
    lengths.sort_by(f64::total_cmp);
    lengths.get(lengths.len() / 2).copied()
}

/// Whether every node of a nickname's expansion can be drawn as atoms (nested expansions too).
fn drawable(f: &Obj, depth: usize) -> bool {
    depth < MAX_NICKNAME_DEPTH
        && f.children.iter().filter(|c| c.kind == Kind::Node).all(|n| match n.p.node_type.unwrap_or(node::ELEMENT) {
            node::ELEMENT | node::CONNECTION_POINT => true,
            node::UNSPECIFIED => n.p.element.is_some(),
            node::NICKNAME | node::FRAGMENT => n.children.iter().find(|c| c.kind == Kind::Fragment).is_some_and(|i| drawable(i, depth + 1)),
            _ => false,
        })
}

/// Hydrogens written on a simple atom label: `C` 0, `NH` 1, `H2N` 2, `OH-` 1. `None` when the
/// label is anything else (a formula, a name).
fn label_hydrogens(label: &str, element: Element) -> Option<u16> {
    // A trailing charge: signs, and a magnitude before them unless it counts hydrogens (NH3+).
    let sign = |c: char| matches!(c, '+' | '-' | '\u{2212}');
    let unsigned = label.trim_end_matches(sign);
    let body = if unsigned.len() < label.len() {
        let digits = unsigned.trim_end_matches(|c: char| c.is_ascii_digit());
        if digits.ends_with('H') { unsigned } else { digits }
    } else {
        label
    };
    let count = |s: &str| -> Option<u16> {
        match s.strip_prefix('H') {
            Some("") => Some(1),
            Some(d) => d.parse().ok(),
            None if s.is_empty() => Some(0),
            None => None,
        }
    };
    let sym = element.symbol();
    if let Some(rest) = body.strip_prefix(sym) {
        return count(rest);
    }
    let rest = body.strip_suffix(sym)?;
    count(rest).filter(|h| *h > 0)
}

/// What a node of the file became.
#[derive(Clone, Debug)]
enum Target {
    Atom(AtomId),
    /// A nickname: its attachment atoms, in connection order.
    Expanded(Vec<AtomId>),
    Dropped,
}

struct Ctx {
    out: ImportedDrawing,
    scale: f64,
    /// Hydrogen counts the file states, checked once all bonds exist.
    hydrogens: Vec<(AtomId, u16)>,
    /// Atoms that lost a bond to a label left out; their stated hydrogens no longer fit.
    lost: Vec<AtomId>,
    /// Centres the file labels R or S.
    labels: Vec<(AtomId, Cip)>,
    /// Expanded nicknames: the atom on the label and the atoms the expansion added.
    expansions: Vec<(AtomId, Vec<AtomId>)>,
}

impl Ctx {
    fn warn(&mut self, w: &str) {
        if !self.out.warnings.iter().any(|x| x == w) {
            self.out.warnings.push(w.to_string());
        }
    }

    /// Points, y down, to bond lengths, y up.
    fn at(&self, p: Point) -> Point {
        [p[0] / self.scale, -p[1] / self.scale]
    }

    fn walk(&mut self, o: &Obj) -> Result<(), ChemError> {
        match o.kind {
            Kind::Fragment => {
                self.fragment(o, [0.0, 0.0], 0)?;
                for ch in o.children.iter().filter(|c| !matches!(c.kind, Kind::Node | Kind::Bond)) {
                    self.walk(ch)?;
                }
            }
            Kind::Text => self.text(o),
            Kind::Graphic => self.graphic(o),
            Kind::Arrow => self.arrow(o),
            Kind::Curve => self.warn("curves and curved arrows were left out"),
            Kind::Node | Kind::Bond => {}
            Kind::Document | Kind::Other => {
                for ch in &o.children {
                    self.walk(ch)?;
                }
            }
        }
        Ok(())
    }

    fn add_graphic(&mut self, g: Graphic) {
        if let Err(e) = self.out.scheme.add(g) {
            self.warn(&format!("a graphic was left out: {e}"));
        }
    }

    fn text(&mut self, o: &Obj) {
        let Some(raw) = o.p.text.as_deref() else { return };
        let text: String = raw.replace("\r\n", "\n").replace('\r', "\n").trim().chars().take(MAX_TEXT).collect();
        if text.is_empty() {
            return;
        }
        let Some(p) = o.p.bbox.map(|b| [(b[0] + b[2]) / 2.0, (b[1] + b[3]) / 2.0]).or(o.p.pos) else { return };
        let at = self.at(p);
        if text == "+" {
            self.add_graphic(Graphic::Plus { at });
        } else {
            self.add_graphic(Graphic::Text { at, text });
        }
    }

    fn graphic(&mut self, o: &Obj) {
        if o.p.superseded_by.is_some() {
            return;
        }
        match o.p.graphic_type {
            Some(graphic::SYMBOL) if o.p.symbol_type == Some(graphic::SYMBOL_PLUS) => {
                if let Some(b) = o.p.bbox {
                    let at = self.at([b[0], b[1]]);
                    self.add_graphic(Graphic::Plus { at });
                }
            }
            Some(graphic::LINE) => {
                let bits = o.p.arrow_type.unwrap_or(0);
                if bits == 0 {
                    return;
                }
                let Some(b) = o.p.bbox else { return };
                let kind = if bits & graphic::ARROW_RETRO != 0 {
                    ArrowKind::Retro
                } else if bits & graphic::ARROW_EQUILIBRIUM != 0 {
                    ArrowKind::Equilibrium
                } else {
                    ArrowKind::Forward
                };
                let (head, tail) = (self.at([b[0], b[1]]), self.at([b[2], b[3]]));
                self.add_graphic(Graphic::Arrow { tail, head, kind });
            }
            _ => self.warn("shapes, brackets and orbitals were left out"),
        }
    }

    fn arrow(&mut self, o: &Obj) {
        if o.p.angular_size.is_some_and(|a| a != 0) {
            self.warn("curved arrows were left out");
            return;
        }
        let (Some(mut head), Some(mut tail)) = (o.p.head, o.p.tail) else { return };
        let full = |s: Option<u16>| s.is_some_and(|s| s >= graphic::END_FULL);
        let half = |s: Option<u16>| s.is_some_and(|s| s > graphic::END_FULL);
        let (h, t) = (o.p.head_style, o.p.tail_style);
        if !full(h) && !full(t) {
            return;
        }
        if !full(h) {
            std::mem::swap(&mut head, &mut tail);
        }
        let kind = if o.p.head_shape == Some(graphic::SHAPE_ANGLE) {
            ArrowKind::Retro
        } else if half(h) && half(t) {
            ArrowKind::Equilibrium
        } else {
            ArrowKind::Forward
        };
        let (head, tail) = (self.at(head), self.at(tail));
        self.add_graphic(Graphic::Arrow { tail, head, kind });
    }

    /// The label drawn on a node.
    fn label(o: &Obj) -> Option<String> {
        o.children.iter().find(|c| c.kind == Kind::Text).and_then(|t| t.p.text.as_deref()).map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
    }

    /// Add a fragment's nodes and bonds, `offset` points from where the file put them.
    fn fragment(&mut self, f: &Obj, offset: Point, depth: usize) -> Result<HashMap<u32, Target>, ChemError> {
        let mut map: HashMap<u32, Target> = HashMap::new();
        for n in f.children.iter().filter(|c| c.kind == Kind::Node) {
            let t = self.node(n, offset, depth)?;
            map.insert(n.id, t);
        }
        let mut used: HashMap<u32, usize> = HashMap::new();
        for b in f.children.iter().filter(|c| c.kind == Kind::Bond) {
            let (Some(bi), Some(ei)) = (b.p.begin, b.p.end) else { continue };
            let a = self.end_atom(&map, f, bi, b.id, &mut used);
            let e = self.end_atom(&map, f, ei, b.id, &mut used);
            match (a, e) {
                (Some(a), Some(e)) => self.bond(b, a, e)?,
                (Some(x), None) | (None, Some(x)) => self.lost.push(x),
                (None, None) => {}
            }
        }
        Ok(map)
    }

    /// The atom a bond reaches at node `id`: for a nickname, the attachment for that bond.
    fn end_atom(&mut self, map: &HashMap<u32, Target>, f: &Obj, id: u32, bond: u32, used: &mut HashMap<u32, usize>) -> Option<AtomId> {
        match map.get(&id)? {
            Target::Atom(a) => Some(*a),
            Target::Dropped => None,
            Target::Expanded(att) => {
                let ordering = f.children.iter().find(|c| c.kind == Kind::Node && c.id == id).map(|n| &n.p.bond_ordering);
                let k = match ordering.and_then(|o| o.iter().position(|x| *x == bond)) {
                    Some(k) => k,
                    None => {
                        let k = used.entry(id).or_insert(0);
                        *k += 1;
                        *k - 1
                    }
                };
                att.get(k).or_else(|| att.first()).copied()
            }
        }
    }

    fn bond(&mut self, b: &Obj, a: AtomId, e: AtomId) -> Result<(), ChemError> {
        let bits = b.p.order.unwrap_or(1);
        if bits & 0x6000 != 0 && bits & 0x1 == 0 {
            self.warn("ionic and hydrogen bonds were left out");
            return Ok(());
        }
        let order = if bits & 0x1 != 0 || bits & 0x1000 != 0 {
            BondOrder::Single
        } else if bits & 0x2 != 0 {
            BondOrder::Double
        } else if bits & 0x4 != 0 {
            BondOrder::Triple
        } else if bits & 0x80 != 0 {
            BondOrder::Aromatic
        } else {
            self.warn("bonds of unusual order were drawn single");
            BondOrder::Single
        };
        if bits.count_ones() > 1 && bits & 0x1000 == 0 {
            self.warn("query bonds were drawn as their first order");
        }
        if a == e || self.out.molecule.bond_between(a, e).is_some() {
            return Ok(());
        }
        let id = match self.out.molecule.add_bond(a, e, order) {
            Ok(id) => id,
            Err(ChemError::TooLarge(n)) => return Err(ChemError::TooLarge(n)),
            Err(_) => return Ok(()),
        };
        let stereo = match b.p.display {
            Some(display::WEDGE_BEGIN) => Some((BondStereo::Wedge, a)),
            Some(display::WEDGE_END) => Some((BondStereo::Wedge, e)),
            Some(display::HASH_BEGIN) => Some((BondStereo::Hash, a)),
            Some(display::HASH_END) => Some((BondStereo::Hash, e)),
            Some(display::WAVY) if order == BondOrder::Double => {
                self.warn("wavy (either-way) double bonds were drawn as plain double bonds");
                None
            }
            _ => None,
        };
        if let Some((s, narrow)) = stereo
            && order == BondOrder::Single
        {
            let _ = self.out.molecule.set_bond_stereo(id, s, narrow);
        }
        Ok(())
    }

    fn node(&mut self, n: &Obj, offset: Point, depth: usize) -> Result<Target, ChemError> {
        let raw = n.p.pos.unwrap_or([0.0, 0.0]);
        let pos = [raw[0] + offset[0], raw[1] + offset[1]];
        let ty = n.p.node_type.unwrap_or(node::ELEMENT);
        match ty {
            node::CONNECTION_POINT => Ok(Target::Dropped),
            node::NICKNAME | node::FRAGMENT => {
                if let Some(inner) = n.children.iter().find(|c| c.kind == Kind::Fragment)
                    && depth < MAX_NICKNAME_DEPTH
                    && drawable(inner, depth)
                {
                    return self.expand(inner, pos, depth);
                }
                self.unknown(n, pos)
            }
            node::MULTI_ATTACHMENT | node::VARIABLE_ATTACHMENT => {
                self.warn("multi-centre and variable attachments were left out");
                Ok(Target::Dropped)
            }
            node::ELEMENT => self.atom(n, pos, n.p.element.unwrap_or(6)),
            node::UNSPECIFIED => match (n.p.element, Self::label(n).as_deref().and_then(Element::from_symbol)) {
                (Some(z), _) => self.atom(n, pos, z),
                (None, Some(el)) => self.atom(n, pos, el.number()),
                (None, None) => self.unknown(n, pos),
            },
            _ => self.unknown(n, pos),
        }
    }

    fn atom(&mut self, n: &Obj, pos: Point, z: u8) -> Result<Target, ChemError> {
        let Some(element) = Element::from_number(z) else {
            return self.unknown(n, pos);
        };
        let mut atom = Atom::new(element, self.at(pos));
        atom.charge = n.p.charge.map_or(0, |c| c.clamp(-15, 15) as i8);
        atom.isotope = n.p.isotope.filter(|v| *v > 0);
        let id = self.out.molecule.add_atom(atom)?;
        match n.p.cip {
            Some(2) => self.labels.push((id, Cip::R)),
            Some(3) => self.labels.push((id, Cip::S)),
            _ => {}
        }
        // The file's count holds unless it is marked stale; then a simple label (C, NH, H2N)
        // shows the hydrogens. An unlabelled carbon takes its hydrogens from valence.
        let label = Self::label(n);
        let labelled = z != 6 || label.is_some();
        let stated = n.p.num_h.filter(|_| labelled && !n.p.needs_clean);
        if let Some(h) = stated.or_else(|| label.as_deref().and_then(|l| label_hydrogens(l, element))) {
            self.hydrogens.push((id, h));
        }
        Ok(Target::Atom(id))
    }

    /// A label the app cannot draw as atoms: keep it as text.
    fn unknown(&mut self, n: &Obj, pos: Point) -> Result<Target, ChemError> {
        let label = Self::label(n).unwrap_or_else(|| "?".into());
        self.warn("labels that are not atoms (R-groups, lists, generic names) were kept as text, without their bonds");
        let at = self.at(pos);
        self.add_graphic(Graphic::Text { at, text: label.chars().take(MAX_TEXT).collect() });
        Ok(Target::Dropped)
    }

    /// A nickname's own fragment, moved so its first attachment atom sits on the label.
    fn expand(&mut self, inner: &Obj, at: Point, depth: usize) -> Result<Target, ChemError> {
        let mut points: Vec<&Obj> = inner.children.iter().filter(|c| c.kind == Kind::Node && c.p.node_type == Some(node::CONNECTION_POINT)).collect();
        points.sort_by_key(|c| c.p.connection_num.unwrap_or(u32::MAX));
        let neighbour = |cp: u32| -> Option<u32> {
            inner.children.iter().filter(|c| c.kind == Kind::Bond).find_map(|b| match (b.p.begin, b.p.end) {
                (Some(x), Some(y)) if x == cp => Some(y),
                (Some(x), Some(y)) if y == cp => Some(x),
                _ => None,
            })
        };
        let pos_of = |id: u32| inner.children.iter().find(|c| c.kind == Kind::Node && c.id == id).and_then(|c| c.p.pos);
        let first = points.first().and_then(|cp| neighbour(cp.id)).or_else(|| inner.children.iter().find(|c| c.kind == Kind::Node).map(|c| c.id));
        let offset = match first.and_then(pos_of) {
            Some(p) => [at[0] - p[0], at[1] - p[1]],
            None => [0.0, 0.0],
        };
        let before = self.out.molecule.atoms().map(|(id, _)| id).last();
        let map = self.fragment(inner, offset, depth + 1)?;
        let added: Vec<AtomId> = self.out.molecule.atoms().map(|(id, _)| id).filter(|id| before.is_none_or(|b| *id > b)).collect();
        let mut attach = Vec::new();
        for cp in &points {
            if let Some(Target::Atom(a)) = neighbour(cp.id).and_then(|id| map.get(&id)) {
                attach.push(*a);
            }
        }
        if attach.is_empty()
            && let Some(Target::Atom(a)) = first.and_then(|id| map.get(&id))
        {
            attach.push(*a);
        }
        if let Some(&anchor) = attach.first() {
            self.expansions.push((anchor, added.into_iter().filter(|a| *a != anchor).collect()));
        }
        Ok(if attach.is_empty() { Target::Dropped } else { Target::Expanded(attach) })
    }

    /// Expansions keep the shape the file drew but not its place: each is scaled to the page's
    /// bond length and turned about the atom on the label to point away from the drawing.
    fn orient_expansions(&mut self) {
        let m = &mut self.out.molecule;
        for (anchor, atoms) in std::mem::take(&mut self.expansions) {
            let Ok(p) = m.atom(anchor).map(|a| a.pos) else { continue };
            let inside: std::collections::BTreeSet<AtomId> = atoms.iter().copied().collect();
            // Turning would change what a wedge or a double bond at the label means.
            let touches = |b: &crate::Bond| inside.contains(&b.a) || inside.contains(&b.b) || b.a == anchor || b.b == anchor;
            let fixed = m.bonds().any(|(_, b)| touches(b) && (!b.stereo.is_none() || (b.order == BondOrder::Double && (b.a == anchor || b.b == anchor))));
            if fixed {
                continue;
            }
            let offset = |m: &crate::Molecule, a: AtomId| m.atom(a).map(|x| [x.pos[0] - p[0], x.pos[1] - p[1]]).ok();
            let mut lengths: Vec<f64> = m
                .bonds()
                .filter(|(_, b)| (inside.contains(&b.a) || b.a == anchor) && (inside.contains(&b.b) || b.b == anchor))
                .filter_map(|(_, b)| Some(crate::dist(m.atom(b.a).ok()?.pos, m.atom(b.b).ok()?.pos)))
                .collect();
            lengths.sort_by(f64::total_cmp);
            let k = lengths.get(lengths.len() / 2).filter(|l| **l > 1e-6).map_or(1.0, |l| 1.0 / l);
            let rest: Vec<Point> = atoms.iter().filter_map(|a| offset(m, *a)).map(|v| [v[0] * k, v[1] * k]).collect();
            let (mut existing, mut group_dirs) = (Vec::new(), Vec::new());
            for (_, n) in m.neighbors(anchor) {
                let Some(v) = offset(m, n) else { continue };
                if inside.contains(&n) { group_dirs.push([v[0] * k, v[1] * k]) } else { existing.push(v) }
            }
            let others: Vec<Point> = m.atoms().filter(|(id, _)| *id != anchor && !inside.contains(id)).map(|(_, a)| a.pos).collect();
            let turn = crate::groups::Turn::best(p, &existing, &group_dirs, &rest, &others, false);
            for (a, v) in atoms.iter().zip(rest) {
                if let Ok(atom) = m.atom_mut(*a) {
                    atom.pos = turn.apply(p, v);
                }
            }
        }
    }

    /// Keep a stated hydrogen count only where it differs from the usual one.
    fn fix_hydrogens(&mut self) {
        for (id, h) in std::mem::take(&mut self.hydrogens) {
            if self.lost.contains(&id) {
                continue;
            }
            let auto = atom_valence(&self.out.molecule, id).hydrogens;
            if u16::from(auto) != h
                && let Ok(a) = self.out.molecule.atom_mut(id)
            {
                a.hydrogens = Some(u8::try_from(h).unwrap_or(u8::MAX));
            }
        }
    }

    /// A wedge whose narrow end is on an atom that cannot be a centre (a methyl) and whose wide
    /// end is on one that can: seen from the wide end it is the opposite kind, narrow there.
    fn turn_backwards_wedges(&mut self) {
        let m = &mut self.out.molecule;
        let degree = |m: &crate::Molecule, a: AtomId| m.neighbors(a).len();
        let wedged: Vec<_> = m.bonds().filter(|(_, b)| !b.stereo.is_none()).map(|(id, b)| (id, b.a, b.b, b.stereo)).collect();
        for (id, narrow, wide, s) in wedged {
            let marked = m.bonds().any(|(other, b)| other != id && b.a == wide && !b.stereo.is_none());
            if degree(m, narrow) < 3 && degree(m, wide) >= 3 && !marked {
                let turned = if s == BondStereo::Wedge { BondStereo::Hash } else { BondStereo::Wedge };
                let _ = m.set_bond_stereo(id, turned, wide);
            }
        }
    }

    /// A centre labelled R or S with no wedge gets one: the first plain single bond whose wedge
    /// or hash gives the label.
    fn wedge_labelled_centres(&mut self) {
        let labels = std::mem::take(&mut self.labels);
        if labels.is_empty() {
            return;
        }
        let m = &mut self.out.molecule;
        for (c, want) in labels {
            let wedged = m.bonds().any(|(_, b)| b.a == c && !b.stereo.is_none());
            if wedged && crate::stereo::centre(m, c).is_some() {
                continue;
            }
            let bonds: Vec<_> = m.neighbors(c).into_iter().map(|(b, _)| b).collect();
            'bonds: for b in bonds {
                let plain = m.bond(b).is_ok_and(|x| x.order == BondOrder::Single && x.stereo == BondStereo::None);
                if !plain {
                    continue;
                }
                for s in [BondStereo::Wedge, BondStereo::Hash] {
                    if m.set_bond_stereo(b, s, c).is_err() {
                        continue 'bonds;
                    }
                    if crate::stereo::centre(m, c) == Some(want) {
                        break 'bonds;
                    }
                }
                let _ = m.set_bond_stereo(b, BondStereo::None, c);
            }
        }
    }

    /// Put the middle of the drawing at the origin.
    fn centre(&mut self) {
        let mut pts: Vec<Point> = self.out.molecule.atoms().map(|(_, a)| a.pos).collect();
        pts.extend(self.out.scheme.iter().flat_map(|(_, g)| g.extent()));
        if pts.is_empty() {
            return;
        }
        let (mut lo, mut hi) = (pts[0], pts[0]);
        for p in &pts {
            lo = [lo[0].min(p[0]), lo[1].min(p[1])];
            hi = [hi[0].max(p[0]), hi[1].max(p[1])];
        }
        let d = [-(lo[0] + hi[0]) / 2.0, -(lo[1] + hi[1]) / 2.0];
        self.out.molecule.translate(d);
        let ids: Vec<_> = self.out.scheme.iter().map(|(id, _)| id).collect();
        for id in ids {
            if let Ok(g) = self.out.scheme.get_mut(id) {
                g.translate(d);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::label_hydrogens;
    use crate::Element;

    #[test]
    fn hydrogens_on_labels() {
        let n = Element::N;
        assert_eq!(label_hydrogens("N", n), Some(0));
        assert_eq!(label_hydrogens("NH", n), Some(1));
        assert_eq!(label_hydrogens("H2N", n), Some(2));
        assert_eq!(label_hydrogens("NH3+", n), Some(3));
        assert_eq!(label_hydrogens("N+", n), Some(0));
        assert_eq!(label_hydrogens("NMe2", n), None);
        assert_eq!(label_hydrogens("C", Element::C), Some(0));
        assert_eq!(label_hydrogens("O2-", Element::O), Some(0));
        assert_eq!(label_hydrogens("OH\u{2212}", Element::O), Some(1));
        assert_eq!(label_hydrogens("Cl", Element::C), None);
    }
}
