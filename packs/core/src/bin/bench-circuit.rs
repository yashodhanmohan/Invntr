#![forbid(unsafe_code)]

use bench_core_instruments::{LineSeries, PALETTE, finite_json, write_line_plot};
use bench_protocol::{Request, done, fail, out};
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::f64::consts::{E, PI};
use std::path::{Path, PathBuf};
use std::process::Command;

// ---------------------------------------------------------------- expressions

struct Parser<'a> {
    src: &'a [u8],
    pos: usize,
    params: &'a BTreeMap<String, f64>,
}

fn is_safe_ident(s: &str) -> bool {
    matches!(s, "sqrt" | "exp" | "log" | "log10" | "sin" | "cos" | "tan" | "pi" | "e" | "atan" | "asin" | "acos")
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
            return Err(format!("unexpected trailing input at {}", self.pos));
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
                Some(b'%') => {
                    self.pos += 1;
                    lhs %= self.parse_unary()?;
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
                let s = std::str::from_utf8(&self.src[start..self.pos]).map_err(|_| "bad utf8")?;
                s.parse::<f64>().map_err(|e| format!("bad number {s:?}: {e}"))
            }
            Some(c) if c.is_ascii_alphabetic() || c == b'_' => {
                let start = self.pos;
                while self.pos < self.src.len() && (self.src[self.pos].is_ascii_alphanumeric() || self.src[self.pos] == b'_') {
                    self.pos += 1;
                }
                let ident = std::str::from_utf8(&self.src[start..self.pos]).map_err(|_| "bad utf8")?;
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
                    if args.len() != 1 {
                        return Err(format!("{ident} expects 1 arg"));
                    }
                    let x = args[0];
                    match ident {
                        "sqrt" => Ok(x.sqrt()),
                        "exp" => Ok(x.exp()),
                        "log" => Ok(x.ln()),
                        "log10" => Ok(x.log10()),
                        "sin" => Ok(x.sin()),
                        "cos" => Ok(x.cos()),
                        "tan" => Ok(x.tan()),
                        "atan" => Ok(x.atan()),
                        "asin" => Ok(x.asin()),
                        "acos" => Ok(x.acos()),
                        _ => Err(format!("unknown function {ident:?}")),
                    }
                } else if let Some(&v) = self.params.get(ident) {
                    Ok(v)
                } else if ident == "pi" {
                    Ok(PI)
                } else if ident == "e" {
                    Ok(E)
                } else {
                    Err(format!("unknown name {ident:?}"))
                }
            }
            Some(c) => Err(format!("unexpected char {:?}", c as char)),
            None => Err("unexpected end of expression".into()),
        }
    }
}

fn evaluate(x: Option<&Value>, params: &BTreeMap<String, f64>, where_: &str) -> f64 {
    let Some(x) = x else {
        fail(&format!("{where_}: missing number"), None);
    };
    if x.is_boolean() {
        fail(&format!("{where_}: {x} is not a number"), None);
    }
    if let Some(f) = x.as_f64() {
        if !f.is_finite() {
            fail(&format!("{where_}: {f} is not finite"), None);
        }
        return f;
    }
    if let Some(s) = x.as_str() {
        let mut p = Parser::new(s, params);
        match p.parse_all() {
            Ok(v) if v.is_finite() => return v,
            Ok(_) => fail(&format!("{where_}: {s:?} is not finite"), None),
            Err(e) => fail(
                &format!("{where_}: {s:?} could not be worked out ({e})"),
                Some("write a number (1e-6, not 1u) or an expression over params"),
            ),
        }
    }
    fail(&format!("{where_}: {x} is not a number"), None);
}

fn num_spice(v: f64) -> String {
    if v == 0.0 {
        "0".into()
    } else {
        format!("{v:.16e}")
    }
}

fn valid_ident(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

// ---------------------------------------------------------------- Diode library

struct DiodeLib {
    model: &'static [(&'static str, f64)],
    leak_ohm: Option<f64>,
    source: &'static str,
}

fn diode_lib(name: &str) -> Option<DiodeLib> {
    match name {
        "ideal" => Some(DiodeLib {
            model: &[("IS", 1e-12), ("N", 0.05)],
            leak_ohm: None,
            source: "not a real part: an exponential diode with emission coefficient 0.05 (forward drop about 0.01 V at 1 uA, 0.03 V at 0.1 A; 1 pA reverse current)",
        }),
        "BAS70" => Some(DiodeLib {
            model: &[
                ("IS", 3.22e-9), ("N", 1.018), ("BV", 77.0), ("IBV", 10e-6), ("RS", 20.89),
                ("CJO", 1.655e-12), ("VJ", 0.349), ("M", 0.3583), ("FC", 0.5), ("TT", 0.0),
                ("EG", 0.69), ("XTI", 2.0),
            ],
            leak_ohm: Some(1.409e9),
            source: "70 V small-signal Schottky diode; model card and its 1.409 Gohm reverse-mode resistor as shipped in ngspice-47 examples/tclspice/tcl-testbench3/FB14.cir (bas70.mod), Modified BSD tree, believed to come from the part maker's model",
        }),
        _ => None,
    }
}

const ALLOWED_DIODE_PARAMS: &[&str] = &[
    "IS", "N", "RS", "CJO", "CJ0", "VJ", "M", "FC", "TT", "BV", "IBV",
    "EG", "XTI", "ISR", "NR", "IKF", "KF", "AF", "TNOM", "NBV", "IBVL", "NBVL",
];

// ---------------------------------------------------------------- CSV wave

fn read_csv_wave(path: &str, c: &Map<String, Value>, where_: &str) -> Vec<(f64, f64)> {
    let text = std::fs::read_to_string(path).unwrap_or_else(|e| fail(&format!("{where_}.csv: cannot read the file ({e})"), None));
    let mut lines = text.lines().filter(|l| !l.trim().is_empty());
    let Some(header_line) = lines.next() else {
        fail(&format!("{where_}.csv: the file has no rows"), None);
    };
    let headers: Vec<&str> = header_line.split(',').map(str::trim).collect();
    let tc = c.get("time").and_then(Value::as_str).unwrap_or("");
    let vc = c.get("value").and_then(Value::as_str).unwrap_or("");
    let Some(ti) = headers.iter().position(|&h| h == tc) else {
        fail(&format!("{where_}.csv: no column {tc:?}"), Some(&format!("columns: {headers:?}")));
    };
    let Some(vi) = headers.iter().position(|&h| h == vc) else {
        fail(&format!("{where_}.csv: no column {vc:?}"), Some(&format!("columns: {headers:?}")));
    };
    let scale = c.get("scale").and_then(Value::as_f64).unwrap_or(1.0);
    let mut pts = Vec::new();
    for line in lines {
        let cols: Vec<&str> = line.split(',').map(str::trim).collect();
        let t: f64 = cols.get(ti).and_then(|s| s.parse().ok()).unwrap_or_else(|| fail(&format!("{where_}.csv: a row is not numbers: {line}"), None));
        let v: f64 = cols.get(vi).and_then(|s| s.parse().ok()).unwrap_or_else(|| fail(&format!("{where_}.csv: a row is not numbers: {line}"), None));
        pts.push((t, v * scale));
    }
    if pts.is_empty() {
        fail(&format!("{where_}.csv: the file has no rows"), None);
    }
    if c.get("time_from_zero").and_then(Value::as_bool).unwrap_or(true) {
        let t0 = pts[0].0;
        for p in &mut pts {
            p.0 -= t0;
        }
    }
    pts
}

// ---------------------------------------------------------------- Deck

#[derive(Clone)]
struct PartInfo {
    name: String,
    typ: String,
    n1: String,
    n2: String,
    value: Option<f64>,
    ic: Option<f64>,
    part_lib: Option<String>,
    extra: Map<String, Value>,
}

struct Deck<'a> {
    params: &'a BTreeMap<String, f64>,
    wave_file: Option<String>,
    ground: String,
    lines: Vec<String>,
    models: Vec<String>,
    parts: BTreeMap<String, PartInfo>,
    part_order: Vec<String>,
    nodes: BTreeMap<String, String>, // spice lowercase -> user name
    raw_spice: bool,
}

impl<'a> Deck<'a> {
    fn build(circuit: &Map<String, Value>, params: &'a BTreeMap<String, f64>, wave_file: Option<String>) -> Self {
        let ground = circuit.get("ground").and_then(Value::as_str).unwrap_or("0").to_string();
        let mut deck = Deck {
            params,
            wave_file,
            ground,
            lines: Vec::new(),
            models: Vec::new(),
            parts: BTreeMap::new(),
            part_order: Vec::new(),
            nodes: BTreeMap::new(),
            raw_spice: false,
        };
        let Some(parts) = circuit.get("parts").and_then(Value::as_array) else {
            fail("circuit.parts must be a non-empty list of parts", None);
        };
        if parts.is_empty() {
            fail("circuit.parts must be a non-empty list of parts", None);
        }
        for (i, pv) in parts.iter().enumerate() {
            let Some(po) = pv.as_object() else {
                fail(&format!("circuit.parts.{i} is not an object"), None);
            };
            deck.add(po, i);
        }
        if deck.nodes.keys().all(|k| k == "0") {
            fail("the circuit has no node besides ground", None);
        }
        deck
    }

    fn node(&mut self, n: Option<&Value>, where_: &str) -> String {
        let s_raw = match n {
            Some(Value::String(s)) => s.clone(),
            Some(Value::Number(num)) => num.to_string(),
            _ => fail(&format!("{where_}: a node name is missing or not a name"), Some("nodes are strings such as \"in\", \"out\" or \"0\" for ground")),
        };
        if s_raw == "0" || s_raw == "gnd" || s_raw == "GND" || s_raw == self.ground {
            return "0".into();
        }
        if !valid_ident(&s_raw) {
            fail(&format!("{where_}: node name {s_raw:?} may hold only letters, digits and _"), None);
        }
        let s = s_raw.to_lowercase();
        if let Some(prev) = self.nodes.get(&s) {
            if prev != &s_raw {
                fail(&format!("{where_}: nodes {prev:?} and {s_raw:?} differ only in case; SPICE takes them as one"), Some("rename one of them"));
            }
        }
        if s.starts_with("s__") {
            fail(&format!("{where_}: node names starting s__ are kept for sense nodes"), None);
        }
        self.nodes.insert(s.clone(), s_raw);
        s
    }

    fn lookup(&self, n: &str, where_: &str) -> String {
        if n == "0" || n == "gnd" || n == "GND" || n == self.ground {
            return "0".into();
        }
        let s = n.to_lowercase();
        if !self.nodes.contains_key(&s) {
            let names: Vec<&String> = self.nodes.values().collect();
            fail(&format!("{where_}: node {n:?} is not in the circuit"), Some(&format!("nodes: {names:?}")));
        }
        s
    }

    fn val(&self, x: Option<&Value>, where_: &str) -> f64 {
        evaluate(x, self.params, where_)
    }

    fn wave(&self, w: Option<&Value>, where_: &str) -> (String, Value) {
        let Some(wo) = w.and_then(Value::as_object) else {
            fail(&format!("{where_}: give exactly one of dc, sine, pulse, pwl, csv"), None);
        };
        let count = ["dc", "sine", "pulse", "pwl", "csv"].iter().filter(|&&k| wo.contains_key(k)).count();
        if count != 1 {
            fail(&format!("{where_}: give exactly one of dc, sine, pulse, pwl, csv"), None);
        }
        if let Some(dc) = wo.get("dc") {
            let v = self.val(Some(dc), &format!("{where_}.dc"));
            return (format!("DC {}", num_spice(v)), json!({"kind": "dc", "value": v}));
        }
        if let Some(sv) = wo.get("sine") {
            let Some(s) = sv.as_object() else { fail(&format!("{where_}.sine must be an object"), None); };
            let a = self.val(s.get("amplitude"), &format!("{where_}.sine.amplitude"));
            let f = self.val(s.get("frequency_Hz"), &format!("{where_}.sine.frequency_Hz"));
            if f <= 0.0 {
                fail(&format!("{where_}.sine.frequency_Hz must be > 0"), None);
            }
            let z = json!(0.0);
            let o = self.val(Some(s.get("offset").unwrap_or(&z)), &format!("{where_}.sine.offset"));
            let d = self.val(Some(s.get("delay_s").unwrap_or(&z)), &format!("{where_}.sine.delay_s"));
            let ph = self.val(Some(s.get("phase_deg").unwrap_or(&z)), &format!("{where_}.sine.phase_deg"));
            return (
                format!("SIN({} {} {} {} 0 {})", num_spice(o), num_spice(a), num_spice(f), num_spice(d), num_spice(ph)),
                json!({"kind": "sine", "frequency_Hz": f, "amplitude": a}),
            );
        }
        if let Some(pv) = wo.get("pulse") {
            let Some(s) = pv.as_object() else { fail(&format!("{where_}.pulse must be an object"), None); };
            let z = json!(0.0);
            let big = json!(1e30);
            let lo = self.val(Some(s.get("low").unwrap_or(&z)), &format!("{where_}.pulse.low"));
            let hi = self.val(s.get("high"), &format!("{where_}.pulse.high"));
            let d = self.val(Some(s.get("delay_s").unwrap_or(&z)), &format!("{where_}.pulse.delay_s"));
            let pw = self.val(s.get("width_s"), &format!("{where_}.pulse.width_s"));
            let per = self.val(Some(s.get("period_s").unwrap_or(&big)), &format!("{where_}.pulse.period_s"));
            let edge = json!(pw.min(per) * 1e-3);
            let tr = self.val(Some(s.get("rise_s").unwrap_or(&edge)), &format!("{where_}.pulse.rise_s"));
            let tf = self.val(Some(s.get("fall_s").unwrap_or(&edge)), &format!("{where_}.pulse.fall_s"));
            if tr <= 0.0 || tf <= 0.0 || pw <= 0.0 {
                fail(&format!("{where_}.pulse: width_s, rise_s, fall_s must be > 0"), None);
            }
            return (
                format!("PULSE({} {} {} {} {} {} {})", num_spice(lo), num_spice(hi), num_spice(d), num_spice(tr), num_spice(tf), num_spice(pw), num_spice(per)),
                json!({"kind": "pulse"}),
            );
        }
        let (pts, repeat) = if let Some(pwlv) = wo.get("pwl") {
            let Some(arr) = pwlv.as_array() else { fail(&format!("{where_}.pwl needs at least two [t, x] points"), None); };
            if arr.len() < 2 {
                fail(&format!("{where_}.pwl needs at least two [t, x] points"), None);
            }
            let mut pts = Vec::with_capacity(arr.len());
            for (i, item) in arr.iter().enumerate() {
                let Some(pair) = item.as_array() else { fail(&format!("{where_}.pwl.{i} must be [t, x]"), None); };
                if pair.len() != 2 {
                    fail(&format!("{where_}.pwl.{i} must be [t, x]"), None);
                }
                pts.push((self.val(Some(&pair[0]), &format!("{where_}.pwl.{i}.0")), self.val(Some(&pair[1]), &format!("{where_}.pwl.{i}.1"))));
            }
            (pts, wo.get("repeat").and_then(Value::as_bool).unwrap_or(false))
        } else {
            let Some(co) = wo.get("csv").and_then(Value::as_object) else {
                fail(&format!("{where_}.csv must be an object"), None);
            };
            let Some(ref wf) = self.wave_file else {
                fail(&format!("{where_}.csv: no file given"), Some("give the CSV as input wave_file (a path or @rNNNN/name.csv)"));
            };
            let pts = read_csv_wave(wf, co, where_);
            (pts, co.get("repeat").and_then(Value::as_bool).unwrap_or(false))
        };
        for w in pts.windows(2) {
            if w[1].0 <= w[0].0 {
                fail(&format!("{where_}: the times must rise strictly"), None);
            }
        }
        let body: Vec<String> = pts.iter().map(|&(t, x)| format!("{} {}", num_spice(t), num_spice(x))).collect();
        let spec = format!("PWL({}){}", body.join(" "), if repeat { " r=0" } else { "" });
        (spec, json!({"kind": "pwl", "points": pts.len(), "end_s": pts.last().unwrap().0}))
    }

    fn sense(&mut self, key: &str, n1: &str) -> String {
        let s = format!("s__{key}");
        self.lines.push(format!("V_s__{key} {n1} {s} DC 0"));
        s
    }

    fn add(&mut self, p: &Map<String, Value>, i: usize) {
        let where0 = format!("circuit.parts.{i}");
        let typ = p.get("type").and_then(Value::as_str).unwrap_or("");
        if typ == "spice" {
            let lines: Vec<String> = match p.get("lines") {
                Some(Value::String(s)) => vec![s.clone()],
                Some(Value::Array(a)) if a.iter().all(Value::is_string) => a.iter().map(|v| v.as_str().unwrap().to_string()).collect(),
                _ => fail(&format!("{where0}.lines must be a list of SPICE lines"), None),
            };
            for x in &lines {
                let low = x.trim().to_lowercase();
                if low.starts_with(".control") || low.starts_with(".end") || low.starts_with(".tran") || low.starts_with(".ac") || low.starts_with(".op") {
                    fail(&format!("{where0}: raw SPICE line {x:?} sets an analysis or ends the deck"), Some("set the analysis with input analysis; raw lines are for parts and models"));
                }
            }
            self.lines.push(format!("* raw SPICE from {where0}"));
            self.lines.extend(lines);
            self.raw_spice = true;
            return;
        }
        let Some(name) = p.get("name").and_then(Value::as_str) else {
            fail(&format!("{where0}.name must be letters, digits and _"), None);
        };
        if !valid_ident(name) {
            fail(&format!("{where0}.name must be letters, digits and _ (got {name:?})"), None);
        }
        let key = name.to_lowercase();
        if self.parts.contains_key(&key) {
            fail(&format!("{where0}: two parts are named {name:?} (names are case-insensitive, as in SPICE)"), None);
        }
        let where_ = format!("part {name}");
        let (n1, n2) = match typ {
            "resistor" | "capacitor" | "inductor" | "switch" => {
                let Some(b) = p.get("between").and_then(Value::as_array) else {
                    fail(&format!("{where_}.between must be two nodes"), None);
                };
                if b.len() != 2 {
                    fail(&format!("{where_}.between must be two nodes"), None);
                }
                (self.node(Some(&b[0]), &where_), self.node(Some(&b[1]), &where_))
            }
            "diode" => (self.node(p.get("anode"), &format!("{where_}.anode")), self.node(p.get("cathode"), &format!("{where_}.cathode"))),
            "voltage_source" => (self.node(p.get("plus"), &format!("{where_}.plus")), self.node(p.get("minus"), &format!("{where_}.minus"))),
            "current_source" => (self.node(p.get("from"), &format!("{where_}.from")), self.node(p.get("to"), &format!("{where_}.to"))),
            _ => fail(&format!("{where_}.type {typ:?} is not one of resistor, capacitor, inductor, diode, switch, voltage_source, current_source, spice"), None),
        };
        if n1 == n2 {
            fail(&format!("{where_}: both terminals on the same node"), Some("a part must join two different nodes"));
        }
        let s = self.sense(&key, &n1);
        let mut extra = Map::new();
        extra.insert("type".into(), json!(typ));
        let mut val_opt = None;
        let mut ic_opt = None;
        let mut part_lib = None;

        match typ {
            "resistor" | "capacitor" | "inductor" => {
                let v = self.val(p.get("value"), &format!("{where_}.value"));
                if v <= 0.0 {
                    fail(&format!("{where_}.value must be > 0 (got {v})"), Some("ohm, farad or henry, as a plain number: 1e-6 for 1 uF"));
                }
                let letter = match typ { "resistor" => "R", "capacitor" => "C", _ => "L" };
                let mut line = format!("{letter}_{key} {s} {n2} {}", num_spice(v));
                if typ != "resistor" {
                    if let Some(icv) = p.get("ic") {
                        let ic = self.val(Some(icv), &format!("{where_}.ic"));
                        line.push_str(&format!(" IC={}", num_spice(ic)));
                        ic_opt = Some(ic);
                        extra.insert("ic".into(), json!(ic));
                    }
                }
                self.lines.push(line);
                val_opt = Some(v);
                extra.insert("value".into(), json!(v));
            }
            "diode" => {
                let mut model: BTreeMap<String, Value> = BTreeMap::new();
                let mut leak: Option<Value> = None;
                if let Some(pn) = p.get("part").and_then(Value::as_str) {
                    let Some(lib) = diode_lib(pn) else {
                        fail(&format!("{where_}.part {pn:?} is not in the library"), Some("library: [\"BAS70\", \"ideal\"]"));
                    };
                    for &(mk, mv) in lib.model {
                        model.insert(mk.to_string(), json!(mv));
                    }
                    if let Some(lk) = lib.leak_ohm {
                        leak = Some(json!(lk));
                    }
                    extra.insert("source".into(), json!(lib.source));
                    extra.insert("part".into(), json!(pn));
                    part_lib = Some(pn.to_string());
                }
                if let Some(mv) = p.get("model") {
                    let Some(mo) = mv.as_object() else {
                        fail(&format!("{where_}.model must be an object of SPICE diode parameters"), None);
                    };
                    for (k, v) in mo {
                        model.insert(k.clone(), v.clone());
                    }
                    let src = p.get("source").and_then(Value::as_str).or_else(|| extra.get("source").and_then(Value::as_str)).unwrap_or("not stated").to_string();
                    extra.insert("source".into(), json!(src));
                }
                if !p.contains_key("part") && !p.contains_key("model") {
                    fail(&format!("{where_}: name a part ([\"BAS70\", \"ideal\"]) or give a model {{IS, N, RS, ...}}"), None);
                }
                if let Some(lv) = p.get("leak_ohm") {
                    leak = Some(lv.clone());
                }
                let mut mtext = Vec::new();
                let mut mvals = Map::new();
                for (k, v) in &model {
                    let ku = k.to_uppercase();
                    if !ALLOWED_DIODE_PARAMS.contains(&ku.as_str()) {
                        fail(&format!("{where_}.model: {k:?} is not a diode parameter here"), None);
                    }
                    let f = self.val(Some(v), &format!("{where_}.model.{k}"));
                    mtext.push(format!("{ku}={}", num_spice(f)));
                    mvals.insert(ku, json!(f));
                }
                self.models.push(format!(".model DM_{key} D({})", mtext.join(" ")));
                self.lines.push(format!("D_{key} {s} {n2} DM_{key}"));
                let leak_val = if let Some(lv) = leak {
                    if lv.is_null() {
                        None
                    } else {
                        let f = self.val(Some(&lv), &format!("{where_}.leak_ohm"));
                        self.lines.push(format!("R_leak__{key} {s} {n2} {}", num_spice(f)));
                        Some(f)
                    }
                } else {
                    None
                };
                extra.insert("model".into(), Value::Object(mvals));
                extra.insert("leak_ohm".into(), leak_val.map(|f| json!(f)).unwrap_or(Value::Null));
            }
            "switch" => {
                let d_ron = json!(1e-3);
                let d_roff = json!(1e12);
                let ron = self.val(Some(p.get("r_on").unwrap_or(&d_ron)), &format!("{where_}.r_on"));
                let roff = self.val(Some(p.get("r_off").unwrap_or(&d_roff)), &format!("{where_}.r_off"));
                let ctrl = if let Some(clv) = p.get("closed") {
                    let Some(arr) = clv.as_array() else { fail(&format!("{where_}.closed must be a list of [t_on, t_off]"), None); };
                    if arr.is_empty() {
                        fail(&format!("{where_}.closed must be a list of [t_on, t_off]"), None);
                    }
                    let mut spans = Vec::with_capacity(arr.len());
                    for item in arr {
                        let Some(pair) = item.as_array() else { fail(&format!("{where_}.closed must be [t_on, t_off]"), None); };
                        if pair.len() != 2 { fail(&format!("{where_}.closed must be [t_on, t_off]"), None); }
                        spans.push((self.val(Some(&pair[0]), &format!("{where_}.closed")), self.val(Some(&pair[1]), &format!("{where_}.closed"))));
                    }
                    let width = spans.iter().map(|&(a, b)| b - a).fold(f64::INFINITY, f64::min);
                    if width <= 0.0 {
                        fail(&format!("{where_}.closed: every span needs t_off > t_on"), None);
                    }
                    let edge = 1e-6 * if spans[0].0 > 0.0 { width.min(spans[0].0) } else { width };
                    let mut pts = vec![(0.0, 0.0)];
                    for (a, b) in spans {
                        if a <= pts.last().unwrap().0 && a > 0.0 {
                            fail(&format!("{where_}.closed: spans must be in order and apart"), None);
                        }
                        if a == 0.0 {
                            pts = vec![(0.0, 1.0)];
                        } else {
                            pts.push((a, 0.0));
                            pts.push((a + edge, 1.0));
                        }
                        pts.push((b, 1.0));
                        pts.push((b + edge, 0.0));
                    }
                    let body: Vec<String> = pts.iter().map(|&(t, x)| format!("{} {}", num_spice(t), num_spice(x))).collect();
                    format!("PWL({})", body.join(" "))
                } else if let Some(wv) = p.get("wave") {
                    self.wave(Some(wv), &format!("{where_}.wave")).0
                } else {
                    fail(&format!("{where_}: give closed: [[t_on, t_off], ...] or a control wave"), None);
                };
                let c = format!("c__{key}");
                self.lines.push(format!("V_c__{key} {c} 0 {ctrl}"));
                self.models.push(format!(".model SM_{key} SW(VT=0.5 VH=0 RON={} ROFF={})", num_spice(ron), num_spice(roff)));
                self.lines.push(format!("S_{key} {s} {n2} {c} 0 SM_{key}"));
                extra.insert("r_on".into(), json!(ron));
                extra.insert("r_off".into(), json!(roff));
            }
            _ => {
                let def_w = json!({"dc": 0});
                let (spec, wi) = self.wave(Some(p.get("wave").unwrap_or(&def_w)), &format!("{where_}.wave"));
                let ac = if let Some(acv) = p.get("ac") {
                    format!(" AC {}", num_spice(self.val(Some(acv), &format!("{where_}.ac"))))
                } else {
                    String::new()
                };
                let letter = if typ == "voltage_source" { "V" } else { "I" };
                self.lines.push(format!("{letter}_{key} {s} {n2} {spec}{ac}"));
                extra.insert("wave".into(), wi);
            }
        }
        self.part_order.push(key.clone());
        self.parts.insert(key, PartInfo { name: name.to_string(), typ: typ.to_string(), n1, n2, value: val_opt, ic: ic_opt, part_lib, extra });
    }

    fn text(&self, analysis: &str, opt_nums: &BTreeMap<String, f64>, method: Option<&str>, saves: Option<&[String]>, raw_path: &str) -> String {
        let mut out = vec!["* Bench circuit instrument deck".to_string()];
        out.extend(self.lines.clone());
        out.extend(self.models.clone());
        let mut opt: Vec<String> = opt_nums.iter().map(|(k, &v)| format!("{k}={}", num_spice(v))).collect();
        if let Some(m) = method {
            opt.push(format!("method={m}"));
        }
        if !opt.is_empty() {
            out.push(format!(".options {}", opt.join(" ")));
        }
        out.push(".control".into());
        out.push("set filetype=binary".into());
        if let Some(sv) = saves {
            out.push(format!("save {}", sv.join(" ")));
        }
        out.push(analysis.into());
        out.push(format!("write {raw_path}"));
        out.push("quit".into());
        out.push(".endc".into());
        out.push(".end".into());
        out.join("\n") + "\n"
    }
}

// ---------------------------------------------------------------- ngspice binary raw file

#[derive(Clone, Copy)]
struct Cpx(f64, f64);

impl Cpx {
    fn abs(self) -> f64 { self.0.hypot(self.1) }
    fn arg(self) -> f64 { self.1.atan2(self.0) }
    fn sub(self, o: Cpx) -> Cpx { Cpx(self.0 - o.0, self.1 - o.1) }
    fn mul(self, o: Cpx) -> Cpx { Cpx(self.0 * o.0 - self.1 * o.1, self.0 * o.1 + self.1 * o.0) }
}

struct RawData {
    npts: usize,
    vecs: BTreeMap<String, Vec<Cpx>>,
}

fn read_raw(path: &str) -> RawData {
    let data = std::fs::read(path).unwrap_or_else(|e| fail(&format!("cannot read {path}: {e}"), None));
    let marker = b"Binary:\n";
    let pos = data.windows(marker.len()).position(|w| w == marker).unwrap_or_else(|| fail("sim.raw missing Binary: marker", None));
    let head_str = String::from_utf8_lossy(&data[..pos]);
    let mut nvars = 0usize;
    let mut npts = 0usize;
    let mut is_complex = false;
    let mut in_vars = false;
    let mut names = Vec::new();
    for ln in head_str.lines() {
        if let Some(rest) = ln.strip_prefix("No. Variables:") {
            nvars = rest.trim().parse().unwrap_or(0);
        } else if let Some(rest) = ln.strip_prefix("No. Points:") {
            npts = rest.trim().parse().unwrap_or(0);
        } else if let Some(rest) = ln.strip_prefix("Flags:") {
            is_complex = rest.contains("complex");
        } else if ln.starts_with("Variables:") {
            in_vars = true;
        } else if in_vars && !ln.trim().is_empty() {
            let parts: Vec<&str> = ln.split_whitespace().collect();
            if parts.len() >= 2 {
                names.push(parts[1].to_lowercase());
            }
        }
    }
    let body = &data[pos + marker.len()..];
    let mut cols: Vec<Vec<Cpx>> = (0..nvars).map(|_| Vec::with_capacity(npts)).collect();
    let mut off = 0usize;
    let read_f64 = |buf: &[u8], o: &mut usize| -> f64 {
        let bytes: [u8; 8] = buf[*o..*o + 8].try_into().unwrap();
        *o += 8;
        f64::from_le_bytes(bytes)
    };
    for _ in 0..npts {
        for v in 0..nvars {
            let re = read_f64(body, &mut off);
            let im = if is_complex { read_f64(body, &mut off) } else { 0.0 };
            cols[v].push(Cpx(re, im));
        }
    }
    let mut vecs = BTreeMap::new();
    for (name, col) in names.into_iter().zip(cols) {
        vecs.insert(name, col);
    }
    RawData { npts, vecs }
}

fn parse_quantity(q: &str) -> Option<(char, String, Option<String>)> {
    let s = q.trim();
    let first = s.chars().next()?.to_ascii_lowercase();
    if !matches!(first, 'v' | 'i' | 'p') {
        return None;
    }
    let rest = s[1..].trim();
    if !rest.starts_with('(') || !rest.ends_with(')') {
        return None;
    }
    let inner = &rest[1..rest.len() - 1];
    let parts: Vec<&str> = inner.split(',').map(str::trim).collect();
    if parts.is_empty() || parts.len() > 2 || !valid_ident(parts[0]) {
        return None;
    }
    if parts.len() == 2 {
        if !valid_ident(parts[1]) {
            return None;
        }
        Some((first, parts[0].to_string(), Some(parts[1].to_string())))
    } else {
        Some((first, parts[0].to_string(), None))
    }
}

fn volt_s<'a>(raw: &'a RawData, s: &str) -> Option<&'a [Cpx]> {
    if s == "0" {
        return None;
    }
    raw.vecs.get(&format!("v({s})")).or_else(|| raw.vecs.get(s)).map(Vec::as_slice)
}

fn get_vec(raw: &RawData, deck: &Deck, q: &str, where_: &str) -> (Vec<Cpx>, &'static str) {
    let Some((k, a, b)) = parse_quantity(q) else {
        fail(&format!("{where_}: {q:?} is not v(node), v(a,b), i(part) or p(part)"), None);
    };
    let n = raw.npts;
    let zeros = vec![Cpx(0.0, 0.0); n];
    if k == 'v' {
        let sa = deck.lookup(&a, where_);
        let va = if sa == "0" {
            zeros.clone()
        } else {
            volt_s(raw, &sa)
                .unwrap_or_else(|| fail(&format!("{where_}: node {a:?} is not in the circuit"), None))
                .to_vec()
        };
        let out = if let Some(bn) = b {
            let sb = deck.lookup(&bn, where_);
            if sb == "0" {
                va
            } else {
                let vb = volt_s(raw, &sb).unwrap_or_else(|| fail(&format!("{where_}: node {bn:?} is not in the circuit"), None));
                va.iter().zip(vb).map(|(&x, &y)| x.sub(y)).collect()
            }
        } else {
            va
        };
        return (out, "V");
    }
    if b.is_some() {
        fail(&format!("{where_}: {q:?}: i() and p() take one part name"), None);
    }
    let key = a.to_lowercase();
    let Some(info) = deck.parts.get(&key) else {
        fail(&format!("{where_}: no part named {a:?}"), None);
    };
    let i_vec = raw
        .vecs
        .get(&format!("i(v_s__{key})"))
        .or_else(|| raw.vecs.get(&format!("v_s__{key}#branch")))
        .unwrap_or_else(|| fail(&format!("{where_}: the current of {a:?} was not saved"), None));
    if k == 'i' {
        return (i_vec.clone(), "A");
    }
    let v1 = volt_s(raw, &info.n1);
    let v2 = volt_s(raw, &info.n2);
    let mut p = Vec::with_capacity(n);
    for idx in 0..n {
        let a1 = v1.map(|s| s[idx]).unwrap_or(Cpx(0.0, 0.0));
        let a2 = v2.map(|s| s[idx]).unwrap_or(Cpx(0.0, 0.0));
        p.push(a1.sub(a2).mul(i_vec[idx]));
    }
    (p, "W")
}

// ---------------------------------------------------------------- statistics

fn trapz(y: &[f64], t: &[f64]) -> f64 {
    let mut s = 0.0;
    for i in 1..t.len() {
        s += 0.5 * (y[i] + y[i - 1]) * (t[i] - t[i - 1]);
    }
    s
}

fn interp_at(t: &[f64], y: &[f64], at: f64) -> f64 {
    if at <= t[0] {
        return y[0];
    }
    let last = t.len() - 1;
    if at >= t[last] {
        return y[last];
    }
    let idx = t.partition_point(|&x| x < at);
    if idx == 0 {
        return y[0];
    }
    let (t0, t1) = (t[idx - 1], t[idx]);
    let (y0, y1) = (y[idx - 1], y[idx]);
    if (t1 - t0).abs() == 0.0 {
        return y0;
    }
    y0 + (y1 - y0) * (at - t0) / (t1 - t0)
}

fn window(t: &[f64], y: &[f64], lo: f64, hi: f64) -> Option<(Vec<f64>, Vec<f64>)> {
    let lo = lo.max(t[0]);
    let hi = hi.min(*t.last().unwrap());
    if hi <= lo {
        return None;
    }
    let mut tw = vec![lo];
    let mut yw = vec![interp_at(t, y, lo)];
    for (&ti, &yi) in t.iter().zip(y.iter()) {
        if ti > lo && ti < hi {
            tw.push(ti);
            yw.push(yi);
        }
    }
    tw.push(hi);
    yw.push(interp_at(t, y, hi));
    Some((tw, yw))
}

fn tran_stat(t: &[f64], y: &[f64], m: &Map<String, Value>, where_: &str) -> (Option<f64>, Option<String>) {
    let stat = m.get("stat").and_then(Value::as_str).unwrap_or("");
    let end = *t.last().unwrap();
    let mut lo = m.get("from_s").and_then(Value::as_f64).unwrap_or(t[0]);
    let hi = m.get("to_s").and_then(Value::as_f64).unwrap_or(end);
    if let Some(ls) = m.get("last_s").and_then(Value::as_f64) {
        lo = end - ls;
    }
    if stat == "at" {
        let Some(at) = m.get("time_s").and_then(Value::as_f64) else {
            fail(&format!("{where_}: stat at needs time_s"), None);
        };
        return (Some(interp_at(t, y, at)), None);
    }
    if stat == "time_to" {
        let Some(level) = m.get("level").and_then(Value::as_f64) else {
            fail(&format!("{where_}: stat time_to needs level"), None);
        };
        let d = m.get("direction").and_then(Value::as_str).unwrap_or("either");
        let after = m.get("after_s").and_then(Value::as_f64).unwrap_or(lo);
        let k0 = t.partition_point(|&x| x < after);
        if t.len() - k0 < 2 {
            return (None, Some("the run ends before after_s".into()));
        }
        let tt = &t[k0..];
        let yy: Vec<f64> = y[k0..].iter().map(|&v| v - level).collect();
        for j in 0..yy.len() - 1 {
            let (s0, s1) = (yy[j], yy[j + 1]);
            let hit = match d {
                "rise" => s0 < 0.0 && s1 >= 0.0,
                "fall" => s0 > 0.0 && s1 <= 0.0,
                _ => (s0 < 0.0 && s1 >= 0.0) || (s0 > 0.0 && s1 <= 0.0),
            };
            if hit {
                let tc = tt[j] + (tt[j + 1] - tt[j]) * (0.0 - s0) / (s1 - s0);
                return (Some(tc), None);
            }
        }
        let mname = m.get("name").and_then(Value::as_str).unwrap_or("");
        return (None, Some(format!("{mname}: the level {level:e} is never reached ({d}) by {end:e} s")));
    }
    let Some((tw, yw)) = window(t, y, lo, hi) else {
        fail(&format!("{where_}: the window {lo} to {hi} s holds no time"), None);
    };
    let span = tw.last().unwrap() - tw[0];
    match stat {
        "mean" => (Some(trapz(&yw, &tw) / span), None),
        "rms" => {
            let y2: Vec<f64> = yw.iter().map(|&v| v * v).collect();
            (Some((trapz(&y2, &tw) / span).max(0.0).sqrt()), None)
        }
        "integral" => (Some(trapz(&yw, &tw)), None),
        "max" => (Some(yw.iter().copied().fold(f64::NEG_INFINITY, f64::max)), None),
        "min" => (Some(yw.iter().copied().fold(f64::INFINITY, f64::min)), None),
        "peak" => (Some(yw.iter().map(|v| v.abs()).fold(0.0_f64, f64::max)), None),
        "peak_to_peak" => {
            let mn = yw.iter().copied().fold(f64::INFINITY, f64::min);
            let mx = yw.iter().copied().fold(f64::NEG_INFINITY, f64::max);
            (Some(mx - mn), None)
        }
        "final" => (Some(*yw.last().unwrap()), None),
        "change" => (Some(yw.last().unwrap() - yw[0]), None),
        "initial" => (Some(yw[0]), None),
        _ => fail(&format!("{where_}: stat {stat:?} is not one of mean, rms, max, min, peak, peak_to_peak, final, initial, change, at, time_to, integral (transient)"), None),
    }
}

fn unwrap_deg(z: &[Cpx]) -> Vec<f64> {
    let mut out = Vec::with_capacity(z.len());
    if z.is_empty() {
        return out;
    }
    let mut prev = z[0].arg();
    let mut acc = prev;
    out.push(acc.to_degrees());
    for &c in &z[1..] {
        let a = c.arg();
        let mut diff = a - prev;
        while diff > PI {
            diff -= 2.0 * PI;
        }
        while diff < -PI {
            diff += 2.0 * PI;
        }
        acc += diff;
        prev = a;
        out.push(acc.to_degrees());
    }
    out
}

fn ac_stat(f: &[f64], z: &[Cpx], m: &Map<String, Value>, where_: &str) -> (Option<f64>, Option<String>) {
    let stat = m.get("stat").and_then(Value::as_str).unwrap_or("");
    let mag: Vec<f64> = z.iter().map(|c| c.abs()).collect();
    let log_f: Vec<f64> = f.iter().map(|x| x.ln()).collect();
    if stat == "at" {
        let freq = m.get("frequency_Hz").and_then(Value::as_f64).unwrap_or_else(|| fail(&format!("{where_}: stat at needs frequency_Hz"), None));
        let log_m: Vec<f64> = mag.iter().map(|x| x.ln()).collect();
        return (Some(interp_at(&log_f, &log_m, freq.ln()).exp()), None);
    }
    if stat == "phase_at" {
        let freq = m.get("frequency_Hz").and_then(Value::as_f64).unwrap_or_else(|| fail(&format!("{where_}: stat phase_at needs frequency_Hz"), None));
        let ph = unwrap_deg(z);
        return (Some(interp_at(&log_f, &ph, freq.ln())), None);
    }
    let mut k = 0usize;
    for i in 1..mag.len() {
        if mag[i] > mag[k] {
            k = i;
        }
    }
    let (fpk, mpk) = if k > 0 && k < f.len() - 1 {
        let dx0 = f[k - 1].ln() - f[k].ln();
        let dx2 = f[k + 1].ln() - f[k].ln();
        let y0 = mag[k - 1].ln();
        let y1 = mag[k].ln();
        let y2 = mag[k + 1].ln();
        let denom = dx0 * dx2 * (dx0 - dx2);
        let a = (dx2 * (y0 - y1) - dx0 * (y2 - y1)) / denom;
        let b = (dx0 * dx0 * (y2 - y1) - dx2 * dx2 * (y0 - y1)) / denom;
        let c = y1;
        let xp = if a < 0.0 { -b / (2.0 * a) } else { 0.0 };
        (f[k] * xp.exp(), (a * xp * xp + b * xp + c).exp())
    } else {
        (f[k], mag[k])
    };
    match stat {
        "peak" => (Some(mpk), None),
        "peak_frequency" => (Some(fpk), None),
        "bandwidth" | "q" => {
            let lvl = mpk / 2.0_f64.sqrt();
            let mut lo = None;
            for j in (1..=k).rev() {
                if mag[j - 1] < lvl && lvl <= mag[j] {
                    let frac = (lvl - mag[j - 1]) / (mag[j] - mag[j - 1]);
                    lo = Some((f[j - 1].ln() + frac * (f[j].ln() - f[j - 1].ln())).exp());
                    break;
                }
            }
            let mut hi = None;
            for j in k..f.len() - 1 {
                if mag[j + 1] < lvl && lvl <= mag[j] {
                    let frac = (lvl - mag[j + 1]) / (mag[j] - mag[j + 1]);
                    hi = Some((f[j + 1].ln() + frac * (f[j].ln() - f[j + 1].ln())).exp());
                    break;
                }
            }
            let (Some(lo), Some(hi)) = (lo, hi) else {
                let mname = m.get("name").and_then(Value::as_str).unwrap_or("");
                return (None, Some(format!("{mname}: the -3 dB points are not both inside the sweep")));
            };
            if stat == "bandwidth" { (Some(hi - lo), None) } else { (Some(fpk / (hi - lo)), None) }
        }
        _ => fail(&format!("{where_}: stat {stat:?} is not one of peak, peak_frequency, bandwidth, q, at, phase_at (ac)"), None),
    }
}

fn stat_unit(stat: &str, base: &str) -> &'static str {
    match stat {
        "time_to" => "s",
        "peak_frequency" | "bandwidth" => "Hz",
        "q" => "",
        "phase_at" => "deg",
        "integral" => match base {
            "W" => "J",
            "A" => "C",
            "V" => "V s",
            _ => "",
        },
        _ => match base {
            "V" => "V",
            "A" => "A",
            "W" => "W",
            _ => "",
        },
    }
}

fn find_ngspice() -> PathBuf {
    if let Ok(dir) = std::env::var("BENCH_INSTRUMENT_DIR") {
        let p = PathBuf::from(dir).join("bin").join("ngspice");
        if p.exists() {
            return p;
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(parent) = exe.parent() {
            let p = parent.join("ngspice");
            if p.exists() {
                return p;
            }
        }
    }
    PathBuf::from("bin/ngspice")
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
    let req = Request::read();
    let inp = &req.inputs;

    // Resolve params in dependency order
    let mut params: BTreeMap<String, f64> = BTreeMap::new();
    let mut todo: BTreeMap<String, Value> = BTreeMap::new();
    if let Some(po) = inp.get("params").and_then(Value::as_object) {
        for (k, v) in po {
            if !valid_ident(k) || is_safe_ident(k) {
                fail(&format!("params: {k:?} must be letters, digits and _, and not a function name"), None);
            }
            todo.insert(k.clone(), v.clone());
        }
    }
    while !todo.is_empty() {
        let mut progressed = Vec::new();
        for (k, v) in &todo {
            let res = if v.is_boolean() {
                Err("bool".into())
            } else if let Some(f) = v.as_f64() {
                if f.is_finite() { Ok(f) } else { Err("not finite".into()) }
            } else if let Some(s) = v.as_str() {
                Parser::new(s, &params).parse_all()
            } else {
                Err("not a number".into())
            };
            if let Ok(f) = res {
                params.insert(k.clone(), f);
                progressed.push(k.clone());
            }
        }
        if progressed.is_empty() {
            let first_k = todo.keys().next().unwrap().clone();
            let _ = evaluate(Some(&todo[&first_k]), &params, &format!("params.{first_k}"));
            fail(&format!("params: {:?} refer to each other in a circle", todo.keys().collect::<Vec<_>>()), None);
        }
        for k in progressed {
            todo.remove(&k);
        }
    }

    let mut circuit_val = inp.get("circuit").cloned();
    if let Some(cf) = req.str("circuit_file") {
        if !cf.is_empty() {
            let txt = std::fs::read_to_string(cf).unwrap_or_else(|e| fail(&format!("circuit_file: not a JSON netlist ({e})"), None));
            circuit_val = Some(serde_json::from_str(&txt).unwrap_or_else(|e| fail(&format!("circuit_file: not a JSON netlist ({e})"), None)));
        }
    }
    let Some(circuit_obj) = circuit_val.and_then(|v| v.as_object().cloned()) else {
        fail("give the circuit as input circuit (an object) or circuit_file", None);
    };
    let wave_file = req.str("wave_file").filter(|s| !s.is_empty()).map(str::to_string);
    let deck = Deck::build(&circuit_obj, &params, wave_file);

    let default_an = json!({"type": "op"});
    let an = inp.get("analysis").and_then(Value::as_object).unwrap_or_else(|| default_an.as_object().unwrap());
    let typ = an.get("type").and_then(Value::as_str).unwrap_or("");
    let mut uic = false;
    let analysis_cmd = match typ {
        "op" => "op".to_string(),
        "tran" => {
            let dur = evaluate(an.get("duration_s"), &params, "analysis.duration_s");
            let def_step = json!(dur / 1000.0);
            let step = evaluate(Some(an.get("step_s").unwrap_or(&def_step)), &params, "analysis.step_s");
            if dur <= 0.0 || step <= 0.0 || step > dur {
                fail("analysis: need 0 < step_s <= duration_s", Some("step_s is the largest step the simulator may take (and the print step)"));
            }
            let def_max = json!(step);
            let maxstep = evaluate(Some(an.get("max_step_s").unwrap_or(&def_max)), &params, "analysis.max_step_s");
            let start = an.get("start").and_then(Value::as_str).unwrap_or("auto");
            let has_ic = deck.parts.values().any(|p| p.ic.is_some());
            if !matches!(start, "auto" | "op" | "zero") {
                fail("analysis.start must be auto, op or zero", None);
            }
            uic = start == "zero" || (start == "auto" && has_ic);
            if start == "op" && has_ic {
                fail("analysis.start op ignores the parts' ic", Some("use start zero (or auto) when parts have ic"));
            }
            let z = json!(0.0);
            let tsave = evaluate(Some(an.get("save_from_s").unwrap_or(&z)), &params, "analysis.save_from_s");
            format!("tran {} {} {} {}{}", num_spice(step), num_spice(dur), num_spice(tsave), num_spice(maxstep), if uic { " uic" } else { "" })
        }
        "ac" => {
            let f1 = evaluate(an.get("from_Hz"), &params, "analysis.from_Hz");
            let f2 = evaluate(an.get("to_Hz"), &params, "analysis.to_Hz");
            let ppd = an.get("points_per_decade").and_then(Value::as_u64).unwrap_or(100);
            if !(0.0 < f1 && f1 < f2) || ppd < 1 {
                fail("analysis: need 0 < from_Hz < to_Hz and points_per_decade >= 1", None);
            }
            format!("ac dec {ppd} {} {}", num_spice(f1), num_spice(f2))
        }
        _ => fail("analysis.type must be op, tran or ac", None),
    };

    let mut opt_nums: BTreeMap<String, f64> = BTreeMap::new();
    let mut method: Option<String> = None;
    let empty_opts = Map::new();
    let opts = inp.get("options").and_then(Value::as_object).unwrap_or(&empty_opts);
    for k in ["reltol", "abstol", "vntol", "gmin", "temp", "chgtol", "itl4"] {
        if let Some(v) = opts.get(k) {
            opt_nums.insert(k.into(), evaluate(Some(v), &params, &format!("options.{k}")));
        }
    }
    if let Some(tc) = inp.get("temperature_C") {
        opt_nums.insert("temp".into(), evaluate(Some(tc), &params, "temperature_C"));
        let tnom = if let Some(tv) = opts.get("tnom") {
            evaluate(Some(tv), &params, "options.tnom")
        } else {
            27.0
        };
        opt_nums.insert("tnom".into(), tnom);
    }
    if let Some(&temp) = opt_nums.get("temp") {
        if (temp - 27.0).abs() > 1e-9 {
            let ideal: Vec<&String> = deck.parts.values().filter(|p| p.part_lib.as_deref() == Some("ideal")).map(|p| &p.name).collect();
            if !ideal.is_empty() {
                fail(&format!("the ideal diode has no temperature behaviour: {ideal:?}"), Some("leave temperature_C out, or use a real part (BAS70)"));
            }
        }
    }
    if let Some(mv) = opts.get("method").and_then(Value::as_str) {
        if !matches!(mv, "trap" | "gear") {
            fail("options.method must be trap or gear", None);
        }
        method = Some(mv.to_string());
    }
    for k in opts.keys() {
        if !matches!(k.as_str(), "reltol" | "abstol" | "vntol" | "gmin" | "temp" | "chgtol" | "itl4" | "method" | "tnom") {
            fail(&format!("options: {k:?} not known"), Some("known: reltol abstol vntol gmin chgtol itl4 method tnom"));
        }
    }

    let keep = req.str("keep").unwrap_or("all");
    let measures: Vec<Map<String, Value>> = inp
        .get("measures")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .enumerate()
                .map(|(j, v)| {
                    let Some(mo) = v.as_object() else { fail(&format!("measures.{j}: needs a name, of and stat"), None); };
                    let Some(mn) = mo.get("name").and_then(Value::as_str) else { fail(&format!("measures.{j}: needs a name"), None); };
                    if !valid_ident(mn) { fail(&format!("measures.{j}: invalid name {mn:?}"), None); }
                    mo.clone()
                })
                .collect()
        })
        .unwrap_or_default();

    let mut saves: Option<Vec<String>> = None;
    if keep == "measured" && !deck.raw_spice {
        let mut set: BTreeSet<String> = BTreeSet::new();
        let mut qs: Vec<String> = measures.iter().filter_map(|m| m.get("of").and_then(Value::as_str).map(str::to_string)).collect();
        if let Some(pl) = inp.get("plot").and_then(Value::as_array) {
            for q in pl {
                if let Some(s) = q.as_str() {
                    qs.push(s.to_string());
                }
            }
        }
        for q in qs {
            if let Some((k, a, b)) = parse_quantity(&q) {
                if k == 'v' {
                    for n in std::iter::once(a).chain(b) {
                        let s = deck.lookup(&n, "measures");
                        if s != "0" {
                            set.insert(format!("v({s})"));
                        }
                    }
                } else {
                    let key = a.to_lowercase();
                    if let Some(info) = deck.parts.get(&key) {
                        set.insert(format!("i(v_s__{key})"));
                        if info.n1 != "0" {
                            set.insert(format!("v({})", info.n1));
                        }
                        if info.n2 != "0" {
                            set.insert(format!("v({})", info.n2));
                        }
                    }
                }
            }
        }
        if !set.is_empty() {
            saves = Some(set.into_iter().collect());
        }
    } else if keep != "all" && keep != "measured" {
        fail("keep must be all or measured", None);
    }

    let balance_on = typ == "tran" && req.bool("energy_balance").unwrap_or(true) && saves.is_none() && !deck.raw_spice;
    let deck_text = deck.text(&analysis_cmd, &opt_nums, method.as_deref(), saves.as_deref(), "sim.raw");
    std::fs::write(out("deck.cir"), &deck_text).unwrap_or_else(|e| fail(&format!("cannot write out/deck.cir: {e}"), None));

    let ngspice = find_ngspice();
    if !ngspice.exists() {
        fail("ngspice is not installed", Some("run sh instruments/circuit/install.sh once"));
    }
    // ngspice gets `timeout_s` of wall time and is stopped when that runs out. What it prints goes
    // to two files, not to pipes: a long run prints more than a pipe holds.
    let limit_s = req.f64("timeout_s").unwrap_or(3000.0);
    if !(limit_s > 0.0) {
        fail("timeout_s must be above 0", None);
    }
    let said = |name: &str| std::fs::File::create(name).unwrap_or_else(|e| fail(&format!("cannot write {name}: {e}"), None));
    let mut child = Command::new(&ngspice)
        .args(["-n", "-b", "out/deck.cir"])
        .env("SPICE_ASCIIRAWFILE", "0")
        .stdout(said("ngspice.stdout"))
        .stderr(said("ngspice.stderr"))
        .spawn()
        .unwrap_or_else(|e| fail(&format!("failed to run ngspice: {e}"), None));
    let started = std::time::Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) => {}
            Err(e) => fail(&format!("failed to wait for ngspice: {e}"), None),
        }
        if started.elapsed().as_secs_f64() > limit_s {
            let _ = child.kill();
            let _ = child.wait();
            fail(
                &format!("ngspice was stopped: it ran longer than timeout_s = {limit_s} s"),
                Some("raise timeout_s, shorten analysis.duration_s, or give a larger step"),
            );
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    let read = |name: &str| std::fs::read(name).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
    let log = format!("{}{}", read("ngspice.stdout"), read("ngspice.stderr"));
    let _ = std::fs::write("ngspice.log", &log);
    let aborted = log.contains("simulation(s) aborted") || log.contains("Timestep too small");
    if !Path::new("sim.raw").exists() || aborted {
        let errs: Vec<&str> = log
            .lines()
            .filter(|ln| {
                let l = ln.to_lowercase();
                l.contains("error") || l.contains("too small") || l.contains("singular") || l.contains("abort")
            })
            .take(4)
            .collect();
        let hint = if errs.iter().any(|e| e.contains("too small")) {
            "the simulator could not converge: lower step_s or max_step_s, give diodes some RS, try options.method gear"
        } else if errs.iter().any(|e| e.to_lowercase().contains("singular")) {
            "a node has no DC path to ground (a capacitor or current source alone on a node): add a large resistor to ground"
        } else {
            "read the deck (out/deck.cir) and the log"
        };
        let msg = if errs.is_empty() { log.chars().rev().take(300).collect::<String>().chars().rev().collect() } else { errs.join("; ") };
        fail(&format!("ngspice did not finish: {msg}"), Some(hint));
    }

    let raw = read_raw("sim.raw");
    let mut warnings: Vec<String> = Vec::new();
    for ln in log.lines() {
        let low = ln.to_lowercase();
        if low.contains("warning") && !low.contains("init file") && !ln.contains("spinit") {
            warnings.push(format!("ngspice: {}", ln.trim()));
            if warnings.len() >= 10 {
                break;
            }
        }
    }

    let mut values = Map::new();
    values.insert("analysis".into(), json!(typ));
    values.insert("simulator".into(), json!("ngspice-47"));
    values.insert("uic".into(), json!(uic));

    let t_axis: Vec<f64> = if typ == "tran" {
        let tv: Vec<f64> = raw.vecs["time"].iter().map(|c| c.0).collect();
        values.insert("points".into(), json!(tv.len()));
        values.insert("duration_s".into(), json!(*tv.last().unwrap_or(&0.0)));
        tv
    } else if typ == "ac" {
        let fv: Vec<f64> = raw.vecs["frequency"].iter().map(|c| c.0).collect();
        values.insert("points".into(), json!(fv.len()));
        fv
    } else {
        Vec::new()
    };

    let mut measures_out = Map::new();
    let mut munits = Map::new();
    let mut figures = Map::new();
    let mut measures_num: BTreeMap<String, Option<f64>> = BTreeMap::new();

    for (j, m0) in measures.iter().enumerate() {
        let mname = m0["name"].as_str().unwrap();
        let where_ = format!("measures.{j} ({mname})");
        let mut m = m0.clone();
        for k in ["time_s", "level", "after_s", "from_s", "to_s", "last_s", "frequency_Hz"] {
            if let Some(v) = m0.get(k) {
                let f = evaluate(Some(v), &params, &format!("{where_}.{k}"));
                m.insert(k.into(), json!(f));
            }
        }
        let of_s = m.get("of").and_then(Value::as_str).unwrap_or("");
        let (y, base) = get_vec(&raw, &deck, of_s, &where_);
        let stat = m.get("stat").and_then(Value::as_str).unwrap_or(if typ == "op" { "value" } else { "" });
        let (x, note) = if typ == "op" {
            if stat != "value" {
                fail(&format!("{where_}: an operating point has only stat value"), None);
            }
            (Some(y[0].0), None)
        } else if typ == "tran" {
            let yr: Vec<f64> = y.iter().map(|c| c.0).collect();
            tran_stat(&t_axis, &yr, &m, &where_)
        } else {
            ac_stat(&t_axis, &y, &m, &where_)
        };
        if let Some(n) = note {
            warnings.push(n);
        }
        let u = stat_unit(stat, base);
        measures_num.insert(mname.to_string(), x);
        let xv = x.map(finite_json).unwrap_or(Value::Null);
        measures_out.insert(mname.to_string(), xv.clone());
        munits.insert(mname.to_string(), json!(u));
        figures.insert(mname.to_string(), json!({"value": xv, "unit": u, "of": of_s, "stat": stat}));
    }
    values.insert("measures".into(), Value::Object(measures_out));
    values.insert("measure_units".into(), Value::Object(munits));
    values.insert("figures".into(), Value::Object(figures));

    if typ == "op" {
        let mut op_nodes = Map::new();
        for (s, n) in &deck.nodes {
            if let Some(v) = raw.vecs.get(&format!("v({s})")) {
                op_nodes.insert(n.clone(), finite_json(v[0].0));
            }
        }
        let mut op_curr = Map::new();
        for k in &deck.part_order {
            let p = &deck.parts[k];
            if let Some(v) = raw.vecs.get(&format!("i(v_s__{k})")) {
                op_curr.insert(p.name.clone(), finite_json(v[0].0));
            }
        }
        values.insert("op".into(), json!({"nodes": op_nodes, "currents": op_curr}));
    }

    if balance_on {
        let mut src = 0.0_f64;
        let mut diss = 0.0_f64;
        let mut stored = 0.0_f64;
        for k in &deck.part_order {
            let p = &deck.parts[k];
            let (pw, _) = get_vec(&raw, &deck, &format!("p({})", p.name), "balance");
            let pr: Vec<f64> = pw.iter().map(|c| c.0).collect();
            let e = trapz(&pr, &t_axis);
            match p.typ.as_str() {
                "voltage_source" | "current_source" => src += -e,
                "resistor" | "diode" | "switch" => diss += e,
                "capacitor" => {
                    let v1 = volt_s(&raw, &p.n1);
                    let v2 = volt_s(&raw, &p.n2);
                    let v0 = v1.map(|s| s[0].0).unwrap_or(0.0) - v2.map(|s| s[0].0).unwrap_or(0.0);
                    let vn = v1.map(|s| s.last().unwrap().0).unwrap_or(0.0) - v2.map(|s| s.last().unwrap().0).unwrap_or(0.0);
                    stored += 0.5 * p.value.unwrap() * (vn * vn - v0 * v0);
                }
                "inductor" => {
                    let iv = &raw.vecs[&format!("i(v_s__{k})")];
                    let i0 = iv[0].0;
                    let i_end = iv.last().unwrap().0;
                    stored += 0.5 * p.value.unwrap() * (i_end * i_end - i0 * i0);
                }
                _ => {}
            }
        }
        let scale = src.abs().max(diss.abs() + stored.abs()).max(1e-300);
        let err = (src - diss - stored) / scale;
        values.insert("energy_balance".into(), json!({"source_J": src, "dissipated_J": diss, "stored_change_J": stored, "error": err}));
        values.insert("energy_balance_error".into(), json!(err.abs()));
        if err.abs() > 1e-3 {
            warnings.push(format!("energy balance error {err:.2e}: the step is too coarse for this circuit (lower step_s or max_step_s)"));
        }
    }

    if let Some(crit) = inp.get("criterion").and_then(Value::as_object) {
        let cname = crit.get("measure").and_then(Value::as_str).unwrap_or("");
        let Some(&x_opt) = measures_num.get(cname) else {
            fail(&format!("criterion.measure {cname:?} is not one of the measures"), None);
        };
        let mut ok = x_opt.is_some();
        if let Some(x) = x_opt {
            if let Some(al) = crit.get("at_least") {
                ok &= x >= evaluate(Some(al), &params, "criterion.at_least");
            }
            if let Some(am) = crit.get("at_most") {
                ok &= x <= evaluate(Some(am), &params, "criterion.at_most");
            }
            if let Some(wv) = crit.get("within").and_then(Value::as_array) {
                if wv.len() == 2 {
                    let lo = evaluate(Some(&wv[0]), &params, "criterion.within");
                    let hi = evaluate(Some(&wv[1]), &params, "criterion.within");
                    ok &= lo <= x && x <= hi;
                }
            }
        }
        let text_c = crit.get("text").and_then(Value::as_str).map(str::to_string).unwrap_or_else(|| format!("{cname} criterion"));
        values.insert("ok".into(), json!(ok));
        values.insert("criterion".into(), json!(text_c));
        values.insert("criterion_value".into(), x_opt.map(finite_json).unwrap_or(Value::Null));
        values.insert("verdict_text".into(), json!(format!("{}{text_c}", if ok { "meets: " } else { "does not meet: " })));
    }

    let mut parts_out = Map::new();
    for k in &deck.part_order {
        let p = &deck.parts[k];
        parts_out.insert(p.name.clone(), Value::Object(p.extra.clone()));
    }
    let mut node_names: Vec<String> = deck.nodes.values().cloned().collect();
    node_names.sort();
    values.insert("parts".into(), Value::Object(parts_out));
    values.insert("nodes".into(), json!(node_names));
    values.insert("warnings".into(), json!(warnings));

    // Write waveforms.csv and plot.png
    let mut cols: Vec<(String, &[Cpx])> = Vec::new();
    let mut node_pairs: Vec<(&String, &String)> = deck.nodes.iter().collect();
    node_pairs.sort_by_key(|kv| kv.1);
    for (s, n) in node_pairs {
        if let Some(v) = raw.vecs.get(&format!("v({s})")) {
            cols.push((format!("v({n})"), v.as_slice()));
        }
    }
    for k in &deck.part_order {
        let p = &deck.parts[k];
        if let Some(v) = raw.vecs.get(&format!("i(v_s__{k})")) {
            cols.push((format!("i({})", p.name), v.as_slice()));
        }
    }

    let max_rows = inp.get("csv_max_rows").and_then(Value::as_u64).unwrap_or(20000) as usize;
    let mut csv_s = String::new();
    if typ == "op" {
        csv_s.push_str("quantity,value\n");
        for (name, col) in &cols {
            csv_s.push_str(&format!("{name},{:.9e}\n", col[0].0));
        }
    } else if typ == "ac" {
        csv_s.push_str("frequency_Hz");
        for (name, _) in &cols {
            csv_s.push_str(&format!(",|{name}|"));
        }
        for (name, _) in &cols {
            csv_s.push_str(&format!(",phase_deg {name}"));
        }
        csv_s.push('\n');
        for j in 0..t_axis.len() {
            csv_s.push_str(&format!("{:.9e}", t_axis[j]));
            for (_, col) in &cols {
                csv_s.push_str(&format!(",{:.9e}", col[j].abs()));
            }
            for (_, col) in &cols {
                csv_s.push_str(&format!(",{:.6}", col[j].arg().to_degrees()));
            }
            csv_s.push('\n');
        }
    } else {
        csv_s.push_str("t_s");
        for (name, _) in &cols {
            csv_s.push_str(&format!(",{name}"));
        }
        csv_s.push('\n');
        let n = t_axis.len();
        if n <= max_rows {
            for j in 0..n {
                csv_s.push_str(&format!("{:.12e}", t_axis[j]));
                for (_, col) in &cols {
                    csv_s.push_str(&format!(",{:.9e}", col[j].0));
                }
                csv_s.push('\n');
            }
        } else {
            let nb = (max_rows / 2).max(1);
            for b in 0..nb {
                let a_idx = b * n / nb;
                let b_idx = (b + 1) * n / nb;
                if b_idx <= a_idx {
                    continue;
                }
                csv_s.push_str(&format!("{:.12e}", t_axis[a_idx]));
                for (_, col) in &cols {
                    let mn = col[a_idx..b_idx].iter().map(|c| c.0).fold(f64::INFINITY, f64::min);
                    csv_s.push_str(&format!(",{mn:.9e}"));
                }
                csv_s.push('\n');
                csv_s.push_str(&format!("{:.12e}", t_axis[b_idx - 1]));
                for (_, col) in &cols {
                    let mx = col[a_idx..b_idx].iter().map(|c| c.0).fold(f64::NEG_INFINITY, f64::max);
                    csv_s.push_str(&format!(",{mx:.9e}"));
                }
                csv_s.push('\n');
            }
            values.insert("csv_decimated".into(), json!(true));
        }
        let note = format!(
            "t_s and every node voltage v(node) and part current i(part) (A, into the part's first terminal){}",
            if n > max_rows { "; decimated: each bucket of time points gives two rows, every column's minimum then its maximum" } else { "" }
        );
        values.insert("csv_note".into(), json!(note));
    }
    let _ = std::fs::write(out("waveforms.csv"), csv_s);

    // Deterministic PNG plot
    let mut wanted: Vec<String> = inp
        .get("plot")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect())
        .unwrap_or_default();
    if wanted.is_empty() {
        for m in &measures {
            if let Some(q) = m.get("of").and_then(Value::as_str) {
                if !wanted.iter().any(|x| x == q) {
                    wanted.push(q.to_string());
                }
            }
            if wanted.len() >= 6 {
                break;
            }
        }
    }
    let mut series = Vec::new();
    if typ == "op" {
        let mut xs = Vec::new();
        let mut ys = Vec::new();
        for (i, (_, col)) in cols.iter().enumerate() {
            xs.push(i as f64);
            ys.push(col[0].0);
        }
        series.push(LineSeries { xs, ys, color: PALETTE[0], dashed: false });
    } else if typ == "ac" {
        let log_x: Vec<f64> = t_axis.iter().map(|f| f.log10()).collect();
        let plot_qs: Vec<String> = if wanted.is_empty() { cols.iter().take(4).map(|(n, _)| n.clone()).collect() } else { wanted };
        for (idx, q) in plot_qs.iter().enumerate() {
            let (y, _) = get_vec(&raw, &deck, q, "plot");
            let ys: Vec<f64> = y.iter().map(|c| 20.0 * c.abs().max(1e-300).log10()).collect();
            series.push(LineSeries { xs: log_x.clone(), ys, color: PALETTE[idx % PALETTE.len()], dashed: false });
        }
    } else {
        let plot_qs: Vec<String> = if wanted.is_empty() { cols.iter().take(4).map(|(n, _)| n.clone()).collect() } else { wanted };
        let stride = (t_axis.len() / 2000).max(1);
        let xs: Vec<f64> = t_axis.iter().step_by(stride).copied().collect();
        for (idx, q) in plot_qs.iter().enumerate() {
            let (y, _) = get_vec(&raw, &deck, q, "plot");
            let ys: Vec<f64> = y.iter().step_by(stride).map(|c| c.0).collect();
            series.push(LineSeries { xs: xs.clone(), ys, color: PALETTE[idx % PALETTE.len()], dashed: false });
        }
    }
    write_line_plot(&out("plot.png"), 880, 550, &series, false);

    let _ = std::fs::remove_file("sim.raw");
    done(clean_json(Value::Object(values)));
}
