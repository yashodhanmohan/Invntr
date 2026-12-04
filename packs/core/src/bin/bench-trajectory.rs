#![forbid(unsafe_code)]

use bench_core_instruments::{LineSeries, finite_json, write_line_plot};
use bench_protocol::{Request, done, fail, out};
use bench_scene::{Finish, Lines, Mesh, Scene, cylinder, sphere};
use serde_json::{Value, json};
use std::f64::consts::PI;

struct FlightParams {
    mass_kg: f64,
    area_m2: f64,
    cd: f64,
    rho: f64,
    g: f64,
    wind: [f64; 3],
    spin_rad_s: [f64; 3],
    cl_magnus: f64,
    dt: f64,
    max_t: f64,
}

#[derive(Clone, Copy)]
struct State {
    p: [f64; 3],
    v: [f64; 3],
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

fn accel(v: [f64; 3], fp: &FlightParams) -> [f64; 3] {
    let vr = [v[0] - fp.wind[0], v[1] - fp.wind[1], v[2] - fp.wind[2]];
    let spd = (vr[0] * vr[0] + vr[1] * vr[1] + vr[2] * vr[2]).sqrt();
    let drag_c = -0.5 * fp.rho * fp.cd * fp.area_m2 * spd / fp.mass_kg;
    let mut a = [drag_c * vr[0], drag_c * vr[1], drag_c * vr[2] - fp.g];
    if fp.cl_magnus.abs() > 0.0 && spd > 1e-12 {
        let w_x_v = cross(fp.spin_rad_s, vr);
        let mag_c = 0.5 * fp.rho * fp.cl_magnus * fp.area_m2 / fp.mass_kg;
        a[0] += mag_c * w_x_v[0];
        a[1] += mag_c * w_x_v[1];
        a[2] += mag_c * w_x_v[2];
    }
    a
}

fn rk4_step(s: State, dt: f64, fp: &FlightParams) -> State {
    let k1p = s.v;
    let k1v = accel(s.v, fp);

    let v2 = [s.v[0] + 0.5 * dt * k1v[0], s.v[1] + 0.5 * dt * k1v[1], s.v[2] + 0.5 * dt * k1v[2]];
    let k2p = v2;
    let k2v = accel(v2, fp);

    let v3 = [s.v[0] + 0.5 * dt * k2v[0], s.v[1] + 0.5 * dt * k2v[1], s.v[2] + 0.5 * dt * k2v[2]];
    let k3p = v3;
    let k3v = accel(v3, fp);

    let v4 = [s.v[0] + dt * k3v[0], s.v[1] + dt * k3v[1], s.v[2] + dt * k3v[2]];
    let k4p = v4;
    let k4v = accel(v4, fp);

    State {
        p: [
            s.p[0] + dt / 6.0 * (k1p[0] + 2.0 * k2p[0] + 2.0 * k3p[0] + k4p[0]),
            s.p[1] + dt / 6.0 * (k1p[1] + 2.0 * k2p[1] + 2.0 * k3p[1] + k4p[1]),
            s.p[2] + dt / 6.0 * (k1p[2] + 2.0 * k2p[2] + 2.0 * k3p[2] + k4p[2]),
        ],
        v: [
            s.v[0] + dt / 6.0 * (k1v[0] + 2.0 * k2v[0] + 2.0 * k3v[0] + k4v[0]),
            s.v[1] + dt / 6.0 * (k1v[1] + 2.0 * k2v[1] + 2.0 * k3v[1] + k4v[1]),
            s.v[2] + dt / 6.0 * (k1v[2] + 2.0 * k2v[2] + 2.0 * k3v[2] + k4v[2]),
        ],
    }
}

struct SimOut {
    pts: Vec<(f64, [f64; 3], [f64; 3])>,
    apex_z: f64,
    impact_p: [f64; 3],
    impact_v: [f64; 3],
    flight_time: f64,
}

fn simulate(start: [f64; 3], v0: f64, elev_deg: f64, az_deg: f64, z_stop: f64, fp: &FlightParams) -> SimOut {
    let el = elev_deg.to_radians();
    let az = az_deg.to_radians();
    let mut s = State {
        p: start,
        v: [v0 * el.cos() * az.cos(), v0 * el.cos() * az.sin(), v0 * el.sin()],
    };
    let mut pts = vec![(0.0, s.p, s.v)];
    let mut t = 0.0;
    let mut apex_z = s.p[2];
    let steps = (fp.max_t / fp.dt).ceil() as usize;
    for _ in 0..steps {
        let next = rk4_step(s, fp.dt, fp);
        let t_next = t + fp.dt;
        if next.p[2] > apex_z {
            apex_z = next.p[2];
        }
        // Check crossing z_stop on descent (or after step 0 if already below)
        if t > 0.0 && next.p[2] <= z_stop && next.v[2] <= 0.0 {
            let dz = s.p[2] - next.p[2];
            let frac = if dz.abs() > 1e-15 { ((s.p[2] - z_stop) / dz).clamp(0.0, 1.0) } else { 1.0 };
            let imp_p = [
                s.p[0] + frac * (next.p[0] - s.p[0]),
                s.p[1] + frac * (next.p[1] - s.p[1]),
                z_stop,
            ];
            let imp_v = [
                s.v[0] + frac * (next.v[0] - s.v[0]),
                s.v[1] + frac * (next.v[1] - s.v[1]),
                s.v[2] + frac * (next.v[2] - s.v[2]),
            ];
            let tf = t + frac * fp.dt;
            pts.push((tf, imp_p, imp_v));
            return SimOut { pts, apex_z, impact_p: imp_p, impact_v: imp_v, flight_time: tf };
        }
        s = next;
        t = t_next;
        pts.push((t, s.p, s.v));
    }
    SimOut { pts, apex_z, impact_p: s.p, impact_v: s.v, flight_time: t }
}

/// Evaluate z(r_target) - tz and lateral miss at horizontal range r_target along target direction.
fn eval_at_range(start: [f64; 3], target: [f64; 3], v0: f64, elev_deg: f64, az_deg: f64, fp: &FlightParams) -> Option<(f64, f64, f64, [f64; 3], [f64; 3])> {
    let dx = target[0] - start[0];
    let dy = target[1] - start[1];
    let r_tgt = dx.hypot(dy);
    if r_tgt < 1e-9 {
        return None;
    }
    let ux = dx / r_tgt;
    let uy = dy / r_tgt;
    let el = elev_deg.to_radians();
    let az = az_deg.to_radians();
    let mut s = State {
        p: start,
        v: [v0 * el.cos() * az.cos(), v0 * el.cos() * az.sin(), v0 * el.sin()],
    };
    let mut t = 0.0;
    let mut prev_proj = 0.0;
    let steps = (fp.max_t / fp.dt).ceil() as usize;
    for _ in 0..steps {
        let next = rk4_step(s, fp.dt, fp);
        let proj = (next.p[0] - start[0]) * ux + (next.p[1] - start[1]) * uy;
        if proj >= r_tgt {
            let dp = proj - prev_proj;
            let frac = if dp.abs() > 1e-15 { ((r_tgt - prev_proj) / dp).clamp(0.0, 1.0) } else { 1.0 };
            let p = [
                s.p[0] + frac * (next.p[0] - s.p[0]),
                s.p[1] + frac * (next.p[1] - s.p[1]),
                s.p[2] + frac * (next.p[2] - s.p[2]),
            ];
            let v = [
                s.v[0] + frac * (next.v[0] - s.v[0]),
                s.v[1] + frac * (next.v[1] - s.v[1]),
                s.v[2] + frac * (next.v[2] - s.v[2]),
            ];
            let lat = -(p[0] - start[0]) * uy + (p[1] - start[1]) * ux;
            return Some((p[2] - target[2], lat, t + frac * fp.dt, p, v));
        }
        if next.p[2] < target[2] - 50.0 && next.v[2] < 0.0 {
            return None;
        }
        prev_proj = proj;
        s = next;
        t += fp.dt;
    }
    None
}

fn main() {
    let req = Request::read();
    let mode = req.str("mode").unwrap_or("forward");
    let mass = req.f64("mass_kg").unwrap_or(0.01);
    let area = if let Some(a) = req.f64("area_m2") {
        a
    } else if let Some(d) = req.f64("diameter_m") {
        0.25 * PI * d * d
    } else {
        1e-4
    };
    let cd = req.f64("cd").unwrap_or(0.47);
    let rho = req.f64("air_density_kg_m3").unwrap_or(1.225);
    let g = req.f64("g_mps2").unwrap_or(9.80665);
    let dt = req.f64("dt_s").unwrap_or(0.001).clamp(1e-5, 0.05);
    let max_t = req.f64("max_time_s").unwrap_or(20.0);
    let vec3 = |k: &str, def: [f64; 3]| -> [f64; 3] {
        req.inputs
            .get(k)
            .and_then(Value::as_array)
            .and_then(|a| {
                if a.len() == 3 {
                    Some([a[0].as_f64()?, a[1].as_f64()?, a[2].as_f64()?])
                } else {
                    None
                }
            })
            .unwrap_or(def)
    };
    let start = vec3("start_m", [0.0, 0.0, 0.0]);
    let wind = vec3("wind_mps", [0.0, 0.0, 0.0]);
    let spin = vec3("spin_rad_s", [0.0, 0.0, 0.0]);
    let cl_magnus = req.f64("cl_magnus").unwrap_or(0.0);
    let v0 = req.f64("speed_mps").unwrap_or(20.0);
    if mass <= 0.0 || v0 < 0.0 || area < 0.0 || cd < 0.0 {
        fail("mass must be positive; speed, area, and cd must be non-negative", None);
    }

    let fp = FlightParams { mass_kg: mass, area_m2: area, cd, rho, g, wind, spin_rad_s: spin, cl_magnus, dt, max_t };
    let v_terminal = if rho * cd * area > 0.0 {
        (2.0 * mass * g / (rho * cd * area)).sqrt()
    } else {
        f64::INFINITY
    };

    let (elev_deg, az_deg, sim, target_opt, miss_m, reachable) = if mode == "aim" {
        let target = vec3("target_m", [5.0, 0.0, 0.0]);
        let dx = target[0] - start[0];
        let dy = target[1] - start[1];
        let mut az = dy.atan2(dx).to_degrees();
        let high_arc = req.bool("high_arc").unwrap_or(false);

        // Outer loop corrects azimuth for crosswind; inner loop solves elevation via bracket + bisection
        let mut solved_el: Option<f64> = None;
        for _outer in 0..8 {
            // Coarse scan -45..85 deg to find bracket for z(r_target) - tz = 0
            let mut prev_e = -45.0;
            let mut prev_dz = eval_at_range(start, target, v0, prev_e, az, &fp).map(|r| r.0);
            let mut brackets = Vec::new();
            for k in 1..=130 {
                let e = -45.0 + k as f64;
                let cur_dz = eval_at_range(start, target, v0, e, az, &fp).map(|r| r.0);
                if let (Some(a), Some(b)) = (prev_dz, cur_dz) {
                    if (a <= 0.0 && b >= 0.0) || (a >= 0.0 && b <= 0.0) {
                        brackets.push((prev_e, e, a, b));
                    }
                }
                prev_e = e;
                prev_dz = cur_dz;
            }
            if brackets.is_empty() {
                solved_el = None;
                break;
            }
            let (mut lo, mut hi, mut flo, _fhi) = if high_arc { *brackets.last().unwrap() } else { brackets[0] };
            for _ in 0..45 {
                let mid = 0.5 * (lo + hi);
                let Some((fm, _, _, _, _)) = eval_at_range(start, target, v0, mid, az, &fp) else { break };
                if (flo <= 0.0 && fm <= 0.0) || (flo >= 0.0 && fm >= 0.0) {
                    lo = mid;
                    flo = fm;
                } else {
                    hi = mid;
                }
            }
            let el = 0.5 * (lo + hi);
            solved_el = Some(el);
            if let Some((_, lat, _, _, _)) = eval_at_range(start, target, v0, el, az, &fp) {
                let r_tgt = dx.hypot(dy).max(1e-6);
                let corr = (lat / r_tgt).atan().to_degrees();
                az -= corr;
                if corr.abs() < 1e-5 {
                    break;
                }
            }
        }

        if let Some(el) = solved_el {
            let hit = eval_at_range(start, target, v0, el, az, &fp);
            let miss = hit.map(|(dz, lat, _, _, _)| dz.hypot(lat)).unwrap_or(f64::NAN);
            let sim_full = simulate(start, v0, el, az, target[2].min(start[2]), &fp);
            (el, az, sim_full, Some(target), Some(miss), true)
        } else {
            let sim_full = simulate(start, v0, 45.0, az, start[2], &fp);
            (45.0, az, sim_full, Some(target), None, false)
        }
    } else {
        let el = req.f64("elevation_deg").unwrap_or(45.0);
        let az = req.f64("azimuth_deg").unwrap_or(0.0);
        let z_ground = req.f64("ground_z_m").unwrap_or(0.0);
        let sim_full = simulate(start, v0, el, az, z_ground, &fp);
        (el, az, sim_full, None, None, true)
    };

    let range_m = (sim.impact_p[0] - start[0]).hypot(sim.impact_p[1] - start[1]);
    let imp_spd = (sim.impact_v[0].powi(2) + sim.impact_v[1].powi(2) + sim.impact_v[2].powi(2)).sqrt();
    let launch_ke = 0.5 * mass * v0 * v0;
    let impact_ke = 0.5 * mass * imp_spd * imp_spd;

    // Write CSV, PNG plot, and 3D scene.glb
    let mut csv = String::from("t_s,x_m,y_m,z_m,vx_mps,vy_mps,vz_mps\n");
    let step = (sim.pts.len() / 300).max(1);
    let mut xs_p = Vec::new();
    let mut zs_p = Vec::new();
    for (idx, &(t, p, v)) in sim.pts.iter().enumerate() {
        if idx % step == 0 || idx + 1 == sim.pts.len() {
            csv.push_str(&format!("{t:.6},{:.6},{:.6},{:.6},{:.6},{:.6},{:.6}\n", p[0], p[1], p[2], v[0], v[1], v[2]));
            xs_p.push((p[0] - start[0]).hypot(p[1] - start[1]));
            zs_p.push(p[2]);
        }
    }
    let _ = std::fs::write(out("trajectory.csv"), csv);
    write_line_plot(
        &out("plot.png"),
        700,
        400,
        &[LineSeries { xs: xs_p, ys: zs_p, color: [31, 119, 180], dashed: false }],
        false,
    );

    let mut scene = Scene::new("3D trajectory", "m");
    let mut path_mesh = Mesh::new("Trajectory");
    path_mesh.finish = Some(Finish { metallic: 0.1, roughness: 0.4 });
    let r_tube = (range_m * 0.008).clamp(0.01, 0.25) as f32;
    let mut prev: Option<[f32; 3]> = None;
    for (idx, &(_, p, _)) in sim.pts.iter().enumerate() {
        if idx % step == 0 || idx + 1 == sim.pts.len() {
            let cur = [p[0] as f32, p[2] as f32, -(p[1] as f32)];
            if let Some(pr) = prev {
                cylinder(&mut path_mesh, pr, cur, r_tube, [40, 185, 235], 10);
            }
            prev = Some(cur);
        }
    }
    sphere(&mut path_mesh, [start[0] as f32, start[2] as f32, -(start[1] as f32)], r_tube * 2.5, [60, 200, 110], 8, 12);
    if let Some(tg) = target_opt {
        sphere(&mut path_mesh, [tg[0] as f32, tg[2] as f32, -(tg[1] as f32)], r_tube * 3.0, [235, 70, 60], 10, 14);
    }
    scene.meshes.push(path_mesh);
    scene.lines.push(Lines {
        name: "Ground".into(),
        positions: vec![[start[0] as f32, 0.0, -(start[1] as f32)], [sim.impact_p[0] as f32, 0.0, -(sim.impact_p[1] as f32)]],
        color: [120, 126, 134],
    });
    if let Ok(glb) = scene.to_glb() {
        let _ = std::fs::write(out("scene.glb"), glb);
    }

    done(json!({
        "mode": mode,
        "reachable": reachable,
        "elevation_deg": elev_deg,
        "azimuth_deg": az_deg,
        "range_m": range_m,
        "apex_z_m": sim.apex_z,
        "flight_time_s": sim.flight_time,
        "impact_pos_m": sim.impact_p,
        "impact_speed_mps": imp_spd,
        "launch_energy_J": launch_ke,
        "impact_energy_J": impact_ke,
        "energy_density_J_per_m2": if area > 0.0 { finite_json(launch_ke / area) } else { Value::Null },
        "terminal_velocity_mps": finite_json(v_terminal),
        "miss_distance_m": miss_m.map(finite_json).unwrap_or(Value::Null),
    }));
}
