#![forbid(unsafe_code)]

use bench_core_instruments::finite_json;
use bench_protocol::{done, fail};
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::Command;

const VERSION: &str = "0.1.0";
const MARGIN: f64 = 10.0;
const TB_W: f64 = 180.0;
const TB_ROW: f64 = 8.0;
const TXT: f64 = 2.5;
const GAP_DIM: f64 = 9.0;
const STEP_DIM: f64 = 8.0;
const ANCHOR_TOL_MM: f64 = 2e-3;
const THIN_MM: f64 = 1.0;

const SCALES: [(i64, i64); 13] = [
    (50, 1), (20, 1), (10, 1), (5, 1), (2, 1), (1, 1),
    (1, 2), (1, 5), (1, 10), (1, 20), (1, 50), (1, 100), (1, 200),
];

fn paper_size(paper: &str) -> Option<(f64, f64)> {
    match paper {
        "A4" => Some((297.0, 210.0)),
        "A3" => Some((420.0, 297.0)),
        _ => None,
    }
}

fn view_label(vn: &str) -> String {
    match vn {
        "front" => "FRONT".into(),
        "top" => "TOP".into(),
        "right" => "RIGHT SIDE".into(),
        "iso" => "ISOMETRIC".into(),
        _ => format!("VIEW {}", aux_letter(vn)),
    }
}

fn aux_letter(vn: &str) -> String {
    if let Some(rest) = vn.strip_prefix("aux") {
        if let Ok(n) = rest.parse::<usize>() {
            if n >= 1 && n <= 8 {
                return ((b'A' + (n as u8 - 1)) as char).to_string();
            }
        }
    }
    vn.to_uppercase()
}

fn scale_text(sc: (i64, i64)) -> String {
    format!("{}:{}", sc.0, sc.1)
}

fn scale_of(f: f64) -> (i64, i64) {
    for sc in SCALES {
        if (sc.0 as f64 / sc.1 as f64 - f).abs() < 1e-12 {
            return sc;
        }
    }
    if f < 1.0 { (1, (1.0 / f).round() as i64) } else { (f.round() as i64, 1) }
}

fn parse_scale(t: &str) -> (i64, i64) {
    let parts: Vec<&str> = t.split(':').collect();
    if parts.len() == 2 {
        if let (Ok(a), Ok(b)) = (parts[0].trim().parse::<i64>(), parts[1].trim().parse::<i64>()) {
            if a > 0 && b > 0 {
                return (a, b);
            }
        }
    }
    fail(&format!("scale {t:?}"), Some("write a scale as \"2:1\" or \"1:5\", or \"auto\""));
}

fn round_k(v: f64, k: usize) -> f64 {
    let p = 10.0_f64.powi(k as i32);
    (v * p).round() / p
}

fn fmt_dec(v: f64, maxdec: usize) -> usize {
    for k in 0..=maxdec {
        if (round_k(v, k) - v).abs() <= 1e-9 * v.abs().max(1.0) {
            return k;
        }
    }
    maxdec
}

fn fmt_text(v: f64, k: usize) -> String {
    format!("{v:.k$}")
}

fn fmt_g4(v: f64) -> String {
    if v == 0.0 {
        return "0".into();
    }
    let av = v.abs();
    if av >= 1e-4 && av < 1e4 {
        let digits = 4isize - (av.log10().floor() as isize) - 1;
        let d = digits.max(0) as usize;
        let s = format!("{v:.d$}");
        if s.contains('.') {
            s.trim_end_matches('0').trim_end_matches('.').to_string()
        } else {
            s
        }
    } else {
        format!("{v:.3e}")
    }
}

fn mass_text(g: f64) -> String {
    if g >= 1000.0 {
        format!("{} kg", fmt_g4(g / 1000.0))
    } else {
        format!("{} g", fmt_g4(g))
    }
}

// ---------------------------------------------------------------- pure-Rust SHA-256

fn sha256_hex(data: &[u8]) -> String {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
        0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
        0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
        0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
        0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
        0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
        0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
    ];
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a,
        0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19,
    ];
    let bit_len = (data.len() as u64) * 8;
    let mut msg = data.to_vec();
    msg.push(0x80);
    while (msg.len() % 64) != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());
    for chunk in msg.chunks_exact(64) {
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes(chunk[4 * i..4 * i + 4].try_into().unwrap());
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16].wrapping_add(s0).wrapping_add(w[i - 7]).wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let t1 = hh.wrapping_add(s1).wrapping_add(ch).wrapping_add(K[i]).wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);
            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(t1);
            d = c;
            c = b;
            b = a;
            a = t1.wrapping_add(t2);
        }
        let vals = [a, b, c, d, e, f, g, hh];
        for i in 0..8 {
            h[i] = h[i].wrapping_add(vals[i]);
        }
    }
    let mut out = String::with_capacity(64);
    for x in h {
        out.push_str(&format!("{x:08x}"));
    }
    out
}

fn unix_to_ymd(secs: i64) -> String {
    let z = secs.div_euclid(86400) + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = (z - era * 146097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let yr = if m <= 2 { y + 1 } else { y };
    format!("{yr:04}-{m:02}-{d:02}")
}

// ---------------------------------------------------------------- paths / subprocesses

fn instrument_dir() -> PathBuf {
    if let Ok(d) = std::env::var("BENCH_INSTRUMENT_DIR") {
        if !d.is_empty() {
            return PathBuf::from(d);
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(bin) = exe.parent() {
            if let Some(inst) = bin.parent() {
                return inst.to_path_buf();
            }
        }
    }
    PathBuf::from(".")
}

fn find_draft_cli(inst_dir: &Path) -> PathBuf {
    if let Some(arg) = std::env::args().nth(1) {
        let p = PathBuf::from(&arg);
        if p.exists() {
            return p;
        }
    }
    inst_dir.join("bin").join("bench-draft-cli")
}

fn run_solid(inst_dir: &Path, model: &Value, params: &Value) -> Value {
    let solid_dir = inst_dir.join("..").join("solid");
    let solid_bin = solid_dir.join("bin").join("bench-solid");
    if !solid_bin.exists() {
        fail("the solid instrument is not next to this one", Some(&format!("expected {}", solid_bin.display())));
    }
    let wd = std::env::current_dir().unwrap().join("solid_run");
    let _ = std::fs::create_dir_all(&wd);
    let req_body = json!({"verb": "run", "inputs": {"model": model, "parameters": params, "drawing_data": true}});
    std::fs::write(wd.join("request.json"), serde_json::to_string(&req_body).unwrap()).unwrap();
    let out = Command::new(&solid_bin)
        .current_dir(&wd)
        .env("BENCH_INSTRUMENT_DIR", &solid_dir)
        .output()
        .unwrap_or_else(|e| fail(&format!("failed to run solid instrument: {e}"), None));
    let _ = (out.stdout, out.stderr);
    let res_txt = std::fs::read_to_string(wd.join("result.json"))
        .unwrap_or_else(|_| fail("the solid model did not build (no result)", Some("run the model through the solid instrument to see its error")));
    let res: Value = serde_json::from_str(&res_txt)
        .unwrap_or_else(|_| fail("the solid model did not build (bad result)", None));
    if let Some(err) = res.get("error").and_then(Value::as_str) {
        fail(&format!("solid: {err}"), res.get("hint").and_then(Value::as_str));
    }
    let d_txt = std::fs::read_to_string(wd.join("out").join("drawing.json"))
        .unwrap_or_else(|e| fail(&format!("cannot read solid drawing.json: {e}"), None));
    serde_json::from_str(&d_txt).unwrap_or_else(|e| fail(&format!("invalid solid drawing.json: {e}"), None))
}

fn lab_record(run_id: &str) -> Option<Value> {
    let j = std::env::current_dir().ok()?.join("..").join("..").join("journal.jsonl");
    let text = std::fs::read_to_string(j).ok()?;
    let needle = format!("\"{run_id}\"");
    for line in text.lines() {
        if line.contains(&needle) {
            if let Ok(r) = serde_json::from_str::<Value>(line) {
                if r.get("id").and_then(Value::as_str) == Some(run_id) {
                    return Some(r);
                }
            }
        }
    }
    None
}

// ---------------------------------------------------------------- geometry helpers

fn v3(val: &Value) -> [f64; 3] {
    let a = val.as_array().unwrap();
    [a[0].as_f64().unwrap(), a[1].as_f64().unwrap(), a[2].as_f64().unwrap()]
}

fn v2(val: &Value) -> [f64; 2] {
    let a = val.as_array().unwrap();
    [a[0].as_f64().unwrap(), a[1].as_f64().unwrap()]
}

fn dot3(a: [f64; 3], b: [f64; 3]) -> f64 { a[0] * b[0] + a[1] * b[1] + a[2] * b[2] }
fn norm3(a: [f64; 3]) -> f64 { dot3(a, a).sqrt() }
fn sub3(a: [f64; 3], b: [f64; 3]) -> [f64; 3] { [a[0] - b[0], a[1] - b[1], a[2] - b[2]] }
fn norm2(a: [f64; 2]) -> f64 { a[0].hypot(a[1]) }
fn sub2(a: [f64; 2], b: [f64; 2]) -> [f64; 2] { [a[0] - b[0], a[1] - b[1]] }

fn proj(view: &Value, p: [f64; 3]) -> [f64; 2] {
    let r = v3(&view["right"]);
    let u = v3(&view["up"]);
    [dot3(r, p), dot3(u, p)]
}

fn ent_points(ents: &[Value]) -> Vec<[f64; 2]> {
    let mut pts = Vec::new();
    for e in ents {
        if let Some(arr) = e.get("p").and_then(Value::as_array) {
            for pt in arr {
                pts.push(v2(pt));
            }
        } else if let (Some(cv), Some(r)) = (e.get("c"), e.get("r").and_then(Value::as_f64)) {
            let c = v2(cv);
            pts.push([c[0] - r, c[1]]);
            pts.push([c[0] + r, c[1]]);
            pts.push([c[0], c[1] - r]);
            pts.push([c[0], c[1] + r]);
        }
    }
    pts
}

fn dist_to_picture(q: [f64; 2], ents: &[Value], centre: bool) -> f64 {
    let mut best = 1e9_f64;
    for e in ents {
        let t = e.get("t").and_then(Value::as_str).unwrap_or("");
        if t == "circle" || t == "arc" {
            let c = v2(&e["c"]);
            let r = e["r"].as_f64().unwrap();
            let d = (norm2(sub2(q, c)) - if centre { 0.0 } else { r }).abs();
            best = best.min(d);
        } else if !centre {
            if let Some(arr) = e.get("p").and_then(Value::as_array) {
                let pts: Vec<[f64; 2]> = arr.iter().map(v2).collect();
                for w in pts.windows(2) {
                    let (a, b) = (w[0], w[1]);
                    let ab = sub2(b, a);
                    let l2 = ab[0] * ab[0] + ab[1] * ab[1];
                    let s = if l2 == 0.0 { 0.0 } else { (((q[0] - a[0]) * ab[0] + (q[1] - a[1]) * ab[1]) / l2).clamp(0.0, 1.0) };
                    let proj_p = [a[0] + s * ab[0], a[1] + s * ab[1]];
                    best = best.min(norm2(sub2(q, proj_p)));
                }
            }
        }
    }
    best
}

fn is_axis(v: [f64; 3], tol: f64) -> bool {
    v[0].abs().max(v[1].abs()).max(v[2].abs()) > 1.0 - tol
}

fn axis_name(v: [f64; 3]) -> Option<&'static str> {
    let mut best_i = 0usize;
    for i in 1..3 {
        if v[i].abs() > v[best_i].abs() {
            best_i = i;
        }
    }
    if v[best_i].abs() > 1.0 - 1e-9 {
        Some(["x", "y", "z"][best_i])
    } else {
        None
    }
}

#[derive(Clone)]
struct Hole {
    axis: [f64; 3],
    origin: [f64; 3],
    r: f64,
    kind: &'static str,
}

fn holes_of(part: &Value) -> Vec<Hole> {
    let mut out: Vec<Hole> = Vec::new();
    let Some(faces) = part.get("faces").and_then(Value::as_array) else { return out; };
    for f in faces {
        let Some(c) = f.get("cylinder").and_then(Value::as_object) else { continue; };
        let a0 = v3(&c["axis"]);
        let n = norm3(a0);
        if n == 0.0 { continue; }
        let a = [a0[0] / n, a0[1] / n, a0[2] / n];
        let o = v3(&c["origin"]);
        let r = c["radius"].as_f64().unwrap();
        let mut merged = false;
        for h in &mut out {
            if (h.r - r).abs() < 1e-9 && (dot3(a, h.axis).abs() - 1.0).abs() < 1e-12 {
                let w = sub3(o, h.origin);
                let proj_w = dot3(w, h.axis);
                let perp = [w[0] - proj_w * h.axis[0], w[1] - proj_w * h.axis[1], w[2] - proj_w * h.axis[2]];
                if norm3(perp) < 1e-6 {
                    merged = true;
                    break;
                }
            }
        }
        if !merged {
            out.push(Hole { axis: a, origin: o, r, kind: "hole" });
        }
    }
    out
}

fn tilted_faces(part: &Value) -> Vec<(Value, [f64; 3])> {
    let mut out = Vec::new();
    let Some(faces) = part.get("faces").and_then(Value::as_array) else { return out; };
    for f in faces {
        let Some(nv) = f.get("plane_normal").filter(|v| !v.is_null()) else { continue; };
        let n = v3(nv);
        if is_axis(n, 1e-9) { continue; }
        let l = norm3(n);
        if l > 0.0 {
            out.push((f.clone(), [n[0] / l, n[1] / l, n[2] / l]));
        }
    }
    out
}

fn face_edges(part: &Value, fname: &str) -> Vec<Value> {
    let mut out = Vec::new();
    let Some(edges) = part.get("edges").and_then(Value::as_array) else { return out; };
    let pipe_f = format!("|{fname}");
    let f_pipe = format!("{fname}|");
    for e in edges {
        let en = e.get("name").and_then(Value::as_str).unwrap_or("");
        if en == fname || en.starts_with(&f_pipe) || en.contains(&pipe_f) || en.split('|').any(|s| s == fname) {
            out.push(e.clone());
        }
    }
    out
}

struct ThinGap {
    gap: f64,
    face0: String,
    thickness: bool,
    axis: Option<&'static str>,
}

fn thin_gaps(part: &Value, s: f64) -> Vec<ThinGap> {
    let mut out: Vec<ThinGap> = Vec::new();
    let Some(faces) = part.get("faces").and_then(Value::as_array) else { return out; };
    let planes: Vec<(&Value, [f64; 3])> = faces
        .iter()
        .filter_map(|f| f.get("plane_normal").filter(|v| !v.is_null()).map(|nv| (f, v3(nv))))
        .collect();
    let bmin = v3(&part["bbox_min_mm"]);
    let bmax = v3(&part["bbox_max_mm"]);
    for i in 0..planes.len() {
        for j in (i + 1)..planes.len() {
            let (f1, n1) = planes[i];
            let (f2, n2) = planes[j];
            if dot3(n1, n2) > -1.0 + 1e-9 { continue; }
            let c1 = v3(&f1["centroid"]);
            let c2 = v3(&f2["centroid"]);
            let d = dot3(n1, sub3(c1, c2)).abs();
            if d * s > 0.0 && d * s < THIN_MM {
                let ax = axis_name(n1);
                let whole = ax.map(|a| {
                    let idx = match a { "x" => 0, "y" => 1, _ => 2 };
                    ((bmax[idx] - bmin[idx]) - d).abs() < 1e-9
                }).unwrap_or(false);
                if !out.iter().any(|g| (g.gap - d).abs() < 1e-9 && g.thickness == whole) {
                    out.push(ThinGap {
                        gap: d,
                        face0: f1["name"].as_str().unwrap_or("").to_string(),
                        thickness: whole,
                        axis: ax,
                    });
                }
            }
        }
    }
    out
}

fn view_extent(view: &Value) -> ([f64; 2], [f64; 2]) {
    let mut all = view["visible"].as_array().cloned().unwrap_or_default();
    all.extend(view["hidden"].as_array().cloned().unwrap_or_default());
    let pts = ent_points(&all);
    if pts.is_empty() {
        return ([0.0, 0.0], [0.0, 0.0]);
    }
    let mut lo = [f64::INFINITY; 2];
    let mut hi = [f64::NEG_INFINITY; 2];
    for p in pts {
        lo[0] = lo[0].min(p[0]);
        lo[1] = lo[1].min(p[1]);
        hi[0] = hi[0].max(p[0]);
        hi[1] = hi[1].max(p[1]);
    }
    (lo, hi)
}

// ---------------------------------------------------------------- planning & layout

#[derive(Clone)]
struct ViewPlan {
    name: String,
    view: Value,
    lo: [f64; 2],
    hi: [f64; 2],
    exact: bool,
    holes: Vec<Hole>,
    tilts: Vec<(Value, [f64; 3])>,
    steps_h: Vec<(f64, [f64; 2], String)>,
    steps_v: Vec<(f64, [f64; 2], String)>,
    balloons: bool,
}

fn plan_part(part: &Value, s: f64, is_asm: bool) -> (BTreeMap<String, ViewPlan>, Vec<String>) {
    let bmin = v3(&part["bbox_min_mm"]);
    let bmax = v3(&part["bbox_max_mm"]);
    let holes = holes_of(part);
    let tilts = tilted_faces(part);
    let mut plan: BTreeMap<String, ViewPlan> = BTreeMap::new();
    let mut skipped: Vec<String> = Vec::new();
    let views_obj = part["views"].as_object().unwrap();
    for (vn, view) in views_obj {
        let kind = view["kind"].as_str().unwrap_or("");
        let (lo, hi, exact) = if kind == "principal" && vn != "iso" {
            let r = v3(&view["right"]);
            let u = v3(&view["up"]);
            let mut lo = [f64::INFINITY; 2];
            let mut hi = [f64::NEG_INFINITY; 2];
            for &x in &[bmin[0], bmax[0]] {
                for &y in &[bmin[1], bmax[1]] {
                    for &z in &[bmin[2], bmax[2]] {
                        let h = dot3([x, y, z], r);
                        let v = dot3([x, y, z], u);
                        lo[0] = lo[0].min(h);
                        hi[0] = hi[0].max(h);
                        lo[1] = lo[1].min(v);
                        hi[1] = hi[1].max(v);
                    }
                }
            }
            if (hi[0] - lo[0]).min(hi[1] - lo[1]) * s < THIN_MM {
                skipped.push(vn.clone());
                continue;
            }
            (lo, hi, true)
        } else {
            let (lo, hi) = view_extent(view);
            (lo, hi, false)
        };
        let d = v3(&view["dir"]);
        let mut vh = Vec::new();
        for h in &holes {
            if (dot3(h.axis, d).abs() - 1.0).abs() < 1e-9 {
                let c = proj(view, h.origin);
                let inside = (0..2).all(|k| lo[k] + h.r + 1e-6 < c[k] && c[k] < hi[k] - h.r - 1e-6);
                let mut hc = h.clone();
                hc.kind = if inside { "hole" } else { "round" };
                vh.push(hc);
            }
        }
        let mut va = Vec::new();
        if vn != "iso" {
            for (f, n) in &tilts {
                if dot3(*n, d).abs() < 1e-9 {
                    va.push((f.clone(), *n));
                }
            }
        }
        plan.insert(
            vn.clone(),
            ViewPlan {
                name: vn.clone(),
                view: view.clone(),
                lo,
                hi,
                exact,
                holes: vh,
                tilts: va,
                steps_h: Vec::new(),
                steps_v: Vec::new(),
                balloons: is_asm && vn == "top",
            },
        );
    }

    let mut seen: BTreeSet<(Option<&'static str>, i64)> = BTreeSet::new();
    let faces = part.get("faces").and_then(Value::as_array).cloned().unwrap_or_default();
    for vn in ["top", "front", "right"] {
        let Some(p) = plan.get_mut(vn) else { continue; };
        let r = v3(&p.view["right"]);
        let u = v3(&p.view["up"]);
        for (k, ax) in [(0usize, r), (1usize, u)] {
            let aname = axis_name(ax);
            for f in &faces {
                let Some(nv) = f.get("plane_normal").filter(|v| !v.is_null()) else { continue; };
                let n = v3(nv);
                if (dot3(n, ax).abs() - 1.0).abs() > 1e-9 { continue; }
                let val = dot3(v3(&f["centroid"]), ax);
                let key = (aname, (val * 1e6).round() as i64);
                if (val - p.lo[k]).abs() < 1e-6 || (val - p.hi[k]).abs() < 1e-6 || seen.contains(&key) {
                    continue;
                }
                let fname = f["name"].as_str().unwrap_or("");
                let mut pts: Vec<[f64; 2]> = Vec::new();
                for e in face_edges(part, fname) {
                    for w in ["start", "end"] {
                        let q = proj(&p.view, v3(&e[w]));
                        if (q[k] - val).abs() < 1e-6 {
                            pts.push(q);
                        }
                    }
                }
                if pts.is_empty() { continue; }
                seen.insert(key);
                let anchor = pts.into_iter().max_by(|a, b| a[1 - k].total_cmp(&b[1 - k])).unwrap();
                if k == 0 {
                    p.steps_h.push((val, anchor, fname.to_string()));
                } else {
                    p.steps_v.push((val, anchor, fname.to_string()));
                }
            }
        }
    }
    (plan, skipped)
}

fn view_margins(p: &ViewPlan) -> (f64, f64, f64, f64) {
    if p.name == "iso" {
        return (4.0, 4.0, 4.0, 8.0);
    }
    let mut hset: BTreeSet<i64> = BTreeSet::new();
    let mut vset: BTreeSet<i64> = BTreeSet::new();
    for h in &p.holes {
        if h.kind == "hole" {
            let c = proj(&p.view, h.origin);
            hset.insert((c[0] * 1e6).round() as i64);
            vset.insert((c[1] * 1e6).round() as i64);
        }
    }
    for &(v, _, _) in &p.steps_h { hset.insert((v * 1e6).round() as i64); }
    for &(v, _, _) in &p.steps_v { vset.insert((v * 1e6).round() as i64); }
    let nh = hset.len();
    let nv = vset.len();
    let left = GAP_DIM + 5.0;
    let bottom = GAP_DIM + 5.0;
    let mut top = 8.0 + if nh > 0 { GAP_DIM + STEP_DIM * (nh - 1) as f64 + 5.0 } else { 0.0 };
    let mut right = 4.0 + if nv > 0 { GAP_DIM + STEP_DIM * (nv - 1) as f64 + 5.0 } else { 0.0 };
    if !p.holes.is_empty() {
        right = right.max(22.0);
    }
    if !p.tilts.is_empty() {
        right = right.max(26.0);
        top = top.max(16.0);
    }
    if p.balloons {
        top += 14.0;
    }
    (left, right, bottom, top)
}

fn layout(plan: &BTreeMap<String, ViewPlan>, s: f64, paper: &str, band_h: f64) -> Option<(BTreeMap<String, [f64; 2]>, BTreeMap<String, f64>)> {
    let (w_p, h_p) = paper_size(paper)?;
    let (x_min, x_max) = (MARGIN + 4.0, w_p - MARGIN - 4.0);
    let (y_min, y_max) = (MARGIN + band_h + 6.0, h_p - MARGIN - 4.0);

    let size_of = |vn: &str, f: f64| -> (f64, f64) {
        if let Some(p) = plan.get(vn) {
            ((p.hi[0] - p.lo[0]) * s * f, (p.hi[1] - p.lo[1]) * s * f)
        } else {
            (0.0, 0.0)
        }
    };
    let marg_of = |vn: &str| -> (f64, f64, f64, f64) {
        if let Some(p) = plan.get(vn) { view_margins(p) } else { (0.0, 0.0, 0.0, 0.0) }
    };

    let mut org: BTreeMap<String, [f64; 2]> = BTreeMap::new();
    let (fw, fh) = size_of("front", 1.0);
    let (tw, _th) = size_of("top", 1.0);
    let (rw, _rh) = size_of("right", 1.0);
    let (fl, fr, fb, ft) = marg_of("front");
    let (tl, tr, tb, _tt) = marg_of("top");
    let (rl, rr, rb, _rt) = marg_of("right");

    let x0 = x_min + fl.max(tl);
    let y0 = y_min + fb.max(rb);
    let ytop = if plan.contains_key("front") {
        org.insert("front".into(), [x0, y0]);
        y0 + fh + ft + tb
    } else {
        y_min + tb
    };
    if plan.contains_key("top") {
        org.insert("top".into(), [x0, ytop]);
    }
    let mut row0_right = if plan.contains_key("right") {
        let rx = if plan.contains_key("front") { x0 + fw + fr + rl } else { x0 + tw + tr + rl };
        let ry = if plan.contains_key("front") { y0 } else { ytop };
        org.insert("right".into(), [rx, ry]);
        rx + rw + rr
    } else if plan.contains_key("front") {
        x0 + fw + fr
    } else {
        x0 + tw + tr
    };
    for (vn, p) in plan {
        if p.view["kind"].as_str() == Some("auxiliary") {
            let (aw, _ah) = size_of(vn, 1.0);
            let (al, ar, _ab, _at) = marg_of(vn);
            let ax = row0_right + al;
            let ay = if plan.contains_key("front") { y0 } else { ytop };
            org.insert(vn.clone(), [ax, ay]);
            row0_right = ax + aw + ar;
        }
    }
    let mut scales: BTreeMap<String, f64> = org.keys().map(|k| (k.clone(), s)).collect();

    let fits = |o: &BTreeMap<String, [f64; 2]>, sc: &BTreeMap<String, f64>| -> bool {
        let mut bx: Vec<(f64, f64, f64, f64)> = Vec::new();
        for (vn, &[ox, oy]) in o {
            let (w, h) = size_of(vn, sc[vn] / s);
            let (l, r, b, t) = marg_of(vn);
            let (x0, y0, x1, y1) = (ox - l, oy - b, ox + w + r, oy + h + t);
            if x0 < x_min - 1e-9 || y0 < y_min - 1e-9 || x1 > x_max + 1e-9 || y1 > y_max + 1e-9 {
                return false;
            }
            bx.push((x0, y0, x1, y1));
        }
        for i in 0..bx.len() {
            for j in (i + 1)..bx.len() {
                let (a, b) = (bx[i], bx[j]);
                if a.0 < b.2 - 1e-9 && b.0 < a.2 - 1e-9 && a.1 < b.3 - 1e-9 && b.1 < a.3 - 1e-9 {
                    return false;
                }
            }
        }
        true
    };

    if !fits(&org, &scales) {
        return None;
    }
    if plan.contains_key("iso") {
        for f in [1.0, 0.5, 0.25] {
            let (iw, ih) = size_of("iso", f);
            let (il, ir, ib, it) = marg_of("iso");
            let cands = [
                [row0_right + 12.0 + il, y0],
                [x_max - ir - iw, y_max - it - ih],
                [x0 + tw.max(fw) + tr.max(fr) + 12.0 + il, ytop + ib],
            ];
            let mut placed = false;
            for c in cands {
                let mut o2 = org.clone();
                let mut s2 = scales.clone();
                o2.insert("iso".into(), c);
                s2.insert("iso".into(), s * f);
                if fits(&o2, &s2) {
                    org = o2;
                    scales = s2;
                    placed = true;
                    break;
                }
            }
            if placed {
                break;
            }
        }
    }
    Some((org, scales))
}

// ---------------------------------------------------------------- Sheet & draft commands

struct DimRecord {
    key: String,
    view: String,
    kind: String,
    what: String,
    model: f64,
    cmd_idx: usize,
    dec: usize,
    anchors: Vec<[f64; 2]>,
}

struct Sheet {
    name: String,
    cmds: Vec<(String, Value)>,
    dims: Vec<DimRecord>,
}

impl Sheet {
    fn new(name: &str) -> Self {
        Self { name: name.to_string(), cmds: Vec::new(), dims: Vec::new() }
    }
    fn cmd(&mut self, cid: &str, params: Value) -> usize {
        self.cmds.push((cid.to_string(), params));
        self.cmds.len() - 1
    }
}

fn push_dxf_line(lines: &mut Vec<String>, layer: &str, a: [f64; 2], b: [f64; 2]) {
    lines.extend([
        "0".into(), "LINE".into(), "8".into(), layer.into(),
        "10".into(), format!("{:.16}", a[0]), "20".into(), format!("{:.16}", a[1]), "30".into(), "0".into(),
        "11".into(), format!("{:.16}", b[0]), "21".into(), format!("{:.16}", b[1]), "31".into(), "0".into(),
    ]);
}

fn write_view_dxf(path: &str, view: &Value) {
    let mut lines: Vec<String> = vec!["0".into(), "SECTION".into(), "2".into(), "ENTITIES".into()];
    for (layer, key) in [("VISIBLE", "visible"), ("HIDDEN", "hidden")] {
        if let Some(arr) = view.get(key).and_then(Value::as_array) {
            for e in arr {
                let t = e.get("t").and_then(Value::as_str).unwrap_or("");
                match t {
                    "line" => {
                        let p = e["p"].as_array().unwrap();
                        push_dxf_line(&mut lines, layer, v2(&p[0]), v2(&p[1]));
                    }
                    "poly" => {
                        let pts: Vec<[f64; 2]> = e["p"].as_array().unwrap().iter().map(v2).collect();
                        for w in pts.windows(2) {
                            push_dxf_line(&mut lines, layer, w[0], w[1]);
                        }
                        if e.get("closed").and_then(Value::as_bool).unwrap_or(false) && pts.len() >= 2 {
                            push_dxf_line(&mut lines, layer, *pts.last().unwrap(), pts[0]);
                        }
                    }
                    "circle" => {
                        let c = v2(&e["c"]);
                        let r = e["r"].as_f64().unwrap();
                        lines.extend([
                            "0".into(), "CIRCLE".into(), "8".into(), layer.into(),
                            "10".into(), format!("{:.16}", c[0]), "20".into(), format!("{:.16}", c[1]), "30".into(), "0".into(),
                            "40".into(), format!("{:.16}", r),
                        ]);
                    }
                    "arc" => {
                        let c = v2(&e["c"]);
                        let r = e["r"].as_f64().unwrap();
                        let a0 = e["a0"].as_f64().unwrap();
                        let a1 = e["a1"].as_f64().unwrap();
                        lines.extend([
                            "0".into(), "ARC".into(), "8".into(), layer.into(),
                            "10".into(), format!("{:.16}", c[0]), "20".into(), format!("{:.16}", c[1]), "30".into(), "0".into(),
                            "40".into(), format!("{:.16}", r),
                            "50".into(), format!("{:.16}", a0), "51".into(), format!("{:.16}", a1),
                        ]);
                    }
                    _ => {}
                }
            }
        }
    }
    lines.extend(["0".into(), "ENDSEC".into(), "0".into(), "EOF".into()]);
    let _ = std::fs::write(path, lines.join("\n") + "\n");
}

fn setup_sheet(sh: &mut Sheet, paper: &str, s: f64) {
    let (w, h) = paper_size(paper).unwrap();
    sh.cmd("linetype", json!({"load": "HIDDEN"}));
    sh.cmd("linetype", json!({"load": "CENTER"}));
    sh.cmd("layer.new", json!({"name": "FRAME", "lineweight": 0.5}));
    sh.cmd("layer.new", json!({"name": "VISIBLE", "lineweight": 0.5}));
    sh.cmd("layer.new", json!({"name": "HIDDEN", "linetype": "HIDDEN", "lineweight": 0.25, "color": 8}));
    sh.cmd("layer.new", json!({"name": "CENTRE", "linetype": "CENTER", "lineweight": 0.18, "color": 1}));
    sh.cmd("layer.new", json!({"name": "DIMS", "lineweight": 0.18, "color": 5}));
    sh.cmd("layer.new", json!({"name": "TEXT", "lineweight": 0.25}));
    sh.cmd("ltscale", json!({"scale": 0.4}));
    sh.cmd("style", json!({"name": "BENCH", "height": 0, "current": true}));
    sh.cmd(
        "dimstyle",
        json!({
            "name": "BENCH", "current": true, "DIMLFAC": 1.0 / s, "DIMTXT": TXT, "DIMASZ": 2.5, "DIMEXO": 1.0,
            "DIMEXE": 1.5, "DIMGAP": 0.8, "DIMDEC": 4, "DIMZIN": 8, "DIMADEC": 2, "DIMAZIN": 2, "DIMTAD": 1,
            "DIMTIH": 0, "DIMTOH": 0, "DIMDSEP": ".", "DIMCLRD": 5, "DIMCLRE": 5, "DIMCLRT": 5, "DIMTXSTY": "BENCH"
        }),
    );
    sh.cmd("layer.current", json!({"name": "FRAME"}));
    sh.cmd("line", json!({"points": [[MARGIN, MARGIN], [w - MARGIN, MARGIN], [w - MARGIN, h - MARGIN], [MARGIN, h - MARGIN]], "closed": true}));
}

fn add_text(sh: &mut Sheet, at: [f64; 2], t: &str, h: f64, justify: &str) {
    sh.cmd("text", json!({"at": [at[0], at[1]], "text": t, "height": h, "justify": justify, "rotation": 0}));
}

fn p_map(o: [f64; 2], s: f64, q: [f64; 2]) -> [f64; 2] {
    [o[0] + s * q[0], o[1] + s * q[1]]
}

fn add_dim(sh: &mut Sheet, key: String, view: &str, kind: &str, what: String, model: f64, params: Value, anchors: Vec<[f64; 2]>, dec: Option<usize>) {
    sh.cmd("layer.current", json!({"name": "DIMS"}));
    let cid = match kind {
        "linear" => "dimlinear",
        "diameter" => "dimdiameter",
        "radius" => "dimradius",
        "angle" => "dimangular",
        _ => "dimlinear",
    };
    let idx = sh.cmd(cid, params);
    sh.dims.push(DimRecord {
        key,
        view: view.to_string(),
        kind: kind.to_string(),
        what,
        model,
        cmd_idx: idx,
        dec: dec.unwrap_or_else(|| fmt_dec(model, 4)),
        anchors,
    });
}

fn extreme(pts: &[[f64; 2]], axis: usize, sign: f64, other: usize, osign: f64) -> [f64; 2] {
    let m = pts.iter().map(|p| p[axis] * sign).fold(f64::NEG_INFINITY, f64::max);
    pts.iter()
        .copied()
        .filter(|p| p[axis] * sign >= m - 1e-6)
        .max_by(|a, b| (a[other] * osign).total_cmp(&(b[other] * osign)))
        .unwrap()
}

fn edge_datum(part: &Value, view: &Value, vals: &[f64], axis: usize) -> (f64, [f64; 2], String) {
    let d = v3(&view["dir"]);
    let mut square: BTreeSet<String> = BTreeSet::new();
    if let Some(faces) = part.get("faces").and_then(Value::as_array) {
        for f in faces {
            if let Some(nv) = f.get("plane_normal").filter(|v| !v.is_null()) {
                if (dot3(v3(nv), d).abs() - 1.0).abs() < 1e-9 {
                    if let Some(nm) = f.get("name").and_then(Value::as_str) {
                        square.insert(nm.to_string());
                    }
                }
            }
        }
    }
    let mut best: Option<(f64, f64, [f64; 2], String)> = None;
    if let Some(edges) = part.get("edges").and_then(Value::as_array) {
        for e in edges {
            let en = e.get("name").and_then(Value::as_str).unwrap_or("");
            if !square.is_empty() && !en.split('|').any(|s| square.contains(s)) {
                continue;
            }
            let a = proj(view, v3(&e["start"]));
            let b = proj(view, v3(&e["end"]));
            if (a[axis] - b[axis]).abs() > 1e-9 || norm2(sub2(b, a)) < 1e-6 {
                continue;
            }
            let x = a[axis];
            let dist = vals.iter().map(|&v| (x - v).abs()).fold(f64::INFINITY, f64::min);
            if dist < 1e-6 {
                continue;
            }
            let pt = if a[1 - axis] > b[1 - axis] { a } else { b };
            let better = match best {
                None => true,
                Some((bd, bx, _, _)) => dist < bd - 1e-9 || ((dist - bd).abs() <= 1e-9 && x < bx),
            };
            if better {
                best = Some((dist, x, pt, en.to_string()));
            }
        }
    }
    match best {
        Some((_, x, pt, en)) => (x, pt, format!("edge {en} (of a face the holes pass through square)")),
        None => {
            let lo = vals.iter().copied().fold(f64::INFINITY, f64::min);
            let pt = if axis == 0 { [lo, 0.0] } else { [0.0, lo] };
            (lo, pt, "the view's outline".into())
        }
    }
}

fn dimension_part_view(sh: &mut Sheet, vn: &str, p: &ViewPlan, o: [f64; 2], s: f64, part: &Value) {
    if vn == "iso" {
        return;
    }
    let view = &p.view;
    let (lo, hi) = (p.lo, p.hi);
    let r = v3(&view["right"]);
    let u = v3(&view["up"]);
    let hn = axis_name(r);
    let vname = axis_name(u);
    let aux = view["kind"].as_str() == Some("auxiliary");
    let vis = view["visible"].as_array().cloned().unwrap_or_default();
    let pts = ent_points(&vis);

    if p.exact && !pts.is_empty() {
        let left = extreme(&pts, 0, -1.0, 1, -1.0);
        let right = extreme(&pts, 0, 1.0, 1, -1.0);
        let bot = extreme(&pts, 1, -1.0, 0, -1.0);
        let top = extreme(&pts, 1, 1.0, 0, -1.0);
        let (a, b) = ([lo[0], left[1]], [hi[0], right[1]]);
        let (pa, pb) = (p_map(o, s, a), p_map(o, s, b));
        let h_lbl = hn.unwrap_or("h");
        add_dim(
            sh,
            format!("{vn}.size_{h_lbl}"),
            vn,
            "linear",
            format!("overall {h_lbl} (bounding box)"),
            hi[0] - lo[0],
            json!({"p1": pa, "p2": pb, "at": [(pa[0] + pb[0]) / 2.0, o[1] + s * lo[1] - GAP_DIM], "rotation": 0}),
            vec![a, b],
            None,
        );
        let (a, b) = ([bot[0], lo[1]], [top[0], hi[1]]);
        let (pa, pb) = (p_map(o, s, a), p_map(o, s, b));
        let v_lbl = vname.unwrap_or("v");
        add_dim(
            sh,
            format!("{vn}.size_{v_lbl}"),
            vn,
            "linear",
            format!("overall {v_lbl} (bounding box)"),
            hi[1] - lo[1],
            json!({"p1": pa, "p2": pb, "at": [o[0] + s * lo[0] - GAP_DIM, (pa[1] + pb[1]) / 2.0], "rotation": 90}),
            vec![a, b],
            None,
        );
    }

    // round edges
    let mut rounds: Vec<&Hole> = p.holes.iter().filter(|h| h.kind == "round").collect();
    rounds.sort_by(|a, b| b.r.total_cmp(&a.r));
    for (k, h) in rounds.iter().enumerate() {
        let c = proj(view, h.origin);
        let near: Vec<[f64; 2]> = pts.iter().copied().filter(|&q| (norm2(sub2(q, c)) - h.r).abs() < 1e-3).collect();
        if near.is_empty() { continue; }
        let mut dvec = [0.0, 0.0];
        for q in &near {
            let dv = sub2(*q, c);
            let l = norm2(dv);
            if l > 0.0 {
                dvec[0] += dv[0] / l;
                dvec[1] += dv[1] / l;
            }
        }
        dvec[0] /= near.len() as f64;
        dvec[1] /= near.len() as f64;
        if norm2(dvec) < 1e-6 {
            dvec = [1.0, 1.0];
        }
        let l1 = norm2(dvec);
        dvec = [dvec[0] / l1, dvec[1] / l1 + 0.6];
        let l2 = norm2(dvec);
        dvec = [dvec[0] / l2, dvec[1] / l2];
        let q = [c[0] + h.r * dvec[0], c[1] + h.r * dvec[1]];
        add_dim(
            sh,
            format!("{vn}.radius.{k}"),
            vn,
            "radius",
            "radius of a round edge (cylinder radius)".into(),
            h.r,
            json!({"center": p_map(o, s, c), "point": p_map(o, s, q)}),
            vec![q],
            None,
        );
    }

    // holes seen end on
    let holes: Vec<&Hole> = p.holes.iter().filter(|h| h.kind == "hole").collect();
    let mut cs: Vec<([f64; 2], f64)> = Vec::new();
    let mut hs: Vec<f64> = Vec::new();
    let mut vs: Vec<f64> = Vec::new();
    if !holes.is_empty() {
        for h in &holes {
            cs.push((proj(view, h.origin), h.r));
        }
        let mut by_d: BTreeMap<i64, (f64, Vec<[f64; 2]>)> = BTreeMap::new();
        for &(c, rr) in &cs {
            let dval = round_k(2.0 * rr, 9);
            let key = (dval * 1e9).round() as i64;
            by_d.entry(key).or_insert_with(|| (dval, Vec::new())).1.push(c);
        }
        for (k, (_, (dd, mut centres))) in by_d.into_iter().enumerate() {
            centres.sort_by(|a, b| b[1].total_cmp(&a[1]).then(b[0].total_cmp(&a[0])));
            let c = centres[0];
            let rr = dd / 2.0;
            let ang = 45.0_f64.to_radians();
            let pc = p_map(o, s, c);
            let pt = [pc[0] + s * rr * ang.cos(), pc[1] + s * rr * ang.sin()];
            let n = centres.len();
            let mut params = json!({"center": pc, "point": pt});
            if n > 1 {
                params.as_object_mut().unwrap().insert("text".into(), json!(format!("{n}× <>")));
            }
            add_dim(
                sh,
                format!("{vn}.hole_d.{k}"),
                vn,
                "diameter",
                format!("hole diameter ({n} hole{}; cylinder radius x 2)", if n > 1 { "s" } else { "" }),
                dd,
                params,
                vec![c],
                None,
            );
            sh.cmd("layer.current", json!({"name": "CENTRE"}));
            for cc in centres {
                let pcc = p_map(o, s, cc);
                let ext = s * rr + 1.5;
                sh.cmd("line", json!({"points": [[pcc[0] - ext, pcc[1]], [pcc[0] + ext, pcc[1]]]}));
                sh.cmd("line", json!({"points": [[pcc[0], pcc[1] - ext], [pcc[0], pcc[1] + ext]]}));
            }
        }
        let mut hset: BTreeMap<i64, f64> = BTreeMap::new();
        let mut vset: BTreeMap<i64, f64> = BTreeMap::new();
        for &(c, _) in &cs {
            let rv0 = round_k(c[0], 9);
            let rv1 = round_k(c[1], 9);
            hset.insert((rv0 * 1e9).round() as i64, rv0);
            vset.insert((rv1 * 1e9).round() as i64, rv1);
        }
        hs = hset.into_values().collect();
        vs = vset.into_values().collect();
    }

    if !cs.is_empty() || !p.steps_h.is_empty() || !p.steps_v.is_empty() {
        let (dh, dh_pt, dh_what, dv, dv_pt, dv_what) = if aux && !cs.is_empty() {
            let (dh, dh_pt, dh_what) = edge_datum(part, view, &hs, 0);
            let (dv, dv_pt, dv_what) = edge_datum(part, view, &vs, 1);
            (dh, dh_pt, dh_what, dv, dv_pt, dv_what)
        } else {
            let leftpt = extreme(&pts, 0, -1.0, 1, 1.0);
            let botpt = extreme(&pts, 1, -1.0, 0, 1.0);
            (lo[0], leftpt, "the left edge".into(), lo[1], botpt, "the bottom edge".into())
        };

        let mut h_map: BTreeMap<i64, (f64, [f64; 2], &'static str, String)> = BTreeMap::new();
        for &(c, _) in &cs {
            let hv = round_k(c[0], 9);
            let key = (hv * 1e9).round() as i64;
            let replace = match h_map.get(&key) {
                None => true,
                Some(prev) => c[1] > prev.1[1],
            };
            if replace {
                h_map.insert(key, (hv, c, "hole centre", "cylinder axis".into()));
            }
        }
        for &(val, anc, ref fname) in &p.steps_h {
            let hv = round_k(val, 9);
            let key = (hv * 1e9).round() as i64;
            h_map.entry(key).or_insert_with(|| (hv, anc, "face", format!("planar face {fname}")));
        }

        let mut v_map: BTreeMap<i64, (f64, [f64; 2], &'static str, String)> = BTreeMap::new();
        for &(c, _) in &cs {
            let vv = round_k(c[1], 9);
            let key = (vv * 1e9).round() as i64;
            let replace = match v_map.get(&key) {
                None => true,
                Some(prev) => c[0] > prev.1[0],
            };
            if replace {
                v_map.insert(key, (vv, c, "hole centre", "cylinder axis".into()));
            }
        }
        for &(val, anc, ref fname) in &p.steps_v {
            let vv = round_k(val, 9);
            let key = (vv * 1e9).round() as i64;
            v_map.entry(key).or_insert_with(|| (vv, anc, "face", format!("planar face {fname}")));
        }

        let mut n = 0usize;
        for (_, (hv, c, kind, src_)) in h_map {
            if (hv - dh).abs() < 1e-6 { continue; }
            let a = [dh, dh_pt[1]];
            let b = [hv, c[1]];
            let y = o[1] + s * hi[1] + GAP_DIM + STEP_DIM * n as f64;
            let tag = if kind == "hole centre" { "hole" } else { "face" };
            let prefix = format!("{vn}.{tag}_{}.", hn.unwrap_or("h"));
            let idx = sh.dims.iter().filter(|d| d.key.starts_with(&prefix)).count();
            let pb = p_map(o, s, b);
            add_dim(
                sh,
                format!("{prefix}{idx}"),
                vn,
                "linear",
                format!("{kind} {} from {dh_what} ({src_})", hn.unwrap_or("across")),
                (hv - dh).abs(),
                json!({"p1": p_map(o, s, a), "p2": pb, "at": [pb[0], y], "rotation": 0}),
                vec![a, b],
                None,
            );
            n += 1;
        }
        let mut n = 0usize;
        for (_, (vv, c, kind, src_)) in v_map {
            if (vv - dv).abs() < 1e-6 { continue; }
            let a = [dv_pt[0], dv];
            let b = [c[0], vv];
            let x = o[0] + s * hi[0] + GAP_DIM + STEP_DIM * n as f64;
            let tag = if kind == "hole centre" { "hole" } else { "face" };
            let prefix = format!("{vn}.{tag}_{}.", vname.unwrap_or("v"));
            let idx = sh.dims.iter().filter(|d| d.key.starts_with(&prefix)).count();
            let pb = p_map(o, s, b);
            add_dim(
                sh,
                format!("{prefix}{idx}"),
                vn,
                "linear",
                format!("{kind} {} from {dv_what} ({src_})", vname.unwrap_or("up")),
                (vv - dv).abs(),
                json!({"p1": p_map(o, s, a), "p2": pb, "at": [x, pb[1]], "rotation": 90}),
                vec![a, b],
                None,
            );
            n += 1;
        }
    }

    // slanted faces
    let mut tilts_sorted = p.tilts.clone();
    tilts_sorted.sort_by(|a, b| b.0["area"].as_f64().unwrap_or(0.0).total_cmp(&a.0["area"].as_f64().unwrap_or(0.0)));
    let mut done_angles: Vec<f64> = Vec::new();
    for (f, n) in tilts_sorted {
        let mut nn = [dot3(n, r), dot3(n, u)];
        let nl = norm2(nn);
        if nl == 0.0 { continue; }
        nn = [nn[0] / nl, nn[1] / nl];
        let tang = [-nn[1], nn[0]];
        let th = tang[1].abs().atan2(tang[0].abs()).to_degrees();
        let model_angle = if th <= 45.0 { th } else { 90.0 - th };
        if model_angle < 1e-9 || done_angles.iter().any(|&x| (model_angle - x).abs() < 1e-6) {
            continue;
        }
        let fname = f["name"].as_str().unwrap_or("");
        let mut best: Option<([f64; 2], [f64; 2], f64)> = None;
        for e in face_edges(part, fname) {
            let a = proj(view, v3(&e["start"]));
            let b = proj(view, v3(&e["end"]));
            let l = norm2(sub2(b, a));
            if best.map(|x| l > x.2).unwrap_or(true) {
                best = Some((a, b, l));
            }
        }
        let Some((mut a, mut b, l)) = best else { continue; };
        if l < 1e-6 { continue; }
        done_angles.push(model_angle);
        let outline_dist = |q: [f64; 2]| (q[0] - lo[0]).min(hi[0] - q[0]).min(q[1] - lo[1]).min(hi[1] - q[1]);
        if outline_dist(a) > outline_dist(b) {
            std::mem::swap(&mut a, &mut b);
        }
        let dvec = [(a[0] - b[0]) / l, (a[1] - b[1]) / l];
        let mut rvec = if th <= 45.0 { [1.0, 0.0] } else { [0.0, 1.0] };
        if rvec[0] * dvec[0] + rvec[1] * dvec[1] < 0.0 {
            rvec = [-rvec[0], -rvec[1]];
        }
        let lp = 32.0;
        let pa = p_map(o, s, a);
        let p1 = [pa[0] + lp * dvec[0], pa[1] + lp * dvec[1]];
        let p2 = [pa[0] + lp * rvec[0], pa[1] + lp * rvec[1]];
        let bis0 = [dvec[0] + rvec[0], dvec[1] + rvec[1]];
        let bl = norm2(bis0);
        let bis = [bis0[0] / bl, bis0[1] / bl];
        let at = [pa[0] + lp * bis[0], pa[1] + lp * bis[1]];
        sh.cmd("layer.current", json!({"name": "CENTRE"}));
        sh.cmd("line", json!({"points": [pa, [pa[0] + (lp + 2.0) * rvec[0], pa[1] + (lp + 2.0) * rvec[1]]]}));
        sh.cmd("line", json!({"points": [pa, [pa[0] + (lp + 2.0) * dvec[0], pa[1] + (lp + 2.0) * dvec[1]]]}));
        let dec = fmt_dec(round_k(model_angle, 6), 2);
        add_dim(
            sh,
            format!("{vn}.angle.{}", done_angles.len() - 1),
            vn,
            "angle",
            format!("angle of a slanted face to the view's {} (from the face normal)", if th <= 45.0 { "horizontal" } else { "vertical" }),
            model_angle,
            json!({"vertex": pa, "p1": p1, "p2": p2, "at": at}),
            vec![a],
            Some(dec),
        );
        sh.cmd("dimoverride", json!({"handles": ["{last}"], "DIMTIH": 1, "DIMTOH": 1, "DIMTAD": 0, "DIMADEC": dec}));
    }
}

fn view_arrow(sh: &mut Sheet, plan: &BTreeMap<String, ViewPlan>, origins: &BTreeMap<String, [f64; 2]>, s: f64, aux: &str) {
    let d = v3(&plan[aux].view["dir"]);
    for vn in ["top", "front", "right"] {
        let Some(&o) = origins.get(vn) else { continue; };
        let v = &plan[vn].view;
        if dot3(v3(&v["dir"]), d).abs() > 1e-9 { continue; }
        let mut d2 = [dot3(v3(&v["right"]), d), dot3(v3(&v["up"]), d)];
        let l = norm2(d2);
        if l == 0.0 { continue; }
        d2 = [d2[0] / l, d2[1] / l];
        let (lo, hi) = (plan[vn].lo, plan[vn].hi);
        let corner = p_map(o, s, [hi[0], if d2[1] > 0.0 { lo[1] } else { hi[1] }]);
        let tip = [corner[0] + 10.0 + d2[0] * 2.0, corner[1] + d2[1] * 2.0];
        let tail = [tip[0] - d2[0] * 12.0, tip[1] - d2[1] * 12.0];
        let mid = [tip[0] - d2[0] * 3.0, tip[1] - d2[1] * 3.0];
        sh.cmd("layer.current", json!({"name": "DIMS"}));
        sh.cmd("pline", json!({"vertices": [
            {"p": tail, "startWidth": 0.25, "endWidth": 0.25},
            {"p": mid, "startWidth": 1.2, "endWidth": 0.0},
            {"p": tip}
        ]}));
        let nrm = [-d2[1], d2[0]];
        add_text(sh, [tail[0] + nrm[0] * 2.5 - d2[0] * 1.5, tail[1] + nrm[1] * 2.5 - d2[1] * 1.5], &aux_letter(aux), 3.5, "MC");
        return;
    }
}

fn dimension_assembly(sh: &mut Sheet, plan: &BTreeMap<String, ViewPlan>, origins: &BTreeMap<String, [f64; 2]>, s: f64) {
    for vn in ["front", "top"] {
        let Some(&o) = origins.get(vn) else { continue; };
        let p = &plan[vn];
        let view = &p.view;
        let (lo, hi) = (p.lo, p.hi);
        let hn = axis_name(v3(&view["right"])).unwrap_or("h");
        let vname = axis_name(v3(&view["up"])).unwrap_or("v");
        let vis = view["visible"].as_array().cloned().unwrap_or_default();
        let pts = ent_points(&vis);
        if pts.is_empty() { continue; }
        let left = pts.iter().copied().min_by(|a, b| a[0].total_cmp(&b[0])).unwrap();
        let right = pts.iter().copied().max_by(|a, b| a[0].total_cmp(&b[0])).unwrap();
        let bot = pts.iter().copied().min_by(|a, b| a[1].total_cmp(&b[1])).unwrap();
        let top = pts.iter().copied().max_by(|a, b| a[1].total_cmp(&b[1])).unwrap();
        let (a, b) = ([lo[0], left[1]], [hi[0], right[1]]);
        let (pa, pb) = (p_map(o, s, a), p_map(o, s, b));
        add_dim(
            sh,
            format!("{vn}.size_{hn}"),
            vn,
            "linear",
            format!("overall {hn} (bounding box of the assembly)"),
            hi[0] - lo[0],
            json!({"p1": pa, "p2": pb, "at": [(pa[0] + pb[0]) / 2.0, o[1] + s * lo[1] - GAP_DIM], "rotation": 0}),
            vec![a, b],
            None,
        );
        let (a, b) = ([bot[0], lo[1]], [top[0], hi[1]]);
        let (pa, pb) = (p_map(o, s, a), p_map(o, s, b));
        add_dim(
            sh,
            format!("{vn}.size_{vname}"),
            vn,
            "linear",
            format!("overall {vname} (bounding box of the assembly)"),
            hi[1] - lo[1],
            json!({"p1": pa, "p2": pb, "at": [o[0] + s * lo[0] - GAP_DIM, (pa[1] + pb[1]) / 2.0], "rotation": 90}),
            vec![a, b],
            None,
        );
    }
}

fn balloons_and_list(sh: &mut Sheet, d_json: &Value, plan: &BTreeMap<String, ViewPlan>, origins: &BTreeMap<String, [f64; 2]>, s: f64, paper: &str) {
    let (w_p, _h_p) = paper_size(paper).unwrap();
    let parts = d_json["parts"].as_object().unwrap();
    let insts = d_json["assembly"]["instances"].as_array().unwrap();
    let mut order: Vec<String> = Vec::new();
    for inst in insts {
        let pn = inst["part"].as_str().unwrap().to_string();
        if !order.contains(&pn) {
            order.push(pn);
        }
    }
    let mut rows: Vec<[String; 6]> = Vec::new();
    for (i, pn) in order.iter().enumerate() {
        let p = parts.get(pn);
        let q = insts.iter().filter(|x| x["part"].as_str() == Some(pn.as_str())).count();
        let mg = p.and_then(|v| v["mass_g"].as_f64()).unwrap_or(0.0);
        let mat = p.and_then(|v| v["material"].as_str()).unwrap_or("").to_string();
        rows.push([(i + 1).to_string(), pn.clone(), mat, q.to_string(), mass_text(mg), mass_text(q as f64 * mg)]);
    }
    rows.push(["".into(), "TOTAL".into(), "".into(), insts.len().to_string(), "".into(), mass_text(d_json["assembly"]["mass_g"].as_f64().unwrap_or(0.0))]);

    let cols: [(&str, f64); 6] = [("ITEM", 10.0), ("PART", 26.0), ("MATERIAL", 72.0), ("QTY", 10.0), ("MASS EACH", 31.0), ("MASS", 31.0)];
    let x0 = w_p - MARGIN - TB_W;
    let rh = 5.5;
    let y_base = MARGIN + 6.0 * TB_ROW;
    let n = rows.len() + 1;
    sh.cmd("layer.current", json!({"name": "FRAME"}));
    sh.cmd("line", json!({"points": [[x0, y_base], [x0 + TB_W, y_base], [x0 + TB_W, y_base + n as f64 * rh], [x0, y_base + n as f64 * rh]], "closed": true}));
    for k in 1..n {
        sh.cmd("line", json!({"points": [[x0, y_base + k as f64 * rh], [x0 + TB_W, y_base + k as f64 * rh]]}));
    }
    let mut x = x0;
    for &(_, cw) in &cols[..cols.len() - 1] {
        x += cw;
        sh.cmd("line", json!({"points": [[x, y_base], [x, y_base + n as f64 * rh]]}));
    }
    sh.cmd("layer.current", json!({"name": "TEXT"}));
    let mut allrows: Vec<[String; 6]> = vec![[cols[0].0.into(), cols[1].0.into(), cols[2].0.into(), cols[3].0.into(), cols[4].0.into(), cols[5].0.into()]];
    allrows.extend(rows);
    for (k, row) in allrows.iter().enumerate() {
        let yb = y_base + (n - 1 - k) as f64 * rh;
        let mut x = x0;
        for (&(_, cw), val) in cols.iter().zip(row.iter()) {
            let t = if (val.chars().count() as f64) * 2.0 * 0.8 < cw {
                val.clone()
            } else {
                let lim = ((cw / 1.6) as usize).saturating_sub(1);
                let mut s_tr: String = val.chars().take(lim).collect();
                s_tr.push('.');
                s_tr
            };
            add_text(sh, [x + 1.0, yb + 1.5], &t, 2.0, "BL");
            x += cw;
        }
    }

    let vn = if origins.contains_key("top") { "top" } else if origins.contains_key("front") { "front" } else { return; };
    let view = &plan[vn].view;
    let o = origins[vn];
    let (lo, hi) = (plan[vn].lo, plan[vn].hi);
    let mut boxes: BTreeMap<String, ([f64; 2], [f64; 2])> = BTreeMap::new();
    for inst in insts {
        let bmin = v3(&inst["bbox_min_mm"]);
        let bmax = v3(&inst["bbox_max_mm"]);
        let mut qlo = [f64::INFINITY; 2];
        let mut qhi = [f64::NEG_INFINITY; 2];
        for &a in &[bmin[0], bmax[0]] {
            for &b in &[bmin[1], bmax[1]] {
                for &c in &[bmin[2], bmax[2]] {
                    let q = proj(view, [a, b, c]);
                    qlo[0] = qlo[0].min(q[0]);
                    qlo[1] = qlo[1].min(q[1]);
                    qhi[0] = qhi[0].max(q[0]);
                    qhi[1] = qhi[1].max(q[1]);
                }
            }
        }
        boxes.insert(inst["name"].as_str().unwrap().to_string(), (qlo, qhi));
    }
    let fr = [(0.5, 0.5), (0.5, 0.25), (0.5, 0.75), (0.25, 0.5), (0.75, 0.5), (0.3, 0.3), (0.7, 0.7), (0.15, 0.5), (0.85, 0.5), (0.5, 0.1), (0.5, 0.9), (0.08, 0.08)];
    let mut targets: Vec<(usize, [f64; 2])> = Vec::new();
    for (i, pn) in order.iter().enumerate() {
        let inst = insts.iter().find(|x| x["part"].as_str() == Some(pn.as_str())).unwrap();
        let iname = inst["name"].as_str().unwrap();
        let (b0, b1) = boxes[iname];
        let mut pick = None;
        for &(fx, fy) in &fr {
            let q = [b0[0] + fx * (b1[0] - b0[0]), b0[1] + fy * (b1[1] - b0[1])];
            let clash = boxes.iter().any(|(nm, &(bb0, bb1))| {
                nm != iname
                    && !(bb0[0] <= b0[0] + 1e-9 && bb0[1] <= b0[1] + 1e-9 && bb1[0] >= b1[0] - 1e-9 && bb1[1] >= b1[1] - 1e-9)
                    && q[0] >= bb0[0] - 0.3 && q[1] >= bb0[1] - 0.3 && q[0] <= bb1[0] + 0.3 && q[1] <= bb1[1] + 0.3
            });
            if !clash {
                pick = Some(q);
                break;
            }
        }
        let q = pick.unwrap_or([(b0[0] + b1[0]) / 2.0, (b0[1] + b1[1]) / 2.0]);
        targets.push((i, p_map(o, s, q)));
    }
    targets.sort_by(|a, b| round_k(a.1[0], 1).total_cmp(&round_k(b.1[0], 1)).then(b.1[1].total_cmp(&a.1[1])));
    let nt = targets.len();
    let by = o[1] + s * hi[1] + 9.0;
    let (tx0, tx1) = (o[0] + s * lo[0], o[0] + s * hi[0]);
    for (k, &(i, pc)) in targets.iter().enumerate() {
        let bx = tx0 + (k as f64 + 0.5) * (tx1 - tx0) / nt as f64;
        let r_b = 3.5;
        let (dx, dy) = (pc[0] - bx, pc[1] - by);
        let l = dx.hypot(dy);
        let start = if l > r_b { [bx + r_b * dx / l, by + r_b * dy / l] } else { [bx, by] };
        sh.cmd("layer.current", json!({"name": "DIMS"}));
        sh.cmd("line", json!({"points": [start, pc]}));
        sh.cmd("circle", json!({"center": pc, "radius": 0.6}));
        sh.cmd("circle", json!({"center": [bx, by], "radius": r_b}));
        add_text(sh, [bx, by], &(i + 1).to_string(), 3.0, "MC");
    }
}

fn title_block(sh: &mut Sheet, paper: &str, rows: &[Vec<(&str, String, f64)>]) {
    let (w_p, _) = paper_size(paper).unwrap();
    let (x1, y0) = (w_p - MARGIN, MARGIN);
    let x0 = x1 - TB_W;
    let n = rows.len();
    sh.cmd("layer.current", json!({"name": "FRAME"}));
    sh.cmd("line", json!({"points": [[x0, y0], [x1, y0], [x1, y0 + n as f64 * TB_ROW], [x0, y0 + n as f64 * TB_ROW]], "closed": true}));
    for (i, row) in rows.iter().enumerate() {
        let yb = y0 + (n - 1 - i) as f64 * TB_ROW;
        sh.cmd("layer.current", json!({"name": "FRAME"}));
        if i > 0 {
            sh.cmd("line", json!({"points": [[x0, yb + TB_ROW], [x1, yb + TB_ROW]]}));
        }
        let mut x = x0;
        for (j, (lab, val, frac)) in row.iter().enumerate() {
            let w = TB_W * frac;
            if j > 0 {
                sh.cmd("line", json!({"points": [[x, yb], [x, yb + TB_ROW]]}));
            }
            sh.cmd("layer.current", json!({"name": "TEXT"}));
            add_text(sh, [x + 1.0, yb + TB_ROW - 2.4], lab, 1.6, "BL");
            let big = if i == 0 { 3.2 } else { 2.2 };
            add_text(sh, [x + 1.0, yb + 1.2], val, big, "BL");
            sh.cmd("layer.current", json!({"name": "FRAME"}));
            x += w;
        }
    }
}

fn third_angle_symbol(sh: &mut Sheet, x: f64, y: f64) {
    sh.cmd("layer.current", json!({"name": "FRAME"}));
    let (h, d1, d2) = (5.0, 5.0, 2.5);
    sh.cmd("line", json!({"points": [[x, y - d2 / 2.0], [x + h, y - d1 / 2.0], [x + h, y + d1 / 2.0], [x, y + d2 / 2.0]], "closed": true}));
    sh.cmd("circle", json!({"center": [x + h + 6.0, y], "radius": d1 / 2.0}));
    sh.cmd("circle", json!({"center": [x + h + 6.0, y], "radius": d2 / 2.0}));
}

fn wrap_text(t: &str, width_chars: usize) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    for w in t.split_whitespace() {
        if cur.len() + w.len() + 1 > width_chars && !cur.is_empty() {
            out.push(cur);
            cur = w.to_string();
        } else {
            if !cur.is_empty() {
                cur.push(' ');
            }
            cur.push_str(w);
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

fn wrap_notes(lines: &[String], paper: &str) -> Vec<String> {
    let (w, _) = paper_size(paper).unwrap();
    let chars = ((w - 2.0 * MARGIN - TB_W - 8.0) / (TXT * 0.9)) as usize;
    lines.iter().flat_map(|ln| wrap_text(ln, chars.max(10))).collect()
}

fn notes_height(lines: &[String]) -> f64 {
    lines.len() as f64 * TXT * 1.7 + 3.0
}

fn notes_block(sh: &mut Sheet, lines: &[String]) {
    let x0 = MARGIN + 3.0;
    let mut y = MARGIN + 3.0;
    sh.cmd("layer.current", json!({"name": "TEXT"}));
    for ln in lines.iter().rev() {
        add_text(sh, [x0, y], ln, TXT, "BL");
        y += TXT * 1.7;
    }
}

fn notes_for(obj: &Value, is_asm: bool, plan: &BTreeMap<String, ViewPlan>, s: f64, skipped: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    let st = scale_text(scale_of(s));
    if !is_asm {
        if !skipped.is_empty() {
            let bmin = v3(&obj["bbox_min_mm"]);
            let bmax = v3(&obj["bbox_max_mm"]);
            let diff = sub3(bmax, bmin);
            let v0 = &obj["views"][&skipped[0]];
            let r = v3(&v0["right"]);
            let u = v3(&v0["up"]);
            let ext0 = diff[0] * r[0].abs() + diff[1] * r[1].abs() + diff[2] * r[2].abs();
            let ext1 = diff[0] * u[0].abs() + diff[1] * u[1].abs() + diff[2] * u[2].abs();
            let (ev, ax) = if ext0 <= ext1 { (ext0, axis_name(r).unwrap_or("")) } else { (ext1, axis_name(u).unwrap_or("")) };
            let labels: Vec<String> = skipped.iter().map(|v| view_label(v)).collect();
            let dec = fmt_dec(ev, 4);
            out.push(format!(
                "THICKNESS {ev:.dec$} ({ax}, from the model's bounding box). {} VIEW{} NOT DRAWN: under {THIN_MM} mm thick at {st}.",
                labels.join(" and "),
                if skipped.len() > 1 { "S" } else { "" }
            ));
        }
        for g in thin_gaps(obj, s) {
            let dec = fmt_dec(g.gap, 4);
            if g.thickness {
                if skipped.is_empty() {
                    out.push(format!("THICKNESS {:.dec$} ({}): too thin to show at {st}.", g.gap, g.axis.unwrap_or("")));
                }
            } else {
                let faces = obj["faces"].as_array().unwrap();
                let n1 = faces.iter().find(|f| f["name"].as_str() == Some(g.face0.as_str())).map(|f| v3(&f["plane_normal"])).unwrap_or([0.0, 0.0, 1.0]);
                let mut k = 0usize;
                for i in 1..3 {
                    if n1[i].abs() > n1[k].abs() { k = i; }
                }
                let tilt = n1[k].abs().min(1.0).acos().to_degrees();
                let tdec = fmt_dec(round_k(tilt, 6), 2);
                let axc = ["x", "y", "z"][k];
                let where_ = if tilt > 1e-6 {
                    format!("its faces {tilt:.tdec$} deg off the plane square to {axc}")
                } else {
                    format!("its faces square to {axc}")
                };
                out.push(format!("SLOT {:.dec$} WIDE ({where_}): drawn as one line at {st}.", g.gap));
            }
        }
        for (vn, p) in plan {
            if p.view["kind"].as_str() == Some("auxiliary") {
                let d = v3(&p.view["dir"]);
                let mut k = 0usize;
                for i in 1..3 {
                    if d[i].abs() > d[k].abs() { k = i; }
                }
                let off = d[k].abs().min(1.0).acos().to_degrees();
                let odec = fmt_dec(round_k(off, 6), 2);
                let js: Vec<usize> = (0..3).filter(|&i| i != k && d[i].abs() > 1e-9).collect();
                let towards = if js.len() == 1 {
                    let sign = if d[js[0]] * d[k] < 0.0 { "-" } else { "+" };
                    format!(", towards {sign}{}", ["x", "y", "z"][js[0]])
                } else {
                    String::new()
                };
                out.push(format!(
                    "VIEW {} looks along the slanted hole axes, {off:.odec$} deg off {}{towards}: the holes show round. Hole positions in it are from the nearest edge of the face they pass through square.",
                    aux_letter(vn), ["x", "y", "z"][k]
                ));
            }
        }
    }
    out.push("DIMENSIONS IN mm, READ FROM THE SOLID MODEL (B-rep), NOT TYPED. TOLERANCES: NONE IN THE MODEL; DESIGNER TO ADD BEFORE MAKING.".into());
    out
}

// ---------------------------------------------------------------- run bench-draft-cli & read DXF

fn abs_path(rel: &str) -> String {
    std::env::current_dir().unwrap().join(rel).to_string_lossy().into_owned()
}

fn run_draft(draft_cli: &Path, sh: &Sheet, paper: &str, out_base: &str) {
    let (w, h) = paper_size(paper).unwrap();
    let mut args: Vec<String> = vec!["run".into(), "--metric".into()];
    for (cid, params) in &sh.cmds {
        args.push("--cmd".into());
        args.push(format!("{cid} {}", serde_json::to_string(params).unwrap()));
    }
    let pdf_p = json!({"path": abs_path(&format!("{out_base}.pdf")), "paper": paper, "landscape": true, "scale": 1, "plotArea": "window", "window": [[0, 0], [w, h]], "center": false, "offset": [0, 0], "lineweights": true});
    args.push("--cmd".into());
    args.push(format!("exportpdf {}", serde_json::to_string(&pdf_p).unwrap()));
    let png_p = json!({"path": abs_path(&format!("{out_base}.png")), "device": "CADCraft PNG", "paper": paper, "landscape": true, "scale": 1, "plotArea": "window", "window": [[0, 0], [w, h]], "center": false, "offset": [0, 0], "lineweights": true});
    args.push("--cmd".into());
    args.push(format!("plot {}", serde_json::to_string(&png_p).unwrap()));
    args.push("--save".into());
    args.push(abs_path(&format!("{out_base}.dxf")));

    let out = Command::new(draft_cli)
        .args(&args)
        .output()
        .unwrap_or_else(|e| fail(&format!("failed to run bench-draft-cli: {e}"), None));
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    let _ = std::fs::write(format!("work/{}_draft.log", sh.name), format!("{stdout}\n--- stderr ---\n{stderr}"));
    if !out.status.success() {
        let msg = stderr.trim().lines().last().or_else(|| stdout.trim().lines().last()).unwrap_or("(no message)");
        fail(&format!("the drafting engine refused sheet {:?}: {msg}", sh.name), Some("see the run's log; this is a fault of the drawing instrument, not of the model"));
    }
}

struct DxfDim {
    measurement: f64,
    p13: [f64; 2],
    p14: [f64; 2],
    p15: [f64; 2],
}

fn measure_dims(dxf_path: &str) -> BTreeMap<String, DxfDim> {
    let text = std::fs::read_to_string(dxf_path).unwrap_or_default();
    let lines: Vec<&str> = text.lines().map(str::trim).collect();
    let mut out = BTreeMap::new();
    let mut i = 0usize;
    while i + 1 < lines.len() {
        if lines[i] == "0" && lines[i + 1] == "DIMENSION" {
            let mut j = i + 2;
            let mut g: BTreeMap<&str, &str> = BTreeMap::new();
            while j + 1 < lines.len() && lines[j] != "0" {
                g.entry(lines[j]).or_insert(lines[j + 1]);
                j += 2;
            }
            let f = |k: &str| g.get(k).and_then(|v| v.parse::<f64>().ok()).unwrap_or(0.0);
            let handle = g.get("5").copied().unwrap_or("").to_string();
            out.insert(handle, DxfDim {
                measurement: f("42"),
                p13: [f("13"), f("23")],
                p14: [f("14"), f("24")],
                p15: [f("15"), f("25")],
            });
            i = j;
        } else {
            i += 2;
        }
    }
    out
}

fn match_dims(sh: &Sheet, meas: &BTreeMap<String, DxfDim>) -> Vec<Option<String>> {
    let mut out = Vec::with_capacity(sh.dims.len());
    for d in &sh.dims {
        let (cid, prm) = &sh.cmds[d.cmd_idx];
        let mut hit = None;
        for (h, m) in meas {
            let ok = match cid.as_str() {
                "dimlinear" => norm2(sub2(m.p13, v2(&prm["p1"]))) < 1e-6 && norm2(sub2(m.p14, v2(&prm["p2"]))) < 1e-6,
                "dimangular" => {
                    norm2(sub2(m.p15, v2(&prm["vertex"]))) < 1e-6
                        && norm2(sub2(m.p13, v2(&prm["p1"]))) < 1e-6
                        && norm2(sub2(m.p14, v2(&prm["p2"]))) < 1e-6
                }
                "dimradius" => {
                    let pt = v2(&prm["point"]);
                    let c = v2(&prm["center"]);
                    norm2(sub2(m.p15, pt)) < 1e-6 && (m.measurement - norm2(sub2(pt, c))).abs() <= 1e-6
                }
                "dimdiameter" => {
                    let pt = v2(&prm["point"]);
                    let c = v2(&prm["center"]);
                    norm2(sub2(m.p15, pt)) < 1e-6 && (m.measurement - 2.0 * norm2(sub2(pt, c))).abs() <= 1e-6
                }
                _ => false,
            };
            if ok {
                hit = Some(h.clone());
                break;
            }
        }
        out.push(hit);
    }
    out
}

fn dimstyle_lfac(dxf_path: &str) -> Option<f64> {
    let text = std::fs::read_to_string(dxf_path).ok()?;
    let lines: Vec<&str> = text.lines().map(str::trim).collect();
    let mut i = 0usize;
    while i + 1 < lines.len() {
        if lines[i] == "0" && lines[i + 1] == "DIMSTYLE" {
            let mut j = i + 2;
            let mut name = None;
            let mut lfac = 1.0;
            while j + 1 < lines.len() && lines[j] != "0" {
                if lines[j] == "2" { name = Some(lines[j + 1]); }
                if lines[j] == "144" {
                    if let Ok(v) = lines[j + 1].parse::<f64>() { lfac = v; }
                }
                j += 2;
            }
            if name == Some("BENCH") {
                return Some(lfac);
            }
            i = j;
        } else {
            i += 2;
        }
    }
    None
}

fn nest_insert(root: &mut Map<String, Value>, path: &str, val: Value) {
    let parts: Vec<&str> = path.split('.').collect();
    let mut cur = root;
    for p in &parts[..parts.len() - 1] {
        let entry = cur.entry((*p).to_string()).or_insert_with(|| Value::Object(Map::new()));
        if !entry.is_object() {
            *entry = Value::Object(Map::new());
        }
        cur = entry.as_object_mut().unwrap();
    }
    cur.insert(parts.last().unwrap().to_string(), val);
}

fn clean_json(v: Value) -> Value {
    match v {
        Value::Number(n) => {
            if let Some(f) = n.as_f64() {
                if n.is_f64() { finite_json(f) } else { Value::Number(n) }
            } else {
                Value::Number(n)
            }
        }
        Value::Array(a) => Value::Array(a.into_iter().map(clean_json).collect()),
        Value::Object(m) => Value::Object(m.into_iter().map(|(k, v)| (k, clean_json(v))).collect()),
        other => other,
    }
}

fn main() {
    let full_txt = std::fs::read_to_string("request.json").unwrap_or_else(|e| fail(&format!("cannot read request.json: {e}"), None));
    let full: Value = serde_json::from_str(&full_txt).unwrap_or_else(|e| fail(&format!("request.json is not JSON: {e}"), None));
    let req = full["inputs"].as_object().cloned().unwrap_or_default();

    let inst_dir = instrument_dir();
    let draft_cli = find_draft_cli(&inst_dir);
    if !draft_cli.exists() {
        fail(&format!("the drafting engine is not found ({})", draft_cli.display()), Some("build and install packs/draft (sh packs/draft/install.sh)"));
    }
    let _ = std::fs::create_dir_all("out");
    let _ = std::fs::create_dir_all("work");

    let (d_json, source) = if let Some(df) = req.get("drawing_file").and_then(Value::as_str).filter(|s| !s.is_empty()) {
        let bytes = std::fs::read(df).unwrap_or_else(|e| fail(&format!("drawing_file is not a drawing.json ({e})"), None));
        let d_val: Value = serde_json::from_slice(&bytes).unwrap_or_else(|e| fail(&format!("drawing_file is not a drawing.json ({e})"), None));
        let sha = sha256_hex(&bytes);
        let rid = req.get("source_run").and_then(Value::as_str).unwrap_or("").trim().to_string();
        if rid.is_empty() {
            fail("source_run is missing", Some("name the solid run the drawing_file came from, e.g. \"r0569\""));
        }
        let pv = full.get("provenance").and_then(|p| p.get("drawing_file")).and_then(Value::as_object);
        let rec = if let Some(pvo) = pv.filter(|o| o.get("run").and_then(Value::as_str).is_some()) {
            let p_run = pvo["run"].as_str().unwrap();
            if p_run != rid {
                fail(&format!("source_run {rid} is not the run drawing_file came from ({p_run})"), Some(&format!("pass source_run: \"{p_run}\"")));
            }
            Some(json!({
                "id": p_run,
                "instrument": pvo.get("instrument").cloned().unwrap_or(Value::Null),
                "version": pvo.get("version").cloned().unwrap_or(Value::Null),
                "time": pvo.get("time").cloned().unwrap_or(Value::Null),
                "files": {"drawing.json": pvo.get("sha256").cloned().unwrap_or(Value::Null)},
            }))
        } else {
            lab_record(&rid)
        };
        let src = match rec {
            None => json!({"run": rid, "verified": false, "why": "this run cannot see the lab's journal"}),
            Some(r) => {
                let ok = r.get("instrument").and_then(Value::as_str) == Some("solid")
                    && r.get("files").and_then(|f| f.get("drawing.json")).and_then(Value::as_str) == Some(sha.as_str());
                if !ok {
                    fail(&format!("source_run {rid} did not write this drawing_file"), None);
                }
                json!({"run": rid, "verified": true, "instrument_version": r.get("version").cloned().unwrap_or(Value::Null), "time": r.get("time").cloned().unwrap_or(Value::Null)})
            }
        };
        (d_val, src)
    } else if let Some(model) = req.get("model").filter(|v| v.is_object()) {
        let empty = json!({});
        let params = req.get("parameters").unwrap_or(&empty);
        let d_val = run_solid(&inst_dir, model, params);
        (d_val, json!({"run": Value::Null, "verified": false, "why": "model built by the solid instrument's code inside this run"}))
    } else {
        fail("nothing to draw", Some("pass drawing_file: \"@<solid run>/drawing.json\" (with source_run), or model: a solid model script"));
    };

    if !d_json.get("parts").map(Value::is_object).unwrap_or(false) || !d_json.get("assembly").map(Value::is_object).unwrap_or(false) {
        fail("drawing_file has no parts or assembly", Some("make it with the solid instrument and drawing_data: true"));
    }

    let parts = d_json["parts"].as_object().unwrap();
    let sheets_in: Vec<Value> = if let Some(arr) = req.get("sheets").and_then(Value::as_array).filter(|a| !a.is_empty()) {
        arr.clone()
    } else {
        let mut s: Vec<Value> = parts.keys().map(|p| json!({"part": p})).collect();
        if d_json["assembly"]["instances"].as_array().map(|a| a.len()).unwrap_or(0) > 1 {
            s.push(json!({"assembly": true}));
        }
        s
    };

    let date = if let Some(d) = req.get("date").and_then(Value::as_str).filter(|s| !s.is_empty()) {
        d.to_string()
    } else if let Some(t) = source.get("time") {
        if let Some(n) = t.as_f64() {
            unix_to_ymd(n as i64)
        } else if let Some(s) = t.as_str() {
            s.chars().take(10).collect()
        } else {
            String::new()
        }
    } else {
        String::new()
    };

    let model_name = d_json.get("model").and_then(Value::as_str).unwrap_or("");
    let declared = d_json.get("parameters").and_then(Value::as_object).cloned().unwrap_or_default();
    let changed: Vec<String> = req
        .get("show_parameters")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect())
        .unwrap_or_default();

    let paper_in = req.get("paper").and_then(Value::as_str).unwrap_or("auto");
    let scale_req = req.get("scale").and_then(Value::as_str).unwrap_or("auto");

    let mut readings_dims = Map::new();
    let mut dims_flat = Map::new();
    let mut drawn_flat = Map::new();
    let mut sheets_out = Map::new();
    let mut views_out = Map::new();
    let mut n_dims_total = 0usize;
    let mut worst_err = 0.0_f64;
    let mut worst_anchor = 0.0_f64;
    let mut worst_scale = 0.0_f64;
    let nsheets = sheets_in.len();

    for (si, spec) in sheets_in.iter().enumerate() {
        let Some(so) = spec.as_object() else {
            fail(&format!("sheets[{si}]: {spec}"), Some("each sheet is {\"part\": name} or {\"assembly\": true}"));
        };
        let is_asm = so.get("assembly").and_then(Value::as_bool).unwrap_or(false);
        let sname = if is_asm {
            "assembly".to_string()
        } else if let Some(pn) = so.get("part").and_then(Value::as_str) {
            if !parts.contains_key(pn) {
                fail(&format!("sheets[{si}]: part {pn:?} is not in the model"), None);
            }
            pn.to_string()
        } else {
            fail(&format!("sheets[{si}]: {spec}"), Some("each sheet is {\"part\": name} or {\"assembly\": true}"));
        };

        let obj: Value = if is_asm {
            let mut av = Map::new();
            if let Some(vo) = d_json["assembly"]["views"].as_object() {
                for k in ["front", "top", "iso"] {
                    if let Some(v) = vo.get(k) {
                        av.insert(k.into(), v.clone());
                    }
                }
            }
            json!({
                "views": av, "faces": [], "edges": [],
                "bbox_min_mm": d_json["assembly"]["bbox_min_mm"],
                "bbox_max_mm": d_json["assembly"]["bbox_max_mm"],
            })
        } else {
            parts[&sname].clone()
        };

        let scale_in = so.get("scale").and_then(Value::as_str).unwrap_or(scale_req);
        let papers: Vec<&str> = if paper_size(paper_in).is_some() { vec![paper_in] } else { vec!["A4", "A3"] };
        let cands: Vec<(i64, i64)> = if scale_in.is_empty() || scale_in == "auto" {
            SCALES.to_vec()
        } else {
            vec![parse_scale(scale_in)]
        };

        let mut best: BTreeMap<&str, ((i64, i64), f64, BTreeMap<String, ViewPlan>, Vec<String>, (BTreeMap<String, [f64; 2]>, BTreeMap<String, f64>))> = BTreeMap::new();
        let mut tried: Vec<Value> = Vec::new();
        for &paper in &papers {
            for &sc in &cands {
                let s = sc.0 as f64 / sc.1 as f64;
                let (plan, skipped) = plan_part(&obj, s, is_asm);
                let skipped_hint: Vec<String> = obj["views"]
                    .as_object()
                    .unwrap()
                    .keys()
                    .filter(|vn| !plan.contains_key(*vn) && vn.as_str() != "iso")
                    .cloned()
                    .collect();
                let nl = wrap_notes(&notes_for(&obj, is_asm, &plan, s, &skipped_hint), paper);
                let band_h = (6.0 * TB_ROW + if is_asm { (parts.len() + 2) as f64 * 5.5 } else { 0.0 }).max(notes_height(&nl) + 2.0);
                let lay = layout(&plan, s, paper, band_h);
                tried.push(json!({"paper": paper, "scale": scale_text(sc), "fits": lay.is_some()}));
                if let Some(l) = lay {
                    best.insert(paper, (sc, s, plan, skipped, l));
                    break;
                }
            }
        }
        if best.is_empty() {
            fail(&format!("sheet {sname:?} does not fit on {paper_in} at any ISO scale"), Some("choose a larger paper or a smaller scale"));
        }
        let pick = if best.len() == 2 {
            if best["A4"].0 == best["A3"].0 { "A4" } else { "A3" }
        } else {
            *best.keys().next().unwrap()
        };
        let (sc, s, plan, skipped, (org, vscale)) = best.remove(pick).unwrap();
        let (w_p, _) = paper_size(pick).unwrap();
        let mut sh = Sheet::new(&sname);
        setup_sheet(&mut sh, pick, s);

        let mut origins: BTreeMap<String, [f64; 2]> = BTreeMap::new();
        for (vn, p) in &plan {
            let Some(&og) = org.get(vn) else { continue; };
            let vs = vscale[vn];
            let dxf_v = abs_path(&format!("work/{}_{vn}.dxf", sh.name));
            write_view_dxf(&dxf_v, &p.view);
            let o = [og[0] - p.lo[0] * vs, og[1] - p.lo[1] * vs];
            sh.cmd("layer.current", json!({"name": "VISIBLE"}));
            sh.cmd("import", json!({"path": dxf_v, "at": o, "scale": vs}));
            origins.insert(vn.clone(), o);
            sh.cmd("layer.current", json!({"name": "TEXT"}));
            let mut lab = view_label(vn);
            if vn == "iso" && (vs - s).abs() > 1e-12 {
                lab.push_str(&format!(" ({})", scale_text(scale_of(vs))));
            }
            let hi_y = og[1] + (p.hi[1] - p.lo[1]) * vs;
            let mt = view_margins(p).3;
            add_text(&mut sh, [og[0], hi_y + mt - 4.5], &lab, 3.0, "BL");
        }
        if !is_asm {
            for (vn, p) in &plan {
                if let Some(&o) = origins.get(vn) {
                    dimension_part_view(&mut sh, vn, p, o, s, &obj);
                }
            }
        }
        for (vn, p) in &plan {
            if origins.contains_key(vn) && p.view["kind"].as_str() == Some("auxiliary") {
                view_arrow(&mut sh, &plan, &origins, s, vn);
            }
        }
        if is_asm {
            dimension_assembly(&mut sh, &plan, &origins, s);
            balloons_and_list(&mut sh, &d_json, &plan, &origins, s, pick);
        }
        let nl = wrap_notes(&notes_for(&obj, is_asm, &plan, s, &skipped), pick);
        notes_block(&mut sh, &nl);

        let (title, mat, mass) = if is_asm {
            (format!("{model_name} - ASSEMBLY"), "see parts list".into(), mass_text(d_json["assembly"]["mass_g"].as_f64().unwrap_or(0.0)))
        } else {
            let m_s = obj["material"].as_str().filter(|s| !s.is_empty()).unwrap_or("not given");
            let rho = obj["density_g_cm3"].as_f64().unwrap_or(0.0);
            let cnt = obj["count"].as_u64().unwrap_or(1);
            let mg = obj["mass_g"].as_f64().unwrap_or(0.0);
            let m_txt = if cnt > 1 { format!("{} each, {cnt} off", mass_text(mg)) } else { mass_text(mg) };
            (format!("{}  ({model_name})", sname.to_uppercase()), format!("{m_s}  ({} g/cm3)", fmt_g4(rho)), m_txt)
        };
        let par_parts: Vec<String> = changed
            .iter()
            .filter_map(|k| declared.get(k).and_then(Value::as_f64).map(|v| format!("{k} = {}", fmt_g4(v))))
            .collect();
        let par_txt = if par_parts.is_empty() { "as declared".into() } else { par_parts.join(", ") };
        let src_txt = if let Some(r) = source.get("run").and_then(Value::as_str) {
            let ver = source.get("verified").and_then(Value::as_bool).unwrap_or(false);
            format!("solid run {r}{}", if ver { " (checked)" } else { " (not checked)" })
        } else {
            "solid code run inside this drawing run".into()
        };
        let rows = vec![
            vec![(if is_asm { "ASSEMBLY" } else { "PART" }, title, 1.0)],
            vec![("MATERIAL", mat, 0.62), ("MASS (MODEL)", mass, 0.38)],
            vec![("SCALE", scale_text(sc), 0.2), ("UNITS", "mm".into(), 0.15), ("PROJECTION", "third angle".into(), 0.3), ("PAPER", format!("{pick} landscape"), 0.35)],
            vec![("PARAMETERS", par_txt, 1.0)],
            vec![("MADE FROM", src_txt, 0.62), ("DATE", if date.is_empty() { "-".into() } else { date.clone() }, 0.38)],
            vec![("DRAWN BY", format!("Bench drawing {VERSION} (draft engine)"), 0.62), ("SHEET", format!("{} of {nsheets}", si + 1), 0.38)],
        ];
        title_block(&mut sh, pick, &rows);
        third_angle_symbol(&mut sh, w_p - MARGIN - TB_W - 22.0, MARGIN + 6.0 * TB_ROW - 9.0);

        let base = format!("out/{:02}_{sname}", si + 1);
        run_draft(&draft_cli, &sh, pick, &base);
        let dxf_abs = abs_path(&format!("{base}.dxf"));
        let meas = measure_dims(&dxf_abs);
        let dim_handles = match_dims(&sh, &meas);
        let lfac = dimstyle_lfac(&dxf_abs).unwrap_or(1.0 / s);

        let mut sheet_dims = Map::new();
        for (d, h_opt) in sh.dims.iter().zip(dim_handles.iter()) {
            let Some(h) = h_opt else {
                fail(&format!("sheet {sname}: dimension {} is missing from the DXF the engine wrote", d.key), Some("a fault of the drawing instrument"));
            };
            let m = &meas[h];
            let (drawn, printed_v) = if d.kind == "angle" {
                let deg = m.measurement.to_degrees();
                (deg, deg)
            } else {
                (m.measurement, m.measurement * lfac)
            };
            let err = (printed_v - d.model).abs();
            let rel = err / d.model.abs().max(1e-12);
            worst_err = worst_err.max(rel);
            if d.kind != "angle" && printed_v != 0.0 {
                worst_scale = worst_scale.max((drawn / printed_v - s).abs() / s);
            }
            let view = &plan[&d.view].view;
            let mut pic = view["visible"].as_array().cloned().unwrap_or_default();
            pic.extend(view["hidden"].as_array().cloned().unwrap_or_default());
            let mut anchor = 0.0_f64;
            for (qi, &q) in d.anchors.iter().enumerate() {
                let centre = d.kind == "diameter" || (d.kind == "linear" && d.what.starts_with("hole") && qi == 1);
                anchor = anchor.max(dist_to_picture(q, &pic, centre));
            }
            worst_anchor = worst_anchor.max(anchor);
            let prefix = match d.kind.as_str() { "diameter" => "Ø", "radius" => "R", _ => "" };
            let suffix = if d.kind == "angle" { "°" } else { "" };
            let txt = format!("{prefix}{}{suffix}", fmt_text(printed_v, d.dec));
            let row = json!({
                "sheet": sname, "view": d.view, "key": d.key, "kind": d.kind, "what": d.what,
                "model": d.model, "drawn_mm": if d.kind != "angle" { json!(drawn) } else { Value::Null },
                "printed": printed_v, "text": txt, "error": err, "anchor_offset_mm": anchor, "handle": h
            });
            n_dims_total += 1;
            nest_insert(&mut sheet_dims, &d.key, json!(printed_v));
            dims_flat.insert(format!("{sname} {}", d.key.replace('.', " ")), row);
            nest_insert(&mut drawn_flat, &format!("{sname}.{}", d.key), json!(drawn));
        }
        readings_dims.insert(sname.clone(), Value::Object(sheet_dims));
        let drawn_views: Vec<String> = plan.keys().filter(|vn| origins.contains_key(*vn)).cloned().collect();
        let base_name = format!("{:02}_{sname}", si + 1);
        sheets_out.insert(
            sname.clone(),
            json!({
                "name": sname, "paper": pick, "scale": scale_text(sc), "scale_factor": s, "dimlfac": lfac,
                "n_dimensions": sh.dims.len(), "views": drawn_views, "skipped_views": skipped,
                "mass_g": if is_asm { d_json["assembly"]["mass_g"].as_f64().unwrap_or(0.0) } else { obj["mass_g"].as_f64().unwrap_or(0.0) },
                "pdf": format!("{base_name}.pdf"), "png": format!("{base_name}.png"), "dxf": format!("{base_name}.dxf"),
                "fits_tried": tried, "notes": nl,
            }),
        );
        let mut sv = Map::new();
        for (vn, p) in &plan {
            sv.insert(vn.clone(), json!({"n_visible": p.view["n_visible"], "n_hidden": p.view["n_hidden"]}));
        }
        views_out.insert(sname.clone(), Value::Object(sv));
    }

    let ok = worst_err <= 1e-9 && worst_anchor <= ANCHOR_TOL_MM;
    let warnings = if ok {
        vec![]
    } else {
        vec![format!("largest dimension error {worst_err:.3e} (relative), largest anchor offset {worst_anchor:.3e} mm")]
    };
    let values = json!({
        "dims": readings_dims,
        "dimensions": dims_flat,
        "drawn": drawn_flat,
        "max_dim_error": worst_err,
        "anchor_offset_max_mm": worst_anchor,
        "scale_check_max_rel": worst_scale,
        "sheets": sheets_out,
        "views": views_out,
        "n_sheets": sheets_out.len(),
        "n_dimensions": n_dims_total,
        "source": source,
        "model": model_name,
        "parameters": declared,
        "all_ok": ok,
        "warnings": warnings,
    });
    done(clean_json(values));
}
