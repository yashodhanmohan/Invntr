//! Drawing FEA results into the drawing: banded contour fills (2D solids in true colour), a
//! legend, a title line, and markers for supports and loads.

use bench_draft_color::{Color, Rgb};
use bench_draft_doc::{Common, EntityKind, HAlign, Handle, Solid, Text, VAlign};
use bench_fea::{Load, Mesh, Results, Selector, Study};
use bench_draft_geom::{Vec2, Vec3};
use serde_json::{Value, json};

use super::{BC_LAYER, MESH_LAYER, RESULT_LAYER, Units, bad, bool_or, fea, fea_mut, model, str_param};
use crate::{Result, Session};

/// Most fill triangles one plot draws (each T6 element is drawn as four; past this, as one).
const MAX_FILLS: usize = 240_000;
/// Most markers drawn per support or load.
const MAX_MARKERS: usize = 36;

/// A result field.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Field {
    VonMises,
    U,
    Ux,
    Uy,
    Sx,
    Sy,
    Sxy,
    S3,
    P1,
    P2,
    /// Equivalent plastic strain.
    Peeq,
    /// Contact pressure.
    Contact,
    Temperature,
}

impl Field {
    pub fn parse(s: &str) -> Option<Field> {
        Some(match s.to_ascii_lowercase().replace(['_', '-', ' '], "").as_str() {
            "vonmises" | "vm" | "mises" | "seqv" | "stress" => Field::VonMises,
            "u" | "displacement" | "usum" | "deflection" => Field::U,
            "ux" => Field::Ux,
            "uy" => Field::Uy,
            "sx" | "sigmax" | "sr" => Field::Sx,
            "sy" | "sigmay" | "sz" | "axial" => Field::Sy,
            "sxy" | "tau" | "shear" => Field::Sxy,
            "s3" | "hoop" | "stheta" | "sigmaz" => Field::S3,
            "p1" | "s1" | "maxprincipal" => Field::P1,
            "p2" | "minprincipal" => Field::P2,
            "peeq" | "plasticstrain" | "plastic" | "ep" => Field::Peeq,
            "contact" | "contactpressure" | "cpress" => Field::Contact,
            "temperature" | "temp" | "t" => Field::Temperature,
            _ => return None,
        })
    }

    pub fn label(self, study: &Study, u: &Units) -> String {
        let axi = study.analysis == bench_fea::Analysis::Axisymmetric;
        let s = &u.stress;
        let l = &u.length;
        match self {
            Field::VonMises => format!("von Mises stress ({s})"),
            Field::U => format!("Displacement magnitude ({l})"),
            Field::Ux => format!("{} displacement ({l})", if axi { "Radial" } else { "X" }),
            Field::Uy => format!("{} displacement ({l})", if axi { "Axial" } else { "Y" }),
            Field::Sx => format!("{} stress ({s})", if axi { "Radial" } else { "X normal" }),
            Field::Sy => format!("{} stress ({s})", if axi { "Axial" } else { "Y normal" }),
            Field::Sxy => format!("Shear stress ({s})"),
            Field::S3 => format!("{} ({s})", if axi { "Hoop stress" } else { "Out-of-plane stress" }),
            Field::P1 => format!("Max principal stress ({s})"),
            Field::P2 => format!("Min principal stress ({s})"),
            Field::Peeq => "Equivalent plastic strain".into(),
            Field::Contact => format!("Contact pressure ({s})"),
            Field::Temperature => "Temperature".into(),
        }
    }

    pub fn id(self) -> &'static str {
        match self {
            Field::VonMises => "vonMises",
            Field::U => "u",
            Field::Ux => "ux",
            Field::Uy => "uy",
            Field::Sx => "sx",
            Field::Sy => "sy",
            Field::Sxy => "sxy",
            Field::S3 => "s3",
            Field::P1 => "p1",
            Field::P2 => "p2",
            Field::Peeq => "peeq",
            Field::Contact => "contact",
            Field::Temperature => "temperature",
        }
    }

    pub fn values(self, r: &Results) -> Vec<f64> {
        let n = r.mesh.nodes.len();
        (0..n)
            .map(|i| {
                let (d, s) = (r.displacement[i], r.stress[i]);
                match self {
                    Field::VonMises => r.von_mises[i],
                    Field::U => d[0].hypot(d[1]),
                    Field::Ux => d[0],
                    Field::Uy => d[1],
                    Field::Sx => s[0],
                    Field::Sy => s[1],
                    Field::Sxy => s[2],
                    Field::S3 => s[3],
                    Field::P1 => bench_fea::principal(s).0,
                    Field::P2 => bench_fea::principal(s).1,
                    Field::Peeq => r.plastic_strain.as_ref().and_then(|p| p.get(i).copied()).unwrap_or(0.0),
                    Field::Contact => r.contact_pressure.as_ref().and_then(|p| p.get(i).copied()).unwrap_or(0.0),
                    Field::Temperature => r.temperature.as_ref().and_then(|p| p.get(i).copied()).unwrap_or(0.0),
                }
            })
            .collect()
    }
}

/// Our contour colour scale: deep blue → cyan → green → yellow → red (stops chosen by eye for
/// evenly spaced hues and a readable yellow).
const STOPS: [(f64, [f64; 3]); 7] = [
    (0.0, [20.0, 40.0, 190.0]),
    (0.18, [0.0, 120.0, 255.0]),
    (0.36, [0.0, 210.0, 230.0]),
    (0.52, [40.0, 205.0, 80.0]),
    (0.68, [205.0, 225.0, 0.0]),
    (0.84, [255.0, 140.0, 0.0]),
    (1.0, [215.0, 25.0, 25.0]),
];

pub fn colormap(t: f64) -> Rgb {
    let t = if t.is_finite() { t.clamp(0.0, 1.0) } else { 0.0 };
    let mut c = STOPS[STOPS.len() - 1].1;
    for w in STOPS.windows(2) {
        let ((t0, c0), (t1, c1)) = (w[0], w[1]);
        if t <= t1 {
            let f = if t1 > t0 { (t - t0) / (t1 - t0) } else { 0.0 };
            c = [c0[0] + f * (c1[0] - c0[0]), c0[1] + f * (c1[1] - c0[1]), c0[2] + f * (c1[2] - c0[2])];
            break;
        }
    }
    Rgb(c[0].round() as u8, c[1].round() as u8, c[2].round() as u8)
}

/// Banding: the colour of band `k` of `n`.
pub(crate) fn band_color(k: usize, n: usize) -> Rgb {
    colormap(if n > 1 { k as f64 / (n - 1) as f64 } else { 1.0 })
}

pub(crate) struct Bands {
    pub(crate) min: f64,
    pub(crate) max: f64,
    pub(crate) n: usize,
}

impl Bands {
    pub(crate) fn of(&self, v: f64) -> usize {
        if self.max.partial_cmp(&self.min) != Some(std::cmp::Ordering::Greater) {
            return self.n - 1;
        }
        let t = ((v - self.min) / (self.max - self.min)).clamp(0.0, 1.0);
        ((t * self.n as f64) as usize).min(self.n - 1)
    }
}

/// A batch of new entities, all on one layer.
pub(crate) struct Pen<'a> {
    pub(crate) s: &'a mut Session,
    pub(crate) layer: &'static str,
    pub(crate) handles: Vec<Handle>,
}

impl Pen<'_> {
    pub(crate) fn add(&mut self, color: Color, kind: EntityKind) -> Result<()> {
        let common = Common { layer: self.layer.into(), color, ..Common::default() };
        let h = self.s.doc_mut()?.add(&model(), common, kind)?;
        self.handles.push(h);
        Ok(())
    }
    pub(crate) fn tri(&mut self, c: Rgb, a: Vec2, b: Vec2, d: Vec2) -> Result<()> {
        self.add(Color::True(c), EntityKind::Solid(Solid { corners: [v3(a), v3(b), v3(d), v3(d)] }))
    }
    pub(crate) fn quad(&mut self, c: Rgb, p0: Vec2, p1: Vec2) -> Result<()> {
        // SOLID corner order: the fourth is opposite the first.
        let (a, b, cc, d) = (p0, Vec2::new(p1.x, p0.y), Vec2::new(p0.x, p1.y), p1);
        self.add(Color::True(c), EntityKind::Solid(Solid { corners: [v3(a), v3(b), v3(cc), v3(d)] }))
    }
    pub(crate) fn line(&mut self, c: Color, a: Vec2, b: Vec2) -> Result<()> {
        self.add(c, crate::cmd::helpers::line(a, b))
    }
    pub(crate) fn text(&mut self, at: Vec2, height: f64, value: String, h: HAlign, v: VAlign) -> Result<()> {
        let t = Text {
            insert: v3(at),
            align_pt: Some(v3(at)),
            height,
            value,
            rotation: 0.0,
            width_factor: 1.0,
            oblique: 0.0,
            style: "Standard".into(),
            halign: h,
            valign: v,
        };
        self.add(Color::Index(7), EntityKind::Text(t))
    }
}

fn v3(p: Vec2) -> Vec3 {
    Vec3::new(p.x, p.y, 0.0)
}

pub(crate) fn ensure_layers(s: &mut Session) -> Result<()> {
    let d = s.doc_mut()?;
    for (name, aci) in [(RESULT_LAYER, 7u8), (BC_LAYER, 3), (MESH_LAYER, 8)] {
        if d.ensure_layer(name)
            && let Some(l) = d.layers.iter_mut().find(|l| l.name == name)
        {
            l.color = Color::Index(aci);
        }
    }
    Ok(())
}

/// Erases what the last plot or mesh drew; returns how many entities it removed.
pub fn erase_drawn(s: &mut Session) -> Result<usize> {
    let hs = std::mem::take(&mut fea_mut(s)?.drawn);
    let d = s.doc_mut()?;
    Ok(hs.into_iter().filter(|h| d.remove_entity(*h).is_some()).count())
}

fn deform_scale(p: &Value, study: &Study, r: &Results) -> f64 {
    let auto = || if r.summary.max_displacement > 0.0 { 0.08 * study.size() / r.summary.max_displacement } else { 0.0 };
    match p.get("deformed") {
        Some(Value::Bool(true)) => auto(),
        Some(v) => v.as_f64().filter(|x| x.is_finite() && *x >= 0.0).unwrap_or(0.0),
        None => 0.0,
    }
}

pub fn run_plot(s: &mut Session, p: &Value) -> Result<Value> {
    const C: &str = "fea.plot";
    let f = fea(s)?;
    let r = f.results.clone().ok_or_else(|| bad(C, "no results: run fea.solve first"))?;
    let study = f.study.clone().ok_or_else(|| bad(C, "no FEA study"))?;
    let units = f.units.clone();
    let field = match str_param(p, "field") {
        Some(name) => Field::parse(name).ok_or_else(|| bad(C, format!("unknown field `{name}`")))?,
        None => Field::VonMises,
    };
    let n_bands = p.get("bands").and_then(Value::as_u64).map(|b| b.clamp(4, 24) as usize).unwrap_or(12);
    let scale = deform_scale(p, &study, &r);
    erase_drawn(s)?;
    ensure_layers(s)?;
    let vals = field.values(&r);
    let (min, max) = vals.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), v| (a.min(*v), b.max(*v)));
    let bands = Bands { min, max, n: n_bands };
    let pos: Vec<Vec2> = r.mesh.nodes.iter().zip(&r.displacement).map(|(q, d)| Vec2::new(q[0] + scale * d[0], q[1] + scale * d[1])).collect();
    let mut pen = Pen { s, layer: RESULT_LAYER, handles: Vec::new() };
    fills(&mut pen, &r.mesh, &pos, &vals, &bands)?;
    let (lo, hi) = bounds(&pos);
    let size = (hi.x - lo.x).max(hi.y - lo.y).max(1e-9);
    if bool_or(p, "legend", true) {
        legend(&mut pen, &bands, Vec2::new(hi.x + 0.08 * size, lo.y), size, &field.label(&study, &units))?;
        title(&mut pen, &study, &r, field, &units, Vec2::new(lo.x, hi.y + 0.05 * size), size, scale)?;
    }
    let mut handles = std::mem::take(&mut pen.handles);
    let mut bc = Pen { s: pen.s, layer: BC_LAYER, handles: Vec::new() };
    markers(&mut bc, &study, &r.mesh, size)?;
    handles.append(&mut bc.handles);
    let count = handles.len();
    let st = fea_mut(s)?;
    st.drawn = handles;
    st.last_plot = Some((field, scale));
    Ok(
        json!({ "field": field.id(), "label": field.label(&study, &units), "min": min, "max": max, "bands": n_bands, "deformScale": scale, "entities": count }),
    )
}

fn bounds(pos: &[Vec2]) -> (Vec2, Vec2) {
    pos.iter().fold((Vec2::new(f64::INFINITY, f64::INFINITY), Vec2::new(f64::NEG_INFINITY, f64::NEG_INFINITY)), |(lo, hi), q| {
        (Vec2::new(lo.x.min(q.x), lo.y.min(q.y)), Vec2::new(hi.x.max(q.x), hi.y.max(q.y)))
    })
}

fn fills(pen: &mut Pen, mesh: &Mesh, pos: &[Vec2], vals: &[f64], bands: &Bands) -> Result<()> {
    let split = mesh.elements.len() * 4 <= MAX_FILLS;
    const SUB: [[usize; 3]; 4] = [[0, 3, 5], [3, 1, 4], [5, 4, 2], [3, 4, 5]];
    for e in mesh.elements.iter().take(MAX_FILLS) {
        let subs: &[[usize; 3]] = if split { &SUB } else { &[[0, 1, 2]] };
        for t in subs {
            let (a, b, c) = (e[t[0]], e[t[1]], e[t[2]]);
            let v = (vals[a] + vals[b] + vals[c]) / 3.0;
            pen.tri(band_color(bands.of(v), bands.n), pos[a], pos[b], pos[c])?;
        }
    }
    Ok(())
}

pub(crate) fn fmt(v: f64) -> String {
    let a = v.abs();
    if a != 0.0 && !(1e-3..1e5).contains(&a) { format!("{v:.3e}") } else { format!("{v:.4}") }
}

pub(crate) fn legend(pen: &mut Pen, b: &Bands, at: Vec2, size: f64, label: &str) -> Result<()> {
    let (w, h) = (0.05 * size, 0.07 * size);
    let th = 0.022 * size;
    for k in 0..b.n {
        let y0 = at.y + h * k as f64;
        pen.quad(band_color(k, b.n), Vec2::new(at.x, y0), Vec2::new(at.x + w, y0 + h))?;
    }
    for k in 0..=b.n {
        let v = b.min + (b.max - b.min) * k as f64 / b.n as f64;
        pen.text(Vec2::new(at.x + w * 1.3, at.y + h * k as f64), th, fmt(v), HAlign::Left, VAlign::Middle)?;
    }
    pen.text(Vec2::new(at.x, at.y + h * b.n as f64 + th * 1.6), th * 1.1, label.into(), HAlign::Left, VAlign::Bottom)
}

#[allow(clippy::too_many_arguments)]
fn title(pen: &mut Pen, study: &Study, r: &Results, field: Field, u: &Units, at: Vec2, size: f64, scale: f64) -> Result<()> {
    let sm = &r.summary;
    let th = 0.026 * size;
    let sf = sm.safety_factor.map(|f| format!("   Safety factor (yield) {f:.2}")).unwrap_or_default();
    let line1 = format!("{} - {} - {}", study.name, study.analysis.label(), study.material.name);
    let (peak, peak_at, basis) = sm.judged_peak();
    let line2 = format!(
        "Peak von Mises {} {} at ({}, {}) ({basis})   Max displacement {} {}{}",
        fmt(peak),
        u.stress,
        fmt(peak_at[0]),
        fmt(peak_at[1]),
        fmt(sm.max_displacement),
        u.length,
        sf
    );
    let def = if scale > 0.0 { format!("   Deformed x{}", fmt(scale)) } else { String::new() };
    let line3 = format!("{}{}   {} nodes, {} elements   {}", field.label(study, u), def, sm.nodes, sm.elements, sm.convergence.short());
    pen.text(Vec2::new(at.x, at.y + th * 3.6), th * 1.25, line1, HAlign::Left, VAlign::Bottom)?;
    pen.text(Vec2::new(at.x, at.y + th * 1.8), th, line2, HAlign::Left, VAlign::Bottom)?;
    pen.text(at, th, line3, HAlign::Left, VAlign::Bottom)
}

/// Boundary nodes with their outward normal (averaged over the adjoining boundary edges).
fn boundary_normals(mesh: &Mesh) -> Vec<(usize, Vec2)> {
    let mut acc: std::collections::BTreeMap<usize, Vec2> = std::collections::BTreeMap::new();
    for e in &mesh.boundary {
        let (a, b) = (mesh.nodes[e[0]], mesh.nodes[e[2]]);
        let n = Vec2::new(b[1] - a[1], -(b[0] - a[0]));
        for k in e {
            let m = acc.entry(*k).or_insert(Vec2::ZERO);
            *m += n;
        }
    }
    acc.into_iter().filter(|(_, n)| n.len() > 0.0).map(|(k, n)| (k, n.normalized())).collect()
}

/// The circle a bearing load sits on, as a selector.
fn l_at(l: &Load) -> Option<Selector> {
    match l {
        Load::Bearing { center, radius, .. } => Some(Selector::Circle { center: *center, radius: *radius, tol: None }),
        _ => None,
    }
}

pub(crate) fn decimate<T: Clone>(v: Vec<T>, max: usize) -> Vec<T> {
    if v.len() <= max {
        return v;
    }
    let step = v.len() as f64 / max as f64;
    (0..max).filter_map(|i| v.get((i as f64 * step) as usize).cloned()).collect()
}

fn markers(pen: &mut Pen, study: &Study, mesh: &Mesh, size: f64) -> Result<()> {
    let dtol = study.size().max(1e-12) * 1e-5;
    let bn = boundary_normals(mesh);
    let m = 0.025 * size;
    let green = Color::True(Rgb(60, 200, 90));
    for sup in &study.supports {
        let hit: Vec<&(usize, Vec2)> = bn.iter().filter(|(k, _)| sup.at.contains(mesh.nodes[*k], dtol)).collect();
        for (k, n) in decimate(hit, MAX_MARKERS) {
            let q = Vec2::new(mesh.nodes[*k][0], mesh.nodes[*k][1]);
            // A small triangle outside the boundary, apex on the node.
            let t = Vec2::new(-n.y, n.x);
            let base = q + *n * m;
            pen.add(
                green,
                EntityKind::Solid(Solid { corners: [v3(q), v3(base + t * (m * 0.6)), v3(base - t * (m * 0.6)), v3(base - t * (m * 0.6))] }),
            )?;
            if !(sup.x && sup.y) {
                pen.line(green, base + *n * (m * 0.3) + t * m * 0.7, base + *n * (m * 0.3) - t * m * 0.7)?;
            }
        }
    }
    let magenta = Color::True(Rgb(235, 70, 200));
    for l in &study.loads {
        load_markers(pen, l, mesh, &bn, dtol, m, magenta)?;
    }
    Ok(())
}

fn load_markers(pen: &mut Pen, l: &Load, mesh: &Mesh, bn: &[(usize, Vec2)], dtol: f64, m: f64, c: Color) -> Result<()> {
    let c_ = c;
    let (at, dir): (&Selector, Box<dyn Fn(Vec2) -> Vec2>) = match l {
        Load::Pressure { at, p, .. } => {
            let sg = if *p >= 0.0 { -1.0 } else { 1.0 };
            (at, Box::new(move |n: Vec2| n * sg))
        }
        Load::Traction { at, t, .. } | Load::Force { at, f: t, .. } => {
            let d = Vec2::new(t[0], t[1]).normalized();
            (at, Box::new(move |_| d))
        }
        Load::Bearing { center, f, .. } => {
            let (c, d) = (Vec2::new(center[0], center[1]), Vec2::new(f[0], f[1]).normalized());
            let hit: Vec<(usize, Vec2)> = bn
                .iter()
                .filter(|(k, _)| {
                    let q = Vec2::new(mesh.nodes[*k][0], mesh.nodes[*k][1]);
                    (q - c).normalized().dot(d) > 0.2 && l_at(l).is_some_and(|s| s.contains(mesh.nodes[*k], dtol.max(1e-3 * q.dist(c))))
                })
                .map(|(k, n)| (*k, *n))
                .collect();
            for (k, _) in decimate(hit, MAX_MARKERS) {
                let q = Vec2::new(mesh.nodes[k][0], mesh.nodes[k][1]);
                let r = (q - c).normalized();
                let t = Vec2::new(-r.y, r.x);
                let from = q - r * (m * 1.6);
                pen.line(c_, from, q)?;
                pen.line(c_, q, q - r * (m * 0.6) + t * (m * 0.3))?;
                pen.line(c_, q, q - r * (m * 0.6) - t * (m * 0.3))?;
            }
            return Ok(());
        }
        Load::Body { .. } => return Ok(()),
        // Arrows along the set movement.
        Load::Displacement { at, u, .. } => {
            let d = Vec2::new(u[0], u[1]).normalized();
            (at, Box::new(move |_| d))
        }
    };
    let hit: Vec<&(usize, Vec2)> = bn.iter().filter(|(k, _)| at.contains(mesh.nodes[*k], dtol)).collect();
    for (k, n) in decimate(hit, MAX_MARKERS) {
        let tip = Vec2::new(mesh.nodes[*k][0], mesh.nodes[*k][1]);
        let d = dir(*n);
        if d.len() == 0.0 {
            continue;
        }
        // Arrows end on the boundary; a pulling load starts there instead.
        let pulls = d.dot(*n) > 0.0;
        let (from, to) = if pulls { (tip, tip + d * (m * 2.4)) } else { (tip - d * (m * 2.4), tip) };
        pen.line(c, from, to)?;
        let t = Vec2::new(-d.y, d.x);
        pen.line(c, to, to - d * (m * 0.7) + t * (m * 0.35))?;
        pen.line(c, to, to - d * (m * 0.7) - t * (m * 0.35))?;
    }
    Ok(())
}

/// Draws the mesh's element edges on `FEA-MESH` (replacing the last plot).
pub fn draw_mesh(s: &mut Session, mesh: &Mesh) -> Result<()> {
    erase_drawn(s)?;
    ensure_layers(s)?;
    let mut seen = std::collections::HashSet::new();
    let mut pen = Pen { s, layer: MESH_LAYER, handles: Vec::new() };
    let gray = Color::True(Rgb(120, 130, 140));
    'outer: for e in &mesh.elements {
        for (a, mid, b) in [(e[0], e[3], e[1]), (e[1], e[4], e[2]), (e[2], e[5], e[0])] {
            if !seen.insert(mid) {
                continue;
            }
            if seen.len() > MAX_FILLS {
                break 'outer;
            }
            let (pa, pm, pb) = (mesh.nodes[a], mesh.nodes[mid], mesh.nodes[b]);
            pen.line(gray, Vec2::new(pa[0], pa[1]), Vec2::new(pm[0], pm[1]))?;
            pen.line(gray, Vec2::new(pm[0], pm[1]), Vec2::new(pb[0], pb[1]))?;
        }
    }
    let hs = std::mem::take(&mut pen.handles);
    fea_mut(s)?.drawn = hs;
    Ok(())
}
