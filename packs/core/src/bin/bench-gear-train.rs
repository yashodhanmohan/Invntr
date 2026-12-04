#![forbid(unsafe_code)]

use bench_protocol::{Request, done, fail, out};
use bench_scene::{Finish, Scene, extrude};
use serde_json::{Value, json};
use std::f64::consts::PI;

/// Involute function inv(alpha) = tan(alpha) - alpha.
fn inv(a: f64) -> f64 {
    a.tan() - a
}

/// Generate a 2D involute spur gear outline polygon (mm) centered at (0, 0).
fn involute_profile(z: usize, m: f64, alpha_deg: f64) -> Vec<[f64; 2]> {
    let alpha = alpha_deg.to_radians();
    let rp = 0.5 * m * z as f64;
    let rb = rp * alpha.cos();
    let ra = rp + m;
    let rf = (rp - 1.25 * m).max(0.2 * m);
    let pitch_ang = 2.0 * PI / z as f64;
    let half_tooth_p = PI / (2.0 * z as f64);
    let inv_a = inv(alpha);

    let r_start = rb.max(rf);
    let mut pts = Vec::new();
    for i in 0..z {
        let base_ang = i as f64 * pitch_ang;
        // Root fillet start
        let ang_r0 = base_ang - half_tooth_p - inv_a - 0.08 * pitch_ang;
        pts.push([rf * ang_r0.cos(), rf * ang_r0.sin()]);
        // Rising involute flank (5 points)
        for k in 0..=4 {
            let r = r_start + (ra - r_start) * (k as f64 / 4.0);
            let phi = (rb / r).clamp(-1.0, 1.0).acos();
            let ang = base_ang - half_tooth_p - inv_a + inv(phi);
            pts.push([r * ang.cos(), r * ang.sin()]);
        }
        // Falling involute flank (5 points)
        for k in (0..=4).rev() {
            let r = r_start + (ra - r_start) * (k as f64 / 4.0);
            let phi = (rb / r).clamp(-1.0, 1.0).acos();
            let ang = base_ang + half_tooth_p + inv_a - inv(phi);
            pts.push([r * ang.cos(), r * ang.sin()]);
        }
        let ang_r1 = base_ang + half_tooth_p + inv_a + 0.08 * pitch_ang;
        pts.push([rf * ang_r1.cos(), rf * ang_r1.sin()]);
    }
    pts
}

/// Fan-triangulate a star-shaped gear polygon around (cx, cy) for 3D scene rendering.
fn gear_mesh_2d(pts: &[[f64; 2]], cx: f64, cy: f64) -> (Vec<[f64; 2]>, Vec<[usize; 3]>) {
    let mut nodes = vec![[cx, cy]];
    for p in pts {
        nodes.push([cx + p[0], cy + p[1]]);
    }
    let n = pts.len();
    let mut tris = Vec::with_capacity(n);
    for i in 0..n {
        let a = 1 + i;
        let b = 1 + (i + 1) % n;
        tris.push([0, a, b]);
    }
    (nodes, tris)
}

/// Approximate standard 20-deg full-depth Lewis form factor Y (Shigley Table 14-2 fit).
fn lewis_y(z: usize) -> f64 {
    let zf = z as f64;
    (0.484 - 2.87 / zf).max(0.15)
}

fn main() {
    let req = Request::read();
    let m = req.f64("module_mm").unwrap_or(2.0);
    let z1 = req.inputs.get("z1").and_then(Value::as_u64).unwrap_or(20) as usize;
    let z2 = req.inputs.get("z2").and_then(Value::as_u64).unwrap_or(40) as usize;
    let alpha_deg = req.f64("pressure_angle_deg").unwrap_or(20.0);
    let b = req.f64("face_width_mm").unwrap_or(10.0);
    let torque_nm = req.f64("input_torque_Nm").unwrap_or(1.0);
    let e_mpa = req.f64("E_MPa").unwrap_or(200000.0);
    let nu = req.f64("nu").unwrap_or(0.3);

    if m <= 0.0 || z1 < 6 || z2 < 6 || b <= 0.0 {
        fail("module_mm and face_width_mm must be positive; z1, z2 >= 6", None);
    }

    let alpha = alpha_deg.to_radians();
    let d1 = m * z1 as f64;
    let d2 = m * z2 as f64;
    let r1 = 0.5 * d1;
    let r2 = 0.5 * d2;
    let rb1 = r1 * alpha.cos();
    let rb2 = r2 * alpha.cos();
    let ra1 = r1 + m;
    let ra2 = r2 + m;
    let rf1 = r1 - 1.25 * m;
    let rf2 = r2 - 1.25 * m;
    let center_dist = 0.5 * (d1 + d2);
    let ratio = z2 as f64 / z1 as f64;

    // Transverse contact ratio eps_alpha
    let pb = PI * m * alpha.cos();
    let la1 = (ra1 * ra1 - rb1 * rb1).max(0.0).sqrt();
    let la2 = (ra2 * ra2 - rb2 * rb2).max(0.0).sqrt();
    let contact_ratio = (la1 + la2 - center_dist * alpha.sin()) / pb;

    // Minimum teeth without undercut (standard addendum = 1.0 * m)
    let z_min_undercut = 2.0 / (alpha.sin().powi(2));
    let undercut_warning = (z1 as f64) < z_min_undercut.floor();

    // Forces & stresses
    let ft_n = if r1 > 0.0 { torque_nm * 1000.0 / r1 } else { 0.0 };
    let fr_n = ft_n * alpha.tan();
    let y1 = lewis_y(z1);
    let y2 = lewis_y(z2);
    let sigma_b1 = ft_n / (b * m * y1);
    let sigma_b2 = ft_n / (b * m * y2);

    // Hertzian contact stress at pitch point (AGMA I = cos(a)sin(a)/2 * ratio/(ratio+1))
    let cp = (1.0 / (PI * 2.0 * (1.0 - nu * nu) / e_mpa)).sqrt();
    let geom_i = 0.5 * alpha.cos() * alpha.sin() * (ratio / (ratio + 1.0));
    let sigma_h = cp * (ft_n / (b * d1 * geom_i)).max(0.0).sqrt();

    // Write involute profiles JSON (for direct import into `solid`)
    let p1 = involute_profile(z1, m, alpha_deg);
    let p2 = involute_profile(z2, m, alpha_deg);
    let _ = std::fs::write(
        out("gear_profiles.json"),
        serde_json::to_string_pretty(&json!({
            "module_mm": m,
            "pressure_angle_deg": alpha_deg,
            "center_distance_mm": center_dist,
            "pinion": { "z": z1, "pitch_d_mm": d1, "profile": p1 },
            "gear": { "z": z2, "pitch_d_mm": d2, "profile": p2 },
        }))
        .unwrap(),
    );

    // 3D meshed gear pair scene.glb
    let mut scene = Scene::new(&format!("Involute gear pair z{z1}:z{z2} m{m}"), "mm");
    let (n1, t1) = gear_mesh_2d(&p1, 0.0, 0.0);
    let c1 = vec![[216, 176, 68]; n1.len()];
    if let Ok((mut m1, l1)) = extrude("pinion", &n1, &t1, &c1, -b * 0.5, b * 0.5) {
        m1.finish = Some(Finish { metallic: 0.85, roughness: 0.28 });
        scene.meshes.push(m1);
        scene.lines.push(l1);
    }
    // Rotate gear 2 by half-tooth pitch so teeth mesh cleanly
    let rot2 = PI / z2 as f64 + PI;
    let p2_rot: Vec<[f64; 2]> = p2
        .iter()
        .map(|&[x, y]| [x * rot2.cos() - y * rot2.sin(), x * rot2.sin() + y * rot2.cos()])
        .collect();
    let (n2, t2) = gear_mesh_2d(&p2_rot, center_dist, 0.0);
    let c2 = vec![[175, 184, 196]; n2.len()];
    if let Ok((mut m2, l2)) = extrude("gear", &n2, &t2, &c2, -b * 0.5, b * 0.5) {
        m2.finish = Some(Finish { metallic: 0.85, roughness: 0.25 });
        scene.meshes.push(m2);
        scene.lines.push(l2);
    }
    if let Ok(glb) = scene.to_glb() {
        let _ = std::fs::write(out("scene.glb"), glb);
    }

    done(json!({
        "module_mm": m,
        "z1": z1,
        "z2": z2,
        "gear_ratio": ratio,
        "pitch_d1_mm": d1,
        "pitch_d2_mm": d2,
        "tip_d1_mm": 2.0 * ra1,
        "tip_d2_mm": 2.0 * ra2,
        "root_d1_mm": 2.0 * rf1,
        "root_d2_mm": 2.0 * rf2,
        "center_distance_mm": center_dist,
        "contact_ratio": contact_ratio,
        "undercut_warning": undercut_warning,
        "tangential_force_N": ft_n,
        "radial_force_N": fr_n,
        "output_torque_Nm": torque_nm * ratio,
        "lewis_bending_pinion_MPa": sigma_b1,
        "lewis_bending_gear_MPa": sigma_b2,
        "hertz_contact_MPa": sigma_h,
    }));
}
