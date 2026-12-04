//! 3D results drawn into the drawing: the solid's visible boundary faces, projected along a view
//! direction, back faces culled, sorted far to near (the painter's algorithm), shaded and banded
//! by a result field, with element edges, a legend, a title, and support and load markers. Being
//! ordinary 2D solids, lines and text, the picture shows on screen, renders over MCP, plots and
//! goes into reports.

use bench_draft_color::{Color, Rgb};
use bench_draft_doc::{EntityKind, HAlign, Solid, VAlign};
use bench_fea::solid::{Load3, Mesh3, Results3, Study3, principal3, select_faces, select_nodes};
use bench_draft_geom::{Vec2, Vec3};
use serde_json::{Value, json};

use super::plot::{Bands, Pen, band_color, decimate, ensure_layers, erase_drawn, fmt, legend};
use super::solid3::cylindrical;
use super::{BC_LAYER, MESH_LAYER, RESULT_LAYER, Units, bad, bool_or, fea, fea_mut, str_param};
use crate::{Result, Session};

/// Most triangles one 3D plot draws.
const MAX_TRIS: usize = 300_000;

/// A 3D result field.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Field3 {
    VonMises,
    U,
    Ux,
    Uy,
    Uz,
    Sx,
    Sy,
    Sz,
    Sxy,
    Syz,
    Szx,
    P1,
    P3,
    Radial,
    Hoop,
    Axial,
    /// Equivalent plastic strain (elastic-plastic solves).
    Peeq,
    /// Contact pressure (contact solves).
    Contact,
    /// No field: the mesh in a neutral colour.
    Mesh,
}

impl Field3 {
    pub fn parse(s: &str) -> Option<Field3> {
        Some(match s.to_ascii_lowercase().replace(['_', '-', ' '], "").as_str() {
            "vonmises" | "vm" | "mises" | "stress" => Field3::VonMises,
            "u" | "displacement" | "usum" => Field3::U,
            "ux" => Field3::Ux,
            "uy" => Field3::Uy,
            "uz" => Field3::Uz,
            "sx" => Field3::Sx,
            "sy" => Field3::Sy,
            "sz" => Field3::Sz,
            "sxy" => Field3::Sxy,
            "syz" => Field3::Syz,
            "szx" | "sxz" => Field3::Szx,
            "p1" | "maxprincipal" => Field3::P1,
            "p3" | "minprincipal" => Field3::P3,
            "radial" | "sr" => Field3::Radial,
            "hoop" | "stheta" | "s3" => Field3::Hoop,
            "axial" => Field3::Axial,
            "peeq" | "plasticstrain" => Field3::Peeq,
            "contact" | "contactpressure" => Field3::Contact,
            "mesh" | "none" => Field3::Mesh,
            _ => return None,
        })
    }
    pub fn id(self) -> &'static str {
        match self {
            Field3::VonMises => "vonMises",
            Field3::U => "u",
            Field3::Ux => "ux",
            Field3::Uy => "uy",
            Field3::Uz => "uz",
            Field3::Sx => "sx",
            Field3::Sy => "sy",
            Field3::Sz => "sz",
            Field3::Sxy => "sxy",
            Field3::Syz => "syz",
            Field3::Szx => "szx",
            Field3::P1 => "p1",
            Field3::P3 => "p3",
            Field3::Radial => "radial",
            Field3::Hoop => "hoop",
            Field3::Axial => "axial",
            Field3::Peeq => "peeq",
            Field3::Contact => "contact",
            Field3::Mesh => "mesh",
        }
    }
    pub fn label(self, u: &Units) -> String {
        let (s, l) = (&u.stress, &u.length);
        match self {
            Field3::VonMises => format!("von Mises stress ({s})"),
            Field3::U => format!("Displacement magnitude ({l})"),
            Field3::Ux => format!("X displacement ({l})"),
            Field3::Uy => format!("Y displacement ({l})"),
            Field3::Uz => format!("Z displacement ({l})"),
            Field3::Sx => format!("X normal stress ({s})"),
            Field3::Sy => format!("Y normal stress ({s})"),
            Field3::Sz => format!("Z normal stress ({s})"),
            Field3::Sxy => format!("XY shear stress ({s})"),
            Field3::Syz => format!("YZ shear stress ({s})"),
            Field3::Szx => format!("ZX shear stress ({s})"),
            Field3::P1 => format!("Max principal stress ({s})"),
            Field3::P3 => format!("Min principal stress ({s})"),
            Field3::Radial => format!("Radial stress about Y ({s})"),
            Field3::Hoop => format!("Hoop stress about Y ({s})"),
            Field3::Axial => format!("Axial (Y) stress ({s})"),
            Field3::Peeq => "Equivalent plastic strain".into(),
            Field3::Contact => format!("Contact pressure ({s})"),
            Field3::Mesh => "Mesh".into(),
        }
    }
    pub(super) fn value(self, r: &Results3, i: usize) -> f64 {
        let (d, s, q) = (r.displacement[i], r.stress[i], r.mesh.nodes[i]);
        match self {
            Field3::VonMises => r.von_mises[i],
            Field3::U => (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt(),
            Field3::Ux => d[0],
            Field3::Uy => d[1],
            Field3::Uz => d[2],
            Field3::Sx => s[0],
            Field3::Sy => s[1],
            Field3::Sz => s[2],
            Field3::Sxy => s[3],
            Field3::Syz => s[4],
            Field3::Szx => s[5],
            Field3::P1 => principal3(s)[0],
            Field3::P3 => principal3(s)[2],
            Field3::Radial => cylindrical(s, q).0,
            Field3::Hoop => cylindrical(s, q).1,
            Field3::Axial => cylindrical(s, q).2,
            Field3::Peeq => r.plastic_strain.as_ref().and_then(|v| v.get(i)).copied().unwrap_or(0.0),
            Field3::Contact => r.contact_pressure.as_ref().and_then(|v| v.get(i)).copied().unwrap_or(0.0),
            Field3::Mesh => 0.0,
        }
    }
}

/// A view: unit vector toward the viewer, and the screen's right and up.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Camera {
    v: [f64; 3],
    right: [f64; 3],
    up: [f64; 3],
    pub azimuth: f64,
    pub elevation: f64,
}

impl Camera {
    /// Azimuth about Y from +Z toward +X, elevation above the XZ plane, in degrees.
    pub(crate) fn new(azimuth: f64, elevation: f64) -> Camera {
        let elevation = elevation.clamp(-90.0, 90.0);
        let (a, e) = (azimuth.to_radians(), elevation.to_radians());
        let v = [a.sin() * e.cos(), e.sin(), a.cos() * e.cos()];
        // Horizontal and set by the azimuth alone, so a view straight down stays exact.
        let right = [a.cos(), 0.0, -a.sin()];
        let up = cross3(v, right);
        Camera { v, right, up, azimuth, elevation }
    }
    /// The view `p` asks for, else `stored` (FEA.VIEW3), else the default iso view.
    fn from_params(p: &Value, stored: Option<[f64; 2]>) -> Camera {
        let [a0, e0] = stored.unwrap_or([35.0, 25.0]);
        let preset = match str_param(p, "view").map(str::to_ascii_lowercase).as_deref() {
            Some("front") => Some((0.0, 0.0)),
            Some("back") => Some((180.0, 0.0)),
            Some("right") => Some((90.0, 0.0)),
            Some("left") => Some((-90.0, 0.0)),
            Some("top") => Some((0.0, 90.0)),
            Some("bottom") => Some((0.0, -90.0)),
            _ => None,
        };
        let (a, e) = preset.unwrap_or((
            p.get("azimuth").and_then(Value::as_f64).filter(|x| x.is_finite()).unwrap_or(a0),
            p.get("elevation").and_then(Value::as_f64).filter(|x| x.is_finite()).unwrap_or(e0),
        ));
        Camera::new(a, e)
    }
    fn project(&self, q: [f64; 3]) -> (f64, f64, f64) {
        (dot3(q, self.right), dot3(q, self.up), dot3(q, self.v))
    }
}

fn dot3(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross3(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}
fn norm3(a: [f64; 3]) -> [f64; 3] {
    let l = dot3(a, a).sqrt();
    if l > 0.0 { [a[0] / l, a[1] / l, a[2] / l] } else { [1.0, 0.0, 0.0] }
}
fn sub3(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

/// Sub-triangles of a face (node positions within the face).
pub(super) fn face_tris(n: usize) -> &'static [[usize; 3]] {
    const QUAD: [[usize; 3]; 8] = [[0, 1, 4], [0, 4, 3], [1, 2, 5], [1, 5, 4], [3, 4, 7], [3, 7, 6], [4, 5, 8], [4, 8, 7]];
    const TRI: [[usize; 3]; 4] = [[0, 3, 5], [3, 1, 4], [5, 4, 2], [3, 4, 5]];
    if n == 9 { &QUAD } else { &TRI }
}

/// Outline of a face (node positions, in order).
pub(super) fn face_outline(n: usize) -> &'static [usize] {
    if n == 9 { &[0, 1, 2, 5, 8, 7, 6, 3, 0] } else { &[0, 3, 1, 4, 2, 5, 0] }
}

/// Where the picture goes: to the right of the profile sketch.
fn origin(study: &Study3, size: f64) -> Vec2 {
    let (mut x1, mut y0) = (f64::NEG_INFINITY, f64::INFINITY);
    for q in study.loops.iter().flatten() {
        x1 = x1.max(q[0]);
        y0 = y0.min(q[1]);
    }
    if !x1.is_finite() {
        return Vec2::ZERO;
    }
    Vec2::new(x1 + 0.6 * size, y0)
}

struct DrawFace {
    idx: usize,
    depth: f64,
    tris: Vec<([Vec2; 3], Rgb)>,
    outline: Vec<Vec2>,
}

pub fn run_plot3(s: &mut Session, p: &Value) -> Result<Value> {
    const C: &str = "fea.plot";
    if let Some(st) = p.get("stage") {
        super::solid3::show_stage3(s, st)?;
    }
    let f = fea(s)?;
    let r = f.results3.clone().ok_or_else(|| bad(C, "no 3D results: run fea.solve first"))?;
    let study = f.solid.clone().ok_or_else(|| bad(C, "not a 3D study"))?;
    let units = f.units.clone();
    let field = match str_param(p, "field") {
        Some(n) => Field3::parse(n).ok_or_else(|| bad(C, format!("unknown 3D field `{n}`")))?,
        None => Field3::VonMises,
    };
    let scale = match p.get("deformed") {
        Some(Value::Bool(true)) if r.summary.max_displacement > 0.0 => 0.08 * study.size() / r.summary.max_displacement,
        Some(v) => v.as_f64().filter(|x| x.is_finite() && *x >= 0.0).unwrap_or(0.0),
        None => 0.0,
    };
    let cam = Camera::from_params(p, f.view3);
    let pos: Vec<[f64; 3]> =
        r.mesh.nodes.iter().zip(&r.displacement).map(|(q, d)| [q[0] + scale * d[0], q[1] + scale * d[1], q[2] + scale * d[2]]).collect();
    let vals: Vec<f64> = (0..pos.len()).map(|i| field.value(&r, i)).collect();
    let n_bands = p.get("bands").and_then(Value::as_u64).map(|b| b.clamp(4, 24) as usize).unwrap_or(12);
    let (min, max) = vals.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), v| (a.min(*v), b.max(*v)));
    let bands = Bands { min, max, n: n_bands };
    let edges = bool_or(p, "edges", r.mesh.faces.len() <= 40_000);
    let faces = visible_faces(&r.mesh, &pos, &vals, &bands, &cam, field == Field3::Mesh);
    draw(
        s,
        &study,
        &r,
        &faces,
        &cam,
        &pos,
        edges,
        PlotText { field, units: &units, bands: &bands, scale, legend: bool_or(p, "legend", true), face_labels: bool_or(p, "faceLabels", false) },
    )?;
    Ok(
        json!({ "field": field.id(), "label": field.label(&units), "min": min, "max": max, "bands": n_bands, "deformScale": scale, "view": { "azimuth": cam.azimuth, "elevation": cam.elevation }, "faces": faces.len() }),
    )
}

fn visible_faces(mesh: &Mesh3, pos: &[[f64; 3]], vals: &[f64], bands: &Bands, cam: &Camera, gray: bool) -> Vec<DrawFace> {
    let mut out = Vec::new();
    let mut ntris = 0;
    for (idx, f) in mesh.faces.iter().enumerate() {
        let nodes = &f.nodes;
        let mut tris = Vec::new();
        let mut depth = 0.0;
        for t in face_tris(nodes.len()) {
            let (a, b, c) = (pos[nodes[t[0]]], pos[nodes[t[1]]], pos[nodes[t[2]]]);
            let nrm = cross3(sub3(b, a), sub3(c, a));
            let out_n = norm3([nrm[0] * f.sign, nrm[1] * f.sign, nrm[2] * f.sign]);
            let facing = dot3(out_n, cam.v);
            if facing <= 0.0 {
                continue;
            }
            let v = (vals[nodes[t[0]]] + vals[nodes[t[1]]] + vals[nodes[t[2]]]) / 3.0;
            let base = if gray { Rgb(170, 178, 188) } else { band_color(bands.of(v), bands.n) };
            let shade = 0.55 + 0.45 * facing;
            let col = Rgb((f64::from(base.0) * shade) as u8, (f64::from(base.1) * shade) as u8, (f64::from(base.2) * shade) as u8);
            let pr = |q: [f64; 3]| {
                let (x, y, _) = cam.project(q);
                Vec2::new(x, y)
            };
            depth += cam.project(a).2 + cam.project(b).2 + cam.project(c).2;
            tris.push(([pr(a), pr(b), pr(c)], col));
        }
        if tris.is_empty() {
            continue;
        }
        ntris += tris.len();
        if ntris > MAX_TRIS {
            break;
        }
        let depth = depth / (3.0 * tris.len() as f64);
        let outline = face_outline(nodes.len()).iter().map(|k| {
            let (x, y, _) = cam.project(pos[nodes[*k]]);
            Vec2::new(x, y)
        });
        out.push(DrawFace { idx, depth, tris, outline: outline.collect() });
    }
    out.sort_by(|a, b| a.depth.total_cmp(&b.depth));
    out
}

struct PlotText<'a> {
    field: Field3,
    units: &'a Units,
    bands: &'a Bands,
    scale: f64,
    legend: bool,
    /// Number each visible CAD face of an imported part.
    face_labels: bool,
}

#[allow(clippy::too_many_arguments)]
fn draw(s: &mut Session, study: &Study3, r: &Results3, faces: &[DrawFace], cam: &Camera, pos: &[[f64; 3]], edges: bool, t: PlotText) -> Result<()> {
    erase_drawn(s)?;
    ensure_layers(s)?;
    let size = study.size().max(1e-9);
    // Screen bounds of the undeformed model, to place it beside the sketch.
    let (mut lo, mut hi) = (Vec2::new(f64::INFINITY, f64::INFINITY), Vec2::new(f64::NEG_INFINITY, f64::NEG_INFINITY));
    for q in &r.mesh.nodes {
        let (x, y, _) = cam.project(*q);
        lo = Vec2::new(lo.x.min(x), lo.y.min(y));
        hi = Vec2::new(hi.x.max(x), hi.y.max(y));
    }
    let at = origin(study, size);
    let off = Vec2::new(at.x - lo.x, at.y - lo.y);
    let edge_col = Color::True(Rgb(25, 30, 36));
    let marks = marks3(study, &r.mesh, pos, cam, size);
    let layer = if t.field == Field3::Mesh { MESH_LAYER } else { RESULT_LAYER };
    let mut pen = Pen { s, layer, handles: Vec::new() };
    for f in faces {
        for (tri, c) in &f.tris {
            let [a, b, d] = tri.map(|q| q + off);
            pen.add(Color::True(*c), EntityKind::Solid(Solid { corners: [v3(a), v3(b), v3(d), v3(d)] }))?;
        }
        if edges {
            for w in f.outline.windows(2) {
                pen.line(edge_col, w[0] + off, w[1] + off)?;
            }
        }
        // Markers ride on their face, so nearer faces cover them as they cover the face.
        if let Some(ms) = marks.get(&f.idx) {
            pen.layer = BC_LAYER;
            for m in ms {
                match m {
                    Mark::Tri(c, [a, b, d]) => {
                        pen.add(*c, EntityKind::Solid(Solid { corners: [v3(*a + off), v3(*b + off), v3(*d + off), v3(*d + off)] }))?
                    }
                    Mark::Line(c, a, b) => pen.line(*c, *a + off, *b + off)?,
                }
            }
            pen.layer = layer;
        }
    }
    if t.face_labels {
        // At the middle of each CAD face's visible triangles, drawn over everything.
        let mut at_face: std::collections::BTreeMap<u32, (Vec2, f64)> = std::collections::BTreeMap::new();
        for f in faces {
            let Some(bench_fea::solid::FaceKind::Brep { face }) = r.mesh.faces.get(f.idx).map(|m| m.kind) else { continue };
            let e = at_face.entry(face).or_insert((Vec2::new(0.0, 0.0), 0.0));
            for (tri, _) in &f.tris {
                e.0 += (tri[0] + tri[1] + tri[2]) * (1.0 / 3.0);
                e.1 += 1.0;
            }
        }
        pen.layer = BC_LAYER;
        for (face, (sum, n)) in at_face {
            if n > 0.0 && face != u32::MAX {
                pen.text(sum * (1.0 / n) + off, 0.045 * size, face.to_string(), HAlign::Center, VAlign::Middle)?;
            }
        }
        pen.layer = layer;
    }
    let (w, h) = (hi.x - lo.x, hi.y - lo.y);
    if t.legend && t.field != Field3::Mesh {
        legend(&mut pen, t.bands, Vec2::new(at.x + w + 0.08 * size, at.y), size, &t.field.label(t.units))?;
    }
    if t.legend {
        // Above the picture and the legend beside it, whichever is taller.
        let legend_h = if t.field == Field3::Mesh { 0.0 } else { 0.07 * size * t.bands.n as f64 + 0.06 * size };
        title3(&mut pen, study, r, &t, Vec2::new(at.x, at.y + h.max(legend_h) + 0.06 * size), size)?;
    }
    let handles = std::mem::take(&mut pen.handles);
    let f = fea_mut(s)?;
    f.drawn = handles;
    Ok(())
}

fn v3(p: Vec2) -> Vec3 {
    Vec3::new(p.x, p.y, 0.0)
}

fn title3(pen: &mut Pen, study: &Study3, r: &Results3, t: &PlotText, at: Vec2, size: f64) -> Result<()> {
    let sm = &r.summary;
    let u = t.units;
    let th = 0.026 * size;
    let sweep = match (&study.part, study.sweep) {
        (Some(_), _) => "imported part, quadratic tetrahedra".to_string(),
        (None, bench_fea::solid::Sweep::Extrude { depth, layers }) => format!("extruded {} {} in {layers} layers", trim(depth), u.length),
        (None, bench_fea::solid::Sweep::Revolve { angle, segments }) => format!("revolved {}° about Y in {segments} segments", trim(angle)),
    };
    let line1 = format!("{} - 3D solid, {sweep} - {}", study.name, study.material.name);
    if t.field == Field3::Mesh {
        // A mesh picture has no results to quote: its size and quality.
        let n_el = r.mesh.elements.len() + r.mesh.tets.len();
        let kind = if r.mesh.tets.is_empty() { "quadratic wedges" } else { "quadratic tetrahedra" };
        let line2 = format!("Mesh: {} nodes, {n_el} {kind}", r.mesh.nodes.len());
        let quality = r.mesh.warnings.iter().find(|w| w.starts_with("mesh quality")).cloned().unwrap_or_default();
        pen.text(Vec2::new(at.x, at.y + th * 1.8), th * 1.25, line1, HAlign::Left, VAlign::Bottom)?;
        return pen.text(at, th, format!("{line2}   {quality}"), HAlign::Left, VAlign::Bottom);
    }
    let sf = sm.safety_factor.map(|f| format!("   Safety factor (yield) {f:.2}")).unwrap_or_default();
    let (peak, peak_at, basis) = sm.judged_peak();
    let line2 = format!(
        "Peak von Mises {} {} at ({}, {}, {}) ({basis})   Max displacement {} {}{}",
        fmt(peak),
        u.stress,
        fmt(peak_at[0]),
        fmt(peak_at[1]),
        fmt(peak_at[2]),
        fmt(sm.max_displacement),
        u.length,
        sf
    );
    let def = if t.scale > 0.0 { format!("   Deformed x{}", fmt(t.scale)) } else { String::new() };
    let kind = if r.mesh.tets.is_empty() { "quadratic wedges" } else { "quadratic tetrahedra" };
    let line3 = format!("{}{}   {} nodes, {} {kind}   {}", t.field.label(u), def, sm.nodes, sm.elements, sm.convergence.short());
    pen.text(Vec2::new(at.x, at.y + th * 3.6), th * 1.25, line1, HAlign::Left, VAlign::Bottom)?;
    pen.text(Vec2::new(at.x, at.y + th * 1.8), th, line2, HAlign::Left, VAlign::Bottom)?;
    pen.text(at, th, line3, HAlign::Left, VAlign::Bottom)
}

enum Mark {
    Tri(Color, [Vec2; 3]),
    Line(Color, Vec2, Vec2),
}

/// Support glyphs (green) and load arrows (magenta), keyed by the face they sit on, in screen
/// coordinates before the picture's offset.
fn marks3(study: &Study3, mesh: &Mesh3, pos: &[[f64; 3]], cam: &Camera, size: f64) -> std::collections::HashMap<usize, Vec<Mark>> {
    let mut out: std::collections::HashMap<usize, Vec<Mark>> = std::collections::HashMap::new();
    let dtol = study.size().max(1e-12) * 1e-5;
    let m = 0.02 * size;
    let scr = |q: [f64; 3]| {
        let (x, y, _) = cam.project(q);
        Vec2::new(x, y)
    };
    let centre = |f: &bench_fea::solid::Face| pos[f.nodes[if f.nodes.len() == 9 { 4 } else { 3 }]];
    let normal = |f: &bench_fea::solid::Face| {
        let k = f.nodes.len();
        let (a, b, c) = (pos[f.nodes[0]], pos[f.nodes[if k == 9 { 2 } else { 1 }]], pos[f.nodes[if k == 9 { 6 } else { 2 }]]);
        let n = cross3(sub3(b, a), sub3(c, a));
        norm3([n[0] * f.sign, n[1] * f.sign, n[2] * f.sign])
    };
    // A face for every node, for supports that pick nodes rather than faces.
    let mut face_of = vec![usize::MAX; mesh.nodes.len()];
    for (fi, f) in mesh.faces.iter().enumerate() {
        for k in &f.nodes {
            if face_of[*k] == usize::MAX || dot3(normal(f), cam.v) > 0.0 {
                face_of[*k] = fi;
            }
        }
    }
    let green = Color::True(Rgb(60, 200, 90));
    for sup in &study.supports {
        let faces = select_faces(mesh, &sup.at, dtol);
        let spots: Vec<(usize, [f64; 3])> = if faces.is_empty() {
            let hit = select_nodes(mesh, &sup.at, dtol);
            (0..hit.len()).filter(|i| hit[*i] && face_of[*i] != usize::MAX).map(|i| (face_of[i], pos[i])).collect()
        } else {
            faces.iter().map(|fi| (*fi, centre(&mesh.faces[*fi]))).collect()
        };
        for (fi, q) in decimate(spots, 30) {
            let c = scr(q);
            out.entry(fi).or_default().push(Mark::Tri(green, [c, c + Vec2::new(m * 0.5, -m), c + Vec2::new(-m * 0.5, -m)]));
        }
    }
    let magenta = Color::True(Rgb(235, 70, 200));
    for l in &study.loads {
        let (at, dir): (_, Box<dyn Fn([f64; 3]) -> [f64; 3]>) = match l {
            Load3::Pressure { at, p, .. } => {
                let sg = if *p >= 0.0 { -1.0 } else { 1.0 };
                (at, Box::new(move |n: [f64; 3]| [n[0] * sg, n[1] * sg, n[2] * sg]))
            }
            Load3::Traction { at, t, .. } | Load3::Force { at, f: t, .. } => {
                let d = norm3(*t);
                (at, Box::new(move |_| d))
            }
            Load3::Body { .. } => continue,
        };
        for fi in decimate(select_faces(mesh, at, dtol), 40) {
            let f = &mesh.faces[fi];
            let (c, n) = (centre(f), normal(f));
            let d = dir(n);
            let len = 2.4 * m;
            let pulls = dot3(d, n) > 0.0;
            let tail = if pulls { c } else { [c[0] - d[0] * len, c[1] - d[1] * len, c[2] - d[2] * len] };
            let tip = if pulls { [c[0] + d[0] * len, c[1] + d[1] * len, c[2] + d[2] * len] } else { c };
            let (t2, p2) = (scr(tail), scr(tip));
            let e = out.entry(fi).or_default();
            e.push(Mark::Line(magenta, t2, p2));
            let dd = p2 - t2;
            if dd.len() > 0.0 {
                let u = dd * (1.0 / dd.len());
                let nn = Vec2::new(-u.y, u.x);
                e.push(Mark::Line(magenta, p2, p2 - u * (m * 0.7) + nn * (m * 0.35)));
                e.push(Mark::Line(magenta, p2, p2 - u * (m * 0.7) - nn * (m * 0.35)));
            }
        }
    }
    out
}

/// A number without float noise or trailing zeros.
fn trim(x: f64) -> String {
    let s = format!("{x:.4}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::Camera;

    fn near3(a: [f64; 3], b: [f64; 3]) -> bool {
        a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-12)
    }

    #[test]
    fn the_named_top_view_looks_straight_down() {
        // Was elevation 89.9: a 0.1° tilt in every top-view plot and report.
        let c = Camera::from_params(&json!({"view": "top"}), None);
        assert_eq!(c.elevation, 90.0);
        assert!(near3(c.v, [0.0, 1.0, 0.0]) && near3(c.right, [1.0, 0.0, 0.0]) && near3(c.up, [0.0, 0.0, -1.0]));
        // Straight down keeps the azimuth's turn instead of collapsing the screen axes.
        let c = Camera::new(90.0, 90.0);
        assert!(near3(c.right, [0.0, 0.0, -1.0]) && near3(c.up, [-1.0, 0.0, 0.0]), "{:?} {:?}", c.right, c.up);
        assert_eq!(Camera::new(0.0, -120.0).elevation, -90.0);
    }
}
