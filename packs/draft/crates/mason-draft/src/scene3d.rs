//! `site.scene`: the site as a 3D scene (`.glb`): the plot as the ground, every placed item as a
//! solid of its footprint from its base level to its top, coloured by kind. The drawing's plan
//! (x, y) lies on the ground and heights go up (glTF's Y), in the drawing's units.

use bench_draft_doc::Drawing;
use bench_mason_scene::catalog::Kind;
use bench_mason_scene::site;
use bench_scene::{Lines, Mesh, Scene};
use serde_json::{Value, json};

use super::site::doc_units;
use super::{CommandSpec, bad, str_param};
use crate::{Result, Session};

pub fn specs() -> Vec<CommandSpec> {
    vec![CommandSpec::new("site.scene", "Site Scene (3D)", run).menu(&["Site", "Site Scene (3D)"]).params("{path: file.glb} → {path, items, triangles, bounds}: the plot and every placed item as solids, heights from each item's base and height").noundo()]
}

fn color(k: Kind) -> [u8; 3] {
    match k {
        Kind::Building => [196, 200, 210],
        Kind::Machine => [230, 150, 60],
        Kind::Storage => [90, 150, 210],
        Kind::Handling => [240, 205, 70],
        Kind::Yard => [180, 175, 160],
        Kind::Containment => [150, 120, 190],
        #[allow(unreachable_patterns)]
        _ => [170, 170, 170],
    }
}

/// glTF is Y up: the plan's (x, y) at height h becomes (x, h, -y).
fn at(p: bench_draft_geom::Vec2, h: f64) -> [f32; 3] {
    [p.x as f32, h as f32, -p.y as f32]
}

/// A prism over a closed outline (fan-triangulated top and bottom: footprints are convex).
fn prism(m: &mut Mesh, outline: &[bench_draft_geom::Vec2], z0: f64, z1: f64, c: [u8; 3], edges: &mut Lines) {
    let n = outline.len();
    if n < 3 {
        return;
    }
    // Wind the outline counter-clockwise in plan so faces face out.
    let area: f64 = (0..n).map(|i| outline[i].x * outline[(i + 1) % n].y - outline[(i + 1) % n].x * outline[i].y).sum();
    let pts: Vec<_> = if area >= 0.0 { outline.to_vec() } else { outline.iter().rev().copied().collect() };
    for i in 1..n - 1 {
        m.tri([at(pts[0], z1), at(pts[i + 1], z1), at(pts[i], z1)], [c; 3]);
        m.tri([at(pts[0], z0), at(pts[i], z0), at(pts[i + 1], z0)], [c; 3]);
    }
    let side = [((f32::from(c[0])) * 0.85) as u8, ((f32::from(c[1])) * 0.85) as u8, ((f32::from(c[2])) * 0.85) as u8];
    for i in 0..n {
        let (a, b) = (pts[i], pts[(i + 1) % n]);
        m.quad([at(a, z0), at(a, z1), at(b, z1), at(b, z0)], [side; 4]);
        for (p, q) in [(at(a, z1), at(b, z1)), (at(a, z0), at(b, z0))] {
            edges.positions.push(p);
            edges.positions.push(q);
        }
    }
}

pub fn site_scene(d: &Drawing) -> std::result::Result<Scene, String> {
    let upm = site::units_per_metre(d);
    let mut scene = Scene::new("site", doc_units(d));
    let mut ground = Mesh::new("plot");
    let mut lines = Lines { name: "edges".into(), positions: vec![], color: [40, 44, 50] };
    if let Some((_, b)) = site::boundary(d) {
        let mut ignore = Lines::default();
        prism(&mut ground, &b, -0.05 * upm, 0.0, [170, 200, 150], &mut ignore);
        for i in 0..b.len() {
            lines.positions.push(at(b[i], 0.01 * upm));
            lines.positions.push(at(b[(i + 1) % b.len()], 0.01 * upm));
        }
    }
    let mut solids = Mesh::new("items");
    for it in site::items(d) {
        let (z0, z1) = (it.base * upm, (it.base + it.height.max(0.1)) * upm);
        prism(&mut solids, &it.footprint, z0, z1, color(it.kind), &mut lines);
    }
    scene.meshes.push(ground);
    scene.meshes.push(solids);
    scene.lines.push(lines);
    Ok(scene)
}

fn run(s: &mut Session, p: &Value) -> Result<Value> {
    const C: &str = "site.scene";
    let path = str_param(p, "path").ok_or_else(|| bad(C, "pass {path: file.glb}"))?.to_string();
    let d = s.doc()?;
    let items = site::items(d).len();
    let scene = site_scene(d).map_err(|e| bad(C, e))?;
    let bytes = scene.to_glb().map_err(|e| bad(C, e.to_string()))?;
    std::fs::write(&path, bytes).map_err(|e| bad(C, format!("cannot write {path}: {e}")))?;
    let (lo, hi) = scene.bounds().unwrap_or(([0.0; 3], [0.0; 3]));
    Ok(json!({"path": path, "items": items, "triangles": scene.triangle_count(), "bounds_min": lo, "bounds_max": hi}))
}
