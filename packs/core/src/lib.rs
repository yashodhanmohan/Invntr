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

#[derive(Default)]
pub struct PlotLabels {
    pub title: Option<String>,
    pub xlabel: Option<String>,
    pub ylabel: Option<String>,
    pub legend: Vec<(String, [u8; 3], bool)>,
}

/// Compact 5x7 ASCII bitmap glyph (7 rows, low 5 bits = left-to-right pixels, bit 4 = leftmost).
fn glyph_5x7(ch: char) -> [u8; 7] {
    match ch.to_ascii_uppercase() {
        '0' => [0x0E, 0x11, 0x13, 0x15, 0x19, 0x11, 0x0E],
        '1' => [0x04, 0x0C, 0x04, 0x04, 0x04, 0x04, 0x0E],
        '2' => [0x0E, 0x11, 0x01, 0x02, 0x04, 0x08, 0x1F],
        '3' => [0x1F, 0x02, 0x04, 0x02, 0x01, 0x11, 0x0E],
        '4' => [0x02, 0x06, 0x0A, 0x12, 0x1F, 0x02, 0x02],
        '5' => [0x1F, 0x10, 0x1E, 0x01, 0x01, 0x11, 0x0E],
        '6' => [0x06, 0x08, 0x10, 0x1E, 0x11, 0x11, 0x0E],
        '7' => [0x1F, 0x01, 0x02, 0x04, 0x08, 0x08, 0x08],
        '8' => [0x0E, 0x11, 0x11, 0x0E, 0x11, 0x11, 0x0E],
        '9' => [0x0E, 0x11, 0x11, 0x0F, 0x01, 0x02, 0x0C],
        'A' => [0x0E, 0x11, 0x11, 0x1F, 0x11, 0x11, 0x11],
        'B' => [0x1E, 0x11, 0x11, 0x1E, 0x11, 0x11, 0x1E],
        'C' => [0x0E, 0x11, 0x10, 0x10, 0x10, 0x11, 0x0E],
        'D' => [0x1C, 0x12, 0x11, 0x11, 0x11, 0x12, 0x1C],
        'E' => [0x1F, 0x10, 0x10, 0x1E, 0x10, 0x10, 0x1F],
        'F' => [0x1F, 0x10, 0x10, 0x1E, 0x10, 0x10, 0x10],
        'G' => [0x0E, 0x11, 0x10, 0x17, 0x11, 0x11, 0x0F],
        'H' => [0x11, 0x11, 0x11, 0x1F, 0x11, 0x11, 0x11],
        'I' => [0x0E, 0x04, 0x04, 0x04, 0x04, 0x04, 0x0E],
        'J' => [0x07, 0x02, 0x02, 0x02, 0x02, 0x12, 0x0C],
        'K' => [0x11, 0x12, 0x14, 0x18, 0x14, 0x12, 0x11],
        'L' => [0x10, 0x10, 0x10, 0x10, 0x10, 0x10, 0x1F],
        'M' => [0x11, 0x1B, 0x15, 0x15, 0x11, 0x11, 0x11],
        'N' => [0x11, 0x19, 0x15, 0x13, 0x11, 0x11, 0x11],
        'O' => [0x0E, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0E],
        'P' => [0x1E, 0x11, 0x11, 0x1E, 0x10, 0x10, 0x10],
        'Q' => [0x0E, 0x11, 0x11, 0x11, 0x15, 0x12, 0x0D],
        'R' => [0x1E, 0x11, 0x11, 0x1E, 0x14, 0x12, 0x11],
        'S' => [0x0F, 0x10, 0x10, 0x0E, 0x01, 0x01, 0x1E],
        'T' => [0x1F, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04],
        'U' => [0x11, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0E],
        'V' => [0x11, 0x11, 0x11, 0x11, 0x11, 0x0A, 0x04],
        'W' => [0x11, 0x11, 0x11, 0x15, 0x15, 0x1B, 0x11],
        'X' => [0x11, 0x11, 0x0A, 0x04, 0x0A, 0x11, 0x11],
        'Y' => [0x11, 0x11, 0x0A, 0x04, 0x04, 0x04, 0x04],
        'Z' => [0x1F, 0x01, 0x02, 0x04, 0x08, 0x10, 0x1F],
        '-' => [0x00, 0x00, 0x00, 0x1F, 0x00, 0x00, 0x00],
        '+' => [0x00, 0x04, 0x04, 0x1F, 0x04, 0x04, 0x00],
        '.' => [0x00, 0x00, 0x00, 0x00, 0x00, 0x0C, 0x0C],
        ',' => [0x00, 0x00, 0x00, 0x00, 0x04, 0x04, 0x08],
        ':' => [0x00, 0x0C, 0x0C, 0x00, 0x0C, 0x0C, 0x00],
        '/' => [0x01, 0x02, 0x02, 0x04, 0x08, 0x08, 0x10],
        '(' => [0x02, 0x04, 0x08, 0x08, 0x08, 0x04, 0x02],
        ')' => [0x08, 0x04, 0x02, 0x02, 0x02, 0x04, 0x08],
        '[' => [0x0E, 0x08, 0x08, 0x08, 0x08, 0x08, 0x0E],
        ']' => [0x0E, 0x02, 0x02, 0x02, 0x02, 0x02, 0x0E],
        '%' => [0x19, 0x19, 0x02, 0x04, 0x08, 0x13, 0x13],
        '_' => [0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x1F],
        '=' => [0x00, 0x00, 0x1F, 0x00, 0x1F, 0x00, 0x00],
        '^' => [0x04, 0x0A, 0x11, 0x00, 0x00, 0x00, 0x00],
        ' ' => [0x00; 7],
        _ => [0x00, 0x0E, 0x01, 0x06, 0x04, 0x00, 0x04],
    }
}

fn draw_text(img: &mut RgbImage, x0: i32, y0: i32, text: &str, col: Rgb<u8>, scale: i32) {
    let w = img.width() as i32;
    let h = img.height() as i32;
    for (ci, ch) in text.chars().enumerate() {
        let g = glyph_5x7(ch);
        let cx = x0 + (ci as i32) * 6 * scale;
        for (ry, &bits) in g.iter().enumerate() {
            for rx in 0..5 {
                if (bits >> (4 - rx)) & 1 == 1 {
                    for sy in 0..scale {
                        for sx in 0..scale {
                            let px = cx + rx * scale + sx;
                            let py = y0 + (ry as i32) * scale + sy;
                            if px >= 0 && px < w && py >= 0 && py < h {
                                img.put_pixel(px as u32, py as u32, col);
                            }
                        }
                    }
                }
            }
        }
    }
}

fn draw_text_rot90(img: &mut RgbImage, x0: i32, y_bottom: i32, text: &str, col: Rgb<u8>) {
    let w = img.width() as i32;
    let h = img.height() as i32;
    for (ci, ch) in text.chars().enumerate() {
        let g = glyph_5x7(ch);
        let base_y = y_bottom - (ci as i32) * 6;
        for (ry, &bits) in g.iter().enumerate() {
            for rx in 0..5 {
                if (bits >> (4 - rx)) & 1 == 1 {
                    let px = x0 + ry as i32;
                    let py = base_y - rx;
                    if px >= 0 && px < w && py >= 0 && py < h {
                        img.put_pixel(px as u32, py as u32, col);
                    }
                }
            }
        }
    }
}

fn fmt_tick(v: f64) -> String {
    if v.abs() < 1e-12 {
        return "0".into();
    }
    let a = v.abs();
    if !(1e-3..1e5).contains(&a) {
        format!("{v:.2e}")
    } else if a >= 100.0 {
        format!("{v:.1}")
    } else if a >= 1.0 {
        format!("{v:.2}")
    } else {
        format!("{v:.3}")
    }
}

fn fill_rect(img: &mut RgbImage, x0: i32, y0: i32, rw: i32, rh: i32, col: Rgb<u8>) {
    let w = img.width() as i32;
    let h = img.height() as i32;
    for y in y0.max(0)..(y0 + rh).min(h) {
        for x in x0.max(0)..(x0 + rw).min(w) {
            img.put_pixel(x as u32, y as u32, col);
        }
    }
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
    write_line_plot_labeled(path, width, height, series, logy, None);
}

/// Render a deterministic PNG line plot with optional title, axis labels, tick numbers, and legend.
pub fn write_line_plot_labeled(
    path: &Path,
    width: u32,
    height: u32,
    series: &[LineSeries],
    logy: bool,
    labels: Option<&PlotLabels>,
) {
    let mut img = RgbImage::from_pixel(width, height, Rgb([255, 255, 255]));
    let has_labels = labels.is_some();
    let pad_l = if has_labels { 76i32 } else { 55i32 };
    let pad_r = 22i32;
    let pad_t = if labels.and_then(|l| l.title.as_ref()).is_some_and(|t| !t.is_empty()) { 34i32 } else { 22i32 };
    let pad_b = if has_labels { 52i32 } else { 40i32 };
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
    let axis = Rgb([50, 56, 64]);
    let ink = Rgb([32, 36, 44]);
    for k in 1..5 {
        let gx = pad_l + pw * k / 5;
        let gy = pad_t + ph * k / 5;
        draw_line(&mut img, gx, pad_t, gx, pad_t + ph, grid, false);
        draw_line(&mut img, pad_l, gy, pad_l + pw, gy, grid, false);
    }
    draw_line(&mut img, pad_l, pad_t, pad_l, pad_t + ph, axis, false);
    draw_line(&mut img, pad_l, pad_t + ph, pad_l + pw, pad_t + ph, axis, false);
    draw_line(&mut img, pad_l + pw, pad_t, pad_l + pw, pad_t + ph, axis, false);
    draw_line(&mut img, pad_l, pad_t, pad_l + pw, pad_t, axis, false);

    // Tick marks & numeric tick labels
    if has_labels {
        for k in 0..=5 {
            let frac = k as f64 / 5.0;
            let gx = pad_l + pw * k / 5;
            draw_line(&mut img, gx, pad_t + ph, gx, pad_t + ph + 4, axis, false);
            let xv = xmin + frac * (xmax - xmin);
            let xl = fmt_tick(xv);
            let tw = (xl.len() as i32) * 6;
            draw_text(&mut img, (gx - tw / 2).max(2), pad_t + ph + 8, &xl, ink, 1);

            let gy = pad_t + ph - ph * k / 5;
            draw_line(&mut img, pad_l - 4, gy, pad_l, gy, axis, false);
            let yv = ymin + frac * (ymax - ymin);
            let yl = if logy { format!("1e{}", fmt_tick(yv)) } else { fmt_tick(yv) };
            let yw = (yl.len() as i32) * 6;
            draw_text(&mut img, (pad_l - 7 - yw).max(2), gy - 3, &yl, ink, 1);
        }
    }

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

    if let Some(lbl) = labels {
        if let Some(t) = lbl.title.as_deref().filter(|s| !s.is_empty()) {
            let tw = (t.len() as i32) * 6;
            draw_text(&mut img, (pad_l + (pw - tw) / 2).max(4), 12, t, ink, 1);
        }
        if let Some(xl) = lbl.xlabel.as_deref().filter(|s| !s.is_empty()) {
            let tw = (xl.len() as i32) * 6;
            draw_text(&mut img, (pad_l + (pw - tw) / 2).max(4), height as i32 - 14, xl, ink, 1);
        }
        if let Some(yl) = lbl.ylabel.as_deref().filter(|s| !s.is_empty()) {
            let th = (yl.len() as i32) * 6;
            draw_text_rot90(&mut img, 8, pad_t + (ph + th) / 2, yl, ink);
        }
        if !lbl.legend.is_empty() {
            let shown: Vec<&(String, [u8; 3], bool)> = lbl.legend.iter().take(6).collect();
            let max_chars = shown.iter().map(|(n, _, _)| n.len().min(22)).max().unwrap_or(4) as i32;
            let bw = 28 + max_chars * 6 + 10;
            let bh = (shown.len() as i32) * 13 + 8;
            let bx = pad_l + pw - bw - 8;
            let by = pad_t + 8;
            fill_rect(&mut img, bx, by, bw, bh, Rgb([250, 250, 252]));
            draw_line(&mut img, bx, by, bx + bw, by, grid, false);
            draw_line(&mut img, bx, by + bh, bx + bw, by + bh, grid, false);
            draw_line(&mut img, bx, by, bx, by + bh, grid, false);
            draw_line(&mut img, bx + bw, by, bx + bw, by + bh, grid, false);
            for (idx, (name, col, dashed)) in shown.iter().enumerate() {
                let ly = by + 9 + (idx as i32) * 13;
                draw_line(&mut img, bx + 6, ly, bx + 22, ly, Rgb(*col), *dashed);
                if !*dashed {
                    draw_line(&mut img, bx + 6, ly + 1, bx + 22, ly + 1, Rgb(*col), false);
                }
                let short: String = name.chars().take(22).collect();
                draw_text(&mut img, bx + 27, ly - 3, &short, ink, 1);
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
