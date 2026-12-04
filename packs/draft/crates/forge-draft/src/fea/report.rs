//! FEA.REPORT: a self-contained HTML report (images embedded) plus the study and results as
//! JSON and the plots as PNG files, written to one folder.

use bench_fea::{Load, Selector, Study};
use bench_draft_render::raster::{RasterOptions, View};
use serde_json::{Value, json};

use super::plot::{self, Field};
use super::{bad, fea, str_param, summary_json};
use crate::{EngineError, Result, Session};

/// Largest study file FEA.OPEN reads.
const MAX_STUDY_BYTES: u64 = 64 * 1024 * 1024;

pub fn write_file(path: &str, bytes: &[u8]) -> Result<()> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        crate::atomic_write::write_atomic_making_folders(std::path::Path::new(path), bytes)
            .map_err(|e| EngineError::Other(format!("cannot write {path}: {e}")))
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = bytes;
        Err(EngineError::Other(format!("cannot write {path}: files are not available in the browser build")))
    }
}

pub fn read_file(path: &str) -> Result<Vec<u8>> {
    let meta = std::fs::metadata(path).map_err(|e| EngineError::Other(format!("cannot read {path}: {e}")))?;
    if meta.len() > MAX_STUDY_BYTES {
        return Err(EngineError::Other(format!("{path} is larger than {MAX_STUDY_BYTES} bytes")));
    }
    std::fs::read(path).map_err(|e| EngineError::Other(format!("cannot read {path}: {e}")))
}

/// Renders the entities the last plot drew, on white.
fn render_drawn(s: &Session, width: u32, height: u32) -> Result<Vec<u8>> {
    let d = s.doc()?;
    let drawn = &fea(s)?.drawn;
    let ents: Vec<&bench_draft_doc::Entity> = drawn.iter().filter_map(|h| d.entity(*h).map(|e| e.as_ref())).collect();
    let list =
        bench_draft_render::build_entities(d, ents, &bench_draft_render::Options { transparency: true, ..bench_draft_render::Options::default() });
    let view = View::fit(&list.bounds, width, height, 0.04);
    let o = RasterOptions { background: crate::render_look::WHITE, hairline: 1.2, ..RasterOptions::default() };
    bench_draft_render::raster::render_png(&list, &view, &o).ok_or_else(|| EngineError::Other("the plot could not be rendered".into()))
}

pub fn run(s: &mut Session, p: &Value) -> Result<Value> {
    const C: &str = "fea.report";
    let dir = str_param(p, "path").ok_or_else(|| bad(C, "`path` (a folder) is required"))?.trim_end_matches('/').to_string();
    if fea(s)?.solid.is_some() {
        return run3(s, &dir);
    }
    let f = fea(s)?;
    let study = f.study.clone().ok_or_else(|| bad(C, "no FEA study"))?;
    let r = f.results.clone().ok_or_else(|| bad(C, "no results: run fea.solve first"))?;
    let units = f.units.clone();
    let summary = summary_json(&study, &r, f.solve_ms, &units);
    let restore = f.last_plot;

    let (w, h) = (1800, 1100);
    plot::run_plot(s, &json!({ "field": "vonMises" }))?;
    let vm = render_drawn(s, w, h)?;
    plot::run_plot(s, &json!({ "field": "u", "deformed": true }))?;
    let disp = render_drawn(s, w, h)?;
    let mesh = r.mesh.clone();
    plot::draw_mesh(s, &mesh)?;
    let mesh_png = render_drawn(s, w, h)?;
    // Put the user's plot back.
    let (field, scale) = restore.unwrap_or((Field::VonMises, 0.0));
    plot::run_plot(s, &json!({ "field": field.id(), "deformed": scale }))?;

    let model = model_2d(&study, &units, &summary);
    let html =
        html(&model, &summary, &units, &[("von Mises stress", &vm), ("Displacement (deformed shape, exaggerated)", &disp), ("Mesh", &mesh_png)]);
    let files = [
        ("report.html", html.into_bytes()),
        ("contour.png", vm),
        ("displacement.png", disp),
        ("mesh.png", mesh_png),
        ("study.json", serde_json::to_vec_pretty(&study).map_err(|e| EngineError::Other(e.to_string()))?),
        ("results.json", serde_json::to_vec_pretty(&summary).map_err(|e| EngineError::Other(e.to_string()))?),
    ];
    finish(s, &dir, &files, summary)
}

fn finish(s: &mut Session, dir: &str, files: &[(&str, Vec<u8>)], summary: Value) -> Result<Value> {
    let mut written = Vec::new();
    for (name, bytes) in files {
        let path = format!("{dir}/{name}");
        write_file(&path, bytes)?;
        written.push(path);
    }
    s.echo(format!("FEA report written to {dir}/report.html"));
    Ok(json!({ "report": format!("{dir}/report.html"), "files": written, "summary": summary }))
}

/// The 3D report: von Mises from two sides, the deformed shape and the mesh.
fn run3(s: &mut Session, dir: &str) -> Result<Value> {
    let f = fea(s)?;
    let study = f.solid.clone().ok_or_else(|| bad("fea.report", "no 3D study"))?;
    let r = f.results3.clone().ok_or_else(|| bad("fea.report", "no 3D results: run fea.solve first"))?;
    let units = f.units.clone();
    let summary = super::solid3::summary3_json(&study, &r, f.solve_ms, &units);
    let (w, h) = (1800, 1100);
    super::plot3::run_plot3(s, &json!({ "field": "vonMises" }))?;
    let vm = render_drawn(s, w, h)?;
    super::plot3::run_plot3(s, &json!({ "field": "vonMises", "azimuth": 215.0, "elevation": 20.0 }))?;
    let vm_back = render_drawn(s, w, h)?;
    super::plot3::run_plot3(s, &json!({ "field": "u", "deformed": true }))?;
    let disp = render_drawn(s, w, h)?;
    super::plot3::run_plot3(s, &json!({ "field": "mesh", "edges": true, "legend": false }))?;
    let mesh_png = render_drawn(s, w, h)?;
    super::plot3::run_plot3(s, &json!({ "field": "vonMises" }))?;
    let model = model_3d(&study, &units, &summary);
    let html = html(
        &model,
        &summary,
        &units,
        &[
            ("von Mises stress", &vm),
            ("von Mises stress, seen from the other side", &vm_back),
            ("Displacement (deformed shape, exaggerated)", &disp),
            ("Mesh", &mesh_png),
        ],
    );
    let files = [
        ("report.html", html.into_bytes()),
        ("contour.png", vm),
        ("contour-back.png", vm_back),
        ("displacement.png", disp),
        ("mesh.png", mesh_png),
        ("study.json", serde_json::to_vec_pretty(&study).map_err(|e| EngineError::Other(e.to_string()))?),
        ("results.json", serde_json::to_vec_pretty(&summary).map_err(|e| EngineError::Other(e.to_string()))?),
    ];
    finish(s, dir, &files, summary)
}

fn esc(t: &str) -> String {
    t.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

fn num(v: &Value) -> String {
    match v.as_f64() {
        Some(x) => {
            let a = x.abs();
            if a != 0.0 && !(1e-3..1e5).contains(&a) { format!("{x:.4e}") } else { format!("{x:.4}") }
        }
        None => "–".into(),
    }
}

fn pt(v: &Value) -> String {
    match v.get(2) {
        Some(z) => format!("({}, {}, {})", num(&v[0]), num(&v[1]), num(z)),
        None => format!("({}, {})", num(&v[0]), num(&v[1])),
    }
}

/// A number as a person would write it: up to four decimals, no float noise.
fn g(x: f64) -> String {
    let s = format!("{x:.4}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" { "0".into() } else { s.into() }
}

fn where_(s: &Selector) -> String {
    let f = |p: &[f64; 2]| format!("({}, {})", g(p[0]), g(p[1]));
    match s {
        Selector::Segment { a, b, .. } => format!("edge {} – {}", f(a), f(b)),
        Selector::Window { min, max } => format!("window {} – {}", f(min), f(max)),
        Selector::Circle { center, radius, .. } if *radius == 0.0 => format!("point {}", f(center)),
        Selector::Circle { center, radius, .. } => format!("circle at {} r {}", f(center), g(*radius)),
    }
}

fn load_row(l: &Load, u: &super::Units) -> String {
    let (kind, value, at) = match l {
        Load::Pressure { at, p, .. } => ("Pressure", format!("{} {}", g(*p), u.stress), where_(at)),
        Load::Traction { at, t, .. } => ("Traction", format!("({}, {}) {}", g(t[0]), g(t[1]), u.stress), where_(at)),
        Load::Force { at, f, .. } => ("Force (total)", format!("({}, {}) {}", g(f[0]), g(f[1]), u.force), where_(at)),
        Load::Bearing { center, radius, f, .. } => (
            "Pin bearing (cosine)",
            format!("({}, {}) {}, |F| {}", g(f[0]), g(f[1]), u.force, g(f[0].hypot(f[1]))),
            format!("hole at ({}, {}) r {}", g(center[0]), g(center[1]), g(*radius)),
        ),
        Load::Body { a, density, .. } => ("Body (gravity)", format!("ρ {}, a ({}, {})", g(*density), g(a[0]), g(a[1])), "whole body".into()),
        Load::Displacement { at, u: v, x, y, taper, .. } => (
            "Set displacement (released at factor 0)",
            format!(
                "({}, {}) {}{}",
                if *x { g(v[0]) } else { "free".into() },
                if *y { g(v[1]) } else { "free".into() },
                u.length,
                if *taper > 0.0 { format!(", tapered over {} {}", g(*taper), u.length) } else { String::new() }
            ),
            where_(at),
        ),
    };
    format!("<tr><td>{}</td><td>{kind}</td><td>{}</td><td>{}</td></tr>", esc(l.label()), esc(&value), esc(&at))
}

fn b64(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for c in data.chunks(3) {
        let n = (u32::from(c[0]) << 16) | (u32::from(*c.get(1).unwrap_or(&0)) << 8) | u32::from(*c.get(2).unwrap_or(&0));
        for k in 0..4 {
            if k <= c.len() {
                out.push(char::from(T[((n >> (18 - 6 * k)) & 63) as usize]));
            } else {
                out.push('=');
            }
        }
    }
    out
}

fn today() -> String {
    let secs = web_time::SystemTime::now().duration_since(web_time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
    chrono::DateTime::from_timestamp(secs, 0).map(|t| t.format("%d %B %Y, %H:%M UTC").to_string()).unwrap_or_default()
}

fn verdict(sf: Option<f64>) -> (&'static str, &'static str) {
    match sf {
        Some(f) if f >= 1.5 => ("ok", "Peak stress is below yield with a margin of at least 1.5."),
        Some(f) if f >= 1.0 => ("warn", "Peak stress is below yield, but the margin is under 1.5."),
        Some(_) => ("bad", "Peak stress exceeds yield: the part yields under this load (linear results above yield are not valid)."),
        None => ("warn", "The material has no yield strength, so no safety factor is given."),
    }
}

/// What the report says about the model, in either dimension.
struct Model {
    name: String,
    analysis: String,
    rows: Vec<(String, String)>,
    supports: String,
    loads: String,
    elements: &'static str,
    method: &'static str,
    yield_text: String,
}

const METHOD_2D: &str = "Linear-elastic, small-displacement static analysis of a 2D section with six-node quadratic triangles, a constrained Delaunay mesh refined to the target size and a 25° minimum angle, and a sparse Cholesky solve. Stresses are averaged at the nodes. Results above yield, near sharp re-entrant corners (stress singularities) and at point-like supports or loads are not physical; refine the mesh and round corners to check convergence. Axisymmetric forces are totals over 360°.";
const METHOD_3D: &str = "Linear-elastic, small-displacement static analysis of a 3D solid swept from a 2D profile (extruded or revolved), meshed with 18-node quadratic wedges (the profile's six-node triangles times quadratic layers) and solved with a sparse Cholesky factorisation. Stresses are averaged at the nodes. Results above yield, near sharp re-entrant edges (stress singularities) and at rigid supports are not physical; refine the mesh and the layers to check convergence.";

fn model_2d(study: &Study, u: &super::Units, sm: &Value) -> Model {
    let supports = study
        .supports
        .iter()
        .map(|s| {
            let fixes = match (s.x, s.y) {
                (true, true) => "X and Y",
                (true, false) => "X only",
                _ => "Y only",
            };
            format!("<tr><td>{}</td><td>Fixed {fixes}</td><td>{}</td></tr>", esc(&s.label), esc(&where_(&s.at)))
        })
        .collect();
    let thickness = if study.analysis == bench_fea::Analysis::Axisymmetric {
        "full 360° (axisymmetric)".to_string()
    } else {
        format!("{} {}", g(study.thickness), u.length)
    };
    let mesh = format!(
        "target size {} {}; {} nodes, {} quadratic triangles, flattest angle {}°",
        num(&json!(study.effective_mesh_size())),
        u.length,
        sm["nodes"],
        sm["elements"],
        num(&sm["minAngleDeg"])
    );
    Model {
        name: study.name.clone(),
        analysis: study.analysis.label().into(),
        rows: vec![("Thickness".into(), thickness), material_row(&study.material, u), units_row(u), ("Mesh".into(), mesh)],
        supports,
        loads: study.loads.iter().map(|l| load_row(l, u)).collect(),
        elements: "T6 elements",
        method: METHOD_2D,
        yield_text: yield_text(&study.material, u),
    }
}

fn yield_text(m: &bench_fea::Material, u: &super::Units) -> String {
    m.yield_strength.map(|y| format!("{} {}", g(y), u.stress)).unwrap_or_else(|| "–".into())
}

fn material_row(m: &bench_fea::Material, u: &super::Units) -> (String, String) {
    let ys = yield_text(m, u);
    ("Material".into(), format!("{}: E {} {}, ν {}, yield {ys}", m.name, g(m.e), u.stress, g(m.nu)))
}

fn units_row(u: &super::Units) -> (String, String) {
    ("Units".into(), format!("length {}, force {}, stress {}", u.length, u.force, u.stress))
}

fn where3(s: &bench_fea::solid::Selector3) -> String {
    use bench_fea::solid::Selector3 as S;
    let f = |p: &[f64; 3]| format!("({}, {}, {})", g(p[0]), g(p[1]), g(p[2]));
    match s {
        S::Profile { at } => format!("swept from profile {}", where_(at)),
        S::Start => "start face".into(),
        S::End => "end face".into(),
        S::Box { min, max } => format!("box {} – {}", f(min), f(max)),
        S::Plane { point, normal, .. } => format!("plane through {} normal {}", f(point), f(normal)),
        S::Cylinder { point, axis, radius, .. } => format!("cylinder r {} through {} along {}", g(*radius), f(point), f(axis)),
        S::Faces { faces } => {
            format!("CAD face{} {}", if faces.len() == 1 { "" } else { "s" }, faces.iter().map(|f| f.to_string()).collect::<Vec<_>>().join(", "))
        }
    }
}

fn model_3d(st: &bench_fea::solid::Study3, u: &super::Units, sm: &Value) -> Model {
    use bench_fea::solid::{Load3, Sweep};
    let supports = st
        .supports
        .iter()
        .map(|s| {
            let axes: Vec<&str> = [(s.x, "X"), (s.y, "Y"), (s.z, "Z")].iter().filter(|(on, _)| *on).map(|(_, n)| *n).collect();
            format!("<tr><td>{}</td><td>Fixed {}</td><td>{}</td></tr>", esc(&s.label), axes.join(", "), esc(&where3(&s.at)))
        })
        .collect();
    let v3 = |v: &[f64; 3]| format!("({}, {}, {})", g(v[0]), g(v[1]), g(v[2]));
    let loads = st
        .loads
        .iter()
        .map(|l| {
            let (kind, value, at) = match l {
                Load3::Pressure { at, p, .. } => ("Pressure", format!("{} {}", g(*p), u.stress), where3(at)),
                Load3::Traction { at, t, .. } => ("Traction", format!("{} {}", v3(t), u.stress), where3(at)),
                Load3::Force { at, f, .. } => ("Force (total)", format!("{} {}", v3(f), u.force), where3(at)),
                Load3::Body { a, density, .. } => ("Body (gravity)", format!("ρ {}, a {}", g(*density), v3(a)), "whole body".into()),
            };
            format!("<tr><td>{}</td><td>{kind}</td><td>{}</td><td>{}</td></tr>", esc(l.label()), esc(&value), esc(&at))
        })
        .collect();
    let sweep = match (&st.part, st.sweep) {
        (Some(p), _) => format!("imported CAD part ({} faces, volume {} {}³)", p.faces.len(), g(p.volume), u.length),
        (None, Sweep::Extrude { depth, layers }) => format!("profile extruded {} {} along +Z in {layers} element layers", g(depth), u.length),
        (None, Sweep::Revolve { angle, segments }) => format!("profile revolved {}° about the Y axis in {segments} element segments", g(angle)),
    };
    let mesh = format!(
        "target element size {} {}; {} nodes, {} quadratic {} ({} unknowns)",
        num(&json!(st.element_size())),
        u.length,
        sm["nodes"],
        sm["elements"],
        if st.part.is_some() { "tetrahedra" } else { "wedges" },
        sm["dofs"]
    );
    Model {
        name: st.name.clone(),
        analysis: "3D solid".into(),
        rows: vec![("Geometry".into(), sweep), material_row(&st.material, u), units_row(u), ("Mesh".into(), mesh)],
        supports,
        loads,
        elements: "quadratic wedges",
        method: METHOD_3D,
        yield_text: yield_text(&st.material, u),
    }
}

fn html(m: &Model, sm: &Value, u: &super::Units, images: &[(&str, &Vec<u8>)]) -> String {
    let (cls, verdict_text) = verdict(sm["safetyFactor"].as_f64());
    // A peak the mesh has not settled, or a singular one, can't carry an "ok".
    let mesh_status = sm["convergence"]["status"].as_str().unwrap_or("notChecked");
    let (cls, verdict_text) = match mesh_status {
        "singular" => (
            "bad",
            "The peak stress has no converged value: it sits at a sharp corner or a rigid edge and grows as the mesh is refined, so no safety factor is given. Model the real fillet or attachment there (see Checks).".to_string(),
        ),
        "notConverged" if cls == "ok" => ("warn", format!("{verdict_text} But the mesh check did not pass: see Checks.")),
        "limitedByDrawing" if cls == "ok" => ("warn", format!("{verdict_text} But the peak sits on a curve drawn as straight facets, and the drawing limits how far the mesh check can go: see Checks.")),
        _ => (cls, verdict_text.to_string()),
    };
    let basis = sm["peakBasis"].as_str().unwrap_or("away from supports").to_string();
    let conv_rows: String = sm["convergence"]["points"]
        .as_array()
        .map(|ps| {
            ps.iter()
                .map(|p| {
                    let vals: Vec<String> = p["values"].as_array().map(|v| v.iter().map(num).collect()).unwrap_or_default();
                    let sizes: Vec<String> = p["sizes"].as_array().map(|v| v.iter().map(num).collect()).unwrap_or_default();
                    format!(
                        "<tr><th>{} at {}</th><td>{} {} on elements of {} {} ({})</td></tr>",
                        esc(p["label"].as_str().unwrap_or("")),
                        match p["z"].as_f64() {
                            Some(z) => pt(&json!([p["at"][0], p["at"][1], z])),
                            None => pt(&p["at"]),
                        },
                        esc(&vals.join(" → ")),
                        esc(&u.stress),
                        esc(&sizes.join(" → ")),
                        esc(&u.length),
                        esc(p["status"].as_str().unwrap_or(""))
                    )
                })
                .collect()
        })
        .unwrap_or_default();
    let conv = format!(
        "<tr><th>Mesh convergence</th><td><b>{}</b>: {}</td></tr>{conv_rows}",
        esc(mesh_status),
        esc(sm["convergence"]["reason"].as_str().unwrap_or("not checked"))
    );
    let figs: String = images
        .iter()
        .map(|(cap, png)| {
            format!("<figure><img src=\"data:image/png;base64,{}\" alt=\"{}\"><figcaption>{}</figcaption></figure>", b64(png), esc(cap), esc(cap))
        })
        .collect();
    let warnings: String =
        sm["warnings"].as_array().map(|w| w.iter().filter_map(Value::as_str).map(|t| format!("<li>{}</li>", esc(t))).collect()).unwrap_or_default();
    let rows: String = m.rows.iter().map(|(k, v)| format!("<tr><th>{}</th><td>{}</td></tr>", esc(k), esc(v))).collect();
    let ys = m.yield_text.clone();
    format!(
        r#"<!DOCTYPE html><html lang="en"><head><meta charset="utf-8"><title>{name} — FEA report</title><style>
@page {{ size: A4; margin: 16mm; }}
body {{ font: 14px/1.5 -apple-system, "Segoe UI", Roboto, sans-serif; color: #1d232a; max-width: 900px; margin: 32px auto; padding: 0 24px; }}
h1 {{ font-size: 28px; margin: 0 0 4px; }} h2 {{ font-size: 18px; margin: 28px 0 8px; border-bottom: 1px solid #d9dee3; padding-bottom: 4px; }}
.sub {{ color: #5b6670; }} table {{ border-collapse: collapse; width: 100%; margin: 6px 0; }}
td, th {{ border-bottom: 1px solid #e6e9ec; padding: 5px 8px; text-align: left; vertical-align: top; }} th {{ color: #5b6670; font-weight: 600; }}
.kpi {{ display: grid; grid-template-columns: repeat(4, 1fr); gap: 10px; margin: 16px 0; }}
.kpi div {{ border: 1px solid #d9dee3; border-radius: 6px; padding: 10px 12px; }} .kpi b {{ display: block; font-size: 20px; }} .kpi span {{ color: #5b6670; font-size: 12px; }}
.verdict {{ padding: 10px 14px; border-radius: 6px; margin: 10px 0; }} .ok {{ background: #e8f5ec; }} .warn {{ background: #fff6dd; }} .bad {{ background: #fde8e8; }}
figure {{ margin: 18px 0; page-break-inside: avoid; }} img {{ width: 100%; border: 1px solid #e6e9ec; }} figcaption {{ color: #5b6670; font-size: 12px; }}
</style></head><body>
<h1>{name}</h1><div class="sub">Linear static FEA report · {analysis} · {date} · ForgeCraft FEA</div>
<div class="kpi">
<div><span>Peak von Mises ({basis})</span><b>{vm} {st}</b><span>at {vm_at}</span></div>
<div><span>Safety factor vs yield</span><b>{sf}</b><span>yield {ys}</span></div>
<div><span>Max displacement</span><b>{ud} {len}</b><span>at {ud_at}</span></div>
<div><span>Mesh</span><b>{nodes} nodes</b><span>{elements} {etype} · solved in {ms} ms</span></div>
</div>
<div class="verdict {cls}">{verdict}</div>
<h2>Model</h2><table>
<tr><th>Analysis</th><td>{analysis}</td></tr>{rows}</table>
<h2>Supports</h2><table><tr><th>Name</th><th>Restraint</th><th>Where</th></tr>{supports}</table>
<h2>Loads</h2><table><tr><th>Name</th><th>Type</th><th>Value</th><th>Where</th></tr>{loads}</table>
<h2>Results</h2>{figs}
<table><tr><th>Peak von Mises anywhere</th><td>{vm_all} {st} at {vm_all_at}</td></tr><tr><th>Max principal stress</th><td>{p1} {st}</td></tr><tr><th>Min principal stress</th><td>{p2} {st}</td></tr></table>
<h2>Checks</h2><table>
<tr><th>Applied load (sums)</th><td>{applied}</td></tr><tr><th>Support reactions (sums)</th><td>{reactions}</td></tr>
<tr><th>Equilibrium error</th><td>{eq}</td></tr><tr><th>Solver residual</th><td>{res}</td></tr>{conv}</table>
<ul>{warnings}</ul>
<h2>Method and limits</h2>
<p>{method}</p>
</body></html>"#,
        name = esc(&m.name),
        analysis = esc(&m.analysis),
        date = today(),
        vm = num(&sm["peakVonMises"]),
        vm_at = pt(&sm["peakVonMisesAt"]),
        vm_all = num(&sm["maxVonMises"]),
        vm_all_at = pt(&sm["maxVonMisesAt"]),
        st = esc(&u.stress),
        sf = sm["safetyFactor"].as_f64().map(|f| format!("{f:.2}")).unwrap_or_else(|| "–".into()),
        ys = esc(&ys),
        ud = num(&sm["maxDisplacement"]),
        ud_at = pt(&sm["maxDisplacementAt"]),
        len = esc(&u.length),
        nodes = sm["nodes"],
        elements = sm["elements"],
        ms = sm["solveMs"].as_f64().map(|v| format!("{v:.0}")).unwrap_or_default(),
        cls = cls,
        verdict = verdict_text,
        rows = rows,
        etype = m.elements,
        method = esc(m.method),
        supports = m.supports,
        loads = m.loads,
        figs = figs,
        p1 = num(&sm["maxPrincipal"]),
        p2 = num(&sm["minPrincipal"]),
        applied = pt(&sm["appliedLoad"]),
        reactions = pt(&sm["reactions"]),
        eq = num(&sm["equilibriumError"]),
        res = num(&sm["residual"]),
        warnings = warnings,
        basis = esc(&basis),
        conv = conv,
    )
}
