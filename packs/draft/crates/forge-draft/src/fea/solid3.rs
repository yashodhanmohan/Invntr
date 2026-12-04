//! 3D studies: FEA.EXTRUDE and FEA.REVOLVE turn the 2D study's profile into a swept solid; the
//! support, load, solve, probe and info commands then work in 3D until FEA.FLAT goes back.
//!
//! The 2D location keys (`segment`, `window`, `circle`, `point`) still work and pick the faces
//! swept from those profile edges. 3D adds `face: "start" | "end"` (the sweep's caps), `box`,
//! `plane` and `cylinder`.

use std::sync::Arc;

use bench_fea::solid::{Load3, Results3, Selector3, Study3, Support3, Sweep, principal3};
use serde_json::{Value, json};

use super::{Units, at_param, bad, bool_or, fea, fea_err, fea_mut, str_param};
use crate::{Result, Session};

pub(crate) fn is3d(s: &Session) -> bool {
    fea(s).is_ok_and(|f| f.solid.is_some())
}

fn need_profile(s: &Session, cmd: &str) -> Result<bench_fea::Study> {
    fea(s)?.study.clone().ok_or_else(|| bad(cmd, "no FEA study: run fea.study on the profile first"))
}

fn start_solid(s: &mut Session, cmd: &str, sweep: Sweep, p: &Value) -> Result<Value> {
    let base = need_profile(s, cmd)?;
    let mut st = Study3::new(base.name.clone(), base.loops.clone(), base.material.clone(), sweep);
    st.mesh_size = super::super::size_param(cmd, p, "meshSize", false)?.or(base.mesh_size);
    st.check().map_err(|e| bad(cmd, e.to_string()))?;
    let info = json!({ "sweep": sweep, "name": st.name, "meshSize": st.profile().effective_mesh_size(), "note": "supports and loads start empty in 3D; add them with fea.support / fea.load" });
    let f = fea_mut(s)?;
    f.solid = Some(st);
    f.results = None;
    f.results3 = None;
    Ok(info)
}

pub(crate) fn run_extrude(s: &mut Session, p: &Value) -> Result<Value> {
    const C: &str = "fea.extrude";
    let depth = super::super::f64_req(C, p, "depth")?;
    let layers = p.get("layers").and_then(Value::as_u64).map(|l| l.min(u64::from(u32::MAX)) as u32);
    let layers = match layers {
        Some(l) => l,
        None => {
            let h = need_profile(s, C)?.effective_mesh_size();
            ((depth / h).ceil() as u32).clamp(1, 200)
        }
    };
    start_solid(s, C, Sweep::Extrude { depth, layers }, p)
}

pub(crate) fn run_revolve(s: &mut Session, p: &Value) -> Result<Value> {
    const C: &str = "fea.revolve";
    let angle = p.get("angle").and_then(Value::as_f64).unwrap_or(360.0);
    let segments = match p.get("segments").and_then(Value::as_u64) {
        Some(n) => n.min(u64::from(u32::MAX)) as u32,
        None => {
            // About one element size of arc at the outer radius.
            let base = need_profile(s, C)?;
            let r = base.loops.iter().flatten().fold(0.0f64, |m, q| m.max(q[0]));
            // A quadratic segment follows an arc well over about 2.5 element sizes.
            ((angle.to_radians() * r / (2.5 * base.effective_mesh_size())).ceil() as u32).clamp(if (angle - 360.0).abs() < 1e-9 { 8 } else { 1 }, 360)
        }
    };
    start_solid(s, C, Sweep::Revolve { angle, segments }, p)
}

/// FEA.IMPORT: a STEP solid becomes a 3D study meshed into tetrahedra.
pub(crate) fn run_import(s: &mut Session, p: &Value) -> Result<Value> {
    const C: &str = "fea.import";
    let sample = bool_or(p, "sample", false);
    let text = match (str_param(p, "step"), str_param(p, "path")) {
        _ if sample => bench_forge_cad::sample_bracket_step().map_err(|e| bad(C, e))?,
        (Some(t), _) => t.to_string(),
        (None, Some(path)) => {
            let meta = std::fs::metadata(path).map_err(|e| bad(C, format!("cannot read {path}: {e}")))?;
            if meta.len() > bench_forge_cad::MAX_STEP_BYTES as u64 {
                return Err(bad(C, format!("{path} is larger than {} MB", bench_forge_cad::MAX_STEP_BYTES >> 20)));
            }
            let bytes = std::fs::read(path).map_err(|e| bad(C, format!("cannot read {path}: {e}")))?;
            String::from_utf8_lossy(&bytes).into_owned()
        }
        (None, None) => return Err(bad(C, "`path` (a STEP file) or `step` (its text) is required")),
    };
    let mesh_size = super::super::size_param(C, p, "meshSize", false)?;
    // A first, coarse read for the part's size; then the facets the elements need.
    let pick = |imp: &bench_forge_cad::Import| -> Result<bench_forge_cad::Part> {
        let parts = &imp.parts;
        let found = match p.get("part") {
            None => parts.first(),
            Some(Value::Number(n)) => n.as_u64().and_then(|i| parts.get(i as usize)),
            Some(Value::String(name)) => parts.iter().find(|q| q.name.eq_ignore_ascii_case(name)),
            _ => None,
        };
        found
            .cloned()
            .ok_or_else(|| bad(C, format!("no such part; the file has {}", parts.iter().map(|q| q.name.as_str()).collect::<Vec<_>>().join(", "))))
    };
    let all = matches!(p.get("part"), Some(Value::String(a)) if a.eq_ignore_ascii_case("all"));
    // Every solid of the file as one part, faces numbered on from one solid to the next.
    let merge = |imp: &bench_forge_cad::Import| -> bench_forge_cad::Part {
        let mut out = bench_forge_cad::Part::default();
        for q in &imp.parts {
            let (poff, foff) = (out.positions.len() as u32, out.faces.len() as u32);
            out.positions.extend(&q.positions);
            out.triangles.extend(q.triangles.iter().map(|t| t.map(|k| k + poff)));
            let remap: std::collections::HashMap<u32, u32> = q.faces.iter().enumerate().map(|(i, f)| (f.index, foff + i as u32)).collect();
            out.tri_face.extend(q.tri_face.iter().map(|f| remap.get(f).copied().unwrap_or(foff)));
            out.faces.extend(q.faces.iter().enumerate().map(|(i, f)| bench_forge_cad::FaceInfo { index: foff + i as u32, ..f.clone() }));
            out.volume += q.volume;
        }
        out.name = imp.parts.iter().map(|q| q.name.as_str()).collect::<Vec<_>>().join(" + ");
        out
    };
    let coarse = bench_forge_cad::read_step(&text, 1.0).map_err(|e| bad(C, e))?;
    let first = if all { merge(&coarse) } else { pick(&coarse)? };
    let diag = diagonal(&first.positions);
    let h = mesh_size.unwrap_or(diag / 20.0).max(1e-9);
    let chord = match p.get("chord").and_then(Value::as_f64) {
        Some(c) if c.is_finite() && c > 0.0 => c,
        Some(_) => return Err(bad(C, "`chord` must be a positive number")),
        None => (h / 40.0).max(diag * 1e-5),
    };
    let imp = bench_forge_cad::read_step(&text, chord).map_err(|e| bad(C, e))?;
    let cad = if all { merge(&imp) } else { pick(&imp)? };
    // Which solid each face belongs to.
    let mut body_of: Vec<u32> = Vec::with_capacity(cad.faces.len());
    if all {
        for (b, q) in imp.parts.iter().enumerate() {
            body_of.extend(std::iter::repeat_n(b as u32, q.faces.len()));
        }
    }
    let part = bench_fea::solid::Part3 {
        positions: cad.positions,
        triangles: cad.triangles,
        tri_face: cad.tri_face,
        faces: cad
            .faces
            .iter()
            .enumerate()
            .map(|(i, f)| bench_fea::solid::PartFace {
                index: f.index,
                area: f.area,
                centroid: f.centroid,
                normal: f.normal,
                body: body_of.get(i).copied().unwrap_or(0),
            })
            .collect(),
        volume: cad.volume,
    };
    let material = match p.get("material") {
        Some(m) => super::material_param(C, m)?,
        None => bench_fea::Material::steel_mpa(),
    };
    let name = str_param(p, "name").map(str::to_string).unwrap_or_else(|| cad.name.clone());
    let mut st = Study3::of_part(name, part, material);
    st.mesh_size = Some(h);
    st.check().map_err(|e| bad(C, e.to_string()))?;
    let faces = faces_json(&st);
    let info = json!({
        "mode": "3D", "name": st.name, "volume": cad.volume, "size": diag, "meshSize": h, "chord": chord,
        "parts": imp.parts.iter().map(|q| q.name.clone()).collect::<Vec<_>>(), "warnings": imp.warnings,
        "faces": faces,
        "note": "supports and loads take faces: fea.support {faces: [i]}, fea.load {type, faces: [i], …}",
    });
    let f = fea_mut(s)?;
    f.solid = Some(st);
    f.study = None;
    f.results = None;
    f.results3 = None;
    f.nl = None;
    Ok(info)
}

fn diagonal(pts: &[[f64; 3]]) -> f64 {
    let (mut lo, mut hi) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
    for p in pts {
        for k in 0..3 {
            lo[k] = lo[k].min(p[k]);
            hi[k] = hi[k].max(p[k]);
        }
    }
    if lo[0] > hi[0] { 0.0 } else { ((hi[0] - lo[0]).powi(2) + (hi[1] - lo[1]).powi(2) + (hi[2] - lo[2]).powi(2)).sqrt() }
}

/// A part's CAD faces as JSON: index, area, centroid, planar normal.
pub(crate) fn faces_json(st: &Study3) -> Value {
    let Some(part) = &st.part else { return Value::Null };
    json!(
        part.faces
            .iter()
            .map(|f| json!({ "index": f.index, "body": f.body, "area": f.area, "centroid": f.centroid, "normal": f.normal }))
            .collect::<Vec<_>>()
    )
}

pub(crate) fn run_flat(s: &mut Session, _: &Value) -> Result<Value> {
    let f = fea_mut(s)?;
    f.solid = None;
    f.results3 = None;
    Ok(json!({ "mode": "2D" }))
}

fn v3(p: &Value) -> Option<[f64; 3]> {
    let a = p.as_array()?;
    let x = a.first()?.as_f64()?;
    let y = a.get(1)?.as_f64()?;
    let z = a.get(2).and_then(Value::as_f64).unwrap_or(0.0);
    [x, y, z].iter().all(|v| v.is_finite()).then_some([x, y, z])
}

/// Where a 3D support or load acts.
fn at3(cmd: &str, p: &Value) -> Result<Selector3> {
    let tol = p.get("tol").and_then(Value::as_f64).filter(|t| t.is_finite() && *t >= 0.0);
    match str_param(p, "face").map(str::to_ascii_lowercase).as_deref() {
        Some("start" | "bottom" | "front") => return Ok(Selector3::Start),
        Some("end" | "top" | "back") => return Ok(Selector3::End),
        Some(f) => return Err(bad(cmd, format!("unknown face `{f}`: start or end"))),
        None => {}
    }
    if let Some(fs) = p.get("faces") {
        let ids: Option<Vec<u32>> = match fs {
            Value::Array(a) => a.iter().map(|v| v.as_u64().and_then(|i| u32::try_from(i).ok())).collect(),
            Value::Number(n) => n.as_u64().and_then(|i| u32::try_from(i).ok()).map(|i| vec![i]),
            _ => None,
        };
        let ids = ids
            .filter(|v| !v.is_empty() && v.len() <= 10_000)
            .ok_or_else(|| bad(cmd, "`faces` is a list of CAD face indices (fea.info lists them)"))?;
        return Ok(Selector3::Faces { faces: ids });
    }
    if let Some(b) = p.get("box").and_then(Value::as_array) {
        let (a, c) = (b.first().and_then(v3), b.get(1).and_then(v3));
        let (Some(min), Some(max)) = (a, c) else { return Err(bad(cmd, "`box` is [[x,y,z],[x,y,z]]")) };
        return Ok(Selector3::Box { min, max });
    }
    if let Some(pl) = p.get("plane") {
        let point = pl.get("point").and_then(v3).ok_or_else(|| bad(cmd, "`plane` needs `point` [x,y,z]"))?;
        let normal = pl.get("normal").and_then(v3).ok_or_else(|| bad(cmd, "`plane` needs `normal` [x,y,z]"))?;
        return Ok(Selector3::Plane { point, normal, tol });
    }
    if let Some(cy) = p.get("cylinder") {
        let point = cy.get("point").and_then(v3).unwrap_or([0.0; 3]);
        let axis = cy.get("axis").and_then(v3).unwrap_or([0.0, 1.0, 0.0]);
        let radius = cy.get("radius").and_then(Value::as_f64).ok_or_else(|| bad(cmd, "`cylinder` needs `radius`"))?;
        return Ok(Selector3::Cylinder { point, axis, radius, tol });
    }
    Ok(Selector3::Profile { at: at_param(cmd, p).map_err(|_| bad(cmd, AT3))? })
}

const AT3: &str = "say where: faces: [CAD face indices] (imported parts) | face: \"start\"|\"end\" | box: [[x,y,z],[x,y,z]] | plane: {point, normal} | cylinder: {point?, axis? (default Y), radius} | a profile location swept along: segment | window | circle | point (2D)";

fn solid_mut<'a>(s: &'a mut Session, cmd: &str) -> Result<&'a mut Study3> {
    fea_mut(s)?.solid.as_mut().ok_or_else(|| bad(cmd, "not a 3D study"))
}

pub(crate) fn run_support3(s: &mut Session, p: &Value) -> Result<Value> {
    const C: &str = "fea.support";
    let at = at3(C, p)?;
    let (mut x, mut y, mut z) = match str_param(p, "type").map(str::to_ascii_lowercase).as_deref() {
        None | Some("fixed" | "fix" | "encastre") => (true, true, true),
        Some("symmetryx" | "fixx") => (true, false, false),
        Some("symmetryy" | "fixy") => (false, true, false),
        Some("symmetryz" | "fixz") => (false, false, true),
        Some(t) => return Err(bad(C, format!("unknown support type `{t}` in 3D: fixed, symmetryX, symmetryY or symmetryZ (or x/y/z booleans)"))),
    };
    x = bool_or(p, "x", x);
    y = bool_or(p, "y", y);
    z = bool_or(p, "z", z);
    if !(x || y || z) {
        return Err(bad(C, "a support must fix x, y or z"));
    }
    let n = fea(s)?.solid.as_ref().map(|st| st.supports.len()).unwrap_or(0);
    let label = str_param(p, "label").map(str::to_string).unwrap_or_else(|| format!("Support {}", n + 1));
    let normal = match p.get("normal") {
        Some(v) => Some(v3(v).ok_or_else(|| bad(C, "`normal` is [x, y, z]"))?),
        None => None,
    };
    let sup = Support3 { at, x, y, z, normal, label };
    let st = solid_mut(s, C)?;
    st.supports.push(sup.clone());
    if let Err(e) = st.check() {
        st.supports.pop();
        return Err(bad(C, e.to_string()));
    }
    fea_mut(s)?.results3 = None;
    Ok(json!({ "support": sup }))
}

pub(crate) fn run_load3(s: &mut Session, p: &Value) -> Result<Value> {
    const C: &str = "fea.load";
    let n = fea(s)?.solid.as_ref().map(|st| st.loads.len()).unwrap_or(0);
    let label = str_param(p, "label").map(str::to_string).unwrap_or_else(|| format!("Load {}", n + 1));
    let ty = str_param(p, "type").unwrap_or("pressure").to_ascii_lowercase();
    let vec = |key: &str| p.get(key).and_then(v3).ok_or_else(|| bad(C, format!("`{key}` [x, y, z] is required")));
    let load = match ty.as_str() {
        "pressure" => Load3::Pressure { at: at3(C, p)?, p: super::super::f64_req(C, p, "p")?, label },
        "traction" => Load3::Traction { at: at3(C, p)?, t: vec("t")?, label },
        "force" => Load3::Force { at: at3(C, p)?, f: vec("f")?, label },
        "gravity" | "body" => {
            let density = super::super::f64_req(C, p, "density")?;
            let g = match fea(s)?.units.length.as_str() {
                "m" => 9.81,
                "in" => 386.09,
                _ => 9810.0,
            };
            Load3::Body { a: p.get("g").or_else(|| p.get("a")).and_then(v3).unwrap_or([0.0, -g, 0.0]), density, label }
        }
        t => return Err(bad(C, format!("unknown load type `{t}` in 3D: pressure, traction, force or gravity"))),
    };
    let st = solid_mut(s, C)?;
    st.loads.push(load.clone());
    if let Err(e) = st.check() {
        st.loads.pop();
        return Err(bad(C, e.to_string()));
    }
    fea_mut(s)?.results3 = None;
    Ok(json!({ "load": load }))
}

pub(crate) fn run_solve3(s: &mut Session, p: &Value) -> Result<Value> {
    let study = fea(s)?.solid.clone().ok_or_else(|| bad("fea.solve", "not a 3D study"))?;
    if study.loads.is_empty() {
        return Err(bad("fea.solve", "the study has no loads: add one with fea.load"));
    }
    let t0 = web_time::Instant::now();
    if study.is_nonlinear() {
        let mut r = bench_fea::solid::solve3_nonlinear(&study, None).map_err(fea_err)?;
        mark_stages_unchecked(&mut r);
        let ms = t0.elapsed().as_secs_f64() * 1000.0;
        return attach3_stages(s, p, &study, r, ms);
    }
    let mut r = bench_fea::solid::solve3(&study).map_err(fea_err)?;
    check_mesh3(&study, &mut r, p);
    let ms = t0.elapsed().as_secs_f64() * 1000.0;
    attach3(s, p, &study, r, ms)
}

/// Attach an elastic-plastic or contact 3D solve: the last stage is shown; FEA.PLOT {stage}
/// shows the others.
pub(crate) fn attach3_stages(s: &mut Session, p: &Value, study: &Study3, stages: Vec<bench_fea::solid::Stage3>, ms: f64) -> Result<Value> {
    let last = stages.len().checked_sub(1).ok_or_else(|| bad("fea.solve", "no stages"))?;
    let list: Vec<Value> = stages
        .iter()
        .map(|(name, r)| {
            let sm = &r.summary;
            json!({
                "name": name, "maxVonMises": sm.max_von_mises, "peakVonMises": sm.max_von_mises_free,
                "maxDisplacement": sm.max_displacement, "equilibriumError": sm.equilibrium_error,
                "maxPlasticStrain": r.plastic_strain.as_ref().map(|v| v.iter().fold(0.0f64, |m, x| m.max(*x))),
                "maxContactPressure": r.contact_pressure.as_ref().map(|v| v.iter().fold(0.0f64, |m, x| m.max(*x))),
            })
        })
        .collect();
    let shown = stages[last].1.clone();
    let mut summary = attach3(s, p, study, shown, ms)?;
    if let Some(o) = summary.as_object_mut() {
        o.insert("analysisKind".into(), json!("elastic-plastic"));
        o.insert("stages".into(), json!(list));
    }
    let f = fea_mut(s)?;
    f.nl3 = Some(Arc::new(stages));
    f.stage = last;
    Ok(summary)
}

/// Show stage `which` (a name or an index) of the last 3D staged solve.
pub(crate) fn show_stage3(s: &mut Session, which: &Value) -> Result<()> {
    let f = fea(s)?;
    let stages = f.nl3.clone().ok_or_else(|| bad("fea.plot", "`stage` needs an elastic-plastic or contact solve"))?;
    let i = match which {
        Value::Number(n) => n.as_u64().map(|v| v as usize),
        Value::String(name) => stages.iter().position(|(n, _)| n.eq_ignore_ascii_case(name)),
        _ => None,
    }
    .filter(|i| *i < stages.len())
    .ok_or_else(|| bad("fea.plot", format!("no stage {which}; the stages are {:?}", stages.iter().map(|(n, _)| n).collect::<Vec<_>>())))?;
    let r = stages[i].1.clone();
    let f = fea_mut(s)?;
    f.results3 = Some(Arc::new(r));
    f.stage = i;
    Ok(())
}

/// FEA.CONTACT on a 3D study: `slave` and `master` are 3D locations (CAD faces, a box…).
pub(crate) fn run_contact3(s: &mut Session, p: &Value) -> Result<Value> {
    const C: &str = "fea.contact";
    let side = |key: &str| -> Result<Selector3> {
        at3(C, p.get(key).ok_or_else(|| bad(C, format!("`{key}` (a 3D location, such as {{faces: [i]}}) is required")))?)
    };
    let solid = solid_mut(s, C)?;
    let c = bench_fea::solid::Contact3 {
        slave: side("slave")?,
        master: side("master")?,
        penalty: p.get("penalty").and_then(Value::as_f64),
        label: str_param(p, "label").map(str::to_string).unwrap_or_else(|| format!("Contact {}", solid.contacts.len() + 1)),
    };
    solid.contacts.push(c.clone());
    if let Err(e) = solid.check() {
        solid.contacts.pop();
        return Err(bad(C, e.to_string()));
    }
    fea_mut(s)?.results3 = None;
    Ok(json!({ "contact": c }))
}

/// Attach 3D results to the drawing's study and plot them (unless `plot: false`).
pub(crate) fn attach3(s: &mut Session, p: &Value, study: &Study3, r: Results3, ms: f64) -> Result<Value> {
    let summary = summary3_json(study, &r, ms, &fea(s)?.units);
    let sm = &r.summary;
    s.echo(format!(
        "FEA 3D: {} nodes, {} elements solved in {:.0} ms. Peak von Mises {:.4} at ({:.3}, {:.3}, {:.3}) away from supports; max displacement {:.4e}.",
        sm.nodes, sm.elements, ms, sm.max_von_mises_free, sm.max_von_mises_free_at[0], sm.max_von_mises_free_at[1], sm.max_von_mises_free_at[2], sm.max_displacement
    ));
    s.echo(format!("Mesh: {}: {}.", sm.convergence.status.label(), sm.convergence.reason));
    {
        let f = fea_mut(s)?;
        f.results3 = Some(Arc::new(r));
        f.solve_ms = ms;
    }
    if bool_or(p, "plot", true) {
        let mut pp = p.clone();
        if let Some(o) = pp.as_object_mut() {
            o.remove("plot");
        }
        super::plot3::run_plot3(s, &pp)?;
    }
    Ok(summary)
}

/// FEA.SOLVE's mesh check on a linear 3D solve (`convergence: false` skips it, saying so).
pub(crate) fn check_mesh3(study: &Study3, r: &mut Results3, p: &Value) {
    if bool_or(p, "convergence", true) {
        bench_fea::convergence::check3(study, r);
    } else {
        r.summary.convergence = bench_fea::Convergence::not_checked("the convergence check was turned off (convergence: false)");
    }
}

/// Elastic-plastic and contact stages say why their mesh is not checked.
pub(crate) fn mark_stages_unchecked(stages: &mut [bench_fea::solid::Stage3]) {
    for (_, stage) in stages {
        stage.summary.convergence =
            bench_fea::Convergence::not_checked("elastic-plastic and contact studies are not checked yet; refine the mesh and compare by hand");
    }
}

pub(crate) fn summary3_json(study: &Study3, r: &Results3, ms: f64, u: &Units) -> Value {
    let sm = &r.summary;
    let (peak, peak_at, basis) = sm.judged_peak();
    json!({
        "study": study.name,
        "analysis": "3D solid",
        "geometry": study.describe(),
        "material": study.material.name,
        "units": { "length": u.length, "force": u.force, "stress": u.stress },
        "nodes": sm.nodes, "elements": sm.elements, "dofs": sm.dofs,
        "matrixEntries": sm.matrix_entries, "factorEntries": sm.factor_entries,
        "solveMs": ms,
        "maxVonMises": sm.max_von_mises, "maxVonMisesAt": sm.max_von_mises_at,
        "peakVonMises": peak, "peakVonMisesAt": peak_at, "peakBasis": basis,
        "maxPrincipal": sm.max_principal, "minPrincipal": sm.min_principal,
        "maxDisplacement": sm.max_displacement, "maxDisplacementAt": sm.max_displacement_at,
        "safetyFactor": sm.safety_factor,
        "appliedLoad": sm.applied, "reactions": sm.reactions,
        "equilibriumError": sm.equilibrium_error, "residual": sm.residual,
        "warnings": sm.warnings,
        "convergence": sm.convergence,
    })
}

/// Cylindrical components about the Y axis at point `q`: (σrr, σθθ, σyy).
pub(crate) fn cylindrical(st: [f64; 6], q: [f64; 3]) -> (f64, f64, f64) {
    let r = q[0].hypot(q[2]);
    if r <= 0.0 {
        return (st[0], st[2], st[1]);
    }
    let (c, sn) = (q[0] / r, q[2] / r);
    let srr = st[0] * c * c + st[2] * sn * sn + 2.0 * st[5] * sn * c;
    let stt = st[0] * sn * sn + st[2] * c * c - 2.0 * st[5] * sn * c;
    (srr, stt, st[1])
}

pub(crate) fn run_probe3(s: &mut Session, p: &Value) -> Result<Value> {
    let at = p.get("point").and_then(v3).ok_or_else(|| bad("fea.probe", "`point` [x, y, z] is required"))?;
    let r = fea(s)?.results3.clone().ok_or_else(|| bad("fea.probe", "no 3D results"))?;
    let d = |q: &[f64; 3]| ((q[0] - at[0]).powi(2) + (q[1] - at[1]).powi(2) + (q[2] - at[2]).powi(2)).sqrt();
    let i =
        (0..r.mesh.nodes.len()).min_by(|a, b| d(&r.mesh.nodes[*a]).total_cmp(&d(&r.mesh.nodes[*b]))).ok_or_else(|| bad("fea.probe", "empty mesh"))?;
    let (st, q) = (r.stress[i], r.mesh.nodes[i]);
    let pr = principal3(st);
    let (srr, stt, syy) = cylindrical(st, q);
    Ok(json!({
        "node": q, "distance": d(&q),
        "peeq": r.plastic_strain.as_ref().and_then(|v| v.get(i)),
        "contact": r.contact_pressure.as_ref().and_then(|v| v.get(i)),
        "u": r.displacement[i],
        "sx": st[0], "sy": st[1], "sz": st[2], "sxy": st[3], "syz": st[4], "szx": st[5],
        "p1": pr[0], "p2": pr[1], "p3": pr[2], "vonMises": r.von_mises[i],
        "aboutY": { "radial": srr, "hoop": stt, "axial": syy },
    }))
}

/// FEA.MESH in 3D: sweeps the mesh and draws it (no results needed).
pub(crate) fn run_mesh3(s: &mut Session, p: &Value) -> Result<Value> {
    if let Some(h) = super::super::size_param("fea.mesh", p, "size", false)? {
        let solid = solid_mut(s, "fea.mesh")?;
        if solid.mesh_size != Some(h) {
            solid.mesh_size = Some(h);
            fea_mut(s)?.results3 = None;
        }
    }
    let study = fea(s)?.solid.clone().ok_or_else(|| bad("fea.mesh", "not a 3D study"))?;
    let mesh = bench_fea::solid::sweep_mesh(&study).map_err(fea_err)?;
    let out = json!({ "nodes": mesh.nodes.len(), "elements": mesh.elements.len() + mesh.tets.len(), "kind": if mesh.tets.is_empty() { "wedge18" } else { "tet10" }, "faces": mesh.faces.len(), "warnings": mesh.warnings });
    if bool_or(p, "draw", true) {
        let n = mesh.nodes.len();
        let blank = Results3 {
            mesh,
            displacement: vec![[0.0; 3]; n],
            stress: vec![[0.0; 6]; n],
            von_mises: vec![0.0; n],
            summary: Default::default(),
            plastic_strain: None,
            contact_pressure: None,
        };
        let keep = fea(s)?.results3.clone();
        fea_mut(s)?.results3 = Some(Arc::new(blank));
        let mut pp = p.clone();
        if let Some(o) = pp.as_object_mut() {
            o.insert("field".into(), json!("mesh"));
        }
        let drawn = super::plot3::run_plot3(s, &pp);
        fea_mut(s)?.results3 = keep;
        drawn?;
    }
    Ok(out)
}
