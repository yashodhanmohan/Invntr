//! The hologram styles' labels: a transparent RGBA layer drawn on the CPU with the same camera as
//! the 3D, then composited (with a glow) by the post pass. Every number on it comes from the scene:
//! its bounding box, its unit, its legend, the position of its hottest result colour, and an
//! optional caption (the run it came from).
//!
//! The font is a 5 x 7 pixel font written here (upper case, digits, the symbols units need).

use bench_scene::{Legend, Scene, band_color};

/// What the labels need from a scene, computed once when it is uploaded.
#[derive(Clone, Debug, Default)]
pub struct HudData {
    pub name: String,
    pub unit: String,
    pub legend: Option<Legend>,
    /// The vertex whose colour is closest to the legend's top band: where the result peaks.
    pub peak: Option<[f32; 3]>,
    pub triangles: usize,
}

impl HudData {
    pub fn of(s: &Scene) -> HudData {
        let peak = s.legend.as_ref().and_then(|l| {
            let top = band_color(1.0, l.bands);
            let mut best: Option<(i32, [f32; 3])> = None;
            for m in &s.meshes {
                for (p, c) in m.positions.iter().zip(&m.colors) {
                    let d = (i32::from(c[0]) - i32::from(top[0])).pow(2) + (i32::from(c[1]) - i32::from(top[1])).pow(2) + (i32::from(c[2]) - i32::from(top[2])).pow(2);
                    if best.is_none_or(|(b, _)| d < b) {
                        best = Some((d, *p));
                    }
                }
            }
            // Only a real hit on the top band counts (an exact band colour, give or take rounding).
            best.filter(|(d, _)| *d < 300).map(|(_, p)| p)
        });
        HudData { name: s.name.clone(), unit: s.unit.clone(), legend: s.legend.clone(), peak, triangles: s.triangle_count() }
    }

    /// The scene's unit when it is a length (geometry is drawn in it); result scenes carry the
    /// result's unit instead, and their dimensions are shown without one.
    pub fn length_unit(&self) -> Option<&str> {
        const LENGTHS: [&str; 10] = ["m", "mm", "cm", "km", "um", "µm", "nm", "Å", "A", "in"];
        LENGTHS.contains(&self.unit.trim()).then_some(self.unit.trim())
    }
}

/// An RGBA8 layer (sRGB colour, straight alpha).
pub struct Layer {
    pub w: u32,
    pub h: u32,
    pub px: Vec<u8>,
}

impl Layer {
    pub fn new(w: u32, h: u32) -> Layer {
        Layer { w, h, px: vec![0; (w * h * 4) as usize] }
    }

    fn put(&mut self, x: i32, y: i32, c: [u8; 3], a: u8) {
        if x < 0 || y < 0 || x >= self.w as i32 || y >= self.h as i32 {
            return;
        }
        let i = ((y as u32 * self.w + x as u32) * 4) as usize;
        if self.px[i + 3] <= a {
            self.px[i..i + 3].copy_from_slice(&c);
            self.px[i + 3] = a;
        }
    }

    pub fn rect(&mut self, x: i32, y: i32, w: i32, h: i32, c: [u8; 3], a: u8) {
        for yy in y..y + h {
            for xx in x..x + w {
                self.put(xx, yy, c, a);
            }
        }
    }

    pub fn line(&mut self, a: [f32; 2], b: [f32; 2], width: f32, c: [u8; 3], alpha: u8) {
        let n = ((b[0] - a[0]).abs().max((b[1] - a[1]).abs()).ceil() as i32).max(1);
        let r = (width * 0.5).max(0.5);
        for k in 0..=n {
            let t = k as f32 / n as f32;
            let x = a[0] + (b[0] - a[0]) * t;
            let y = a[1] + (b[1] - a[1]) * t;
            let ri = r.ceil() as i32;
            for dy in -ri..=ri {
                for dx in -ri..=ri {
                    if ((dx * dx + dy * dy) as f32) <= r * r + 0.25 {
                        self.put(x.round() as i32 + dx, y.round() as i32 + dy, c, alpha);
                    }
                }
            }
        }
    }

    /// Text at (x, y) (top left), each font pixel drawn `scale` px square. Returns its width.
    pub fn text(&mut self, x: i32, y: i32, scale: i32, s: &str, c: [u8; 3], a: u8) -> i32 {
        let mut cx = x;
        for ch in s.chars() {
            let g = glyph(ch);
            for (row, bits) in g.iter().enumerate() {
                for col in 0..5 {
                    if bits & (0x10 >> col) != 0 {
                        self.rect(cx + col * scale, y + row as i32 * scale, scale, scale, c, a);
                    }
                }
            }
            cx += 6 * scale;
        }
        cx - x
    }
}

pub fn text_width(s: &str, scale: i32) -> i32 {
    s.chars().count() as i32 * 6 * scale
}

/// A reading in 3 to 4 significant figures, thousands grouped.
pub fn num(v: f64) -> String {
    if !v.is_finite() {
        return "-".into();
    }
    let a = v.abs();
    if a >= 10_000.0 {
        let s = format!("{:.0}", a);
        let mut out = String::new();
        for (i, ch) in s.chars().enumerate() {
            if i > 0 && (s.len() - i) % 3 == 0 {
                out.push(' ');
            }
            out.push(ch);
        }
        return if v < 0.0 { format!("-{out}") } else { out };
    }
    if a != 0.0 && (a < 1e-3) {
        return format!("{v:.2E}");
    }
    let d = if a == 0.0 { 1 } else { (3 - a.log10().floor() as i32).clamp(0, 4) as usize };
    format!("{v:.d$}")
}

fn project(mvp: &[[f32; 4]; 4], p: [f32; 3], w: u32, h: u32) -> Option<[f32; 2]> {
    let mut c = [0.0f32; 4];
    for (k, v) in [p[0], p[1], p[2], 1.0].iter().enumerate() {
        for r in 0..4 {
            c[r] += mvp[k][r] * v;
        }
    }
    (c[3] > 1e-6).then(|| [(c[0] / c[3] * 0.5 + 0.5) * w as f32, (0.5 - c[1] / c[3] * 0.5) * h as f32])
}

/// The labels for one frame.
pub fn draw(w: u32, h: u32, mvp: &[[f32; 4]; 4], bounds: ([f32; 3], [f32; 3]), center: [f32; 3], radius: f32, hud: &HudData, caption: Option<&str>, line: [u8; 3], bright: [u8; 3], panel: [u8; 3], top: i32, gauge: bool, scale: f32) -> Layer {
    let mut l = Layer::new(w, h);
    let s = (w.min(h) as f32 / 800.0).max(0.5) * scale.max(0.25);
    let sc = ((2.0 * s).round() as i32).max(1);
    let big = ((3.0 * s).round() as i32).max(2);
    let m = (34.0 * s) as i32;
    let unit = hud.length_unit().map(|u| format!(" {}", invntr_registry_core::typeset::unit(u))).unwrap_or_default();
    let (lo, hi) = bounds;

    // Corner block: what this is, where it came from, on a dark panel (below `top`, the window's toolbar).
    let m_top = m + top;
    let mut y = m_top;
    let title = caption.map(upper).unwrap_or_else(|| upper(&hud.name));
    let big = if text_width(&clip(&title, 40), big) as f32 > w as f32 * 0.5 { sc.max(big - 1).min(((w as f32 * 0.5) / text_width(&clip(&title, 40), 1).max(1) as f32) as i32).max(sc) } else { big };
    let meta = format!("TRIANGLES {}   UNIT {}", num(hud.triangles as f64), invntr_registry_core::typeset::unit(&hud.unit));
    let bw_ = text_width(&clip(&title, 40), big).max(text_width(&clip(&upper(&hud.name), 56), sc)).max(text_width(&meta, sc));
    let bh_ = 9 * big + if caption.is_some() && !hud.name.is_empty() { 9 * sc } else { 0 } + 7 * sc;
    let pad = (10.0 * s) as i32;
    l.rect(m - pad, m_top - pad, bw_ + 2 * pad, bh_ + 2 * pad, panel, 150);
    l.line([(m - pad) as f32, (m_top - pad) as f32], [(m - pad + bw_ + 2 * pad) as f32, (m_top - pad) as f32], 1.0, line, 160);
    l.text(m, y, big, &clip(&title, 40), bright, 255);
    y += 9 * big;
    if caption.is_some() && !hud.name.is_empty() {
        l.text(m, y, sc, &clip(&upper(&hud.name), 56), line, 230);
        y += 9 * sc;
    }
    l.text(m, y, sc, &meta, line, 210);

    // Size, bottom left.
    let dims = [hi[0] - lo[0], hi[1] - lo[1], hi[2] - lo[2]];
    let size = format!("SIZE {} × {} × {}{unit}", num(f64::from(dims[0])), num(f64::from(dims[1])), num(f64::from(dims[2])));
    let sy = h as i32 - m - 7 * sc - (10.0 * s) as i32;
    // In the window the axis gizmo owns the bottom left, so the line moves right.
    let sx = if top > 0 { w as i32 - m - text_width(&size, sc) } else { m };
    // Boxes already taken (corner block, size line): edge labels that would land on one are left out.
    let mut taken = vec![(m - pad, m_top - pad, bw_ + 2 * pad, bh_ + 2 * pad), (sx - pad, sy - pad, text_width(&size, sc) + 2 * pad, 7 * sc + 2 * pad)];
    // The gauge's place, right edge, middle (drawn last, reserved now).
    let gauge_at = hud.legend.as_ref().filter(|_| gauge).map(|lg| {
        let bh = (h as f32 * 0.42) as i32;
        let bw = (12.0 * s) as i32;
        let bx = w as i32 - m - bw - text_width("0000.0", sc) - (14.0 * s) as i32;
        let by = (h as i32 - bh) / 2;
        let head = format!("{} {}", upper(&lg.title), invntr_registry_core::typeset::unit(&lg.unit));
        let gx = (w as i32 - m - text_width(&clip(&head, 22), sc)).min(bx - (8.0 * s) as i32);
        (bh, bw, bx, by, head, gx)
    });
    if let Some((bh, _, _, by, _, gx)) = &gauge_at {
        taken.push((gx - pad, by - 14 * sc - pad, w as i32 - m - gx + 2 * pad, bh + 14 * sc + 2 * pad + 4));
    }
    l.rect(sx - pad, sy - pad, text_width(&size, sc) + 2 * pad, 7 * sc + 2 * pad, panel, 150);
    l.text(sx, sy, sc, &size, line, 230);

    // Dimension callouts: the three edges from the box corner lowest on screen.
    let corners: Vec<[f32; 3]> = (0..8).map(|k| [if k & 1 == 1 { hi[0] } else { lo[0] }, if k & 2 == 2 { hi[1] } else { lo[1] }, if k & 4 == 4 { hi[2] } else { lo[2] }]).collect();
    let pc: Vec<Option<[f32; 2]>> = corners.iter().map(|&c| project(mvp, c, w, h)).collect();
    if let Some((k0, p0)) = pc.iter().enumerate().filter_map(|(k, p)| p.map(|p| (k, p))).max_by(|a, b| a.1[1].total_cmp(&b.1[1])) {
        let mid = project(mvp, center, w, h).unwrap_or([w as f32 * 0.5, h as f32 * 0.5]);
        for axis in 0..3 {
            let k1 = k0 ^ (1 << axis);
            let Some(p1) = pc[k1] else { continue };
            let len = ((p1[0] - p0[0]).powi(2) + (p1[1] - p0[1]).powi(2)).sqrt();
            if len < 60.0 * s {
                continue;
            }
            let e = [(p0[0] + p1[0]) * 0.5, (p0[1] + p1[1]) * 0.5];
            let away = [e[0] - mid[0], e[1] - mid[1]];
            let n = (away[0] * away[0] + away[1] * away[1]).sqrt().max(1e-3);
            let at = [e[0] + away[0] / n * 26.0 * s, e[1] + away[1] / n * 26.0 * s];
            let txt = format!("{}{unit}", num(f64::from(dims[axis])));
            let tw = text_width(&txt, sc) as f32;
            let (tx, ty) = ((at[0] - tw * 0.5) as i32, (at[1] - 3.5 * sc as f32) as i32 + if away[1] > 0.0 { 6 * sc } else { -8 * sc });
            if tx < 0 || ty < 0 || tx + tw as i32 > w as i32 || ty + 7 * sc > h as i32 || !clear(&taken, tx, ty, tw as i32, 7 * sc) {
                continue;
            }
            l.line(e, [at[0], at[1]], 1.2 * s, line, 200);
            l.text(tx, ty, sc, &txt, bright, 255);
            taken.push((tx, ty, tw as i32, 7 * sc));
        }
    }

    // Range ring values, on the floor toward the eye.
    let eye_dir = {
        let a = project(mvp, [center[0], lo[1], center[2]], w, h);
        let b = project(mvp, [center[0], lo[1], center[2] + radius], w, h);
        match (a, b) {
            (Some(a), Some(b)) if b[1] > a[1] => 1.0f32,
            _ => -1.0,
        }
    };
    for k in 1..=3 {
        let r = radius * k as f32;
        if let Some(p) = project(mvp, [center[0] + r * 0.70, lo[1] - 0.02 * radius, center[2] + eye_dir * r * 0.71], w, h) {
            let right = if hud.legend.is_some() { w as f32 * 0.70 } else { w as f32 - 80.0 * s };
            let txt = format!("R {}{unit}", num(f64::from(r)));
            let (tx, ty, tw) = (p[0] as i32 + (6.0 * s) as i32, p[1] as i32 - 4 * sc, text_width(&txt, sc));
            if p[0] > 0.0 && p[1] > 0.0 && p[0] < right && p[1] < h as f32 - 3.0 * m as f32 && clear(&taken, tx, ty, tw, 7 * sc) {
                l.text(tx, ty, sc, &txt, line, 170);
                taken.push((tx, ty, tw, 7 * sc));
            }
        }
    }

    // The result scale as a gauge, right edge; and a callout on the result's peak.
    if let Some(lg) = &hud.legend {
        if let Some((bh, bw, bx, by, head, gx)) = gauge_at.clone() {
        l.rect(gx - pad, by - 14 * sc - pad, w as i32 - m - gx + 2 * pad, bh + 14 * sc + 2 * pad + 4, panel, 150);
        l.text(w as i32 - m - text_width(&clip(&head, 22), sc), by - 14 * sc, sc, &clip(&head, 22), bright, 255);
        for yy in 0..bh {
            let t = 1.0 - yy as f64 / f64::from((bh - 1).max(1));
            l.rect(bx, by + yy, bw, 1, band_color(t, lg.bands), 235);
        }
        l.line([bx as f32 - 2.0, by as f32 - 2.0], [bx as f32 - 2.0, (by + bh) as f32 + 1.0], 1.0, line, 200);
        for (k, v) in [(0, lg.max), (1, (lg.max + lg.min) * 0.5), (2, lg.min)] {
            let ty = by + (bh - 1) * k / 2;
            l.line([(bx + bw) as f32 + 2.0, ty as f32], [(bx + bw) as f32 + 9.0 * s, ty as f32], 1.2 * s, line, 220);
            l.text(bx + bw + (12.0 * s) as i32, ty - 3 * sc, sc, &num(v), bright, 240);
        }
        }
        if let Some(pk) = hud.peak.and_then(|p| project(mvp, p, w, h)) {
            let txt = format!("MAX {} {}", num(lg.max), invntr_registry_core::typeset::unit(&lg.unit));
            let tw = text_width(&txt, sc) as f32;
            // Four ways out (up or down, right or left); the first whose label is clear of the
            // panels and inside the picture wins, else the one toward the open side.
            let place = |dx: f32, dy: f32, reach: f32| {
                let knee = [pk[0] + dx * 46.0 * s, pk[1] + dy * reach * s];
                let end = [knee[0] + dx * (tw + 14.0 * s), knee[1]];
                let tx = if dx > 0.0 { knee[0] + 8.0 * s } else { end[0] + 6.0 * s };
                let ty = knee[1] - 10.0 * sc as f32;
                (knee, end, tx as i32, ty as i32)
            };
            let side = if pk[0] < w as f32 * 0.62 { 1.0 } else { -1.0 };
            let mut tries = vec![];
            for reach in [46.0, 96.0, 150.0] {
                tries.extend([(side, -1.0, reach), (-side, -1.0, reach), (side, 1.0, reach), (-side, 1.0, reach)]);
            }
            let fits = |&(dx, dy, reach): &(f32, f32, f32)| {
                let (_, _, tx, ty) = place(dx, dy, reach);
                tx >= 0 && ty >= 0 && tx + tw as i32 <= w as i32 && ty + 8 * sc <= h as i32 && clear(&taken, tx, ty, tw as i32, 8 * sc)
            };
            // Nowhere clear: the square alone marks the peak; the gauge already prints the value.
            if let Some((dx, dy, reach)) = tries.iter().copied().find(|t| fits(t)) {
                let (knee, end, tx, ty) = place(dx, dy, reach);
                l.line(pk, knee, 1.4 * s, bright, 235);
                l.line(knee, end, 1.4 * s, bright, 235);
                l.text(tx, ty, sc, &txt, bright, 255);
            }
            // A square around the peak (the live window pulses a ring on it too).
            let q = 6.0 * s;
            for (a, b) in [([-q, -q], [q, -q]), ([q, -q], [q, q]), ([q, q], [-q, q]), ([-q, q], [-q, -q])] {
                l.line([pk[0] + a[0], pk[1] + a[1]], [pk[0] + b[0], pk[1] + b[1]], 1.3 * s, bright, 235);
            }
        }
    }
    l
}

/// True when the box (x, y, w, h) overlaps none of `taken`.
fn clear(taken: &[(i32, i32, i32, i32)], x: i32, y: i32, w: i32, h: i32) -> bool {
    taken.iter().all(|&(tx, ty, tw, th)| x + w < tx || tx + tw < x || y + h < ty || ty + th < y)
}

/// Text as people write it (m^2 → m², lambda → λ), the same rules as the websites.
fn typeset(s: &str) -> String {
    invntr_registry_core::typeset::plain_basic(s)
}

/// A HUD title: typeset, then capitals, except where case carries meaning: a unit after a number
/// (3 µm², 20 mPa) and any word holding a math character (u₀, λ) keep theirs.
fn upper(s: &str) -> String {
    let t = typeset(s);
    let mut out = String::with_capacity(t.len());
    let mut after_number = false;
    for (k, word) in t.split(' ').enumerate() {
        if k > 0 {
            out.push(' ');
        }
        let keep = after_number || !word.is_ascii();
        out += &if keep { word.to_string() } else { word.to_ascii_uppercase() };
        after_number = word.trim_end_matches([',', ';', ':']).chars().last().is_some_and(|c| c.is_ascii_digit());
    }
    out
}

fn clip(s: &str, n: usize) -> String {
    if s.chars().count() <= n { s.to_string() } else { s.chars().take(n.saturating_sub(1)).collect::<String>() + "." }
}

/// The 5 x 7 glyph for a character (bit 4 is the left column).
fn glyph(c: char) -> [u8; 7] {
    if let Some(g) = small_glyph(c) {
        return g;
    }
    match c {
        ' ' => [0; 7],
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
        'N' => [0x11, 0x11, 0x19, 0x15, 0x13, 0x11, 0x11],
        'O' => [0x0E, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0E],
        'P' => [0x1E, 0x11, 0x11, 0x1E, 0x10, 0x10, 0x10],
        'Q' => [0x0E, 0x11, 0x11, 0x11, 0x15, 0x12, 0x0D],
        'R' => [0x1E, 0x11, 0x11, 0x1E, 0x14, 0x12, 0x11],
        'S' => [0x0F, 0x10, 0x10, 0x0E, 0x01, 0x01, 0x1E],
        'T' => [0x1F, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04],
        'U' => [0x11, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0E],
        'V' => [0x11, 0x11, 0x11, 0x11, 0x11, 0x0A, 0x04],
        'W' => [0x11, 0x11, 0x11, 0x15, 0x15, 0x15, 0x0A],
        'X' => [0x11, 0x11, 0x0A, 0x04, 0x0A, 0x11, 0x11],
        'Y' => [0x11, 0x11, 0x11, 0x0A, 0x04, 0x04, 0x04],
        'Z' => [0x1F, 0x01, 0x02, 0x04, 0x08, 0x10, 0x1F],
        '.' => [0, 0, 0, 0, 0, 0x0C, 0x0C],
        ',' => [0, 0, 0, 0, 0x0C, 0x04, 0x08],
        '-' => [0, 0, 0, 0x1F, 0, 0, 0],
        '+' => [0, 0x04, 0x04, 0x1F, 0x04, 0x04, 0],
        ':' => [0, 0x0C, 0x0C, 0, 0x0C, 0x0C, 0],
        '/' => [0, 0x01, 0x02, 0x04, 0x08, 0x10, 0],
        '(' => [0x02, 0x04, 0x08, 0x08, 0x08, 0x04, 0x02],
        ')' => [0x08, 0x04, 0x02, 0x02, 0x02, 0x04, 0x08],
        '%' => [0x18, 0x19, 0x02, 0x04, 0x08, 0x13, 0x03],
        '°' => [0x0C, 0x12, 0x12, 0x0C, 0, 0, 0],
        'µ' | 'μ' | 'Μ' => [0, 0, 0x11, 0x11, 0x11, 0x1E, 0x10],
        'Å' | 'å' => [0x04, 0x0A, 0x04, 0x0E, 0x11, 0x1F, 0x11],
        '×' => [0, 0x11, 0x0A, 0x04, 0x0A, 0x11, 0],
        '_' => [0, 0, 0, 0, 0, 0, 0x1F],
        '=' => [0, 0, 0x1F, 0, 0x1F, 0, 0],
        '#' => [0x0A, 0x0A, 0x1F, 0x0A, 0x1F, 0x0A, 0x0A],
        '\'' => [0x04, 0x04, 0x08, 0, 0, 0, 0],
        '<' => [0x02, 0x04, 0x08, 0x10, 0x08, 0x04, 0x02],
        '>' => [0x08, 0x04, 0x02, 0x01, 0x02, 0x04, 0x08],
        '^' => [0x04, 0x0A, 0x11, 0, 0, 0, 0],
        '|' => [0x04, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04],
        // lower case: units keep their case (mPa is not MPa)
        'a' => [0, 0, 0x0E, 0x01, 0x0F, 0x11, 0x0F],
        'b' => [0x10, 0x10, 0x16, 0x19, 0x11, 0x11, 0x1E],
        'c' => [0, 0, 0x0E, 0x10, 0x10, 0x11, 0x0E],
        'd' => [0x01, 0x01, 0x0D, 0x13, 0x11, 0x11, 0x0F],
        'e' => [0, 0, 0x0E, 0x11, 0x1F, 0x10, 0x0E],
        'f' => [0x06, 0x09, 0x08, 0x1C, 0x08, 0x08, 0x08],
        'g' => [0, 0x0F, 0x11, 0x11, 0x0F, 0x01, 0x0E],
        'h' => [0x10, 0x10, 0x16, 0x19, 0x11, 0x11, 0x11],
        'i' => [0x04, 0, 0x0C, 0x04, 0x04, 0x04, 0x0E],
        'j' => [0x02, 0, 0x06, 0x02, 0x02, 0x12, 0x0C],
        'k' => [0x10, 0x10, 0x12, 0x14, 0x18, 0x14, 0x12],
        'l' => [0x0C, 0x04, 0x04, 0x04, 0x04, 0x04, 0x0E],
        'm' => [0, 0, 0x1A, 0x15, 0x15, 0x11, 0x11],
        'n' => [0, 0, 0x16, 0x19, 0x11, 0x11, 0x11],
        'o' => [0, 0, 0x0E, 0x11, 0x11, 0x11, 0x0E],
        'p' => [0, 0, 0x1E, 0x11, 0x1E, 0x10, 0x10],
        'q' => [0, 0, 0x0D, 0x13, 0x0F, 0x01, 0x01],
        'r' => [0, 0, 0x16, 0x19, 0x10, 0x10, 0x10],
        's' => [0, 0, 0x0E, 0x10, 0x0E, 0x01, 0x1E],
        't' => [0x08, 0x08, 0x1C, 0x08, 0x08, 0x09, 0x06],
        'u' => [0, 0, 0x11, 0x11, 0x11, 0x13, 0x0D],
        'v' => [0, 0, 0x11, 0x11, 0x11, 0x0A, 0x04],
        'w' => [0, 0, 0x11, 0x11, 0x15, 0x15, 0x0A],
        'x' | 'χ' => [0, 0, 0x11, 0x0A, 0x04, 0x0A, 0x11],
        'y' => [0, 0, 0x11, 0x11, 0x0F, 0x01, 0x0E],
        'z' => [0, 0, 0x1F, 0x02, 0x04, 0x08, 0x1F],
        // Greek
        'α' => [0, 0, 0x09, 0x15, 0x12, 0x12, 0x0D],
        'β' => [0x0C, 0x12, 0x14, 0x12, 0x11, 0x1E, 0x10],
        'γ' => [0, 0, 0x11, 0x0A, 0x04, 0x04, 0x04],
        'δ' => [0x06, 0x08, 0x04, 0x0E, 0x11, 0x11, 0x0E],
        'ε' => [0, 0, 0x0F, 0x10, 0x0E, 0x10, 0x0F],
        'η' => [0, 0, 0x16, 0x19, 0x11, 0x11, 0x01],
        'θ' | 'Θ' => [0x0E, 0x11, 0x11, 0x1F, 0x11, 0x11, 0x0E],
        'κ' => [0, 0, 0x12, 0x14, 0x18, 0x14, 0x12],
        'λ' => [0x08, 0x04, 0x04, 0x0A, 0x0A, 0x11, 0x11],
        'ν' => [0, 0, 0x11, 0x11, 0x12, 0x14, 0x18],
        'π' => [0, 0, 0x1F, 0x0A, 0x0A, 0x0A, 0x0A],
        'ρ' => [0, 0, 0x0E, 0x11, 0x11, 0x1E, 0x10],
        'σ' => [0, 0, 0x0F, 0x12, 0x11, 0x11, 0x0E],
        'τ' => [0, 0, 0x1F, 0x04, 0x04, 0x04, 0x02],
        'φ' => [0x04, 0x04, 0x0E, 0x15, 0x15, 0x0E, 0x04],
        'ψ' => [0x04, 0x15, 0x15, 0x15, 0x0E, 0x04, 0x04],
        'ω' => [0, 0, 0x0A, 0x11, 0x15, 0x15, 0x0A],
        'Γ' => [0x1F, 0x10, 0x10, 0x10, 0x10, 0x10, 0x10],
        'Δ' => [0x04, 0x04, 0x0A, 0x0A, 0x11, 0x11, 0x1F],
        'Λ' => [0x04, 0x04, 0x0A, 0x0A, 0x11, 0x11, 0x11],
        'Π' => [0x1F, 0x0A, 0x0A, 0x0A, 0x0A, 0x0A, 0x0A],
        'Σ' => [0x1F, 0x10, 0x08, 0x04, 0x08, 0x10, 0x1F],
        'Φ' => [0x04, 0x0E, 0x15, 0x15, 0x15, 0x0E, 0x04],
        'Ψ' => [0x15, 0x15, 0x15, 0x0E, 0x04, 0x04, 0x04],
        'Ω' => [0x0E, 0x11, 0x11, 0x11, 0x0A, 0x0A, 0x1B],
        // math
        '√' => [0x07, 0x04, 0x04, 0x04, 0x14, 0x0C, 0x04],
        '±' => [0x04, 0x04, 0x1F, 0x04, 0x04, 0, 0x1F],
        '≤' => [0x02, 0x04, 0x08, 0x04, 0x02, 0, 0x1F],
        '≥' => [0x08, 0x04, 0x02, 0x04, 0x08, 0, 0x1F],
        '→' => [0, 0x04, 0x02, 0x1F, 0x02, 0x04, 0],
        '·' => [0, 0, 0, 0x0C, 0x0C, 0, 0],
        '≈' => [0, 0x08, 0x15, 0x02, 0x08, 0x15, 0x02],
        '≠' => [0, 0x01, 0x1F, 0x04, 0x1F, 0x10, 0],
        '−' => [0, 0, 0, 0x1F, 0, 0, 0],
        '∞' => [0, 0, 0x0A, 0x15, 0x15, 0x0A, 0],
        '∂' => [0x0C, 0x02, 0x01, 0x0F, 0x11, 0x11, 0x0E],
        '∑' => [0x1F, 0x10, 0x08, 0x04, 0x08, 0x10, 0x1F],
        '∫' => [0x02, 0x05, 0x04, 0x04, 0x04, 0x14, 0x08],
        '∇' => [0x1F, 0x11, 0x11, 0x0A, 0x0A, 0x04, 0x04],
        '′' => [0x04, 0x04, 0x08, 0, 0, 0, 0],
        '∝' => [0, 0, 0x0B, 0x14, 0x14, 0x0B, 0],
        'ħ' => [0x10, 0x3C & 0x1F, 0x16, 0x19, 0x11, 0x11, 0x11],
        '[' => [0x0E, 0x08, 0x08, 0x08, 0x08, 0x08, 0x0E],
        ']' => [0x0E, 0x02, 0x02, 0x02, 0x02, 0x02, 0x0E],
        _ => [0x0E, 0x11, 0x01, 0x02, 0x04, 0, 0x04],
    }
}

/// Superscript and subscript digits and signs: a 3 x 5 figure at the top (super) or bottom (sub).
fn small_glyph(c: char) -> Option<[u8; 7]> {
    const D: [[u8; 5]; 12] = [
        [7, 5, 5, 5, 7], [2, 6, 2, 2, 7], [7, 1, 7, 4, 7], [7, 1, 7, 1, 7], [5, 5, 7, 1, 1], [7, 4, 7, 1, 7],
        [7, 4, 7, 5, 7], [7, 1, 2, 2, 2], [7, 5, 7, 5, 7], [7, 5, 7, 1, 7], [0, 0, 7, 0, 0], [0, 2, 7, 2, 0],
    ];
    let (k, top) = if let Some(k) = "⁰¹²³⁴⁵⁶⁷⁸⁹⁻⁺".chars().position(|x| x == c) {
        (k, true)
    } else if let Some(k) = "₀₁₂₃₄₅₆₇₈₉₋₊".chars().position(|x| x == c) {
        (k, false)
    } else {
        return None;
    };
    let mut g = [0u8; 7];
    for (r, bits) in D[k].iter().enumerate() {
        g[if top { r } else { r + 2 }] = bits << 1;
    }
    Some(g)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn titles_are_capitals_but_units_and_symbols_keep_their_case() {
        assert_eq!(upper(r"$\rho u_0$ at $60^\circ$, $\Delta p \pm 3$ $\mathrm{\mu m^2}$ and 20 mPa"), "ρu₀ AT 60°, Δp ± 3 μm² AND 20 mPa");
    }

    #[test]
    fn numbers_read_like_an_instrument() {
        assert_eq!(num(124.949), "124.9");
        assert_eq!(num(0.10632), "0.1063");
        assert_eq!(num(24352.0), "24 352");
        assert_eq!(num(8.0), "8.000");
        assert_eq!(num(0.0), "0.0");
    }

    #[test]
    fn every_digit_and_unit_symbol_has_a_glyph() {
        let unknown = glyph('\u{2603}');
        for c in "0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz.,-+:/()%°µÅ×|⁰¹²³⁴⁵⁶⁷⁸⁹⁻⁺₀₁₂₃₄₅₆₇₈₉αβγδεηθκλμνπρστφχψωΓΔΘΛΠΣΦΨΩ√±≤≥→·≈≠−∞∂∑∫∇′∝ħ[]".chars() {
            assert_ne!(glyph(c), unknown, "{c}");
        }
    }

    #[test]
    fn the_peak_is_where_the_top_band_colour_is() {
        let mut s = Scene::new("bar", "MPa");
        let mut m = bench_scene::Mesh::new("bar");
        let cold = band_color(0.0, 12);
        let hot = band_color(1.0, 12);
        m.tri([[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]], [cold, cold, hot]);
        s.meshes.push(m);
        s.legend = Some(Legend { title: "von Mises".into(), unit: "MPa".into(), min: 0.0, max: 125.0, bands: 12 });
        assert_eq!(HudData::of(&s).peak, Some([0.0, 1.0, 0.0]));
    }
}
