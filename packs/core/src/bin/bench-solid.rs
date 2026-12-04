#![forbid(unsafe_code)]

use bench_core_instruments::finite_json;
use bench_protocol::{Request, done, fail, out};
use bench_scene::{Finish, Mesh, Rgb, Scene};
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::f64::consts::PI;
use std::path::{Path, PathBuf};
use std::process::Command;

// ---------------------------------------------------------------- expressions

struct Expr<'a> {
    params: &'a BTreeMap<String, f64>,
}

struct Parser<'a> {
    src: &'a [u8],
    pos: usize,
    params: &'a BTreeMap<String, f64>,
}

impl<'a> Parser<'a> {
    fn new(s: &'a str, params: &'a BTreeMap<String, f64>) -> Self {
        Self { src: s.as_bytes(), pos: 0, params }
    }
    fn skip_ws(&mut self) {
        while self.pos < self.src.len() && self.src[self.pos].is_ascii_whitespace() {
            self.pos += 1;
        }
    }
    fn peek(&mut self) -> Option<u8> {
        self.skip_ws();
        self.src.get(self.pos).copied()
    }
    fn parse_all(&mut self) -> Result<f64, String> {
        let v = self.parse_add()?;
        self.skip_ws();
        if self.pos != self.src.len() {
            return Err(format!("unexpected trailing input at position {}", self.pos));
        }
        Ok(v)
    }
    fn parse_add(&mut self) -> Result<f64, String> {
        let mut lhs = self.parse_mul()?;
        loop {
            match self.peek() {
                Some(b'+') => {
                    self.pos += 1;
                    lhs += self.parse_mul()?;
                }
                Some(b'-') => {
                    self.pos += 1;
                    lhs -= self.parse_mul()?;
                }
                _ => break,
            }
        }
        Ok(lhs)
    }
    fn parse_mul(&mut self) -> Result<f64, String> {
        let mut lhs = self.parse_unary()?;
        loop {
            self.skip_ws();
            if self.pos + 1 < self.src.len() && self.src[self.pos] == b'*' && self.src[self.pos + 1] == b'*' {
                break;
            }
            match self.peek() {
                Some(b'*') => {
                    self.pos += 1;
                    lhs *= self.parse_unary()?;
                }
                Some(b'/') => {
                    self.pos += 1;
                    lhs /= self.parse_unary()?;
                }
                _ => break,
            }
        }
        Ok(lhs)
    }
    fn parse_unary(&mut self) -> Result<f64, String> {
        match self.peek() {
            Some(b'+') => {
                self.pos += 1;
                self.parse_unary()
            }
            Some(b'-') => {
                self.pos += 1;
                Ok(-self.parse_unary()?)
            }
            _ => self.parse_pow(),
        }
    }
    fn parse_pow(&mut self) -> Result<f64, String> {
        let base = self.parse_primary()?;
        self.skip_ws();
        if self.pos + 1 < self.src.len() && self.src[self.pos] == b'*' && self.src[self.pos + 1] == b'*' {
            self.pos += 2;
            let exp = self.parse_unary()?;
            return Ok(base.powf(exp));
        }
        Ok(base)
    }
    fn parse_primary(&mut self) -> Result<f64, String> {
        match self.peek() {
            Some(b'(') => {
                self.pos += 1;
                let v = self.parse_add()?;
                if self.peek() != Some(b')') {
                    return Err("expected ')'".into());
                }
                self.pos += 1;
                Ok(v)
            }
            Some(c) if c.is_ascii_digit() || c == b'.' => {
                let start = self.pos;
                while self.pos < self.src.len() && (self.src[self.pos].is_ascii_digit() || self.src[self.pos] == b'.') {
                    self.pos += 1;
                }
                if self.pos < self.src.len() && (self.src[self.pos] == b'e' || self.src[self.pos] == b'E') {
                    self.pos += 1;
                    if self.pos < self.src.len() && (self.src[self.pos] == b'+' || self.src[self.pos] == b'-') {
                        self.pos += 1;
                    }
                    while self.pos < self.src.len() && self.src[self.pos].is_ascii_digit() {
                        self.pos += 1;
                    }
                }
                let s = std::str::from_utf8(&self.src[start..self.pos]).map_err(|_| "invalid utf8")?;
                s.parse::<f64>().map_err(|e| format!("bad number {s:?}: {e}"))
            }
            Some(c) if c.is_ascii_alphabetic() || c == b'_' => {
                let start = self.pos;
                while self.pos < self.src.len() && (self.src[self.pos].is_ascii_alphanumeric() || self.src[self.pos] == b'_') {
                    self.pos += 1;
                }
                let ident = std::str::from_utf8(&self.src[start..self.pos]).map_err(|_| "invalid utf8")?;
                if self.peek() == Some(b'(') {
                    self.pos += 1;
                    let mut args = Vec::new();
                    if self.peek() != Some(b')') {
                        loop {
                            args.push(self.parse_add()?);
                            if self.peek() == Some(b',') {
                                self.pos += 1;
                            } else {
                                break;
                            }
                        }
                    }
                    if self.peek() != Some(b')') {
                        return Err(format!("expected ')' after {ident}(...)"));
                    }
                    self.pos += 1;
                    eval_func(ident, &args)
                } else if let Some(&v) = self.params.get(ident) {
                    Ok(v)
                } else if ident == "pi" {
                    Ok(PI)
                } else {
                    let keys: Vec<&String> = self.params.keys().collect();
                    Err(format!("unknown name {ident:?}; parameters are {keys:?}"))
                }
            }
            Some(c) => Err(format!("unexpected character {:?}", c as char)),
            None => Err("unexpected end of expression".into()),
        }
    }
}

fn eval_func(name: &str, args: &[f64]) -> Result<f64, String> {
    match (name, args.len()) {
        ("sqrt", 1) => Ok(args[0].sqrt()),
        ("sin", 1) => Ok(args[0].to_radians().sin()),
        ("cos", 1) => Ok(args[0].to_radians().cos()),
        ("tan", 1) => Ok(args[0].to_radians().tan()),
        ("atan", 1) => Ok(args[0].atan().to_degrees()),
        ("abs", 1) => Ok(args[0].abs()),
        ("min", n) if n >= 1 => Ok(args.iter().copied().fold(f64::INFINITY, f64::min)),
        ("max", n) if n >= 1 => Ok(args.iter().copied().fold(f64::NEG_INFINITY, f64::max)),
        _ => Err(format!("function {name} with {} args is not allowed", args.len())),
    }
}

impl<'a> Expr<'a> {
    fn eval(&self, v: Option<&Value>, where_: &str) -> f64 {
        let Some(v) = v else {
            fail(&format!("{where_}: missing number"), Some("give a number or an expression over the parameters"));
        };
        if v.is_boolean() {
            fail(&format!("{where_}: {v} is not a number"), Some("give a number or an expression over the parameters"));
        }
        if let Some(f) = v.as_f64() {
            return f;
        }
        if let Some(s) = v.as_str() {
            let mut p = Parser::new(s, self.params);
            match p.parse_all() {
                Ok(val) => return val,
                Err(e) => fail(
                    &format!("{where_}: cannot evaluate {s:?} ({e})"),
                    Some("expressions use numbers, parameter names, + - * / ** ( ), pi, sqrt, sin/cos/tan (degrees), atan, abs, min, max"),
                ),
            }
        }
        fail(&format!("{where_}: {v} is not a number"), Some("give a number or an expression over the parameters, such as \"L / 2\""));
    }

    fn vec(&self, v: Option<&Value>, where_: &str, n: usize) -> Vec<f64> {
        let Some(arr) = v.and_then(Value::as_array) else {
            fail(&format!("{where_}: needs a list of {n} numbers"), Some("for example [0, 0, 0]"));
        };
        if arr.len() != n {
            fail(&format!("{where_}: needs a list of {n} numbers, got {}", arr.len()), Some("for example [0, 0, 0]"));
        }
        arr.iter().enumerate().map(|(i, x)| self.eval(Some(x), &format!("{where_}[{i}]"))).collect()
    }
}

fn resolve_parameters(declared: &Value, overrides: &Value) -> BTreeMap<String, f64> {
    let Some(decl) = declared.as_object() else {
        fail("model.parameters must be an object {name: number or expression}", None);
    };
    let ov_map = overrides.as_object().cloned().unwrap_or_default();
    let unknown: Vec<&String> = ov_map.keys().filter(|k| !decl.contains_key(*k)).collect();
    if !unknown.is_empty() {
        let known: Vec<&String> = decl.keys().collect();
        fail(&format!("parameters {unknown:?} are not in the model"), Some(&format!("the model's parameters are {known:?}")));
    }
    let mut left: BTreeMap<String, Value> = BTreeMap::new();
    for (k, v) in decl {
        left.insert(k.clone(), v.clone());
    }
    for (k, v) in ov_map {
        left.insert(k, v);
    }
    let mut vals: BTreeMap<String, f64> = BTreeMap::new();
    let max_iter = left.len() + 1;
    for _ in 0..max_iter {
        let mut progress = false;
        let keys: Vec<String> = left.keys().cloned().collect();
        for k in keys {
            let v = &left[&k];
            let parsed = if v.is_boolean() {
                Err("bool".into())
            } else if let Some(f) = v.as_f64() {
                Ok(f)
            } else if let Some(s) = v.as_str() {
                Parser::new(s, &vals).parse_all()
            } else {
                Err("not a number".into())
            };
            if let Ok(f) = parsed {
                vals.insert(k.clone(), f);
                left.remove(&k);
                progress = true;
            }
        }
        if left.is_empty() || !progress {
            break;
        }
    }
    if !left.is_empty() {
        let rem: Vec<&String> = left.keys().collect();
        fail(&format!("parameters {rem:?} cannot be evaluated"), Some("check for unknown names or a cycle among parameter expressions"));
    }
    vals
}

fn valid_name(s: &str) -> bool {
    let b = s.as_bytes();
    if b.is_empty() || b.len() > 40 || !b[0].is_ascii_lowercase() {
        return false;
    }
    b[1..].iter().all(|&c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_')
}

// ---------------------------------------------------------------- vector / matrix helpers

fn norm3(v: [f64; 3]) -> f64 {
    (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt()
}

fn dot3(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross3(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

fn unit3(v: &[f64], where_: &str) -> [f64; 3] {
    let a = [v[0], v[1], v[2]];
    let n = norm3(a);
    if n == 0.0 {
        fail(&format!("{where_}: zero vector"), Some("give a direction such as [0, 0, 1]"));
    }
    [a[0] / n, a[1] / n, a[2] / n]
}

fn rot_mat(axis: [f64; 3], deg: f64) -> [[f64; 3]; 3] {
    let [x, y, z] = axis;
    let r = deg.to_radians();
    let (c, s) = (r.cos(), r.sin());
    let cc = 1.0 - c;
    [
        [c + x * x * cc, x * y * cc - z * s, x * z * cc + y * s],
        [y * x * cc + z * s, c + y * y * cc, y * z * cc - x * s],
        [z * x * cc - y * s, z * y * cc + x * s, c + z * z * cc],
    ]
}

fn matmul3(a: [[f64; 3]; 3], b: [[f64; 3]; 3]) -> [[f64; 3]; 3] {
    let mut out = [[0.0; 3]; 3];
    for i in 0..3 {
        for j in 0..3 {
            out[i][j] = a[i][0] * b[0][j] + a[i][1] * b[1][j] + a[i][2] * b[2][j];
        }
    }
    out
}

fn axis_vec(ev: &Expr, v: Option<&Value>, where_: &str) -> [f64; 3] {
    if let Some(s) = v.and_then(Value::as_str) {
        match s {
            "X" => return [1.0, 0.0, 0.0],
            "Y" => return [0.0, 1.0, 0.0],
            "Z" => return [0.0, 0.0, 1.0],
            _ => {}
        }
    }
    let vec = ev.vec(v, where_, 3);
    unit3(&vec, where_)
}

// ---------------------------------------------------------------- SolidCraft command builder

struct Build<'a> {
    ev: &'a Expr<'a>,
    cmds: Vec<Value>,
    where_: Vec<String>,
    tools: usize,
}

impl<'a> Build<'a> {
    fn new(ev: &'a Expr<'a>) -> Self {
        Self { ev, cmds: Vec::new(), where_: Vec::new(), tools: 0 }
    }
    fn add(&mut self, cmd: &str, params: Value, where_: impl Into<String>) {
        self.cmds.push(json!({"command": cmd, "params": params}));
        self.where_.push(where_.into());
    }
    fn tool(&mut self) -> String {
        self.tools += 1;
        format!("tool_{}", self.tools)
    }
    fn feature(&mut self, inst_name: &str, part_name: &str, f: &Value, i: usize, first: bool) {
        let base_where = format!("part {part_name:?} feature {}", i + 1);
        let Some(fo) = f.as_object() else {
            fail(&format!("{base_where}: a feature is an object with \"op\""), Some("op: box, cylinder, extrude, hole, fillet or chamfer"));
        };
        let Some(op) = fo.get("op").and_then(Value::as_str) else {
            fail(&format!("{base_where}: a feature is an object with \"op\""), Some("op: box, cylinder, extrude, hole, fillet or chamfer"));
        };
        let where_ = format!("{base_where} ({op})");
        let mode = fo.get("mode").and_then(Value::as_str).unwrap_or("add");
        let combine_op = match mode {
            "add" => "join",
            "cut" => "cut",
            "intersect" => "intersect",
            _ => fail(&format!("{where_}: mode {mode:?}"), Some("mode is add, cut or intersect")),
        };
        match op {
            "box" | "cylinder" | "extrude" => {
                if first && mode != "add" {
                    fail(&format!("{where_}: the first feature must add material"), Some("start the part with a box, cylinder or extrude in mode add"));
                }
                let name = if first { inst_name.to_string() } else { self.tool() };
                if op == "box" {
                    let size = self.ev.vec(fo.get("size"), &format!("{where_} size"), 3);
                    if size.iter().copied().fold(f64::INFINITY, f64::min) <= 0.0 {
                        fail(&format!("{where_}: size {size:?} must be positive"), Some("size: [length x, width y, height z] in mm"));
                    }
                    let mut p = Map::new();
                    p.insert("length".into(), json!(size[0]));
                    p.insert("width".into(), json!(size[1]));
                    p.insert("height".into(), json!(size[2]));
                    p.insert("operation".into(), json!("new"));
                    p.insert("body_name".into(), json!(name));
                    if let Some(c) = fo.get("center") {
                        p.insert("center".into(), json!(self.ev.vec(Some(c), &format!("{where_} center"), 3)));
                    } else {
                        let corner = if let Some(c) = fo.get("corner") {
                            self.ev.vec(Some(c), &format!("{where_} corner"), 3)
                        } else {
                            vec![0.0, 0.0, 0.0]
                        };
                        p.insert("corner".into(), json!(corner));
                    }
                    self.add("solid.box", Value::Object(p), &where_);
                } else if op == "cylinder" {
                    let r = if let Some(rv) = fo.get("radius") {
                        self.ev.eval(Some(rv), &format!("{where_} radius"))
                    } else {
                        self.ev.eval(fo.get("diameter"), &format!("{where_} diameter")) / 2.0
                    };
                    let h = self.ev.eval(fo.get("height"), &format!("{where_} height"));
                    if r <= 0.0 || h <= 0.0 {
                        fail(&format!("{where_}: radius {r} and height {h} must be positive"), None);
                    }
                    let ax = if let Some(av) = fo.get("axis") {
                        axis_vec(self.ev, Some(av), &format!("{where_} axis"))
                    } else {
                        [0.0, 0.0, 1.0]
                    };
                    let base = if let Some(bv) = fo.get("base") {
                        self.ev.vec(Some(bv), &format!("{where_} base"), 3)
                    } else {
                        vec![0.0, 0.0, 0.0]
                    };
                    self.add(
                        "solid.cylinder",
                        json!({"radius": r, "height": h, "base": base, "axis": ax, "operation": "new", "body_name": name}),
                        &where_,
                    );
                } else {
                    let Some(prof) = fo.get("profile").and_then(Value::as_array) else {
                        fail(&format!("{where_}: profile needs 3 or more [x, y] points"), Some("a closed polygon in the sketch plane, without repeating the first point"));
                    };
                    if prof.len() < 3 {
                        fail(&format!("{where_}: profile needs 3 or more [x, y] points"), Some("a closed polygon in the sketch plane, without repeating the first point"));
                    }
                    let mut pts: Vec<Vec<f64>> = prof
                        .iter()
                        .enumerate()
                        .map(|(j, pt)| self.ev.vec(Some(pt), &format!("{where_} profile[{j}]"), 2))
                        .collect();
                    let origin = if let Some(ov) = fo.get("origin") {
                        self.ev.vec(Some(ov), &format!("{where_} origin"), 3)
                    } else {
                        vec![0.0, 0.0, 0.0]
                    };
                    let xd = if let Some(xv) = fo.get("x_dir") {
                        unit3(&self.ev.vec(Some(xv), &format!("{where_} x_dir"), 3), &where_)
                    } else {
                        [1.0, 0.0, 0.0]
                    };
                    let yd = if let Some(yv) = fo.get("y_dir") {
                        unit3(&self.ev.vec(Some(yv), &format!("{where_} y_dir"), 3), &where_)
                    } else {
                        [0.0, 1.0, 0.0]
                    };
                    if dot3(xd, yd).abs() > 1e-9 {
                        fail(&format!("{where_}: x_dir and y_dir must be perpendicular"), None);
                    }
                    let d = self.ev.eval(fo.get("distance"), &format!("{where_} distance"));
                    if d <= 0.0 {
                        fail(&format!("{where_}: distance {d} must be positive"), Some("extrusion goes along x_dir x y_dir; use direction negative or symmetric to change that"));
                    }
                    let sk = format!("sk_{inst_name}_{}", i + 1);
                    let first_pt = pts[0].clone();
                    pts.push(first_pt);
                    let dir = fo.get("direction").and_then(Value::as_str).unwrap_or("positive");
                    self.add("sketch.create", json!({"plane": {"origin": origin, "x_dir": xd, "y_dir": yd}, "name": sk}), &where_);
                    self.add("sketch.line", json!({"points": pts}), &where_);
                    self.add("sketch.finish", json!({}), &where_);
                    self.add(
                        "solid.extrude",
                        json!({"sketch": sk, "distance": d, "direction": dir, "operation": "new", "body_name": name}),
                        &where_,
                    );
                }
                if !first {
                    self.add("solid.combine", json!({"target": inst_name, "tools": [name], "operation": combine_op}), &where_);
                }
            }
            "hole" => {
                if first {
                    fail(&format!("{where_}: a part cannot start with a hole"), None);
                }
                let d = self.ev.eval(fo.get("diameter"), &format!("{where_} diameter"));
                let pos = self.ev.vec(fo.get("at"), &format!("{where_} at"), 3);
                let mut p = Map::new();
                p.insert("position".into(), json!(pos));
                p.insert("diameter".into(), json!(d));
                p.insert("targets".into(), json!([inst_name]));
                if let Some(dv) = fo.get("direction") {
                    p.insert("direction".into(), json!(unit3(&self.ev.vec(Some(dv), &format!("{where_} direction"), 3), &where_)));
                }
                if let Some(dep) = fo.get("depth") {
                    p.insert("depth".into(), json!(self.ev.eval(Some(dep), &format!("{where_} depth"))));
                }
                self.add("solid.hole", Value::Object(p), &where_);
            }
            "fillet" | "chamfer" => {
                if first {
                    fail(&format!("{where_}: a part cannot start with a {op}"), None);
                }
                let Some(edges) = fo.get("edges").and_then(Value::as_array) else {
                    fail(&format!("{where_}: edges: a list of [x, y, z] points, each on an edge to round or cut"), None);
                };
                if edges.is_empty() {
                    fail(&format!("{where_}: edges: a list of [x, y, z] points, each on an edge to round or cut"), None);
                }
                let ev_edges: Vec<Vec<f64>> = edges
                    .iter()
                    .enumerate()
                    .map(|(j, e)| self.ev.vec(Some(e), &format!("{where_} edges[{j}]"), 3))
                    .collect();
                let mut p = Map::new();
                p.insert("edges".into(), json!(ev_edges));
                p.insert("body".into(), json!(inst_name));
                if op == "fillet" {
                    p.insert("radius".into(), json!(self.ev.eval(fo.get("radius"), &format!("{where_} radius"))));
                } else {
                    p.insert("distance".into(), json!(self.ev.eval(fo.get("distance"), &format!("{where_} distance"))));
                }
                self.add(&format!("solid.{op}"), Value::Object(p), &where_);
            }
            _ => fail(&format!("{where_}: unknown op {op:?}"), Some("op: box, cylinder, extrude, hole, fillet or chamfer")),
        }
    }
}

fn placement(ev: &Expr, inst: &Map<String, Value>, where_: &str) -> ([[f64; 3]; 3], [f64; 3]) {
    let mut r = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    if let Some(rots) = inst.get("rotate").and_then(Value::as_array) {
        for (j, rv) in rots.iter().enumerate() {
            let Some(ro) = rv.as_object() else {
                fail(&format!("{where_} rotate[{j}]: {{\"axis\": \"X\"|\"Y\"|\"Z\"|[x,y,z], \"deg\": angle}}"), None);
            };
            if !ro.contains_key("axis") || !ro.contains_key("deg") {
                fail(&format!("{where_} rotate[{j}]: {{\"axis\": \"X\"|\"Y\"|\"Z\"|[x,y,z], \"deg\": angle}}"), None);
            }
            let ax = axis_vec(ev, ro.get("axis"), &format!("{where_} rotate[{j}] axis"));
            let deg = ev.eval(ro.get("deg"), &format!("{where_} rotate[{j}] deg"));
            r = matmul3(rot_mat(ax, deg), r);
        }
    }
    let t = if let Some(pv) = inst.get("position") {
        let v = ev.vec(Some(pv), &format!("{where_} position"), 3);
        [v[0], v[1], v[2]]
    } else {
        [0.0, 0.0, 0.0]
    };
    (r, t)
}

fn is_identity_placement(r: [[f64; 3]; 3], t: [f64; 3]) -> bool {
    let eye = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    for i in 0..3 {
        if t[i] != 0.0 {
            return false;
        }
        for j in 0..3 {
            if (r[i][j] - eye[i][j]).abs() > 1e-12 {
                return false;
            }
        }
    }
    true
}

// ---------------------------------------------------------------- run SolidCraft CLI

fn find_cli() -> PathBuf {
    if let Ok(dir) = std::env::var("BENCH_INSTRUMENT_DIR") {
        let p = PathBuf::from(dir).join("bin").join("solidcraft-cli");
        if p.exists() {
            return p;
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(parent) = exe.parent() {
            let p = parent.join("solidcraft-cli");
            if p.exists() {
                return p;
            }
        }
    }
    PathBuf::from("bin/solidcraft-cli")
}

fn run_cli(cli: &Path, cmds: &[Value], where_: &[String], tag: &str) -> Vec<Value> {
    let script = format!("work/{tag}.json");
    let out_path = format!("work/{tag}_results.json");
    let body = serde_json::to_string_pretty(&json!({"commands": cmds})).unwrap();
    if let Err(e) = std::fs::write(&script, body) {
        fail(&format!("cannot write {script}: {e}"), None);
    }
    let output = Command::new(cli)
        .args(["run", &script, "--results", "--json-out", &out_path, "--quiet"])
        .output()
        .unwrap_or_else(|e| fail(&format!("failed to run solidcraft-cli: {e}"), None));
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    fn tail(s: &str) -> &str {
        if s.len() > 4000 {
            let mut idx = s.len() - 4000;
            while !s.is_char_boundary(idx) {
                idx += 1;
            }
            &s[idx..]
        } else {
            s
        }
    }
    print!("{}", tail(&stdout));
    eprint!("{}", tail(&stderr));
    if !output.status.success() {
        let msg = stderr.trim().lines().last().unwrap_or("(no message)");
        let what = extract_step_number(msg)
            .and_then(|n| if n > 0 && n <= where_.len() { Some(where_[n - 1].as_str()) } else { None })
            .unwrap_or("the model");
        fail(
            &format!("SolidCraft refused {what}: {msg}"),
            Some("check that feature's positions (a hole's point must lie on a face of its part, a fillet's point on an edge) and sizes"),
        );
    }
    let text = std::fs::read_to_string(&out_path).unwrap_or_else(|e| fail(&format!("cannot read {out_path}: {e}"), None));
    let v: Value = serde_json::from_str(&text).unwrap_or_else(|e| fail(&format!("invalid JSON in {out_path}: {e}"), None));
    v.as_array().cloned().unwrap_or_default()
}

fn extract_step_number(msg: &str) -> Option<usize> {
    let idx = msg.find("step ")?;
    let rest = &msg[idx + 5..];
    let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
    digits.parse().ok()
}

// ---------------------------------------------------------------- OBJ reader

fn read_obj(path: &str) -> (Vec<[f32; 3]>, Vec<[f32; 3]>, Vec<u32>) {
    let text = std::fs::read_to_string(path).unwrap_or_else(|e| fail(&format!("cannot read {path}: {e}"), None));
    let mut v_list: Vec<[f32; 3]> = Vec::new();
    let mut n_list: Vec<[f32; 3]> = Vec::new();
    let mut key_map: HashMap<(usize, isize), u32> = HashMap::new();
    let mut pos: Vec<[f32; 3]> = Vec::new();
    let mut nor: Vec<[f32; 3]> = Vec::new();
    let mut indices: Vec<u32> = Vec::new();

    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("v ") {
            let mut it = rest.split_whitespace();
            if let (Some(a), Some(b), Some(c)) = (it.next(), it.next(), it.next()) {
                if let (Ok(x), Ok(y), Ok(z)) = (a.parse::<f32>(), b.parse::<f32>(), c.parse::<f32>()) {
                    v_list.push([x, y, z]);
                }
            }
        } else if let Some(rest) = line.strip_prefix("vn ") {
            let mut it = rest.split_whitespace();
            if let (Some(a), Some(b), Some(c)) = (it.next(), it.next(), it.next()) {
                if let (Ok(x), Ok(y), Ok(z)) = (a.parse::<f32>(), b.parse::<f32>(), c.parse::<f32>()) {
                    n_list.push([x, y, z]);
                }
            }
        } else if let Some(rest) = line.strip_prefix("f ") {
            let mut corners: Vec<u32> = Vec::new();
            for tok in rest.split_whitespace() {
                let parts: Vec<&str> = tok.split('/').collect();
                let vi: usize = parts[0].parse::<usize>().unwrap_or(1).saturating_sub(1);
                let ni: isize = if parts.len() > 2 && !parts[2].is_empty() {
                    parts[2].parse::<isize>().unwrap_or(0) - 1
                } else {
                    -1
                };
                let idx = *key_map.entry((vi, ni)).or_insert_with(|| {
                    let id = pos.len() as u32;
                    let p = v_list.get(vi).copied().unwrap_or([0.0; 3]);
                    let n = if ni >= 0 { n_list.get(ni as usize).copied().unwrap_or([0.0, 0.0, 1.0]) } else { [0.0, 0.0, 1.0] };
                    pos.push([p[0], p[2], -p[1]]);
                    nor.push([n[0], n[2], -n[1]]);
                    id
                });
                corners.push(idx);
            }
            for j in 1..corners.len().saturating_sub(1) {
                indices.push(corners[0]);
                indices.push(corners[j]);
                indices.push(corners[j + 1]);
            }
        }
    }
    (pos, nor, indices)
}

fn part_color(part: &Map<String, Value>) -> Rgb {
    if let Some(arr) = part.get("color").and_then(Value::as_array) {
        if arr.len() >= 3 {
            return [
                arr[0].as_u64().unwrap_or(180) as u8,
                arr[1].as_u64().unwrap_or(184) as u8,
                arr[2].as_u64().unwrap_or(190) as u8,
            ];
        }
    }
    let m = part.get("material").and_then(Value::as_str).unwrap_or("").to_lowercase();
    let palette: [(&str, Rgb); 5] = [
        ("steel", [196, 200, 206]),
        ("aluminium", [214, 218, 224]),
        ("tungsten", [120, 124, 132]),
        ("brass", [200, 168, 90]),
        ("copper", [190, 120, 80]),
    ];
    for (k, c) in palette {
        if m.contains(k) {
            return c;
        }
    }
    [180, 184, 190]
}

// ---------------------------------------------------------------- drawing_data port

const TOL_OVERLAP_MM: f64 = 1e-3;

fn principal_views() -> [(&'static str, f64, f64); 4] {
    [
        ("front", 0.0, 0.0),
        ("top", 0.0, 90.0),
        ("right", -90.0, 0.0),
        ("iso", -45.0, (1.0_f64 / 2.0_f64.sqrt()).atan().to_degrees()),
    ]
}

fn camera_vectors(yaw: f64, pitch: f64) -> ([f64; 3], [f64; 3], [f64; 3]) {
    let (y, p) = (yaw.to_radians(), pitch.to_radians());
    let d = [y.sin() * p.cos(), y.cos() * p.cos(), -p.sin()];
    let right = [y.cos(), -y.sin(), 0.0];
    let up = cross3(right, d);
    (d, right, up)
}

fn clean_zero3(v: [f64; 3]) -> [f64; 3] {
    [
        if v[0].abs() < 1e-15 { 0.0 } else { v[0] },
        if v[1].abs() < 1e-15 { 0.0 } else { v[1] },
        if v[2].abs() < 1e-15 { 0.0 } else { v[2] },
    ]
}

fn view_command(path: &str, yaw: f64, pitch: f64) -> Value {
    json!({
        "command": "file.export_view_dxf",
        "params": {
            "camera": {"target": [0, 0, 0], "yaw": yaw.to_radians(), "pitch": pitch.to_radians(), "distance": 10000, "fov": 0},
            "hidden": "dashed",
            "curves": "arcs",
            "zero": "origin",
            "tolerance": 0.001,
            "path": path
        }
    })
}

fn view_spec(name: &str, yaw: f64, pitch: f64, kind: &str, about: Option<&str>) -> Map<String, Value> {
    let (d, r, u) = camera_vectors(yaw, pitch);
    let mut s = Map::new();
    s.insert("name".into(), json!(name));
    s.insert("kind".into(), json!(kind));
    s.insert("yaw_deg".into(), json!(yaw));
    s.insert("pitch_deg".into(), json!(pitch));
    s.insert("dir".into(), json!(clean_zero3(d)));
    s.insert("right".into(), json!(clean_zero3(r)));
    s.insert("up".into(), json!(clean_zero3(u)));
    if let Some(ab) = about {
        s.insert("about".into(), json!(ab));
    }
    s
}

fn aux_views(faces: &[Value]) -> Vec<(String, f64, f64, String)> {
    let mut out = Vec::new();
    let mut seen: Vec<[f64; 3]> = Vec::new();
    for f in faces {
        let Some(c) = f.get("cylinder").and_then(Value::as_object) else {
            continue;
        };
        let Some(ax_arr) = c.get("axis").and_then(Value::as_array) else {
            continue;
        };
        if ax_arr.len() < 3 {
            continue;
        }
        let mut a = [
            ax_arr[0].as_f64().unwrap_or(0.0),
            ax_arr[1].as_f64().unwrap_or(0.0),
            ax_arr[2].as_f64().unwrap_or(0.0),
        ];
        let n = norm3(a);
        if n == 0.0 {
            continue;
        }
        a = [a[0] / n, a[1] / n, a[2] / n];
        if a[0].abs().max(a[1].abs()).max(a[2].abs()) > 1.0 - 1e-9 {
            continue;
        }
        if a[1] < 0.0 || (a[1].abs() < 1e-12 && a[0] < 0.0) {
            a = [-a[0], -a[1], -a[2]];
        }
        if seen.iter().any(|&b| (dot3(a, b).abs() - 1.0).abs() < 1e-9) {
            continue;
        }
        seen.push(a);
        let pitch = -a[2].clamp(-1.0, 1.0).asin().to_degrees();
        let yaw = a[0].atan2(a[1]).to_degrees();
        let fname = f.get("name").and_then(Value::as_str).unwrap_or("");
        let about = format!("looking along the axis of face {fname} ({:.6}, {:.6}, {:.6})", a[0], a[1], a[2]);
        out.push((format!("aux{}", seen.len()), yaw, pitch, about));
    }
    out
}

#[derive(Clone)]
enum Ent {
    Line([f64; 2], [f64; 2]),
    Poly(Vec<[f64; 2]>, bool),
    Circle([f64; 2], f64),
    Arc([f64; 2], f64, f64, f64),
}

fn parse_dxf(path: &str) -> (Vec<Ent>, Vec<Ent>) {
    let text = std::fs::read_to_string(path).unwrap_or_default();
    let lines: Vec<&str> = text.lines().map(str::trim).collect();
    let mut ents_raw: Vec<(String, Vec<(&str, &str)>)> = Vec::new();
    let mut insec = false;
    let mut i = 0;
    while i + 1 < lines.len() {
        let (c, v) = (lines[i], lines[i + 1]);
        i += 2;
        if c == "2" && v == "ENTITIES" {
            insec = true;
            continue;
        }
        if insec && c == "0" && v == "ENDSEC" {
            break;
        }
        if !insec {
            continue;
        }
        if c == "0" {
            ents_raw.push((v.to_string(), Vec::new()));
        } else if let Some(last) = ents_raw.last_mut() {
            last.1.push((c, v));
        }
    }
    let mut vis = Vec::new();
    let mut hid = Vec::new();
    for (t, g) in ents_raw {
        let layer = g.iter().find(|&&(c, _)| c == "8").map(|&(_, v)| v).unwrap_or("");
        let floats = |code: &str| -> Vec<f64> {
            g.iter().filter(|&&(c, _)| c == code).filter_map(|&(_, v)| v.parse::<f64>().ok()).collect()
        };
        let ent = match t.as_str() {
            "LINE" => {
                let (x0, y0, x1, y1) = (floats("10"), floats("20"), floats("11"), floats("21"));
                if x0.is_empty() || y0.is_empty() || x1.is_empty() || y1.is_empty() {
                    continue;
                }
                Ent::Line([x0[0], y0[0]], [x1[0], y1[0]])
            }
            "LWPOLYLINE" => {
                let (xs, ys) = (floats("10"), floats("20"));
                let closed = g.iter().any(|&(c, v)| c == "70" && v.parse::<i64>().map(|n| (n & 1) != 0).unwrap_or(false));
                let pts: Vec<[f64; 2]> = xs.into_iter().zip(ys).map(|(x, y)| [x, y]).collect();
                Ent::Poly(pts, closed)
            }
            "CIRCLE" => {
                let (x, y, r) = (floats("10"), floats("20"), floats("40"));
                if x.is_empty() || y.is_empty() || r.is_empty() {
                    continue;
                }
                Ent::Circle([x[0], y[0]], r[0])
            }
            "ARC" => {
                let (x, y, r, a0, a1) = (floats("10"), floats("20"), floats("40"), floats("50"), floats("51"));
                if x.is_empty() || y.is_empty() || r.is_empty() || a0.is_empty() || a1.is_empty() {
                    continue;
                }
                Ent::Arc([x[0], y[0]], r[0], a0[0], a1[0])
            }
            _ => continue,
        };
        if layer.to_uppercase().starts_with("HIDDEN") {
            hid.push(ent);
        } else {
            vis.push(ent);
        }
    }
    (vis, hid)
}

fn near_any(p: [f64; 2], segs: &[([f64; 2], [f64; 2])], arcs: &[&Ent], tol: f64) -> bool {
    for &(a, b) in segs {
        let ab = [b[0] - a[0], b[1] - a[1]];
        let l2 = (ab[0] * ab[0] + ab[1] * ab[1]).max(1e-300);
        let t = (((p[0] - a[0]) * ab[0] + (p[1] - a[1]) * ab[1]) / l2).clamp(0.0, 1.0);
        let dx = p[0] - (a[0] + t * ab[0]);
        let dy = p[1] - (a[1] + t * ab[1]);
        if dx.hypot(dy) < tol {
            return true;
        }
    }
    for e in arcs {
        match e {
            Ent::Circle(c, r) => {
                let dr = ((p[0] - c[0]).hypot(p[1] - c[1]) - r).abs();
                if dr < tol {
                    return true;
                }
            }
            Ent::Arc(c, r, a0, a1) => {
                let dr = ((p[0] - c[0]).hypot(p[1] - c[1]) - r).abs();
                if dr < tol {
                    let ang = (p[1] - c[1]).atan2(p[0] - c[0]).to_degrees().rem_euclid(360.0);
                    let aa0 = a0.rem_euclid(360.0);
                    let aa1 = a1.rem_euclid(360.0);
                    let inside = if aa0 <= aa1 { ang >= aa0 && ang <= aa1 } else { ang >= aa0 || ang <= aa1 };
                    if inside {
                        return true;
                    }
                }
            }
            _ => {}
        }
    }
    false
}

fn filter_hidden(vis: &[Ent], hid: &[Ent], tol: f64) -> Vec<Ent> {
    let mut segs: Vec<([f64; 2], [f64; 2])> = Vec::new();
    let mut arcs: Vec<&Ent> = Vec::new();
    for e in vis {
        match e {
            Ent::Line(a, b) => segs.push((*a, *b)),
            Ent::Poly(pts, _) => {
                for w in pts.windows(2) {
                    segs.push((w[0], w[1]));
                }
            }
            Ent::Circle(_, _) | Ent::Arc(_, _, _, _) => arcs.push(e),
        }
    }
    let mut out = Vec::new();
    for e in hid {
        match e {
            Ent::Circle(c, r) => {
                let all_covered = (0..9).all(|k| {
                    let ang = (k as f64 * 45.0).to_radians();
                    near_any([c[0] + r * ang.cos(), c[1] + r * ang.sin()], &segs, &arcs, tol)
                });
                if !all_covered {
                    out.push(e.clone());
                }
            }
            Ent::Arc(c, r, a0, a1) => {
                let aa1 = if *a1 <= *a0 { *a1 + 360.0 } else { *a1 };
                let all_covered = (0..9).all(|k| {
                    let ang = (a0 + (aa1 - a0) * (k as f64) / 8.0).to_radians();
                    near_any([c[0] + r * ang.cos(), c[1] + r * ang.sin()], &segs, &arcs, tol)
                });
                if !all_covered {
                    out.push(e.clone());
                }
            }
            Ent::Line(a, b) => {
                let pts = [*a, *b];
                let m = [(a[0] + b[0]) * 0.5, (a[1] + b[1]) * 0.5];
                if !(near_any(pts[0], &segs, &arcs, tol) && near_any(m, &segs, &arcs, tol) && near_any(pts[1], &segs, &arcs, tol)) {
                    out.push(Ent::Poly(vec![*a, *b], false));
                }
            }
            Ent::Poly(pts, _) => {
                if pts.len() < 2 {
                    continue;
                }
                let near_p: Vec<bool> = pts.iter().map(|&p| near_any(p, &segs, &arcs, tol)).collect();
                let mut keep: Vec<[f64; 2]> = Vec::new();
                for i in 0..pts.len() - 1 {
                    let m = [(pts[i][0] + pts[i + 1][0]) * 0.5, (pts[i][1] + pts[i + 1][1]) * 0.5];
                    let covered = near_p[i] && near_any(m, &segs, &arcs, tol) && near_p[i + 1];
                    if covered {
                        if keep.len() > 1 {
                            out.push(Ent::Poly(keep, false));
                        }
                        keep = Vec::new();
                    } else {
                        if keep.is_empty() {
                            keep.push(pts[i]);
                        }
                        keep.push(pts[i + 1]);
                    }
                }
                if keep.len() > 1 {
                    out.push(Ent::Poly(keep, false));
                }
            }
        }
    }
    out
}

fn count_edges(ents: &[Ent], tol: f64, corner_deg: f64) -> usize {
    let mut segs: Vec<([f64; 2], [f64; 2])> = Vec::new();
    let mut n = 0usize;
    for e in ents {
        match e {
            Ent::Circle(_, _) => n += 1,
            Ent::Arc(c, r, a0, a1) => {
                let aa1 = if *a1 > *a0 { *a1 } else { *a1 + 360.0 };
                let k = (((aa1 - a0) / 5.0) as usize + 1).max(2);
                let mut pts = Vec::with_capacity(k);
                for j in 0..k {
                    let ang = (a0 + (aa1 - a0) * (j as f64) / ((k - 1) as f64)).to_radians();
                    pts.push([c[0] + r * ang.cos(), c[1] + r * ang.sin()]);
                }
                for w in pts.windows(2) {
                    segs.push((w[0], w[1]));
                }
            }
            Ent::Line(a, b) => segs.push((*a, *b)),
            Ent::Poly(pts, closed) => {
                if pts.len() >= 2 {
                    for w in pts.windows(2) {
                        segs.push((w[0], w[1]));
                    }
                    if *closed {
                        segs.push((*pts.last().unwrap(), pts[0]));
                    }
                }
            }
        }
    }
    let mut groups: Vec<([f64; 2], f64, Vec<(f64, f64)>)> = Vec::new();
    for (a, b) in segs {
        let mut u = [b[0] - a[0], b[1] - a[1]];
        let l = u[0].hypot(u[1]);
        if l < tol {
            continue;
        }
        u = [u[0] / l, u[1] / l];
        if u[0] < -1e-12 || (u[0].abs() <= 1e-12 && u[1] < 0.0) {
            u = [-u[0], -u[1]];
        }
        let off = a[0] * (-u[1]) + a[1] * u[0];
        let found = groups.iter().position(|g| (g.0[0] - u[0]).abs() < 1e-6 && (g.0[1] - u[1]).abs() < 1e-6 && (g.1 - off).abs() < tol);
        let idx = match found {
            Some(i) => i,
            None => {
                groups.push((u, off, Vec::new()));
                groups.len() - 1
            }
        };
        let gu = groups[idx].0;
        let t0 = a[0] * gu[0] + a[1] * gu[1];
        let t1 = b[0] * gu[0] + b[1] * gu[1];
        groups[idx].2.push((t0.min(t1), t0.max(t1)));
    }
    let mut merged: Vec<([f64; 2], [f64; 2])> = Vec::new();
    for (u, off, mut iv) in groups {
        let base = [off * (-u[1]), off * u[0]];
        iv.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
        let mut cur: Option<(f64, f64)> = None;
        for (lo, hi) in iv {
            match cur {
                None => cur = Some((lo, hi)),
                Some((clo, chi)) if lo > chi + tol => {
                    merged.push(([base[0] + clo * u[0], base[1] + clo * u[1]], [base[0] + chi * u[0], base[1] + chi * u[1]]));
                    cur = Some((lo, hi));
                }
                Some((clo, chi)) => cur = Some((clo, chi.max(hi))),
            }
        }
        if let Some((clo, chi)) = cur {
            merged.push(([base[0] + clo * u[0], base[1] + clo * u[1]], [base[0] + chi * u[0], base[1] + chi * u[1]]));
        }
    }
    let mut par: Vec<usize> = (0..merged.len()).collect();
    fn find(par: &mut [usize], mut i: usize) -> usize {
        while par[i] != i {
            par[i] = par[par[i]];
            i = par[i];
        }
        i
    }
    let mut cells: BTreeMap<(i64, i64), Vec<(usize, usize)>> = BTreeMap::new();
    for (i, &(a, b)) in merged.iter().enumerate() {
        for (end, p) in [(0usize, a), (1usize, b)] {
            let key = ((p[0] / tol).round() as i64, (p[1] / tol).round() as i64);
            cells.entry(key).or_default().push((i, end));
        }
    }
    let cos_lim = corner_deg.to_radians().cos();
    let keys: Vec<(i64, i64)> = cells.keys().copied().collect();
    for (kx, ky) in keys {
        let mut inc: Vec<(usize, usize)> = Vec::new();
        for dx in -1..=1 {
            for dy in -1..=1 {
                if let Some(v) = cells.get(&(kx + dx, ky + dy)) {
                    for &item in v {
                        if !inc.contains(&item) {
                            inc.push(item);
                        }
                    }
                }
            }
        }
        if inc.len() != 2 || inc[0].0 == inc[1].0 {
            continue;
        }
        let ((i, ei), (j, ej)) = (inc[0], inc[1]);
        let di = if ei == 1 {
            [merged[i].1[0] - merged[i].0[0], merged[i].1[1] - merged[i].0[1]]
        } else {
            [merged[i].0[0] - merged[i].1[0], merged[i].0[1] - merged[i].1[1]]
        };
        let dj = if ej == 0 {
            [merged[j].1[0] - merged[j].0[0], merged[j].1[1] - merged[j].0[1]]
        } else {
            [merged[j].0[0] - merged[j].1[0], merged[j].0[1] - merged[j].1[1]]
        };
        let c = (di[0] * dj[0] + di[1] * dj[1]) / (di[0].hypot(di[1]) * dj[0].hypot(dj[1]) + 1e-300);
        if c > cos_lim {
            let ri = find(&mut par, i);
            let rj = find(&mut par, j);
            par[ri] = rj;
        }
    }
    let roots: BTreeSet<usize> = (0..merged.len()).map(|i| find(&mut par, i)).collect();
    n + roots.len()
}

fn round9(x: f64) -> f64 {
    (x * 1e9).round() / 1e9
}

fn ent_to_json(e: &Ent) -> Value {
    match e {
        Ent::Line(a, b) => json!({"t": "line", "p": [[round9(a[0]), round9(a[1])], [round9(b[0]), round9(b[1])]]}),
        Ent::Poly(pts, closed) => {
            let p: Vec<[f64; 2]> = pts.iter().map(|q| [round9(q[0]), round9(q[1])]).collect();
            json!({"t": "poly", "p": p, "closed": closed})
        }
        Ent::Circle(c, r) => json!({"t": "circle", "c": [round9(c[0]), round9(c[1])], "r": round9(*r)}),
        Ent::Arc(c, r, a0, a1) => json!({"t": "arc", "c": [round9(c[0]), round9(c[1])], "r": round9(*r), "a0": round9(*a0), "a1": round9(*a1)}),
    }
}

fn view_from_dxf(mut spec: Map<String, Value>, path: &str) -> Value {
    let (vis, hid_raw) = parse_dxf(path);
    let hid = filter_hidden(&vis, &hid_raw, TOL_OVERLAP_MM);
    let n_vis = count_edges(&vis, TOL_OVERLAP_MM, 20.0);
    let n_hid = count_edges(&hid, TOL_OVERLAP_MM, 20.0);
    spec.insert("visible".into(), Value::Array(vis.iter().map(ent_to_json).collect()));
    spec.insert("hidden".into(), Value::Array(hid.iter().map(ent_to_json).collect()));
    spec.insert("n_visible".into(), json!(n_vis));
    spec.insert("n_hidden".into(), json!(n_hid));
    spec.insert("n_entities".into(), json!(vis.len() + hid.len()));
    Value::Object(spec)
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

fn fmt_g9(x: f64) -> String {
    if x == 0.0 {
        return "0".into();
    }
    let ax = x.abs();
    if ax >= 1e-4 && ax < 1e9 {
        let s = format!("{x:.9}");
        let s = s.trim_end_matches('0').trim_end_matches('.');
        s.to_string()
    } else {
        format!("{x:.8e}")
    }
}

fn abs_path(rel: &str) -> String {
    std::env::current_dir().unwrap().join(rel).to_string_lossy().into_owned()
}

// ---------------------------------------------------------------- main

fn main() {
    let req = Request::read();
    let mut model_val = req.inputs.get("model").cloned();
    if let Some(mf) = req.str("model_file") {
        if !mf.is_empty() {
            let text = std::fs::read_to_string(mf)
                .unwrap_or_else(|e| fail(&format!("model_file is not a JSON model ({e})"), Some("pass a JSON file made by an earlier run or `bench import`")));
            model_val = Some(
                serde_json::from_str(&text)
                    .unwrap_or_else(|e| fail(&format!("model_file is not a JSON model ({e})"), Some("pass a JSON file made by an earlier run or `bench import`"))),
            );
        }
    }
    let Some(model) = model_val.and_then(|v| v.as_object().cloned()) else {
        fail("no model", Some("pass model: {parameters, parts, assembly} (see the manifest's description), or model_file"));
    };
    let cli = find_cli();
    if !cli.exists() {
        fail("the SolidCraft CLI is not installed", Some("run sh instruments/solid/install.sh"));
    }
    let _ = std::fs::create_dir_all("out");
    let _ = std::fs::create_dir_all("work");

    let empty_obj = json!({});
    let decl_params = model.get("parameters").unwrap_or(&empty_obj);
    let ov_params = req.inputs.get("parameters").unwrap_or(&empty_obj);
    let params = resolve_parameters(decl_params, ov_params);
    let ev = Expr { params: &params };

    let Some(parts_obj) = model.get("parts").and_then(Value::as_object) else {
        fail("model.parts must be an object {name: {density_g_cm3, features: [...]}}", None);
    };
    if parts_obj.is_empty() {
        fail("model.parts must be an object {name: {density_g_cm3, features: [...]}}", None);
    }
    let mut part_rhos: BTreeMap<String, f64> = BTreeMap::new();
    let mut part_order: Vec<String> = Vec::new();
    for (pn, pv) in parts_obj {
        if !valid_name(pn) {
            fail(&format!("part name {pn:?}"), Some("names are 1-40 characters of a-z, 0-9 and _, starting with a letter"));
        }
        let Some(po) = pv.as_object() else {
            fail(&format!("part {pn:?} needs features: a list starting with a box, cylinder or extrude"), None);
        };
        let Some(feats) = po.get("features").and_then(Value::as_array) else {
            fail(&format!("part {pn:?} needs features: a list starting with a box, cylinder or extrude"), None);
        };
        if feats.is_empty() {
            fail(&format!("part {pn:?} needs features: a list starting with a box, cylinder or extrude"), None);
        }
        let rho = ev.eval(po.get("density_g_cm3"), &format!("part {pn:?} density_g_cm3"));
        if !(rho > 0.0) {
            fail(&format!("part {pn:?}: density_g_cm3 {rho} must be positive"), Some("g/cm3: steel 7.85, aluminium 2.70"));
        }
        part_rhos.insert(pn.clone(), rho);
        part_order.push(pn.clone());
    }

    let mut assembly: Vec<Map<String, Value>> = Vec::new();
    if let Some(arr) = model.get("assembly").and_then(Value::as_array) {
        if !arr.is_empty() {
            for (k, item) in arr.iter().enumerate() {
                let Some(mut obj) = item.as_object().cloned() else {
                    fail(&format!("assembly[{k}]: not an object"), None);
                };
                let pname = obj.get("part").and_then(Value::as_str).unwrap_or("").to_string();
                if !parts_obj.contains_key(&pname) {
                    fail(&format!("assembly[{k}]: part {pname:?} is not in model.parts"), Some(&format!("parts are {part_order:?}")));
                }
                if !obj.contains_key("name") {
                    obj.insert("name".into(), json!(pname));
                }
                assembly.push(obj);
            }
        }
    }
    if assembly.is_empty() {
        for pn in &part_order {
            let mut m = Map::new();
            m.insert("name".into(), json!(pn));
            m.insert("part".into(), json!(pn));
            assembly.push(m);
        }
    }

    let mut names: Vec<String> = Vec::new();
    for (k, inst) in assembly.iter().enumerate() {
        let n = inst.get("name").and_then(Value::as_str).unwrap_or("").to_string();
        if !valid_name(&n) || n.starts_with("tool_") {
            fail(&format!("assembly[{k}] name {n:?}"), Some("names are 1-40 characters of a-z, 0-9 and _, starting with a letter, not tool_"));
        }
        if names.contains(&n) {
            fail(&format!("two instances are named {n:?}"), Some("give each placement its own name"));
        }
        if let Some(clash) = names.iter().find(|m| m.starts_with(&n) || n.starts_with(m.as_str())) {
            fail(&format!("instance names {n:?} and {clash:?}: one starts with the other"), Some("the window picks meshes by name prefix; choose names that do not"));
        }
        names.push(n);
    }

    let mut b = Build::new(&ev);
    let mut created_mats: BTreeSet<String> = BTreeSet::new();
    for inst in &assembly {
        let iname = inst["name"].as_str().unwrap();
        let pname = inst["part"].as_str().unwrap();
        let part = parts_obj[pname].as_object().unwrap();
        let where_ = format!("instance {iname:?}");
        for (i, f) in part["features"].as_array().unwrap().iter().enumerate() {
            b.feature(iname, pname, f, i, i == 0);
        }
        let (r, t) = placement(&ev, inst, &where_);
        if !is_identity_placement(r, t) {
            let mat = [
                [r[0][0], r[0][1], r[0][2], t[0]],
                [r[1][0], r[1][1], r[1][2], t[1]],
                [r[2][0], r[2][1], r[2][2], t[2]],
            ];
            b.add("solid.move", json!({"bodies": [iname], "matrix": mat}), format!("{where_} placement"));
        }
        let mat_name = format!("mat_{pname}");
        if created_mats.insert(mat_name.clone()) {
            b.add("material.create", json!({"name": mat_name, "density_g_cm3": part_rhos[pname]}), format!("part {pname:?} material"));
        }
        b.add("material.assign", json!({"bodies": [iname], "material": mat_name}), format!("{where_} material"));
    }
    let meas_idx = b.cmds.len();
    b.add("inspect.measure", json!({}), "measuring");
    let step_path = abs_path("out/model.step");
    b.add("file.export_step", json!({"path": step_path}), "STEP export");
    let quality = req.str("quality").unwrap_or("standard");
    for n in &names {
        b.add("file.export", json!({"path": abs_path(&format!("work/{n}.obj")), "bodies": [n], "quality": quality}), format!("mesh of {n:?}"));
    }
    let want_drawing = req.bool("drawing_data").unwrap_or(false);
    if want_drawing {
        for (vn, yaw, pitch) in principal_views() {
            b.cmds.push(view_command(&abs_path(&format!("work/asm_{vn}.dxf")), yaw, pitch));
            b.where_.push(format!("assembly {vn} view"));
        }
    }

    let results = run_cli(&cli, &b.cmds, &b.where_, "model");
    let mut warnings: Vec<String> = Vec::new();
    for (w, r) in b.where_.iter().zip(results.iter()) {
        if let Some(warn) = r.get("warning").and_then(Value::as_str) {
            if !warn.is_empty() {
                warnings.push(format!("{w}: {warn}"));
            }
        }
    }

    let meas_bodies = results.get(meas_idx).and_then(|v| v.get("bodies")).and_then(Value::as_array).cloned().unwrap_or_default();
    let mut bodies: BTreeMap<String, Value> = BTreeMap::new();
    for x in meas_bodies {
        if let Some(bn) = x.get("name").and_then(Value::as_str) {
            bodies.insert(bn.to_string(), x);
        }
    }
    let name_set: BTreeSet<&str> = names.iter().map(String::as_str).collect();
    let extra: Vec<&String> = bodies.keys().filter(|k| !name_set.contains(k.as_str())).collect();
    if !extra.is_empty() {
        fail(&format!("the model has bodies no instance owns: {extra:?}"), Some("a cut split a part in two, or a tool body was left over: check the cuts of the part named in the body's name"));
    }

    struct InstInfo {
        name: String,
        part: String,
        material: String,
        rho: f64,
        vol: f64,
        mass_g: f64,
        kernel_mass_g: Value,
        com: [f64; 3],
        lo: [f64; 3],
        hi: [f64; 3],
        size: [f64; 3],
        area: f64,
        faces: Value,
    }
    let mut infos: Vec<InstInfo> = Vec::new();
    let mut out_parts = Map::new();
    for inst in &assembly {
        let n = inst["name"].as_str().unwrap();
        let pname = inst["part"].as_str().unwrap();
        let Some(x) = bodies.get(n) else {
            fail(&format!("instance {n:?} has no body after building"), Some("a cut or intersect removed all of it"));
        };
        let closed = x.get("closed").and_then(Value::as_bool).unwrap_or(false);
        let vol_opt = x.get("volume_mm3").and_then(Value::as_f64);
        if !closed || vol_opt.is_none() {
            fail(&format!("instance {n:?} is not a closed solid"), Some("a feature left it open; simplify its fillets or cuts"));
        }
        let part = parts_obj[pname].as_object().unwrap();
        let rho = part_rhos[pname];
        let vol = vol_opt.unwrap();
        let mass_g = vol * rho / 1000.0;
        let com_a = x["center_of_mass"].as_array().unwrap();
        let com = [com_a[0].as_f64().unwrap(), com_a[1].as_f64().unwrap(), com_a[2].as_f64().unwrap()];
        let lo_a = x["bbox"]["min"].as_array().unwrap();
        let hi_a = x["bbox"]["max"].as_array().unwrap();
        let lo = [lo_a[0].as_f64().unwrap(), lo_a[1].as_f64().unwrap(), lo_a[2].as_f64().unwrap()];
        let hi = [hi_a[0].as_f64().unwrap(), hi_a[1].as_f64().unwrap(), hi_a[2].as_f64().unwrap()];
        let size = [hi[0] - lo[0], hi[1] - lo[1], hi[2] - lo[2]];
        let area = x["area_mm2"].as_f64().unwrap_or(0.0);
        let material = part.get("material").and_then(Value::as_str).unwrap_or("").to_string();
        let kernel_mass_g = x.get("mass_g").cloned().unwrap_or(Value::Null);
        let faces = x.get("faces").cloned().unwrap_or(Value::Null);
        out_parts.insert(
            n.to_string(),
            json!({
                "name": n, "part": pname, "material": material, "density_g_cm3": rho,
                "volume_mm3": vol, "mass_g": mass_g, "mass_kg": mass_g / 1000.0, "kernel_mass_g": kernel_mass_g,
                "com_mm": com, "com_x_mm": com[0], "com_y_mm": com[1], "com_z_mm": com[2],
                "bbox_min_mm": lo, "bbox_max_mm": hi, "size_mm": size,
                "area_mm2": area, "faces": faces,
            }),
        );
        infos.push(InstInfo { name: n.to_string(), part: pname.to_string(), material, rho, vol, mass_g, kernel_mass_g, com, lo, hi, size, area, faces });
    }

    let total_mass_g: f64 = infos.iter().map(|p| p.mass_g).sum();
    let total_vol: f64 = infos.iter().map(|p| p.vol).sum();
    let total_area: f64 = infos.iter().map(|p| p.area).sum();
    let mut com = [0.0; 3];
    let mut lo = [f64::INFINITY; 3];
    let mut hi = [f64::NEG_INFINITY; 3];
    for p in &infos {
        for k in 0..3 {
            com[k] += p.com[k] * p.mass_g;
            lo[k] = lo[k].min(p.lo[k]);
            hi[k] = hi[k].max(p.hi[k]);
        }
    }
    for k in 0..3 {
        com[k] /= total_mass_g;
    }
    let size = [hi[0] - lo[0], hi[1] - lo[1], hi[2] - lo[2]];

    let mut by_part_acc: BTreeMap<String, (usize, f64, f64, f64)> = BTreeMap::new();
    for p in &infos {
        let e = by_part_acc.entry(p.part.clone()).or_insert((0, 0.0, 0.0, 0.0));
        e.0 += 1;
        e.1 += p.vol;
        e.2 += p.mass_g;
        e.3 += p.area;
    }
    let mut by_part = Map::new();
    for (pn, (cnt, vol, mg, area)) in by_part_acc {
        by_part.insert(pn.clone(), json!({"name": pn, "count": cnt, "volume_mm3": vol, "mass_g": mg, "mass_kg": mg / 1000.0, "area_mm2": area}));
    }

    // STEP read-back
    let step_eval = Command::new(&cli)
        .args(["eval", "--in", &step_path, "--json-out", "work/step_eval.json"])
        .output();
    let mut step_bodies: Option<usize> = None;
    let mut step_diff: Option<f64> = None;
    if let Ok(pr) = step_eval {
        if pr.status.success() {
            if let Ok(txt) = std::fs::read_to_string("work/step_eval.json") {
                if let Ok(v) = serde_json::from_str::<Value>(&txt) {
                    if let Some(arr) = v.get("bodies").and_then(Value::as_array) {
                        let mut sb: HashMap<String, f64> = HashMap::new();
                        for x in arr {
                            if let (Some(bn), Some(vol)) = (x.get("name").and_then(Value::as_str), x.get("volume_mm3").and_then(Value::as_f64)) {
                                sb.insert(bn.to_string(), vol);
                            }
                        }
                        step_bodies = Some(arr.len());
                        let mut diffs = Vec::new();
                        for p in &infos {
                            if let Some(&sv) = sb.get(&p.name) {
                                diffs.push((sv - p.vol).abs() / p.vol);
                            }
                        }
                        if diffs.len() == names.len() {
                            step_diff = Some(diffs.into_iter().fold(0.0_f64, f64::max));
                        }
                    }
                }
            }
        }
    }
    let step_ok = step_bodies == Some(names.len()) && step_diff.map(|d| d < 1e-6).unwrap_or(false);
    if !step_ok {
        warnings.push(format!("model.step read back with {step_bodies:?} bodies (expected {}), largest volume difference {step_diff:?}", names.len()));
    }

    // Scene GLB
    let model_name = model.get("name").and_then(Value::as_str).unwrap_or("solid model");
    let mut scene = Scene::new(model_name, "mm");
    let mut tris = 0usize;
    let mut meshes = 0usize;
    for inst in &assembly {
        let n = inst["name"].as_str().unwrap();
        let pname = inst["part"].as_str().unwrap();
        let part = parts_obj[pname].as_object().unwrap();
        let (pos, nor, idx) = read_obj(&format!("work/{n}.obj"));
        let col = part_color(part);
        let fin = part
            .get("finish")
            .and_then(Value::as_array)
            .filter(|a| a.len() >= 2)
            .map(|a| Finish {
                metallic: a[0].as_f64().unwrap_or(0.85) as f32,
                roughness: a[1].as_f64().unwrap_or(0.35) as f32,
            })
            .unwrap_or(Finish { metallic: 0.85, roughness: 0.35 });
        let n_verts = pos.len();
        tris += idx.len() / 3;
        if !idx.is_empty() {
            meshes += 1;
        }
        scene.meshes.push(Mesh {
            name: n.to_string(),
            positions: pos,
            normals: nor,
            colors: vec![col; n_verts],
            indices: idx,
            finish: Some(fin),
        });
    }
    let glb = scene.to_glb().unwrap_or_else(|e| fail(&format!("cannot build scene.glb: {e}"), None));
    std::fs::write(out("scene.glb"), glb).unwrap_or_else(|e| fail(&format!("cannot write scene.glb: {e}"), None));

    // parts.csv
    let mut csv_s = String::from("instance,part,material,density_g_cm3,volume_mm3,mass_g,com_x_mm,com_y_mm,com_z_mm,size_x_mm,size_y_mm,size_z_mm,area_mm2\n");
    for p in &infos {
        let _ = (&p.kernel_mass_g, &p.faces);
        csv_s.push_str(&format!(
            "{},{},{},{},{},{},{},{},{},{},{},{},{}\n",
            p.name,
            p.part,
            p.material,
            p.rho,
            fmt_g9(p.vol),
            fmt_g9(p.mass_g),
            fmt_g9(p.com[0]),
            fmt_g9(p.com[1]),
            fmt_g9(p.com[2]),
            fmt_g9(p.size[0]),
            fmt_g9(p.size[1]),
            fmt_g9(p.size[2]),
            fmt_g9(p.area),
        ));
    }
    csv_s.push_str(&format!(
        "assembly,,,,{},{},{},{},{},{},{},{},\n",
        fmt_g9(total_vol),
        fmt_g9(total_mass_g),
        fmt_g9(com[0]),
        fmt_g9(com[1]),
        fmt_g9(com[2]),
        fmt_g9(size[0]),
        fmt_g9(size[1]),
        fmt_g9(size[2]),
    ));
    let _ = std::fs::write(out("parts.csv"), csv_s);

    let mut values = json!({
        "parts": out_parts,
        "by_part": by_part,
        "assembly": {
            "count": names.len(), "mass_g": total_mass_g, "mass_kg": total_mass_g / 1000.0,
            "volume_mm3": total_vol, "area_mm2": total_area,
            "com_mm": com, "bbox_min_mm": lo, "bbox_max_mm": hi, "size_mm": size,
        },
        "total_mass_g": total_mass_g, "total_mass_kg": total_mass_g / 1000.0,
        "com_mm": com, "size_mm": size,
        "n_instances": names.len(), "parameters": params,
        "step_bodies": step_bodies, "step_max_rel_diff": step_diff, "step_ok": step_ok,
        "scene_meshes": meshes, "scene_triangles": tris,
        "kernel": "SolidCraft 0.45.0 (solidcore B-rep)",
        "warnings": warnings,
        "all_ok": step_ok && warnings.is_empty(),
    });

    if want_drawing {
        let mut b_d = Build::new(&ev);
        for pn in &part_order {
            let part = parts_obj[pn].as_object().unwrap();
            for (i, f) in part["features"].as_array().unwrap().iter().enumerate() {
                b_d.feature(pn, pn, f, i, i == 0);
            }
            let mat_name = format!("mat_{pn}");
            b_d.add("material.create", json!({"name": mat_name, "density_g_cm3": part_rhos[pn]}), format!("part {pn:?} material"));
            b_d.add("material.assign", json!({"bodies": [pn], "material": mat_name}), format!("part {pn:?} material"));
        }
        let d_meas_idx = b_d.cmds.len();
        b_d.add("inspect.measure", json!({}), "measuring the parts");
        let mut face_idx: HashMap<String, usize> = HashMap::new();
        let mut edge_idx: HashMap<String, usize> = HashMap::new();
        for pn in &part_order {
            let others: Vec<&String> = part_order.iter().filter(|q| *q != pn).collect();
            if !others.is_empty() {
                b_d.add("browser.visibility", json!({"visible": false, "items": others}), "views");
            }
            b_d.add("browser.visibility", json!({"visible": true, "items": [pn]}), "views");
            face_idx.insert(pn.clone(), b_d.cmds.len());
            b_d.add("model.faces", json!({"body": pn}), format!("faces of {pn:?}"));
            edge_idx.insert(pn.clone(), b_d.cmds.len());
            b_d.add("model.edges", json!({"body": pn}), format!("edges of {pn:?}"));
            for (vn, yaw, pitch) in principal_views() {
                b_d.cmds.push(view_command(&abs_path(&format!("work/p_{pn}_{vn}.dxf")), yaw, pitch));
                b_d.where_.push(format!("{vn} view of part {pn:?}"));
            }
        }
        let d_res = run_cli(&cli, &b_d.cmds, &b_d.where_, "drawing_parts");
        let mut d_meas: HashMap<String, Value> = HashMap::new();
        if let Some(arr) = d_res.get(d_meas_idx).and_then(|v| v.get("bodies")).and_then(Value::as_array) {
            for x in arr {
                if let Some(bn) = x.get("name").and_then(Value::as_str) {
                    d_meas.insert(bn.to_string(), x.clone());
                }
            }
        }
        let mut aux_map: HashMap<String, Vec<(String, f64, f64, String)>> = HashMap::new();
        for pn in &part_order {
            let faces = d_res[face_idx[pn]].get("faces").and_then(Value::as_array).cloned().unwrap_or_default();
            aux_map.insert(pn.clone(), aux_views(&faces));
        }
        if aux_map.values().any(|v| !v.is_empty()) {
            let mut b2 = Build::new(&ev);
            for pn in &part_order {
                let part = parts_obj[pn].as_object().unwrap();
                for (i, f) in part["features"].as_array().unwrap().iter().enumerate() {
                    b2.feature(pn, pn, f, i, i == 0);
                }
            }
            for pn in &part_order {
                if aux_map[pn].is_empty() {
                    continue;
                }
                let others: Vec<&String> = part_order.iter().filter(|q| *q != pn).collect();
                if !others.is_empty() {
                    b2.add("browser.visibility", json!({"visible": false, "items": others}), "views");
                }
                b2.add("browser.visibility", json!({"visible": true, "items": [pn]}), "views");
                for (vn, yaw, pitch, _) in &aux_map[pn] {
                    b2.cmds.push(view_command(&abs_path(&format!("work/p_{pn}_{vn}.dxf")), *yaw, *pitch));
                    b2.where_.push(format!("{vn} view of part {pn:?}"));
                }
            }
            let _ = run_cli(&cli, &b2.cmds, &b2.where_, "drawing_aux");
        }

        let mut d_parts = Map::new();
        let mut summary_parts = Map::new();
        let mut worst_vol = 0.0_f64;
        let mut ok = true;
        for pn in &part_order {
            let x = d_meas.get(pn);
            if x.is_none() || !x.unwrap().get("closed").and_then(Value::as_bool).unwrap_or(false) {
                warnings.push(format!("drawing: part {pn:?} did not build as one closed body in its own frame"));
                ok = false;
                continue;
            }
            let x = x.unwrap();
            let v = x["volume_mm3"].as_f64().unwrap();
            let inst_vols: Vec<f64> = infos.iter().filter(|p| p.part == *pn).map(|p| p.vol).collect();
            let rel = inst_vols.iter().map(|&iv| (v - iv).abs() / iv).fold(0.0_f64, f64::max);
            worst_vol = worst_vol.max(rel);
            if rel > 1e-9 {
                warnings.push(format!("drawing: part {pn:?} rebuilt in its own frame has volume {v}, its instances {inst_vols:?}"));
                ok = false;
            }
            let rho = part_rhos[pn];
            let mut views = Map::new();
            let mut sum_views = Map::new();
            for (vn, yaw, pitch) in principal_views() {
                let vv = view_from_dxf(view_spec(vn, yaw, pitch, "principal", None), &format!("work/p_{pn}_{vn}.dxf"));
                sum_views.insert(vn.into(), json!({"n_visible": vv["n_visible"], "n_hidden": vv["n_hidden"]}));
                views.insert(vn.into(), vv);
            }
            for (vn, yaw, pitch, about) in &aux_map[pn] {
                let vv = view_from_dxf(view_spec(vn, *yaw, *pitch, "auxiliary", Some(about)), &format!("work/p_{pn}_{vn}.dxf"));
                sum_views.insert(vn.clone(), json!({"n_visible": vv["n_visible"], "n_hidden": vv["n_hidden"]}));
                views.insert(vn.clone(), vv);
            }
            let count = assembly.iter().filter(|i| i["part"].as_str() == Some(pn.as_str())).count();
            let part = parts_obj[pn].as_object().unwrap();
            let mat_s = part.get("material").and_then(Value::as_str).unwrap_or("");
            d_parts.insert(
                pn.clone(),
                json!({
                    "name": pn, "material": mat_s, "density_g_cm3": rho, "count": count,
                    "volume_mm3": v, "mass_g": v * rho / 1000.0,
                    "area_mm2": x["area_mm2"].as_f64().unwrap_or(0.0),
                    "com_mm": x["center_of_mass"],
                    "bbox_min_mm": x["bbox"]["min"],
                    "bbox_max_mm": x["bbox"]["max"],
                    "faces": d_res[face_idx[pn]]["faces"],
                    "edges": d_res[edge_idx[pn]]["edges"],
                    "views": views,
                }),
            );
            summary_parts.insert(pn.clone(), json!({"mass_g": v * rho / 1000.0, "volume_rel_diff": rel, "views": sum_views}));
        }
        let mut av = Map::new();
        let mut av_sum = Map::new();
        for (vn, yaw, pitch) in principal_views() {
            let vv = view_from_dxf(view_spec(vn, yaw, pitch, "principal", None), &format!("work/asm_{vn}.dxf"));
            av_sum.insert(vn.into(), json!({"n_visible": vv["n_visible"], "n_hidden": vv["n_hidden"]}));
            av.insert(vn.into(), vv);
        }
        let d_instances: Vec<Value> = infos
            .iter()
            .map(|p| json!({"name": p.name, "part": p.part, "mass_g": p.mass_g, "com_mm": p.com, "bbox_min_mm": p.lo, "bbox_max_mm": p.hi}))
            .collect();
        let d_out = clean_json(json!({
            "model": model_name,
            "parameters": params,
            "units": "mm",
            "projection": "third angle",
            "kernel": "SolidCraft 0.45.0 (solidcore B-rep); views by file.export_view_dxf (hidden lines removed on the tessellation)",
            "parts": d_parts,
            "assembly": {
                "views": av,
                "instances": d_instances,
                "bbox_min_mm": lo,
                "bbox_max_mm": hi,
                "mass_g": total_mass_g,
            }
        }));
        let _ = std::fs::write(out("drawing.json"), serde_json::to_string(&d_out).unwrap());
        let summary = json!({
            "ok": ok,
            "parts": summary_parts,
            "volume_max_rel_diff": worst_vol,
            "assembly_views": av_sum,
        });
        let vo = values.as_object_mut().unwrap();
        vo.insert("drawing".into(), summary);
        vo.insert("drawing_ok".into(), json!(ok));
        vo.insert("warnings".into(), json!(warnings));
        vo.insert("all_ok".into(), json!(step_ok && ok && warnings.is_empty()));
    }

    done(clean_json(values));
}
