//! Pure-Rust port of the Bench `optics` instrument: light on small spheres in a box.
#![forbid(unsafe_code)]

use bench_core_instruments::finite_json;
use bench_protocol::{Request, done, fail, out};
use bench_scene::{Finish, Lines, Mesh, Scene, cuboid, sphere};
use image::{Rgb, RgbImage};
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::f64::consts::PI;
use std::fs;
use std::io::Write;

const C_LIGHT: f64 = 299_792_458.0;
const G0: f64 = 9.80665;

// -----------------------------------------------------------------------------
// Input helpers

fn num(
    d: &Map<String, Value>,
    key: &str,
    default: Option<f64>,
    positive: bool,
    allow_zero: bool,
    lo: Option<f64>,
    hi: Option<f64>,
) -> f64 {
    let v = match d.get(key) {
        Some(Value::Null) | None => match default {
            Some(def) => def,
            None => fail(&format!("{key} is required"), None),
        },
        Some(val) => match val.as_f64() {
            Some(f) => f,
            None => fail(&format!("{key} must be a number, got {val}"), None),
        },
    };
    if !v.is_finite() || (positive && (v < 0.0 || (v == 0.0 && !allow_zero))) {
        fail(&format!("{key} must be a positive number, got {v}"), None);
    }
    if lo.is_some_and(|l| v < l) || hi.is_some_and(|h| v > h) {
        fail(
            &format!("{key} must be between {:?} and {:?}, got {v}", lo, hi),
            None,
        );
    }
    v
}

fn sub_obj<'a>(d: &'a Map<String, Value>, key: &str) -> &'a Map<String, Value> {
    static EMPTY: std::sync::OnceLock<Map<String, Value>> = std::sync::OnceLock::new();
    d.get(key)
        .and_then(Value::as_object)
        .unwrap_or_else(|| EMPTY.get_or_init(Map::new))
}

fn vec3_from_value(v: &Value) -> Option<[f64; 3]> {
    let arr = v.as_array()?;
    if arr.len() != 3 {
        return None;
    }
    Some([arr[0].as_f64()?, arr[1].as_f64()?, arr[2].as_f64()?])
}

// -----------------------------------------------------------------------------
// Math & special functions

/// Gauss-Legendre quadrature nodes and weights on [-1, 1].
fn leggauss(n: usize) -> (Vec<f64>, Vec<f64>) {
    let mut x = vec![0.0; n];
    let mut w = vec![0.0; n];
    let m = n.div_ceil(2);
    for i in 0..m {
        let mut z = (PI * (i as f64 + 0.75) / (n as f64 + 0.5)).cos();
        let mut pp = 0.0;
        for _ in 0..20 {
            let mut p1 = 1.0;
            let mut p2 = 0.0;
            for j in 1..=n {
                let p3 = p2;
                p2 = p1;
                p1 = ((2 * j - 1) as f64 * z * p2 - (j - 1) as f64 * p3) / j as f64;
            }
            pp = n as f64 * (z * p1 - p2) / (z * z - 1.0);
            let dz = p1 / pp;
            z -= dz;
            if dz.abs() < 1e-15 {
                break;
            }
        }
        x[i] = -z;
        x[n - 1 - i] = z;
        let wi = 2.0 / ((1.0 - z * z) * pp * pp);
        w[i] = wi;
        w[n - 1 - i] = wi;
    }
    (x, w)
}

/// Exponentially scaled modified Bessel function exp(-z) * I_0(z) for z >= 0.
fn bessel_i0e(z: f64) -> f64 {
    let z = z.abs();
    if z == 0.0 {
        return 1.0;
    }
    if z <= 25.0 {
        let half = 0.5 * z;
        let half2 = half * half;
        let mut term = 1.0;
        let mut sum = 1.0;
        for k in 1..120 {
            let kf = k as f64;
            term *= half2 / (kf * kf);
            sum += term;
            if term <= 1e-16 * sum {
                break;
            }
        }
        sum * (-z).exp()
    } else {
        let mut term = 1.0;
        let mut sum = 1.0;
        let inv_8z = 1.0 / (8.0 * z);
        for k in 1..40 {
            let m = (2 * k - 1) as f64;
            let next = term * (m * m) * inv_8z / (k as f64);
            if next > term {
                break;
            }
            term = next;
            sum += term;
            if term <= 1e-16 * sum {
                break;
            }
        }
        sum / (2.0 * PI * z).sqrt()
    }
}

/// Fraction of a Gaussian beam (1/e^2 radius w) on a disc of radius R, d off its axis.
/// Exact: F(b^2; 2, a^2) = 1 - Q_1(a, b) with a = d/s, b = R/s, s = w/2.
fn disc_fraction(r: f64, w: f64, d: f64) -> f64 {
    static GL32: std::sync::OnceLock<(Vec<f64>, Vec<f64>)> = std::sync::OnceLock::new();
    let s = 0.5 * w;
    let b = r / s;
    let a = d.abs() / s;
    if b <= 0.0 {
        return 0.0;
    }
    if a < 1e-15 {
        return -(-0.5 * b * b).exp_m1();
    }
    let (xq, wq) = GL32.get_or_init(|| leggauss(32));
    let integrand = |u: f64| -> f64 {
        let diff = u - a;
        u * (-0.5 * diff * diff).exp() * bessel_i0e(a * u)
    };
    if b <= a {
        if a - b > 38.0 {
            return 0.0;
        }
        let lo = (b - 12.0).max(0.0);
        let hi = b;
        let mid = 0.5 * (lo + hi);
        let half = 0.5 * (hi - lo);
        let mut acc = 0.0;
        for (&xi, &wi) in xq.iter().zip(wq.iter()) {
            acc += wi * integrand(mid + half * xi);
        }
        (half * acc).clamp(0.0, 1.0)
    } else {
        if b - a > 38.0 {
            return 1.0;
        }
        let lo = b;
        let hi = b + 12.0;
        let mid = 0.5 * (lo + hi);
        let half = 0.5 * (hi - lo);
        let mut q1 = 0.0;
        for (&xi, &wi) in xq.iter().zip(wq.iter()) {
            q1 += wi * integrand(mid + half * xi);
        }
        (1.0 - half * q1).clamp(0.0, 1.0)
    }
}

fn disc_fraction_quadrature(r: f64, w: f64, d: f64, n: usize) -> f64 {
    let s = 0.5 * w;
    let inv_2s2 = 1.0 / (2.0 * s * s);
    let norm = inv_2s2 / PI;
    let n_th = 2 * n;
    let dr = r / n as f64;
    let dth = 2.0 * PI / n_th as f64;
    let cos_th: Vec<f64> = (0..n_th)
        .map(|j| ((j as f64 + 0.5) * dth).cos())
        .collect();
    let mut sum = 0.0;
    for i in 0..n {
        let ri = (i as f64 + 0.5) * dr;
        let r2_d2 = ri * ri + d * d;
        let two_rd = 2.0 * ri * d;
        let mut inner = 0.0;
        for &ct in &cos_th {
            inner += (-(r2_d2 - two_rd * ct) * inv_2s2).exp();
        }
        sum += ri * inner;
    }
    sum * norm * dr * dth
}

fn phase_shape(alpha: f64, q: f64) -> f64 {
    let lam = 2.0 * (alpha.sin() + (PI - alpha) * alpha.cos()) / (3.0 * PI * PI);
    (1.0 - q) * lam + q / (4.0 * PI)
}

fn lens_area(r1: f64, r2: f64, d: f64) -> f64 {
    if d <= (r1 - r2).abs() {
        let m = r1.min(r2);
        return PI * m * m;
    }
    if d >= r1 + r2 {
        return 0.0;
    }
    let c1 = ((d * d + r1 * r1 - r2 * r2) / (2.0 * d * r1)).clamp(-1.0, 1.0);
    let c2 = ((d * d + r2 * r2 - r1 * r1) / (2.0 * d * r2)).clamp(-1.0, 1.0);
    let k = ((-d + r1 + r2) * (d + r1 - r2) * (d - r1 + r2) * (d + r1 + r2))
        .max(0.0)
        .sqrt();
    r1 * r1 * c1.acos() + r2 * r2 * c2.acos() - 0.5 * k
}

fn fresnel_normal(n: f64) -> f64 {
    let r = (n - 1.0) / (n + 1.0);
    r * r
}

fn heat_rise(p_abs: f64, r_m: f64, k_air: f64, nu: f64) -> f64 {
    p_abs / (2.0 * PI * nu * k_air * r_m)
}

fn dot3(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn sub3(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn cross3(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn norm3(a: [f64; 3]) -> f64 {
    dot3(a, a).sqrt()
}

fn median(vals: &[f64]) -> f64 {
    if vals.is_empty() {
        return 0.0;
    }
    let mut v = vals.to_vec();
    v.sort_by(|a, b| a.total_cmp(b));
    let n = v.len();
    if n % 2 == 1 {
        v[n / 2]
    } else {
        0.5 * (v[n / 2 - 1] + v[n / 2])
    }
}

// -----------------------------------------------------------------------------
// Deterministic PRNG (Xoshiro256**) for `poisson` mode

struct Rng {
    s: [u64; 4],
}

impl Rng {
    fn new(seed: u64) -> Self {
        let mut z = seed;
        let mut next_sm = || -> u64 {
            z = z.wrapping_add(0x9e3779b97f4a7c15);
            let mut x = z;
            x = (x ^ (x >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
            x = (x ^ (x >> 27)).wrapping_mul(0x94d049bb133111eb);
            x ^ (x >> 31)
        };
        Self {
            s: [next_sm(), next_sm(), next_sm(), next_sm()],
        }
    }

    fn next_u64(&mut self) -> u64 {
        let result = (self.s[1].wrapping_mul(5)).rotate_left(7).wrapping_mul(9);
        let t = self.s[1] << 17;
        self.s[2] ^= self.s[0];
        self.s[3] ^= self.s[1];
        self.s[1] ^= self.s[2];
        self.s[0] ^= self.s[3];
        self.s[2] ^= t;
        self.s[3] = self.s[3].rotate_left(45);
        result
    }

    fn uniform01(&mut self) -> f64 {
        ((self.next_u64() >> 11) as f64) * (1.0 / (1u64 << 53) as f64)
    }

    fn uniform(&mut self, lo: f64, hi: f64) -> f64 {
        lo + (hi - lo) * self.uniform01()
    }

    fn normal(&mut self) -> f64 {
        let u1 = self.uniform01().max(1e-300);
        let u2 = self.uniform01();
        (-2.0 * u1.ln()).sqrt() * (2.0 * PI * u2).cos()
    }

    fn poisson(&mut self, lam: f64) -> usize {
        if lam <= 0.0 {
            return 0;
        }
        if lam < 30.0 {
            let l = (-lam).exp();
            let mut k = 0usize;
            let mut p = 1.0;
            loop {
                k += 1;
                p *= self.uniform01();
                if p <= l {
                    return k - 1;
                }
            }
        } else {
            // Normal approximation is accurate to < 0.001% for large lambda (~1.7e5).
            (lam + lam.sqrt() * self.normal()).round().max(0.0) as usize
        }
    }
}

// -----------------------------------------------------------------------------
// Geometry & ray tracing

#[derive(Clone, Copy)]
struct BoxGeom {
    board_z: f64,
    board_hx: f64,
    board_hy: f64,
    wall_x: f64,
    wall_y: f64,
}

fn segment_board_block_one(a: [f64; 3], b: [f64; 3], bx: &BoxGeom) -> bool {
    let dz = b[2] - a[2];
    if dz.abs() < 1e-15 {
        return false;
    }
    for zb in [bx.board_z, -bx.board_z] {
        let s = (zb - a[2]) / dz;
        if s > 1e-9 && s < 1.0 - 1e-9 {
            let x = a[0] + s * (b[0] - a[0]);
            let y = a[1] + s * (b[1] - a[1]);
            if x.abs() <= bx.board_hx && y.abs() <= bx.board_hy {
                return true;
            }
        }
    }
    false
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum RayEnd {
    Board,
    Wall,
}

fn ray_end(p: [f64; 3], u: [f64; 3], bx: &BoxGeom) -> RayEnd {
    let mut best_t = f64::INFINITY;
    let mut best_kind = RayEnd::Wall;
    for (k, lim) in [(0usize, bx.wall_x), (1usize, bx.wall_y)] {
        if u[k].abs() > 1e-15 {
            let t = (lim.copysign(u[k]) - p[k]) / u[k];
            if t > 0.0 && t < best_t {
                best_t = t;
                best_kind = RayEnd::Wall;
            }
        }
    }
    if u[2].abs() > 1e-15 {
        let t = (bx.board_z.copysign(u[2]) - p[2]) / u[2];
        if t > 0.0 && t < best_t {
            let qx = p[0] + t * u[0];
            let qy = p[1] + t * u[1];
            best_kind = if qx.abs() <= bx.board_hx && qy.abs() <= bx.board_hy {
                RayEnd::Board
            } else {
                RayEnd::Wall
            };
        }
    }
    best_kind
}

fn projector_paths(
    a: [f64; 3],
    sites: &[[f64; 3]],
    r: f64,
    w: f64,
    delta: f64,
    bx: &BoxGeom,
) -> (Vec<f64>, Vec<f64>, Vec<RayEnd>) {
    let n = sites.len();
    let mut reach = vec![0.0; n];
    let mut esc = vec![0.0; n];
    let mut end = vec![RayEnd::Wall; n];
    let f_t = disc_fraction(r, w, delta);
    let cut = r + 2.5 * w;
    let cut2 = cut * cut;

    let rel: Vec<[f64; 3]> = sites.iter().map(|&s| sub3(s, a)).collect();
    let rel2: Vec<f64> = rel.iter().map(|&v| dot3(v, v)).collect();

    for i in 0..n {
        let v = rel[i];
        let l = rel2[i].sqrt();
        let u = [v[0] / l, v[1] / l, v[2] / l];
        end[i] = ray_end(sites[i], u, bx);
        if segment_board_block_one(a, sites[i], bx) {
            reach[i] = 0.0;
            esc[i] = 0.0;
            continue;
        }
        let mut before = 0.0;
        let mut after = 0.0;
        for j in 0..n {
            if j == i {
                continue;
            }
            let t = dot3(rel[j], u);
            if t <= 0.0 {
                continue;
            }
            let d2 = (rel2[j] - t * t).max(0.0);
            if d2 < cut2 {
                let fj = disc_fraction(r, w, d2.sqrt());
                let lf = (-fj.min(1.0 - 1e-15)).ln_1p();
                if t < l {
                    before += lf;
                } else if t > l {
                    after += lf;
                }
            }
        }
        let eb = before.exp();
        reach[i] = eb * f_t;
        if end[i] == RayEnd::Wall {
            esc[i] = eb * (1.0 - f_t) * after.exp();
        }
    }
    (reach, esc, end)
}

fn pair_crosstalk(
    a: [f64; 3],
    i: usize,
    sites: &[[f64; 3]],
    r: f64,
    w: f64,
    delta: f64,
    p_in: f64,
) -> Vec<(usize, f64)> {
    let v = sub3(sites[i], a);
    let l = norm3(v);
    let u = [v[0] / l, v[1] / l, v[2] / l];
    let cut = r + 2.5 * w;
    let cut2 = cut * cut;
    let mut cand: Vec<(usize, f64, f64)> = Vec::new();
    for (j, &sj) in sites.iter().enumerate() {
        if j == i {
            continue;
        }
        let rel = sub3(sj, a);
        let t = dot3(rel, u);
        if t <= 0.0 {
            continue;
        }
        let d2 = (dot3(rel, rel) - t * t).max(0.0);
        if d2 < cut2 {
            cand.push((j, t, d2.sqrt()));
        }
    }
    cand.sort_by(|x, y| x.1.total_cmp(&y.1));
    let mut out = Vec::with_capacity(cand.len());
    let mut p = p_in;
    let f_t = disc_fraction(r, w, delta);
    let mut passed = false;
    for (j, t, d) in cand {
        if !passed && t > l {
            p *= 1.0 - f_t;
            passed = true;
        }
        let fj = disc_fraction(r, w, d);
        out.push((j, p * fj));
        p *= 1.0 - fj;
    }
    out
}

fn eye_cover(
    eye: [f64; 3],
    targets: &[usize],
    sites: &[[f64; 3]],
    r: f64,
    bx: &BoxGeom,
) -> (Vec<f64>, Vec<bool>) {
    let n = sites.len();
    let mut dists = Vec::with_capacity(n);
    let mut uall = Vec::with_capacity(n);
    let mut ang = Vec::with_capacity(n);
    for &s in sites {
        let rel = sub3(s, eye);
        let d = norm3(rel);
        dists.push(d);
        uall.push([rel[0] / d, rel[1] / d, rel[2] / d]);
        ang.push((r / d).min(1.0).asin());
    }
    let mut unc = vec![1.0; targets.len()];
    let mut hid = vec![false; targets.len()];
    for (ti, &idx) in targets.iter().enumerate() {
        if segment_board_block_one(eye, sites[idx], bx) {
            hid[ti] = true;
            unc[ti] = 0.0;
            continue;
        }
        let dt = dists[idx];
        let ut = uall[idx];
        let at = ang[idx];
        let area_t = PI * at * at;
        let mut cov = 0.0;
        for j in 0..n {
            if j == idx || dists[j] >= dt {
                continue;
            }
            let th = dot3(ut, uall[j]).clamp(-1.0, 1.0).acos();
            if th < at + ang[j] {
                cov += lens_area(at, ang[j], th) / area_t;
            }
        }
        unc[ti] = (1.0 - cov).clamp(0.0, 1.0);
    }
    (unc, hid)
}

// -----------------------------------------------------------------------------
// Simple 2D rasterizer for `render_eyes`

fn convex_hull_2d(pts: &[[f64; 2]]) -> Vec<[f64; 2]> {
    let mut p = pts.to_vec();
    p.sort_by(|a, b| a[0].total_cmp(&b[0]).then(a[1].total_cmp(&b[1])));
    let cross = |o: [f64; 2], a: [f64; 2], b: [f64; 2]| -> f64 {
        (a[0] - o[0]) * (b[1] - o[1]) - (a[1] - o[1]) * (b[0] - o[0])
    };
    let mut lower: Vec<[f64; 2]> = Vec::new();
    for &pt in &p {
        while lower.len() >= 2 && cross(lower[lower.len() - 2], lower[lower.len() - 1], pt) <= 0.0 {
            lower.pop();
        }
        lower.push(pt);
    }
    let mut upper: Vec<[f64; 2]> = Vec::new();
    for &pt in p.iter().rev() {
        while upper.len() >= 2 && cross(upper[upper.len() - 2], upper[upper.len() - 1], pt) <= 0.0 {
            upper.pop();
        }
        upper.push(pt);
    }
    lower.pop();
    upper.pop();
    lower.extend(upper);
    lower
}

fn fill_polygon(img: &mut RgbImage, poly: &[[f64; 2]], col: Rgb<u8>) {
    if poly.len() < 3 {
        return;
    }
    let w = img.width() as i32;
    let h = img.height() as i32;
    let ymin = poly
        .iter()
        .map(|p| p[1])
        .fold(f64::INFINITY, f64::min)
        .floor()
        .max(0.0) as i32;
    let ymax = poly
        .iter()
        .map(|p| p[1])
        .fold(f64::NEG_INFINITY, f64::max)
        .ceil()
        .min((h - 1) as f64) as i32;
    let mut xs = Vec::new();
    for y in ymin..=ymax {
        let yf = y as f64 + 0.5;
        xs.clear();
        for i in 0..poly.len() {
            let a = poly[i];
            let b = poly[(i + 1) % poly.len()];
            if (a[1] <= yf && b[1] > yf) || (b[1] <= yf && a[1] > yf) {
                let t = (yf - a[1]) / (b[1] - a[1]);
                xs.push(a[0] + t * (b[0] - a[0]));
            }
        }
        xs.sort_by(|a, b| a.total_cmp(b));
        for pair in xs.chunks_exact(2) {
            let x0 = pair[0].floor().max(0.0) as i32;
            let x1 = pair[1].ceil().min((w - 1) as f64) as i32;
            for x in x0..=x1 {
                img.put_pixel(x as u32, y as u32, col);
            }
        }
    }
}

fn fill_circle(img: &mut RgbImage, cx: f64, cy: f64, r: f64, col: Rgb<u8>) {
    let w = img.width() as i32;
    let h = img.height() as i32;
    let x0 = (cx - r).floor().max(0.0) as i32;
    let x1 = (cx + r).ceil().min((w - 1) as f64) as i32;
    let y0 = (cy - r).floor().max(0.0) as i32;
    let y1 = (cy + r).ceil().min((h - 1) as f64) as i32;
    let r2 = r * r;
    for y in y0..=y1 {
        let dy = y as f64 + 0.5 - cy;
        for x in x0..=x1 {
            let dx = x as f64 + 0.5 - cx;
            if dx * dx + dy * dy <= r2 {
                img.put_pixel(x as u32, y as u32, col);
            }
        }
    }
}

fn to_u8_rgb(r: f64, g: f64, b: f64) -> Rgb<u8> {
    Rgb([
        (r.clamp(0.0, 1.0) * 255.0).round() as u8,
        (g.clamp(0.0, 1.0) * 255.0).round() as u8,
        (b.clamp(0.0, 1.0) * 255.0).round() as u8,
    ])
}

// -----------------------------------------------------------------------------
// CSV reader for sites_file

fn read_sites_csv(path: &str) -> Vec<[f64; 3]> {
    let text = fs::read_to_string(path).unwrap_or_else(|e| {
        fail(
            &format!("sites_file: cannot read {path}: {e}"),
            Some("a levitator run's traps.csv has them"),
        )
    });
    let mut lines = text.lines();
    let header = lines.next().unwrap_or_else(|| {
        fail(
            "sites_file: empty CSV",
            Some("a levitator run's traps.csv has them"),
        )
    });
    let cols: Vec<&str> = header.split(',').map(|s| s.trim()).collect();
    let ix = cols.iter().position(|&c| c == "x_mm");
    let iy = cols.iter().position(|&c| c == "y_mm");
    let iz = cols.iter().position(|&c| c == "z_mm");
    let (ix, iy, iz) = match (ix, iy, iz) {
        (Some(a), Some(b), Some(c)) => (a, b, c),
        _ => fail(
            "sites_file: needs columns x_mm, y_mm, z_mm",
            Some("a levitator run's traps.csv has them"),
        ),
    };
    let mut sites = Vec::new();
    for line in lines {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let parts: Vec<&str> = trimmed.split(',').map(|s| s.trim()).collect();
        let x: f64 = parts
            .get(ix)
            .and_then(|s| s.parse().ok())
            .unwrap_or_else(|| fail("sites_file: invalid x_mm", None));
        let y: f64 = parts
            .get(iy)
            .and_then(|s| s.parse().ok())
            .unwrap_or_else(|| fail("sites_file: invalid y_mm", None));
        let z: f64 = parts
            .get(iz)
            .and_then(|s| s.parse().ok())
            .unwrap_or_else(|| fail("sites_file: invalid z_mm", None));
        sites.push([x, y, z]);
    }
    sites
}

// -----------------------------------------------------------------------------
// Main

struct Projector {
    name: String,
    pos: [f64; 3],
    p_w: f64,
    eff: f64,
    scan: String,
    dwell: f64,
    frame: f64,
}

fn main() {
    let req = Request::read();
    let inputs = &req.inputs;
    let _ = fs::create_dir_all("out");

    let mode = req.str("mode").unwrap_or("display");
    let mut values = Map::new();
    values.insert("mode".into(), json!(mode));

    match mode {
        "beam" => {
            let mut axis_worst = 0.0f64;
            for rw in [0.5f64, 1.0, 2.0] {
                let exact = 1.0 - (-2.0 * rw * rw).exp();
                let err = (disc_fraction(rw, 1.0, 0.0) - exact).abs() / exact;
                axis_worst = axis_worst.max(err);
            }
            values.insert("axis_worst_rel_err".into(), finite_json(axis_worst));

            let mut off_worst = 0.0f64;
            for d in [0.35, 0.7, 1.4] {
                let q = disc_fraction_quadrature(1.0, 1.0, d, 4000);
                let err = (disc_fraction(1.0, 1.0, d) - q).abs() / q;
                off_worst = off_worst.max(err);
            }
            values.insert("offaxis_worst_rel_err".into(), finite_json(off_worst));
            values.insert(
                "far_fraction".into(),
                finite_json(disc_fraction(0.5, 0.4, 3.0)),
            );
        }

        "sphere" => {
            let n_th = 600usize;
            let n_ph = 1200usize;
            let dth = PI / n_th as f64;
            let dph = 2.0 * PI / n_ph as f64;
            let sin_th: Vec<f64> = (0..n_th)
                .map(|i| ((i as f64 + 0.5) * dth).sin())
                .collect();
            let cos_ph: Vec<f64> = (0..n_ph)
                .map(|j| ((j as f64 + 0.5) * dph).cos())
                .collect();
            let sin_ph: Vec<f64> = (0..n_ph)
                .map(|j| ((j as f64 + 0.5) * dph).sin())
                .collect();

            let headon = phase_shape(0.0, 0.0) * PI;
            let mut worst = 0.0f64;
            for adeg in [0.0f64, 45.0, 90.0, 135.0, 180.0] {
                let a = adeg.to_radians();
                let vx = a.cos();
                let vy = a.sin();
                let mut num_i = 0.0;
                for i in 0..n_th {
                    let st = sin_th[i];
                    let da = st * dth * dph;
                    let mut row = 0.0;
                    for j in 0..n_ph {
                        let nx = st * cos_ph[j];
                        let ny = st * sin_ph[j];
                        let cin = nx.max(0.0);
                        if cin > 0.0 {
                            let cv = (nx * vx + ny * vy).max(0.0);
                            if cv > 0.0 {
                                row += (cin / PI) * cv;
                            }
                        }
                    }
                    num_i += row * da;
                }
                let cf = phase_shape(a, 0.0) * PI;
                worst = worst.max((num_i - cf).abs() / headon);
            }
            values.insert("intensity_worst_err_rel_headon".into(), finite_json(worst));

            let m = 200_000usize;
            let dal = PI / m as f64;
            for (q, key) in [
                (0.0, "flux_lambert"),
                (0.5, "flux_mix"),
                (1.0, "flux_isotropic"),
            ] {
                let mut acc = 0.0;
                for i in 0..m {
                    let al = (i as f64 + 0.5) * dal;
                    acc += phase_shape(al, q) * 2.0 * PI * al.sin();
                }
                values.insert(key.into(), finite_json(acc * dal));
            }
        }

        "poisson" => {
            let seed = num(inputs, "seed", Some(7.0), false, true, None, None) as u64;
            let mut rng = Rng::new(seed);
            let r = 0.5;
            let lbox = 200.0;
            let mfp = num(inputs, "mfp_mm", Some(60.0), true, false, None, None);
            let nden = 1.0 / (mfp * PI * r * r);
            let ns = rng.poisson(nden * lbox * lbox * lbox);
            let half = 0.5 * lbox;
            let mut spheres = Vec::with_capacity(ns);
            for _ in 0..ns {
                spheres.push([
                    rng.uniform(-half, half),
                    rng.uniform(-half, half),
                    rng.uniform(-half, half),
                ]);
            }
            let lines = num(inputs, "lines", Some(4000.0), true, false, None, None) as usize;
            let r2 = r * r;
            let mut clear = 0usize;
            for _ in 0..lines {
                let a = [
                    rng.uniform(-40.0, 40.0),
                    rng.uniform(-40.0, 40.0),
                    rng.uniform(-40.0, 40.0),
                ];
                let u0 = [rng.normal(), rng.normal(), rng.normal()];
                let un = norm3(u0);
                let u = [u0[0] / un, u0[1] / un, u0[2] / un];
                let mut hit = false;
                for &s in &spheres {
                    let rel = sub3(s, a);
                    let t = dot3(rel, u);
                    if t > 0.0 && t < mfp {
                        let d2 = dot3(rel, rel) - t * t;
                        if d2 < r2 {
                            hit = true;
                            break;
                        }
                    }
                }
                if !hit {
                    clear += 1;
                }
            }
            let w = r / 200.0;
            values.insert(
                "clear_fraction".into(),
                finite_json(clear as f64 / lines as f64),
            );
            values.insert("beer_lambert".into(), finite_json((-1.0f64).exp()));
            values.insert("spheres".into(), json!(ns));
            values.insert(
                "thin_beam_on_sphere".into(),
                finite_json(disc_fraction(r, w, 0.4 * r)),
            );
            values.insert(
                "thin_beam_off_sphere".into(),
                finite_json(disc_fraction(r, w, 1.1 * r)),
            );
        }

        "walls" => {
            values.insert(
                "fresnel_R_acrylic".into(),
                finite_json(fresnel_normal(1.49)),
            );
            let (rho, e, t) = (0.9, 300.0, 0.3);
            values.insert("unlit_luminance".into(), finite_json(rho * e * t / PI * t));
            values.insert(
                "unlit_luminance_closed".into(),
                finite_json(rho * e * t * t / PI),
            );
            values.insert(
                "heat_rise_K".into(),
                finite_json(heat_rise(1e-3, 0.5e-3, 0.0262, 2.0)),
            );
            values.insert(
                "heat_rise_closed_K".into(),
                finite_json(1e-3 / (4.0 * PI * 0.0262 * 0.5e-3)),
            );
            values.insert("lens_equal".into(), finite_json(lens_area(1.0, 1.0, 1.0)));
            values.insert(
                "lens_equal_closed".into(),
                finite_json(2.0 * PI / 3.0 - 3.0f64.sqrt() / 2.0),
            );
        }

        "display" | "pair" => {
            let sph = sub_obj(inputs, "sphere");
            let r = num(sph, "radius_mm", Some(0.5), true, false, None, None);
            let rho = num(sph, "albedo", Some(0.95), false, true, Some(0.0), Some(1.0));
            let q_iso = num(
                sph,
                "isotropic_fraction",
                Some(0.0),
                false,
                true,
                Some(0.0),
                Some(1.0),
            );
            let a_abs = num(
                sph,
                "absorbed_fraction",
                Some(0.05),
                false,
                true,
                Some(0.0),
                Some(1.0),
            );
            let dens = num(sph, "density_kg_m3", Some(25.0), true, false, None, None);
            let grip_g = num(sph, "grip_g", Some(1.0), true, false, None, None);

            let beam = sub_obj(inputs, "beam");
            let w = num(beam, "waist_mm", Some(0.4), true, false, None, None);
            let delta = num(beam, "pointing_error_mm", Some(0.0), true, true, None, None);
            let reach_min = num(
                beam,
                "reach_min",
                Some(0.5),
                false,
                true,
                Some(0.0),
                Some(1.0),
            );
            let per_sphere =
                num(beam, "per_sphere", Some(3.0), true, false, None, None) as usize;
            let exit_limit = match beam.get("exit_limit_mW") {
                Some(Value::Null) | None => None,
                Some(_) => Some(num(beam, "exit_limit_mW", None, true, true, None, None)),
            };

            let bx_in = sub_obj(inputs, "box");
            let bx = BoxGeom {
                board_z: num(bx_in, "board_z_mm", Some(30.0), true, false, None, None),
                board_hx: num(bx_in, "board_hx_mm", Some(84.0), true, false, None, None),
                board_hy: num(bx_in, "board_hy_mm", Some(126.0), true, false, None, None),
                wall_x: num(bx_in, "wall_x_mm", Some(84.0), true, false, None, None),
                wall_y: num(bx_in, "wall_y_mm", Some(126.0), true, false, None, None),
            };
            let t_wall = num(
                bx_in,
                "wall_transmittance",
                Some(0.3),
                false,
                true,
                Some(0.0),
                Some(1.0),
            );
            let n_wall = num(bx_in, "wall_index", Some(1.49), true, false, None, None);
            let f_port = num(
                bx_in,
                "port_fraction",
                Some(0.0),
                false,
                true,
                Some(0.0),
                Some(1.0),
            );
            let rho_board = num(
                bx_in,
                "board_reflectance",
                Some(0.3),
                false,
                true,
                Some(0.0),
                Some(1.0),
            );

            let room = sub_obj(inputs, "room");
            let e_amb = num(room, "illuminance_lx", Some(300.0), true, true, None, None);
            let rho_room = num(
                room,
                "reflectance",
                Some(0.5),
                false,
                true,
                Some(0.0),
                Some(1.0),
            );
            let k_air = num(
                inputs,
                "air_conductivity_W_mK",
                Some(0.0262),
                true,
                false,
                None,
                None,
            );
            let nu = num(inputs, "nusselt", Some(2.0), true, false, None, None);

            let sites: Vec<[f64; 3]> = if let Some(sf) = inputs
                .get("sites_file")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
            {
                read_sites_csv(sf)
            } else if let Some(arr) = inputs.get("sites").and_then(Value::as_array) {
                arr.iter()
                    .map(|v| {
                        vec3_from_value(v)
                            .unwrap_or_else(|| fail("sites must be a list of [x, y, z] in mm", None))
                    })
                    .collect()
            } else {
                fail(
                    "give sites (a list of [x, y, z] in mm) or sites_file (a CSV with x_mm, y_mm, z_mm)",
                    None,
                )
            };
            if sites.is_empty() {
                fail("sites must be a list of [x, y, z] in mm", None);
            }
            let n = sites.len();
            for s in &sites {
                if s[2].abs() + r > bx.board_z
                    || s[0].abs() + r > bx.wall_x
                    || s[1].abs() + r > bx.wall_y
                {
                    fail(
                        "a site lies outside the box (boards at +-board_z_mm, walls at +-wall_x_mm, +-wall_y_mm)",
                        None,
                    );
                }
            }

            let projs_in = inputs
                .get("projectors")
                .and_then(Value::as_array)
                .filter(|a| !a.is_empty())
                .unwrap_or_else(|| {
                    fail(
                        "give projectors: a list of {name, position_mm: [x, y, z], power_mW, scan: vector|raster, ...}",
                        None,
                    )
                });
            let mut pj = Vec::with_capacity(projs_in.len());
            for (k, pv) in projs_in.iter().enumerate() {
                let p = pv
                    .as_object()
                    .unwrap_or_else(|| fail(&format!("projector {k}: must be an object"), None));
                let pos = p
                    .get("position_mm")
                    .and_then(vec3_from_value)
                    .unwrap_or_else(|| {
                        fail(&format!("projector {k}: position_mm must be [x, y, z]"), None)
                    });
                if pos[0].abs() < bx.wall_x && pos[1].abs() < bx.wall_y && pos[2].abs() < bx.board_z
                {
                    fail(
                        &format!("projector {k}: it is inside the box; put it outside a wall"),
                        None,
                    );
                }
                let scan = p
                    .get("scan")
                    .and_then(Value::as_str)
                    .unwrap_or("vector")
                    .to_string();
                if scan != "vector" && scan != "raster" {
                    fail(
                        &format!("projector {k}: scan must be vector or raster"),
                        None,
                    );
                }
                let name = p
                    .get("name")
                    .and_then(Value::as_str)
                    .map(String::from)
                    .unwrap_or_else(|| format!("P{}", k + 1));
                pj.push(Projector {
                    name,
                    pos,
                    p_w: num(p, "power_mW", Some(20.0), true, true, None, None) * 1e-3,
                    eff: num(p, "efficacy_lm_W", Some(250.0), true, true, None, None),
                    scan,
                    dwell: num(
                        p,
                        "dwell_efficiency",
                        Some(0.8),
                        false,
                        true,
                        Some(0.0),
                        Some(1.0),
                    ),
                    frame: num(
                        p,
                        "frame_area_mm2",
                        Some(12000.0),
                        true,
                        false,
                        None,
                        None,
                    ),
                });
            }
            let np = pj.len();

            let mut lit_set = BTreeSet::new();
            if let Some(arr) = inputs.get("lit").and_then(Value::as_array) {
                for v in arr {
                    let idx = v
                        .as_i64()
                        .unwrap_or_else(|| fail("lit indices must be integers", None));
                    if idx < 0 || idx as usize >= n {
                        fail(&format!("lit: site indices run from 0 to {}", n - 1), None);
                    }
                    lit_set.insert(idx as usize);
                }
            }
            let lit: Vec<usize> = lit_set.into_iter().collect();
            let colors = sub_obj(inputs, "colors");
            let eyes_in = inputs
                .get("eyes")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();

            // Every projector to every site
            let mut reach = vec![vec![0.0; n]; np];
            let mut esc = vec![vec![0.0; n]; np];
            let mut exit_peak_mw = vec![vec![0.0; n]; np];
            let mut okx = vec![vec![false; n]; np];
            for j in 0..np {
                let (r_, e_, _) = projector_paths(pj[j].pos, &sites, r, w, delta, &bx);
                for i in 0..n {
                    reach[j][i] = r_[i];
                    esc[j][i] = e_[i];
                    exit_peak_mw[j][i] = pj[j].p_w * 1e3 * e_[i] * t_wall;
                    let ok = r_[i] >= reach_min;
                    okx[j][i] = match exit_limit {
                        None => ok,
                        Some(lim) => ok && exit_peak_mw[j][i] <= lim,
                    };
                }
            }

            let mut best = vec![0.0f64; n];
            let mut bestx = vec![0.0f64; n];
            let mut okx_count = vec![0usize; n];
            for i in 0..n {
                for j in 0..np {
                    best[i] = best[i].max(reach[j][i]);
                    if okx[j][i] {
                        bestx[i] = bestx[i].max(reach[j][i]);
                        okx_count[i] += 1;
                    }
                }
            }

            values.insert("sites_n".into(), json!(n));
            values.insert("projectors_n".into(), json!(np));
            values.insert(
                "reach_fraction".into(),
                finite_json(bestx.iter().filter(|&&v| v >= reach_min).count() as f64 / n as f64),
            );
            values.insert(
                "reach_fraction_any_exit".into(),
                finite_json(best.iter().filter(|&&v| v >= reach_min).count() as f64 / n as f64),
            );
            values.insert(
                "reach_worst".into(),
                finite_json(bestx.iter().copied().fold(f64::INFINITY, f64::min)),
            );
            values.insert("reach_median".into(), finite_json(median(&bestx)));
            values.insert(
                "two_projector_fraction".into(),
                finite_json(okx_count.iter().filter(|&&c| c >= 2).count() as f64 / n as f64),
            );
            let fr = fresnel_normal(n_wall);
            values.insert("fresnel_R".into(), finite_json(fr));
            values.insert("ghost_ratio".into(), finite_json(fr));

            // Directions from projector to site
            let mut dirs = vec![vec![[0.0; 3]; n]; np];
            for j in 0..np {
                for i in 0..n {
                    let v = sub3(sites[i], pj[j].pos);
                    let l = norm3(v);
                    dirs[j][i] = [v[0] / l, v[1] / l, v[2] / l];
                }
            }

            // Greedy projector assignment for lit sites
            let mut assign: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
            let mut load = vec![0usize; np];
            for &i in &lit {
                let cand: Vec<usize> = (0..np).filter(|&j| okx[j][i]).collect();
                let mut chosen: Vec<usize> = Vec::new();
                if !cand.is_empty() {
                    let first = *cand
                        .iter()
                        .max_by(|&&a, &&b| reach[a][i].total_cmp(&reach[b][i]))
                        .unwrap();
                    chosen.push(first);
                    while chosen.len() < per_sphere {
                        let rest: Vec<usize> =
                            cand.iter().copied().filter(|j| !chosen.contains(j)).collect();
                        if rest.is_empty() {
                            break;
                        }
                        let nxt = *rest
                            .iter()
                            .max_by(|&&a, &&b| {
                                let sa = chosen
                                    .iter()
                                    .map(|&c| dot3(dirs[a][i], dirs[c][i]).clamp(-1.0, 1.0).acos())
                                    .fold(f64::INFINITY, f64::min);
                                let sb = chosen
                                    .iter()
                                    .map(|&c| dot3(dirs[b][i], dirs[c][i]).clamp(-1.0, 1.0).acos())
                                    .fold(f64::INFINITY, f64::min);
                                sa.total_cmp(&sb)
                            })
                            .unwrap();
                        chosen.push(nxt);
                    }
                }
                for &j in &chosen {
                    load[j] += 1;
                }
                assign.insert(i, chosen);
            }

            let mut p_avg = vec![vec![0.0; n]; np];
            let mut p_peak = vec![vec![0.0; n]; np];
            for (&i, ch) in &assign {
                for &j in ch {
                    if pj[j].scan == "vector" {
                        p_avg[j][i] = pj[j].p_w * pj[j].dwell / load[j] as f64;
                        p_peak[j][i] = pj[j].p_w;
                    } else {
                        let pv = pj[j].p_w * (PI * w * w / 2.0) / pj[j].frame;
                        p_avg[j][i] = pv;
                        p_peak[j][i] = pv;
                    }
                }
            }

            let mut on_w = vec![0.0; n];
            let mut flux = vec![0.0; n];
            for j in 0..np {
                for i in 0..n {
                    let pw = p_avg[j][i] * reach[j][i];
                    on_w[i] += pw;
                    flux[i] += pw * pj[j].eff;
                }
            }

            // Crosstalk
            let mut stray_lm = vec![0.0; n];
            for (&i, ch) in &assign {
                for &j in ch {
                    if p_avg[j][i] <= 0.0 {
                        continue;
                    }
                    for (k, pw) in pair_crosstalk(
                        pj[j].pos,
                        i,
                        &sites,
                        r,
                        w,
                        delta,
                        p_avg[j][i] * pj[j].eff,
                    ) {
                        stray_lm[k] += pw;
                    }
                }
            }
            let mut lit_mask = vec![false; n];
            for &i in &lit {
                lit_mask[i] = true;
            }
            if !lit.is_empty() {
                for i in 0..n {
                    let si = sites[i];
                    let mut add = 0.0;
                    for &l_idx in &lit {
                        let d = sub3(si, sites[l_idx]);
                        let d2 = dot3(d, d);
                        if d2 >= 1e-12 {
                            add += rho * flux[l_idx] * r * r / (4.0 * d2);
                        }
                    }
                    stray_lm[i] += add;
                }
            }

            let r_m = r * 1e-3;
            let disc_m2 = PI * r_m * r_m;
            let ps0 = phase_shape(0.0, q_iso);
            let i0: Vec<f64> = flux.iter().map(|&fl| rho * fl * ps0).collect();
            let l0: Vec<f64> = i0.iter().map(|&iv| iv / disc_m2).collect();
            let stray_l: Vec<f64> = stray_lm.iter().map(|&sl| rho * sl * ps0 / disc_m2).collect();

            let lit_l0: Vec<f64> = lit.iter().map(|&i| l0[i]).collect();
            let med_l0 = median(&lit_l0);
            let unreached = lit.iter().filter(|&&i| assign[&i].is_empty()).count();
            let max_stray_unlit = (0..n)
                .filter(|&i| !lit_mask[i])
                .map(|i| stray_l[i])
                .fold(0.0f64, f64::max);
            let has_unlit = lit.len() < n;
            let crosstalk_ratio = if !lit.is_empty() && has_unlit && med_l0 > 0.0 {
                max_stray_unlit / med_l0
            } else {
                0.0
            };

            let mut max_exit = 0.0f64;
            let mut exit_over = 0usize;
            let eff_lim = exit_limit.unwrap_or(1.0);
            for j in 0..np {
                for i in 0..n {
                    if p_peak[j][i] > 0.0 {
                        max_exit = max_exit.max(exit_peak_mw[j][i]);
                        if exit_peak_mw[j][i] > eff_lim {
                            exit_over += 1;
                        }
                    }
                }
            }

            let max_on_w = on_w.iter().copied().fold(0.0f64, f64::max);
            let max_dt = if !lit.is_empty() {
                heat_rise(a_abs * max_on_w, r_m, k_air, nu)
            } else {
                0.0
            };
            let mass = dens * (4.0 / 3.0) * PI * r_m.powi(3);
            let light_force_over_grip = if !lit.is_empty() {
                2.0 * max_on_w / C_LIGHT / (grip_g * mass * G0)
            } else {
                0.0
            };

            values.insert("lit_n".into(), json!(lit.len()));
            values.insert("unreached_lit_n".into(), json!(unreached));
            values.insert("median_lit_luminance_headon".into(), finite_json(med_l0));
            values.insert("crosstalk_ratio".into(), finite_json(crosstalk_ratio));
            values.insert("max_exit_mW_peak".into(), finite_json(max_exit));
            values.insert("exit_beams_over_limit".into(), json!(exit_over));
            values.insert("max_dT_K".into(), finite_json(max_dt));
            values.insert(
                "light_force_over_grip".into(),
                finite_json(light_force_over_grip),
            );
            values.insert(
                "max_sphere_power_mW".into(),
                finite_json(if !lit.is_empty() { max_on_w * 1e3 } else { 0.0 }),
            );

            let mut pj_map = Map::new();
            for j in 0..np {
                let mut sum_on = 0.0;
                let mut cnt_on = 0usize;
                let mut j_max_exit = 0.0f64;
                let mut j_ok_cnt = 0usize;
                for i in 0..n {
                    if p_avg[j][i] > 0.0 {
                        sum_on += p_avg[j][i] * reach[j][i];
                        cnt_on += 1;
                    }
                    if p_peak[j][i] > 0.0 {
                        j_max_exit = j_max_exit.max(exit_peak_mw[j][i]);
                    }
                    if okx[j][i] {
                        j_ok_cnt += 1;
                    }
                }
                let mean_on_mw = if cnt_on > 0 {
                    sum_on / cnt_on as f64 * 1e3
                } else {
                    0.0
                };
                pj_map.insert(
                    pj[j].name.clone(),
                    json!({
                        "spheres": load[j],
                        "power_mW": pj[j].p_w * 1e3,
                        "scan": pj[j].scan,
                        "mean_on_sphere_mW": finite_json(mean_on_mw),
                        "max_exit_mW_peak": finite_json(j_max_exit),
                        "reach_fraction": finite_json(j_ok_cnt as f64 / n as f64),
                    }),
                );
            }
            values.insert("projectors".into(), Value::Object(pj_map));

            // Room light
            let e_in = e_amb * (t_wall * (1.0 - f_port) + f_port);
            let l_room = rho_room * e_amb / PI;
            let l_unlit = rho * e_in / PI * t_wall;
            let l_through = l_room * t_wall * t_wall;
            let l_board = rho_board * e_in / PI * t_wall;
            let l_veil = l_room * fr * (1.0 + t_wall * t_wall);
            let background = l_unlit.max(l_through).max(l_board) + l_veil;
            values.insert(
                "room".into(),
                json!({
                    "inside_lx": finite_json(e_in),
                    "unlit_sphere": finite_json(l_unlit),
                    "room_through_box": finite_json(l_through),
                    "board": finite_json(l_board),
                    "wall_reflection": finite_json(l_veil),
                    "background": finite_json(background),
                }),
            );

            // Eyes
            let seen_min = num(inputs, "seen_min", Some(0.5), false, true, None, None);
            let phase_min = num(inputs, "phase_min", Some(0.25), false, true, None, None);
            let mut eye_rows = Map::new();
            let mut eye_order: Vec<(String, Map<String, Value>)> = Vec::new();
            let mut groups: BTreeMap<String, (f64, f64, Option<String>, Option<String>)> =
                BTreeMap::new();
            let mut seen_store: BTreeMap<String, ([f64; 3], Vec<f64>, Vec<f64>)> = BTreeMap::new();

            if !lit.is_empty() {
                for ev in &eyes_in {
                    let e_obj = match ev.as_object() {
                        Some(o) => o,
                        None => continue,
                    };
                    let name = e_obj
                        .get("name")
                        .and_then(Value::as_str)
                        .unwrap_or("eye")
                        .to_string();
                    let eye_pos = e_obj
                        .get("position_mm")
                        .and_then(vec3_from_value)
                        .unwrap_or_else(|| fail("eye position_mm must be [x, y, z]", None));
                    let grp = e_obj
                        .get("group")
                        .and_then(Value::as_str)
                        .unwrap_or("eyes")
                        .to_string();
                    let (unc, hid) = eye_cover(eye_pos, &lit, &sites, r, &bx);
                    let mut i_eye = vec![0.0; lit.len()];
                    for (li, &idx) in lit.iter().enumerate() {
                        let v_raw = sub3(eye_pos, sites[idx]);
                        let vn = norm3(v_raw);
                        let v = [v_raw[0] / vn, v_raw[1] / vn, v_raw[2] / vn];
                        let mut acc = 0.0;
                        for j in 0..np {
                            let fl = p_avg[j][idx] * reach[j][idx] * pj[j].eff;
                            if fl <= 0.0 {
                                continue;
                            }
                            let back = [-dirs[j][idx][0], -dirs[j][idx][1], -dirs[j][idx][2]];
                            let alpha = dot3(back, v).clamp(-1.0, 1.0).acos();
                            acc += rho * fl * phase_shape(alpha, q_iso);
                        }
                        i_eye[li] = acc;
                    }
                    let mut good_cnt = 0usize;
                    let mut vis_cnt = 0usize;
                    let mut phase_ok_cnt = 0usize;
                    let mut hid_board_cnt = 0usize;
                    let mut hid_sph_cnt = 0usize;
                    let mut lseen = Vec::with_capacity(lit.len());
                    let mut vis_lseen = Vec::new();
                    for (li, &idx) in lit.iter().enumerate() {
                        let prat = if i0[idx] > 0.0 {
                            i_eye[li] / i0[idx]
                        } else {
                            0.0
                        };
                        let vis = unc[li] >= seen_min;
                        let pok = prat >= phase_min;
                        if vis && pok {
                            good_cnt += 1;
                        }
                        if vis {
                            vis_cnt += 1;
                        }
                        if pok {
                            phase_ok_cnt += 1;
                        }
                        if hid[li] {
                            hid_board_cnt += 1;
                        } else if unc[li] == 0.0 {
                            hid_sph_cnt += 1;
                        }
                        let ls = (i_eye[li] / disc_m2 + rho * e_in / PI) * t_wall + l_veil;
                        lseen.push(ls);
                        if vis {
                            vis_lseen.push(ls);
                        }
                    }
                    let nl = lit.len() as f64;
                    let seen_frac = good_cnt as f64 / nl;
                    let med_seen = median(&vis_lseen);
                    let contrast = if background > 0.0 {
                        Some(med_seen / background)
                    } else {
                        None
                    };

                    let mut row = Map::new();
                    row.insert("group".into(), json!(grp));
                    row.insert("seen_fraction".into(), finite_json(seen_frac));
                    row.insert("uncovered_fraction".into(), finite_json(vis_cnt as f64 / nl));
                    row.insert(
                        "phase_ok_fraction".into(),
                        finite_json(phase_ok_cnt as f64 / nl),
                    );
                    row.insert(
                        "hidden_by_board".into(),
                        finite_json(hid_board_cnt as f64 / nl),
                    );
                    row.insert(
                        "hidden_by_spheres".into(),
                        finite_json(hid_sph_cnt as f64 / nl),
                    );
                    row.insert("median_lit_seen".into(), finite_json(med_seen));
                    row.insert(
                        "contrast".into(),
                        contrast.map(finite_json).unwrap_or(Value::Null),
                    );
                    row.insert("x_mm".into(), finite_json(eye_pos[0]));
                    row.insert("y_mm".into(), finite_json(eye_pos[1]));
                    row.insert("z_mm".into(), finite_json(eye_pos[2]));

                    let g = groups
                        .entry(grp)
                        .or_insert((1.0, f64::INFINITY, None, None));
                    if seen_frac < g.0 || g.2.is_none() {
                        g.0 = seen_frac;
                        g.2 = Some(name.clone());
                    }
                    if let Some(ct) = contrast {
                        if ct < g.1 {
                            g.1 = ct;
                            g.3 = Some(name.clone());
                        }
                    }

                    eye_order.push((name.clone(), row.clone()));
                    eye_rows.insert(name.clone(), Value::Object(row));
                    seen_store.insert(name, (eye_pos, unc, lseen));
                }
            }

            let mut groups_map = Map::new();
            let mut worst_seen = f64::INFINITY;
            let mut worst_contrast = f64::INFINITY;
            for (gname, (ws, wc, wse, wce)) in &groups {
                worst_seen = worst_seen.min(*ws);
                worst_contrast = worst_contrast.min(*wc);
                groups_map.insert(
                    gname.clone(),
                    json!({
                        "worst_seen_fraction": finite_json(*ws),
                        "worst_contrast": finite_json(*wc),
                        "worst_seen_eye": wse,
                        "worst_contrast_eye": wce,
                    }),
                );
            }
            values.insert("eyes".into(), Value::Object(eye_rows.clone()));
            values.insert("groups".into(), Value::Object(groups_map));
            if !groups.is_empty() {
                values.insert("worst_seen_fraction".into(), finite_json(worst_seen));
                values.insert("worst_contrast".into(), finite_json(worst_contrast));
            }

            // Write out/spheres.csv
            if let Ok(mut fh) = fs::File::create(out("spheres.csv")) {
                let _ = writeln!(
                    fh,
                    "site,x_mm,y_mm,z_mm,best_reach,projectors_reaching,lit,served_by,on_sphere_mW,flux_lm,headon_luminance,stray_luminance,dT_K"
                );
                for i in 0..n {
                    let served: String = assign
                        .get(&i)
                        .map(|v| {
                            v.iter()
                                .map(|&j| pj[j].name.as_str())
                                .collect::<Vec<_>>()
                                .join(" ")
                        })
                        .unwrap_or_default();
                    let dt_i = heat_rise(a_abs * on_w[i], r_m, k_air, nu);
                    let _ = writeln!(
                        fh,
                        "{},{},{},{},{:.6},{},{},{},{},{},{},{},{}",
                        i,
                        sites[i][0],
                        sites[i][1],
                        sites[i][2],
                        bestx[i],
                        okx_count[i],
                        if lit_mask[i] { 1 } else { 0 },
                        served,
                        on_w[i] * 1e3,
                        flux[i],
                        l0[i],
                        stray_l[i],
                        dt_i
                    );
                }
            }

            // Write out/eyes.csv
            if let Ok(mut fh) = fs::File::create(out("eyes.csv")) {
                let cols = [
                    "group",
                    "seen_fraction",
                    "uncovered_fraction",
                    "phase_ok_fraction",
                    "hidden_by_board",
                    "hidden_by_spheres",
                    "median_lit_seen",
                    "contrast",
                    "x_mm",
                    "y_mm",
                    "z_mm",
                ];
                let _ = writeln!(fh, "eye,{}", cols.join(","));
                for (name, row) in &eye_order {
                    let vals: Vec<String> = cols
                        .iter()
                        .map(|&c| match row.get(c) {
                            Some(Value::String(s)) => s.clone(),
                            Some(Value::Number(n)) => n.to_string(),
                            _ => String::new(),
                        })
                        .collect();
                    let _ = writeln!(fh, "{},{}", name, vals.join(","));
                }
            }

            // Render eye PNGs if requested
            if let Some(render_arr) = inputs.get("render_eyes").and_then(Value::as_array) {
                if !render_arr.is_empty() && !seen_store.is_empty() {
                    let wpx = 1600u32;
                    let hpx = 900u32;
                    let fov = num(inputs, "fov_deg", Some(34.0), true, false, None, None)
                        .to_radians();
                    let f_px = (wpx as f64 / 2.0) / (fov / 2.0).tan();
                    let tone = |l: f64, lw: f64| -> f64 { (l / lw).clamp(0.0, 1.0).powf(1.0 / 2.2) };
                    let mut lit_pos = BTreeMap::new();
                    for (a, &i) in lit.iter().enumerate() {
                        lit_pos.insert(i, a);
                    }
                    let default_rgb = colors
                        .get("default")
                        .and_then(vec3_from_value)
                        .unwrap_or([1.0, 1.0, 1.0]);

                    for rv in render_arr {
                        let name = match rv.as_str() {
                            Some(s) => s,
                            None => continue,
                        };
                        let Some((eye_pos, unc, lseen)) = seen_store.get(name) else {
                            continue;
                        };
                        let en = norm3(*eye_pos);
                        let fwd = [-eye_pos[0] / en, -eye_pos[1] / en, -eye_pos[2] / en];
                        let r0 = cross3(fwd, [0.0, 0.0, 1.0]);
                        let rn = norm3(r0).max(1e-12);
                        let right = [r0[0] / rn, r0[1] / rn, r0[2] / rn];
                        let up = cross3(right, fwd);
                        let proj = |pt: [f64; 3]| -> ([f64; 2], f64) {
                            let d = sub3(pt, *eye_pos);
                            let zc = dot3(d, fwd);
                            (
                                [
                                    wpx as f64 / 2.0 + f_px * dot3(d, right) / zc,
                                    hpx as f64 / 2.0 - f_px * dot3(d, up) / zc,
                                ],
                                zc,
                            )
                        };
                        let vis_l: Vec<f64> = lseen
                            .iter()
                            .zip(unc.iter())
                            .filter(|&(_, &u)| u >= seen_min)
                            .map(|(&l, _)| l)
                            .collect();
                        let med_vis = if vis_l.is_empty() {
                            background * 5.0
                        } else {
                            median(&vis_l)
                        };
                        let lw = 1.25 * med_vis.max(background * 2.0);

                        let g_room = tone(l_room, lw);
                        let mut img =
                            RgbImage::from_pixel(wpx, hpx, to_u8_rgb(g_room, g_room, g_room));

                        let mut corners2 = Vec::with_capacity(8);
                        for sx in [-1.0, 1.0] {
                            for sy in [-1.0, 1.0] {
                                for sz in [-1.0, 1.0] {
                                    corners2.push(
                                        proj([sx * bx.wall_x, sy * bx.wall_y, sz * bx.board_z]).0,
                                    );
                                }
                            }
                        }
                        let hull = convex_hull_2d(&corners2);
                        let g_box = tone(l_through + l_veil, lw);
                        fill_polygon(&mut img, &hull, to_u8_rgb(g_box, g_box, g_box));

                        let draw_board = |img: &mut RgbImage, zb: f64| {
                            let poly = [
                                proj([-bx.board_hx, -bx.board_hy, zb]).0,
                                proj([bx.board_hx, -bx.board_hy, zb]).0,
                                proj([bx.board_hx, bx.board_hy, zb]).0,
                                proj([-bx.board_hx, bx.board_hy, zb]).0,
                            ];
                            let gb = tone(l_board + l_veil, lw);
                            fill_polygon(img, &poly, to_u8_rgb(gb * 0.9, gb * 0.92, gb));
                        };

                        draw_board(&mut img, -bx.board_z);
                        if eye_pos[2] <= bx.board_z {
                            draw_board(&mut img, bx.board_z);
                        }

                        let mut order: Vec<(usize, [f64; 2], f64)> = sites
                            .iter()
                            .enumerate()
                            .map(|(i, &s)| {
                                let (p2, zc) = proj(s);
                                (i, p2, zc)
                            })
                            .collect();
                        order.sort_by(|a, b| b.2.total_cmp(&a.2));
                        let g_unlit = tone(l_unlit + l_veil, lw);
                        let unlit_col = to_u8_rgb(g_unlit, g_unlit, g_unlit);
                        for (i, p2, zc) in order {
                            if zc <= 0.0 {
                                continue;
                            }
                            let rpx = (f_px * r / zc).max(0.8);
                            let col = if let Some(&a) = lit_pos.get(&i) {
                                let rgb = colors
                                    .get(&i.to_string())
                                    .and_then(vec3_from_value)
                                    .unwrap_or(default_rgb);
                                let gv = tone(lseen[a], lw);
                                to_u8_rgb(
                                    rgb[0] * gv + (1.0 - rgb[0]) * gv * 0.15,
                                    rgb[1] * gv + (1.0 - rgb[1]) * gv * 0.15,
                                    rgb[2] * gv + (1.0 - rgb[2]) * gv * 0.15,
                                )
                            } else {
                                unlit_col
                            };
                            fill_circle(&mut img, p2[0], p2[1], rpx, col);
                        }

                        if eye_pos[2] > bx.board_z {
                            draw_board(&mut img, bx.board_z);
                        }
                        let _ = img.save(out(&format!("view_{name}.png")));
                    }
                }
            }

            // 3D scene out/scene.glb
            let to_view = |p: [f64; 3]| -> [f32; 3] { [p[0] as f32, p[2] as f32, -p[1] as f32] };
            let mut sc = Scene::new(&format!("optics, {n} spheres, {} lit", lit.len()), "1");

            let mut m_boards = Mesh::new("boards");
            m_boards.finish = Some(Finish {
                metallic: 0.5,
                roughness: 0.5,
            });
            for zb in [bx.board_z + 1.0, -bx.board_z - 1.0] {
                let c = to_view([0.0, 0.0, zb]);
                let lo = [
                    c[0] - bx.board_hx as f32,
                    c[1] - 1.0,
                    c[2] - bx.board_hy as f32,
                ];
                let hi = [
                    c[0] + bx.board_hx as f32,
                    c[1] + 1.0,
                    c[2] + bx.board_hy as f32,
                ];
                cuboid(&mut m_boards, lo, hi, [40, 44, 52]);
            }
            sc.meshes.push(m_boards);

            let default_rgb = colors
                .get("default")
                .and_then(vec3_from_value)
                .unwrap_or([1.0, 1.0, 1.0]);
            let mut m_unlit = Mesh::new("unlit spheres");
            m_unlit.finish = Some(Finish {
                metallic: 0.0,
                roughness: 0.6,
            });
            let mut m_lit = Mesh::new("lit spheres");
            for i in 0..n {
                if lit_mask[i] {
                    let rgb = colors
                        .get(&i.to_string())
                        .and_then(vec3_from_value)
                        .unwrap_or(default_rgb);
                    let col = [
                        (255.0 * rgb[0]).clamp(0.0, 255.0) as u8,
                        (255.0 * rgb[1]).clamp(0.0, 255.0) as u8,
                        (255.0 * rgb[2]).clamp(0.0, 255.0) as u8,
                    ];
                    sphere(&mut m_lit, to_view(sites[i]), (r * 1.6) as f32, col, 6, 8);
                } else {
                    sphere(&mut m_unlit, to_view(sites[i]), r as f32, [70, 72, 78], 4, 6);
                }
            }
            if !m_unlit.positions.is_empty() {
                sc.meshes.push(m_unlit);
            }
            if !m_lit.positions.is_empty() {
                sc.meshes.push(m_lit);
            }

            let mut m_proj = Mesh::new("projectors");
            m_proj.finish = Some(Finish {
                metallic: 0.3,
                roughness: 0.4,
            });
            for p in &pj {
                sphere(&mut m_proj, to_view(p.pos), 4.0, [230, 200, 60], 6, 8);
            }
            sc.meshes.push(m_proj);

            let mut beam_pos = Vec::new();
            for (cnt, (&i, ch)) in assign.iter().enumerate() {
                if cnt > 300 {
                    break;
                }
                for &j in ch {
                    beam_pos.push(to_view(pj[j].pos));
                    beam_pos.push(to_view(sites[i]));
                }
            }
            if !beam_pos.is_empty() {
                sc.lines.push(Lines {
                    name: "beams".into(),
                    positions: beam_pos,
                    color: [255, 120, 60],
                });
            }

            let mut edges = Vec::new();
            for zb in [bx.board_z, -bx.board_z] {
                let c = [
                    [-bx.board_hx, -bx.board_hy, zb],
                    [bx.board_hx, -bx.board_hy, zb],
                    [bx.board_hx, bx.board_hy, zb],
                    [-bx.board_hx, bx.board_hy, zb],
                ];
                for a in 0..4 {
                    edges.push(to_view(c[a]));
                    edges.push(to_view(c[(a + 1) % 4]));
                }
            }
            for sx in [-1.0, 1.0] {
                for sy in [-1.0, 1.0] {
                    edges.push(to_view([sx * bx.wall_x, sy * bx.wall_y, -bx.board_z]));
                    edges.push(to_view([sx * bx.wall_x, sy * bx.wall_y, bx.board_z]));
                }
            }
            sc.lines.push(Lines {
                name: "boards and walls".into(),
                positions: edges,
                color: [90, 96, 110],
            });
            if let Ok(bytes) = sc.to_glb() {
                let _ = fs::write(out("scene.glb"), bytes);
            }

            if mode == "pair" {
                let f0 = disc_fraction(r, w, 0.0);
                let fd = disc_fraction(r, w, delta);
                values.insert("reach_far_closed".into(), finite_json((1.0 - f0) * fd));
                values.insert("reach_far".into(), finite_json(reach[0][1]));
                values.insert(
                    "exit_far_closed_mW".into(),
                    finite_json(pj[0].p_w * 1e3 * (1.0 - f0) * (1.0 - fd) * t_wall),
                );
                values.insert("exit_far_mW".into(), finite_json(exit_peak_mw[0][1]));
                values.insert(
                    "seen_side".into(),
                    eye_rows
                        .get("side")
                        .and_then(|v| v.get("seen_fraction"))
                        .cloned()
                        .unwrap_or(Value::Null),
                );
                values.insert(
                    "seen_behind".into(),
                    eye_rows
                        .get("behind")
                        .and_then(|v| v.get("seen_fraction"))
                        .cloned()
                        .unwrap_or(Value::Null),
                );
            }
        }

        other => fail(
            &format!("mode {other:?}: give display, or a check: beam, sphere, poisson, walls, pair"),
            None,
        ),
    }

    done(Value::Object(values));
}
