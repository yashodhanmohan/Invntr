//! CAD.VIEW: a STEP file drawn as a shaded 3D picture in the drawing.
//!
//! The file's solids are read with the CAD kernel (`forgecraft-cad`), their surfaces projected
//! along a view direction, back faces culled, sorted far to near (the painter's algorithm), shaded
//! by how squarely they face the viewer and drawn as 2D solids in each body's colour, with the
//! edges between CAD faces as lines. The picture lives on the `CAD-VIEW` layer; the next view
//! replaces it. Nothing is meshed for analysis, so whole assemblies can be looked at.

use bench_draft_color::{Color, Rgb};
use bench_draft_doc::{Common, EntityKind, Solid};
use bench_draft_geom::{Vec2, Vec3};
use serde_json::{Value, json};

use super::{CommandSpec, bad, bool_or, str_param};
use crate::{Result, Session};

/// The layer the picture is drawn on.
pub const VIEW_LAYER: &str = "CAD-VIEW";
/// Most triangles one picture draws.
const MAX_TRIS: usize = 1_500_000;

pub fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec::new("cad.view", "View CAD File in 3D", run_view)
            .menu(&["Analyze", "3D", "View CAD File…"])
            .params("{path: STEP file (absolute) | step: STEP text | sample: true, azimuth? (35), elevation? (25) | view?: front|back|left|right|top|bottom|iso, up?: \"z\" (default) | \"y\", chord? (facet tolerance; default 1/2000 of the size), edges?: bool (CAD face edges, default true), origin?: [x, y]} → draws the solids shaded on layer CAD-VIEW (replacing the last view); parts, triangles drawn")
            .noundo(),
    ]
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

fn unit(a: [f64; 3]) -> [f64; 3] {
    let l = dot(a, a).sqrt();
    if l > 0.0 { a.map(|x| x / l) } else { a }
}

/// Toward the viewer, and the screen's right and up, for a model whose `up` axis is up.
fn camera(p: &Value) -> ([f64; 3], [f64; 3], [f64; 3], f64, f64) {
    let preset = match str_param(p, "view").map(str::to_ascii_lowercase).as_deref() {
        Some("front") => Some((0.0, 0.0)),
        Some("back") => Some((180.0, 0.0)),
        Some("right") => Some((90.0, 0.0)),
        Some("left") => Some((-90.0, 0.0)),
        Some("top") => Some((0.0, 90.0)),
        Some("bottom") => Some((0.0, -90.0)),
        Some("iso") => Some((45.0, 35.264)),
        _ => None,
    };
    let (a, e) = preset.unwrap_or((
        p.get("azimuth").and_then(Value::as_f64).filter(|x| x.is_finite()).unwrap_or(35.0),
        p.get("elevation").and_then(Value::as_f64).filter(|x| x.is_finite()).unwrap_or(25.0),
    ));
    let e = e.clamp(-90.0, 90.0);
    let (ar, er) = (a.to_radians(), e.to_radians());
    let z_up = !matches!(str_param(p, "up").map(str::to_ascii_lowercase).as_deref(), Some("y"));
    // In a Z-up frame the azimuth turns about Z from −Y (front) toward +X. The screen's right is
    // horizontal and set by the azimuth alone, so straight down (top, bottom) stays exact.
    let (v, right) = if z_up {
        ([ar.sin() * er.cos(), -ar.cos() * er.cos(), er.sin()], [ar.cos(), ar.sin(), 0.0])
    } else {
        ([ar.sin() * er.cos(), er.sin(), ar.cos() * er.cos()], [ar.cos(), 0.0, -ar.sin()])
    };
    let up = cross(v, right);
    (v, right, up, a, e)
}

fn run_view(s: &mut Session, p: &Value) -> Result<Value> {
    const C: &str = "cad.view";
    let text = if bool_or(p, "sample", false) {
        bench_forge_cad::sample_bracket_step().map_err(|e| bad(C, e))?
    } else if let Some(t) = str_param(p, "step") {
        t.to_string()
    } else if let Some(path) = str_param(p, "path") {
        let meta = std::fs::metadata(path).map_err(|e| bad(C, format!("cannot read {path}: {e}")))?;
        if meta.len() > bench_forge_cad::MAX_STEP_BYTES as u64 {
            return Err(bad(C, format!("{path} is larger than {} MB", bench_forge_cad::MAX_STEP_BYTES >> 20)));
        }
        String::from_utf8_lossy(&std::fs::read(path).map_err(|e| bad(C, format!("cannot read {path}: {e}")))?).into_owned()
    } else {
        return Err(bad(C, "`path` (a STEP file), `step` (its text) or `sample: true` is required"));
    };
    // A coarse read for the size, unless the facet tolerance is given.
    let chord = match p.get("chord").and_then(Value::as_f64) {
        Some(c) if c.is_finite() && c > 0.0 => c,
        Some(_) => return Err(bad(C, "`chord` must be a positive number")),
        None => {
            let coarse = bench_forge_cad::read_step_for_view(&text, 10.0).map_err(|e| bad(C, e))?;
            (size_of(&coarse.parts) / 2000.0).max(1e-6)
        }
    };
    let imp = bench_forge_cad::read_step_for_view(&text, chord).map_err(|e| bad(C, e))?;
    let (v, right, up, az, el) = camera(p);
    let edges = bool_or(p, "edges", true);
    // Visible triangles: (depth, corners on screen, colour, edges to draw).
    struct Tri {
        depth: f64,
        pts: [Vec2; 3],
        col: Rgb,
        lines: Vec<(Vec2, Vec2)>,
    }
    let mut tris: Vec<Tri> = Vec::new();
    let mut total = 0usize;
    for part in &imp.parts {
        let base = part.color.map(|c| c.map(|x| f64::from(x.clamp(0.0, 1.0)))).unwrap_or([0.72, 0.74, 0.77]);
        // Edges between CAD faces: shared by triangles of different faces.
        let mut by_edge: std::collections::HashMap<(u32, u32), Vec<u32>> = std::collections::HashMap::new();
        if edges {
            for (t, f) in part.triangles.iter().zip(&part.tri_face) {
                for e in 0..3 {
                    let (a, b) = (t[e], t[(e + 1) % 3]);
                    by_edge.entry((a.min(b), a.max(b))).or_default().push(*f);
                }
            }
        }
        let pt = |i: u32| part.positions.get(i as usize).copied().unwrap_or([0.0; 3]);
        let scr = |q: [f64; 3]| Vec2::new(dot(q, right), dot(q, up));
        for (t, f) in part.triangles.iter().zip(&part.tri_face) {
            total += 1;
            let [a, b, c] = t.map(pt);
            let n = unit(cross([b[0] - a[0], b[1] - a[1], b[2] - a[2]], [c[0] - a[0], c[1] - a[1], c[2] - a[2]]));
            let facing = dot(n, v);
            if facing <= 0.0 {
                continue;
            }
            let shade = 0.35 + 0.65 * facing;
            let col = Rgb((255.0 * base[0] * shade) as u8, (255.0 * base[1] * shade) as u8, (255.0 * base[2] * shade) as u8);
            let mut lines = Vec::new();
            if edges {
                for e in 0..3 {
                    let (x, y) = (t[e], t[(e + 1) % 3]);
                    let on = by_edge.get(&(x.min(y), x.max(y)));
                    if on.is_none_or(|fs| fs.iter().any(|g| g != f)) {
                        lines.push((scr(pt(x)), scr(pt(y))));
                    }
                }
            }
            tris.push(Tri { depth: (dot(a, v) + dot(b, v) + dot(c, v)) / 3.0, pts: [scr(a), scr(b), scr(c)], col, lines });
        }
    }
    if tris.len() > MAX_TRIS {
        return Err(bad(C, format!("{} visible triangles; the limit is {MAX_TRIS}: use a larger `chord`", tris.len())));
    }
    tris.sort_by(|x, y| x.depth.total_cmp(&y.depth));
    // Replace the last view.
    let doc = s.doc_mut()?;
    let old: Vec<_> = doc.model.iter().filter(|e| e.common.layer == VIEW_LAYER).map(|e| e.handle).collect();
    for h in old {
        doc.remove_entity(h);
    }
    if doc.ensure_layer(VIEW_LAYER)
        && let Some(l) = doc.layers.iter_mut().find(|l| l.name == VIEW_LAYER)
    {
        l.color = Color::Index(8);
    }
    let off = p.get("origin").and_then(super::point_value).unwrap_or(Vec2::new(0.0, 0.0));
    let model = bench_draft_doc::Space::Model;
    let v3 = |q: Vec2| Vec3::new(q.x + off.x, q.y + off.y, 0.0);
    let edge = Color::True(Rgb(30, 34, 40));
    let mut drawn = 0usize;
    for t in &tris {
        let common = Common { layer: VIEW_LAYER.into(), color: Color::True(t.col), ..Common::default() };
        let [a, b, c] = t.pts.map(v3);
        doc.add(&model, common, EntityKind::Solid(Solid { corners: [a, b, c, c] }))?;
        drawn += 1;
        for (x, y) in &t.lines {
            let common = Common { layer: VIEW_LAYER.into(), color: edge, ..Common::default() };
            doc.add(&model, common, EntityKind::Line(bench_draft_doc::Line { a: v3(*x), b: v3(*y) }))?;
        }
    }
    Ok(json!({
        "parts": imp.parts.len(),
        "names": imp.parts.iter().map(|q| q.name.clone()).take(50).collect::<Vec<_>>(),
        "triangles": total, "drawn": drawn, "chord": chord,
        "view": { "azimuth": az, "elevation": el },
        "warnings": imp.warnings.iter().take(20).collect::<Vec<_>>(),
    }))
}

fn size_of(parts: &[bench_forge_cad::Part]) -> f64 {
    let (mut lo, mut hi) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
    for q in parts.iter().flat_map(|p| p.positions.iter()) {
        for k in 0..3 {
            lo[k] = lo[k].min(q[k]);
            hi[k] = hi[k].max(q[k]);
        }
    }
    if lo[0] > hi[0] { 1.0 } else { ((hi[0] - lo[0]).powi(2) + (hi[1] - lo[1]).powi(2) + (hi[2] - lo[2]).powi(2)).sqrt() }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
    use serde_json::json;

    use super::VIEW_LAYER;
    use crate::Session;

    fn near3(a: [f64; 3], b: [f64; 3]) -> bool {
        a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-12)
    }

    #[test]
    fn named_top_and_bottom_views_look_straight_down() {
        // Round 1 replay (UC-FORGE-03): the top view was tilted to 89.9°, 0.17 mm off on a 450 mm part.
        let (v, right, up, _, e) = super::camera(&json!({"view": "top"}));
        assert_eq!(e, 90.0);
        assert!(near3(v, [0.0, 0.0, 1.0]) && near3(right, [1.0, 0.0, 0.0]) && near3(up, [0.0, 1.0, 0.0]), "{v:?} {right:?} {up:?}");
        let (v, right, up, _, e) = super::camera(&json!({"view": "bottom"}));
        assert_eq!(e, -90.0);
        assert!(near3(v, [0.0, 0.0, -1.0]) && near3(right, [1.0, 0.0, 0.0]) && near3(up, [0.0, -1.0, 0.0]), "{v:?} {right:?} {up:?}");
        // Straight down keeps the azimuth's turn; the reported elevation is the one drawn.
        let (v, right, _, _, e) = super::camera(&json!({"azimuth": 90, "elevation": 120}));
        assert_eq!(e, 90.0);
        assert!(near3(v, [0.0, 0.0, 1.0]) && near3(right, [0.0, 1.0, 0.0]), "{v:?} {right:?}");
        let (v, right, up, _, _) = super::camera(&json!({"view": "top", "up": "y"}));
        assert!(near3(v, [0.0, 1.0, 0.0]) && near3(right, [1.0, 0.0, 0.0]) && near3(up, [0.0, 0.0, -1.0]), "{v:?} {right:?} {up:?}");
    }

    fn on_layer(s: &Session) -> usize {
        s.doc().unwrap().model.iter().filter(|e| e.common.layer == VIEW_LAYER).count()
    }

    #[test]
    fn a_step_part_is_drawn_and_the_next_view_replaces_it() {
        let mut s = { crate::register_alone(); Session::new() };
        let r = s.execute("cad.view", &json!({"sample": true})).unwrap();
        assert_eq!(r["parts"], 1);
        let first = on_layer(&s);
        assert!(first > 100, "{first} entities");
        // From above only the top faces face the viewer: fewer triangles, and none left over.
        let r = s.execute("cad.view", &json!({"sample": true, "view": "top"})).unwrap();
        assert!(r["drawn"].as_u64().unwrap() < r["triangles"].as_u64().unwrap() / 2, "{r}");
        assert!(on_layer(&s) < first);
        assert!(s.execute("cad.view", &json!({"step": "not a step file"})).is_err());
        assert!(s.execute("cad.view", &json!({})).is_err());
    }
}
