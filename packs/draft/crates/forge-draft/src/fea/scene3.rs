//! A 3D result as a scene for an interactive viewport: every boundary triangle of the (deformed)
//! mesh with its outward normal and band colour, the element face edges, and what the legend
//! needs. The colours are the 2D plot's ([`super::plot3`]): a triangle takes the band of the
//! mean of its corner values, so the viewport and `fea.plot` show the same picture. Positions are
//! relative to `center` and in `f32`, ready for a GPU; nothing here touches one.

use bench_fea::solid::Results3;

use super::plot::{Bands, band_color};
use super::plot3::{Field3, face_outline, face_tris};
use super::{Units, bad, fea};
use crate::{Result, Session};

/// Most triangles one scene holds (as many as one 3D plot draws).
pub const MAX_TRIS: usize = 300_000;

/// One colour band of the legend.
#[derive(Clone, Debug, PartialEq)]
pub struct LegendBand {
    pub from: f64,
    pub to: f64,
    pub rgb: [u8; 3],
}

/// The legend of a scene: the field's label and its bands, lowest first.
#[derive(Clone, Debug, PartialEq)]
pub struct Legend3 {
    pub label: String,
    pub bands: Vec<LegendBand>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Scene3 {
    /// Three corners per triangle, relative to `center`.
    pub positions: Vec<[f32; 3]>,
    /// The outward unit normal of each corner's triangle (flat shading).
    pub normals: Vec<[f32; 3]>,
    /// The band colour of each corner's triangle.
    pub colors: Vec<[u8; 3]>,
    /// Element face outlines, as segments relative to `center`.
    pub edges: Vec<[[f32; 3]; 2]>,
    /// The middle of the drawn shape's bounding box, in model units.
    pub center: [f64; 3],
    /// Half the bounding box's diagonal: a sphere around `center` holding the whole shape.
    pub radius: f64,
    /// The field shown (`None` for the plain mesh).
    pub legend: Option<Legend3>,
    /// Study name, field and peak, for a caption.
    pub title: String,
    /// Triangles left out past [`MAX_TRIS`].
    pub truncated: bool,
}

/// The drawing's 3D results as a scene: `field` as `fea.plot` names it (von Mises by default),
/// on the shape deformed by `deform` (0 for none; `None`: 8% of the size per the largest
/// displacement, as `deformed: true` plots), with element edges when `edges`.
pub fn scene3(s: &Session, field: Option<&str>, deform: Option<f64>, edges: bool) -> Result<Scene3> {
    const C: &str = "fea.view3";
    let f = fea(s)?;
    let r = f.results3.clone().ok_or_else(|| bad(C, "no 3D results: run fea.solve on a 3D study first"))?;
    let study = f.solid.as_ref().ok_or_else(|| bad(C, "not a 3D study"))?;
    let field = match field {
        Some(n) => Field3::parse(n).ok_or_else(|| bad(C, format!("unknown 3D field `{n}`")))?,
        None => Field3::VonMises,
    };
    let scale = match deform {
        Some(d) if d.is_finite() && d >= 0.0 => d,
        Some(_) => 0.0,
        None if r.summary.max_displacement > 0.0 => 0.08 * study.size() / r.summary.max_displacement,
        None => 0.0,
    };
    Ok(build(&r, field, scale, edges, &f.units, &study.name))
}

fn build(r: &Results3, field: Field3, scale: f64, edges: bool, units: &Units, name: &str) -> Scene3 {
    let pos: Vec<[f64; 3]> =
        r.mesh.nodes.iter().zip(&r.displacement).map(|(q, d)| [q[0] + scale * d[0], q[1] + scale * d[1], q[2] + scale * d[2]]).collect();
    let vals: Vec<f64> = (0..pos.len()).map(|i| field.value(r, i)).map(|v| if v.is_finite() { v } else { 0.0 }).collect();
    let (min, max) = vals.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), v| (a.min(*v), b.max(*v)));
    let bands = Bands { min, max, n: 12 };
    let gray = field == Field3::Mesh;
    // The box around the faces actually drawn.
    let (mut lo, mut hi) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
    for f in &r.mesh.faces {
        for n in &f.nodes {
            if let Some(q) = pos.get(*n) {
                for k in 0..3 {
                    lo[k] = lo[k].min(q[k]);
                    hi[k] = hi[k].max(q[k]);
                }
            }
        }
    }
    if !lo[0].is_finite() {
        return Scene3::default();
    }
    let center = [(lo[0] + hi[0]) / 2.0, (lo[1] + hi[1]) / 2.0, (lo[2] + hi[2]) / 2.0];
    let radius = 0.5 * ((hi[0] - lo[0]).powi(2) + (hi[1] - lo[1]).powi(2) + (hi[2] - lo[2]).powi(2)).sqrt();
    let rel = |q: [f64; 3]| [(q[0] - center[0]) as f32, (q[1] - center[1]) as f32, (q[2] - center[2]) as f32];
    let mut sc = Scene3 { center, radius, ..Scene3::default() };
    'faces: for f in &r.mesh.faces {
        let nodes = &f.nodes;
        let at = |k: usize| nodes.get(k).and_then(|n| pos.get(*n)).copied();
        for t in face_tris(nodes.len()) {
            if sc.positions.len() / 3 >= MAX_TRIS {
                sc.truncated = true;
                break 'faces;
            }
            let (Some(a), Some(b), Some(c)) = (at(t[0]), at(t[1]), at(t[2])) else { continue };
            let n = cross(sub(b, a), sub(c, a));
            let len = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
            if !(len > 0.0 && len.is_finite()) {
                continue;
            }
            let nrm = [(n[0] * f.sign / len) as f32, (n[1] * f.sign / len) as f32, (n[2] * f.sign / len) as f32];
            let v = t.iter().filter_map(|k| nodes.get(*k).and_then(|n| vals.get(*n))).sum::<f64>() / 3.0;
            let rgb = if gray { bench_draft_color::Rgb(170, 178, 188) } else { band_color(bands.of(v), bands.n) };
            for q in [a, b, c] {
                sc.positions.push(rel(q));
                sc.normals.push(nrm);
                sc.colors.push([rgb.0, rgb.1, rgb.2]);
            }
        }
        if edges {
            let ol = face_outline(nodes.len());
            for w in ol.windows(2) {
                if let (Some(a), Some(b)) = (at(w[0]), at(w[1])) {
                    sc.edges.push([rel(a), rel(b)]);
                }
            }
        }
    }
    if !gray {
        let step = if bands.n > 0 && max > min { (max - min) / bands.n as f64 } else { 0.0 };
        sc.legend = Some(Legend3 {
            label: field.label(units),
            bands: (0..bands.n.max(1))
                .map(|k| {
                    let c = band_color(k, bands.n);
                    LegendBand { from: min + step * k as f64, to: min + step * (k + 1) as f64, rgb: [c.0, c.1, c.2] }
                })
                .collect(),
        });
    }
    sc.title = format!("{} - {} (min {}, max {})", name, field.label(units), super::plot::fmt(min), super::plot::fmt(max));
    sc
}

fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
    use serde_json::json;

    use super::*;

    /// A 60 × 20 × 10 block (extruded), fixed at one end, pulled down at the other.
    fn block() -> Session {
        let mut s = { crate::register_alone(); Session::new() };
        s.execute("pline", &json!({"vertices": [[0, 0], [60, 0], [60, 20], [0, 20]], "closed": true})).unwrap();
        s.execute("fea.study", &json!({"meshSize": 5, "material": "steel"})).unwrap();
        s.execute("fea.extrude", &json!({"depth": 10, "layers": 2})).unwrap();
        s.execute("fea.support", &json!({"segment": [[0, 0], [0, 20]]})).unwrap();
        s.execute("fea.load", &json!({"type": "force", "segment": [[60, 0], [60, 20]], "f": [0, -1000, 0]})).unwrap();
        s.execute("fea.solve", &json!({"plot": false})).unwrap();
        s
    }

    #[test]
    fn a_block_scene_is_closed_banded_and_faces_outward() {
        let s = block();
        let sc = scene3(&s, None, Some(0.0), true).unwrap();
        let tris = sc.positions.len() / 3;
        assert!(tris > 100 && sc.positions.len() == sc.normals.len() && sc.normals.len() == sc.colors.len(), "{tris}");
        assert!(!sc.truncated && !sc.edges.is_empty());
        // The box: centre (30, 10, 5), radius half the diagonal of 60 × 20 × 10.
        assert!((sc.center[0] - 30.0).abs() < 1e-9 && (sc.center[1] - 10.0).abs() < 1e-9 && (sc.center[2] - 5.0).abs() < 1e-9);
        assert!((sc.radius - 0.5 * (3600.0f64 + 400.0 + 100.0).sqrt()).abs() < 1e-9);
        // Convex: every outward normal points away from the centre (positions are relative to it).
        for (k, n) in sc.normals.iter().enumerate().step_by(3) {
            let p = sc.positions[k..k + 3].iter().fold([0.0f32; 3], |m, q| [m[0] + q[0] / 3.0, m[1] + q[1] / 3.0, m[2] + q[2] / 3.0]);
            assert!(p[0] * n[0] + p[1] * n[1] + p[2] * n[2] > 0.0, "triangle {} faces inward", k / 3);
            assert!(((n[0] * n[0] + n[1] * n[1] + n[2] * n[2]) - 1.0).abs() < 1e-5);
        }
        // Every colour is one of the legend's bands; the extreme bands are used.
        let lg = sc.legend.as_ref().unwrap();
        assert_eq!(lg.bands.len(), 12);
        assert!(lg.label.contains("von Mises"), "{}", lg.label);
        for c in &sc.colors {
            assert!(lg.bands.iter().any(|b| b.rgb == *c), "{c:?}");
        }
        assert!(sc.colors.contains(&lg.bands[11].rgb), "the peak band shows");
    }

    /// The viewport's orbit (FEA.VIEW3) is the view later plots and reports use.
    #[test]
    fn the_stored_view_drives_the_next_plot() {
        let mut s = block();
        let v = s.execute("fea.view3", &json!({"azimuth": 450, "elevation": 120})).unwrap();
        assert_eq!((v["azimuth"].as_f64().unwrap(), v["elevation"].as_f64().unwrap()), (90.0, 90.0));
        let plot = s.execute("fea.plot", &json!({"field": "vonMises"})).unwrap();
        assert_eq!(plot["view"]["azimuth"], 90.0, "{plot}");
        let given = s.execute("fea.plot", &json!({"field": "vonMises", "azimuth": 10, "elevation": 5})).unwrap();
        assert_eq!(given["view"]["azimuth"], 10.0, "a plot's own view still wins");
        assert_eq!(s.execute("fea.view3", &json!({"view": "front"})).unwrap()["elevation"], 0.0);
        assert!(s.execute("fea.view3", &json!({"view": "sideways"})).is_err());
        assert!(s.execute("fea.view3", &json!({"azimuth": "x"})).is_err());
    }

    #[test]
    fn deformation_moves_the_free_end_down_and_bad_requests_are_errors() {
        let s = block();
        let flat = scene3(&s, Some("uy"), Some(0.0), false).unwrap();
        let bent = scene3(&s, Some("uy"), None, false).unwrap();
        let low = |sc: &Scene3| sc.positions.iter().map(|q| f64::from(q[1]) + sc.center[1]).fold(f64::INFINITY, f64::min);
        assert!(low(&bent) < low(&flat) - 0.5, "{} vs {}", low(&bent), low(&flat));
        assert!(flat.edges.is_empty());
        assert!(scene3(&s, Some("nonsense"), None, true).is_err());
        assert!(scene3(&{ crate::register_alone(); Session::new() }, None, None, true).is_err(), "no study");
        let mesh = scene3(&s, Some("mesh"), Some(0.0), true).unwrap();
        assert!(mesh.legend.is_none());
    }
}
