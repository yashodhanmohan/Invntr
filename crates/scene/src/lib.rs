//! 3D scenes for Bench results.
//!
//! A [`Scene`] is what an instrument hands a person to look at: triangle meshes with a colour per
//! vertex, line sets (edges, outlines), an optional colour legend, and the length unit. It is
//! written as glTF 2.0 binary (`.glb`), so any 3D tool opens it, and read back with the `gltf`
//! crate.
//!
//! Conventions (glTF 2.0 spec): Y is up, colours in `COLOR_0` are linear RGBA (this module takes
//! and gives sRGB and converts), triangles wind counter-clockwise. Coordinates are in the scene's
//! `unit` (glTF says metres; the unit is recorded in `asset.extras` and in each viewer's legend,
//! and no scaling is applied, so a reading and the picture agree number for number).
//!
//! The file is deterministic: the same scene gives the same bytes (`bench replay` compares them).

use serde_json::{Map, Value, json};
use std::fmt;

/// An sRGB colour, 0-255 per channel.
pub type Rgb = [u8; 3];

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Mesh {
    pub name: String,
    pub positions: Vec<[f32; 3]>,
    pub normals: Vec<[f32; 3]>,
    pub colors: Vec<Rgb>,
    /// Triangles, three indices each.
    pub indices: Vec<u32>,
    /// The surface's material (glTF metallic-roughness). None: a plain matte surface, which is
    /// also what result colours (a legend) are drawn with.
    pub finish: Option<Finish>,
}

/// A glTF metallic-roughness finish: `metallic` 0 (paint, plastic) to 1 (bare metal), `roughness`
/// 0 (mirror) to 1 (chalk).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Finish {
    pub metallic: f32,
    pub roughness: f32,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Lines {
    pub name: String,
    /// Segments: two points each.
    pub positions: Vec<[f32; 3]>,
    pub color: Rgb,
}

/// What the colours mean: a field from `min` to `max` in `unit`, shown in `bands` steps.
#[derive(Clone, Debug, PartialEq)]
pub struct Legend {
    pub title: String,
    pub unit: String,
    pub min: f64,
    pub max: f64,
    pub bands: u32,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Scene {
    pub name: String,
    /// Length unit of the coordinates ("mm", "m", "Å", ...).
    pub unit: String,
    pub meshes: Vec<Mesh>,
    pub lines: Vec<Lines>,
    pub legend: Option<Legend>,
}

#[derive(Debug)]
pub struct SceneError(pub String);

impl fmt::Display for SceneError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for SceneError {}

type Result<T> = std::result::Result<T, SceneError>;

fn err(s: impl Into<String>) -> SceneError {
    SceneError(s.into())
}

// ---------------------------------------------------------------------------------------------
// Colour

fn to_linear(c: u8) -> f32 {
    let s = f32::from(c) / 255.0;
    if s <= 0.04045 { s / 12.92 } else { ((s + 0.055) / 1.055).powf(2.4) }
}

fn to_srgb(l: f32) -> u8 {
    let l = l.clamp(0.0, 1.0);
    let s = if l <= 0.003_130_8 { l * 12.92 } else { 1.055 * l.powf(1.0 / 2.4) - 0.055 };
    (s * 255.0).round().clamp(0.0, 255.0) as u8
}

/// The banded blue-cyan-green-yellow-red scale of the FEA plots: `t` in 0..=1, `bands` steps.
pub fn band_color(t: f64, bands: u32) -> Rgb {
    let t = if t.is_finite() { t.clamp(0.0, 1.0) } else { 0.0 };
    let b = f64::from(bands.max(2));
    let k = ((t * b).floor().min(b - 1.0)) / (b - 1.0);
    // Piecewise-linear jet-like ramp through five stops.
    const STOPS: [(f64, [f64; 3]); 5] = [(0.0, [0.10, 0.15, 0.75]), (0.25, [0.05, 0.65, 0.95]), (0.5, [0.20, 0.80, 0.30]), (0.75, [0.95, 0.85, 0.10]), (1.0, [0.85, 0.12, 0.10])];
    let mut c = STOPS[4].1;
    for w in STOPS.windows(2) {
        let (a, b) = (w[0], w[1]);
        if k <= b.0 {
            let f = (k - a.0) / (b.0 - a.0);
            c = [a.1[0] + f * (b.1[0] - a.1[0]), a.1[1] + f * (b.1[1] - a.1[1]), a.1[2] + f * (b.1[2] - a.1[2])];
            break;
        }
    }
    [(c[0] * 255.0).round() as u8, (c[1] * 255.0).round() as u8, (c[2] * 255.0).round() as u8]
}

// ---------------------------------------------------------------------------------------------
// Building blocks

fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

fn normalize(v: [f32; 3]) -> [f32; 3] {
    let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    if l > 0.0 { [v[0] / l, v[1] / l, v[2] / l] } else { [0.0, 0.0, 1.0] }
}

impl Mesh {
    pub fn new(name: &str) -> Mesh {
        Mesh { name: name.into(), ..Default::default() }
    }

    /// A flat-shaded triangle (its own three vertices).
    pub fn tri(&mut self, p: [[f32; 3]; 3], c: [Rgb; 3]) {
        let n = normalize(cross(sub(p[1], p[0]), sub(p[2], p[0])));
        let base = self.positions.len() as u32;
        for i in 0..3 {
            self.positions.push(p[i]);
            self.normals.push(n);
            self.colors.push(c[i]);
        }
        self.indices.extend_from_slice(&[base, base + 1, base + 2]);
    }

    pub fn quad(&mut self, p: [[f32; 3]; 4], c: [Rgb; 4]) {
        self.tri([p[0], p[1], p[2]], [c[0], c[1], c[2]]);
        self.tri([p[0], p[2], p[3]], [c[0], c[2], c[3]]);
    }

    pub fn triangle_count(&self) -> usize {
        self.indices.len() / 3
    }
}

/// A 2D triangle mesh (x, y; one colour per node) made solid between z0 and z1: top, bottom and the
/// side walls on its boundary edges (edges only one triangle uses). Coordinates stay as given:
/// the model's x and y, its thickness along z.
pub fn extrude(name: &str, nodes: &[[f64; 2]], tris: &[[usize; 3]], colors: &[Rgb], z0: f64, z1: f64) -> Result<(Mesh, Lines)> {
    let mut m = Mesh::new(name);
    let mut edges: std::collections::BTreeMap<(usize, usize), u32> = Default::default();
    let p = |i: usize, z: f64| -> Result<[f32; 3]> {
        let n = nodes.get(i).ok_or_else(|| err(format!("triangle refers to node {i}, past the {} nodes", nodes.len())))?;
        Ok([n[0] as f32, n[1] as f32, z as f32])
    };
    let col = |i: usize| colors.get(i).copied().unwrap_or([200, 200, 200]);
    for t in tris {
        let [a, b, c] = *t;
        // Keep the top counter-clockwise seen from +z.
        let (pa, pb, pc) = (p(a, z1)?, p(b, z1)?, p(c, z1)?);
        let ccw = (pb[0] - pa[0]) * (pc[1] - pa[1]) - (pb[1] - pa[1]) * (pc[0] - pa[0]) >= 0.0;
        let (b, c) = if ccw { (b, c) } else { (c, b) };
        m.tri([p(a, z1)?, p(b, z1)?, p(c, z1)?], [col(a), col(b), col(c)]);
        m.tri([p(a, z0)?, p(c, z0)?, p(b, z0)?], [col(a), col(c), col(b)]);
        for (u, v) in [(a, b), (b, c), (c, a)] {
            *edges.entry((u.min(v), u.max(v))).or_insert(0) += 1;
        }
        let _ = (pa, pb, pc);
    }
    let mut outline = Lines { name: format!("{name} outline"), positions: vec![], color: [30, 34, 40] };
    // Walls on boundary edges; their winding follows the triangle they bound.
    for t in tris {
        let [a, b, c] = *t;
        let (pa, pb, pc) = (p(a, z1)?, p(b, z1)?, p(c, z1)?);
        let ccw = (pb[0] - pa[0]) * (pc[1] - pa[1]) - (pb[1] - pa[1]) * (pc[0] - pa[0]) >= 0.0;
        let (b, c) = if ccw { (b, c) } else { (c, b) };
        for (u, v) in [(a, b), (b, c), (c, a)] {
            if edges.get(&(u.min(v), u.max(v))) == Some(&1) {
                m.quad([p(u, z0)?, p(v, z0)?, p(v, z1)?, p(u, z1)?], [col(u), col(v), col(v), col(u)]);
                for z in [z0, z1] {
                    outline.positions.push(p(u, z)?);
                    outline.positions.push(p(v, z)?);
                }
            }
        }
    }
    Ok((m, outline))
}

/// A UV sphere (ball-and-stick atoms).
pub fn sphere(m: &mut Mesh, c: [f32; 3], r: f32, color: Rgb, rings: u32, segments: u32) {
    let (rings, segments) = (rings.max(3), segments.max(3));
    let pt = |i: u32, j: u32| {
        let th = std::f32::consts::PI * i as f32 / rings as f32;
        let ph = 2.0 * std::f32::consts::PI * j as f32 / segments as f32;
        let n = [th.sin() * ph.cos(), th.cos(), th.sin() * ph.sin()];
        ([c[0] + r * n[0], c[1] + r * n[1], c[2] + r * n[2]], n)
    };
    for i in 0..rings {
        for j in 0..segments {
            let q = [pt(i, j), pt(i + 1, j), pt(i + 1, j + 1), pt(i, j + 1)];
            let base = m.positions.len() as u32;
            for (p, n) in q {
                m.positions.push(p);
                m.normals.push(n);
                m.colors.push(color);
            }
            m.indices.extend_from_slice(&[base, base + 2, base + 1, base, base + 3, base + 2]);
        }
    }
}

/// A capped cylinder from `a` to `b` (bonds, sticks).
pub fn cylinder(m: &mut Mesh, a: [f32; 3], b: [f32; 3], r: f32, color: Rgb, segments: u32) {
    let axis = normalize(sub(b, a));
    let helper = if axis[0].abs() < 0.9 { [1.0, 0.0, 0.0] } else { [0.0, 1.0, 0.0] };
    let u = normalize(cross(axis, helper));
    let v = cross(axis, u);
    let segments = segments.max(3);
    for j in 0..segments {
        let t0 = 2.0 * std::f32::consts::PI * j as f32 / segments as f32;
        let t1 = 2.0 * std::f32::consts::PI * (j + 1) as f32 / segments as f32;
        let dir = |t: f32| [u[0] * t.cos() + v[0] * t.sin(), u[1] * t.cos() + v[1] * t.sin(), u[2] * t.cos() + v[2] * t.sin()];
        let (d0, d1) = (dir(t0), dir(t1));
        let at = |p: [f32; 3], d: [f32; 3]| [p[0] + r * d[0], p[1] + r * d[1], p[2] + r * d[2]];
        let base = m.positions.len() as u32;
        for (p, n) in [(at(a, d0), d0), (at(b, d0), d0), (at(b, d1), d1), (at(a, d1), d1)] {
            m.positions.push(p);
            m.normals.push(n);
            m.colors.push(color);
        }
        m.indices.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
    }
}

/// An axis-aligned box from `lo` to `hi` (buildings, machines, bounding boxes).
pub fn cuboid(m: &mut Mesh, lo: [f32; 3], hi: [f32; 3], color: Rgb) {
    let [x0, y0, z0] = lo;
    let [x1, y1, z1] = hi;
    let c = [color; 4];
    m.quad([[x0, y0, z1], [x1, y0, z1], [x1, y1, z1], [x0, y1, z1]], c);
    m.quad([[x0, y1, z0], [x1, y1, z0], [x1, y0, z0], [x0, y0, z0]], c);
    m.quad([[x0, y0, z0], [x1, y0, z0], [x1, y0, z1], [x0, y0, z1]], c);
    m.quad([[x1, y1, z0], [x0, y1, z0], [x0, y1, z1], [x1, y1, z1]], c);
    m.quad([[x1, y0, z0], [x1, y1, z0], [x1, y1, z1], [x1, y0, z1]], c);
    m.quad([[x0, y1, z0], [x0, y0, z0], [x0, y0, z1], [x0, y1, z1]], c);
}

impl Scene {
    pub fn new(name: &str, unit: &str) -> Scene {
        Scene { name: name.into(), unit: unit.into(), ..Default::default() }
    }

    /// Axis-aligned bounds of every point, or None for an empty scene.
    pub fn bounds(&self) -> Option<([f32; 3], [f32; 3])> {
        let pts = self.meshes.iter().flat_map(|m| m.positions.iter()).chain(self.lines.iter().flat_map(|l| l.positions.iter()));
        let mut lo = [f32::INFINITY; 3];
        let mut hi = [f32::NEG_INFINITY; 3];
        let mut any = false;
        for p in pts {
            any = true;
            for k in 0..3 {
                lo[k] = lo[k].min(p[k]);
                hi[k] = hi[k].max(p[k]);
            }
        }
        any.then_some((lo, hi))
    }

    pub fn triangle_count(&self) -> usize {
        self.meshes.iter().map(Mesh::triangle_count).sum()
    }

    // -----------------------------------------------------------------------------------------
    // glTF binary out

    pub fn to_glb(&self) -> Result<Vec<u8>> {
        let mut bin: Vec<u8> = vec![];
        let mut views = vec![];
        let mut accessors = vec![];
        let mut meshes = vec![];
        let mut nodes = vec![];
        // Materials 0 and 1 are the matte vertex colour and the line; each distinct finish adds one
        // (none added when no mesh has a finish, so older scenes keep their bytes).
        let mut finishes: Vec<Finish> = vec![];
        let align = |bin: &mut Vec<u8>| {
            while bin.len() % 4 != 0 {
                bin.push(0);
            }
        };
        let mut view = |bin: &mut Vec<u8>, bytes: &[u8], target: u32| -> usize {
            align(bin);
            let off = bin.len();
            bin.extend_from_slice(bytes);
            views.push(json!({"buffer": 0, "byteOffset": off, "byteLength": bytes.len(), "target": target}));
            views.len() - 1
        };
        let f32s = |v: &[[f32; 3]]| -> Vec<u8> { v.iter().flat_map(|p| p.iter().flat_map(|x| x.to_le_bytes())).collect() };
        let minmax = |v: &[[f32; 3]]| {
            let mut lo = [f32::INFINITY; 3];
            let mut hi = [f32::NEG_INFINITY; 3];
            for p in v {
                for k in 0..3 {
                    lo[k] = lo[k].min(p[k]);
                    hi[k] = hi[k].max(p[k]);
                }
            }
            (lo.to_vec(), hi.to_vec())
        };
        for m in &self.meshes {
            if m.positions.is_empty() {
                continue;
            }
            if m.normals.len() != m.positions.len() || m.colors.len() != m.positions.len() {
                return Err(err(format!("mesh {}: positions, normals and colours differ in length", m.name)));
            }
            if m.indices.iter().any(|&i| i as usize >= m.positions.len()) {
                return Err(err(format!("mesh {}: an index is past its vertices", m.name)));
            }
            let (lo, hi) = minmax(&m.positions);
            let vp = view(&mut bin, &f32s(&m.positions), 34962);
            accessors.push(json!({"bufferView": vp, "componentType": 5126, "count": m.positions.len(), "type": "VEC3", "min": lo, "max": hi}));
            let ap = accessors.len() - 1;
            let vn = view(&mut bin, &f32s(&m.normals), 34962);
            accessors.push(json!({"bufferView": vn, "componentType": 5126, "count": m.normals.len(), "type": "VEC3"}));
            let an = accessors.len() - 1;
            // Linear colour as 16-bit normalised channels: 8 bits lose the dark shades.
            let cols: Vec<u8> = m.colors.iter().flat_map(|c| [lin16(c[0]), lin16(c[1]), lin16(c[2]), u16::MAX]).flat_map(|v| v.to_le_bytes()).collect();
            let vc = view(&mut bin, &cols, 34962);
            accessors.push(json!({"bufferView": vc, "componentType": 5123, "normalized": true, "count": m.colors.len(), "type": "VEC4"}));
            let ac = accessors.len() - 1;
            let idx: Vec<u8> = m.indices.iter().flat_map(|i| i.to_le_bytes()).collect();
            let vi = view(&mut bin, &idx, 34963);
            accessors.push(json!({"bufferView": vi, "componentType": 5125, "count": m.indices.len(), "type": "SCALAR"}));
            let ai = accessors.len() - 1;
            let material = match m.finish {
                None => 0,
                Some(f) => {
                    let k = finishes.iter().position(|g| *g == f).unwrap_or_else(|| {
                        finishes.push(f);
                        finishes.len() - 1
                    });
                    2 + k
                }
            };
            meshes.push(json!({"name": m.name, "primitives": [{"attributes": {"POSITION": ap, "NORMAL": an, "COLOR_0": ac}, "indices": ai, "mode": 4, "material": material}]}));
            nodes.push(json!({"name": m.name, "mesh": meshes.len() - 1}));
        }
        for l in &self.lines {
            if l.positions.len() < 2 {
                continue;
            }
            let (lo, hi) = minmax(&l.positions);
            let vp = view(&mut bin, &f32s(&l.positions), 34962);
            accessors.push(json!({"bufferView": vp, "componentType": 5126, "count": l.positions.len(), "type": "VEC3", "min": lo, "max": hi}));
            let ap = accessors.len() - 1;
            let c = l.color;
            meshes.push(json!({"name": l.name, "extras": {"color": [c[0], c[1], c[2]]}, "primitives": [{"attributes": {"POSITION": ap}, "mode": 1, "material": 1}]}));
            nodes.push(json!({"name": l.name, "mesh": meshes.len() - 1}));
        }
        align(&mut bin);
        let mut asset = Map::new();
        asset.insert("version".into(), json!("2.0"));
        asset.insert("generator".into(), json!("bench-scene"));
        let mut extras = Map::new();
        extras.insert("unit".into(), json!(self.unit));
        extras.insert("name".into(), json!(self.name));
        if let Some(lg) = &self.legend {
            extras.insert("legend".into(), json!({"title": lg.title, "unit": lg.unit, "min": lg.min, "max": lg.max, "bands": lg.bands}));
        }
        asset.insert("extras".into(), Value::Object(extras));
        let node_ids: Vec<usize> = (0..nodes.len()).collect();
        let mut materials = vec![
            json!({"name": "vertex colour", "pbrMetallicRoughness": {"baseColorFactor": [1.0, 1.0, 1.0, 1.0], "metallicFactor": 0.0, "roughnessFactor": 0.9}, "doubleSided": true}),
            json!({"name": "line", "pbrMetallicRoughness": {"baseColorFactor": [0.05, 0.05, 0.06, 1.0], "metallicFactor": 0.0, "roughnessFactor": 1.0}, "extras": {"unlit": true}}),
        ];
        for f in &finishes {
            materials.push(json!({"name": format!("finish m{:.2} r{:.2}", f.metallic, f.roughness), "pbrMetallicRoughness": {"baseColorFactor": [1.0, 1.0, 1.0, 1.0], "metallicFactor": f.metallic, "roughnessFactor": f.roughness}, "doubleSided": true}));
        }
        let doc = json!({
            "asset": asset,
            "scene": 0,
            "scenes": [{"name": self.name, "nodes": node_ids}],
            "nodes": nodes,
            "meshes": meshes,
            "materials": materials,
            "accessors": accessors,
            "bufferViews": views,
            "buffers": [{"byteLength": bin.len()}],
        });
        let mut js = serde_json::to_vec(&doc).map_err(|e| err(e.to_string()))?;
        while js.len() % 4 != 0 {
            js.push(b' ');
        }
        let total = 12 + 8 + js.len() + 8 + bin.len();
        let mut out = Vec::with_capacity(total);
        out.extend_from_slice(b"glTF");
        out.extend_from_slice(&2u32.to_le_bytes());
        out.extend_from_slice(&(total as u32).to_le_bytes());
        out.extend_from_slice(&(js.len() as u32).to_le_bytes());
        out.extend_from_slice(b"JSON");
        out.extend_from_slice(&js);
        out.extend_from_slice(&(bin.len() as u32).to_le_bytes());
        out.extend_from_slice(b"BIN\0");
        out.extend_from_slice(&bin);
        Ok(out)
    }

    // -----------------------------------------------------------------------------------------
    // glTF binary in

    /// Reads a `.glb` (any glTF 2.0 file with triangles or lines, ours or another tool's).
    pub fn from_glb(bytes: &[u8]) -> Result<Scene> {
        let (doc, buffers, _) = gltf::import_slice(bytes).map_err(|e| err(format!("not a glTF file: {e}")))?;
        // Our unit, name and legend sit in asset.extras.
        let ex: Value = serde_json::from_slice::<Value>(gltf_json_chunk(bytes).unwrap_or(&[])).ok().map(|v| v["asset"]["extras"].clone()).unwrap_or(Value::Null);
        let mut scene = Scene::new(ex["name"].as_str().unwrap_or(""), ex["unit"].as_str().unwrap_or(""));
        if let Some(lg) = ex.get("legend").filter(|l| l.is_object()) {
            scene.legend = Some(Legend {
                title: lg["title"].as_str().unwrap_or("").into(),
                unit: lg["unit"].as_str().unwrap_or("").into(),
                min: lg["min"].as_f64().unwrap_or(0.0),
                max: lg["max"].as_f64().unwrap_or(1.0),
                bands: lg["bands"].as_u64().unwrap_or(12) as u32,
            });
        }
        for mesh in doc.meshes() {
            let line_color: Option<Rgb> = mesh
                .extras()
                .as_ref()
                .and_then(|r| serde_json::from_str::<Value>(r.get()).ok())
                .and_then(|v| v["color"].as_array().map(|a| [a[0].as_u64().unwrap_or(0) as u8, a[1].as_u64().unwrap_or(0) as u8, a[2].as_u64().unwrap_or(0) as u8]));
            for prim in mesh.primitives() {
                let reader = prim.reader(|b| buffers.get(b.index()).map(|d| &d.0[..]));
                let pos: Vec<[f32; 3]> = reader.read_positions().map(|p| p.collect()).unwrap_or_default();
                match prim.mode() {
                    gltf::mesh::Mode::Triangles => {
                        let n = pos.len();
                        let normals: Vec<[f32; 3]> = reader.read_normals().map(|p| p.collect()).unwrap_or_else(|| vec![[0.0, 0.0, 1.0]; n]);
                        let colors: Vec<Rgb> = reader
                            .read_colors(0)
                            .map(|c| c.into_rgba_f32().map(|c| [to_srgb(c[0]), to_srgb(c[1]), to_srgb(c[2])]).collect())
                            .unwrap_or_else(|| vec![[200, 200, 200]; n]);
                        let indices: Vec<u32> = reader.read_indices().map(|i| i.into_u32().collect()).unwrap_or_else(|| (0..n as u32).collect());
                        // Ours: material 0 is matte; another file's material counts as a finish when it
                        // is not the default (glTF's default is metallic 1, roughness 1).
                        let finish = match prim.material().index() {
                            None | Some(0) => None,
                            Some(_) => {
                                let p = prim.material().pbr_metallic_roughness();
                                Some(Finish { metallic: p.metallic_factor(), roughness: p.roughness_factor() })
                            }
                        };
                        scene.meshes.push(Mesh { name: mesh.name().unwrap_or("").into(), positions: pos, normals, colors, indices, finish });
                    }
                    gltf::mesh::Mode::Lines => {
                        scene.lines.push(Lines { name: mesh.name().unwrap_or("").into(), positions: pos, color: line_color.unwrap_or([30, 34, 40]) });
                    }
                    _ => {}
                }
            }
        }
        Ok(scene)
    }
}

fn lin16(c: u8) -> u16 {
    // sRGB in, linear out as a normalised 16-bit channel (glTF COLOR_0 is linear).
    (to_linear(c) * 65535.0).round() as u16
}

fn gltf_json_chunk(bytes: &[u8]) -> Option<&[u8]> {
    if bytes.get(0..4)? != b"glTF" {
        return None;
    }
    let len = u32::from_le_bytes(bytes.get(12..16)?.try_into().ok()?) as usize;
    bytes.get(20..20 + len)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn square() -> (Vec<[f64; 2]>, Vec<[usize; 3]>) {
        (vec![[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]], vec![[0, 1, 2], [0, 2, 3]])
    }

    #[test]
    fn an_extruded_square_is_a_closed_box() {
        let (n, t) = square();
        let (m, o) = extrude("plate", &n, &t, &[[255, 0, 0]; 4], 0.0, 2.0).unwrap();
        // 2 top + 2 bottom + 4 walls x 2 triangles.
        assert_eq!(m.triangle_count(), 12);
        assert_eq!(o.positions.len(), 4 * 2 * 2);
        let mut s = Scene::new("t", "mm");
        s.meshes.push(m);
        assert_eq!(s.bounds().unwrap(), ([0.0, 0.0, 0.0], [10.0, 10.0, 2.0]));
        // Outward normals: the top faces look up.
        let top = s.meshes[0].normals[0];
        assert!(top[2] > 0.99, "{top:?}");
    }

    #[test]
    fn glb_round_trips_through_the_gltf_crate() {
        let (n, t) = square();
        let (m, o) = extrude("plate", &n, &t, &[[10, 120, 240], [10, 120, 240], [250, 20, 20], [250, 20, 20]], 0.0, 1.5).unwrap();
        let mut s = Scene::new("round trip", "mm");
        s.meshes.push(m.clone());
        s.lines.push(o.clone());
        s.legend = Some(Legend { title: "von Mises".into(), unit: "MPa".into(), min: 0.0, max: 78.8, bands: 12 });
        let bytes = s.to_glb().unwrap();
        assert_eq!(&bytes[0..4], b"glTF");
        assert_eq!(bytes, s.to_glb().unwrap(), "deterministic");
        let back = Scene::from_glb(&bytes).unwrap();
        assert_eq!(back.unit, "mm");
        assert_eq!(back.name, "round trip");
        assert_eq!(back.legend, s.legend);
        assert_eq!(back.meshes[0].positions, m.positions);
        assert_eq!(back.meshes[0].indices, m.indices);
        // Colours survive the linear round trip exactly.
        for (a, b) in back.meshes[0].colors.iter().zip(&m.colors) {
            for k in 0..3 {
                assert!((i32::from(a[k]) - i32::from(b[k])).abs() <= 0, "{a:?} {b:?}");
            }
        }
        assert_eq!(back.lines[0].positions, o.positions);
        assert_eq!(back.lines[0].color, o.color);
    }

    #[test]
    fn bad_input_is_an_error_not_a_panic() {
        assert!(extrude("x", &[[0.0, 0.0]], &[[0, 1, 2]], &[], 0.0, 1.0).is_err());
        assert!(Scene::from_glb(b"not a file").is_err());
        let mut s = Scene::new("x", "m");
        s.meshes.push(Mesh { name: "bad".into(), positions: vec![[0.0; 3]], normals: vec![], colors: vec![], indices: vec![0], finish: None });
        assert!(s.to_glb().is_err());
    }

    #[test]
    fn primitives_have_the_expected_size() {
        let mut m = Mesh::new("atoms");
        sphere(&mut m, [0.0; 3], 1.0, [200, 200, 200], 8, 12);
        cylinder(&mut m, [0.0; 3], [0.0, 0.0, 2.0], 0.2, [100, 100, 100], 12);
        cuboid(&mut m, [0.0; 3], [1.0, 2.0, 3.0], [50, 50, 50]);
        let mut s = Scene::new("p", "Å");
        s.meshes.push(m);
        let (lo, hi) = s.bounds().unwrap();
        assert!((lo[0] + 1.0).abs() < 1e-5 && (hi[2] - 3.0).abs() < 1e-5, "{lo:?} {hi:?}");
        assert!(Scene::from_glb(&s.to_glb().unwrap()).is_ok());
    }

    #[test]
    fn finishes_round_trip_and_leave_matte_scenes_alone() {
        let mut a = Mesh::new("steel");
        cuboid(&mut a, [0.0; 3], [1.0; 3], [180, 180, 185]);
        let mut plain = Scene::new("p", "m");
        plain.meshes.push(a.clone());
        let before = plain.to_glb().unwrap();
        assert!(!String::from_utf8_lossy(&before).contains("finish m"), "no finish material without a finish");
        a.finish = Some(Finish { metallic: 1.0, roughness: 0.35 });
        let mut b = Mesh::new("paint");
        cuboid(&mut b, [2.0; 3], [3.0; 3], [200, 60, 20]);
        b.finish = Some(Finish { metallic: 0.0, roughness: 0.5 });
        let mut c = b.clone();
        c.name = "paint 2".into();
        let mut s = Scene::new("f", "m");
        s.meshes.extend([a, b, c]);
        let back = Scene::from_glb(&s.to_glb().unwrap()).unwrap();
        assert_eq!(back.meshes[0].finish, Some(Finish { metallic: 1.0, roughness: 0.35 }));
        assert_eq!(back.meshes[1].finish, Some(Finish { metallic: 0.0, roughness: 0.5 }));
        assert_eq!(back.meshes[2].finish, back.meshes[1].finish);
        assert_eq!(Scene::from_glb(&before).unwrap().meshes[0].finish, None);
    }

    #[test]
    fn bands_run_from_blue_to_red() {
        let lo = band_color(0.0, 12);
        let hi = band_color(1.0, 12);
        assert!(lo[2] > lo[0] && hi[0] > hi[2]);
        assert_eq!(band_color(f64::NAN, 12), lo);
    }
}
