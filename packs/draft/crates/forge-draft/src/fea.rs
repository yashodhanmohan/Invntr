//! Finite element analysis of 2D sections: FEA.STUDY, FEA.SUPPORT, FEA.LOAD, FEA.MESH, FEA.SOLVE,
//! FEA.PLOT, FEA.REPORT and friends.
//!
//! A study belongs to the open drawing ([`FeaState`] in its [`crate::DocState`]): its profile comes
//! from closed polylines, circles and regions (holes by nesting), its supports and loads pick the
//! boundary by segment, window or circle in drawing coordinates, so an agent that drafted the part
//! can point at the same coordinates. The solver is `forgecraft-fea`; results are drawn back into
//! the drawing as coloured 2D solids on the `FEA-RESULT` layer (with a legend), so they show on
//! screen, render over MCP and plot like any other geometry.

mod nl;
pub mod pick;
mod plot;
mod plot3;
mod report;
pub mod scene3;
mod solid3;
#[cfg(test)]
mod tests;

use std::sync::Arc;

use bench_draft_doc::{EntityKind, Handle, Space};
use bench_fea::{Analysis, Load, Material, Results, Selector, Study, Support};
use bench_draft_geom::{Polyline, Vec2};
use serde_json::{Value, json};

use super::{CommandSpec, bad, bool_or, f64_or, point_value, str_param, targets};
use crate::{EngineError, Result, Session};

pub use plot::Field;

/// Layers the analysis draws on. The profile finder skips them.
pub const RESULT_LAYER: &str = "FEA-RESULT";
pub const BC_LAYER: &str = "FEA-BC";
pub const MESH_LAYER: &str = "FEA-MESH";

/// The analysis of one drawing.
#[derive(Clone, Debug, Default)]
pub struct FeaState {
    pub study: Option<Study>,
    /// Unit labels for reports: length, force, stress.
    pub units: Units,
    pub results: Option<Arc<Results>>,
    /// Milliseconds the last mesh + solve took.
    pub solve_ms: f64,
    /// Entities the last FEA.PLOT / FEA.MESH drew (erased by the next one).
    pub drawn: Vec<Handle>,
    /// The field and deformation scale of the last plot.
    pub last_plot: Option<(Field, f64)>,
    /// The 3D solid swept from `study`'s profile (FEA.EXTRUDE / FEA.REVOLVE); while set, supports,
    /// loads, solve, plot and probe work in 3D.
    pub solid: Option<bench_fea::solid::Study3>,
    pub results3: Option<Arc<bench_fea::solid::Results3>>,
    /// The stages of the last elastic-plastic solve; `results` shows stage `stage`.
    pub nl: Option<Arc<bench_fea::NlResults>>,
    pub stage: usize,
    /// The stages of the last 3D elastic-plastic or contact solve; `results3` shows stage `stage`.
    pub nl3: Option<Arc<Vec<bench_fea::solid::Stage3>>>,
    /// The 3D view, `[azimuth, elevation]` in degrees (FEA.VIEW3, the 3D viewport's orbit): 3D
    /// plots and reports use it when they are not given a view.
    pub view3: Option<[f64; 2]>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Units {
    pub length: String,
    pub force: String,
    pub stress: String,
}

impl Default for Units {
    fn default() -> Self {
        Units { length: "mm".into(), force: "N".into(), stress: "MPa".into() }
    }
}

impl Units {
    fn parse(s: &str) -> Option<Units> {
        let u = |l: &str, f: &str, st: &str| Some(Units { length: l.into(), force: f.into(), stress: st.into() });
        match s.to_ascii_lowercase().replace([' ', '_', '/'], "-").as_str() {
            "mm-n-mpa" | "mm" | "si-mm" => u("mm", "N", "MPa"),
            "m-n-pa" | "m" | "si" => u("m", "N", "Pa"),
            "in-lbf-psi" | "in" | "inch" | "us" => u("in", "lbf", "psi"),
            _ => None,
        }
    }
}

const STUDY_PARAMS: &str = "{handles?: [closed polylines, circles, regions] (default: the selection, else every closed profile), loops?: [[[x,y],…]], analysis?: \"planeStress\"|\"planeStrain\"|\"axisymmetric\" (default planeStress; axisymmetric: x = radius, Y = axis), thickness?, material?: name or {name?, e, nu, yieldStrength?}, meshSize?, name?, units?: \"mm-N-MPa\"|\"m-N-Pa\"|\"in-lbf-psi\"}";
const AT_PARAMS: &str = "where: segment: [[x,y],[x,y]] | window: [[x,y],[x,y]] | circle: {center:[x,y], radius} | point: [x,y]; tol?";

pub fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec::new("fea.study", "New FEA Study", run_study).menu(&["Analyze", "New Study"]).params(STUDY_PARAMS).noundo(),
        CommandSpec::new("fea.material", "Study Material", run_material)
            .menu(&["Analyze", "Material"])
            .params("{name} from the library (fea.materials), or {name?, e, nu, yieldStrength?}; add hardening: {modulus} (linear, 0 = perfectly plastic) | {points: [[plastic strain, stress], …]} for an elastic-plastic solve")
            .enabled(has_study)
            .noundo(),
        CommandSpec::new("fea.materials", "Material Library", run_materials).params("→ the built-in materials (MPa)").enabled(super::always).noundo(),
        CommandSpec::new("fea.support", "Add Support", run_support)
            .menu(&["Analyze", "Supports"])
            .params("{segment|window|circle|point, type?: \"fixed\"|\"rollerX\" (slides along X)|\"rollerY\", x?: bool, y?: bool, label?, tol?}; 3D: {faces: [i] | box | plane | cylinder, x?, y?, z?, normal?: [x, y, z] (hold only along it: a slanted symmetry plane)}")
            .enabled(has_study)
            .interactive(pick::support)
            .noundo(),
        CommandSpec::new("fea.load", "Add Load", run_load)
            .menu(&["Analyze", "Loads"])
            .params("{type: \"pressure\" {p} | \"traction\" {t:[tx,ty]} | \"force\" {f:[fx,fy]} (total, spread evenly) | \"bearing\" {circle, f:[fx,fy]} (a pin in a hole: cosine pressure on the side it bears on) | \"gravity\" {density, g?: [gx,gy]} | \"displacement\" {u: [ux,uy], x?: bool, y?: bool (directions held; default both), taper? (along a segment: 0 at its ends, full from this far in)} — held at factor·u while a stage's factor is non-zero, let go at 0 (a roller pushed in and withdrawn); segment|window|circle|point, label?}")
            .enabled(has_study)
            .interactive(pick::load)
            .noundo(),
        CommandSpec::new("fea.remove", "Remove Study Item", run_remove)
            .params("{what: \"support\"|\"load\"|\"contact\"|\"zone\", index: 0-based} → removes one item (fea.info lists them)")
            .enabled(has_study)
            .noundo(),
        CommandSpec::new("fea.refine", "Refine Mesh Locally", run_refine)
            .params("{window: [[x,y],[x,y]], size} → elements of about `size` in the window, grading out to the study's mesh size | {clear: true}")
            .enabled(has_study)
            .noundo(),
        CommandSpec::new("fea.clear", "Clear Supports/Loads", run_clear).params("{what?: \"supports\"|\"loads\"|\"all\"|\"plot\"}").enabled(has_study).noundo(),
        CommandSpec::new("fea.stages", "Load Stages", nl::run_stages)
            .menu(&["Analyze", "Load Stages"])
            .params("{stages: [{name?, factors: [f per load] | {label: f}, increments? (10)}], maxIterations? (25), tolerance? (1e-5)} | {clear: true}. Each stage ramps every load from the previous stage's factor to its own; [1] then [0] loads and unloads (residual stress). Used when the material has `hardening` (elastic-plastic solve).")
            .enabled(has_study)
            .noundo(),
        CommandSpec::new("fea.zone", "Material Zone", nl::run_zone)
            .menu(&["Analyze", "Material Zone"])
            .params("{window: [[x,y],[x,y]], material: name or {e, nu, yieldStrength?, hardening?}, label?} → elements whose centroid is in the window take this material (separate bodies: a tube and its tubesheet)")
            .enabled(has_study)
            .interactive(pick::zone)
            .noundo(),
        CommandSpec::new("fea.contact", "Contact Pair", nl::run_contact)
            .menu(&["Analyze", "Contact"])
            .params("{slave: {segment|window|circle|point}, master: {segment|window|circle|point}, penalty? (× E/h, default 100), label?} → frictionless contact between two bodies' boundaries (solved by the nonlinear solver)")
            .enabled(has_study)
            .interactive(pick::contact)
            .noundo(),
        CommandSpec::new("fea.thermal", "Temperatures", nl::run_thermal)
            .menu(&["Analyze", "Temperatures"])
            .params("{reference (stress-free temperature), uniform: T} | {reference, fixed: [{segment|window|circle|point, t}], convection: [{…, h, tInf}], flux: [{…, q}]} (steady conduction; materials need conductivity) | {clear: true}. Materials need expansion (secant α); stages may ramp it with `thermal`.")
            .enabled(has_study)
            .noundo(),
        CommandSpec::new("fea.mesh", "Mesh", run_mesh).menu(&["Analyze", "Mesh"]).params("{size?, draw?: bool} → node and element counts, minimum angle").enabled(has_study),
        CommandSpec::new("fea.solve", "Solve", run_solve)
            .menu(&["Analyze", "Solve"])
            .params("{plot?: bool (default true), field?, deformed?, convergence?: bool (default true)} → summary: peak stress, displacement, reactions, safety factor, and `convergence`: whether the mesh is fine enough at the peaks (converged / notConverged / singular / notChecked, with the reason; linear 2D studies are re-solved three times with the mesh refined around each peak, imported 3D parts twice with spheres of finer tetrahedra)")
            .enabled(has_study),
        CommandSpec::new("fea.plot", "Plot Results", run_plot)
            .menu(&["Analyze", "Plot Results"])
            .params("{field?: \"vonMises\"|\"u\"|\"ux\"|\"uy\"|\"sx\"|\"sy\"|\"sxy\"|\"s3\" (hoop / σz)|\"p1\"|\"p2\"|\"peeq\" (plastic strain), stage?: name or index (elastic-plastic), deformed?: true | scale, bands?: 4..24, legend?: bool; 3D: view?: front|back|left|right|top|bottom, azimuth?, elevation?, edges?, faceLabels? (number the CAD faces of an imported part)}")
            .enabled(has_results),
        CommandSpec::new("fea.view3", "Set 3D View", run_view3)
            .params("{view?: front|back|left|right|top|bottom|iso, azimuth?, elevation?} → the 3D view 3D plots and reports use when not given one (the 3D viewport's orbit sets it too): {azimuth, elevation} in degrees; azimuth about Y from +Z toward +X, elevation above the XZ plane (±90)")
            .noundo(),
        CommandSpec::new("fea.probe", "Probe Results", run_probe).params("{point: [x,y]} → displacement and stresses at the nearest node | {line: [[x,y],[x,y]], field?, n? (50)} → the field along the line, one curve per stage: {curves: [{name, points: [[distance, value], …]}]} (points off the part are left out)").enabled(has_results).noundo(),
        CommandSpec::new("fea.info", "Study Info", run_info).params("→ the study (JSON) and the last summary").enabled(has_study).noundo(),
        CommandSpec::new("fea.report", "Write Report", run_report)
            .menu(&["Analyze", "Write Report…"])
            .params("{path: folder (absolute; a relative path resolves against the app's working folder)} → report.html, contour.png, displacement.png, mesh.png, study.json, results.json")
            .enabled(has_results)
            .noundo(),
        CommandSpec::new("fea.extrude", "Extrude Study to 3D", solid3::run_extrude)
            .menu(&["Analyze", "3D", "Extrude"])
            .params("{depth, layers? (default ≈ depth / mesh size), meshSize?} → the profile extruded along +Z into a 3D solid study")
            .enabled(has_study)
            .noundo(),
        CommandSpec::new("fea.revolve", "Revolve Study to 3D", solid3::run_revolve)
            .menu(&["Analyze", "3D", "Revolve"])
            .params("{angle? (degrees, default 360), segments?, meshSize?} → the profile revolved about the Y axis (x = radius; must stay at x > 0)")
            .enabled(has_study)
            .noundo(),
        CommandSpec::new("fea.import", "Import CAD Part", solid3::run_import)
            .menu(&["Analyze", "3D", "Import CAD Part…"])
            .params("{path: STEP file (absolute) | step: STEP text | sample: true (a 100×40×10 plate with a Ø12 hole), part?: index, name or \"all\" (every solid as one study, faces numbered on; default the first solid), name?, material?: name or {e, nu, yieldStrength?}, meshSize? (default 1/20 of the part's diagonal), chord? (facet tolerance; default meshSize/40)} → a 3D study of the part: its CAD faces (index, area, centroid, planar normal) for fea.support / fea.load {faces: [i, …]}")
            .noundo(),
        CommandSpec::new("fea.flat", "Back to 2D", solid3::run_flat).menu(&["Analyze", "3D", "Back to 2D"]).params("→ drop the 3D solid; the 2D study stays").enabled(has_study).noundo(),
        CommandSpec::new("fea.save", "Save Study", run_save).params("{path} (.json, absolute)").enabled(has_study).noundo(),
        CommandSpec::new("fea.open", "Open Study", run_open).params("{path} (.json) | {study: {…}} (the study itself, as fea.info returns it)").noundo(),
    ]
}

fn has_study(s: &Session) -> std::result::Result<(), String> {
    match s.state() {
        Ok(st) if fea_of(st).study.is_some() || fea_of(st).solid.is_some() => Ok(()),
        Ok(_) => Err("no FEA study: run fea.study first".into()),
        Err(_) => Err("no drawing open".into()),
    }
}

fn has_results(s: &Session) -> std::result::Result<(), String> {
    has_study(s)?;
    match s.state() {
        Ok(st) if fea_of(st).results.is_some() || fea_of(st).results3.is_some() => Ok(()),
        _ => Err("no results: run fea.solve first".into()),
    }
}

static NO_STUDY: std::sync::LazyLock<FeaState> = std::sync::LazyLock::new(FeaState::default);

/// The drawing's FEA state, kept in the engine's per-drawing [`bench_draft_engine::AppData`].
pub(crate) fn fea_of(st: &bench_draft_engine::DocState) -> &FeaState {
    st.app.get::<FeaState>().unwrap_or(&NO_STUDY)
}

pub(crate) fn fea(s: &Session) -> Result<&FeaState> {
    Ok(fea_of(s.state()?))
}

pub(crate) fn fea_mut(s: &mut Session) -> Result<&mut FeaState> {
    Ok(s.state_mut()?.app.get_mut::<FeaState>())
}

fn study_mut<'a>(s: &'a mut Session, cmd: &str) -> Result<&'a mut Study> {
    fea_mut(s)?.study.as_mut().ok_or_else(|| bad(cmd, "no FEA study: run fea.study first"))
}

/// Any change to the study makes old results stale.
fn invalidate(s: &mut Session) -> Result<()> {
    let f = fea_mut(s)?;
    f.results = None;
    f.nl = None;
    f.results3 = None;
    f.nl3 = None;
    // Keep a 3D solid's profile settings in step with the 2D study it came from.
    if let (Some(st), Some(solid)) = (&f.study, &mut f.solid) {
        solid.material = st.material.clone();
        solid.mesh_size = st.mesh_size;
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// fea.study

fn run_study(s: &mut Session, p: &Value) -> Result<Value> {
    const C: &str = "fea.study";
    let loops = match p.get("loops") {
        Some(v) => loops_param(v).ok_or_else(|| bad(C, "`loops` must be an array of loops of [x, y] points"))?,
        None => profile_loops(s, p)?,
    };
    if loops.is_empty() {
        return Err(bad(C, "no closed profile: draw a closed polyline, circle or region, or pass `loops`"));
    }
    let analysis = match str_param(p, "analysis") {
        Some(a) => Analysis::parse(a).ok_or_else(|| bad(C, format!("unknown analysis `{a}`: planeStress, planeStrain or axisymmetric")))?,
        None => Analysis::PlaneStress,
    };
    let material = match p.get("material") {
        Some(m) => material_param(C, m)?,
        None => Material::steel_mpa(),
    };
    let mut study = Study::new(str_param(p, "name").unwrap_or("Study 1"), loops, analysis, material);
    study.thickness = f64_or(p, "thickness", 1.0);
    study.mesh_size = super::size_param(C, p, "meshSize", false)?;
    study.check().map_err(|e| bad(C, e.to_string()))?;
    let units = match str_param(p, "units") {
        Some(u) => Units::parse(u).ok_or_else(|| bad(C, format!("unknown units `{u}`: mm-N-MPa, m-N-Pa or in-lbf-psi")))?,
        None => Units::default(),
    };
    let info = profile_info(&study);
    s.echo(format!(
        "FEA study \"{}\": {} loop(s), area {:.4}, {}; material {}.",
        study.name,
        study.loops.len(),
        info["area"].as_f64().unwrap_or(0.0),
        analysis.label(),
        study.material.name
    ));
    let st = fea_mut(s)?;
    st.study = Some(study);
    st.units = units;
    st.results = None;
    Ok(info)
}

fn profile_info(study: &Study) -> Value {
    let mut areas: Vec<f64> = study.loops.iter().map(|l| shoelace(l).abs()).collect();
    areas.sort_by(|a, b| b.total_cmp(a));
    // Parity nesting: the biggest loop is solid, holes subtract. Good enough for a summary.
    let area = areas.first().copied().unwrap_or(0.0) - areas.iter().skip(1).sum::<f64>();
    json!({
        "name": study.name,
        "loops": study.loops.len(),
        "vertices": study.loops.iter().map(Vec::len).sum::<usize>(),
        "area": area,
        "size": study.size(),
        "analysis": study.analysis,
        "material": study.material,
        "thickness": study.thickness,
        "meshSize": study.effective_mesh_size(),
    })
}

fn shoelace(l: &[[f64; 2]]) -> f64 {
    let n = l.len();
    (0..n).map(|i| l[i][0] * l[(i + 1) % n][1] - l[(i + 1) % n][0] * l[i][1]).sum::<f64>() * 0.5
}

fn loops_param(v: &Value) -> Option<Vec<Vec<[f64; 2]>>> {
    v.as_array()?.iter().map(|l| l.as_array()?.iter().map(|p| point_value(p).map(|q| [q.x, q.y])).collect::<Option<Vec<_>>>()).collect()
}

/// The closed profiles among the given handles, the selection, or (with neither) every closed
/// polyline, circle and region in the current space that isn't on an FEA layer.
fn profile_loops(s: &Session, p: &Value) -> Result<Vec<Vec<[f64; 2]>>> {
    let explicit = p.get("handles").is_some() || p.get("handle").is_some();
    let mut hs = targets(s, p)?;
    let d = s.doc()?;
    if hs.is_empty() && !explicit {
        let space = s.space();
        hs = d.space(&space).map(|st| st.iter().filter(|e| !is_fea_layer(&e.common.layer)).map(|e| e.handle).collect()).unwrap_or_default();
    }
    let mut ents = Vec::new();
    for h in &hs {
        let e = d.entity(*h).ok_or_else(|| bad("fea.study", format!("no object with handle {}", h.hex())))?;
        ents.push(e.kind.clone());
    }
    // A tolerance for arcs: 1/2000 of the overall size, and fine enough that no facet is longer
    // than half an element (a facet longer than an element puts a corner in the model, and its
    // stress grows without bound as the mesh is refined). A facet of a radius-r arc at chord
    // tolerance t is √(8 r t) long, so t ≤ h²/(32 r) for every r up to the part's size.
    let size = ents.iter().filter_map(kind_bounds).fold(0.0f64, |m, b| m.max(b.width().max(b.height())));
    let h = p.get("meshSize").and_then(Value::as_f64).filter(|h| h.is_finite() && *h > 0.0).unwrap_or(size / 30.0);
    let tol = (size / 2000.0).min(h * h / (32.0 * size.max(1e-12))).max(size * 1e-6).max(1e-9);
    let mut loops = Vec::new();
    for k in &ents {
        loops.extend(entity_loops(k, tol, explicit)?);
    }
    Ok(loops)
}

fn is_fea_layer(l: &str) -> bool {
    [RESULT_LAYER, BC_LAYER, MESH_LAYER].iter().any(|n| l.eq_ignore_ascii_case(n))
}

fn kind_bounds(k: &EntityKind) -> Option<bench_draft_geom::Bounds2> {
    match k {
        EntityKind::LwPolyline(pl) if pl.closed => Some(Polyline { vertices: pl.vertices.clone(), closed: true }.bounds()),
        EntityKind::Circle(c) => Some(bench_draft_geom::Bounds2::from_points([
            c.center.xy() - Vec2::new(c.radius, c.radius),
            c.center.xy() + Vec2::new(c.radius, c.radius),
        ])),
        EntityKind::Region(r) => Some(r.bounds()),
        _ => None,
    }
}

/// The loops of one entity. Open curves and other types are skipped when found by the
/// automatic search and refused when named explicitly.
fn entity_loops(k: &EntityKind, tol: f64, explicit: bool) -> Result<Vec<Vec<[f64; 2]>>> {
    let pts = |v: Vec<Vec2>| -> Vec<[f64; 2]> {
        let mut out: Vec<[f64; 2]> = v.into_iter().map(|p| [p.x, p.y]).collect();
        if out.len() > 1 && out.first() == out.last() {
            out.pop();
        }
        out
    };
    match k {
        EntityKind::LwPolyline(pl) if pl.closed => Ok(vec![pts(Polyline { vertices: pl.vertices.clone(), closed: true }.tessellate(tol))]),
        EntityKind::Circle(c) if c.radius > 0.0 && c.radius.is_finite() => {
            let n = (std::f64::consts::PI / (1.0 - tol / c.radius).clamp(-1.0, 1.0).acos()).ceil().clamp(16.0, 720.0) as usize;
            let ctr = c.center.xy();
            Ok(vec![(0..n).map(|i| Vec2::polar(ctr, c.radius, std::f64::consts::TAU * i as f64 / n as f64)).map(|p| [p.x, p.y]).collect()])
        }
        EntityKind::Region(r) => Ok(r.tessellate(tol).into_iter().map(pts).collect()),
        _ if explicit => Err(bad("fea.study", format!("a {} is not a closed profile: use closed polylines, circles or regions", k.type_name()))),
        _ => Ok(Vec::new()),
    }
}

pub(crate) fn material_param(cmd: &str, m: &Value) -> Result<Material> {
    let mut mat = material_base(cmd, m)?;
    if let Some(y) = m.get("yieldStrength").or_else(|| m.get("yield")).and_then(Value::as_f64) {
        mat.yield_strength = Some(y);
    }
    if let Some(h) = m.get("hardening") {
        mat.hardening = Some(nl::hardening_param(cmd, h)?);
    }
    if let Some(a) = m.get("expansion").and_then(Value::as_f64) {
        mat.expansion = Some(a);
    }
    if let Some(k) = m.get("conductivity").and_then(Value::as_f64) {
        mat.conductivity = Some(k);
    }
    if let Some(c) = m.get("curves") {
        mat.curves = Some(
            serde_json::from_value(c.clone())
                .map_err(|e| bad(cmd, format!("`curves` is {{e?, expansion?, yieldStrength?, conductivity?: [[T, value], …]}}: {e}")))?,
        );
    }
    Ok(mat)
}

fn material_base(cmd: &str, m: &Value) -> Result<Material> {
    if let Some(name) = m.as_str() {
        return Material::find(name).ok_or_else(|| bad(cmd, format!("no material `{name}` in the library (fea.materials lists them)")));
    }
    if let Some(name) = m.get("name").and_then(Value::as_str)
        && m.get("e").is_none()
    {
        return Material::find(name).ok_or_else(|| bad(cmd, format!("no material `{name}` in the library")));
    }
    let e = m.get("e").and_then(Value::as_f64).ok_or_else(|| bad(cmd, "a material needs `e` (Young's modulus) and `nu`"))?;
    let nu = m.get("nu").and_then(Value::as_f64).ok_or_else(|| bad(cmd, "a material needs `nu` (Poisson's ratio)"))?;
    let yield_strength = m.get("yieldStrength").or_else(|| m.get("yield")).and_then(Value::as_f64);
    Ok(Material {
        name: m.get("name").and_then(Value::as_str).unwrap_or("Custom").into(),
        e,
        nu,
        yield_strength,
        hardening: None,
        expansion: None,
        conductivity: None,
        curves: None,
    })
}

fn run_material(s: &mut Session, p: &Value) -> Result<Value> {
    let m = material_param("fea.material", p.get("material").unwrap_or(p))?;
    if let Some(solid) = fea_mut(s)?.solid.as_mut() {
        // A 3D study takes the material too (a part has no 2D study at all).
        solid.material = m.clone();
        solid.check().map_err(|e| bad("fea.material", e.to_string()))?;
        if fea(s)?.study.is_none() {
            invalidate(s)?;
            fea_mut(s)?.results3 = None;
            return Ok(json!({ "material": m }));
        }
    }
    let study = study_mut(s, "fea.material")?;
    let old = std::mem::replace(&mut study.material, m.clone());
    if let Err(e) = study.check() {
        study.material = old;
        return Err(bad("fea.material", e.to_string()));
    }
    invalidate(s)?;
    Ok(json!({ "material": m }))
}

fn run_materials(_: &mut Session, _: &Value) -> Result<Value> {
    Ok(json!({ "units": "MPa (N/mm²)", "materials": Material::library() }))
}

// ---------------------------------------------------------------------------------------------
// supports and loads

/// The boundary selector of a support or load.
pub(crate) fn at_param(cmd: &str, p: &Value) -> Result<Selector> {
    let tol = p.get("tol").and_then(Value::as_f64).filter(|t| t.is_finite() && *t >= 0.0);
    let two = |key: &str| -> Option<[[f64; 2]; 2]> {
        let a = p.get(key)?.as_array()?;
        let (p0, p1) = (point_value(a.first()?)?, point_value(a.get(1)?)?);
        Some([[p0.x, p0.y], [p1.x, p1.y]])
    };
    if let Some([a, b]) = two("segment").or_else(|| two("edge")) {
        return Ok(Selector::Segment { a, b, tol });
    }
    if let Some([min, max]) = two("window") {
        return Ok(Selector::Window { min, max });
    }
    if let Some(c) = p.get("circle").or_else(|| p.get("hole")) {
        let center = c.get("center").and_then(point_value).ok_or_else(|| bad(cmd, "`circle` needs `center` [x, y]"))?;
        let radius = c.get("radius").and_then(Value::as_f64).ok_or_else(|| bad(cmd, "`circle` needs `radius`"))?;
        return Ok(Selector::Circle { center: [center.x, center.y], radius, tol });
    }
    if let Some(pt) = p.get("point").and_then(point_value) {
        return Ok(Selector::Circle { center: [pt.x, pt.y], radius: 0.0, tol });
    }
    Err(bad(cmd, format!("say where: {AT_PARAMS}")))
}

fn run_support(s: &mut Session, p: &Value) -> Result<Value> {
    if solid3::is3d(s) {
        return solid3::run_support3(s, p);
    }
    const C: &str = "fea.support";
    let at = at_param(C, p)?;
    let (mut x, mut y) = match str_param(p, "type").map(str::to_ascii_lowercase).as_deref() {
        None | Some("fixed" | "fix" | "pin" | "encastre") => (true, true),
        Some("rollerx" | "slidex") => (false, true),
        Some("rollery" | "slidey" | "symmetryx") => (true, false),
        Some(t) => return Err(bad(C, format!("unknown support type `{t}`: fixed, rollerX or rollerY"))),
    };
    x = bool_or(p, "x", x);
    y = bool_or(p, "y", y);
    if !x && !y {
        return Err(bad(C, "a support must fix x, y or both"));
    }
    let label = str_param(p, "label").map(str::to_string).unwrap_or_else(|| format!("Support {}", count(s, true) + 1));
    let sup = Support { at, x, y, label };
    let st = study_mut(s, C)?;
    st.supports.push(sup.clone());
    st.check().map_err(|e| bad(C, e.to_string()))?;
    invalidate(s)?;
    Ok(json!({ "support": sup, "supports": count(s, true) }))
}

fn count(s: &Session, supports: bool) -> usize {
    s.state().ok().and_then(|st| fea_of(st).study.as_ref()).map(|st| if supports { st.supports.len() } else { st.loads.len() }).unwrap_or(0)
}

fn vec2_param(p: &Value, key: &str) -> Option<[f64; 2]> {
    p.get(key).and_then(point_value).map(|v| [v.x, v.y])
}

fn run_load(s: &mut Session, p: &Value) -> Result<Value> {
    if solid3::is3d(s) {
        return solid3::run_load3(s, p);
    }
    const C: &str = "fea.load";
    let label = str_param(p, "label").map(str::to_string).unwrap_or_else(|| format!("Load {}", count(s, false) + 1));
    let ty = str_param(p, "type").unwrap_or("pressure").to_ascii_lowercase();
    let load = match ty.as_str() {
        "pressure" => Load::Pressure { at: at_param(C, p)?, p: super::f64_req(C, p, "p")?, label },
        "traction" => Load::Traction { at: at_param(C, p)?, t: vec2_param(p, "t").ok_or_else(|| bad(C, "`t` [tx, ty] is required"))?, label },
        "force" => Load::Force { at: at_param(C, p)?, f: vec2_param(p, "f").ok_or_else(|| bad(C, "`f` [fx, fy] is required"))?, label },
        "bearing" | "pin" | "bolt" => {
            let at = at_param(C, p)?;
            let Selector::Circle { center, radius, .. } = at else {
                return Err(bad(C, "a bearing load needs `circle`: {center: [x, y], radius} (the hole the pin sits in)"));
            };
            Load::Bearing { center, radius, f: vec2_param(p, "f").ok_or_else(|| bad(C, "`f` [fx, fy] (the pin force) is required"))?, label }
        }
        "displacement" | "roller" | "set" => {
            let v = vec2_param(p, "u").ok_or_else(|| bad(C, "`u` [ux, uy] (the movement at factor 1) is required"))?;
            let taper = p.get("taper").and_then(Value::as_f64).unwrap_or(0.0);
            if !(taper.is_finite() && taper >= 0.0) {
                return Err(bad(C, "`taper` must be 0 or more"));
            }
            Load::Displacement { at: at_param(C, p)?, u: v, x: bool_or(p, "x", true), y: bool_or(p, "y", true), taper, label }
        }
        "gravity" | "body" => {
            let density = super::f64_req(C, p, "density")?;
            let units = &fea(s)?.units;
            let g = match units.length.as_str() {
                "m" => 9.81,
                "in" => 386.09,
                _ => 9810.0,
            };
            Load::Body { a: vec2_param(p, "g").or_else(|| vec2_param(p, "a")).unwrap_or([0.0, -g]), density, label }
        }
        t => return Err(bad(C, format!("unknown load type `{t}`: pressure, traction, force, bearing or gravity"))),
    };
    let st = study_mut(s, C)?;
    st.loads.push(load.clone());
    st.check().map_err(|e| bad(C, e.to_string()))?;
    invalidate(s)?;
    Ok(json!({ "load": load, "loads": count(s, false) }))
}

fn run_remove(s: &mut Session, p: &Value) -> Result<Value> {
    const C: &str = "fea.remove";
    let what = str_param(p, "what").unwrap_or("").to_ascii_lowercase();
    let i = p.get("index").and_then(Value::as_u64).ok_or_else(|| bad(C, "`index` (0-based) is required"))? as usize;
    if let Some(solid) = fea_mut(s)?.solid.as_mut() {
        let kind = what.trim_end_matches('s');
        let n = match kind {
            "support" => solid.supports.len(),
            "load" => solid.loads.len(),
            w => return Err(bad(C, format!("unknown `what` `{w}` in 3D: support or load"))),
        };
        if i >= n {
            return Err(bad(C, format!("no {what} {i}: there are {n}")));
        }
        let removed = if kind == "support" { json!(solid.supports.remove(i)) } else { json!(solid.loads.remove(i)) };
        fea_mut(s)?.results3 = None;
        return Ok(json!({ "removed": removed }));
    }
    let st = study_mut(s, C)?;
    let n = match what.trim_end_matches('s') {
        "support" => st.supports.len(),
        "load" => st.loads.len(),
        "contact" => st.contacts.len(),
        "zone" => st.zones.len(),
        w => return Err(bad(C, format!("unknown `what` `{w}`: support, load, contact or zone"))),
    };
    if i >= n {
        return Err(bad(C, format!("no {what} {i}: there are {n}")));
    }
    let removed = match what.trim_end_matches('s') {
        "support" => json!(st.supports.remove(i)),
        "load" => json!(st.loads.remove(i)),
        "contact" => json!(st.contacts.remove(i)),
        _ => json!(st.zones.remove(i)),
    };
    invalidate(s)?;
    Ok(json!({ "removed": removed }))
}

fn run_refine(s: &mut Session, p: &Value) -> Result<Value> {
    const C: &str = "fea.refine";
    let st = study_mut(s, C)?;
    if bool_or(p, "clear", false) {
        st.refine.clear();
    } else {
        let w = p.get("window").and_then(Value::as_array).ok_or_else(|| bad(C, "`window` [[x,y],[x,y]] is required"))?;
        let corner = |i: usize| w.get(i).and_then(point_value).map(|q| [q.x, q.y]).ok_or_else(|| bad(C, "`window` [[x,y],[x,y]] is required"));
        let size = p.get("size").and_then(Value::as_f64).ok_or_else(|| bad(C, "`size` is required"))?;
        st.refine.push(bench_fea::Refine { window: [corner(0)?, corner(1)?], size });
        if let Err(e) = st.check() {
            st.refine.pop();
            return Err(bad(C, e.to_string()));
        }
    }
    let n = st.refine.len();
    invalidate(s)?;
    Ok(json!({ "windows": n }))
}

fn run_clear(s: &mut Session, p: &Value) -> Result<Value> {
    let what = str_param(p, "what").unwrap_or("all").to_ascii_lowercase();
    if what == "plot" {
        let n = plot::erase_drawn(s)?;
        return Ok(json!({ "erased": n }));
    }
    if let Some(solid) = fea_mut(s)?.solid.as_mut() {
        match what.as_str() {
            "supports" => solid.supports.clear(),
            "loads" => solid.loads.clear(),
            "all" => {
                solid.supports.clear();
                solid.loads.clear();
            }
            w => return Err(bad("fea.clear", format!("unknown `what` `{w}`: supports, loads, all or plot"))),
        }
        invalidate(s)?;
        return Ok(Value::Null);
    }
    let st = study_mut(s, "fea.clear")?;
    match what.as_str() {
        "supports" => st.supports.clear(),
        "loads" => st.loads.clear(),
        "all" => {
            st.supports.clear();
            st.loads.clear();
        }
        w => return Err(bad("fea.clear", format!("unknown `what` `{w}`: supports, loads, all or plot"))),
    }
    invalidate(s)?;
    Ok(Value::Null)
}

// ---------------------------------------------------------------------------------------------
// mesh, solve, probe

fn run_mesh(s: &mut Session, p: &Value) -> Result<Value> {
    let size = super::size_param("fea.mesh", p, "size", false)?;
    if solid3::is3d(s) {
        // A swept solid copies its size from the 2D study it came from; a part has none.
        if let (Some(h), Some(st)) = (size, fea_mut(s)?.study.as_mut()) {
            st.mesh_size = Some(h);
        }
        invalidate(s)?;
        return solid3::run_mesh3(s, p);
    }
    let st = study_mut(s, "fea.mesh")?;
    if size.is_some() {
        st.mesh_size = size;
    }
    let st = study_mut(s, "fea.mesh")?;
    let mesh = bench_fea::mesh_profile(st).map_err(fea_err)?;
    let out = json!({ "nodes": mesh.nodes.len(), "elements": mesh.elements.len(), "minAngleDeg": mesh.min_angle_deg, "meshSize": st.effective_mesh_size(), "warnings": mesh.warnings });
    invalidate(s)?;
    if bool_or(p, "draw", true) {
        plot::draw_mesh(s, &mesh)?;
    }
    Ok(out)
}

fn fea_err(e: bench_fea::FeaError) -> EngineError {
    EngineError::Other(e.to_string())
}

fn run_solve(s: &mut Session, p: &Value) -> Result<Value> {
    if solid3::is3d(s) {
        return solid3::run_solve3(s, p);
    }
    let job = solve_job(s, p)?;
    let solved = job.run(None)?;
    finish_solve(s, &job, solved)
}

/// A 2D solve taken out of the session so it can run on another thread (the window's background
/// solve): [`solve_job`], then [`SolveJob::run`] anywhere, then [`finish_solve`] on the session.
#[derive(Clone, Debug)]
pub struct SolveJob {
    study: JobStudy,
    params: Value,
}

#[derive(Clone, Debug)]
enum JobStudy {
    Flat(Study),
    Solid(bench_fea::solid::Study3),
}

/// What [`SolveJob::run`] computed, with the milliseconds it took.
pub enum Solved {
    Linear(Box<Results>, f64),
    Nonlinear(bench_fea::NlResults, f64),
    Solid(Box<bench_fea::solid::Results3>, f64),
    SolidStages(Vec<bench_fea::solid::Stage3>, f64),
}

/// The open drawing's study (2D or 3D), checked and ready to solve; `p` are FEA.SOLVE's
/// parameters.
pub fn solve_job(s: &Session, p: &Value) -> Result<SolveJob> {
    if let Some(solid) = fea(s)?.solid.clone() {
        if solid.loads.is_empty() {
            return Err(bad("fea.solve", "the study has no loads: add one with fea.load"));
        }
        return Ok(SolveJob { study: JobStudy::Solid(solid), params: p.clone() });
    }
    let study = fea(s)?.study.clone().ok_or_else(|| bad("fea.solve", "no FEA study"))?;
    if study.loads.is_empty() && study.thermal.is_none() && study.contacts.is_empty() {
        return Err(bad("fea.solve", "the study has no loads: add one with fea.load (or temperatures with fea.thermal)"));
    }
    Ok(SolveJob { study: JobStudy::Flat(study), params: p.clone() })
}

impl SolveJob {
    pub fn is_nonlinear(&self) -> bool {
        match &self.study {
            JobStudy::Flat(st) => st.is_nonlinear(),
            JobStudy::Solid(st) => st.is_nonlinear(),
        }
    }
    /// A 3D solve (meshing and the direct solve report no progress and cannot stop midway).
    pub fn is_3d(&self) -> bool {
        matches!(self.study, JobStudy::Solid(_))
    }
    /// Mesh and solve, reporting to `progress` (elastic-plastic solves) and stopping when it is
    /// cancelled.
    pub fn run(&self, progress: Option<&bench_fea::Progress>) -> Result<Solved> {
        let t0 = web_time::Instant::now();
        let ms = || t0.elapsed().as_secs_f64() * 1000.0;
        let study = match &self.study {
            JobStudy::Solid(st) if st.is_nonlinear() => {
                let mut r = bench_fea::solid::solve3_nonlinear(st, progress).map_err(fea_err)?;
                solid3::mark_stages_unchecked(&mut r);
                return Ok(Solved::SolidStages(r, ms()));
            }
            JobStudy::Solid(st) => {
                let mut r = bench_fea::solid::solve3(st).map_err(fea_err)?;
                solid3::check_mesh3(st, &mut r, &self.params);
                return Ok(Solved::Solid(Box::new(r), ms()));
            }
            JobStudy::Flat(st) => st,
        };
        if study.is_nonlinear() {
            let r = bench_fea::solve_nonlinear_with(study, progress).map_err(fea_err)?;
            return Ok(Solved::Nonlinear(r, ms()));
        }
        let mut r = bench_fea::solve(study).map_err(fea_err)?;
        if bool_or(&self.params, "convergence", true) {
            bench_fea::convergence::check(study, &mut r);
        } else {
            r.summary.convergence = bench_fea::Convergence::not_checked("the convergence check was turned off (convergence: false)");
        }
        Ok(Solved::Linear(Box::new(r), ms()))
    }
}

/// Attach a finished job's results to the drawing's study (and plot them, unless the job said
/// `plot: false`). Refused when the study changed while it solved.
pub fn finish_solve(s: &mut Session, job: &SolveJob, solved: Solved) -> Result<Value> {
    let r = attach_job(s, job, solved);
    // Outside a command nothing marks the drawing changed, and a contour can have exactly as
    // many entities as the picture it replaces: tell the window to redraw.
    if let Ok(st) = s.state_mut() {
        st.revision += 1;
    }
    r
}

fn attach_job(s: &mut Session, job: &SolveJob, solved: Solved) -> Result<Value> {
    let changed = || bad("fea.solve", "the study changed while it was solving; solve again");
    let p = &job.params;
    let study = match &job.study {
        JobStudy::Solid(st) => {
            if fea(s)?.solid.as_ref() != Some(st) {
                return Err(changed());
            }
            return match solved {
                Solved::Solid(r, ms) => solid3::attach3(s, p, st, *r, ms),
                Solved::SolidStages(r, ms) => solid3::attach3_stages(s, p, st, r, ms),
                _ => Err(bad("fea.solve", "a 2D result for a 3D study")),
            };
        }
        JobStudy::Flat(st) => st,
    };
    if fea(s)?.study.as_ref() != Some(study) {
        return Err(changed());
    }
    let (r, ms) = match solved {
        Solved::Nonlinear(r, ms) => return nl::attach_nl(s, p, study, r, ms),
        Solved::Linear(r, ms) => (r, ms),
        Solved::Solid(..) | Solved::SolidStages(..) => return Err(bad("fea.solve", "a 3D result for a 2D study")),
    };
    let summary = summary_json(study, &r, ms, &fea(s)?.units);
    s.echo(format!(
        "FEA: {} nodes, {} elements solved in {:.0} ms. Peak von Mises {:.4} at ({:.3}, {:.3}); max displacement {:.4e}.",
        r.summary.nodes,
        r.summary.elements,
        ms,
        r.summary.max_von_mises,
        r.summary.max_von_mises_at[0],
        r.summary.max_von_mises_at[1],
        r.summary.max_displacement
    ));
    let c = &r.summary.convergence;
    s.echo(format!("Mesh: {}: {}.", c.status.label(), c.reason));
    {
        let st = fea_mut(s)?;
        st.results = Some(Arc::new(*r));
        st.solve_ms = ms;
    }
    if bool_or(p, "plot", true) {
        let mut pp = p.clone();
        if let Some(o) = pp.as_object_mut() {
            o.remove("plot");
        }
        plot::run_plot(s, &pp)?;
    }
    Ok(summary)
}

pub(crate) fn summary_json(study: &Study, r: &Results, ms: f64, u: &Units) -> Value {
    let sm = &r.summary;
    let (peak, peak_at, basis) = sm.judged_peak();
    json!({
        "study": study.name,
        "analysis": study.analysis,
        "material": study.material.name,
        "units": { "length": u.length, "force": u.force, "stress": u.stress },
        "nodes": sm.nodes, "elements": sm.elements, "dofs": sm.dofs, "minAngleDeg": sm.min_angle_deg,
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

fn run_view3(s: &mut Session, p: &Value) -> Result<Value> {
    const C: &str = "fea.view3";
    let [a0, e0] = fea(s)?.view3.unwrap_or([35.0, 25.0]);
    let preset = match str_param(p, "view").map(str::to_ascii_lowercase).as_deref() {
        None => None,
        Some("front") => Some([0.0, 0.0]),
        Some("back") => Some([180.0, 0.0]),
        Some("right") => Some([90.0, 0.0]),
        Some("left") => Some([-90.0, 0.0]),
        Some("top") => Some([0.0, 90.0]),
        Some("bottom") => Some([0.0, -90.0]),
        Some("iso") => Some([35.0, 25.0]),
        Some(other) => return Err(bad(C, format!("unknown view `{other}`: front, back, left, right, top, bottom or iso"))),
    };
    let num = |k: &str, d: f64| -> Result<f64> {
        match p.get(k) {
            None | Some(Value::Null) => Ok(d),
            Some(v) => v.as_f64().filter(|x| x.is_finite()).ok_or_else(|| bad(C, format!("`{k}` must be a finite number of degrees"))),
        }
    };
    let [a, e] = match preset {
        Some(v) => v,
        None => [num("azimuth", a0)?, num("elevation", e0)?],
    };
    let view = [a.rem_euclid(360.0), e.clamp(-90.0, 90.0)];
    fea_mut(s)?.view3 = Some(view);
    Ok(json!({ "azimuth": view[0], "elevation": view[1] }))
}

fn run_plot(s: &mut Session, p: &Value) -> Result<Value> {
    if solid3::is3d(s) {
        return plot3::run_plot3(s, p);
    }
    if let Some(st) = p.get("stage") {
        nl::show_stage(s, st)?;
    }
    plot::run_plot(s, p)
}

fn run_probe(s: &mut Session, p: &Value) -> Result<Value> {
    if solid3::is3d(s) {
        return solid3::run_probe3(s, p);
    }
    if let Some(line) = p.get("line").and_then(Value::as_array) {
        let end = |i: usize| line.get(i).and_then(point_value).ok_or_else(|| bad("fea.probe", "`line` is [[x,y],[x,y]]"));
        let field = match str_param(p, "field") {
            Some(f) => Field::parse(f).ok_or_else(|| bad("fea.probe", format!("unknown field `{f}`")))?,
            None => fea(s)?.last_plot.map(|(f, _)| f).unwrap_or(Field::VonMises),
        };
        let n = p.get("n").and_then(Value::as_u64).unwrap_or(50).clamp(2, 1000) as usize;
        let curves = along(s, end(0)?, end(1)?, n, field)?;
        let curves: Vec<Value> = curves.into_iter().map(|(name, pts)| json!({ "name": name, "points": pts })).collect();
        return Ok(json!({ "field": field.id(), "curves": curves }));
    }
    let at = super::point_req("fea.probe", p, "point")?;
    probe(s, at)
}

/// `field` at `n` points from `a` to `b`, for each stage of an elastic-plastic solve (else the
/// one result): (curve name, [[distance from a, value]]). Points farther than one element from
/// every node (off the part, across a gap) are left out.
pub fn along(s: &Session, a: Vec2, b: Vec2, n: usize, field: Field) -> Result<Vec<(String, Vec<[f64; 2]>)>> {
    let f = fea(s)?;
    let r = f.results.clone().ok_or_else(|| bad("fea.probe", "no results"))?;
    let study = f.study.clone().ok_or_else(|| bad("fea.probe", "no FEA study"))?;
    let runs: Vec<(String, Arc<Results>)> = match &f.nl {
        Some(nl) => nl.stages.iter().map(|st| (st.name.clone(), Arc::new(st.to_results(&study, &nl.mesh)))).collect(),
        None => vec![(study.name.clone(), r.clone())],
    };
    let reach = study.mesh_size.unwrap_or(study.size() / 30.0).max(1e-12);
    let nodes = &r.mesh.nodes;
    let samples: Vec<(f64, usize)> = (0..n)
        .filter_map(|k| {
            let t = k as f64 / (n - 1).max(1) as f64;
            let q = a + (b - a) * t;
            let d = |p: &[f64; 2]| (p[0] - q.x).hypot(p[1] - q.y);
            let i = (0..nodes.len()).min_by(|x, y| d(&nodes[*x]).total_cmp(&d(&nodes[*y])))?;
            (d(&nodes[i]) <= reach).then_some((t * a.dist(b), i))
        })
        .collect();
    Ok(runs
        .into_iter()
        .map(|(name, res)| {
            let v = field.values(&res);
            (name, samples.iter().filter_map(|(x, i)| v.get(*i).map(|y| [*x, *y])).collect())
        })
        .collect())
}

/// The 2D results at the node nearest `at` (FEA.PROBE's answer, for the window's hover readout).
pub fn probe(s: &Session, at: Vec2) -> Result<Value> {
    let r = fea(s)?.results.clone().ok_or_else(|| bad("fea.probe", "no results"))?;
    let d = |q: &[f64; 2]| (q[0] - at.x).hypot(q[1] - at.y);
    let i =
        (0..r.mesh.nodes.len()).min_by(|a, b| d(&r.mesh.nodes[*a]).total_cmp(&d(&r.mesh.nodes[*b]))).ok_or_else(|| bad("fea.probe", "empty mesh"))?;
    let st = r.stress[i];
    let (p1, p2) = bench_fea::principal(st);
    Ok(json!({
        "node": r.mesh.nodes[i], "distance": d(&r.mesh.nodes[i]),
        "ux": r.displacement[i][0], "uy": r.displacement[i][1],
        "sx": st[0], "sy": st[1], "sxy": st[2], "s3": st[3], "p1": p1, "p2": p2, "vonMises": r.von_mises[i],
        "peeq": r.plastic_strain.as_ref().and_then(|v| v.get(i)),
        "contact": r.contact_pressure.as_ref().and_then(|v| v.get(i)),
        "temperature": r.temperature.as_ref().and_then(|v| v.get(i)),
    }))
}

fn run_info(s: &mut Session, _: &Value) -> Result<Value> {
    let f = fea(s)?;
    let summary = match (&f.study, &f.results, &f.solid, &f.results3) {
        (_, _, Some(st), Some(r)) => solid3::summary3_json(st, r, f.solve_ms, &f.units),
        (Some(st), Some(r), None, _) => summary_json(st, r, f.solve_ms, &f.units),
        _ => Value::Null,
    };
    // A part's surface runs to megabytes: its faces stand for it.
    let solid = f.solid.as_ref().map(|st| {
        let mut v = serde_json::to_value(st).unwrap_or(Value::Null);
        if let Some(o) = v.as_object_mut()
            && st.part.is_some()
        {
            o.remove("part");
            o.insert("faces".into(), solid3::faces_json(st));
        }
        v
    });
    Ok(json!({ "study": f.study, "solid": solid, "mode": if f.solid.is_some() { "3D" } else { "2D" }, "summary": summary }))
}

fn run_report(s: &mut Session, p: &Value) -> Result<Value> {
    report::run(s, p)
}

fn run_save(s: &mut Session, p: &Value) -> Result<Value> {
    let path = str_param(p, "path").ok_or_else(|| bad("fea.save", "`path` is required"))?.to_string();
    let f = fea(s)?;
    let text = match &f.solid {
        Some(solid) => serde_json::to_string_pretty(solid),
        None => serde_json::to_string_pretty(&f.study),
    }
    .map_err(|e| EngineError::Other(e.to_string()))?;
    report::write_file(&path, text.as_bytes())?;
    Ok(json!({ "path": path }))
}

fn run_open(s: &mut Session, p: &Value) -> Result<Value> {
    let bytes = match p.get("study") {
        Some(inline) => serde_json::to_vec(inline).map_err(|e| bad("fea.open", e.to_string()))?,
        None => report::read_file(str_param(p, "path").ok_or_else(|| bad("fea.open", "`path` or `study` is required"))?)?,
    };
    // A 3D study file has a `sweep`; its profile becomes the 2D study.
    if let Ok(solid) = serde_json::from_slice::<bench_fea::solid::Study3>(&bytes) {
        solid.check().map_err(|e| bad("fea.open", e.to_string()))?;
        let mut base = solid.profile();
        base.mesh_size = solid.mesh_size;
        let info = json!({ "mode": "3D", "sweep": solid.sweep, "name": solid.name });
        let st = fea_mut(s)?;
        st.study = Some(base);
        st.solid = Some(solid);
        st.results = None;
        st.results3 = None;
        return Ok(info);
    }
    let study: Study = serde_json::from_slice(&bytes).map_err(|e| bad("fea.open", format!("not a study file: {e}")))?;
    study.check().map_err(|e| bad("fea.open", e.to_string()))?;
    let info = profile_info(&study);
    let st = fea_mut(s)?;
    st.study = Some(study);
    st.solid = None;
    st.results = None;
    st.results3 = None;
    st.nl = None;
    Ok(info)
}

/// The space FEA draws into (model space).
pub(crate) fn model() -> Space {
    Space::Model
}
