#![forbid(unsafe_code)]

use bench_core_instruments::finite_json;
use bench_protocol::{Request, done, fail, out};
use bench_scene::{Finish, Lines, Mesh, Rgb, Scene, cylinder};
use serde_json::{Map, Value, json};
use std::f64::consts::PI;

fn add_box(
    scene: &mut Scene,
    edges: &mut Vec<[f32; 3]>,
    name: &str,
    center: [f64; 3],
    axes: [[f64; 3]; 3],
    half: [f64; 3],
    col: Rgb,
    finish: Option<Finish>,
) {
    let pt = |sx: f64, sy: f64, sz: f64| -> [f32; 3] {
        [
            (center[0] + sx * half[0] * axes[0][0] + sy * half[1] * axes[1][0] + sz * half[2] * axes[2][0]) as f32,
            (center[1] + sx * half[0] * axes[0][1] + sy * half[1] * axes[1][1] + sz * half[2] * axes[2][1]) as f32,
            (center[2] + sx * half[0] * axes[0][2] + sy * half[1] * axes[1][2] + sz * half[2] * axes[2][2]) as f32,
        ]
    };
    let v = [
        pt(-1.0, -1.0, -1.0), pt(1.0, -1.0, -1.0), pt(1.0, 1.0, -1.0), pt(-1.0, 1.0, -1.0),
        pt(-1.0, -1.0, 1.0), pt(1.0, -1.0, 1.0), pt(1.0, 1.0, 1.0), pt(-1.0, 1.0, 1.0),
    ];
    let mut m = Mesh::new(name);
    m.finish = finish;
    let c = [col; 4];
    m.quad([v[4], v[5], v[6], v[7]], c);
    m.quad([v[3], v[2], v[1], v[0]], c);
    m.quad([v[0], v[1], v[5], v[4]], c);
    m.quad([v[2], v[3], v[7], v[6]], c);
    m.quad([v[1], v[2], v[6], v[5]], c);
    m.quad([v[3], v[0], v[4], v[7]], c);
    scene.meshes.push(m);
    for &(i, j) in &[
        (0, 1), (1, 2), (2, 3), (3, 0),
        (4, 5), (5, 6), (6, 7), (7, 4),
        (0, 4), (1, 5), (2, 6), (3, 7),
    ] {
        edges.push(v[i]);
        edges.push(v[j]);
    }
}

fn add_cyl(scene: &mut Scene, name: &str, a: [f64; 3], b: [f64; 3], r: f64, col: Rgb, finish: Option<Finish>) {
    let mut m = Mesh::new(name);
    m.finish = finish;
    cylinder(
        &mut m,
        [a[0] as f32, a[1] as f32, a[2] as f32],
        [b[0] as f32, b[1] as f32, b[2] as f32],
        r as f32,
        col,
        32,
    );
    scene.meshes.push(m);
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

fn norm(a: [f64; 3]) -> f64 {
    (a[0] * a[0] + a[1] * a[1] + a[2] * a[2]).sqrt()
}

fn drive_mass(j: &Value) -> f64 {
    j.get("motor").and_then(|m| m.get("mass_kg")).and_then(Value::as_f64).unwrap_or(0.0)
        + j.get("gearbox").and_then(|g| g.get("mass_kg")).and_then(Value::as_f64).unwrap_or(0.0)
}

fn available_torque(j: &Value) -> (f64, bool) {
    let mo = j.get("motor");
    let gb = j.get("gearbox");
    let t = mo.and_then(|m| m.get("torque_Nm")).and_then(Value::as_f64).unwrap_or(0.0)
        * mo.and_then(|m| m.get("usable_fraction")).and_then(Value::as_f64).unwrap_or(1.0)
        * gb.and_then(|g| g.get("ratio")).and_then(Value::as_f64).unwrap_or(1.0)
        * gb.and_then(|g| g.get("efficiency")).and_then(Value::as_f64).unwrap_or(1.0);
    if let Some(cap) = gb.and_then(|g| g.get("rated_output_Nm")).and_then(Value::as_f64) {
        if t > cap {
            return (cap, true);
        }
    }
    (t, false)
}

fn speed_deg_s(j: &Value) -> f64 {
    let rpm = j.get("motor").and_then(|m| m.get("speed_rpm")).and_then(Value::as_f64).unwrap_or(0.0);
    let ratio = j.get("gearbox").and_then(|g| g.get("ratio")).and_then(Value::as_f64).unwrap_or(1.0);
    rpm * 6.0 / ratio
}

fn main() {
    let req = Request::read();
    let g = req.f64("g").unwrap_or(9.80665);
    let payload = req.f64("payload_kg").unwrap_or(1.5);
    let alpha = req.f64("accel_deg_s2").unwrap_or(90.0).to_radians();
    let need_margin = req.f64("required_margin").unwrap_or(2.0);
    let mat = req.inputs.get("material").and_then(Value::as_object);
    let e_pa = mat.and_then(|m| m.get("E_Pa")).and_then(Value::as_f64).unwrap_or(68.9e9);
    let rho = mat.and_then(|m| m.get("density_kg_m3")).and_then(Value::as_f64).unwrap_or(2700.0);
    let yield_pa = mat.and_then(|m| m.get("yield_Pa")).and_then(Value::as_f64).unwrap_or(276e6);
    let mat_name = mat.and_then(|m| m.get("name")).and_then(Value::as_str).unwrap_or("aluminium");
    let base = req.inputs.get("base").and_then(Value::as_object);
    let h = base.and_then(|b| b.get("height_m")).and_then(Value::as_f64).unwrap_or(0.30);
    let base_r = base.and_then(|b| b.get("radius_m")).and_then(Value::as_f64).unwrap_or(0.20);
    let base_m = base.and_then(|b| b.get("mass_kg")).and_then(Value::as_f64).unwrap_or(30.0);
    let links = req.inputs.get("links").and_then(Value::as_array).cloned().unwrap_or_default();
    let tool = req.inputs.get("tool").and_then(Value::as_object);
    let joints = req.inputs.get("joints").and_then(Value::as_array).cloned().unwrap_or_default();
    let pose: Vec<f64> = req
        .inputs
        .get("pose_deg")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_f64).map(f64::to_radians).collect())
        .unwrap_or_else(|| vec![-35.0_f64.to_radians(), 55.0_f64.to_radians(), -80.0_f64.to_radians(), -40.0_f64.to_radians(), 0.0]);
    let payload_offset = req.f64("payload_offset_m").unwrap_or(0.02);

    if links.is_empty() {
        fail("no links", Some("pass links: a list of {name, length_m, od_m, wall_m} (or mass_kg)"));
    }
    let pitch: Vec<&Value> = joints.iter().filter(|j| j.get("axis").and_then(Value::as_str) == Some("pitch")).collect();
    if pitch.len() != links.len() {
        fail(&format!("{} links but {} pitch joints", links.len(), pitch.len()), None);
    }
    let yaw: Vec<&Value> = joints.iter().filter(|j| j.get("axis").and_then(Value::as_str) == Some("yaw")).collect();
    let roll: Vec<&Value> = joints.iter().filter(|j| j.get("axis").and_then(Value::as_str) == Some("roll")).collect();

    let tool_len = tool.and_then(|t| t.get("length_m")).and_then(Value::as_f64).unwrap_or(0.0);
    let tool_m = tool.and_then(|t| t.get("mass_kg")).and_then(Value::as_f64).unwrap_or(0.0);
    let tool_name = tool.and_then(|t| t.get("name")).and_then(Value::as_str).unwrap_or("gripper");

    struct LinkInfo {
        name: String,
        start: f64,
        length: f64,
        mass: f64,
        od: f64,
        wall: f64,
        i_area: f64,
    }
    let mut link_info = Vec::new();
    let mut s = 0.0;
    for (i, l_val) in links.iter().enumerate() {
        let length = l_val["length_m"].as_f64().unwrap_or(0.0);
        let name = l_val.get("name").and_then(Value::as_str).map(String::from).unwrap_or_else(|| format!("link {}", i + 1));
        let (m, od, wall) = if let Some(mk) = l_val.get("mass_kg").and_then(Value::as_f64) {
            (mk, l_val.get("od_m").and_then(Value::as_f64).unwrap_or(0.0), l_val.get("wall_m").and_then(Value::as_f64).unwrap_or(0.0))
        } else {
            let od = l_val["od_m"].as_f64().unwrap_or(0.0);
            let wall = l_val["wall_m"].as_f64().unwrap_or(0.0);
            if !(wall > 0.0 && wall < od / 2.0) {
                fail(&format!("link {name}: wall must be between 0 and half the diameter"), None);
            }
            let m = rho * PI / 4.0 * (od * od - (od - 2.0 * wall).powi(2)) * length;
            (m, od, wall)
        };
        let i_area = if od > 0.0 { PI / 64.0 * (od.powi(4) - (od - 2.0 * wall).powi(4)) } else { 0.0 };
        link_info.push(LinkInfo { name, start: s, length, mass: m, od, wall, i_area });
        s += length;
    }
    let tool_start = s;
    let reach_arm = s + tool_len;
    let tip = reach_arm;

    let mut points: Vec<(f64, f64)> = Vec::new();
    let mut rods: Vec<(f64, f64, f64)> = Vec::new();
    for (i, li) in link_info.iter().enumerate() {
        rods.push((li.start, li.length, li.mass));
        if i > 0 {
            points.push((li.start, drive_mass(pitch[i])));
        }
    }
    for j in &roll {
        points.push((tool_start, drive_mass(j)));
    }
    if tool_len > 0.0 || tool_m > 0.0 {
        rods.push((tool_start, tool_len, tool_m));
    }
    points.push((tip, payload));

    let beyond = |x0: f64| -> (f64, f64) {
        let mut mom = 0.0;
        let mut inertia = 0.0;
        for &(x, m) in &points {
            if x >= x0 - 1e-12 && m > 0.0 {
                let d = x - x0;
                mom += m * d;
                inertia += m * d * d;
            }
        }
        for &(a, len, m) in &rods {
            if a >= x0 - 1e-12 && m > 0.0 {
                let d0 = a - x0;
                mom += m * (d0 + len / 2.0);
                inertia += m * (len * len / 12.0 + (d0 + len / 2.0).powi(2));
            }
        }
        (mom, inertia)
    };

    let mut budget = Map::new();
    let mut warnings = Vec::new();
    let mut min_torque_margin = f64::INFINITY;
    let mut all_ok = true;

    let mut add_joint = |j: &Value, t_static: f64, t_dyn: f64| {
        let req_t = t_static + t_dyn;
        let (avail, capped) = available_torque(j);
        let margin = if req_t > 0.0 { avail / req_t } else { f64::INFINITY };
        let ok = margin >= need_margin;
        if margin.is_finite() { min_torque_margin = min_torque_margin.min(margin); }
        if !ok {
            all_ok = false;
            warnings.push(format!("{}: torque margin {margin:.2} is below {need_margin}", j["name"].as_str().unwrap_or("")));
        }
        budget.insert(
            j["key"].as_str().unwrap().to_string(),
            json!({
                "name": j["name"],
                "required_Nm": req_t,
                "static_Nm": t_static,
                "dynamic_Nm": t_dyn,
                "available_Nm": avail,
                "margin": finite_json(margin),
                "speed_deg_s": speed_deg_s(j),
                "limited_by": if capped { "gearbox rating" } else { "motor" },
                "ok": ok,
            }),
        );
    };

    for (i, j) in pitch.iter().enumerate() {
        let (mom, inertia) = beyond(link_info[i].start);
        add_joint(j, g * mom, inertia * alpha);
    }
    for j in &yaw {
        let (_, inertia) = beyond(0.0);
        add_joint(j, 0.0, inertia * alpha);
    }
    for j in &roll {
        let r_tool = tool.and_then(|t| t.get("radius_m")).and_then(Value::as_f64).unwrap_or(0.04);
        let t_static = g * payload * payload_offset;
        let t_dyn = (0.5 * tool_m * r_tool * r_tool + payload * payload_offset * payload_offset) * alpha;
        add_joint(j, t_static, t_dyn);
    }

    let mut sag = Map::new();
    let mut tip_sag = 0.0;
    for li in &link_info {
        if li.i_area <= 0.0 { continue; }
        let l = li.length;
        let (mom_end, _) = beyond(li.start + l);
        let mass_end: f64 = points.iter().filter(|&&(x, _)| x >= li.start + l - 1e-12).map(|p| p.1).sum::<f64>()
            + rods.iter().filter(|&&(a, _, _)| a >= li.start + l - 1e-12).map(|r| r.2).sum::<f64>();
        let p_end = g * mass_end;
        let m_end = g * mom_end;
        let w = g * li.mass / l;
        let ei = e_pa * li.i_area;
        let d_p = p_end * l.powi(3) / (3.0 * ei);
        let d_m = m_end * l.powi(2) / (2.0 * ei);
        let d_w = w * l.powi(4) / (8.0 * ei);
        let slope = p_end * l.powi(2) / (2.0 * ei) + m_end * l / ei + w * l.powi(3) / (6.0 * ei);
        let m_root = m_end + p_end * l + w * l * l / 2.0;
        let sigma = m_root * (li.od / 2.0) / li.i_area;
        let downstream = reach_arm - (li.start + l);
        let contrib = d_p + d_m + d_w + slope * downstream;
        tip_sag += contrib;
        let sm = if sigma > 0.0 { yield_pa / sigma } else { f64::INFINITY };
        if sigma > 0.0 && sm < need_margin {
            warnings.push(format!("{}: stress margin {sm:.2} is below {need_margin}", li.name));
        }
        sag.insert(li.name.replace(' ', "_"), json!({
            "tip_deflection_m": d_p + d_m + d_w,
            "end_slope_rad": slope,
            "root_moment_Nm": m_root,
            "root_stress_MPa": sigma / 1e6,
            "stress_margin": finite_json(sm),
            "end_force_N": p_end,
            "end_moment_Nm": m_end,
            "own_weight_N_per_m": w,
            "I_m4": li.i_area,
            "point_load_deflection_m": d_p,
            "tip_sag_contribution_m": contrib,
        }));
    }

    let (mom_all, _) = beyond(0.0);
    let arm_mass: f64 = points.iter().map(|p| p.1).sum::<f64>() + rods.iter().map(|r| r.2).sum::<f64>();
    let overturn = g * (mom_all - arm_mass * base_r);
    let restoring = g * (base_m + yaw.iter().map(|j| drive_mass(j)).sum::<f64>() + drive_mass(pitch[0])) * base_r;
    let tip_margin = if overturn > 0.0 { restoring / overturn } else { f64::INFINITY };
    if tip_margin < 1.5 {
        all_ok = false;
        warnings.push(format!("base: tip-over margin {tip_margin:.2} is below 1.5; add base mass or widen it"));
    }

    // Forward kinematics
    let psi = if !yaw.is_empty() { pose.first().copied().unwrap_or(0.0) } else { 0.0 };
    let fwd = [psi.cos(), 0.0, -psi.sin()];
    let up = [0.0, 1.0, 0.0];
    let side = cross(fwd, up);
    let mut pts = vec![[0.0, h, 0.0]];
    let mut theta = 0.0;
    let mut frames = Vec::new();
    for (i, li) in link_info.iter().enumerate() {
        theta += pose.get(1 + i).copied().unwrap_or(0.0);
        let d = [theta.cos() * fwd[0], theta.sin(), theta.cos() * fwd[2]];
        let p0 = *pts.last().unwrap();
        frames.push((p0, d));
        pts.push([p0[0] + li.length * d[0], p0[1] + li.length * d[1], p0[2] + li.length * d[2]]);
    }
    let tool_dir = frames.last().unwrap().1;
    let p_end = *pts.last().unwrap();
    let fingertip = [p_end[0] + tool_len * tool_dir[0], p_end[1] + tool_len * tool_dir[1], p_end[2] + tool_len * tool_dir[2]];

    // Parts & CSVs
    let mut parts = Map::new();
    let mut parts_csv = String::from("part,qty,what,spec,mass_kg,note\n");
    let mut total_mass = 0.0;
    let mut add_part = |name: String, what: &str, spec: String, mass: f64, note: &str| {
        let rm = (mass * 10000.0).round() / 10000.0;
        total_mass += rm;
        parts_csv.push_str(&format!("\"{name}\",1,\"{what}\",\"{spec}\",{rm},\"{note}\"\n"));
        let mut obj = json!({"qty": 1, "what": what, "spec": spec, "mass_kg": rm});
        if !note.is_empty() { obj["note"] = json!(note); }
        parts.insert(name.replace(' ', "_"), obj);
    };
    add_part("base".into(), "weighted base", format!("steel drum {:.0} mm x {:.0} mm", 2.0 * base_r * 1000.0, h * 1000.0), base_m, "ballast against tip-over");
    for j in &joints {
        let jn = j["name"].as_str().unwrap_or("");
        let mm = j.get("motor").and_then(|m| m.get("mass_kg")).and_then(Value::as_f64).unwrap_or(0.0);
        let gm = j.get("gearbox").and_then(|g| g.get("mass_kg")).and_then(Value::as_f64).unwrap_or(0.0);
        add_part(format!("{jn} motor"), "motor", "motor".into(), mm, "assumed figures");
        add_part(format!("{jn} gearbox"), "gearbox", "gearbox".into(), gm, "assumed figures");
    }
    for li in &link_info {
        add_part(li.name.clone(), "tube", format!("{mat_name} {:.0} x {:.1} mm, {:.0} mm long", li.od * 1000.0, li.wall * 1000.0, li.length * 1000.0), li.mass, "");
    }
    add_part(tool_name.into(), "gripper", "gripper".into(), tool_m, "");
    let _ = std::fs::write(out("parts.csv"), parts_csv);

    let mut joints_csv = String::from("joint,required_Nm,static_Nm,dynamic_Nm,available_Nm,margin,limited_by,speed_deg_s,ok\n");
    for b in budget.values() {
        joints_csv.push_str(&format!(
            "{},{:.4},{:.4},{:.4},{:.4},{},{},{:.3},{}\n",
            b["name"].as_str().unwrap_or(""),
            b["required_Nm"].as_f64().unwrap_or(0.0),
            b["static_Nm"].as_f64().unwrap_or(0.0),
            b["dynamic_Nm"].as_f64().unwrap_or(0.0),
            b["available_Nm"].as_f64().unwrap_or(0.0),
            b["margin"].as_f64().map(|m| format!("{m:.4}")).unwrap_or_else(|| "inf".into()),
            b["limited_by"].as_str().unwrap_or(""),
            b["speed_deg_s"].as_f64().unwrap_or(0.0),
            b["ok"].as_bool().unwrap_or(false),
        ));
    }
    let _ = std::fs::write(out("joints.csv"), joints_csv);

    let sh_key = pitch[0]["key"].as_str().unwrap();
    let sh_avail = budget[sh_key]["available_Nm"].as_f64().unwrap_or(0.0);
    let mut sh_csv = String::from("shoulder_deg,static_Nm,available_Nm\n");
    for a in (0..=90).step_by(5) {
        sh_csv.push_str(&format!("{a},{:.4},{sh_avail:.4}\n", g * mom_all * (a as f64).to_radians().cos()));
    }
    let _ = std::fs::write(out("shoulder_torque.csv"), sh_csv);

    // 3D scene
    let mut scene = Scene::new("robot arm", "m");
    let mut edge_pts = Vec::new();
    add_box(&mut scene, &mut edge_pts, "floor", [0.0, -0.01, 0.0], [[1.0,0.0,0.0],[0.0,1.0,0.0],[0.0,0.0,1.0]], [0.75, 0.01, 0.75], [214, 214, 210], None);
    add_cyl(&mut scene, "base", [0.0, 0.0, 0.0], [0.0, h * 0.82, 0.0], base_r, [58, 62, 70], Some(Finish { metallic: 0.2, roughness: 0.55 }));
    add_cyl(&mut scene, "turntable", [0.0, h * 0.82, 0.0], [0.0, h * 0.9, 0.0], base_r * 0.92, [238, 178, 34], Some(Finish { metallic: 0.0, roughness: 0.4 }));
    for j in &yaw {
        let jn = j["name"].as_str().unwrap_or("yaw");
        add_cyl(&mut scene, &format!("{jn} motor"), [base_r * 0.55, h * 0.25, 0.0], [base_r * 0.55, h * 0.82, 0.0], 0.035, [46, 48, 52], Some(Finish { metallic: 0.6, roughness: 0.45 }));
    }
    let sh = pts[0];
    add_box(&mut scene, &mut edge_pts, "shoulder pedestal", [sh[0], sh[1] - h * 0.05, sh[2]], [fwd, up, side], [0.07, h * 0.06, 0.07], [238, 178, 34], Some(Finish { metallic: 0.0, roughness: 0.4 }));
    for (i, li) in link_info.iter().enumerate() {
        let (a, d) = frames[i];
        let b_pt = [a[0] + li.length * d[0], a[1] + li.length * d[1], a[2] + li.length * d[2]];
        let r = (li.od / 2.0).max(0.012);
        let jname = pitch[i]["name"].as_str().unwrap_or("joint");
        let hw = r * 1.35;
        add_cyl(&mut scene, &format!("{jname} housing"), [a[0] - side[0]*hw, a[1] - side[1]*hw, a[2] - side[2]*hw], [a[0] + side[0]*hw, a[1] + side[1]*hw, a[2] + side[2]*hw], r * 1.25, [238, 178, 34], Some(Finish { metallic: 0.0, roughness: 0.4 }));
        let frame_m = pitch[i].get("motor").and_then(|m| m.get("frame_m")).and_then(Value::as_f64).unwrap_or(0.057);
        let body_m = pitch[i].get("motor").and_then(|m| m.get("body_length_m")).and_then(Value::as_f64).unwrap_or(0.08);
        let gbl = pitch[i].get("gearbox").and_then(|g| g.get("length_m")).and_then(Value::as_f64).unwrap_or(0.06);
        let g0 = [a[0] + side[0] * hw, a[1] + side[1] * hw, a[2] + side[2] * hw];
        add_cyl(&mut scene, &format!("{jname} gearbox"), g0, [g0[0] + side[0] * gbl, g0[1] + side[1] * gbl, g0[2] + side[2] * gbl], frame_m * 0.45, [165, 168, 172], Some(Finish { metallic: 1.0, roughness: 0.32 }));
        add_box(&mut scene, &mut edge_pts, &format!("{jname} motor"), [g0[0] + side[0] * (gbl + body_m / 2.0), g0[1] + side[1] * (gbl + body_m / 2.0), g0[2] + side[2] * (gbl + body_m / 2.0)], [side, fwd, up], [body_m / 2.0, frame_m / 2.0, frame_m / 2.0], [46, 48, 52], Some(Finish { metallic: 0.3, roughness: 0.5 }));
        add_cyl(&mut scene, &li.name, [a[0] + d[0]*r*1.1, a[1] + d[1]*r*1.1, a[2] + d[2]*r*1.1], b_pt, r, [196, 200, 206], Some(Finish { metallic: 1.0, roughness: 0.28 }));
    }
    let w0 = *pts.last().unwrap();
    let n_ax = cross(side, tool_dir);
    let nn = norm(n_ax).max(1e-9);
    let ax = [tool_dir, [n_ax[0]/nn, n_ax[1]/nn, n_ax[2]/nn], side];
    for j in &roll {
        let jn = j["name"].as_str().unwrap_or("roll");
        let fm = j.get("motor").and_then(|m| m.get("frame_m")).and_then(Value::as_f64).unwrap_or(0.042);
        add_box(&mut scene, &mut edge_pts, &format!("{jn} motor"), [w0[0] + tool_dir[0]*fm*0.6, w0[1] + tool_dir[1]*fm*0.6, w0[2] + tool_dir[2]*fm*0.6], ax, [fm*0.6, fm/2.0, fm/2.0], [46, 48, 52], Some(Finish { metallic: 0.3, roughness: 0.5 }));
    }
    let palm_len = tool_len * 0.35;
    add_box(&mut scene, &mut edge_pts, &format!("{tool_name} palm"), [w0[0] + tool_dir[0]*(tool_len*0.15 + palm_len/2.0), w0[1] + tool_dir[1]*(tool_len*0.15 + palm_len/2.0), w0[2] + tool_dir[2]*(tool_len*0.15 + palm_len/2.0)], ax, [palm_len/2.0, 0.022, 0.05], [238, 178, 34], Some(Finish { metallic: 0.0, roughness: 0.4 }));
    if payload > 0.0 {
        add_box(&mut scene, &mut edge_pts, "payload", fingertip, ax, [0.03, 0.03, 0.03], [190, 70, 40], Some(Finish { metallic: 0.0, roughness: 0.6 }));
    }
    scene.lines.push(Lines { name: "edges".into(), positions: edge_pts, color: [28, 30, 34] });
    if let Ok(glb) = scene.to_glb() {
        let _ = std::fs::write(out("scene.glb"), glb);
    }

    let mut values = json!({
        "reach_m": reach_arm,
        "max_height_m": h + reach_arm,
        "payload_kg": payload,
        "total_mass_kg": total_mass,
        "moving_mass_kg": arm_mass - payload,
        "fingertip_m": fingertip,
        "tip_sag_m": tip_sag,
        "tipover_margin": finite_json(tip_margin),
        "min_torque_margin": finite_json(min_torque_margin),
        "all_ok": all_ok,
        "joints": budget,
        "links": sag,
        "parts": parts,
        "scene": {"meshes": scene.meshes.len(), "triangles": scene.triangle_count()},
        "warnings": warnings,
    });
    let first = link_info[0].name.replace(' ', "_");
    if let Some(s0) = values["links"].get(&first).cloned() {
        values["upper_arm_length_m"] = json!(link_info[0].length);
        values["upper_arm_I_m4"] = s0["I_m4"].clone();
        values["upper_arm_end_force_N"] = s0["end_force_N"].clone();
        values["upper_arm_point_deflection_m"] = s0["point_load_deflection_m"].clone();
        values["E_Pa"] = json!(e_pa);
    }
    done(values);
}
