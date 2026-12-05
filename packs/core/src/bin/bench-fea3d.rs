#![forbid(unsafe_code)]

use bench_protocol::{Request, done, fail, out};
use bench_scene::{Legend, Lines, Mesh, Rgb, Scene, band_color};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::f64::consts::PI;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::Command;

/// A relative change, or a reaction against the load, at or below this is rounding noise.
const ROUNDING: f64 = 1e-9;
const TOLERANCE: f64 = 0.02;
const SINGULAR_SLOPE: f64 = 0.1;
const SHRINKING: f64 = 0.6;
const LEVELS: [f64; 2] = [0.5, 0.25];
const WINDOW: f64 = 1.5;
const READ_RADIUS: f64 = 1.0;
const NEAR_SUPPORT: f64 = 1.5;
const MAX_NODES_CHECK: usize = 400_000;

struct InputError {
    error: String,
    hint: Option<String>,
}

impl InputError {
    fn new(error: impl Into<String>, hint: Option<&str>) -> Self {
        Self { error: error.into(), hint: hint.map(String::from) }
    }
}

type Res<T> = Result<T, InputError>;

// ---------------------------------------------------------------------------------------------
// Small vector / 3x3 matrix helpers

fn add3(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

fn sub3(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn scale3(a: [f64; 3], s: f64) -> [f64; 3] {
    [a[0] * s, a[1] * s, a[2] * s]
}

fn dot3(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross3(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

fn norm3(a: [f64; 3]) -> f64 {
    dot3(a, a).sqrt()
}

fn dist2_3(a: [f64; 3], b: [f64; 3]) -> f64 {
    let d = sub3(a, b);
    dot3(d, d)
}

fn det3(m: [[f64; 3]; 3]) -> f64 {
    m[0][0] * (m[1][1] * m[2][2] - m[1][2] * m[2][1])
        - m[0][1] * (m[1][0] * m[2][2] - m[1][2] * m[2][0])
        + m[0][2] * (m[1][0] * m[2][1] - m[1][1] * m[2][0])
}

fn inv3(m: [[f64; 3]; 3]) -> Option<[[f64; 3]; 3]> {
    let d = det3(m);
    if d.abs() < 1e-300 {
        return None;
    }
    let inv_d = 1.0 / d;
    Some([
        [
            (m[1][1] * m[2][2] - m[1][2] * m[2][1]) * inv_d,
            (m[0][2] * m[2][1] - m[0][1] * m[2][2]) * inv_d,
            (m[0][1] * m[1][2] - m[0][2] * m[1][1]) * inv_d,
        ],
        [
            (m[1][2] * m[2][0] - m[1][0] * m[2][2]) * inv_d,
            (m[0][0] * m[2][2] - m[0][2] * m[2][0]) * inv_d,
            (m[0][2] * m[1][0] - m[0][0] * m[1][2]) * inv_d,
        ],
        [
            (m[1][0] * m[2][1] - m[1][1] * m[2][0]) * inv_d,
            (m[0][1] * m[2][0] - m[0][0] * m[2][1]) * inv_d,
            (m[0][0] * m[1][1] - m[0][1] * m[1][0]) * inv_d,
        ],
    ])
}

fn mat3_mul_vec(m: [[f64; 3]; 3], v: [f64; 3]) -> [f64; 3] {
    [
        m[0][0] * v[0] + m[0][1] * v[1] + m[0][2] * v[2],
        m[1][0] * v[0] + m[1][1] * v[1] + m[1][2] * v[2],
        m[2][0] * v[0] + m[2][1] * v[1] + m[2][2] * v[2],
    ]
}

fn mat3_t_mul_vec(m: [[f64; 3]; 3], v: [f64; 3]) -> [f64; 3] {
    [
        m[0][0] * v[0] + m[1][0] * v[1] + m[2][0] * v[2],
        m[0][1] * v[0] + m[1][1] * v[1] + m[2][1] * v[2],
        m[0][2] * v[0] + m[1][2] * v[1] + m[2][2] * v[2],
    ]
}

fn mat3_mul(a: [[f64; 3]; 3], b: [[f64; 3]; 3]) -> [[f64; 3]; 3] {
    let mut c = [[0.0; 3]; 3];
    for i in 0..3 {
        for j in 0..3 {
            c[i][j] = a[i][0] * b[0][j] + a[i][1] * b[1][j] + a[i][2] * b[2][j];
        }
    }
    c
}

fn mat3_mul_t(a: [[f64; 3]; 3], b: [[f64; 3]; 3]) -> [[f64; 3]; 3] {
    let mut c = [[0.0; 3]; 3];
    for i in 0..3 {
        for j in 0..3 {
            c[i][j] = a[i][0] * b[j][0] + a[i][1] * b[j][1] + a[i][2] * b[j][2];
        }
    }
    c
}

fn mat3_sub(a: [[f64; 3]; 3], b: [[f64; 3]; 3]) -> [[f64; 3]; 3] {
    [
        [a[0][0] - b[0][0], a[0][1] - b[0][1], a[0][2] - b[0][2]],
        [a[1][0] - b[1][0], a[1][1] - b[1][1], a[1][2] - b[1][2]],
        [a[2][0] - b[2][0], a[2][1] - b[2][1], a[2][2] - b[2][2]],
    ]
}

fn mat3_add(a: [[f64; 3]; 3], b: [[f64; 3]; 3]) -> [[f64; 3]; 3] {
    [
        [a[0][0] + b[0][0], a[0][1] + b[0][1], a[0][2] + b[0][2]],
        [a[1][0] + b[1][0], a[1][1] + b[1][1], a[1][2] + b[1][2]],
        [a[2][0] + b[2][0], a[2][1] + b[2][1], a[2][2] + b[2][2]],
    ]
}

fn mat3_is_spd(m: [[f64; 3]; 3]) -> bool {
    let a00 = m[0][0];
    if a00 <= 0.0 || !a00.is_finite() {
        return false;
    }
    let l00 = a00.sqrt();
    let l10 = m[1][0] / l00;
    let l20 = m[2][0] / l00;
    let d11 = m[1][1] - l10 * l10;
    if d11 <= 0.0 || !d11.is_finite() {
        return false;
    }
    let l11 = d11.sqrt();
    let l21 = (m[2][1] - l20 * l10) / l11;
    let d22 = m[2][2] - l20 * l20 - l21 * l21;
    d22 > 0.0 && d22.is_finite()
}

fn frob3(m: [[f64; 3]; 3]) -> f64 {
    let mut s = 0.0;
    for r in &m {
        for &v in r {
            s += v * v;
        }
    }
    s.sqrt()
}

// ---------------------------------------------------------------------------------------------
// Input parsing helpers

fn pos(v: Option<&Value>, name: &str) -> Res<f64> {
    let x = v
        .and_then(Value::as_f64)
        .ok_or_else(|| InputError::new(format!("{name} must be a number, got {v:?}"), None))?;
    if !x.is_finite() || x <= 0.0 {
        return Err(InputError::new(format!("{name} must be a positive number, got {x}"), None));
    }
    Ok(x)
}

fn point3(v: Option<&Value>, name: &str) -> Res<[f64; 3]> {
    let arr = v
        .and_then(Value::as_array)
        .ok_or_else(|| InputError::new(format!("{name} must be a list of 3 numbers"), None))?;
    if arr.len() != 3 {
        return Err(InputError::new(format!("{name} must be a list of 3 numbers"), None));
    }
    let mut out = [0.0; 3];
    for i in 0..3 {
        let x = arr[i]
            .as_f64()
            .filter(|x| x.is_finite())
            .ok_or_else(|| InputError::new(format!("{name} must be a list of 3 finite numbers"), None))?;
        out[i] = x;
    }
    Ok(out)
}

fn point2(v: Option<&Value>, name: &str) -> Res<[f64; 2]> {
    let arr = v
        .and_then(Value::as_array)
        .ok_or_else(|| InputError::new(format!("{name} must be a list of 2 numbers"), None))?;
    if arr.len() != 2 {
        return Err(InputError::new(format!("{name} must be a list of 2 numbers"), None));
    }
    let x = arr[0]
        .as_f64()
        .filter(|x| x.is_finite())
        .ok_or_else(|| InputError::new(format!("{name} must be a list of 2 finite numbers"), None))?;
    let y = arr[1]
        .as_f64()
        .filter(|x| x.is_finite())
        .ok_or_else(|| InputError::new(format!("{name} must be a list of 2 finite numbers"), None))?;
    Ok([x, y])
}

fn point2_or_3(v: Option<&Value>, name: &str) -> Res<[f64; 3]> {
    let arr = v
        .and_then(Value::as_array)
        .ok_or_else(|| InputError::new(format!("{name} must be a list of 2 or 3 numbers"), None))?;
    if arr.len() == 2 {
        let p = point2(v, name)?;
        Ok([p[0], p[1], 0.0])
    } else if arr.len() == 3 {
        point3(v, name)
    } else {
        Err(InputError::new(format!("{name} must be a list of 2 or 3 numbers"), None))
    }
}

fn axis_vec(v: Option<&Value>, name: &str) -> Res<[f64; 3]> {
    match v {
        None => Ok([0.0, 0.0, 1.0]),
        Some(Value::String(s)) => match s.as_str() {
            "x" => Ok([1.0, 0.0, 0.0]),
            "y" => Ok([0.0, 1.0, 0.0]),
            "z" => Ok([0.0, 0.0, 1.0]),
            _ => Err(InputError::new(
                format!("{name}: axis '{s}' is not x, y or z"),
                Some("give \"x\", \"y\", \"z\" or a vector [ax, ay, az]"),
            )),
        },
        Some(other) => {
            let p = point3(Some(other), name)?;
            let n = norm3(p);
            if n == 0.0 {
                return Err(InputError::new(format!("{name}: axis is a zero vector"), None));
            }
            Ok(scale3(p, 1.0 / n))
        }
    }
}

fn finite_or_null(x: f64) -> Value {
    if x.is_finite() { json!(x) } else { Value::Null }
}

fn fmt_g9(v: f64) -> String {
    if v == 0.0 {
        return "0".into();
    }
    let av = v.abs();
    if !(1e-4..1e9).contains(&av) {
        let s = format!("{v:.8e}");
        if let Some((m, e)) = s.split_once('e') {
            let m = m.trim_end_matches('0').trim_end_matches('.');
            return format!("{m}e{e}");
        }
        s
    } else {
        let digits = (9 - (av.log10().floor() as i32) - 1).max(0) as usize;
        let s = format!("{v:.digits$}");
        if s.contains('.') {
            s.trim_end_matches('0').trim_end_matches('.').to_string()
        } else {
            s
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Geometry (.geo generator) & Gmsh runner

fn geo_escape_path(p: &Path) -> String {
    p.to_string_lossy().replace('\\', "\\\\").replace('"', "\\\"")
}

fn build_part_geo(part: &Value, step_path: Option<&str>, samples_dir: &Path) -> Res<String> {
    let mut g = String::new();
    let _ = writeln!(g, "SetFactory(\"OpenCASCADE\");");
    let kind = part.get("kind").and_then(Value::as_str).unwrap_or("");
    match kind {
        "box" => {
            let size = point3(part.get("size"), "part.size")?;
            if size[0] <= 0.0 || size[1] <= 0.0 || size[2] <= 0.0 {
                return Err(InputError::new("part.size must be three positive lengths", None));
            }
            let o = match part.get("origin") {
                Some(v) => point3(Some(v), "part.origin")?,
                None => [0.0, 0.0, 0.0],
            };
            let _ = writeln!(
                g,
                "Box(1) = {{{}, {}, {}, {}, {}, {}}};",
                o[0], o[1], o[2], size[0], size[1], size[2]
            );
        }
        "cylinder" | "tube" => {
            let len = pos(part.get("length"), "part.length")?;
            let ax = axis_vec(part.get("axis"), "part.axis")?;
            let base = match part.get("base") {
                Some(v) => point3(Some(v), "part.base")?,
                None => [0.0, 0.0, 0.0],
            };
            let ang_deg = part.get("angle_deg").and_then(Value::as_f64).unwrap_or(360.0);
            let ang = ang_deg.to_radians();
            if !(ang > 0.0 && ang <= 2.0 * PI + 1e-12) {
                return Err(InputError::new(
                    format!("part.angle_deg must be in (0, 360], got {ang_deg}"),
                    Some("a quarter model is 90"),
                ));
            }
            let full = ang >= 2.0 * PI - 1e-12;
            let d = scale3(ax, len);
            if kind == "cylinder" {
                let r = pos(part.get("radius"), "part.radius")?;
                if full {
                    let _ = writeln!(
                        g,
                        "Cylinder(1) = {{{}, {}, {}, {}, {}, {}, {}}};",
                        base[0], base[1], base[2], d[0], d[1], d[2], r
                    );
                } else {
                    let _ = writeln!(
                        g,
                        "Cylinder(1) = {{{}, {}, {}, {}, {}, {}, {}, {}}};",
                        base[0], base[1], base[2], d[0], d[1], d[2], r, ang
                    );
                }
            } else {
                let ri = pos(part.get("inner_radius"), "part.inner_radius")?;
                let ro = pos(part.get("outer_radius"), "part.outer_radius")?;
                if ri >= ro {
                    return Err(InputError::new(
                        format!("part.inner_radius ({ri}) must be smaller than part.outer_radius ({ro})"),
                        None,
                    ));
                }
                if full {
                    let _ = writeln!(
                        g,
                        "Cylinder(1) = {{{}, {}, {}, {}, {}, {}, {}}};",
                        base[0], base[1], base[2], d[0], d[1], d[2], ro
                    );
                    let _ = writeln!(
                        g,
                        "Cylinder(2) = {{{}, {}, {}, {}, {}, {}, {}}};",
                        base[0], base[1], base[2], d[0], d[1], d[2], ri
                    );
                } else {
                    let _ = writeln!(
                        g,
                        "Cylinder(1) = {{{}, {}, {}, {}, {}, {}, {}, {}}};",
                        base[0], base[1], base[2], d[0], d[1], d[2], ro, ang
                    );
                    let _ = writeln!(
                        g,
                        "Cylinder(2) = {{{}, {}, {}, {}, {}, {}, {}, {}}};",
                        base[0], base[1], base[2], d[0], d[1], d[2], ri, ang
                    );
                }
                let _ = writeln!(g, "BooleanDifference{{ Volume{{1}}; Delete; }}{{ Volume{{2}}; Delete; }}");
            }
        }
        "extrude" => {
            let t = pos(part.get("thickness"), "part.thickness")?;
            let z0 = part.get("z0").and_then(Value::as_f64).unwrap_or(-t / 2.0);
            let outline = part
                .get("outline")
                .and_then(Value::as_array)
                .ok_or_else(|| InputError::new("part.outline must be a list of at least 3 points [x, y]", None))?;
            if outline.len() < 3 {
                return Err(InputError::new("part.outline must be a list of at least 3 points [x, y]", None));
            }
            let mut pts = Vec::with_capacity(outline.len());
            for (i, p) in outline.iter().enumerate() {
                pts.push(point2(Some(p), &format!("part.outline[{i}]"))?);
            }
            let n = pts.len();
            for (i, p) in pts.iter().enumerate() {
                let _ = writeln!(g, "Point({}) = {{{}, {}, {}}};", i + 1, p[0], p[1], z0);
            }
            for i in 0..n {
                let _ = writeln!(g, "Line({}) = {{{}, {}}};", i + 1, i + 1, (i + 1) % n + 1);
            }
            let line_list: Vec<String> = (1..=n).map(|i| i.to_string()).collect();
            let _ = writeln!(g, "Curve Loop(1) = {{{}}};", line_list.join(", "));
            let _ = writeln!(g, "Plane Surface(1) = {{1}};");
            let _ = writeln!(g, "ext_out[] = Extrude {{0, 0, {}}} {{ Surface{{1}}; }};", t);
            if let Some(fillets) = part.get("fillets").and_then(Value::as_array) {
                for (i, f) in fillets.iter().enumerate() {
                    let at = point2(f.get("at"), &format!("part.fillets[{i}].at"))?;
                    let r = pos(f.get("radius"), &format!("part.fillets[{i}].radius"))?;
                    let found = pts.iter().any(|p| (p[0] - at[0]).abs() < 1e-6 && (p[1] - at[1]).abs() < 1e-6);
                    if !found {
                        return Err(InputError::new(
                            format!("part.fillets[{i}]: no outline corner at {:?}", f.get("at")),
                            Some("give a corner of the outline exactly"),
                        ));
                    }
                    let eps = 1e-5;
                    let _ = writeln!(g, "fv_{i}[] = Volume{{:}};");
                    let _ = writeln!(
                        g,
                        "fe_{i}[] = Curve In BoundingBox {{{}, {}, {}, {}, {}, {}}};",
                        at[0] - eps,
                        at[1] - eps,
                        z0 - 0.1 * t,
                        at[0] + eps,
                        at[1] + eps,
                        z0 + 1.1 * t
                    );
                    let _ = writeln!(g, "Fillet{{fv_{i}[]}}{{fe_{i}[]}}{{{}}}", r);
                }
            }
            if let Some(holes) = part.get("holes").and_then(Value::as_array) {
                if !holes.is_empty() {
                    let mut htags = Vec::with_capacity(holes.len());
                    for (i, h) in holes.iter().enumerate() {
                        let c = point2(h.get("center"), &format!("part.holes[{i}].center"))?;
                        let r = pos(h.get("radius"), &format!("part.holes[{i}].radius"))?;
                        let tag = 10000 + i;
                        htags.push(tag.to_string());
                        let _ = writeln!(
                            g,
                            "Cylinder({tag}) = {{{}, {}, {}, 0, 0, {}, {}}};",
                            c[0],
                            c[1],
                            z0 - t,
                            3.0 * t,
                            r
                        );
                    }
                    let hlist = htags.join(", ");
                    let _ = writeln!(g, "hv[] = Volume{{:}};");
                    let _ = writeln!(g, "hv[] -= {{{hlist}}};");
                    let _ = writeln!(g, "BooleanDifference{{ Volume{{hv[]}}; Delete; }}{{ Volume{{{hlist}}}; Delete; }}");
                }
            }
        }
        "step" => {
            let path = if let Some(sample) = part.get("sample").and_then(Value::as_str) {
                let p = samples_dir.join(sample);
                if sample.contains('/') || sample.contains("..") || !p.exists() {
                    let mut have = Vec::new();
                    if let Ok(rd) = std::fs::read_dir(samples_dir) {
                        for e in rd.flatten() {
                            if let Some(s) = e.file_name().to_str() {
                                have.push(s.to_string());
                            }
                        }
                    }
                    have.sort();
                    return Err(InputError::new(
                        format!("part.sample '{sample}' is not one of the instrument's samples"),
                        Some(&format!("samples: {}", have.join(", "))),
                    ));
                }
                p
            } else if let Some(sp) = step_path {
                PathBuf::from(sp)
            } else {
                return Err(InputError::new(
                    "part.kind is \"step\" but no STEP file was given",
                    Some("pass step=\"@<run>/<file>.step\" (bring a file in with bench import)"),
                ));
            };
            let abs = std::fs::canonicalize(&path).unwrap_or(path);
            let _ = writeln!(g, "Geometry.OCCTargetUnit = \"MM\";");
            let _ = writeln!(g, "sv() = ShapeFromFile(\"{}\");", geo_escape_path(&abs));
            let _ = writeln!(g, "vols[] = Volume{{:}};");
            let _ = writeln!(g, "If (#vols[] > 1)");
            let _ = writeln!(g, "  BooleanFragments{{ Volume{{vols[]}}; Delete; }}{{}}");
            let _ = writeln!(g, "EndIf");
        }
        _ => {
            return Err(InputError::new(
                format!("part.kind '{kind}' is not known"),
                Some("use box, cylinder, tube, extrude or step"),
            ));
        }
    }
    Ok(g)
}

#[derive(Clone)]
struct RefinementBall {
    center: [f64; 3],
    radius: f64,
    size: f64,
}

struct MeshData {
    coords: Vec<[f64; 3]>,
    tet10: Vec<[usize; 10]>,
    quality: Vec<f64>,
    faces: BTreeMap<i64, Vec<[usize; 6]>>,
    face_nodes: BTreeMap<i64, Vec<[f64; 3]>>,
    edges: Vec<[usize; 3]>,
    bbox: [[f64; 3]; 2],
}

fn run_gmsh_mesh(
    gmsh_bin: &Path,
    part_geo: &str,
    h: f64,
    curve_elements: f64,
    balls: &[RefinementBall],
    tmp_dir: &Path,
) -> Res<MeshData> {
    std::fs::create_dir_all(tmp_dir)
        .map_err(|e| InputError::new(format!("cannot create temp dir: {e}"), None))?;
    let geo_path = tmp_dir.join("part.geo");
    let msh_path = tmp_dir.join("part.msh");

    let mut script = String::from(part_geo);
    let _ = writeln!(script, "General.Terminal = 0;");
    let _ = writeln!(script, "General.NumThreads = 1;");
    let _ = writeln!(script, "Mesh.MaxNumThreads3D = 1;");
    let _ = writeln!(script, "Mesh.MeshSizeMax = {};", h);
    let _ = writeln!(script, "Mesh.MeshSizeMin = 0;");
    let _ = writeln!(script, "Mesh.MeshSizeFromCurvature = {};", curve_elements);
    let _ = writeln!(script, "Mesh.ElementOrder = 2;");
    let _ = writeln!(script, "Mesh.HighOrderOptimize = 1;");
    let _ = writeln!(script, "Mesh.Algorithm3D = 1;");
    let _ = writeln!(script, "Mesh.Optimize = 1;");
    let _ = writeln!(script, "Mesh.RandomSeed = 1;");
    let _ = writeln!(script, "Mesh.SaveAll = 1;");

    if !balls.is_empty() {
        let mut fids = Vec::with_capacity(balls.len());
        for (i, b) in balls.iter().enumerate() {
            let fid = i + 1;
            fids.push(fid.to_string());
            let _ = writeln!(script, "Field[{fid}] = Ball;");
            let _ = writeln!(script, "Field[{fid}].Radius = {};", b.radius);
            let _ = writeln!(script, "Field[{fid}].Thickness = {};", b.radius);
            let _ = writeln!(script, "Field[{fid}].VIn = {};", b.size);
            let _ = writeln!(script, "Field[{fid}].VOut = {};", h);
            let _ = writeln!(script, "Field[{fid}].XCenter = {};", b.center[0]);
            let _ = writeln!(script, "Field[{fid}].YCenter = {};", b.center[1]);
            let _ = writeln!(script, "Field[{fid}].ZCenter = {};", b.center[2]);
        }
        let mid = balls.len() + 1;
        let _ = writeln!(script, "Field[{mid}] = Min;");
        let _ = writeln!(script, "Field[{mid}].FieldsList = {{{}}};", fids.join(", "));
        let _ = writeln!(script, "Background Field = {mid};");
    }

    std::fs::write(&geo_path, &script)
        .map_err(|e| InputError::new(format!("cannot write .geo file: {e}"), None))?;

    let output = Command::new(gmsh_bin)
        .args(["-v", "0", "-3", "-order", "2", "-format", "msh2", "-o"])
        .arg(&msh_path)
        .arg(&geo_path)
        .output()
        .map_err(|e| InputError::new(format!("failed to run gmsh: {e}"), None))?;

    if !output.status.success() || !msh_path.exists() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let stdout = String::from_utf8_lossy(&output.stdout);
        return Err(InputError::new(
            format!("gmsh meshing failed: {} {}", stderr.trim(), stdout.trim()),
            Some("check the part is a valid solid and mesh_size is sensible"),
        ));
    }

    let text = std::fs::read_to_string(&msh_path)
        .map_err(|e| InputError::new(format!("cannot read msh file: {e}"), None))?;
    parse_msh2(&text)
}

fn export_step(gmsh_bin: &Path, part_geo: &str, tmp_dir: &Path, out_path: &Path) -> Res<()> {
    std::fs::create_dir_all(tmp_dir)
        .map_err(|e| InputError::new(format!("cannot create temp dir: {e}"), None))?;
    let geo_path = tmp_dir.join("export.geo");
    std::fs::write(&geo_path, part_geo)
        .map_err(|e| InputError::new(format!("cannot write export.geo: {e}"), None))?;
    let output = Command::new(gmsh_bin)
        .args(["-v", "0", "-0", "-o"])
        .arg(out_path)
        .arg(&geo_path)
        .output()
        .map_err(|e| InputError::new(format!("failed to run gmsh for STEP export: {e}"), None))?;
    if !output.status.success() || !out_path.exists() {
        return Err(InputError::new("gmsh STEP export failed", None));
    }
    // Pin FILE_NAME timestamp for deterministic replay.
    if let Ok(txt) = std::fs::read_to_string(out_path) {
        if let Some(pos) = txt.find("FILE_NAME('") {
            let after_open = pos + "FILE_NAME('".len();
            if let Some(end_name_rel) = txt[after_open..].find("','") {
                let ts_start = after_open + end_name_rel + 3;
                if let Some(ts_end_rel) = txt[ts_start..].find('\'') {
                    let ts_end = ts_start + ts_end_rel;
                    let mut pinned = String::with_capacity(txt.len());
                    pinned.push_str(&txt[..ts_start]);
                    pinned.push_str("2000-01-01T00:00:00");
                    pinned.push_str(&txt[ts_end..]);
                    let _ = std::fs::write(out_path, pinned);
                }
            }
        }
    }
    Ok(())
}

fn parse_msh2(text: &str) -> Res<MeshData> {
    let mut lines = text.lines();
    let mut raw_coords: Vec<[f64; 3]> = Vec::new();
    let mut tag_to_raw: HashMap<usize, usize> = HashMap::new();
    let mut raw_tets: Vec<[usize; 10]> = Vec::new();
    let mut raw_faces: BTreeMap<i64, Vec<[usize; 6]>> = BTreeMap::new();
    let mut raw_edges: Vec<[usize; 3]> = Vec::new();

    while let Some(line) = lines.next() {
        let l = line.trim();
        if l == "$Nodes" {
            let n: usize = lines
                .next()
                .and_then(|s| s.trim().parse().ok())
                .ok_or_else(|| InputError::new("malformed $Nodes section in msh", None))?;
            raw_coords.reserve(n);
            tag_to_raw.reserve(n);
            for _ in 0..n {
                let nl = lines.next().ok_or_else(|| InputError::new("unexpected EOF in $Nodes", None))?;
                let mut it = nl.split_whitespace();
                let tag: usize = it.next().and_then(|s| s.parse().ok()).unwrap_or(0);
                let x: f64 = it.next().and_then(|s| s.parse().ok()).unwrap_or(0.0);
                let y: f64 = it.next().and_then(|s| s.parse().ok()).unwrap_or(0.0);
                let z: f64 = it.next().and_then(|s| s.parse().ok()).unwrap_or(0.0);
                let idx = raw_coords.len();
                tag_to_raw.insert(tag, idx);
                raw_coords.push([x, y, z]);
            }
        } else if l == "$Elements" {
            let m: usize = lines
                .next()
                .and_then(|s| s.trim().parse().ok())
                .ok_or_else(|| InputError::new("malformed $Elements section in msh", None))?;
            for _ in 0..m {
                let el = lines.next().ok_or_else(|| InputError::new("unexpected EOF in $Elements", None))?;
                let toks: Vec<&str> = el.split_whitespace().collect();
                if toks.len() < 3 {
                    continue;
                }
                let etype: usize = toks[1].parse().unwrap_or(0);
                let ntags: usize = toks[2].parse().unwrap_or(0);
                let geom_tag: i64 = if ntags >= 2 { toks[4].parse().unwrap_or(0) } else { 0 };
                let node_start = 3 + ntags;
                match etype {
                    11 => {
                        if toks.len() < node_start + 10 {
                            continue;
                        }
                        let mut nd = [0usize; 10];
                        for k in 0..10 {
                            let tag: usize = toks[node_start + k].parse().unwrap_or(0);
                            nd[k] = *tag_to_raw.get(&tag).ok_or_else(|| InputError::new("unknown node tag in tet10", None))?;
                        }
                        raw_tets.push(nd);
                    }
                    9 => {
                        if toks.len() < node_start + 6 {
                            continue;
                        }
                        let mut nd = [0usize; 6];
                        for k in 0..6 {
                            let tag: usize = toks[node_start + k].parse().unwrap_or(0);
                            nd[k] = *tag_to_raw.get(&tag).ok_or_else(|| InputError::new("unknown node tag in tri6", None))?;
                        }
                        raw_faces.entry(geom_tag).or_default().push(nd);
                    }
                    8 => {
                        if toks.len() < node_start + 3 {
                            continue;
                        }
                        let mut nd = [0usize; 3];
                        for k in 0..3 {
                            let tag: usize = toks[node_start + k].parse().unwrap_or(0);
                            nd[k] = *tag_to_raw.get(&tag).ok_or_else(|| InputError::new("unknown node tag in line3", None))?;
                        }
                        raw_edges.push(nd);
                    }
                    _ => {}
                }
            }
        }
    }

    if raw_tets.is_empty() {
        return Err(InputError::new(
            "the part produced no volume elements",
            Some("check the part is a closed solid and mesh_size is smaller than it"),
        ));
    }

    // Compact nodes to only those used by volume elements (corners first, then mid-nodes).
    let mut used = vec![usize::MAX; raw_coords.len()];
    let mut coords: Vec<[f64; 3]> = Vec::new();
    for tet in &raw_tets {
        for &n in tet {
            if used[n] == usize::MAX {
                used[n] = coords.len();
                coords.push(raw_coords[n]);
            }
        }
    }
    let tet10: Vec<[usize; 10]> = raw_tets
        .iter()
        .map(|t| [used[t[0]], used[t[1]], used[t[2]], used[t[3]], used[t[4]], used[t[5]], used[t[6]], used[t[7]], used[t[8]], used[t[9]]])
        .collect();

    let mut faces: BTreeMap<i64, Vec<[usize; 6]>> = BTreeMap::new();
    let mut face_nodes: BTreeMap<i64, Vec<[f64; 3]>> = BTreeMap::new();
    for (stag, tris) in raw_faces {
        let mut mapped = Vec::with_capacity(tris.len());
        let mut nset = BTreeSet::new();
        for t in tris {
            let mut m = [0usize; 6];
            let mut ok = true;
            for k in 0..6 {
                let u = used[t[k]];
                if u == usize::MAX {
                    ok = false;
                    break;
                }
                m[k] = u;
                nset.insert(u);
            }
            if ok {
                mapped.push(m);
            }
        }
        if !mapped.is_empty() {
            let pts: Vec<[f64; 3]> = nset.into_iter().map(|i| coords[i]).collect();
            faces.insert(stag, mapped);
            face_nodes.insert(stag, pts);
        }
    }

    let mut edges = Vec::with_capacity(raw_edges.len());
    for e in raw_edges {
        let (a, b, m) = (used[e[0]], used[e[1]], used[e[2]]);
        if a != usize::MAX && b != usize::MAX && m != usize::MAX {
            edges.push([a, b, m]);
        }
    }

    // Bounding box
    let mut bmin = [f64::INFINITY; 3];
    let mut bmax = [f64::NEG_INFINITY; 3];
    for p in &coords {
        for k in 0..3 {
            bmin[k] = bmin[k].min(p[k]);
            bmax[k] = bmax[k].max(p[k]);
        }
    }

    // Element quality (minSICN)
    let quality: Vec<f64> = tet10.iter().map(|t| tet10_min_sicn(&coords, t)).collect();

    Ok(MeshData { coords, tet10, quality, faces, face_nodes, edges, bbox: [bmin, bmax] })
}

// ---------------------------------------------------------------------------------------------
// Tet10 shape functions & quality

// Gmsh Tet10 edge pairs for mid-nodes 4..9:
// 4:(0,1), 5:(1,2), 6:(2,0), 7:(3,0), 8:(3,2), 9:(3,1)
const TET10_EDGES: [(usize, usize); 6] = [(0, 1), (1, 2), (2, 0), (3, 0), (3, 2), (3, 1)];

fn tet10_shape_grad_ref(r: f64, s: f64, t: f64) -> ([f64; 10], [[f64; 3]; 10]) {
    let l = [1.0 - r - s - t, r, s, t];
    // dL/d(r,s,t)
    const DL: [[f64; 3]; 4] = [[-1.0, -1.0, -1.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];

    let mut n = [0.0; 10];
    let mut dn = [[0.0; 3]; 10];
    for i in 0..4 {
        n[i] = l[i] * (2.0 * l[i] - 1.0);
        let c = 4.0 * l[i] - 1.0;
        dn[i] = [c * DL[i][0], c * DL[i][1], c * DL[i][2]];
    }
    for (k, &(a, b)) in TET10_EDGES.iter().enumerate() {
        n[4 + k] = 4.0 * l[a] * l[b];
        for d in 0..3 {
            dn[4 + k][d] = 4.0 * (l[a] * DL[b][d] + l[b] * DL[a][d]);
        }
    }
    (n, dn)
}

fn tet10_jacobian(coords: &[[f64; 3]], tet: &[usize; 10], dn_ref: &[[f64; 3]; 10]) -> [[f64; 3]; 3] {
    let mut j = [[0.0; 3]; 3];
    for k in 0..10 {
        let p = coords[tet[k]];
        let g = dn_ref[k];
        for a in 0..3 {
            for b in 0..3 {
                j[a][b] += p[a] * g[b];
            }
        }
    }
    j
}

fn tet10_min_sicn(coords: &[[f64; 3]], tet: &[usize; 10]) -> f64 {
    // Ideal regular tet matrix W (columns are edges of unit equilateral tet):
    // v1 = (1, 0, 0), v2 = (0.5, sqrt(3)/2, 0), v3 = (0.5, sqrt(3)/6, sqrt(2/3))
    let s3 = 3.0_f64.sqrt();
    let s23 = (2.0_f64 / 3.0).sqrt();
    let w = [[1.0, 0.5, 0.5], [0.0, 0.5 * s3, s3 / 6.0], [0.0, 0.0, s23]];
    let w_inv = inv3(w).unwrap();
    // Sample at the 4 corners and centroid.
    const PTS: [[f64; 3]; 5] = [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0], [0.25, 0.25, 0.25]];
    let mut min_q = f64::INFINITY;
    for p in PTS {
        let (_, dn) = tet10_shape_grad_ref(p[0], p[1], p[2]);
        let j = tet10_jacobian(coords, tet, &dn);
        let s = mat3_mul(j, w_inv);
        let d = det3(s);
        let q = if let Some(si) = inv3(s) {
            let denom = frob3(s) * frob3(si);
            if denom > 0.0 {
                (3.0 / denom) * d.signum()
            } else {
                0.0
            }
        } else {
            0.0
        };
        if q < min_q {
            min_q = q;
        }
    }
    min_q
}

// ---------------------------------------------------------------------------------------------
// Tri6 shape functions & quadrature

// Tri6 nodes: 0:(0,0), 1:(1,0), 2:(0,1), 3:(0,1 mid), 4:(1,2 mid), 5:(2,0 mid)
fn tri6_shape_grad_ref(u: f64, v: f64) -> ([f64; 6], [[f64; 2]; 6]) {
    let l0 = 1.0 - u - v;
    let l1 = u;
    let l2 = v;
    let n = [
        l0 * (2.0 * l0 - 1.0),
        l1 * (2.0 * l1 - 1.0),
        l2 * (2.0 * l2 - 1.0),
        4.0 * l0 * l1,
        4.0 * l1 * l2,
        4.0 * l2 * l0,
    ];
    let dn = [
        [-(4.0 * l0 - 1.0), -(4.0 * l0 - 1.0)],
        [4.0 * l1 - 1.0, 0.0],
        [0.0, 4.0 * l2 - 1.0],
        [4.0 * (l0 - l1), -4.0 * l1],
        [4.0 * l2, 4.0 * l1],
        [-4.0 * l2, 4.0 * (l0 - l2)],
    ];
    (n, dn)
}

// 6-point degree-4 Gauss quadrature on the reference triangle (weights sum to 0.5).
const TRI_Q6: [(f64, f64, f64); 6] = [
    (0.816847572980459, 0.091576213509771, 0.109951743655322 * 0.5),
    (0.091576213509771, 0.816847572980459, 0.109951743655322 * 0.5),
    (0.091576213509771, 0.091576213509771, 0.109951743655322 * 0.5),
    (0.108103018168070, 0.445948490915965, 0.223381589678011 * 0.5),
    (0.445948490915965, 0.108103018168070, 0.223381589678011 * 0.5),
    (0.445948490915965, 0.445948490915965, 0.223381589678011 * 0.5),
];

// ---------------------------------------------------------------------------------------------
// Face selectors

fn describe_sel(sel: &Value) -> String {
    serde_json::to_string(sel).unwrap_or_default()
}

fn face_matches(sel: &Value, nodes: &[[f64; 3]], scale: f64) -> Res<bool> {
    let obj = sel
        .as_object()
        .ok_or_else(|| InputError::new(format!("selector {} is not an object", describe_sel(sel)), None))?;
    let tol = 1e-6 * scale + obj.get("tol").and_then(Value::as_f64).unwrap_or(0.0);
    if let Some(plane) = obj.get("plane") {
        let ax = plane.as_str().unwrap_or("");
        let k = match ax {
            "x" => 0,
            "y" => 1,
            "z" => 2,
            _ => {
                return Err(InputError::new(
                    format!("selector {}: plane must be \"x\", \"y\" or \"z\"", describe_sel(sel)),
                    Some("{\"plane\": \"x\", \"at\": 0} is the face at x = 0"),
                ));
            }
        };
        let at = obj.get("at").and_then(Value::as_f64).unwrap_or(0.0);
        return Ok(nodes.iter().all(|p| (p[k] - at).abs() <= tol));
    }
    if let Some(b) = obj.get("box") {
        let lo = point3(b.get("min"), "selector box.min")?;
        let hi = point3(b.get("max"), "selector box.max")?;
        return Ok(nodes.iter().all(|p| {
            p[0] >= lo[0] - tol
                && p[0] <= hi[0] + tol
                && p[1] >= lo[1] - tol
                && p[1] <= hi[1] + tol
                && p[2] >= lo[2] - tol
                && p[2] <= hi[2] + tol
        }));
    }
    if let Some(h) = obj.get("hole") {
        let c = point2_or_3(h.get("center"), "selector hole.center")?;
        let ax = axis_vec(h.get("axis"), "selector hole.axis")?;
        let r = pos(h.get("radius"), "selector hole.radius")?;
        let rtol = tol.max(1e-4 * r);
        return Ok(nodes.iter().all(|&p| {
            let d = sub3(p, c);
            let radial = sub3(d, scale3(ax, dot3(d, ax)));
            (norm3(radial) - r).abs() <= rtol
        }));
    }
    Err(InputError::new(
        format!("selector {} is not known", describe_sel(sel)),
        Some("use {\"plane\": \"x\", \"at\": 0}, {\"box\": {\"min\": [...], \"max\": [...]}} or {\"hole\": {\"center\": [x, y, z], \"axis\": \"z\", \"radius\": r}}"),
    ))
}

// ---------------------------------------------------------------------------------------------
// Symmetric Block-CSR (3x3 blocks) & Block-IC(0) PCG Solver

struct BlockSymMatrix {
    n: usize,
    diag: Vec<[[f64; 3]; 3]>,
    // Strictly lower-triangular blocks: for row i, sorted by col j < i.
    lower: Vec<Vec<(usize, [[f64; 3]; 3])>>,
}

impl BlockSymMatrix {
    fn from_tet10_elasticity(coords: &[[f64; 3]], tet10: &[[usize; 10]], lam: f64, mu: f64) -> Self {
        let n = coords.len();
        // Build lower-triangular adjacency graph first.
        let mut adj: Vec<Vec<usize>> = vec![Vec::new(); n];
        for tet in tet10 {
            for a in 0..10 {
                let na = tet[a];
                for b in (a + 1)..10 {
                    let nb = tet[b];
                    if na > nb {
                        adj[na].push(nb);
                    } else if nb > na {
                        adj[nb].push(na);
                    }
                }
            }
        }
        let mut lower: Vec<Vec<(usize, [[f64; 3]; 3])>> = Vec::with_capacity(n);
        for row in &mut adj {
            row.sort_unstable();
            row.dedup();
            lower.push(row.iter().map(|&j| (j, [[0.0; 3]; 3])).collect());
        }
        let mut diag = vec![[[0.0; 3]; 3]; n];

        // 4-point symmetric Gauss quadrature on the reference tetrahedron (weights sum to 1/6).
        let s5 = 5.0_f64.sqrt();
        let a = (5.0 + 3.0 * s5) / 20.0;
        let b = (5.0 - s5) / 20.0;
        let qpts = [[a, b, b], [b, a, b], [b, b, a], [b, b, b]];
        let w = 1.0 / 24.0;
        let mut grads_ref = [[[0.0; 3]; 10]; 4];
        for q in 0..4 {
            let (_, dn) = tet10_shape_grad_ref(qpts[q][0], qpts[q][1], qpts[q][2]);
            grads_ref[q] = dn;
        }

        for tet in tet10 {
            let mut ke = [[[[0.0; 3]; 3]; 10]; 10];
            for q in 0..4 {
                let j = tet10_jacobian(coords, tet, &grads_ref[q]);
                let det = det3(j);
                let Some(j_inv) = inv3(j) else { continue };
                let dv = det.abs() * w;
                let mut g = [[0.0; 3]; 10];
                for i in 0..10 {
                    g[i] = mat3_t_mul_vec(j_inv, grads_ref[q][i]);
                }
                for i in 0..10 {
                    let gi = g[i];
                    for k in i..10 {
                        let gk = g[k];
                        let gd = dot3(gi, gk);
                        let blk = &mut ke[i][k];
                        for r in 0..3 {
                            for c in 0..3 {
                                let mut v = lam * gi[r] * gk[c] + mu * gi[c] * gk[r];
                                if r == c {
                                    v += mu * gd;
                                }
                                blk[r][c] += v * dv;
                            }
                        }
                    }
                }
            }
            for i in 0..10 {
                let ni = tet[i];
                diag[ni] = mat3_add(diag[ni], ke[i][i]);
                for k in (i + 1)..10 {
                    let nk = tet[k];
                    let blk = ke[i][k];
                    if ni > nk {
                        if let Ok(pos) = lower[ni].binary_search_by_key(&nk, |&(col, _)| col) {
                            lower[ni][pos].1 = mat3_add(lower[ni][pos].1, blk);
                        }
                    } else {
                        // Transpose blk when storing in row nk, col ni.
                        let blkt = [
                            [blk[0][0], blk[1][0], blk[2][0]],
                            [blk[0][1], blk[1][1], blk[2][1]],
                            [blk[0][2], blk[1][2], blk[2][2]],
                        ];
                        if let Ok(pos) = lower[nk].binary_search_by_key(&ni, |&(col, _)| col) {
                            lower[nk][pos].1 = mat3_add(lower[nk][pos].1, blkt);
                        }
                    }
                }
            }
        }

        Self { n, diag, lower }
    }

    fn spmv(&self, x: &[[f64; 3]], y: &mut [[f64; 3]]) {
        for i in 0..self.n {
            y[i] = mat3_mul_vec(self.diag[i], x[i]);
        }
        for i in 0..self.n {
            let xi = x[i];
            let mut yi = y[i];
            for &(j, blk) in &self.lower[i] {
                let xj = x[j];
                yi[0] += blk[0][0] * xj[0] + blk[0][1] * xj[1] + blk[0][2] * xj[2];
                yi[1] += blk[1][0] * xj[0] + blk[1][1] * xj[1] + blk[1][2] * xj[2];
                yi[2] += blk[2][0] * xj[0] + blk[2][1] * xj[1] + blk[2][2] * xj[2];
                y[j][0] += blk[0][0] * xi[0] + blk[1][0] * xi[1] + blk[2][0] * xi[2];
                y[j][1] += blk[0][1] * xi[0] + blk[1][1] * xi[1] + blk[2][1] * xi[2];
                y[j][2] += blk[0][2] * xi[0] + blk[1][2] * xi[1] + blk[2][2] * xi[2];
            }
            y[i] = yi;
        }
    }

    fn spmv_masked(&self, x: &[[f64; 3]], fixed: &[[bool; 3]], y: &mut [[f64; 3]]) {
        self.spmv(x, y);
        for i in 0..self.n {
            for c in 0..3 {
                if fixed[i][c] {
                    y[i][c] = 0.0;
                }
            }
        }
    }
}

enum Preconditioner {
    BlockIc0 {
        n: usize,
        d_inv: Vec<[[f64; 3]; 3]>,
        l: Vec<Vec<(usize, [[f64; 3]; 3])>>,
    },
    BlockSsor {
        n: usize,
        d_inv: Vec<[[f64; 3]; 3]>,
        lower: Vec<Vec<(usize, [[f64; 3]; 3])>>,
    },
}

impl Preconditioner {
    fn build(k: &BlockSymMatrix, fixed: &[[bool; 3]]) -> Self {
        let n = k.n;
        // Build Dirichlet-modified copy of A.
        let mut diag = k.diag.clone();
        let mut lower = k.lower.clone();
        for i in 0..n {
            for c in 0..3 {
                if fixed[i][c] {
                    for r in 0..3 {
                        diag[i][c][r] = 0.0;
                        diag[i][r][c] = 0.0;
                    }
                    diag[i][c][c] = 1.0;
                }
            }
            for (j, blk) in &mut lower[i] {
                for r in 0..3 {
                    if fixed[i][r] {
                        blk[r] = [0.0; 3];
                    }
                }
                for c in 0..3 {
                    if fixed[*j][c] {
                        blk[0][c] = 0.0;
                        blk[1][c] = 0.0;
                        blk[2][c] = 0.0;
                    }
                }
            }
        }

        // Try Block-IC(0) with increasing diagonal shifts if needed.
        for &shift in &[0.0, 1e-4, 1e-3, 1e-2, 5e-2, 0.2] {
            if let Some((d_inv, l)) = try_block_ic0(n, &diag, &lower, shift) {
                return Preconditioner::BlockIc0 { n, d_inv, l };
            }
        }

        // Fallback: Block-SSOR (always succeeds for SPD matrices).
        let d_inv: Vec<[[f64; 3]; 3]> = diag
            .iter()
            .map(|&d| inv3(d).unwrap_or([[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]))
            .collect();
        Preconditioner::BlockSsor { n, d_inv, lower }
    }

    fn apply(&self, r: &[[f64; 3]], fixed: &[[bool; 3]], z: &mut [[f64; 3]]) {
        match self {
            Preconditioner::BlockIc0 { n, d_inv, l } => {
                let n = *n;
                // Forward solve: L y = r
                for i in 0..n {
                    let mut v = r[i];
                    for &(j, blk) in &l[i] {
                        let zj = z[j];
                        v[0] -= blk[0][0] * zj[0] + blk[0][1] * zj[1] + blk[0][2] * zj[2];
                        v[1] -= blk[1][0] * zj[0] + blk[1][1] * zj[1] + blk[1][2] * zj[2];
                        v[2] -= blk[2][0] * zj[0] + blk[2][1] * zj[1] + blk[2][2] * zj[2];
                    }
                    z[i] = v;
                }
                // Diagonal solve: D w = y
                for i in 0..n {
                    z[i] = mat3_mul_vec(d_inv[i], z[i]);
                }
                // Backward solve: L^T z = w
                for i in (0..n).rev() {
                    let zi = z[i];
                    for &(j, blk) in &l[i] {
                        z[j][0] -= blk[0][0] * zi[0] + blk[1][0] * zi[1] + blk[2][0] * zi[2];
                        z[j][1] -= blk[0][1] * zi[0] + blk[1][1] * zi[1] + blk[2][1] * zi[2];
                        z[j][2] -= blk[0][2] * zi[0] + blk[1][2] * zi[1] + blk[2][2] * zi[2];
                    }
                }
            }
            Preconditioner::BlockSsor { n, d_inv, lower } => {
                let n = *n;
                for i in 0..n {
                    let mut v = r[i];
                    for &(j, blk) in &lower[i] {
                        let zj = z[j];
                        v[0] -= blk[0][0] * zj[0] + blk[0][1] * zj[1] + blk[0][2] * zj[2];
                        v[1] -= blk[1][0] * zj[0] + blk[1][1] * zj[1] + blk[1][2] * zj[2];
                        v[2] -= blk[2][0] * zj[0] + blk[2][1] * zj[1] + blk[2][2] * zj[2];
                    }
                    z[i] = mat3_mul_vec(d_inv[i], v);
                }
                for i in (0..n).rev() {
                    let zi = z[i];
                    for &(j, blk) in &lower[i] {
                        let t = mat3_t_mul_vec(blk, zi);
                        let dt = mat3_mul_vec(d_inv[j], t);
                        z[j][0] -= dt[0];
                        z[j][1] -= dt[1];
                        z[j][2] -= dt[2];
                    }
                }
            }
        }
        for i in 0..z.len() {
            for c in 0..3 {
                if fixed[i][c] {
                    z[i][c] = 0.0;
                }
            }
        }
    }
}

fn try_block_ic0(
    n: usize,
    diag: &[[[f64; 3]; 3]],
    lower: &[Vec<(usize, [[f64; 3]; 3])>],
    shift: f64,
) -> Option<(Vec<[[f64; 3]; 3]>, Vec<Vec<(usize, [[f64; 3]; 3])>>)> {
    let mut d = vec![[[0.0; 3]; 3]; n];
    let mut d_inv = vec![[[0.0; 3]; 3]; n];
    let mut l: Vec<Vec<(usize, [[f64; 3]; 3])>> = lower.to_vec();

    for i in 0..n {
        let row_len = l[i].len();
        for p in 0..row_len {
            let j = l[i][p].0;
            let mut s = l[i][p].1;
            // Two-pointer intersection of l[i][0..p] and l[j][..]
            let mut a = 0usize;
            let mut b = 0usize;
            let lj_len = l[j].len();
            while a < p && b < lj_len {
                let ca = l[i][a].0;
                let cb = l[j][b].0;
                if ca == cb {
                    let lik_dk = mat3_mul(l[i][a].1, d[ca]);
                    let prod = mat3_mul_t(lik_dk, l[j][b].1);
                    s = mat3_sub(s, prod);
                    a += 1;
                    b += 1;
                } else if ca < cb {
                    a += 1;
                } else {
                    b += 1;
                }
            }
            l[i][p].1 = mat3_mul(s, d_inv[j]);
        }

        let mut di = diag[i];
        if shift > 0.0 {
            di[0][0] *= 1.0 + shift;
            di[1][1] *= 1.0 + shift;
            di[2][2] *= 1.0 + shift;
        }
        for &(k, lik) in &l[i] {
            let lik_dk = mat3_mul(lik, d[k]);
            let prod = mat3_mul_t(lik_dk, lik);
            di = mat3_sub(di, prod);
        }
        // Symmetrize di to avoid drift
        di[0][1] = 0.5 * (di[0][1] + di[1][0]);
        di[1][0] = di[0][1];
        di[0][2] = 0.5 * (di[0][2] + di[2][0]);
        di[2][0] = di[0][2];
        di[1][2] = 0.5 * (di[1][2] + di[2][1]);
        di[2][1] = di[1][2];

        if !mat3_is_spd(di) {
            return None;
        }
        d[i] = di;
        d_inv[i] = inv3(di)?;
    }

    Some((d_inv, l))
}

fn vec_dot(a: &[[f64; 3]], b: &[[f64; 3]]) -> f64 {
    let mut s = 0.0;
    for (u, v) in a.iter().zip(b.iter()) {
        s += u[0] * v[0] + u[1] * v[1] + u[2] * v[2];
    }
    s
}

fn solve_pcg(k: &BlockSymMatrix, rhs: &[[f64; 3]], fixed: &[[bool; 3]], rtol: f64, max_iter: usize) -> Res<(Vec<[f64; 3]>, usize, f64, &'static str)> {
    let n = k.n;
    let pre = Preconditioner::build(k, fixed);
    let label = match pre {
        Preconditioner::BlockIc0 { .. } => "Block-IC(0) PCG",
        Preconditioner::BlockSsor { .. } => "Block-SSOR PCG",
    };

    let mut x = vec![[0.0; 3]; n];
    let mut r = rhs.to_vec();
    for i in 0..n {
        for c in 0..3 {
            if fixed[i][c] {
                r[i][c] = 0.0;
            }
        }
    }
    let bnorm = vec_dot(&r, &r).sqrt();
    if bnorm == 0.0 {
        return Ok((x, 0, 0.0, label));
    }

    let mut z = vec![[0.0; 3]; n];
    pre.apply(&r, fixed, &mut z);
    let mut p = z.clone();
    let mut rz = vec_dot(&r, &z);
    let mut ap = vec![[0.0; 3]; n];

    let mut iters = 0usize;
    for it in 1..=max_iter {
        iters = it;
        k.spmv_masked(&p, fixed, &mut ap);
        let pap = vec_dot(&p, &ap);
        if pap <= 0.0 || !pap.is_finite() {
            break;
        }
        let alpha = rz / pap;
        for i in 0..n {
            x[i][0] += alpha * p[i][0];
            x[i][1] += alpha * p[i][1];
            x[i][2] += alpha * p[i][2];
            r[i][0] -= alpha * ap[i][0];
            r[i][1] -= alpha * ap[i][1];
            r[i][2] -= alpha * ap[i][2];
        }
        let rnorm = vec_dot(&r, &r).sqrt();
        if rnorm / bnorm <= rtol {
            // Recompute true residual to verify and eliminate recursive drift.
            k.spmv_masked(&x, fixed, &mut ap);
            let mut true_r2 = 0.0;
            for i in 0..n {
                for c in 0..3 {
                    if !fixed[i][c] {
                        let diff = rhs[i][c] - ap[i][c];
                        r[i][c] = diff;
                        true_r2 += diff * diff;
                    } else {
                        r[i][c] = 0.0;
                    }
                }
            }
            let true_rel = true_r2.sqrt() / bnorm;
            if true_rel <= rtol * 10.0 {
                return Ok((x, iters, true_rel, label));
            }
            // Restart CG from the exact residual.
            pre.apply(&r, fixed, &mut z);
            p.clone_from(&z);
            rz = vec_dot(&r, &z);
            continue;
        }
        pre.apply(&r, fixed, &mut z);
        let rz_new = vec_dot(&r, &z);
        let beta = rz_new / rz;
        for i in 0..n {
            p[i][0] = z[i][0] + beta * p[i][0];
            p[i][1] = z[i][1] + beta * p[i][1];
            p[i][2] = z[i][2] + beta * p[i][2];
        }
        rz = rz_new;
    }

    // Final residual check
    k.spmv_masked(&x, fixed, &mut ap);
    let mut true_r2 = 0.0;
    for i in 0..n {
        for c in 0..3 {
            if !fixed[i][c] {
                let diff = ap[i][c] - rhs[i][c];
                true_r2 += diff * diff;
            }
        }
    }
    let true_rel = true_r2.sqrt() / bnorm;
    if true_rel > 1e-6 {
        return Err(InputError::new(
            format!("the iterative solver did not converge ({iters} iterations, residual {true_rel:.2e})"),
            Some("the part may be barely held (a support that almost lets it move); check the supports, or try a coarser mesh_size"),
        ));
    }
    Ok((x, iters, true_rel, label))
}

// ---------------------------------------------------------------------------------------------
// 6x6 symmetric Jacobi eigensolver for rigid-body mode check

fn jacobi_eigen_6x6(mut a: [[f64; 6]; 6]) -> ([f64; 6], [[f64; 6]; 6]) {
    let mut v = [[0.0; 6]; 6];
    for i in 0..6 {
        v[i][i] = 1.0;
    }
    for _ in 0..100 {
        let mut max_val = 0.0;
        let (mut p, mut q) = (0, 1);
        for i in 0..6 {
            for j in (i + 1)..6 {
                if a[i][j].abs() > max_val {
                    max_val = a[i][j].abs();
                    p = i;
                    q = j;
                }
            }
        }
        if max_val < 1e-15 {
            break;
        }
        let app = a[p][p];
        let aqq = a[q][q];
        let apq = a[p][q];
        let tau = (aqq - app) / (2.0 * apq);
        let t = if tau >= 0.0 {
            1.0 / (tau + (1.0 + tau * tau).sqrt())
        } else {
            -1.0 / (-tau + (1.0 + tau * tau).sqrt())
        };
        let c = 1.0 / (1.0 + t * t).sqrt();
        let s = t * c;
        for i in 0..6 {
            if i != p && i != q {
                let aip = a[i][p];
                let aiq = a[i][q];
                a[i][p] = c * aip - s * aiq;
                a[p][i] = a[i][p];
                a[i][q] = s * aip + c * aiq;
                a[q][i] = a[i][q];
            }
        }
        a[p][p] = c * c * app - 2.0 * s * c * apq + s * s * aqq;
        a[q][q] = s * s * app + 2.0 * s * c * apq + c * c * aqq;
        a[p][q] = 0.0;
        a[q][p] = 0.0;
        for i in 0..6 {
            let vip = v[i][p];
            let viq = v[i][q];
            v[i][p] = c * vip - s * viq;
            v[i][q] = s * vip + c * viq;
        }
    }
    let mut vals = [0.0; 6];
    for i in 0..6 {
        vals[i] = a[i][i].max(0.0);
    }
    (vals, v)
}

fn check_rigid_modes(coords: &[[f64; 3]], fixed: &[[bool; 3]], scale: f64) -> Res<()> {
    let n = coords.len();
    let mut c0 = [0.0; 3];
    for p in coords {
        c0[0] += p[0];
        c0[1] += p[1];
        c0[2] += p[2];
    }
    c0 = scale3(c0, 1.0 / (n.max(1) as f64));
    let l = scale.max(1e-300);

    let mut gram = [[0.0; 6]; 6];
    let mut n_fixed = 0usize;
    for i in 0..n {
        let x = sub3(coords[i], c0);
        // Row for each of 3 components of node i:
        let rows: [[f64; 6]; 3] = [
            [1.0, 0.0, 0.0, 0.0, x[2] / l, -x[1] / l],
            [0.0, 1.0, 0.0, -x[2] / l, 0.0, x[0] / l],
            [0.0, 0.0, 1.0, x[1] / l, -x[0] / l, 0.0],
        ];
        for comp in 0..3 {
            if fixed[i][comp] {
                n_fixed += 1;
                let r = rows[comp];
                for a in 0..6 {
                    for b in 0..6 {
                        gram[a][b] += r[a] * r[b];
                    }
                }
            }
        }
    }

    let (eigs, vecs) = jacobi_eigen_6x6(gram);
    let max_sv = eigs.iter().copied().fold(0.0_f64, f64::max).sqrt();
    let min_sv = eigs.iter().copied().fold(f64::INFINITY, f64::min).sqrt();
    if n_fixed < 6 || min_sv < 1e-8 * max_sv.max(1e-300) {
        let names = [
            "moving along x",
            "moving along y",
            "moving along z",
            "turning about x",
            "turning about y",
            "turning about z",
        ];
        let mut free_names = BTreeSet::new();
        for k in 0..6 {
            if eigs[k].sqrt() < 1e-8 * max_sv.max(1e-300) {
                let mut best = 0usize;
                let mut bv = -1.0;
                for r in 0..6 {
                    if vecs[r][k].abs() > bv {
                        bv = vecs[r][k].abs();
                        best = r;
                    }
                }
                free_names.insert(names[best]);
            }
        }
        let list: Vec<&str> = free_names.into_iter().collect();
        return Err(InputError::new(
            format!("the supports leave the part free to move: {}", list.join(", ")),
            Some("add a support (or a direction to one) that stops that motion; a symmetry plane is a support fixing the direction normal to it"),
        ));
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Solve

struct SolveResult {
    md: MeshData,
    disp: Vec<[f64; 3]>,
    stress: Vec<[f64; 6]>,
    vm: Vec<f64>,
    dm: Vec<f64>,
    away: Vec<bool>,
    applied: [f64; 3],
    reactions: [f64; 3],
    eq: f64,
    residual: f64,
    solver: String,
    i_pk: usize,
    i_free: Option<usize>,
    i_d: usize,
    ndof: usize,
    selections: Vec<Value>,
    // Oriented outward boundary triangles (Tri6) + parent tet centroid for scene export
    boundary_tris: Vec<([usize; 6], [f64; 3])>,
}

fn sorted_triple(a: usize, b: usize, c: usize) -> [usize; 3] {
    let mut t = [a, b, c];
    t.sort_unstable();
    t
}

fn orient_tri6_outward(coords: &[[f64; 3]], tri: [usize; 6], tet_centroid: [f64; 3]) -> [usize; 6] {
    let p0 = coords[tri[0]];
    let p1 = coords[tri[1]];
    let p2 = coords[tri[2]];
    let nrm = cross3(sub3(p1, p0), sub3(p2, p0));
    let fc = scale3(add3(add3(p0, p1), p2), 1.0 / 3.0);
    if dot3(nrm, sub3(fc, tet_centroid)) < 0.0 {
        // Swap corners 1 and 2, and swap mid-nodes 3 (0-1) and 5 (2-0)
        [tri[0], tri[2], tri[1], tri[5], tri[4], tri[3]]
    } else {
        tri
    }
}

fn solve_once(
    gmsh_bin: &Path,
    part_geo: &str,
    req: &serde_json::Map<String, Value>,
    h: f64,
    balls: &[RefinementBall],
    tmp_dir: &Path,
) -> Res<SolveResult> {
    let curve_el = req.get("curve_elements").and_then(Value::as_f64).unwrap_or(24.0);
    let md = run_gmsh_mesh(gmsh_bin, part_geo, h, curve_el, balls, tmp_dir)?;
    let n = md.coords.len();
    let scale = norm3(sub3(md.bbox[1], md.bbox[0]));

    let mat = req
        .get("material")
        .and_then(Value::as_object)
        .ok_or_else(|| InputError::new("no material", None))?;
    let e_mod = pos(mat.get("E"), "material.E")?;
    let nu = mat
        .get("nu")
        .and_then(Value::as_f64)
        .ok_or_else(|| InputError::new("material.nu must be a number", None))?;
    if !(nu > -1.0 && nu < 0.5) {
        return Err(InputError::new(
            format!("material.nu must be between -1 and 0.5, got {nu}"),
            Some("steel 0.3, aluminium 0.33"),
        ));
    }
    let lam = e_mod * nu / ((1.0 + nu) * (1.0 - 2.0 * nu));
    let mu = e_mod / (2.0 * (1.0 + nu));

    let choice = req.get("solver").and_then(Value::as_str).unwrap_or("auto");
    // One solver (conjugate gradients, block incomplete Cholesky). Older requests could ask for
    // "direct" or "amg"; solving another way under that name would be a false label.
    if choice != "auto" {
        return Err(InputError::new(
            format!("solver '{choice}' is not available"),
            Some("this instrument has one solver; leave solver out, or pass \"auto\""),
        ));
    }

    // Build boundary face -> parent tet centroid map for outward normal orientation.
    let mut face_to_tet: HashMap<[usize; 3], (usize, usize)> = HashMap::with_capacity(md.tet10.len() * 2);
    let tet_faces = [[0, 1, 2], [0, 1, 3], [0, 2, 3], [1, 2, 3]];
    for (ti, tet) in md.tet10.iter().enumerate() {
        for f in tet_faces {
            let key = sorted_triple(tet[f[0]], tet[f[1]], tet[f[2]]);
            face_to_tet.entry(key).and_modify(|e| e.1 += 1).or_insert((ti, 1));
        }
    }
    let tet_centroid = |ti: usize| -> [f64; 3] {
        let t = md.tet10[ti];
        let s = add3(add3(md.coords[t[0]], md.coords[t[1]]), add3(md.coords[t[2]], md.coords[t[3]]));
        scale3(s, 0.25)
    };

    // Orient all CAD face Tri6 elements outward.
    let mut oriented_faces: BTreeMap<i64, Vec<[usize; 6]>> = BTreeMap::new();
    let mut boundary_tris: Vec<([usize; 6], [f64; 3])> = Vec::new();
    for (&stag, tris) in &md.faces {
        let mut otris = Vec::with_capacity(tris.len());
        for &tri in tris {
            let key = sorted_triple(tri[0], tri[1], tri[2]);
            if let Some(&(ti, cnt)) = face_to_tet.get(&key) {
                if cnt == 1 {
                    let cen = tet_centroid(ti);
                    let ot = orient_tri6_outward(&md.coords, tri, cen);
                    otris.push(ot);
                    boundary_tris.push((ot, cen));
                }
            }
        }
        oriented_faces.insert(stag, otris);
    }

    let select_faces = |sel: Option<&Value>, what: &str| -> Res<(Vec<i64>, Vec<[usize; 6]>)> {
        let sel = sel.ok_or_else(|| {
            InputError::new(format!("{what}: 'at' must be a selector object"), Some("{\"plane\": \"x\", \"at\": 0}"))
        })?;
        let mut chosen = Vec::new();
        for (&stag, fnodes) in &md.face_nodes {
            if !fnodes.is_empty() && face_matches(sel, fnodes, scale)? {
                chosen.push(stag);
            }
        }
        if chosen.is_empty() {
            return Err(InputError::new(
                format!("{what}: the selector {} picks no face of the part", describe_sel(sel)),
                Some(&format!(
                    "the part spans {:?} to {:?}; a face is picked only when all of it satisfies the selector",
                    md.bbox[0], md.bbox[1]
                )),
            ));
        }
        let mut tris = Vec::new();
        for &stag in &chosen {
            if let Some(ft) = oriented_faces.get(&stag) {
                tris.extend_from_slice(ft);
            }
        }
        Ok((chosen, tris))
    };

    let tri6_area = |tris: &[[usize; 6]]| -> f64 {
        let mut area = 0.0;
        for tri in tris {
            for &(u, v, w) in &TRI_Q6 {
                let (_, dn) = tri6_shape_grad_ref(u, v);
                let mut t1 = [0.0; 3];
                let mut t2 = [0.0; 3];
                for k in 0..6 {
                    let p = md.coords[tri[k]];
                    for d in 0..3 {
                        t1[d] += p[d] * dn[k][0];
                        t2[d] += p[d] * dn[k][1];
                    }
                }
                area += norm3(cross3(t1, t2)) * w;
            }
        }
        area
    };

    // Supports
    let mut fixed = vec![[false; 3]; n];
    let mut any_fixed = false;
    let mut supported_nodes_set = BTreeSet::new();
    let mut selections = Vec::new();

    if let Some(supports) = req.get("supports").and_then(Value::as_array) {
        for (i, s) in supports.iter().enumerate() {
            let label = s.get("label").and_then(Value::as_str);
            let what = match label {
                Some(l) => format!("supports[{i}] ({l})"),
                None => format!("supports[{i}]"),
            };
            let (chosen, tris) = select_faces(s.get("at"), &what)?;
            let mut comps = Vec::new();
            match s.get("fix") {
                None => comps.extend_from_slice(&[0, 1, 2]),
                Some(Value::String(st)) => {
                    for ch in st.chars() {
                        match ch {
                            'x' => comps.push(0),
                            'y' => comps.push(1),
                            'z' => comps.push(2),
                            _ => return Err(InputError::new(format!("{what}: invalid fix '{st}'"), None)),
                        }
                    }
                }
                Some(Value::Array(arr)) => {
                    for item in arr {
                        match item.as_str() {
                            Some("x") => comps.push(0),
                            Some("y") => comps.push(1),
                            Some("z") => comps.push(2),
                            _ => {
                                return Err(InputError::new(
                                    format!("{what}: fix must list directions from x, y, z"),
                                    Some("[\"x\", \"y\", \"z\"] holds it; [\"x\"] is a roller on a plane x = const"),
                                ));
                            }
                        }
                    }
                }
                _ => return Err(InputError::new(format!("{what}: invalid fix"), None)),
            }
            let area = tri6_area(&tris);
            let mut nodes = BTreeSet::new();
            for tri in &tris {
                for &nd in tri {
                    nodes.insert(nd);
                }
            }
            for &nd in &nodes {
                for &c in &comps {
                    fixed[nd][c] = true;
                    any_fixed = true;
                }
            }
            let at = s.get("at").and_then(Value::as_object);
            let default_sym = if let Some(plane) = at.and_then(|o| o.get("plane")).and_then(Value::as_str) {
                let p_idx = match plane {
                    "x" => Some(0),
                    "y" => Some(1),
                    "z" => Some(2),
                    _ => None,
                };
                p_idx.is_some() && comps.len() == 1 && comps[0] == p_idx.unwrap()
            } else {
                false
            };
            let sym = s.get("symmetry").and_then(Value::as_bool).unwrap_or(default_sym);
            if !sym {
                for &nd in &nodes {
                    supported_nodes_set.insert(nd);
                }
            }
            let fix_str: Vec<&str> = comps.iter().map(|&c| ["x", "y", "z"][c]).collect();
            selections.push(json!({
                "what": what,
                "faces": chosen.len(),
                "area": area,
                "fix": fix_str,
                "symmetry": sym,
            }));
        }
    }
    if !any_fixed {
        return Err(InputError::new(
            "no supports",
            Some("hold the part somewhere: {\"at\": {\"plane\": \"x\", \"at\": 0}} clamps the face at x = 0"),
        ));
    }

    check_rigid_modes(&md.coords, &fixed, scale)?;

    // Loads
    let mut f = vec![[0.0; 3]; n];
    if let Some(loads) = req.get("loads").and_then(Value::as_array) {
        for (i, ld) in loads.iter().enumerate() {
            let label = ld.get("label").and_then(Value::as_str);
            let what = match label {
                Some(l) => format!("loads[{i}] ({l})"),
                None => format!("loads[{i}]"),
            };
            let (chosen, tris) = select_faces(ld.get("at"), &what)?;
            let area = tri6_area(&tris);
            let kind = ld.get("kind").and_then(Value::as_str).unwrap_or("");
            match kind {
                "pressure" => {
                    let pr = ld
                        .get("p")
                        .and_then(Value::as_f64)
                        .ok_or_else(|| InputError::new(format!("{what}.p must be a number"), None))?;
                    for tri in &tris {
                        for &(u, v, w) in &TRI_Q6 {
                            let (sf, dn) = tri6_shape_grad_ref(u, v);
                            let mut t1 = [0.0; 3];
                            let mut t2 = [0.0; 3];
                            for k in 0..6 {
                                let p = md.coords[tri[k]];
                                for d in 0..3 {
                                    t1[d] += p[d] * dn[k][0];
                                    t2[d] += p[d] * dn[k][1];
                                }
                            }
                            let da = cross3(t1, t2); // outward area vector
                            for k in 0..6 {
                                let factor = -pr * sf[k] * w;
                                f[tri[k]][0] += factor * da[0];
                                f[tri[k]][1] += factor * da[1];
                                f[tri[k]][2] += factor * da[2];
                            }
                        }
                    }
                }
                "force" | "traction" => {
                    let vec = if kind == "force" {
                        point3(ld.get("force"), &format!("{what}.force"))?
                    } else {
                        point3(ld.get("t"), &format!("{what}.t"))?
                    };
                    let tr = if kind == "force" { scale3(vec, 1.0 / area) } else { vec };
                    for tri in &tris {
                        for &(u, v, w) in &TRI_Q6 {
                            let (sf, dn) = tri6_shape_grad_ref(u, v);
                            let mut t1 = [0.0; 3];
                            let mut t2 = [0.0; 3];
                            for k in 0..6 {
                                let p = md.coords[tri[k]];
                                for d in 0..3 {
                                    t1[d] += p[d] * dn[k][0];
                                    t2[d] += p[d] * dn[k][1];
                                }
                            }
                            let da = norm3(cross3(t1, t2)) * w;
                            for k in 0..6 {
                                let factor = sf[k] * da;
                                f[tri[k]][0] += factor * tr[0];
                                f[tri[k]][1] += factor * tr[1];
                                f[tri[k]][2] += factor * tr[2];
                            }
                        }
                    }
                }
                "bearing" => {
                    let hole = ld.get("at").and_then(|a| a.get("hole")).ok_or_else(|| {
                        InputError::new(
                            format!("{what}: a bearing load acts on a hole"),
                            Some("at: {\"hole\": {\"center\": [x, y, z], \"axis\": \"z\", \"radius\": r}}"),
                        )
                    })?;
                    let vec = point3(ld.get("force"), &format!("{what}.force"))?;
                    let mag = norm3(vec);
                    let dir = if mag > 0.0 { scale3(vec, 1.0 / mag) } else { vec };
                    let cc = point2_or_3(hole.get("center"), &format!("{what} hole.center"))?;
                    let ax = axis_vec(hole.get("axis"), &format!("{what} hole.axis"))?;

                    let mut unit_f = vec![[0.0; 3]; n];
                    for tri in &tris {
                        for &(u, v, w) in &TRI_Q6 {
                            let (sf, dn) = tri6_shape_grad_ref(u, v);
                            let mut x = [0.0; 3];
                            let mut t1 = [0.0; 3];
                            let mut t2 = [0.0; 3];
                            for k in 0..6 {
                                let p = md.coords[tri[k]];
                                for d in 0..3 {
                                    x[d] += sf[k] * p[d];
                                    t1[d] += p[d] * dn[k][0];
                                    t2[d] += p[d] * dn[k][1];
                                }
                            }
                            let r = sub3(x, cc);
                            let r_rad = sub3(r, scale3(ax, dot3(r, ax)));
                            let rn = norm3(r_rad);
                            if rn <= 0.0 {
                                continue;
                            }
                            let u_rad = scale3(r_rad, 1.0 / rn);
                            let cos_t = dot3(u_rad, dir).max(0.0);
                            if cos_t <= 0.0 {
                                continue;
                            }
                            let da = norm3(cross3(t1, t2)) * w;
                            let tr = scale3(u_rad, cos_t);
                            for k in 0..6 {
                                let factor = sf[k] * da;
                                unit_f[tri[k]][0] += factor * tr[0];
                                unit_f[tri[k]][1] += factor * tr[1];
                                unit_f[tri[k]][2] += factor * tr[2];
                            }
                        }
                    }
                    let mut along = 0.0;
                    for u in &unit_f {
                        along += dot3(*u, dir);
                    }
                    if along <= 0.0 {
                        return Err(InputError::new(
                            format!("{what}: the hole picked has no wall facing the load"),
                            None,
                        ));
                    }
                    let sc = mag / along;
                    for i in 0..n {
                        f[i][0] += unit_f[i][0] * sc;
                        f[i][1] += unit_f[i][1] * sc;
                        f[i][2] += unit_f[i][2] * sc;
                    }
                }
                _ => {
                    return Err(InputError::new(
                        format!("{what}: kind '{kind}' is not known"),
                        Some("use pressure, force, traction or bearing"),
                    ));
                }
            }
            selections.push(json!({
                "what": what,
                "faces": chosen.len(),
                "area": area,
                "kind": kind,
            }));
        }
    }

    let mut applied = [0.0; 3];
    let mut any_load = false;
    for fi in &f {
        applied[0] += fi[0];
        applied[1] += fi[1];
        applied[2] += fi[2];
        if fi[0] != 0.0 || fi[1] != 0.0 || fi[2] != 0.0 {
            any_load = true;
        }
    }
    if !any_load {
        return Err(InputError::new(
            "no loads",
            Some("add a load: {\"kind\": \"force\", \"at\": {...}, \"force\": [0, 0, -1000]}"),
        ));
    }

    // Assemble & solve
    let kmat = BlockSymMatrix::from_tet10_elasticity(&md.coords, &md.tet10, lam, mu);
    let (disp, iters, residual, solver_name) = solve_pcg(&kmat, &f, &fixed, 1e-11, 12_000)?;
    let solver = format!("{solver_name} ({iters} iterations)");

    // Reactions & equilibrium error
    let mut ku = vec![[0.0; 3]; n];
    kmat.spmv(&disp, &mut ku);
    let mut reactions = [0.0; 3];
    for i in 0..n {
        for c in 0..3 {
            if fixed[i][c] {
                reactions[c] += ku[i][c] - f[i][c];
            }
        }
    }
    let eq = norm3(add3(applied, reactions)) / norm3(applied).max(1e-300);
    // A reaction component below a billionth of the load is rounding, not a force.
    let load = norm3(applied);
    let reactions = reactions.map(|r| if load > 0.0 && r.abs() <= ROUNDING * load { 0.0 } else { r });

    // Nodal stress recovery: evaluate stress at all 10 reference nodes of each Tet10 and average.
    const REF_NODES: [[f64; 3]; 10] = [
        [0.0, 0.0, 0.0],
        [1.0, 0.0, 0.0],
        [0.0, 1.0, 0.0],
        [0.0, 0.0, 1.0],
        [0.5, 0.0, 0.0],
        [0.5, 0.5, 0.0],
        [0.0, 0.5, 0.0],
        [0.0, 0.0, 0.5],
        [0.0, 0.5, 0.5],
        [0.5, 0.0, 0.5],
    ];
    let mut node_dn_ref = [[[0.0; 3]; 10]; 10];
    for p in 0..10 {
        let (_, dn) = tet10_shape_grad_ref(REF_NODES[p][0], REF_NODES[p][1], REF_NODES[p][2]);
        node_dn_ref[p] = dn;
    }

    let mut acc = vec![[0.0; 6]; n];
    let mut cnt = vec![0.0_f64; n];
    for tet in &md.tet10 {
        for p in 0..10 {
            let j = tet10_jacobian(&md.coords, tet, &node_dn_ref[p]);
            let Some(j_inv) = inv3(j) else { continue };
            let mut grad_u = [[0.0; 3]; 3]; // grad_u[a][b] = du_a / dx_b
            for k in 0..10 {
                let g = mat3_t_mul_vec(j_inv, node_dn_ref[p][k]);
                let u = disp[tet[k]];
                for a in 0..3 {
                    for b in 0..3 {
                        grad_u[a][b] += u[a] * g[b];
                    }
                }
            }
            let exx = grad_u[0][0];
            let eyy = grad_u[1][1];
            let ezz = grad_u[2][2];
            let eyz = 0.5 * (grad_u[1][2] + grad_u[2][1]);
            let exz = 0.5 * (grad_u[0][2] + grad_u[2][0]);
            let exy = 0.5 * (grad_u[0][1] + grad_u[1][0]);
            let tr = exx + eyy + ezz;
            let s = [
                2.0 * mu * exx + lam * tr,
                2.0 * mu * eyy + lam * tr,
                2.0 * mu * ezz + lam * tr,
                2.0 * mu * eyz,
                2.0 * mu * exz,
                2.0 * mu * exy,
            ];
            let nd = tet[p];
            for c in 0..6 {
                acc[nd][c] += s[c];
            }
            cnt[nd] += 1.0;
        }
    }

    let mut stress = vec![[0.0; 6]; n];
    let mut vm = vec![0.0; n];
    let mut dm = vec![0.0; n];
    for i in 0..n {
        let c = cnt[i].max(1.0);
        for k in 0..6 {
            stress[i][k] = acc[i][k] / c;
        }
        let [sx, sy, sz, syz, sxz, sxy] = stress[i];
        vm[i] = (0.5 * ((sx - sy).powi(2) + (sy - sz).powi(2) + (sz - sx).powi(2))
            + 3.0 * (syz * syz + sxz * sxz + sxy * sxy))
            .max(0.0)
            .sqrt();
        dm[i] = norm3(disp[i]);
    }

    // Peak away from supports: farther than NEAR_SUPPORT * h from any supported (non-symmetry) node.
    let thresh2 = (NEAR_SUPPORT * h).powi(2);
    let sup_pts: Vec<[f64; 3]> = supported_nodes_set.iter().map(|&i| md.coords[i]).collect();
    let away: Vec<bool> = if sup_pts.is_empty() {
        vec![true; n]
    } else {
        // Spatial grid hash for fast O(N) radius lookup.
        let cell = (NEAR_SUPPORT * h).max(1e-12);
        let inv_cell = 1.0 / cell;
        let key_of = |p: [f64; 3]| -> (i64, i64, i64) {
            ((p[0] * inv_cell).floor() as i64, (p[1] * inv_cell).floor() as i64, (p[2] * inv_cell).floor() as i64)
        };
        let mut grid: HashMap<(i64, i64, i64), Vec<[f64; 3]>> = HashMap::new();
        for &sp in &sup_pts {
            grid.entry(key_of(sp)).or_default().push(sp);
        }
        md.coords
            .iter()
            .map(|&p| {
                let (gx, gy, gz) = key_of(p);
                for dx in -1..=1 {
                    for dy in -1..=1 {
                        for dz in -1..=1 {
                            if let Some(bucket) = grid.get(&(gx + dx, gy + dy, gz + dz)) {
                                for &sp in bucket {
                                    if dist2_3(p, sp) <= thresh2 {
                                        return false;
                                    }
                                }
                            }
                        }
                    }
                }
                true
            })
            .collect()
    };

    let mut i_pk = 0usize;
    let mut i_d = 0usize;
    let mut i_free: Option<usize> = None;
    for i in 0..n {
        if vm[i] > vm[i_pk] {
            i_pk = i;
        }
        if dm[i] > dm[i_d] {
            i_d = i;
        }
        if away[i] {
            if i_free.is_none_or(|j| vm[i] > vm[j]) {
                i_free = Some(i);
            }
        }
    }

    Ok(SolveResult {
        md,
        disp,
        stress,
        vm,
        dm,
        away,
        applied,
        reactions,
        eq,
        residual,
        solver,
        i_pk,
        i_free,
        i_d,
        ndof: 3 * n,
        selections,
        boundary_tris,
    })
}

// ---------------------------------------------------------------------------------------------
// Probes

fn eval_probe(r: &SolveResult, a: [f64; 3]) -> Value {
    let span = (r.md.bbox[1][0] - r.md.bbox[0][0])
        .max(r.md.bbox[1][1] - r.md.bbox[0][1])
        .max(r.md.bbox[1][2] - r.md.bbox[0][2]);
    let tol = 1e-9 * span;

    for tet in &r.md.tet10 {
        let p0 = r.md.coords[tet[0]];
        let p1 = r.md.coords[tet[1]];
        let p2 = r.md.coords[tet[2]];
        let p3 = r.md.coords[tet[3]];
        let mut inside_box = true;
        for k in 0..3 {
            let lo = p0[k].min(p1[k]).min(p2[k]).min(p3[k]);
            let hi = p0[k].max(p1[k]).max(p2[k]).max(p3[k]);
            if a[k] < lo - tol || a[k] > hi + tol {
                inside_box = false;
                break;
            }
        }
        if !inside_box {
            continue;
        }
        let j = [
            [p1[0] - p0[0], p2[0] - p0[0], p3[0] - p0[0]],
            [p1[1] - p0[1], p2[1] - p0[1], p3[1] - p0[1]],
            [p1[2] - p0[2], p2[2] - p0[2], p3[2] - p0[2]],
        ];
        let Some(ji) = inv3(j) else { continue };
        let l123 = mat3_mul_vec(ji, sub3(a, p0));
        let l0 = 1.0 - l123[0] - l123[1] - l123[2];
        if l0.min(l123[0]).min(l123[1]).min(l123[2]) >= -1e-9 {
            let (sf, _) = tet10_shape_grad_ref(l123[0], l123[1], l123[2]);
            let mut d = [0.0; 3];
            let mut s = [0.0; 6];
            for k in 0..10 {
                let nd = tet[k];
                for c in 0..3 {
                    d[c] += sf[k] * r.disp[nd][c];
                }
                for c in 0..6 {
                    s[c] += sf[k] * r.stress[nd][c];
                }
            }
            let [sx, sy, sz, syz, sxz, sxy] = s;
            let v = (0.5 * ((sx - sy).powi(2) + (sy - sz).powi(2) + (sz - sx).powi(2))
                + 3.0 * (syz * syz + sxz * sxz + sxy * sxy))
                .max(0.0)
                .sqrt();
            return json!({
                "at": a,
                "inside": true,
                "displacement": d,
                "stress": s,
                "von_mises": v,
            });
        }
    }

    let mut best = 0usize;
    let mut best_d2 = f64::INFINITY;
    for (i, &p) in r.md.coords.iter().enumerate() {
        let d2 = dist2_3(p, a);
        if d2 < best_d2 {
            best_d2 = d2;
            best = i;
        }
    }
    json!({
        "at": a,
        "inside": false,
        "node": r.md.coords[best],
        "displacement": r.disp[best],
        "stress": r.stress[best],
        "von_mises": r.vm[best],
    })
}

// ---------------------------------------------------------------------------------------------
// Convergence check

fn size_at(r: &SolveResult, at: [f64; 3]) -> f64 {
    let mut corners = BTreeSet::new();
    for tet in &r.md.tet10 {
        for k in 0..4 {
            corners.insert(tet[k]);
        }
    }
    let mut nearest = 0usize;
    let mut best_d2 = f64::INFINITY;
    for c in corners {
        let d2 = dist2_3(r.md.coords[c], at);
        if d2 < best_d2 {
            best_d2 = d2;
            nearest = c;
        }
    }
    let mut sum = 0.0;
    let mut count = 0usize;
    for tet in &r.md.tet10 {
        if tet[0] == nearest || tet[1] == nearest || tet[2] == nearest || tet[3] == nearest {
            for &(a, b) in &TET10_EDGES {
                sum += norm3(sub3(r.md.coords[tet[a]], r.md.coords[tet[b]]));
                count += 1;
            }
        }
    }
    if count > 0 { sum / (count as f64) } else { 0.0 }
}

fn peak_near(r: &SolveResult, at: [f64; 3], radius: f64, away_only: bool) -> f64 {
    let r2 = radius * radius;
    let mut best = 0.0_f64;
    for (i, &p) in r.md.coords.iter().enumerate() {
        if away_only && !r.away[i] {
            continue;
        }
        if dist2_3(p, at) <= r2 && r.vm[i] > best {
            best = r.vm[i];
        }
    }
    best
}

fn growth_slope(sizes: &[f64], values: &[f64]) -> f64 {
    let pts: Vec<(f64, f64)> = sizes
        .iter()
        .zip(values.iter())
        .filter(|&(&h, &v)| h > 0.0 && v > 0.0)
        .map(|(&h, &v)| (-h.ln(), v.ln()))
        .collect();
    if pts.len() < 2 {
        return 0.0;
    }
    let n = pts.len() as f64;
    let mx = pts.iter().map(|p| p.0).sum::<f64>() / n;
    let my = pts.iter().map(|p| p.1).sum::<f64>() / n;
    let sxx: f64 = pts.iter().map(|p| (p.0 - mx).powi(2)).sum();
    let sxy: f64 = pts.iter().map(|p| (p.0 - mx) * (p.1 - my)).sum();
    if sxx > 0.0 { sxy / sxx } else { 0.0 }
}

struct ConvPoint {
    label: String,
    at: [f64; 3],
    sizes: Vec<f64>,
    values: Vec<f64>,
    change: f64,
    ratio: Option<f64>,
    slope: f64,
    extrapolated: Option<f64>,
    status: &'static str,
}

impl ConvPoint {
    fn to_json(&self) -> Value {
        json!({
            "label": self.label,
            "at": self.at,
            "sizes": self.sizes,
            "values": self.values,
            "change": self.change,
            "ratio": self.ratio.map(finite_or_null).unwrap_or(Value::Null),
            "slope": self.slope,
            "extrapolated": self.extrapolated.map(finite_or_null).unwrap_or(Value::Null),
            "status": self.status,
        })
    }
}

fn classify(label: &str, at: [f64; 3], sizes: Vec<f64>, values: Vec<f64>) -> ConvPoint {
    if values.len() < 2 {
        return ConvPoint {
            label: label.into(),
            at,
            sizes,
            values,
            change: 0.0,
            ratio: None,
            slope: 0.0,
            extrapolated: None,
            status: "notChecked",
        };
    }
    let (s0, s1, s2) = if values.len() >= 3 {
        let m = values.len();
        (values[m - 3], values[m - 2], values[m - 1])
    } else {
        (values[0], values[0], values[1])
    };
    // A change below a billionth of the value is rounding, not refinement: it is reported as no
    // change, no ratio is made from it, and a growth exponent that small is no growth.
    let quiet = |d: f64| if d.abs() <= ROUNDING * s2.abs() { 0.0 } else { d };
    let d1 = quiet(s1 - s0);
    let d2 = quiet(s2 - s1);
    let change = if s2.abs() > 0.0 { d2.abs() / s2.abs() } else { 0.0 };
    let ratio = if d1 != 0.0 { Some(d2 / d1) } else { None };
    let slope = Some(growth_slope(&sizes, &values)).filter(|g| g.abs() > ROUNDING).unwrap_or(0.0);
    let first = values[0];
    let status = if values.len() >= 3 && slope >= SINGULAR_SLOPE && s2 > first && d2 > 0.0 && change > TOLERANCE / 2.0 {
        "singular"
    } else if change <= TOLERANCE {
        "converged"
    } else {
        "notConverged"
    };
    let extrapolated = match ratio {
        Some(r) if r > 0.0 && r < SHRINKING && status == "notConverged" => Some(s2 + d2 * r / (1.0 - r)),
        _ => None,
    };
    ConvPoint { label: label.into(), at, sizes, values, change, ratio, slope, extrapolated, status }
}

fn place(at: [f64; 3]) -> String {
    format!("({:.4}, {:.4}, {:.4})", at[0], at[1], at[2])
}

struct ConvResult {
    status: &'static str,
    reason: String,
    points: Vec<ConvPoint>,
    governing: Option<usize>,
}

impl ConvResult {
    fn to_json(&self) -> Value {
        json!({
            "status": self.status,
            "reason": self.reason,
            "points": self.points.iter().map(ConvPoint::to_json).collect::<Vec<_>>(),
            "governing": self.governing,
        })
    }
}

fn verdict(points: Vec<ConvPoint>) -> ConvResult {
    if points.is_empty() {
        return ConvResult {
            status: "notChecked",
            reason: "no peak to check".into(),
            points,
            governing: None,
        };
    }
    let overall_singular = points[0].status == "singular";
    let gi = if overall_singular && points.len() > 1 { 1 } else { 0 };
    let g = &points[gi];
    let at = place(g.at);
    let pct = g.change * 100.0;
    let st = g.status;
    let reason = match st {
        "converged" if overall_singular => format!(
            "the peak away from supports at {at} changed {pct:.2}% on the last refinement; the overall peak at a support is singular (a rigid restraint), so it is not judged"
        ),
        "converged" => format!(
            "the peak at {at} changed {pct:.2}% on the last refinement (under {:.0}%)",
            TOLERANCE * 100.0
        ),
        "notConverged" => {
            let extra = match g.extrapolated {
                Some(x) => format!("; it is heading for about {x:.4}"),
                None => String::new(),
            };
            format!("the peak at {at} still changed {pct:.1}% on the last refinement{extra}: refine the mesh there (a smaller mesh_size)")
        }
        "singular" => format!(
            "the peak at {at} grows each time the mesh is refined (a sharp corner or a rigid edge): it has no converged value; model the real fillet or attachment there"
        ),
        _ => format!("the peak at {at} could not be followed"),
    };
    ConvResult { status: st, reason, points, governing: Some(gi) }
}

fn run_convergence(
    gmsh_bin: &Path,
    part_geo: &str,
    req: &serde_json::Map<String, Value>,
    h: f64,
    base: &SolveResult,
    tmp_dir: &Path,
) -> Res<ConvResult> {
    if base.md.coords.len() > MAX_NODES_CHECK {
        return Ok(ConvResult {
            status: "notChecked",
            reason: format!("the mesh has more than {MAX_NODES_CHECK} nodes; refine it locally and compare by hand"),
            points: Vec::new(),
            governing: None,
        });
    }
    let mut targets: Vec<(&str, [f64; 3], bool)> = vec![("overall peak", base.md.coords[base.i_pk], false)];
    if let Some(i_free) = base.i_free {
        if norm3(sub3(base.md.coords[i_free], base.md.coords[base.i_pk])) > READ_RADIUS * h {
            targets.push(("peak away from supports", base.md.coords[i_free], true));
        }
    }
    let read = READ_RADIUS * h;
    let mut points = Vec::with_capacity(targets.len());
    for (label, at, away) in targets {
        let h0 = h.min(size_at(base, at)).max(1e-300);
        let mut sizes = vec![size_at(base, at)];
        let mut values = vec![peak_near(base, at, read, away)];
        for lv in LEVELS {
            let ball = RefinementBall { center: at, radius: WINDOW * h0, size: h0 * lv };
            let r = solve_once(gmsh_bin, part_geo, req, h, &[ball], tmp_dir)?;
            sizes.push(size_at(&r, at));
            values.push(peak_near(&r, at, read, away));
        }
        points.push(classify(label, at, sizes, values));
    }
    Ok(verdict(points))
}

// ---------------------------------------------------------------------------------------------
// Scene (.glb)

fn write_scene(r: &SolveResult, name: &str, unit: &str, path: &Path) -> Res<Value> {
    let lo = r.vm.iter().copied().fold(f64::INFINITY, f64::min);
    let hi = r.vm.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let span = (hi - lo).max(1e-300);
    let bands = 12u32;
    let cols: Vec<Rgb> = r.vm.iter().map(|&v| band_color((v - lo) / span, bands)).collect();

    let mut mesh = Mesh::new("part");
    let to_f32 = |p: [f64; 3]| [p[0] as f32, p[1] as f32, p[2] as f32];
    for &(tri, cen) in &r.boundary_tris {
        let [a, b, c, mab, mbc, mac] = tri;
        let subs = [[a, mab, mac], [mab, b, mbc], [mac, mbc, c], [mab, mbc, mac]];
        for s in subs {
            let (p0, p1, p2) = (r.md.coords[s[0]], r.md.coords[s[1]], r.md.coords[s[2]]);
            let nrm = cross3(sub3(p1, p0), sub3(p2, p0));
            let fc = scale3(add3(add3(p0, p1), p2), 1.0 / 3.0);
            let ordered = if dot3(nrm, sub3(fc, cen)) < 0.0 {
                [s[0], s[2], s[1]]
            } else {
                s
            };
            mesh.tri(
                [to_f32(r.md.coords[ordered[0]]), to_f32(r.md.coords[ordered[1]]), to_f32(r.md.coords[ordered[2]])],
                [cols[ordered[0]], cols[ordered[1]], cols[ordered[2]]],
            );
        }
    }

    let mut sc = Scene::new(name, unit);
    sc.meshes.push(mesh);

    if !r.md.edges.is_empty() {
        let mut lines = Lines { name: "outline".into(), positions: Vec::with_capacity(r.md.edges.len() * 4), color: [30, 34, 40] };
        for &[a, b, m] in &r.md.edges {
            let pa = to_f32(r.md.coords[a]);
            let pm = to_f32(r.md.coords[m]);
            let pb = to_f32(r.md.coords[b]);
            lines.positions.extend_from_slice(&[pa, pm, pm, pb]);
        }
        sc.lines.push(lines);
    }

    sc.legend = Some(Legend {
        title: "von Mises stress".into(),
        unit: unit.into(),
        min: lo,
        max: hi,
        bands,
    });

    let bytes = sc.to_glb().map_err(|e| InputError::new(format!("scene export failed: {e}"), None))?;
    std::fs::write(path, bytes).map_err(|e| InputError::new(format!("cannot write scene.glb: {e}"), None))?;
    let (bmin, bmax) = sc.bounds().unwrap_or(([0.0; 3], [0.0; 3]));
    Ok(json!({
        "file": "scene.glb",
        "triangles": sc.triangle_count(),
        "bounds_min": [f64::from(bmin[0]), f64::from(bmin[1]), f64::from(bmin[2])],
        "bounds_max": [f64::from(bmax[0]), f64::from(bmax[1]), f64::from(bmax[2])],
        "legend_min": lo,
        "legend_max": hi,
    }))
}

// ---------------------------------------------------------------------------------------------
// Main

fn run() -> Res<Value> {
    let req = Request::read();
    let inputs = &req.inputs;

    let part = inputs.get("part").ok_or_else(|| {
        InputError::new(
            "no part",
            Some("part: {\"kind\": \"box\", \"size\": [100, 10, 10]} (box, cylinder, tube, extrude or step)"),
        )
    })?;
    if !inputs.get("material").is_some_and(Value::is_object) {
        return Err(InputError::new(
            "no material",
            Some("material: {\"E\": 210000, \"nu\": 0.3, \"yield\": 235} in the units of the model (mm, N, MPa)"),
        ));
    }
    let h = pos(inputs.get("mesh_size"), "mesh_size").map_err(|e| {
        InputError::new(
            e.error,
            Some("mesh_size is the largest element edge, in model units; about a third of the thinnest wall is a start"),
        )
    })?;
    let unit = inputs.get("stress_unit").and_then(Value::as_str).unwrap_or("MPa");
    let step_path = inputs.get("step").and_then(Value::as_str);

    let exe = std::env::current_exe().map_err(|e| InputError::new(format!("cannot locate executable: {e}"), None))?;
    let exe_dir = exe.parent().ok_or_else(|| InputError::new("executable has no parent dir", None))?;
    let gmsh_bin = exe_dir.join("gmsh");
    if !gmsh_bin.exists() {
        return Err(InputError::new(
            format!("gmsh binary not found at {}", gmsh_bin.display()),
            Some("run sh instruments/fea3d/install.sh"),
        ));
    }
    let samples_dir = exe_dir.parent().unwrap_or(exe_dir).join("samples");

    let part_geo = build_part_geo(part, step_path, &samples_dir)?;
    let tmp_dir = PathBuf::from(".fea3d_tmp");

    let base = solve_once(&gmsh_bin, &part_geo, inputs, h, &[], &tmp_dir)?;
    let do_conv = inputs.get("convergence").and_then(Value::as_bool).unwrap_or(true);
    let conv = if do_conv {
        run_convergence(&gmsh_bin, &part_geo, inputs, h, &base, &tmp_dir)?
    } else {
        ConvResult {
            status: "notChecked",
            reason: "the convergence check was turned off".into(),
            points: Vec::new(),
            governing: None,
        }
    };

    export_step(&gmsh_bin, &part_geo, &tmp_dir, &out("part.step"))?;
    let _ = std::fs::remove_dir_all(&tmp_dir);

    let mut warnings: Vec<String> = Vec::new();
    let near_pk = !base.away[base.i_pk];
    if near_pk {
        warnings.push(format!(
            "the overall peak ({:.4}) sits at a held face: a rigid restraint is an idealisation there (no bolt, no clearance, no contact), singular at sharp edges and doubtful even when the check calls it converged. Read the peak away from supports (summary.peak_away_finest) unless the real attachment is modelled",
            base.vm[base.i_pk]
        ));
    }
    if matches!(conv.status, "singular" | "notConverged") {
        warnings.push(format!("mesh: {}", conv.reason));
    }

    let g_pt = conv.governing.and_then(|idx| conv.points.get(idx));
    let governing_value = if let Some(g) = g_pt {
        *g.values.last().unwrap_or(&base.vm[base.i_pk])
    } else if near_pk {
        base.i_free.map(|i| base.vm[i]).unwrap_or(base.vm[base.i_pk])
    } else {
        base.vm[base.i_pk]
    };

    let gp = conv.points.iter().find(|p| p.label == "peak away from supports");
    let (away_value, away_status) = if let Some(p) = gp {
        (p.values.last().copied(), p.status)
    } else if !conv.points.is_empty() && !near_pk {
        (conv.points[0].values.last().copied(), conv.points[0].status)
    } else {
        (base.i_free.map(|i| base.vm[i]), "notChecked")
    };

    let yield_str = inputs.get("material").and_then(|m| m.get("yield")).and_then(Value::as_f64);
    let sf = match yield_str {
        Some(y) if governing_value > 0.0 && conv.status != "singular" => Some(y / governing_value),
        _ => None,
    };
    let sf_away = match (yield_str, away_value) {
        (Some(y), Some(av)) if av > 0.0 && away_status != "singular" => Some(y / av),
        _ => None,
    };

    if base.eq > 1e-6 {
        warnings.push(format!("equilibrium: the reactions miss the applied load by {:.2e} of it", base.eq));
    }
    if base.residual > 1e-6 {
        warnings.push(format!("solver: relative residual {:.2e}", base.residual));
    }
    let q_min = base.md.quality.iter().copied().fold(f64::INFINITY, f64::min);
    let q_mean = base.md.quality.iter().sum::<f64>() / (base.md.quality.len().max(1) as f64);
    let q_below_0_2 = base.md.quality.iter().filter(|&&q| q < 0.2).count();
    if q_min < 0.1 {
        warnings.push(format!(
            "mesh quality: the worst element has quality {q_min:.3} (gmsh minSICN, 1 is a regular tetrahedron); stresses there are less reliable"
        ));
    }

    let mut probes = Vec::new();
    if let Some(plist) = inputs.get("probes").and_then(Value::as_array) {
        for (k, pt) in plist.iter().enumerate() {
            let a = point3(Some(pt), &format!("probes[{k}]")).map_err(|e| {
                InputError::new(e.error, Some("a probe is a point [x, y, z]; it returns the displacement and stress there"))
            })?;
            probes.push(eval_probe(&base, a));
        }
    }

    let name = inputs.get("name").and_then(Value::as_str).unwrap_or("part");
    let mut scene = write_scene(&base, name, unit, &out("scene.glb"))?;
    let pk_vm = base.vm[base.i_pk];
    let leg_max = scene["legend_max"].as_f64().unwrap_or(0.0);
    let leg_ok = (leg_max - pk_vm).abs() <= 1e-9 * pk_vm.abs().max(1e-300);
    scene["legend_max_is_reported_peak"] = json!(leg_ok);

    // Write out/nodes.csv
    let mut nodes_csv = String::from("x,y,z,ux,uy,uz,sxx,syy,szz,syz,sxz,sxy,von_mises\n");
    for i in 0..base.md.coords.len() {
        let p = base.md.coords[i];
        let u = base.disp[i];
        let s = base.stress[i];
        let vals = [p[0], p[1], p[2], u[0], u[1], u[2], s[0], s[1], s[2], s[3], s[4], s[5], base.vm[i]];
        for (k, v) in vals.iter().enumerate() {
            if k > 0 {
                nodes_csv.push(',');
            }
            nodes_csv.push_str(&fmt_g9(*v));
        }
        nodes_csv.push('\n');
    }
    std::fs::write(out("nodes.csv"), nodes_csv)
        .map_err(|e| InputError::new(format!("cannot write nodes.csv: {e}"), None))?;

    let governing_label = if let Some(g) = g_pt {
        g.label.as_str()
    } else if near_pk {
        "peak away from supports"
    } else {
        "overall peak"
    };

    let summary = json!({
        "peak_von_mises": pk_vm,
        "peak_von_mises_at": base.md.coords[base.i_pk],
        "peak_von_mises_at_support": near_pk,
        "peak_von_mises_free": base.i_free.map(|i| json!(base.vm[i])).unwrap_or(Value::Null),
        "peak_von_mises_free_at": base.i_free.map(|i| json!(base.md.coords[i])).unwrap_or(Value::Null),
        "governing_peak": governing_value,
        "peak_away_finest": away_value.map(finite_or_null).unwrap_or(Value::Null),
        "peak_away_status": away_status,
        "safety_factor_away": sf_away.map(finite_or_null).unwrap_or(Value::Null),
        "governing": governing_label,
        "safety_factor": sf.map(finite_or_null).unwrap_or(Value::Null),
        "max_displacement": base.dm[base.i_d],
        "max_displacement_at": base.md.coords[base.i_d],
        "max_displacement_vector": base.disp[base.i_d],
        "applied": base.applied,
        "reactions": base.reactions,
        "equilibrium_error": base.eq,
        "residual": base.residual,
        "solver": base.solver,
        "bbox_min": base.md.bbox[0],
        "bbox_max": base.md.bbox[1],
        "mesh_size": h,
        "elements": base.md.tet10.len(),
        "nodes": base.md.coords.len(),
        "dofs": base.ndof,
        "quality_min": q_min,
        "quality_mean": q_mean,
        "quality_below_0_2": q_below_0_2,
    });

    // Write out/results.csv
    let mut res_csv = String::from("reading,value,unit,x,y,z\n");
    let push_row = |buf: &mut String, label: &str, v: Option<f64>, un: &str, at: Option<[f64; 3]>| {
        let vs = v.map(fmt_g9).unwrap_or_default();
        let (x, y, z) = match at {
            Some(p) => (fmt_g9(p[0]), fmt_g9(p[1]), fmt_g9(p[2])),
            None => (String::new(), String::new(), String::new()),
        };
        let _ = writeln!(buf, "{label},{vs},{un},{x},{y},{z}");
    };
    push_row(&mut res_csv, "peak von Mises", Some(pk_vm), unit, Some(base.md.coords[base.i_pk]));
    push_row(
        &mut res_csv,
        "peak von Mises away from supports",
        base.i_free.map(|i| base.vm[i]),
        unit,
        base.i_free.map(|i| base.md.coords[i]),
    );
    push_row(&mut res_csv, "governing peak (finest mesh)", Some(governing_value), unit, g_pt.map(|g| g.at));
    push_row(&mut res_csv, "safety factor", sf, "", None);
    push_row(&mut res_csv, "max displacement", Some(base.dm[base.i_d]), "model length", Some(base.md.coords[base.i_d]));
    push_row(&mut res_csv, "applied x", Some(base.applied[0]), "force", None);
    push_row(&mut res_csv, "applied y", Some(base.applied[1]), "force", None);
    push_row(&mut res_csv, "applied z", Some(base.applied[2]), "force", None);
    push_row(&mut res_csv, "reaction x", Some(base.reactions[0]), "force", None);
    push_row(&mut res_csv, "reaction y", Some(base.reactions[1]), "force", None);
    push_row(&mut res_csv, "reaction z", Some(base.reactions[2]), "force", None);
    push_row(&mut res_csv, "equilibrium error", Some(base.eq), "", None);
    push_row(&mut res_csv, "elements", Some(base.md.tet10.len() as f64), "", None);
    push_row(&mut res_csv, "nodes", Some(base.md.coords.len() as f64), "", None);
    push_row(&mut res_csv, "worst element quality (minSICN)", Some(q_min), "", None);
    for p in &conv.points {
        for (k, (&sz, &val)) in p.sizes.iter().zip(p.values.iter()).enumerate() {
            let lbl = format!("convergence {} level {k} (element size {:.4})", p.label, sz);
            push_row(&mut res_csv, &lbl, Some(val), unit, Some(p.at));
        }
    }
    std::fs::write(out("results.csv"), res_csv)
        .map_err(|e| InputError::new(format!("cannot write results.csv: {e}"), None))?;

    Ok(json!({
        "summary": summary,
        "convergence": conv.to_json(),
        "warnings": warnings,
        "probes": probes,
        "scene": scene,
        "selections": base.selections,
        "stress_components": "[sxx, syy, szz, syz, sxz, sxy]",
        "files": ["scene.glb", "nodes.csv", "results.csv", "part.step"],
    }))
}

fn main() {
    match run() {
        Ok(values) => done(values),
        Err(e) => {
            let _ = std::fs::remove_dir_all(".fea3d_tmp");
            fail(&e.error, e.hint.as_deref());
        }
    }
}
