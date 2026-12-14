//! Bench instrument `fea2d`: solves a ForgeCraft study (plane stress, plane strain or
//! axisymmetric; linear, or elastic-plastic when the study has `nonlinear`). Readings: the
//! solver summary and, at each probe point, the nearest node's displacement and stresses.
//! File nodes.csv: every node with displacement, stresses and von Mises.

use bench_fea::{Results, Study, calculix_element_type, solve, solve_nonlinear, to_calculix_inp};
use bench_protocol::{Request, done, fail, out};
use serde_json::{Value, json};
use std::fmt::Write;

fn main() {
    let req = Request::read();
    let study: Study = match req.inputs.get("study").map(|v| serde_json::from_value(v.clone())) {
        Some(Ok(s)) => s,
        Some(Err(e)) => fail(&format!("study: {e}"), Some("the study is ForgeCraft's JSON: name, loops, analysis, thickness, material {name, e, nu}, meshSize, supports [{at, x, y}], loads [{kind, at, ...}]; selectors are {kind: segment|window|circle, ...}")),
        None => fail("no study", None),
    };
    // One view of either solve: mesh, per-node fields and a summary.
    let (mesh, disp, stress, vm, summary) = if study.nonlinear.is_some() {
        let nl = solve_nonlinear(&study).unwrap_or_else(|e| fail(&format!("solve: {e}"), None));
        let last = nl.stages.last().cloned().unwrap_or_else(|| fail("the nonlinear study has no stages", None));
        let stages: Vec<Value> = nl.stages.iter().map(|st| json!({"name": st.name, "max_von_mises": st.max_von_mises, "max_plastic_strain": st.max_plastic_strain, "max_displacement": st.max_displacement, "reactions": st.reactions, "applied": st.applied, "equilibrium_error": st.equilibrium_error, "max_contact_pressure": st.max_contact_pressure})).collect();
        let summary = json!({"nodes": nl.mesh.nodes.len(), "increments": nl.increments, "cuts": nl.cuts, "warnings": nl.warnings, "stages": stages});
        (nl.mesh, last.displacement, last.stress, last.von_mises, summary)
    } else {
        let mut r: Results = solve(&study).unwrap_or_else(|e| fail(&format!("solve: {e}"), Some("check the profile closes, the supports stop rigid motion, and the mesh size is sensible")));
        // The mesh check fea.solve runs: re-solves refined around each peak and says whether the
        // peak an engineer judges the part by has converged, is singular, or is not converged.
        if req.bool("convergence").unwrap_or(true) {
            bench_fea::convergence::check(&study, &mut r);
        }
        let mut summary = serde_json::to_value(&r.summary).unwrap();
        summary["peaks"] = peaks(&r.summary);
        summary["arcs"] = arcs(&r.mesh.arcs);
        (r.mesh, r.displacement, r.stress, r.von_mises, summary)
    };
    let nodes = &mesh.nodes;
    let elements = &mesh.elements;
    let nearest = |p: [f64; 2]| {
        (0..nodes.len()).min_by(|a, b| {
            let d = |i: usize| (nodes[i][0] - p[0]).hypot(nodes[i][1] - p[1]);
            d(*a).total_cmp(&d(*b))
        })
    };
    let mut probes = vec![];
    for p in req.inputs.get("probes").and_then(Value::as_array).into_iter().flatten() {
        let Some(pt) = p.as_array().and_then(|a| Some([a.first()?.as_f64()?, a.get(1)?.as_f64()?])) else {
            fail(&format!("probe {p} is not [x, y]"), None)
        };
        let i = nearest(pt).unwrap();
        probes.push(json!({"at": pt, "node": nodes[i], "displacement": disp[i], "stress": stress[i], "von_mises": vm[i]}));
    }
    let mut csv = String::from("x,y,ux,uy,s0,s1,s01,s3,von_mises\n");
    for (i, n) in nodes.iter().enumerate() {
        let (u, s) = (disp[i], stress[i]);
        let _ = writeln!(csv, "{},{},{:.9e},{:.9e},{:.6e},{:.6e},{:.6e},{:.6e},{:.6e}", n[0], n[1], u[0], u[1], s[0], s[1], s[2], s[3], vm[i]);
    }
    std::fs::write(out("nodes.csv"), csv).unwrap();
    let inp_text = to_calculix_inp(&study, &mesh).unwrap_or_else(|e| fail(&format!("calculix export: {e}"), None));
    std::fs::write(out("model.inp"), &inp_text).unwrap();
    let inp_info = json!({
        "file": "model.inp",
        "element_type": calculix_element_type(study.analysis),
        "nodes": nodes.len(),
        "elements": elements.len()
    });
    let mut scene = match scene3d(&study, nodes, elements, &vm) {
        Ok(v) => v,
        Err(e) => fail(&format!("3D scene: {e}"), None),
    };
    // The picture must say what the numbers say: the legend's top is the reported peak.
    if let Some(peak) = summary["maxVonMises"].as_f64() {
        let top = scene["legend_max"].as_f64().unwrap_or(f64::NAN);
        scene["legend_max_is_reported_peak"] = json!((top - peak).abs() <= 1e-9 * peak.abs().max(1e-300));
    }
    let mut summary = summary;
    without_timings(&mut summary);
    done(json!({"summary": summary, "probes": probes, "scene": scene, "inp": inp_info, "stress_components": "plane: [sx, sy, txy, sz]; axisymmetric: [sr, sz, trz, s_hoop]"}))
}

/// Flat readings of the convergence check for each peak (the overall one, and the one away
/// from supports), so a reader needn't know the order of `convergence.points`: its value on the
/// finest mesh, its status and where it is. The peak away from supports falls back to the
/// overall peak when they are the same point (it was checked once).
fn peaks(sm: &bench_fea::Summary) -> Value {
    let c = &sm.convergence;
    let one = |label: &str| {
        c.points.iter().find(|p| p.label == label).map(|p| {
            json!({"value": p.finest(), "first_mesh": p.values.first(), "status": p.status, "at": p.at, "change": p.change, "facet": p.facet_floor.map(|f| 2.0 * f)})
        })
    };
    let overall = one("overall peak").unwrap_or_else(|| json!({"value": sm.max_von_mises, "status": c.status, "at": sm.max_von_mises_at}));
    let away = one("peak away from supports").unwrap_or_else(|| overall.clone());
    json!({"overall": overall, "away_from_supports": away})
}

/// The circle arcs found in the study's loops and meshed as true arcs: centre, radius, the
/// angle they sweep (degrees) and the drawn facets they replaced.
fn arcs(list: &[bench_fea::curves::Arc]) -> Value {
    Value::Array(
        list.iter()
            .map(|a| {
                json!({"loop": a.loop_index, "start": a.start, "points": a.points, "center": a.center, "radius": a.radius,
                    "sweep_deg": a.sweep.to_degrees(), "full": a.full, "drawn_facet": a.facet(), "max_off": a.max_off})
            })
            .collect(),
    )
}

/// The result as a solid (`scene.glb`): plane studies extruded through their thickness, an
/// axisymmetric one revolved through 270 degrees so the cut shows the section; coloured by the
/// nodal von Mises stress this run solved (nothing is re-solved). Returns the scene's readings.
fn scene3d(study: &Study, nodes: &[[f64; 2]], elements: &[[usize; 6]], vm: &[f64]) -> Result<Value, String> {
    use bench_scene::{Legend, Lines, Mesh, Scene, band_color, extrude};
    let bands = 12;
    let (lo, hi) = vm.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), &v| if v.is_finite() { (a.min(v), b.max(v)) } else { (a, b) });
    let (lo, hi) = if lo.is_finite() { (lo, hi) } else { (0.0, 1.0) };
    let span = (hi - lo).max(1e-300);
    let colors: Vec<[u8; 3]> = vm.iter().map(|v| band_color((v - lo) / span, bands)).collect();
    // Each T6 as four flat triangles: corners 0, 1, 2 and midsides 3 (0-1), 4 (1-2), 5 (2-0).
    let tris: Vec<[usize; 3]> = elements.iter().flat_map(|e| [[e[0], e[3], e[5]], [e[3], e[1], e[4]], [e[5], e[4], e[2]], [e[3], e[4], e[5]]]).collect();
    let mut scene = Scene::new(&study.name, "model");
    match study.analysis {
        bench_fea::Analysis::Axisymmetric => {
            // x is the radius, y the axis: revolve about y.
            let seg = 36usize;
            let sweep = 1.5 * std::f64::consts::PI;
            let at = |n: [f64; 2], th: f64| [(n[0] * th.cos()) as f32, n[1] as f32, (n[0] * th.sin()) as f32];
            let mut m = Mesh::new("section");
            for th in [0.0, sweep] {
                for t in &tris {
                    let p = t.map(|i| nodes.get(i).copied().unwrap_or([0.0, 0.0]));
                    m.tri([at(p[0], th), at(p[1], th), at(p[2], th)], t.map(|i| colors.get(i).copied().unwrap_or([200; 3])));
                }
            }
            let mut count: std::collections::BTreeMap<(usize, usize), u32> = Default::default();
            for t in &tris {
                for (u, v) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
                    *count.entry((u.min(v), u.max(v))).or_insert(0) += 1;
                }
            }
            let mut out = Lines { name: "outline".into(), positions: vec![], color: [30, 34, 40] };
            for ((u, v), c) in count {
                if c != 1 {
                    continue;
                }
                let (pu, pv) = (nodes.get(u).copied().unwrap_or([0.0; 2]), nodes.get(v).copied().unwrap_or([0.0; 2]));
                let (cu, cv) = (colors.get(u).copied().unwrap_or([200; 3]), colors.get(v).copied().unwrap_or([200; 3]));
                for k in 0..seg {
                    let (a, b) = (sweep * k as f64 / seg as f64, sweep * (k + 1) as f64 / seg as f64);
                    m.quad([at(pu, a), at(pv, a), at(pv, b), at(pu, b)], [cu, cv, cv, cu]);
                }
                for th in [0.0, sweep] {
                    out.positions.push(at(pu, th));
                    out.positions.push(at(pv, th));
                }
            }
            scene.meshes.push(m);
            scene.lines.push(out);
        }
        _ => {
            let t = if study.thickness.is_finite() && study.thickness > 0.0 { study.thickness } else { 1.0 };
            let (m, o) = extrude("part", nodes, &tris, &colors, -t / 2.0, t / 2.0).map_err(|e| e.to_string())?;
            scene.meshes.push(m);
            scene.lines.push(o);
        }
    }
    scene.legend = Some(Legend { title: "von Mises stress".into(), unit: "study units".into(), min: lo, max: hi, bands });
    let bytes = scene.to_glb().map_err(|e| e.to_string())?;
    std::fs::write(out("scene.glb"), &bytes).map_err(|e| e.to_string())?;
    let (bmin, bmax) = scene.bounds().unwrap_or(([0.0; 3], [0.0; 3]));
    Ok(json!({"file": "scene.glb", "triangles": scene.triangle_count(), "bounds_min": bmin, "bounds_max": bmax, "legend_min": lo, "legend_max": hi}))
}

/// How long a solve took is a fact about one machine on one day, not a reading: the run's own
/// record carries its duration. Take every `solveMs` out of what is reported.
fn without_timings(v: &mut Value) {
    match v {
        Value::Object(o) => {
            o.remove("solveMs");
            o.values_mut().for_each(without_timings);
        }
        Value::Array(a) => a.iter_mut().for_each(without_timings),
        _ => {}
    }
}
