//! Structure depiction: turns a molecule into lines and atom labels in drawing units, following
//! the usual conventions of published structure diagrams (carbon unlabelled, heteroatoms with
//! their hydrogens, ring double bonds drawn inside the ring, terminal double bonds centred). The
//! canvas and every export draw from the same [`Drawing`], so they cannot disagree.
#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

mod svg;

pub use svg::to_svg;

use bench_chem::{
    ArrowKind, AtomId, BondId, BondOrder, BondStereo, Element, Graphic, GraphicId, Molecule, Point, Scheme, atom_valence, perceive_stereo, smallest_ring,
};
use serde::Serialize;

/// Proportions, in bond lengths.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Style {
    /// Gap between the lines of a double bond.
    pub bond_spacing: f64,
    /// How much shorter the inner line of a ring double bond is, at each end.
    pub inner_trim: f64,
    /// Label font size (cap height ≈ 0.7 of this).
    pub font_size: f64,
    /// Gap left between a bond's end and a label's symbol, as a fraction of this value × 0.3.
    pub label_clearance: f64,
    pub line_width: f64,
    /// Half the width of a wedge's wide end.
    pub wedge_width: f64,
    /// Draw (R)/(S) at stereocentres and (E)/(Z) at double bonds.
    pub stereo_labels: bool,
}

impl Default for Style {
    fn default() -> Self {
        // Close to the common journal standard: 0.6 pt lines and 10 pt labels on 14.4 pt bonds.
        Style { bond_spacing: 0.18, inner_trim: 0.12, font_size: 0.7, label_clearance: 0.3, line_width: 0.042, wedge_width: 0.1, stereo_labels: false }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Script {
    Normal,
    Sub,
    Super,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Run {
    pub text: String,
    pub script: Script,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Label {
    pub atom: AtomId,
    /// The atom centre.
    pub at: Point,
    /// Left to right. Renderers lay the runs out with their own font, then shift the whole label
    /// so the centre of run `anchor` (the element symbol) sits on `at`.
    pub runs: Vec<Run>,
    pub anchor: usize,
    /// Drawn in the warning colour: the atom has more bonds than its valence allows.
    pub warning: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Stroke {
    Solid,
    Dashed,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Line {
    pub bond: BondId,
    pub a: Point,
    pub b: Point,
    pub stroke: Stroke,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Drawing {
    pub lines: Vec<Line>,
    pub labels: Vec<Label>,
    pub wedges: Vec<Wedge>,
    /// Small italic notes (stereo labels) centred on a point.
    pub notes: Vec<Note>,
    /// Reaction-scheme graphics: arrow shafts and plus signs as strokes, heads as filled
    /// triangles, text centred on a point.
    pub strokes: Vec<SchemeStroke>,
    pub heads: Vec<SchemeHead>,
    pub texts: Vec<SchemeText>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct SchemeStroke {
    pub graphic: GraphicId,
    pub a: Point,
    pub b: Point,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct SchemeHead {
    pub graphic: GraphicId,
    pub points: [Point; 3],
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct SchemeText {
    pub graphic: GraphicId,
    pub at: Point,
    pub text: String,
}

/// Arrows, plus signs and text of a reaction scheme.
pub fn depict_scheme(scheme: &Scheme, d: &mut Drawing) {
    const HEAD_LEN: f64 = 0.32;
    const HEAD_HALF: f64 = 0.12;
    for (id, g) in scheme.iter() {
        match g {
            Graphic::Arrow { tail, head, kind } => {
                let v = sub(*head, *tail);
                let l = len(v).max(1e-9);
                let u = mul(v, 1.0 / l);
                let n = [-u[1], u[0]];
                let stroke = |a: Point, b: Point| SchemeStroke { graphic: id, a, b };
                match kind {
                    ArrowKind::Forward => {
                        let base = sub(*head, mul(u, HEAD_LEN));
                        d.strokes.push(stroke(*tail, base));
                        d.heads.push(SchemeHead { graphic: id, points: [*head, add(base, mul(n, HEAD_HALF)), add(base, mul(n, -HEAD_HALF))] });
                    }
                    ArrowKind::Equilibrium => {
                        // Two half-arrows, one each way, with barbs on the outside.
                        let off = 0.08;
                        let (t1, h1) = (add(*tail, mul(n, off)), add(*head, mul(n, off)));
                        let (t2, h2) = (add(*head, mul(n, -off)), add(*tail, mul(n, -off)));
                        d.strokes.push(stroke(t1, h1));
                        d.strokes.push(stroke(h1, add(sub(h1, mul(u, HEAD_LEN)), mul(n, HEAD_HALF * 1.4))));
                        d.strokes.push(stroke(t2, h2));
                        d.strokes.push(stroke(h2, add(add(h2, mul(u, HEAD_LEN)), mul(n, -HEAD_HALF * 1.4))));
                    }
                    ArrowKind::Retro => {
                        // An open double-shafted arrow.
                        let off = 0.07;
                        let tip = *head;
                        let base = sub(tip, mul(u, HEAD_LEN));
                        for k in [off, -off] {
                            d.strokes.push(stroke(add(*tail, mul(n, k)), add(base, mul(n, k))));
                        }
                        d.strokes.push(stroke(tip, add(base, mul(n, HEAD_HALF * 1.6))));
                        d.strokes.push(stroke(tip, add(base, mul(n, -HEAD_HALF * 1.6))));
                    }
                }
            }
            Graphic::Plus { at } => {
                let r = 0.2;
                d.strokes.push(SchemeStroke { graphic: id, a: [at[0] - r, at[1]], b: [at[0] + r, at[1]] });
                d.strokes.push(SchemeStroke { graphic: id, a: [at[0], at[1] - r], b: [at[0], at[1] + r] });
            }
            Graphic::Text { at, text } => d.texts.push(SchemeText { graphic: id, at: *at, text: text.clone() }),
        }
    }
}

/// A wedged (solid) or hashed bond: a triangle from `tip` (the stereocentre) to the wide end
/// `base[0]`–`base[1]`.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Wedge {
    pub bond: BondId,
    pub tip: Point,
    pub base: [Point; 2],
    pub hashed: bool,
}

impl Wedge {
    /// The rungs of a hashed wedge: segments across the triangle, `n` of them.
    pub fn rungs(&self, n: usize) -> Vec<(Point, Point)> {
        (1..=n.max(1))
            .map(|i| {
                let t = i as f64 / n.max(1) as f64;
                let a = add(self.tip, mul(sub(self.base[0], self.tip), t));
                let b = add(self.tip, mul(sub(self.base[1], self.tip), t));
                (a, b)
            })
            .collect()
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Note {
    pub at: Point,
    pub text: String,
}

/// Average glyph advance, in ems: close enough for element symbols and digits.
pub const GLYPH_EM: f64 = 0.6;
/// Sub- and superscripts are this fraction of the label size.
pub const SMALL: f64 = 0.7;

impl Label {
    /// Left and right edges, in drawing units, for a label font of `font` drawing units.
    pub fn extent(&self, font: f64) -> (f64, f64) {
        let width = |r: &Run| r.text.chars().count() as f64 * GLYPH_EM * if r.script == Script::Normal { font } else { font * SMALL };
        let before: f64 = self.runs.iter().take(self.anchor).map(width).sum();
        let anchor = self.runs.get(self.anchor).map_or(0.0, width);
        let total: f64 = self.runs.iter().map(width).sum();
        let left = self.at[0] - before - anchor / 2.0;
        (left, left + total)
    }
}

impl Drawing {
    /// Lower-left and upper-right of everything drawn, labels included, plus a margin of a
    /// quarter bond.
    pub fn bounds(&self, style: &Style) -> Option<(Point, Point)> {
        let mut pts: Vec<Point> = self.lines.iter().flat_map(|l| [l.a, l.b]).collect();
        pts.extend(self.wedges.iter().flat_map(|w| [w.tip, w.base[0], w.base[1]]));
        pts.extend(self.strokes.iter().flat_map(|s| [s.a, s.b]));
        pts.extend(self.heads.iter().flat_map(|h| h.points));
        for t in &self.texts {
            let w = t.text.lines().map(|l| l.chars().count()).max().unwrap_or(1) as f64 * GLYPH_EM * style.font_size * 0.6 / 2.0;
            let h = t.text.lines().count().max(1) as f64 * style.font_size * 0.4;
            pts.push([t.at[0] - w, t.at[1] - h]);
            pts.push([t.at[0] + w, t.at[1] + h]);
        }
        for n in &self.notes {
            let half = n.text.chars().count() as f64 * GLYPH_EM * style.font_size * 0.6 / 2.0;
            pts.push([n.at[0] - half, n.at[1] - style.font_size * 0.4]);
            pts.push([n.at[0] + half, n.at[1] + style.font_size * 0.4]);
        }
        let half_height = style.font_size * 0.6;
        for l in &self.labels {
            let (x0, x1) = l.extent(style.font_size);
            pts.push([x0, l.at[1] - half_height]);
            pts.push([x1, l.at[1] + half_height]);
        }
        let mut it = pts.into_iter();
        let first = it.next()?;
        let (lo, hi) = it.fold((first, first), |(lo, hi), p| ([lo[0].min(p[0]), lo[1].min(p[1])], [hi[0].max(p[0]), hi[1].max(p[1])]));
        Some(([lo[0] - 0.25, lo[1] - 0.25], [hi[0] + 0.25, hi[1] + 0.25]))
    }
}

/// Whether an atom is drawn with a text label.
pub fn is_labelled(m: &Molecule, id: AtomId) -> bool {
    let Ok(a) = m.atom(id) else { return false };
    a.element != Element::C || a.charge != 0 || a.isotope.is_some() || a.hydrogens.is_some() || m.neighbors(id).is_empty() || atom_valence(m, id).over_valent
}

fn sub(a: Point, b: Point) -> Point {
    [a[0] - b[0], a[1] - b[1]]
}

fn add(a: Point, b: Point) -> Point {
    [a[0] + b[0], a[1] + b[1]]
}

fn mul(a: Point, k: f64) -> Point {
    [a[0] * k, a[1] * k]
}

fn len(a: Point) -> f64 {
    a[0].hypot(a[1])
}

fn cross(a: Point, b: Point) -> f64 {
    a[0] * b[1] - a[1] * b[0]
}

pub fn depict(m: &Molecule, style: &Style) -> Drawing {
    let adj = m.adjacency();
    let labels: std::collections::BTreeMap<AtomId, Label> =
        m.atoms().filter(|(id, _)| is_labelled(m, *id)).filter_map(|(id, _)| Some((id, label(m, id)?))).collect();
    // Half width and half height of each label's element symbol: bonds stop at its box.
    let boxes: std::collections::BTreeMap<AtomId, (f64, f64)> = labels
        .iter()
        .map(|(id, l)| {
            let chars = l.runs.get(l.anchor).map_or(1, |r| r.text.chars().count()) as f64;
            (*id, (chars * GLYPH_EM * style.font_size / 2.0, 0.36 * style.font_size))
        })
        .collect();
    // How far along `unit` a bond leaving `id` must start to clear its label.
    let clear = |id: AtomId, unit: Point| -> f64 {
        let Some((hw, hh)) = boxes.get(&id) else { return 0.0 };
        let tx = if unit[0].abs() > 1e-9 { hw / unit[0].abs() } else { f64::MAX };
        let ty = if unit[1].abs() > 1e-9 { hh / unit[1].abs() } else { f64::MAX };
        tx.min(ty) + style.label_clearance * 0.3
    };
    let mut d = Drawing::default();

    for (bid, bond) in m.bonds() {
        let (Ok(pa), Ok(pb)) = (m.atom(bond.a).map(|a| a.pos), m.atom(bond.b).map(|a| a.pos)) else { continue };
        let dir = sub(pb, pa);
        let length = len(dir);
        if length < 1e-9 {
            continue;
        }
        let unit = mul(dir, 1.0 / length);
        let normal = [-unit[1], unit[0]];
        // Trim at labelled ends so lines stop short of the text.
        let trim_a = clear(bond.a, unit).min(length * 0.45);
        let trim_b = clear(bond.b, [-unit[0], -unit[1]]).min(length * 0.45);
        let (a, b) = (add(pa, mul(unit, trim_a)), sub(pb, mul(unit, trim_b)));
        let line = |a: Point, b: Point, stroke: Stroke| Line { bond: bid, a, b, stroke };
        let offset = |p: Point, k: f64| add(p, mul(normal, k));

        match bond.order {
            BondOrder::Single if bond.stereo != BondStereo::None => {
                // The narrow end sits on atom a (the stereocentre).
                let w = style.wedge_width;
                d.wedges.push(Wedge { bond: bid, tip: a, base: [offset(b, w), offset(b, -w)], hashed: bond.stereo == BondStereo::Hash });
            }
            BondOrder::Single => d.lines.push(line(a, b, Stroke::Solid)),
            BondOrder::Triple => {
                d.lines.push(line(a, b, Stroke::Solid));
                for k in [style.bond_spacing, -style.bond_spacing] {
                    d.lines.push(line(offset(a, k), offset(b, k), Stroke::Solid));
                }
            }
            BondOrder::Double | BondOrder::Aromatic => {
                let second = if bond.order == BondOrder::Aromatic { Stroke::Dashed } else { Stroke::Solid };
                match double_side(m, &adj, bid, pa, pb, normal) {
                    Some(side) => {
                        let k = side * style.bond_spacing;
                        // The inner line is shorter, except where it meets a label.
                        let ia = if trim_a > 0.0 { trim_a } else { style.inner_trim.min(length * 0.3) };
                        let ib = if trim_b > 0.0 { trim_b } else { style.inner_trim.min(length * 0.3) };
                        d.lines.push(line(a, b, Stroke::Solid));
                        d.lines.push(line(offset(add(pa, mul(unit, ia)), k), offset(sub(pb, mul(unit, ib)), k), second));
                    }
                    None => {
                        let k = style.bond_spacing / 2.0;
                        d.lines.push(line(offset(a, k), offset(b, k), Stroke::Solid));
                        d.lines.push(line(offset(a, -k), offset(b, -k), second));
                    }
                }
            }
        }
    }

    d.labels = labels.into_values().collect();
    if style.stereo_labels {
        d.notes = stereo_notes(m, &d, style);
    }
    d
}

/// (R)/(S) beside each stereocentre and (E)/(Z) beside each stereo double bond, each where it
/// clears the bonds, wedges, atom labels and earlier notes; failing that, where it is least
/// crowded. Ties go to the open side of the atom (or the emptier side of the double bond).
fn stereo_notes(m: &Molecule, d: &Drawing, style: &Style) -> Vec<Note> {
    let st = perceive_stereo(m);
    let mut wanted: Vec<(Point, Point, String)> = Vec::new();
    for (c, label) in &st.centers {
        let Ok(pc) = m.atom(*c).map(|a| a.pos) else { continue };
        let pull = m.neighbors(*c).iter().filter_map(|(_, n)| m.atom(*n).ok()).fold([0.0, 0.0], |s, n| add(s, sub(n.pos, pc)));
        let l = len(pull);
        let dir = if l < 1e-6 { [0.0, -1.0] } else { mul(pull, -1.0 / l) };
        wanted.push((pc, dir, format!("({})", label.label())));
    }
    for (b, label) in &st.double_bonds {
        let Ok(bond) = m.bond(*b) else { continue };
        let (Ok(pa), Ok(pb)) = (m.atom(bond.a).map(|a| a.pos), m.atom(bond.b).map(|a| a.pos)) else { continue };
        let mid = mul(add(pa, pb), 0.5);
        let dv = sub(pb, pa);
        let normal = mul([-dv[1], dv[0]], 1.0 / len(dv).max(1e-9));
        let crowd: f64 =
            [bond.a, bond.b].iter().flat_map(|x| m.neighbors(*x)).filter_map(|(_, n)| m.atom(n).ok()).map(|n| cross(dv, sub(n.pos, pa)).signum()).sum();
        let side = if crowd > 0.0 { -1.0 } else { 1.0 };
        wanted.push((mid, mul(normal, side), format!("({})", label.label())));
    }

    // Everything a note must keep clear of: segments, and boxes as (centre, half width, half height).
    let mut segs: Vec<(Point, Point)> = d.lines.iter().map(|l| (l.a, l.b)).collect();
    for w in &d.wedges {
        segs.extend([(w.tip, w.base[0]), (w.tip, w.base[1]), (w.base[0], w.base[1])]);
    }
    let mut boxes: Vec<(Point, f64, f64)> = d
        .labels
        .iter()
        .map(|l| {
            let (x0, x1) = l.extent(style.font_size);
            ([(x0 + x1) / 2.0, l.at[1]], (x1 - x0) / 2.0, 0.36 * style.font_size)
        })
        .collect();

    // The note's own box, as drawn (italic, 0.6 of the label size).
    let size = style.font_size * 0.6;
    let mut out = Vec::new();
    for (anchor, dir, text) in wanted {
        let (hw, hh) = (text.chars().count() as f64 * GLYPH_EM * size / 2.0, 0.4 * size);
        let clearance = |at: Point| -> f64 {
            let s = segs.iter().map(|(a, b)| box_segment_distance(at, hw, hh, *a, *b));
            let b = boxes.iter().map(|(c, w, h)| {
                let dx = ((at[0] - c[0]).abs() - hw - w).max(0.0);
                let dy = ((at[1] - c[1]).abs() - hh - h).max(0.0);
                (dx * dx + dy * dy).sqrt()
            });
            s.chain(b).fold(f64::MAX, f64::min)
        };
        const ENOUGH: f64 = 0.06;
        let mut best: Option<(f64, f64, Point)> = None; // (clearance, preference, point)
        for r in [0.42, 0.55, 0.7, 0.85] {
            for k in 0..24 {
                let t = k as f64 * std::f64::consts::TAU / 24.0;
                let u = [t.cos(), t.sin()];
                // Measure from the box edge, so wide notes sit as close beside as above.
                let reach = r + hw * u[0].abs().min(1.0) * 0.6;
                let at = add(anchor, mul(u, reach));
                let c = clearance(at).min(ENOUGH);
                let pref = u[0] * dir[0] + u[1] * dir[1] - r;
                if best.is_none_or(|(bc, bp, _)| c > bc + 1e-9 || ((c - bc).abs() <= 1e-9 && pref > bp)) {
                    best = Some((c, pref, at));
                }
            }
        }
        let at = best.map_or(add(anchor, mul(dir, 0.45)), |(_, _, p)| p);
        boxes.push((at, hw, hh));
        out.push(Note { at, text });
    }
    out
}

/// Distance from an axis-aligned box (centre, half width, half height) to a segment: zero when
/// they touch.
fn box_segment_distance(c: Point, hw: f64, hh: f64, a: Point, b: Point) -> f64 {
    let (lo, hi) = ([c[0] - hw, c[1] - hh], [c[0] + hw, c[1] + hh]);
    // Clip the segment to the box (Liang–Barsky): any surviving piece means they overlap.
    let dv = sub(b, a);
    let (mut t0, mut t1) = (0.0_f64, 1.0_f64);
    let mut inside = true;
    for (p, q) in [(-dv[0], a[0] - lo[0]), (dv[0], hi[0] - a[0]), (-dv[1], a[1] - lo[1]), (dv[1], hi[1] - a[1])] {
        if p.abs() < 1e-12 {
            if q < 0.0 {
                inside = false;
                break;
            }
        } else {
            let t = q / p;
            if p < 0.0 {
                t0 = t0.max(t);
            } else {
                t1 = t1.min(t);
            }
        }
    }
    if inside && t0 <= t1 {
        return 0.0;
    }
    // Apart: the nearest pair is a segment end to the box, or a box corner to the segment.
    let to_box = |p: Point| {
        let dx = (lo[0] - p[0]).max(p[0] - hi[0]).max(0.0);
        let dy = (lo[1] - p[1]).max(p[1] - hi[1]).max(0.0);
        (dx * dx + dy * dy).sqrt()
    };
    let to_seg = |p: Point| {
        let l2 = dv[0] * dv[0] + dv[1] * dv[1];
        let t = if l2 < 1e-18 { 0.0 } else { ((p[0] - a[0]) * dv[0] + (p[1] - a[1]) * dv[1]) / l2 };
        len(sub(p, add(a, mul(dv, t.clamp(0.0, 1.0)))))
    };
    [to_box(a), to_box(b), to_seg(lo), to_seg(hi), to_seg([lo[0], hi[1]]), to_seg([hi[0], lo[1]])].into_iter().fold(f64::MAX, f64::min)
}

/// Which side (+1 along the normal, −1 against) the second line of a double bond goes on, or
/// `None` to centre it: inside the smallest ring, else toward the side with more substituents.
fn double_side(
    m: &Molecule,
    adj: &std::collections::BTreeMap<AtomId, Vec<(BondId, AtomId)>>,
    bond: BondId,
    pa: Point,
    pb: Point,
    normal: Point,
) -> Option<f64> {
    if let Some(ring) = smallest_ring(m, adj, bond) {
        let pts: Vec<Point> = ring.iter().filter_map(|id| m.atom(*id).ok().map(|a| a.pos)).collect();
        if !pts.is_empty() {
            let c = mul(pts.iter().fold([0.0, 0.0], |s, p| add(s, *p)), 1.0 / pts.len() as f64);
            let side = cross(sub(pb, pa), sub(c, pa));
            if side.abs() > 1e-9 {
                return Some(side.signum());
            }
        }
    }
    let b = m.bond(bond).ok()?;
    let mut score = 0.0;
    let mut count = 0;
    for (end, p) in [(b.a, pa), (b.b, pb)] {
        for (nb, n) in adj.get(&end).map(Vec::as_slice).unwrap_or_default() {
            if *nb == bond {
                continue;
            }
            if let Ok(np) = m.atom(*n).map(|a| a.pos) {
                let s = (sub(np, p)[0] * normal[0] + sub(np, p)[1] * normal[1]).signum();
                score += s;
                count += 1;
            }
        }
    }
    // Nothing on either side, or balanced (a carbonyl on a branched carbon): centre it. A
    // terminal double bond on a carbon with two substituents is also centred.
    let terminal = [b.a, b.b].iter().any(|e| adj.get(e).is_some_and(|v| v.len() == 1));
    if count == 0 || score == 0.0 || (terminal && count >= 2) { None } else { Some(f64::signum(score)) }
}

fn label(m: &Molecule, id: AtomId) -> Option<Label> {
    let a = m.atom(id).ok()?;
    let v = atom_valence(m, id);
    let run = |text: String, script: Script| Run { text, script };
    let mut symbol = Vec::new();
    if let Some(iso) = a.isotope {
        symbol.push(run(iso.to_string(), Script::Super));
    }
    symbol.push(run(a.element.symbol().to_string(), Script::Normal));
    let anchor_in_symbol = symbol.len() - 1;
    let mut hydrogens = Vec::new();
    if v.hydrogens > 0 {
        hydrogens.push(run("H".into(), Script::Normal));
        if v.hydrogens > 1 {
            hydrogens.push(run(v.hydrogens.to_string(), Script::Sub));
        }
    }
    let charge = match a.charge {
        0 => None,
        1 => Some("+".to_string()),
        -1 => Some("−".to_string()),
        q if q > 0 => Some(format!("{q}+")),
        q => Some(format!("{}−", q.unsigned_abs())),
    };
    // Hydrogens go on the side away from the bonds: left when the bonds come from the right.
    // A lone chalcogen or halogen is written hydrogens first (H2O, H2S, HCl).
    let pull: f64 = m.neighbors(id).iter().filter_map(|(_, n)| m.atom(*n).ok()).map(|n| n.pos[0] - a.pos[0]).sum();
    let lone_hydride = m.neighbors(id).is_empty() && matches!(a.element.number(), 8 | 9 | 16 | 17 | 34 | 35 | 52 | 53);
    let left = !hydrogens.is_empty() && (pull > 1e-6 || lone_hydride);
    let mut runs = Vec::new();
    let anchor;
    if left {
        runs.extend(hydrogens);
        anchor = runs.len() + anchor_in_symbol;
        runs.extend(symbol);
    } else {
        anchor = anchor_in_symbol;
        runs.extend(symbol);
        runs.extend(hydrogens);
    }
    if let Some(c) = charge {
        runs.push(run(c, Script::Super));
    }
    Some(Label { atom: id, at: a.pos, runs, anchor, warning: v.over_valent })
}

#[cfg(test)]
mod tests {
    use super::*;
    use bench_chem::Atom;

    fn ring(n: usize, double_every_other: bool) -> Molecule {
        let mut m = Molecule::new();
        let r = 1.0 / (2.0 * (std::f64::consts::PI / n as f64).sin());
        let ids: Vec<AtomId> = (0..n)
            .map(|i| {
                let t = 2.0 * std::f64::consts::PI * i as f64 / n as f64;
                m.add_atom(Atom::new(Element::C, [r * t.cos(), r * t.sin()])).unwrap()
            })
            .collect();
        for i in 0..n {
            let o = if double_every_other && i % 2 == 0 { BondOrder::Double } else { BondOrder::Single };
            m.add_bond(ids[i], ids[(i + 1) % n], o).unwrap();
        }
        m
    }

    fn text(l: &Label) -> String {
        l.runs.iter().map(|r| r.text.as_str()).collect()
    }

    #[test]
    fn benzene_double_bonds_sit_inside_the_ring() {
        let m = ring(6, true);
        let d = depict(&m, &Style::default());
        assert_eq!(d.lines.len(), 9);
        assert!(d.labels.is_empty());
        // Every inner line is closer to the centre than the ring bond it belongs to.
        for (bid, b) in m.bonds().filter(|(_, b)| b.order == BondOrder::Double) {
            let pa = m.atom(b.a).unwrap().pos;
            let pb = m.atom(b.b).unwrap().pos;
            let mid_outer = len(mul(add(pa, pb), 0.5));
            let inner = d.lines.iter().filter(|l| l.bond == bid).map(|l| len(mul(add(l.a, l.b), 0.5))).fold(f64::MAX, f64::min);
            assert!(inner < mid_outer - 0.1, "bond {bid:?}");
        }
    }

    #[test]
    fn heteroatom_labels_carry_hydrogens_on_the_open_side() {
        let mut m = Molecule::new();
        let c = m.add_atom(Atom::new(Element::C, [0.0, 0.0])).unwrap();
        let o = m.add_atom(Atom::new(Element::O, [1.0, 0.0])).unwrap();
        let n = m.add_atom(Atom::new(Element::N, [-1.0, 0.0])).unwrap();
        m.add_bond(c, o, BondOrder::Single).unwrap();
        m.add_bond(c, n, BondOrder::Single).unwrap();
        let d = depict(&m, &Style::default());
        let by_atom = |id| d.labels.iter().find(|l| l.atom == id).unwrap();
        assert_eq!(text(by_atom(o)), "OH");
        assert_eq!(by_atom(o).anchor, 0);
        assert_eq!(text(by_atom(n)), "H2N");
        assert_eq!(by_atom(n).anchor, 2);
        assert!(d.labels.iter().all(|l| l.atom != c));
        // Bond lines stop short of labelled atoms.
        assert!(d.lines.iter().all(|l| len(sub(l.b, [1.0, 0.0])) > 0.2 && len(sub(l.b, [-1.0, 0.0])) > 0.2));
    }

    #[test]
    fn lone_carbon_and_ions_are_labelled() {
        let mut m = Molecule::new();
        let c = m.add_atom(Atom::new(Element::C, [0.0, 0.0])).unwrap();
        let mut na = Atom::new(Element::from_symbol("Na").unwrap(), [3.0, 0.0]);
        na.charge = 1;
        let na = m.add_atom(na).unwrap();
        let d = depict(&m, &Style::default());
        assert_eq!(text(d.labels.iter().find(|l| l.atom == c).unwrap()), "CH4");
        assert_eq!(text(d.labels.iter().find(|l| l.atom == na).unwrap()), "Na+");
        let mut w = Molecule::new();
        let o = w.add_atom(Atom::new(Element::O, [0.0, 0.0])).unwrap();
        assert_eq!(text(&depict(&w, &Style::default()).labels[0]), "H2O");
        assert_eq!(depict(&w, &Style::default()).labels[0].atom, o);
    }

    #[test]
    fn wedges_and_stereo_notes() {
        let m = bench_chem::read_smiles("N[C@@H](C)C(=O)O").unwrap();
        let style = Style { stereo_labels: true, ..Style::default() };
        let d = depict(&m, &style);
        assert_eq!(d.wedges.len(), 1);
        assert_eq!(d.notes.iter().map(|n| n.text.as_str()).collect::<Vec<_>>(), vec!["(S)"]);
        // the wedge's narrow end is on the stereocentre
        let c = m.atoms().find(|(_, a)| m.neighbors(AtomId(1)).len() == 3 && a.pos == m.atom(AtomId(1)).unwrap().pos).map(|(_, a)| a.pos).unwrap();
        assert!(len(sub(d.wedges[0].tip, c)) < 1e-9);
        assert!(depict(&m, &Style::default()).notes.is_empty());
    }

    #[test]
    fn stereo_notes_clear_the_drawing() {
        // testosterone: six centres packed into four fused rings, one beside a wedge to OH
        let m = bench_chem::read_smiles("C[C@]12CC[C@H]3[C@@H](CCC4=CC(=O)CC[C@]34C)[C@@H]1CC[C@@H]2O").unwrap();
        let style = Style { stereo_labels: true, ..Style::default() };
        let d = depict(&m, &style);
        assert_eq!(d.notes.len(), 6);
        let size = style.font_size * 0.6;
        for n in &d.notes {
            let (hw, hh) = (n.text.chars().count() as f64 * GLYPH_EM * size / 2.0, 0.4 * size);
            for l in &d.lines {
                assert!(box_segment_distance(n.at, hw, hh, l.a, l.b) > 0.0, "{} at {:?} touches a bond", n.text, n.at);
            }
            for w in &d.wedges {
                for (a, b) in [(w.tip, w.base[0]), (w.tip, w.base[1])] {
                    assert!(box_segment_distance(n.at, hw, hh, a, b) > 0.0, "{} at {:?} touches a wedge", n.text, n.at);
                }
            }
        }
    }

    #[test]
    fn box_segment_distance_cases() {
        assert_eq!(box_segment_distance([0.0, 0.0], 1.0, 1.0, [-2.0, 0.0], [2.0, 0.0]), 0.0); // through
        assert!((box_segment_distance([0.0, 0.0], 1.0, 1.0, [-2.0, 2.0], [2.0, 2.0]) - 1.0).abs() < 1e-12); // above
        assert!((box_segment_distance([0.0, 0.0], 1.0, 1.0, [3.0, 0.0], [5.0, 0.0]) - 2.0).abs() < 1e-12); // beside
        assert_eq!(box_segment_distance([0.0, 0.0], 1.0, 1.0, [0.1, 0.1], [0.2, 0.2]), 0.0); // inside
    }

    #[test]
    fn terminal_double_bonds_are_centred() {
        // acetone's carbonyl: O=C with two methyls
        let mut m = Molecule::new();
        let c = m.add_atom(Atom::new(Element::C, [0.0, 0.0])).unwrap();
        let o = m.add_atom(Atom::new(Element::O, [0.0, 1.0])).unwrap();
        let l = m.add_atom(Atom::new(Element::C, [-0.87, -0.5])).unwrap();
        let r = m.add_atom(Atom::new(Element::C, [0.87, -0.5])).unwrap();
        let co = m.add_bond(c, o, BondOrder::Double).unwrap();
        m.add_bond(c, l, BondOrder::Single).unwrap();
        m.add_bond(c, r, BondOrder::Single).unwrap();
        let d = depict(&m, &Style::default());
        let xs: Vec<f64> = d.lines.iter().filter(|line| line.bond == co).map(|line| line.a[0]).collect();
        assert_eq!(xs.len(), 2);
        assert!((xs[0] + xs[1]).abs() < 1e-9, "{xs:?}");
    }
}
