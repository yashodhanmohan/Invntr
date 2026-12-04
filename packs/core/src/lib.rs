//! Shared pure-Rust utilities for ported Bench core instruments:
//! linear algebra, CSV parsing, and lightweight deterministic PNG plotting.
#![forbid(unsafe_code)]

use image::{Rgb, RgbImage};
use serde_json::Value;
use std::path::Path;

pub fn finite_json(x: f64) -> Value {
    if x.is_finite() {
        serde_json::json!(x)
    } else {
        Value::Null
    }
}

/// Solve dense linear system A x = b via Gaussian elimination with partial pivoting.
pub fn solve_linear(mut a: Vec<Vec<f64>>, mut b: Vec<f64>) -> Result<Vec<f64>, String> {
    let n = b.len();
    if a.len() != n || a.iter().any(|r| r.len() != n) {
        return Err("matrix dimension mismatch".into());
    }
    for col in 0..n {
        let mut pivot = col;
        let mut max_v = a[col][col].abs();
        for row in (col + 1)..n {
            if a[row][col].abs() > max_v {
                max_v = a[row][col].abs();
                pivot = row;
            }
        }
        if max_v < 1e-18 {
            return Err("singular matrix".into());
        }
        if pivot != col {
            a.swap(col, pivot);
            b.swap(col, pivot);
        }
        let diag = a[col][col];
        for row in (col + 1)..n {
            let f = a[row][col] / diag;
            a[row][col] = 0.0;
            for k in (col + 1)..n {
                a[row][k] -= f * a[col][k];
            }
            b[row] -= f * b[col];
        }
    }
    let mut x = vec![0.0; n];
    for i in (0..n).rev() {
        let mut s = b[i];
        for j in (i + 1)..n {
            s -= a[i][j] * x[j];
        }
        x[i] = s / a[i][i];
    }
    Ok(x)
}

pub const PALETTE: [[u8; 3]; 8] = [
    [31, 119, 180],
    [255, 127, 14],
    [44, 160, 44],
    [214, 39, 40],
    [148, 103, 189],
    [140, 86, 75],
    [227, 119, 194],
    [127, 127, 127],
];

pub struct LineSeries {
    pub xs: Vec<f64>,
    pub ys: Vec<f64>,
    pub color: [u8; 3],
    pub dashed: bool,
}

fn draw_line(img: &mut RgbImage, x0: i32, y0: i32, x1: i32, y1: i32, col: Rgb<u8>, dashed: bool) {
    let dx = (x1 - x0).abs();
    let dy = -(y1 - y0).abs();
    let sx = if x0 < x1 { 1 } else { -1 };
    let sy = if y0 < y1 { 1 } else { -1 };
    let mut err = dx + dy;
    let (mut x, mut y) = (x0, y0);
    let w = img.width() as i32;
    let h = img.height() as i32;
    let mut step = 0i32;
    loop {
        if (!dashed || (step / 4) % 2 == 0) && x >= 0 && x < w && y >= 0 && y < h {
            img.put_pixel(x as u32, y as u32, col);
        }
        if x == x1 && y == y1 {
            break;
        }
        let e2 = 2 * err;
        if e2 >= dy {
            err += dy;
            x += sx;
        }
        if e2 <= dx {
            err += dx;
            y += sy;
        }
        step += 1;
    }
}

/// Render a clean, deterministic PNG line plot without matplotlib.
pub fn write_line_plot(path: &Path, width: u32, height: u32, series: &[LineSeries], logy: bool) {
    let mut img = RgbImage::from_pixel(width, height, Rgb([255, 255, 255]));
    let pad_l = 55i32;
    let pad_r = 20i32;
    let pad_t = 25i32;
    let pad_b = 40i32;
    let pw = (width as i32 - pad_l - pad_r).max(10);
    let ph = (height as i32 - pad_t - pad_b).max(10);

    let mut xmin = f64::INFINITY;
    let mut xmax = f64::NEG_INFINITY;
    let mut ymin = f64::INFINITY;
    let mut ymax = f64::NEG_INFINITY;
    for s in series {
        for (&x, &y) in s.xs.iter().zip(s.ys.iter()) {
            let yv = if logy {
                if y > 0.0 { y.log10() } else { continue }
            } else {
                y
            };
            if x.is_finite() && yv.is_finite() {
                xmin = xmin.min(x);
                xmax = xmax.max(x);
                ymin = ymin.min(yv);
                ymax = ymax.max(yv);
            }
        }
    }
    if !xmin.is_finite() || !ymin.is_finite() {
        let _ = img.save(path);
        return;
    }
    if (xmax - xmin).abs() < 1e-15 {
        xmin -= 1.0;
        xmax += 1.0;
    }
    if (ymax - ymin).abs() < 1e-15 {
        ymin -= 1.0;
        ymax += 1.0;
    }
    let ypad = 0.05 * (ymax - ymin);
    ymin -= ypad;
    ymax += ypad;

    // Grid & axes
    let grid = Rgb([230, 234, 240]);
    for k in 1..5 {
        let gx = pad_l + pw * k / 5;
        let gy = pad_t + ph * k / 5;
        draw_line(&mut img, gx, pad_t, gx, pad_t + ph, grid, false);
        draw_line(&mut img, pad_l, gy, pad_l + pw, gy, grid, false);
    }
    let axis = Rgb([60, 66, 74]);
    draw_line(&mut img, pad_l, pad_t, pad_l, pad_t + ph, axis, false);
    draw_line(&mut img, pad_l, pad_t + ph, pad_l + pw, pad_t + ph, axis, false);
    draw_line(&mut img, pad_l + pw, pad_t, pad_l + pw, pad_t + ph, axis, false);
    draw_line(&mut img, pad_l, pad_t, pad_l + pw, pad_t, axis, false);

    let map_pt = |x: f64, y: f64| -> Option<(i32, i32)> {
        let yv = if logy {
            if y > 0.0 { y.log10() } else { return None }
        } else {
            y
        };
        if !x.is_finite() || !yv.is_finite() {
            return None;
        }
        let px = pad_l + ((x - xmin) / (xmax - xmin) * pw as f64).round() as i32;
        let py = pad_t + ph - ((yv - ymin) / (ymax - ymin) * ph as f64).round() as i32;
        Some((px, py))
    };

    for s in series {
        let col = Rgb(s.color);
        let mut prev: Option<(i32, i32)> = None;
        for (&x, &y) in s.xs.iter().zip(s.ys.iter()) {
            if let Some(cur) = map_pt(x, y) {
                if let Some(p) = prev {
                    draw_line(&mut img, p.0, p.1, cur.0, cur.1, col, s.dashed);
                    if !s.dashed {
                        draw_line(&mut img, p.0, p.1 + 1, cur.0, cur.1 + 1, col, false);
                    }
                }
                prev = Some(cur);
            } else {
                prev = None;
            }
        }
    }
    let _ = img.save(path);
}

/// Simple RdBu_r diverging colormap for 2D heatmaps (v in -lim..=lim).
pub fn rdbu_color(v: f64, lim: f64) -> [u8; 3] {
    if !v.is_finite() {
        return [80, 84, 90];
    }
    let t = (v / lim.max(1e-12)).clamp(-1.0, 1.0);
    if t < 0.0 {
        let a = -t;
        [
            (255.0 * (1.0 - 0.85 * a)).round() as u8,
            (255.0 * (1.0 - 0.65 * a)).round() as u8,
            255,
        ]
    } else {
        let a = t;
        [
            255,
            (255.0 * (1.0 - 0.75 * a)).round() as u8,
            (255.0 * (1.0 - 0.85 * a)).round() as u8,
        ]
    }
}
