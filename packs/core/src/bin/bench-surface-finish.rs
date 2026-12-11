#![forbid(unsafe_code)]

use bench_protocol::{Request, done, fail, out};
use bench_scene::{Finish, Mesh, Scene};
use image::{Rgb, RgbImage};
use serde_json::{Value, json};
use std::f64::consts::PI;

fn hash2d(x: u32, y: u32, seed: u32) -> f64 {
    let mut h = x.wrapping_mul(374761393) ^ y.wrapping_mul(668265263) ^ seed.wrapping_mul(1442695041);
    h = (h ^ (h >> 13)).wrapping_mul(1274126177);
    h ^= h >> 16;
    (h as f64) / (u32::MAX as f64)
}

fn main() {
    let req = Request::read();
    let finish_kind = req.str("finish").unwrap_or("brushed_metal");
    let res = req.inputs.get("resolution").and_then(Value::as_u64).unwrap_or(256);
    if !(32..=1024).contains(&res) {
        fail(&format!("resolution must be 32 to 1024 pixels, not {res}"), None);
    }
    let res = res as u32;
    // 0.1.2 clamped each of these into range without saying so; now an input out of range is refused.
    let size_mm = req.f64("tile_size_mm").unwrap_or(20.0);
    let depth_mm = req.f64("depth_mm").unwrap_or(0.05);
    let pitch_mm = req.f64("pitch_mm").unwrap_or(1.0);
    let base_rough = req.f64("base_roughness").unwrap_or(0.3);
    if size_mm <= 0.0 || depth_mm < 0.0 || pitch_mm <= 0.0 {
        fail("tile_size_mm and pitch_mm must be positive and depth_mm not negative", None);
    }
    if !(0.0..=1.0).contains(&base_rough) {
        fail("base_roughness must be between 0 and 1", None);
    }
    let metallic = req.f64("metallic").unwrap_or(match finish_kind {
        "brushed_metal" | "knurled" | "anodized" | "machined_swirl" => 0.85,
        _ => 0.05,
    });
    if !(0.0..=1.0).contains(&metallic) {
        fail("metallic must be between 0 and 1", None);
    }
    let base_rgb: [u8; 3] = match req.inputs.get("base_color") {
        None => match finish_kind {
            "carbon_weave" => [38, 42, 48],
            "fdm_print" => [235, 110, 30],
            "anodized" => [55, 85, 145],
            _ => [186, 192, 200],
        },
        Some(v) => {
            let ok = v.as_array().filter(|a| a.len() == 3).and_then(|a| {
                let c: Vec<u8> = a.iter().filter_map(|x| x.as_u64().filter(|&u| u <= 255).map(|u| u as u8)).collect();
                (c.len() == 3).then(|| [c[0], c[1], c[2]])
            });
            // 0.1.2 wrapped 300 to 44 and replaced a malformed colour by the default, silently.
            ok.unwrap_or_else(|| fail("base_color must be three whole numbers from 0 to 255, [r, g, b]", None))
        }
    };
    let mut warnings: Vec<String> = Vec::new();
    let px_mm = size_mm / res as f64;
    let periodic = matches!(finish_kind, "knurled" | "carbon_weave" | "fdm_print" | "machined_swirl");
    if periodic && pitch_mm < 4.0 * px_mm {
        warnings.push(format!(
            "the pitch ({pitch_mm} mm) is under 4 pixels ({:.4} mm each): the pattern is under-sampled and its R_a and R_q are not those of the pattern",
            px_mm
        ));
    }
    let cells = size_mm / pitch_mm;
    let whole = |k: f64| ((cells / k) - (cells / k).round()).abs() < 1e-9;
    let seamless = match finish_kind {
        "knurled" | "fdm_print" => whole(1.0),
        "carbon_weave" => whole(4.0),
        "machined_swirl" => false,
        _ => true,
    };
    if !seamless {
        warnings.push(match finish_kind {
            "machined_swirl" => "machined_swirl is centred on the tile and does not repeat seamlessly".to_string(),
            "carbon_weave" => "the tile is not a whole number of 4-pitch weave repeats, so it does not tile seamlessly".to_string(),
            _ => "the tile is not a whole number of pitches, so it does not tile seamlessly".to_string(),
        });
    }
    let n = res as usize;
    let mut h_mm = vec![0.0_f64; n * n];
    let mut r_map = vec![base_rough; n * n];

    for y in 0..n {
        let ym = y as f64 / n as f64 * size_mm;
        for x in 0..n {
            let xm = x as f64 / n as f64 * size_mm;
            let idx = y * n + x;
            let (h, rv) = match finish_kind {
                "smooth" => (0.0, base_rough),
                "brushed_metal" => {
                    let streak = hash2d(0, y as u32, 42) * 0.7 + hash2d((x / 16) as u32, y as u32, 7) * 0.3;
                    ((streak - 0.5) * depth_mm, (base_rough + (streak - 0.5) * 0.12).clamp(0.0, 1.0))
                }
                "knurled" => {
                    let u = ((xm + ym) / pitch_mm).rem_euclid(1.0);
                    let v = ((xm - ym) / pitch_mm).rem_euclid(1.0);
                    let pu = 1.0 - (2.0 * u - 1.0).abs();
                    let pv = 1.0 - (2.0 * v - 1.0).abs();
                    let pyr = pu.min(pv);
                    (pyr * depth_mm, (base_rough + (1.0 - pyr) * 0.25).clamp(0.0, 1.0))
                }
                "anodized" => {
                    let grain = hash2d(x as u32, y as u32, 99) - 0.5;
                    (grain * depth_mm, (base_rough + grain * 0.1).clamp(0.0, 1.0))
                }
                "carbon_weave" => {
                    let ix = (xm / pitch_mm).floor() as i32;
                    let iy = (ym / pitch_mm).floor() as i32;
                    let fx = (xm / pitch_mm).rem_euclid(1.0);
                    let fy = (ym / pitch_mm).rem_euclid(1.0);
                    let warp = ((ix + iy).rem_euclid(4)) < 2;
                    let arch = if warp { (PI * fx).sin() } else { (PI * fy).sin() };
                    let rv = if warp { (base_rough - 0.08).max(0.05) } else { (base_rough + 0.12).min(0.95) };
                    (arch * depth_mm, rv)
                }
                "fdm_print" => {
                    let ph = (ym / pitch_mm).rem_euclid(1.0);
                    let ripple = (PI * ph).sin();
                    (ripple * depth_mm, (base_rough + (1.0 - ripple) * 0.18).clamp(0.0, 1.0))
                }
                "machined_swirl" => {
                    let r = (xm - 0.5 * size_mm).hypot(ym - 0.5 * size_mm);
                    let w = 0.5 * (1.0 + (2.0 * PI * r / pitch_mm).cos());
                    (w * depth_mm, (base_rough + (0.5 - w) * 0.1).clamp(0.0, 1.0))
                }
                other => fail(
                    &format!("unknown finish '{other}'"),
                    Some("use smooth, brushed_metal, knurled, anodized, carbon_weave, fdm_print, or machined_swirl"),
                ),
            };
            h_mm[idx] = h;
            r_map[idx] = rv;
        }
    }

    let mean_h = h_mm.iter().sum::<f64>() / (n * n) as f64;
    let ra_mm = h_mm.iter().map(|&v| (v - mean_h).abs()).sum::<f64>() / (n * n) as f64;
    let rq_mm = (h_mm.iter().map(|&v| (v - mean_h).powi(2)).sum::<f64>() / (n * n) as f64).sqrt();
    let dx = size_mm / n as f64;

    let mut albedo_img = RgbImage::new(res, res);
    let mut normal_img = RgbImage::new(res, res);
    let mut rough_img = RgbImage::new(res, res);
    let mut norm_len_err = 0.0_f64;

    for y in 0..n {
        let ym = (y + n - 1) % n;
        let yp = (y + 1) % n;
        for x in 0..n {
            let xm = (x + n - 1) % n;
            let xp = (x + 1) % n;
            let idx = y * n + x;
            let dhdx = (h_mm[y * n + xp] - h_mm[y * n + xm]) / (2.0 * dx);
            let dhdy = (h_mm[yp * n + x] - h_mm[ym * n + x]) / (2.0 * dx);
            let len = (dhdx * dhdx + dhdy * dhdy + 1.0).sqrt();
            let nx = -dhdx / len;
            let ny = -dhdy / len;
            let nz = 1.0 / len;
            norm_len_err = norm_len_err.max(((nx * nx + ny * ny + nz * nz).sqrt() - 1.0).abs());

            let shade = (0.85 + 0.15 * nz).clamp(0.0, 1.0);
            albedo_img.put_pixel(
                x as u32,
                y as u32,
                Rgb([
                    (base_rgb[0] as f64 * shade).round().clamp(0.0, 255.0) as u8,
                    (base_rgb[1] as f64 * shade).round().clamp(0.0, 255.0) as u8,
                    (base_rgb[2] as f64 * shade).round().clamp(0.0, 255.0) as u8,
                ]),
            );
            normal_img.put_pixel(
                x as u32,
                y as u32,
                Rgb([
                    ((nx * 0.5 + 0.5) * 255.0).round().clamp(0.0, 255.0) as u8,
                    ((ny * 0.5 + 0.5) * 255.0).round().clamp(0.0, 255.0) as u8,
                    ((nz * 0.5 + 0.5) * 255.0).round().clamp(0.0, 255.0) as u8,
                ]),
            );
            let r_u8 = (r_map[idx] * 255.0).round().clamp(0.0, 255.0) as u8;
            let m_u8 = (metallic * 255.0).round().clamp(0.0, 255.0) as u8;
            // glTF MetallicRoughness convention: G = roughness, B = metallic
            rough_img.put_pixel(x as u32, y as u32, Rgb([255, r_u8, m_u8]));
        }
    }
    let _ = albedo_img.save(out("albedo.png"));
    let _ = normal_img.save(out("normal.png"));
    let _ = rough_img.save(out("metallic_roughness.png"));

    // 3D embossed swatch plaque scene.glb (downsampled 48x48 grid)
    let g = 48usize;
    let mut mesh = Mesh::new(&format!("{finish_kind} swatch"));
    mesh.finish = Some(Finish { metallic: metallic as f32, roughness: base_rough as f32 });
    for iy in 0..g {
        let sy = iy * (n - 1) / (g - 1);
        for ix in 0..g {
            let sx = ix * (n - 1) / (g - 1);
            let h = h_mm[sy * n + sx];
            let px = ix as f32 / (g - 1) as f32 * size_mm as f32;
            let pz = -(iy as f32 / (g - 1) as f32 * size_mm as f32);
            mesh.positions.push([px, (h * 4.0) as f32, pz]);
            mesh.normals.push([0.0, 1.0, 0.0]);
            let p = albedo_img.get_pixel(sx as u32, sy as u32).0;
            mesh.colors.push(p);
        }
    }
    for iy in 0..(g - 1) {
        for ix in 0..(g - 1) {
            let a = (iy * g + ix) as u32;
            let b = a + 1;
            let c = ((iy + 1) * g + ix) as u32;
            let d = c + 1;
            mesh.indices.extend_from_slice(&[a, b, d, a, d, c]);
        }
    }
    let mut scene = Scene::new(&format!("Surface finish: {finish_kind}"), "mm");
    scene.meshes.push(mesh);
    if let Ok(glb) = scene.to_glb() {
        let _ = std::fs::write(out("scene.glb"), glb);
    }

    done(json!({
        "finish": finish_kind,
        "resolution": res,
        "tile_size_mm": size_mm,
        "ra_um": ra_mm * 1000.0,
        "rq_um": rq_mm * 1000.0,
        "mean_roughness": r_map.iter().sum::<f64>() / (n * n) as f64,
        "metallic": metallic,
        "normal_unit_error": norm_len_err,
        "seamless": seamless,
        "warnings": warnings,
    }));
}
