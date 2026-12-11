#![forbid(unsafe_code)]

use bench_protocol::{Request, done, fail, out};
use bench_scene::{Finish, Lines, Mesh, Rgb, Scene};
use serde_json::{Map, Value, json};
use std::f64::consts::PI;

fn pp(kl: f64, l: f64, dl: f64, ei: f64) -> (f64, f64, f64, f64, f64) {
    let a = 2.0 * l * (dl / l).sqrt()
        / (kl * kl + kl * (2.0 * kl).sin() / 2.0 + (2.0 * kl).cos() - 1.0).sqrt();
    let m_in = -ei / l * (a / l) * kl * kl * kl.sin();
    let th_in = a / l * (kl * kl.cos() - kl.sin());
    let th_out = a / l * (kl - kl.sin());
    let u = 0.25 * ei / l * (a / l).powi(2) * kl.powi(3) * (kl - (2.0 * kl).sin() / 2.0);
    (a, m_in, th_in, th_out, u)
}

/// Fixed-pinned: (a, M_in, theta_in, M_out, U, q) with q = a / (L (1 - cos kL)), the shape's
/// amplitude per unit (1 - cos kL). Every reading is written with q, so nothing divides by
/// 1 - cos kL, which is 0 at kL = 2 pi inside the scanned range (0.1.2 divided by it).
fn fp(kl: f64, l: f64, dl: f64, ei: f64) -> (f64, f64, f64, f64, f64, f64) {
    let c = kl.cos();
    let s = kl.sin();
    let den = kl.powi(4)
        - kl.powi(3) * (2.0 * s + (2.0 * kl).sin() / 2.0)
        + 2.0 * kl * kl * (c - (2.0 * kl).cos())
        - kl * (2.0 * s - (2.0 * kl).sin());
    let q = 2.0 * (dl / l).sqrt() / den.sqrt();
    let a = l * q * (1.0 - c);
    let m_in = ei / l * q * kl * kl * (kl * c - s);
    let m_out = ei / l * q * kl * kl * (kl - s);
    let th_in = q * kl * (kl * s - 2.0 * (1.0 - c));
    let u = 0.25
        * ei
        / l
        * (q * kl).powi(2)
        * (kl.powi(4)
            - kl.powi(3) * (2.0 * s - (2.0 * kl).sin() / 2.0)
            - kl * kl * (2.0 * c - 1.0 - (2.0 * kl).cos())
            + kl * (2.0 * s - (2.0 * kl).sin()));
    (a, m_in, th_in, m_out, u, q)
}

fn add_oriented_box(
    m: &mut Mesh,
    edges: Option<&mut Vec<[f32; 3]>>,
    center: [f32; 3],
    axes: [[f32; 3]; 3],
    half: [f32; 3],
    col: Rgb,
) {
    let pt = |sx: f32, sy: f32, sz: f32| -> [f32; 3] {
        [
            center[0] + sx * half[0] * axes[0][0] + sy * half[1] * axes[1][0] + sz * half[2] * axes[2][0],
            center[1] + sx * half[0] * axes[0][1] + sy * half[1] * axes[1][1] + sz * half[2] * axes[2][1],
            center[2] + sx * half[0] * axes[0][2] + sy * half[1] * axes[1][2] + sz * half[2] * axes[2][2],
        ]
    };
    let v = [
        pt(-1.0, -1.0, -1.0), pt(1.0, -1.0, -1.0), pt(1.0, 1.0, -1.0), pt(-1.0, 1.0, -1.0),
        pt(-1.0, -1.0, 1.0), pt(1.0, -1.0, 1.0), pt(1.0, 1.0, 1.0), pt(-1.0, 1.0, 1.0),
    ];
    let c = [col; 4];
    m.quad([v[4], v[5], v[6], v[7]], c);
    m.quad([v[3], v[2], v[1], v[0]], c);
    m.quad([v[0], v[1], v[5], v[4]], c);
    m.quad([v[2], v[3], v[7], v[6]], c);
    m.quad([v[1], v[2], v[6], v[5]], c);
    m.quad([v[3], v[0], v[4], v[7]], c);
    if let Some(ev) = edges {
        for &(i, j) in &[
            (0, 1), (1, 2), (2, 3), (3, 0),
            (4, 5), (5, 6), (6, 7), (7, 4),
            (0, 4), (1, 5), (2, 6), (3, 7),
        ] {
            ev.push(v[i]);
            ev.push(v[j]);
        }
    }
}

fn fmt_g(x: f64) -> String {
    let s = format!("{x:.6}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    s.to_string()
}

fn main() {
    let req = Request::read();
    let ends = req.str("ends").unwrap_or("pinned_pinned");
    if ends != "pinned_pinned" && ends != "fixed_pinned" {
        fail(&format!("ends must be pinned_pinned or fixed_pinned, not '{ends}'"), None);
    }
    let e_pa = req.f64("E_Pa").unwrap_or(210e9);
    let b = req.f64("width_m").unwrap_or(0.025);
    let h = req.f64("thickness_m").unwrap_or(0.25e-3);
    let l = req.f64("length_m").unwrap_or(0.2);
    let dls: Vec<f64> = match req.inputs.get("precompressions_m") {
        None => vec![0.003, 0.005, 0.0075],
        Some(v) => {
            let a = v.as_array().unwrap_or_else(|| fail("precompressions_m must be a list of numbers (m)", None));
            // 0.1.2 dropped entries that were not numbers without a word.
            a.iter()
                .map(|x| x.as_f64().unwrap_or_else(|| fail(&format!("precompressions_m has {x}, which is not a number"), None)))
                .collect()
        }
    };
    let r_out = req.f64("jaw_radius_m");
    let n = req.inputs.get("points").and_then(Value::as_u64).unwrap_or(20000) as usize;
    let ei = e_pa * b * h.powi(3) / 12.0;

    if dls.is_empty() || dls.iter().any(|&d| d <= 0.0 || d >= l) {
        fail("each precompression must be between 0 and the length", None);
    }
    if r_out.is_some_and(|r| r <= 0.0) {
        fail("jaw_radius_m must be positive", None);
    }
    let mut keys_seen: Vec<String> = Vec::new();
    for &d in &dls {
        let k = format!("dl_{}mm", fmt_g(d * 1000.0)).replace('.', "p");
        if keys_seen.contains(&k) {
            fail(&format!("two precompressions give the same result name {k}"), Some("give each precompression once"));
        }
        keys_seen.push(k);
    }
    let mut warnings: Vec<String> = Vec::new();
    for &d in &dls {
        if d / l > 0.0375 {
            warnings.push(format!(
                "precompression {} mm is {:.4} of the length: beyond the range the source validated (up to 0.0375, within 2.5 % of FEM); this small-deflection model loses accuracy, use elastica",
                fmt_g(d * 1000.0),
                d / l
            ));
        }
    }

    let first = if ends == "pinned_pinned" { PI } else { 4.493409457909064 };
    let second = if ends == "pinned_pinned" { 2.0 * PI } else { 7.725251836937707 };

    let mut critical = Map::new();
    let mut first_key: Option<String> = None;
    let mut csv = String::from("precompression_mm,kL,theta_in_deg,M_in_Nmm,output,energy_mJ\n");
    let mut last_row = (dls[0], first, 0.0, first, 0.0, first, 0.0);

    for &dl in &dls {
        let mut ks = Vec::with_capacity(n - 1);
        let mut a_v = Vec::with_capacity(n - 1);
        let mut m_v = Vec::with_capacity(n - 1);
        let mut th_v = Vec::with_capacity(n - 1);
        let mut out_v = Vec::with_capacity(n - 1);
        let mut u_v = Vec::with_capacity(n - 1);
        let mut q_v: Vec<f64> = Vec::new();
        for i in 0..(n - 1) {
            let k = first + (second - first) * (i as f64) / ((n - 1) as f64);
            let (a, mi, ti, o, u) = if ends == "pinned_pinned" {
                pp(k, l, dl, ei)
            } else {
                let (a, mi, ti, o, u, q) = fp(k, l, dl, ei);
                q_v.push(q);
                (a, mi, ti, o, u)
            };
            ks.push(k);
            a_v.push(a);
            m_v.push(mi);
            th_v.push(ti);
            out_v.push(o);
            u_v.push(u);
        }
        let sgn = if th_v[0] >= 0.0 { -1.0 } else { 1.0 };
        for i in 0..ks.len() {
            a_v[i] *= sgn;
            m_v[i] *= sgn;
            th_v[i] *= sgn;
            out_v[i] *= sgn;
            if let Some(q) = q_v.get_mut(i) {
                *q *= sgn;
            }
        }
        let i_al = (0..ks.len())
            .max_by(|&i, &j| th_v[i].total_cmp(&th_v[j]))
            .unwrap_or(0);
        let i_ml = (0..=i_al)
            .max_by(|&i, &j| m_v[i].abs().total_cmp(&m_v[j].abs()))
            .unwrap_or(0);

        let key = format!("dl_{}mm", fmt_g(dl * 1000.0)).replace('.', "p");
        if first_key.is_none() {
            first_key = Some(key.clone());
        }
        let mut c = Map::new();
        c.insert("precompression_mm".into(), json!(dl * 1000.0));
        c.insert("theta_stable_deg".into(), json!(th_v[0].abs().to_degrees()));
        c.insert("M_in_lim_Nmm".into(), json!(m_v[i_ml].abs() * 1000.0));
        c.insert("kL_moment_limit_over_pi".into(), json!(ks[i_ml] / PI));
        c.insert("theta_in_lim_deg".into(), json!(th_v[i_al].abs().to_degrees()));
        c.insert("kL_angle_limit_over_pi".into(), json!(ks[i_al] / PI));
        c.insert("energy_to_switch_mJ".into(), json!((u_v[i_al] - u_v[0]) * 1000.0));
        c.insert("energy_stable_mJ".into(), json!(u_v[0] * 1000.0));
        if ends == "pinned_pinned" {
            let i_oa = (0..=i_al)
                .max_by(|&i, &j| out_v[i].abs().total_cmp(&out_v[j].abs()))
                .unwrap_or(0);
            c.insert("theta_out_max_deg".into(), json!(out_v[i_oa].abs().to_degrees()));
            c.insert("kL_output_max_over_pi".into(), json!(ks[i_oa] / PI));
        } else {
            let m_out_max = out_v[..=i_al].iter().map(|v| v.abs()).fold(0.0_f64, f64::max);
            c.insert("M_stable_Nmm".into(), json!(out_v[0].abs() * 1000.0));
            c.insert("M_out_max_Nmm".into(), json!(m_out_max * 1000.0));
        }
        critical.insert(key, Value::Object(c));

        let step = (ks.len() / 400).max(1);
        for i in (0..ks.len()).step_by(step) {
            let o = if ends == "pinned_pinned" { out_v[i].to_degrees() } else { out_v[i] * 1000.0 };
            csv.push_str(&format!(
                "{},{:.6},{:.6},{:.6},{:.6},{:.6}\n",
                fmt_g(dl * 1000.0),
                ks[i],
                th_v[i].to_degrees(),
                m_v[i] * 1000.0,
                o,
                u_v[i] * 1000.0
            ));
        }
        let amp = |i: usize| if ends == "pinned_pinned" { a_v[i] } else { q_v[i] };
        last_row = (dl, ks[0], amp(0), ks[i_ml], amp(i_ml), ks[i_al], amp(i_al));
    }
    let _ = std::fs::write(out("curves.csv"), csv);

    let r0 = (dls[0] / l).sqrt();
    let c0 = critical.get(first_key.as_ref().unwrap()).unwrap().as_object().unwrap();
    let mut coeffs = Map::new();
    coeffs.insert("theta_stable".into(), json!(c0["theta_stable_deg"].as_f64().unwrap().to_radians() / r0));
    coeffs.insert("M_in_lim".into(), json!(c0["M_in_lim_Nmm"].as_f64().unwrap() / 1000.0 / (ei / l * r0)));
    coeffs.insert("theta_in_lim".into(), json!(c0["theta_in_lim_deg"].as_f64().unwrap().to_radians() / r0));
    if ends == "pinned_pinned" {
        coeffs.insert("theta_out_max".into(), json!(c0["theta_out_max_deg"].as_f64().unwrap().to_radians() / r0));
    } else {
        coeffs.insert("M_stable".into(), json!(c0["M_stable_Nmm"].as_f64().unwrap() / 1000.0 / (ei / l * r0)));
        coeffs.insert("M_out_max".into(), json!(c0["M_out_max_Nmm"].as_f64().unwrap() / 1000.0 / (ei / l * r0)));
    }

    // 3D scene
    let (dl, k1, a1, kml, aml, kal, aal) = last_row;
    let mut scene = Scene::new(&format!("buckled beam ({})", ends.replace('_', "-")), "mm");
    let mut edge_pts: Vec<[f32; 3]> = Vec::new();
    let states: [(&str, f64, f64, f32, Rgb); 3] = [
        ("stable state", k1, a1, 0.0, [70, 140, 230]),
        ("moment limit", kml, aml, 40.0, [240, 170, 40]),
        ("angle limit (snap)", kal, aal, 80.0, [220, 60, 50]),
    ];
    for (label, kl, amp, z, col) in states {
        let mut mesh = Mesh::new(label);
        mesh.finish = Some(Finish { metallic: 0.6, roughness: 0.35 });
        let m = 200usize;
        let mut pts = Vec::with_capacity(m);
        for i in 0..m {
            let s = l * i as f64 / (m - 1) as f64;
            let y = if ends == "pinned_pinned" {
                amp * ((kl * s / l).sin() - kl.sin() * s / l)
            } else {
                // amp is q here: y = L q ((1 - cos kL)(sin(kL s/L) - kL s/L) - (kL - sin kL)(cos(kL s/L) - 1))
                l * amp
                    * ((1.0 - kl.cos()) * ((kl * s / l).sin() - kl * s / l)
                        - (kl - kl.sin()) * ((kl * s / l).cos() - 1.0))
            };
            let x = s * (l - dl) / l;
            pts.push([(x * 1000.0) as f32, (y * 1000.0) as f32, z]);
        }
        for w in pts.windows(2) {
            let dx = w[1][0] - w[0][0];
            let dy = w[1][1] - w[0][1];
            let ln = (dx * dx + dy * dy).sqrt();
            if ln <= 1e-9 { continue; }
            let tx = dx / ln;
            let ty = dy / ln;
            let ctr = [(w[0][0] + w[1][0]) * 0.5, (w[0][1] + w[1][1]) * 0.5, z];
            add_oriented_box(
                &mut mesh,
                None,
                ctr,
                [[tx, ty, 0.0], [-ty, tx, 0.0], [0.0, 0.0, 1.0]],
                [ln * 0.5, (h * 1000.0 * 3.0) as f32, (b * 1000.0 * 0.5) as f32],
                col,
            );
        }
        scene.meshes.push(mesh);

        let mut pv = Mesh::new(&format!("{label} pivots"));
        pv.finish = Some(Finish { metallic: 0.8, roughness: 0.4 });
        for px in [0.0f32, ((l - dl) * 1000.0) as f32] {
            add_oriented_box(
                &mut pv,
                Some(&mut edge_pts),
                [px, 0.0, z],
                [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
                [2.0, 2.0, (b * 1000.0 * 0.5 + 3.0) as f32],
                [60, 64, 72],
            );
        }
        scene.meshes.push(pv);
    }
    scene.lines.push(Lines { name: "edges".into(), positions: edge_pts, color: [28, 30, 34] });
    if let Ok(glb) = scene.to_glb() {
        let _ = std::fs::write(out("scene.glb"), glb);
    }

    let mut values = Map::new();
    values.insert("ends".into(), json!(ends));
    values.insert("EI_Nm2".into(), json!(ei));
    values.insert("warnings".into(), json!(warnings));
    values.insert("critical".into(), Value::Object(critical.clone()));
    values.insert("coefficients".into(), Value::Object(coeffs));
    values.insert("scene".into(), json!({"meshes": scene.meshes.len(), "triangles": scene.triangle_count()}));

    if let Some(r) = r_out {
        let mut grip = Map::new();
        for (key, cv) in &critical {
            let c = cv.as_object().unwrap();
            if ends == "pinned_pinned" {
                grip.insert(key.clone(), json!({
                    "jaw_stroke_mm": r * 1000.0 * c["theta_stable_deg"].as_f64().unwrap().to_radians(),
                    "actuator_torque_Nmm": c["M_in_lim_Nmm"],
                    "actuator_stroke_deg": c["theta_in_lim_deg"],
                }));
            } else {
                grip.insert(key.clone(), json!({
                    "grip_force_N": c["M_stable_Nmm"].as_f64().unwrap() / 1000.0 / r,
                    "max_grip_force_N": c["M_out_max_Nmm"].as_f64().unwrap() / 1000.0 / r,
                    "actuator_torque_Nmm": c["M_in_lim_Nmm"],
                    "actuator_stroke_deg": c["theta_in_lim_deg"],
                }));
            }
        }
        values.insert("gripper".into(), Value::Object(grip));
    }

    done(Value::Object(values));
}
