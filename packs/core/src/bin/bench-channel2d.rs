#![forbid(unsafe_code)]

use bench_core_instruments::rdbu_color;
use bench_protocol::{Request, done, fail, out};
use bench_scene::{Legend, Mesh, Scene, band_color, cylinder};
use image::{Rgb, RgbImage};
use serde_json::{Value, json};
use std::f64::consts::PI;

const CX: [isize; 9] = [0, 1, 0, -1, 0, 1, -1, -1, 1];
const CY: [isize; 9] = [0, 0, 1, 0, -1, 1, 1, -1, -1];
const W: [f64; 9] = [
    4.0 / 9.0, 1.0 / 9.0, 1.0 / 9.0, 1.0 / 9.0, 1.0 / 9.0,
    1.0 / 36.0, 1.0 / 36.0, 1.0 / 36.0, 1.0 / 36.0,
];
const OPP: [usize; 9] = [0, 3, 4, 1, 2, 7, 8, 5, 6];

#[inline]
fn feq(q: usize, rho: f64, ux: f64, uy: f64) -> f64 {
    let cu = 3.0 * (CX[q] as f64 * ux + CY[q] as f64 * uy);
    let usq = 1.5 * (ux * ux + uy * uy);
    rho * W[q] * (1.0 + cu + 0.5 * cu * cu - usq)
}

fn stream(f: &[f64], f_next: &mut [f64], nx: usize, ny: usize) {
    let n = nx * ny;
    for q in 0..9 {
        let base = q * n;
        let dx = CX[q];
        let dy = CY[q];
        for x in 0..nx {
            let nx_i = (x as isize + dx).rem_euclid(nx as isize) as usize;
            for y in 0..ny {
                let ny_i = (y as isize + dy).rem_euclid(ny as isize) as usize;
                f_next[base + nx_i * ny + ny_i] = f[base + x * ny + y];
            }
        }
    }
}

fn run_poiseuille(req: &Request) -> Value {
    let nx = 4usize;
    let ny = req.inputs.get("ny").and_then(Value::as_u64).unwrap_or(100) as usize;
    let tau = req.f64("tau").unwrap_or(0.8);
    let steps = req.inputs.get("steps").and_then(Value::as_u64).unwrap_or(20000) as usize;
    let u_target = req.f64("u_lattice").unwrap_or(0.08);

    let nu = (tau - 0.5) / 3.0;
    let h = (ny - 2) as f64;
    let g = 8.0 * nu * u_target / (h * h);
    let n = nx * ny;

    let mut solid = vec![false; n];
    for x in 0..nx {
        solid[x * ny] = true;
        solid[x * ny + (ny - 1)] = true;
    }

    let mut f = vec![0.0; 9 * n];
    let mut f_tmp = vec![0.0; 9 * n];
    for i in 0..n {
        for q in 0..9 {
            f[q * n + i] = feq(q, 1.0, 0.0, 0.0);
        }
    }
    let force: [f64; 9] = std::array::from_fn(|q| 3.0 * W[q] * CX[q] as f64 * g);
    let inv_tau = 1.0 / tau;

    for _ in 0..steps {
        for i in 0..n {
            if solid[i] {
                let mut old = [0.0; 9];
                for q in 0..9 { old[q] = f[q * n + i]; }
                for q in 0..9 { f[q * n + i] = old[OPP[q]]; }
            } else {
                let mut rho = 0.0;
                let mut ux = 0.0;
                let mut uy = 0.0;
                for q in 0..9 {
                    let fq = f[q * n + i];
                    rho += fq;
                    ux += CX[q] as f64 * fq;
                    uy += CY[q] as f64 * fq;
                }
                ux /= rho;
                uy /= rho;
                for q in 0..9 {
                    let fq = f[q * n + i];
                    f[q * n + i] = fq - (fq - feq(q, rho, ux, uy)) * inv_tau + force[q] * rho;
                }
            }
        }
        stream(&f, &mut f_tmp, nx, ny);
        std::mem::swap(&mut f, &mut f_tmp);
    }

    let mut ux_prof = Vec::with_capacity(ny - 2);
    let mut exact_prof = Vec::with_capacity(ny - 2);
    let mut csv = String::from("y_cells,u_sim,u_exact\n");
    for y in 1..(ny - 1) {
        let i = y; // x = 0
        let mut rho = 0.0;
        let mut ux = 0.0;
        for q in 0..9 {
            let fq = f[q * n + i];
            rho += fq;
            ux += CX[q] as f64 * fq;
        }
        let u_sim = ux / rho + g / 2.0;
        let yc = y as f64 - 0.5;
        let u_ex = g / (2.0 * nu) * yc * (h - yc);
        ux_prof.push(u_sim);
        exact_prof.push(u_ex);
        csv.push_str(&format!("{yc:.6},{u_sim:.9e},{u_ex:.9e}\n"));
    }
    let _ = std::fs::write(out("profile.csv"), csv);

    let u_max = ux_prof.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let u_ex_max = exact_prof.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let rms = (ux_prof
        .iter()
        .zip(exact_prof.iter())
        .map(|(&a, &b)| (a - b).powi(2))
        .sum::<f64>()
        / ux_prof.len() as f64)
        .sqrt()
        / u_ex_max;

    // The flow starts from rest, so after t steps the centre still lacks the share
    // sum over odd n of 32/(pi^3 n^3) (-1)^((n-1)/2) exp(-nu n^2 pi^2 t / H^2) of its final speed
    // (the start-up series of plane Poiseuille flow). 0.1.2 reported an unfinished start-up, 13 %
    // short at the default inputs, as if it were the steady error.
    let mut startup_left = 0.0f64;
    for k in 0..200 {
        let nn = (2 * k + 1) as f64;
        let sign = if k % 2 == 0 { 1.0 } else { -1.0 };
        startup_left += sign * 32.0 / (PI.powi(3) * nn.powi(3)) * (-nu * nn * nn * PI * PI * steps as f64 / (h * h)).exp();
    }
    let converged = startup_left < 1e-4;
    let mut warnings: Vec<String> = Vec::new();
    if !converged {
        let need = (h * h / (nu * PI * PI) * (32.0 / PI.powi(3) / 1e-4).ln()).ceil();
        warnings.push(format!(
            "not yet steady: after {steps} steps the centre still lacks about {:.3} % of its final speed (start-up series), so rel_error is mostly start-up, not error; about {need} steps reach 0.01 %",
            100.0 * startup_left
        ));
    }
    json!({
        "u_max": u_max,
        "u_max_exact": u_ex_max,
        "rel_error": (u_max - u_ex_max).abs() / u_ex_max,
        "profile_rms_error": rms,
        "startup_left": startup_left,
        "converged": converged,
        "warnings": warnings,
    })
}

fn run_cylinder(req: &Request) -> Value {
    let nx = req.inputs.get("nx").and_then(Value::as_u64).unwrap_or(400) as usize;
    let ny = req.inputs.get("ny").and_then(Value::as_u64).unwrap_or(100) as usize;
    let d = req.inputs.get("diameter_cells").and_then(Value::as_u64).unwrap_or(20) as usize;
    let re = req.f64("Re").unwrap_or(100.0);
    let u_lat = req.f64("u_lattice").unwrap_or(0.08);
    let steps = req.inputs.get("steps").and_then(Value::as_u64).unwrap_or(20000) as usize;

    let nu = u_lat * d as f64 / re;
    let tau = 3.0 * nu + 0.5;
    if tau < 0.51 {
        fail(
            &format!("relaxation time tau={tau:.4} is too close to 0.5; BGK goes unstable"),
            Some("raise diameter_cells or u_lattice, or lower Re (tau = 3*u*D/Re + 0.5 must exceed 0.51)"),
        );
    }
    if nx < 6 * d || ny < 3 * d {
        fail(
            &format!("domain {nx}x{ny} is too small for a cylinder of {d} cells"),
            Some(&format!("use nx >= {} and ny >= {}", 6 * d, 3 * d)),
        );
    }

    let cx = nx / 5;
    let cy = ny / 2;
    let r2 = (d as f64 / 2.0).powi(2);
    let n = nx * ny;
    let mut solid = vec![false; n];
    for x in 0..nx {
        for y in 0..ny {
            let dx = x as f64 - cx as f64;
            let dy = y as f64 - cy as f64;
            if dx * dx + dy * dy < r2 {
                solid[x * ny + y] = true;
            }
        }
    }

    let u_in: Vec<f64> = (0..ny)
        .map(|y| u_lat * (1.0 + 1e-4 * (2.0 * PI * y as f64 / (ny - 1) as f64).sin()))
        .collect();

    let mut f = vec![0.0; 9 * n];
    let mut f_tmp = vec![0.0; 9 * n];
    for x in 0..nx {
        for y in 0..ny {
            let i = x * ny + y;
            for q in 0..9 {
                f[q * n + i] = feq(q, 1.0, u_in[y], 0.0);
            }
        }
    }

    let px = (cx + 3 * d).min(nx - 1);
    let py = cy;
    let p_idx = px * ny + py;
    let mut probe = vec![0.0; steps];
    let inv_tau = 1.0 / tau;

    for t in 0..steps {
        // Outflow at x = nx - 1
        for y in 0..ny {
            let dst = (nx - 1) * ny + y;
            let src = (nx - 2) * ny + y;
            for q in [3usize, 6, 7] {
                f[q * n + dst] = f[q * n + src];
            }
        }

        for x in 0..nx {
            for y in 0..ny {
                let i = x * ny + y;
                if solid[i] {
                    let mut old = [0.0; 9];
                    for q in 0..9 { old[q] = f[q * n + i]; }
                    for q in 0..9 { f[q * n + i] = old[OPP[q]]; }
                    continue;
                }
                let (rho, ux, uy) = if x == 0 {
                    let u0 = u_in[y];
                    let f_mid = f[i] + f[2 * n + i] + f[4 * n + i];
                    let f_left = f[3 * n + i] + f[6 * n + i] + f[7 * n + i];
                    let r = (f_mid + 2.0 * f_left) / (1.0 - u0);
                    // Zou-He inlet right-moving populations
                    let eq1 = feq(1, r, u0, 0.0);
                    let eq5 = feq(5, r, u0, 0.0);
                    let eq8 = feq(8, r, u0, 0.0);
                    let eq3 = feq(3, r, u0, 0.0);
                    let eq7 = feq(7, r, u0, 0.0);
                    let eq6 = feq(6, r, u0, 0.0);
                    f[n + i] = eq1 + f[3 * n + i] - eq3;
                    f[5 * n + i] = eq5 + f[7 * n + i] - eq7;
                    f[8 * n + i] = eq8 + f[6 * n + i] - eq6;
                    (r, u0, 0.0)
                } else {
                    let mut r = 0.0;
                    let mut vx = 0.0;
                    let mut vy = 0.0;
                    for q in 0..9 {
                        let fq = f[q * n + i];
                        r += fq;
                        vx += CX[q] as f64 * fq;
                        vy += CY[q] as f64 * fq;
                    }
                    (r, vx / r, vy / r)
                };
                if i == p_idx {
                    probe[t] = uy;
                }
                for q in 0..9 {
                    let fq = f[q * n + i];
                    f[q * n + i] = fq - (fq - feq(q, rho, ux, uy)) * inv_tau;
                }
            }
        }
        stream(&f, &mut f_tmp, nx, ny);
        std::mem::swap(&mut f, &mut f_tmp);

        if t % 1000 == 0 && !probe[t].is_finite() {
            fail(&format!("the flow blew up at step {t}"), Some("lower u_lattice (keep it under 0.1) or Re"));
        }
    }

    // Shedding frequency from upward zero crossings over last third
    let tail = &probe[(2 * steps / 3)..];
    let mean = tail.iter().sum::<f64>() / tail.len() as f64;
    let s: Vec<f64> = tail.iter().map(|&v| v - mean).collect();
    let amp = s.iter().map(|v| v.abs()).fold(0.0_f64, f64::max);
    let mut crossings = Vec::new();
    for i in 0..(s.len() - 1) {
        if s[i] < 0.0 && s[i + 1] >= 0.0 {
            crossings.push(i as f64 + s[i] / (s[i] - s[i + 1]));
        }
    }
    let (strouhal, periods) = if crossings.len() < 3 || amp < 1e-3 * u_lat {
        (None, 0usize)
    } else {
        let mut sum_dt = 0.0;
        for w in crossings.windows(2) {
            sum_dt += w[1] - w[0];
        }
        let period = sum_dt / (crossings.len() - 1) as f64;
        (Some(d as f64 / (period * u_lat)), crossings.len() - 1)
    };

    // Final macroscopic velocity & vorticity
    let mut ux = vec![0.0; n];
    let mut uy = vec![0.0; n];
    let mut rho_sum = 0.0;
    let mut fluid_n = 0usize;
    for i in 0..n {
        let mut r = 0.0;
        let mut vx = 0.0;
        let mut vy = 0.0;
        for q in 0..9 {
            let fq = f[q * n + i];
            r += fq;
            vx += CX[q] as f64 * fq;
            vy += CY[q] as f64 * fq;
        }
        ux[i] = vx / r;
        uy[i] = vy / r;
        if !solid[i] {
            rho_sum += r;
            fluid_n += 1;
        }
    }

    let mut vort = vec![0.0; n];
    for x in 0..nx {
        let xm = x.saturating_sub(1);
        let xp = (x + 1).min(nx - 1);
        let dx = (xp - xm) as f64;
        for y in 0..ny {
            let ym = y.saturating_sub(1);
            let yp = (y + 1).min(ny - 1);
            let dy = (yp - ym) as f64;
            let i = x * ny + y;
            if solid[i] {
                vort[i] = f64::NAN;
            } else {
                let duy_dx = (uy[xp * ny + y] - uy[xm * ny + y]) / dx;
                let dux_dy = (ux[x * ny + yp] - ux[x * ny + ym]) / dy;
                vort[i] = duy_dx - dux_dy;
            }
        }
    }

    // Write vorticity.png
    let lim_png = 0.6 * u_lat / d as f64 * 4.0;
    let mut img = RgbImage::new(nx as u32, ny as u32);
    for x in 0..nx {
        for y in 0..ny {
            let c = rdbu_color(vort[x * ny + y], lim_png);
            img.put_pixel(x as u32, (ny - 1 - y) as u32, Rgb(c));
        }
    }
    let _ = img.save(out("vorticity.png"));

    // Write 3D scene.glb
    let step = 2usize;
    let snx = (nx + step - 1) / step;
    let sny = (ny + step - 1) / step;
    let mut w_sub = vec![0.0; snx * sny];
    let mut abs_vals = Vec::with_capacity(snx * sny);
    for ix in 0..snx {
        for iy in 0..sny {
            let v = vort[(ix * step) * ny + (iy * step)];
            let clean = if v.is_finite() { v } else { 0.0 };
            w_sub[ix * sny + iy] = clean;
            abs_vals.push(clean.abs());
        }
    }
    abs_vals.sort_by(|a, b| a.total_cmp(b));
    let lim = abs_vals[(abs_vals.len() * 995 / 1000).min(abs_vals.len() - 1)].max(1e-12);
    let height = 0.12 * nx as f64;

    let mut mesh = Mesh::new("vorticity");
    for ix in 0..snx {
        for iy in 0..sny {
            let v = w_sub[ix * sny + iy];
            let z = (v / lim).clamp(-1.0, 1.0) * height * 0.5;
            mesh.positions.push([(ix * step) as f32, z as f32, -((iy * step) as f32)]);
            mesh.normals.push([0.0, 1.0, 0.0]);
            let t = ((v / lim).clamp(-1.0, 1.0) + 1.0) * 0.5;
            mesh.colors.push(band_color(t, 16));
        }
    }
    for ix in 0..(snx - 1) {
        for iy in 0..(sny - 1) {
            let a = (ix * sny + iy) as u32;
            let b = ((ix + 1) * sny + iy) as u32;
            mesh.indices.extend_from_slice(&[a, a + 1, b, b, a + 1, b + 1]);
        }
    }
    let mut post = Mesh::new("cylinder");
    cylinder(
        &mut post,
        [cx as f32, -(height * 0.6) as f32, -(cy as f32)],
        [cx as f32, (height * 0.6) as f32, -(cy as f32)],
        d as f32 / 2.0,
        [90, 92, 98],
        32,
    );
    let mut sc = Scene::new(&format!("vortex street, Re {re}"), "lattice cells");
    sc.meshes.push(mesh);
    sc.meshes.push(post);
    sc.legend = Some(Legend {
        title: "vorticity".into(),
        unit: "1/step".into(),
        min: -lim,
        max: lim,
        bands: 16,
    });
    if let Ok(glb) = sc.to_glb() {
        let _ = std::fs::write(out("scene.glb"), glb);
    }

    let mut csv = String::from("step,uy_over_U\n");
    for t in (0..steps).step_by(10) {
        csv.push_str(&format!("{t},{:.6e}\n", probe[t] / u_lat));
    }
    let _ = std::fs::write(out("probe.csv"), csv);

    json!({
        "strouhal": strouhal,
        "shedding_periods": periods,
        "probe_amplitude_over_U": amp / u_lat,
        "tau": tau,
        "nu_lattice": nu,
        "mass_ratio": rho_sum / fluid_n as f64,
    })
}

fn main() {
    let req = Request::read();
    let mode = req.str("mode").unwrap_or("cylinder");
    let values = if mode == "poiseuille" {
        run_poiseuille(&req)
    } else {
        run_cylinder(&req)
    };
    done(values);
}
