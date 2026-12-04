//! Elastic-plastic studies in the engine: hardening laws on materials, FEA.STAGES, the staged
//! solve, and switching the displayed stage.

use std::sync::Arc;

use bench_fea::{Contact, Convection, FixedTemperature, Hardening, HeatFlux, Nonlinear, Stage, Study, TempField, Thermal, Zone};
use serde_json::{Value, json};

use super::{bad, bool_or, fea, fea_mut, plot, str_param, summary_json};
use crate::{Result, Session};

/// `{modulus}` (or a bare number) for linear hardening, `{points: [[εp, σ], …]}` for a table.
pub(crate) fn hardening_param(cmd: &str, h: &Value) -> Result<Hardening> {
    if let Some(m) = h.as_f64().or_else(|| h.get("modulus").and_then(Value::as_f64)) {
        let hd = Hardening::Linear { modulus: m };
        return Ok(hd);
    }
    if let Some(pts) = h.get("points").and_then(Value::as_array) {
        let points: Option<Vec<[f64; 2]>> = pts.iter().map(|p| Some([p.get(0)?.as_f64()?, p.get(1)?.as_f64()?])).collect();
        return points.map(|points| Hardening::Table { points }).ok_or_else(|| bad(cmd, "`hardening.points` is [[plastic strain, stress], …]"));
    }
    Err(bad(cmd, "`hardening` is {modulus} (0 = perfectly plastic) or {points: [[plastic strain, stress], …]}"))
}

/// One stage's factors: an array in load order, or an object keyed by load label.
fn factors(cmd: &str, labels: &[String], v: &Value) -> Result<Vec<f64>> {
    if let Some(a) = v.as_array() {
        return a.iter().map(|x| x.as_f64().filter(|f| f.is_finite()).ok_or_else(|| bad(cmd, "stage factors must be numbers"))).collect();
    }
    if let Some(o) = v.as_object() {
        let mut f = vec![0.0; labels.len()];
        for (label, x) in o {
            let i = labels.iter().position(|l| l == label).ok_or_else(|| bad(cmd, format!("no load labelled `{label}`")))?;
            f[i] = x.as_f64().filter(|f| f.is_finite()).ok_or_else(|| bad(cmd, "stage factors must be numbers"))?;
        }
        return Ok(f);
    }
    Err(bad(cmd, "a stage's `factors` is an array (load order) or an object {load label: factor}"))
}

pub(crate) fn run_stages(s: &mut Session, p: &Value) -> Result<Value> {
    const C: &str = "fea.stages";
    let f = fea(s)?;
    let labels: Vec<String> = match (&f.solid, &f.study) {
        (Some(solid), _) => solid.loads.iter().map(|l| l.label().to_string()).collect(),
        (None, Some(st)) => st.loads.iter().map(|l| l.label().to_string()).collect(),
        (None, None) => return Err(bad(C, "no FEA study")),
    };
    if bool_or(p, "clear", false) {
        let f = fea_mut(s)?;
        if let Some(solid) = f.solid.as_mut() {
            solid.nonlinear = None;
        } else if let Some(st) = f.study.as_mut() {
            st.nonlinear = None;
        }
        return Ok(Value::Null);
    }
    let list = p.get("stages").and_then(Value::as_array).ok_or_else(|| bad(C, "`stages` (an array) is required"))?;
    let mut stages = Vec::with_capacity(list.len());
    for (i, st) in list.iter().enumerate() {
        let f = factors(C, &labels, st.get("factors").ok_or_else(|| bad(C, "each stage needs `factors`"))?)?;
        let increments = st.get("increments").and_then(Value::as_u64).map(|n| n.min(u64::from(u32::MAX)) as u32).unwrap_or(10);
        let thermal = st.get("thermal").and_then(Value::as_f64).filter(|v| v.is_finite());
        stages.push(Stage {
            name: str_param(st, "name").map(str::to_string).unwrap_or_else(|| format!("Stage {}", i + 1)),
            factors: f,
            increments,
            thermal,
        });
    }
    let mut nl = Nonlinear { stages, ..Nonlinear::default() };
    if let Some(m) = p.get("maxIterations").and_then(Value::as_u64) {
        nl.max_iterations = m.min(500) as u32;
    }
    if let Some(t) = p.get("tolerance").and_then(Value::as_f64) {
        nl.tolerance = t;
    }
    let f = fea_mut(s)?;
    if let Some(solid) = f.solid.as_mut() {
        solid.nonlinear = Some(nl.clone());
        f.results3 = None;
        f.nl3 = None;
        return Ok(json!({ "nonlinear": nl }));
    }
    let st = f.study.as_mut().ok_or_else(|| bad(C, "no FEA study"))?;
    st.nonlinear = Some(nl.clone());
    let f = fea_mut(s)?;
    f.results = None;
    f.nl = None;
    Ok(json!({ "nonlinear": nl }))
}

pub(crate) fn attach_nl(s: &mut Session, p: &Value, study: &Study, r: bench_fea::NlResults, ms: f64) -> Result<Value> {
    let last = r.stages.len().saturating_sub(1);
    let stages: Vec<Value> = r
        .stages
        .iter()
        .map(|st| {
            json!({
                "name": st.name, "factors": st.factors,
                "maxVonMises": st.max_von_mises, "maxVonMisesAt": st.max_von_mises_at,
                "maxPlasticStrain": st.max_plastic_strain, "maxDisplacement": st.max_displacement,
                "increments": st.iterations.len(), "newtonIterations": st.iterations.iter().sum::<u32>(),
                "applied": st.applied, "reactions": st.reactions, "equilibriumError": st.equilibrium_error,
                "maxContactPressure": st.max_contact_pressure,
            })
        })
        .collect();
    s.echo(format!("FEA elastic-plastic: {} stages, {} increments ({} cut), {:.0} ms.", r.stages.len(), r.increments, r.cuts, ms));
    let shown = r.stages.get(last).map(|st| st.to_results(study, &r.mesh)).ok_or_else(|| bad("fea.solve", "no stages"))?;
    let mut summary = summary_json(study, &shown, ms, &fea(s)?.units);
    if let Some(o) = summary.as_object_mut() {
        o.insert("analysisKind".into(), json!("elastic-plastic"));
        o.insert("stages".into(), json!(stages));
        o.insert("increments".into(), json!(r.increments));
        o.insert("cuts".into(), json!(r.cuts));
        o.insert("shownStage".into(), json!(r.stages.get(last).map(|st| st.name.clone())));
    }
    {
        let f = fea_mut(s)?;
        f.results = Some(Arc::new(shown));
        f.nl = Some(Arc::new(r));
        f.stage = last;
        f.solve_ms = ms;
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

/// Shows stage `which` (a name or an index) as the current results.
pub(crate) fn show_stage(s: &mut Session, which: &Value) -> Result<()> {
    let f = fea(s)?;
    let nl = f.nl.clone().ok_or_else(|| bad("fea.plot", "`stage` needs an elastic-plastic solve"))?;
    let study = f.study.clone().ok_or_else(|| bad("fea.plot", "no FEA study"))?;
    let i = match which {
        Value::Number(n) => n.as_u64().map(|v| v as usize),
        Value::String(name) => nl.stages.iter().position(|st| st.name.eq_ignore_ascii_case(name)),
        _ => None,
    }
    .filter(|i| *i < nl.stages.len())
    .ok_or_else(|| bad("fea.plot", format!("no stage {which}; the stages are {:?}", nl.stages.iter().map(|st| &st.name).collect::<Vec<_>>())))?;
    let r = nl.stages[i].to_results(&study, &nl.mesh);
    let f = fea_mut(s)?;
    f.results = Some(Arc::new(r));
    f.stage = i;
    Ok(())
}

pub(crate) fn run_zone(s: &mut Session, p: &Value) -> Result<Value> {
    const C: &str = "fea.zone";
    let w = p.get("window").and_then(Value::as_array).ok_or_else(|| bad(C, "`window` [[x,y],[x,y]] is required"))?;
    let corner = |i: usize| -> Result<[f64; 2]> {
        let q = w.get(i).and_then(super::super::point_value).ok_or_else(|| bad(C, "`window` [[x,y],[x,y]] is required"))?;
        Ok([q.x, q.y])
    };
    let material = super::material_param(C, p.get("material").ok_or_else(|| bad(C, "`material` is required"))?)?;
    let n = fea(s)?.study.as_ref().map(|st| st.zones.len()).unwrap_or(0);
    let zone = Zone {
        window: [corner(0)?, corner(1)?],
        material,
        label: str_param(p, "label").map(str::to_string).unwrap_or_else(|| format!("Zone {}", n + 1)),
    };
    let st = fea_mut(s)?.study.as_mut().ok_or_else(|| bad(C, "no FEA study"))?;
    st.zones.push(zone.clone());
    if let Err(e) = st.check() {
        st.zones.pop();
        return Err(bad(C, e.to_string()));
    }
    let f = fea_mut(s)?;
    f.results = None;
    f.nl = None;
    Ok(json!({ "zone": zone }))
}

pub(crate) fn run_contact(s: &mut Session, p: &Value) -> Result<Value> {
    const C: &str = "fea.contact";
    if super::solid3::is3d(s) {
        return super::solid3::run_contact3(s, p);
    }
    let side = |key: &str| -> Result<bench_fea::Selector> {
        super::at_param(C, p.get(key).ok_or_else(|| bad(C, format!("`{key}` (a location: segment, window, circle or point) is required")))?)
    };
    let n = fea(s)?.study.as_ref().map(|st| st.contacts.len()).unwrap_or(0);
    let c = Contact {
        slave: side("slave")?,
        master: side("master")?,
        penalty: p.get("penalty").and_then(Value::as_f64),
        label: str_param(p, "label").map(str::to_string).unwrap_or_else(|| format!("Contact {}", n + 1)),
    };
    let st = fea_mut(s)?.study.as_mut().ok_or_else(|| bad(C, "no FEA study"))?;
    st.contacts.push(c.clone());
    if let Err(e) = st.check() {
        st.contacts.pop();
        return Err(bad(C, e.to_string()));
    }
    let f = fea_mut(s)?;
    f.results = None;
    f.nl = None;
    Ok(json!({ "contact": c }))
}

pub(crate) fn run_thermal(s: &mut Session, p: &Value) -> Result<Value> {
    const C: &str = "fea.thermal";
    if bool_or(p, "clear", false) {
        if let Some(st) = fea_mut(s)?.study.as_mut() {
            st.thermal = None;
        }
        return Ok(Value::Null);
    }
    let reference = p.get("reference").and_then(Value::as_f64).unwrap_or(20.0);
    let list = |key: &str| p.get(key).and_then(Value::as_array).cloned().unwrap_or_default();
    let field = if let Some(t) = p.get("uniform").and_then(Value::as_f64) {
        TempField::Uniform { t }
    } else {
        let mut fixed = Vec::new();
        for v in list("fixed") {
            fixed.push(FixedTemperature {
                at: super::at_param(C, &v)?,
                t: v.get("t").and_then(Value::as_f64).ok_or_else(|| bad(C, "a fixed temperature needs `t`"))?,
            });
        }
        let mut convection = Vec::new();
        for v in list("convection") {
            let h = v.get("h").and_then(Value::as_f64).ok_or_else(|| bad(C, "convection needs `h`"))?;
            let t_inf = v.get("tInf").or_else(|| v.get("t")).and_then(Value::as_f64).ok_or_else(|| bad(C, "convection needs `tInf`"))?;
            convection.push(Convection { at: super::at_param(C, &v)?, h, t_inf });
        }
        let mut flux = Vec::new();
        for v in list("flux") {
            flux.push(HeatFlux {
                at: super::at_param(C, &v)?,
                q: v.get("q").and_then(Value::as_f64).ok_or_else(|| bad(C, "a heat flux needs `q`"))?,
            });
        }
        TempField::Conduction { fixed, convection, flux }
    };
    let th = Thermal { reference, field };
    let st = fea_mut(s)?.study.as_mut().ok_or_else(|| bad(C, "no FEA study"))?;
    let old = st.thermal.replace(th.clone());
    if let Err(e) = st.check() {
        st.thermal = old;
        return Err(bad(C, e.to_string()));
    }
    let f = fea_mut(s)?;
    f.results = None;
    f.nl = None;
    Ok(json!({ "thermal": th }))
}
