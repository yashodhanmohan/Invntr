//! STEP import for analysis.
//!
//! [`read_step`] reads the solids of a STEP file with SolidCraft's B-rep kernel and gives each as
//! a [`Part`]: a closed triangle surface (vertices shared, so every edge bounds exactly two
//! triangles) whose triangles remember the B-rep face they lie on, and a list of those faces with
//! their area, centroid and (planar faces) normal, so supports and loads can name "face 12".
//!
//! The output is plain data: `forgecraft-fea` meshes it into elements without knowing about the
//! kernel.

#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

/// Largest STEP text read (bytes).
pub const MAX_STEP_BYTES: usize = 256 << 20;
/// Most surface triangles of one part.
pub const MAX_TRIANGLES: usize = 2_000_000;

/// One B-rep face of a part.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FaceInfo {
    /// Its index: the `face` of the triangles on it.
    pub index: u32,
    pub area: f64,
    pub centroid: [f64; 3],
    /// Unit outward normal when the face is planar.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub normal: Option<[f64; 3]>,
}

/// A solid as a closed, face-tagged triangle surface.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Part {
    pub name: String,
    pub positions: Vec<[f64; 3]>,
    /// Counter-clockwise seen from outside.
    pub triangles: Vec<[u32; 3]>,
    /// The B-rep face of each triangle.
    pub tri_face: Vec<u32>,
    pub faces: Vec<FaceInfo>,
    /// The B-rep volume (exact, not the facets').
    pub volume: f64,
    /// The file's colour for it (RGB 0..1), if it gave one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<[f32; 3]>,
}

/// What a read found: the parts, the file's own warnings and the units note.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Import {
    pub parts: Vec<Part>,
    pub warnings: Vec<String>,
}

/// Read the solids of STEP text. `chord`: the most a facet may stand off the true surface (in
/// the file's length unit, millimetres for SolidCraft's kernel).
pub fn read_step(text: &str, chord: f64) -> Result<Import, String> {
    read(text, chord, true)
}

/// [`read_step`] for looking at: solids that are not closed (surface models, faces the kernel
/// left out) come in too.
pub fn read_step_for_view(text: &str, chord: f64) -> Result<Import, String> {
    read(text, chord, false)
}

fn read(text: &str, chord: f64, closed_only: bool) -> Result<Import, String> {
    if text.len() > MAX_STEP_BYTES {
        return Err(format!("the STEP file is larger than {} MB", MAX_STEP_BYTES >> 20));
    }
    if !(chord.is_finite() && chord > 0.0) {
        return Err("the facet tolerance must be a positive number".into());
    }
    let imp = solidcraft_kernel::step_import(text).map_err(|e| format!("STEP: {e}"))?;
    let mut parts = Vec::new();
    let mut warnings = imp.warnings.clone();
    for (k, b) in imp.bodies.iter().enumerate() {
        let name = if b.name.is_empty() { format!("Body {}", k + 1) } else { b.name.clone() };
        let m = match b.body.mesh(&solidcraft_kernel::MeshTolerance::chord(chord)) {
            Ok(m) => m,
            Err(e) => {
                warnings.push(format!("{name}: not meshed ({e})"));
                continue;
            }
        };
        let volume = if closed_only { b.body.volume_at(chord * 1e-2).unwrap_or(0.0) } else { 0.0 };
        match part_from_mesh(&name, &m, volume, closed_only) {
            Ok(mut p) => {
                p.color = b.color;
                parts.push(p);
            }
            Err(e) => warnings.push(format!("{name}: {e}")),
        }
    }
    if parts.is_empty() {
        return Err(if warnings.is_empty() {
            "the STEP file holds no solid".into()
        } else {
            format!("no solid could be read: {}", warnings.join("; "))
        });
    }
    Ok(Import { parts, warnings })
}

/// Weld the display mesh's vertices (it repeats them along face boundaries for shading) and
/// check the surface is closed.
fn part_from_mesh(name: &str, m: &solidcraft_geom::Mesh, volume: f64, closed_only: bool) -> Result<Part, String> {
    if m.triangles.len() > MAX_TRIANGLES {
        return Err(format!("{} surface triangles; the limit is {MAX_TRIANGLES}", m.triangles.len()));
    }
    if m.tri_face.len() != m.triangles.len() {
        return Err("the surface has triangles without a face".into());
    }
    // By value: −0.0 and 0.0 are one position.
    let key = |p: &solidcore_record::Vec3| [(p.x + 0.0).to_bits(), (p.y + 0.0).to_bits(), (p.z + 0.0).to_bits()];
    let mut ids: HashMap<[u64; 3], u32> = HashMap::new();
    let mut positions = Vec::new();
    let mut remap = Vec::with_capacity(m.positions.len());
    for p in &m.positions {
        if !(p.x.is_finite() && p.y.is_finite() && p.z.is_finite()) {
            return Err("the surface has a non-finite vertex".into());
        }
        let id = *ids.entry(key(p)).or_insert_with(|| {
            positions.push([p.x, p.y, p.z]);
            (positions.len() - 1) as u32
        });
        remap.push(id);
    }
    let mut triangles = Vec::with_capacity(m.triangles.len());
    let mut tri_face = Vec::with_capacity(m.triangles.len());
    for (t, f) in m.triangles.iter().zip(&m.tri_face) {
        let v = [0, 1, 2].map(|i| t.get(i).and_then(|&k| remap.get(k as usize)).copied());
        let [Some(a), Some(b), Some(c)] = v else { return Err("a triangle refers to a missing vertex".into()) };
        if a == b || b == c || a == c {
            continue;
        }
        triangles.push([a, b, c]);
        tri_face.push(*f);
    }
    // Closed and consistently oriented: each directed edge is matched by its reverse.
    let mut uses: HashMap<(u32, u32), i32> = HashMap::new();
    for t in &triangles {
        for e in 0..3 {
            let (a, b) = (t[e], t[(e + 1) % 3]);
            *uses.entry((a, b)).or_default() += 1;
            *uses.entry((b, a)).or_default() -= 1;
        }
    }
    let open = uses.values().filter(|n| **n != 0).count() / 2;
    if open > 0 && closed_only {
        return Err(format!("the surface is not closed ({open} open edges)"));
    }
    let faces = face_info(&positions, &triangles, &tri_face);
    Ok(Part { name: name.to_string(), positions, triangles, tri_face, faces, volume, color: None })
}

fn face_info(p: &[[f64; 3]], tris: &[[u32; 3]], tri_face: &[u32]) -> Vec<FaceInfo> {
    // Per face: area, area-weighted centroid, area-weighted normal and whether every facet
    // shares it (planar).
    let mut acc: std::collections::BTreeMap<u32, (f64, [f64; 3], [f64; 3], Vec<[f64; 3]>)> = Default::default();
    for (t, f) in tris.iter().zip(tri_face) {
        let [a, b, c] = t.map(|i| p.get(i as usize).copied().unwrap_or([0.0; 3]));
        let u = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
        let v = [c[0] - a[0], c[1] - a[1], c[2] - a[2]];
        let n = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
        let area = 0.5 * (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
        let e = acc.entry(*f).or_default();
        e.0 += area;
        for k in 0..3 {
            e.1[k] += area * (a[k] + b[k] + c[k]) / 3.0;
            e.2[k] += 0.5 * n[k];
        }
        if area > 0.0 {
            e.3.push(n.map(|x| x / (2.0 * area)));
        }
    }
    acc.into_iter()
        .map(|(index, (area, c, n, normals))| {
            let len = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
            let unit = (len > 0.0).then(|| n.map(|x| x / len));
            let planar = unit.filter(|u| normals.iter().all(|m| m[0] * u[0] + m[1] * u[1] + m[2] * u[2] > 1.0 - 1e-9));
            FaceInfo { index, area, centroid: if area > 0.0 { c.map(|x| x / area) } else { c }, normal: planar }
        })
        .collect()
}

/// STEP text of a sample part made with the kernel: a 100 × 40 × 10 plate with a Ø12 hole
/// through it at (80, 20) — for trying 3D analysis without a CAD file, and for tests.
pub fn sample_bracket_step() -> Result<String, String> {
    use solidcore_record::Vec3;
    let plate = solidcraft_kernel::box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(100.0, 40.0, 10.0)).map_err(|e| e.to_string())?;
    let pin = solidcraft_kernel::cylinder(Vec3::new(80.0, 20.0, -1.0), Vec3::new(0.0, 0.0, 1.0), 6.0, 12.0).map_err(|e| e.to_string())?;
    let body =
        solidcraft_kernel::boolean(&plate, &pin, solidcraft_kernel::BoolOp::Cut).map_err(|e| e.to_string())?.ok_or("the hole removed everything")?;
    solidcraft_kernel::step_export(&[&body], "ForgeCraft sample").map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests;
