#![forbid(unsafe_code)]
//! bench-truss2d: a plane pin-jointed truss by the direct stiffness method.
//!
//! Every member carries axial force only (pinned ends, loads at the joints). A member of
//! stiffness EA/L at angle t adds (EA/L)·[c², cs; cs, s²] blocks to the global stiffness
//! (c = cos t, s = sin t); the restrained directions are struck out, the rest is solved by
//! Cholesky, and member forces come back from the joint displacements:
//! N = (EA/L)·((u_b − u_a)·(c, s)), tension positive. Reactions are K·u − f on the restrained
//! directions. Small displacements, linear elastic. Compression members are checked against
//! yield only; the smallest second moment of area that keeps each one from Euler buckling
//! (pinned ends, I = |N|·L² / (π²·E)) is reported so the caller can check the section.
//!
//! Inside the program: N, mm, MPa. Inputs and readings: m, mm², GPa, kN, MPa, mm.

use bench_protocol::{Request, done, fail, out};
use bench_scene::{Legend, Lines, Mesh, Scene, band_color, cylinder, sphere};
use serde_json::{Map, Value, json};
use std::f64::consts::PI;
use std::fmt::Write as _;

const MAX_NODES: usize = 400;
const MAX_MEMBERS: usize = 1500;
/// A reduced pivot below this fraction of its own diagonal: the joint moves without straining
/// any member (a mechanism), or the structure is too close to one to trust the numbers.
const PIVOT_TOL: f64 = 1e-10;

const NODES_HINT: &str = "nodes='[[0,0],[4,0],[2,3]]' : one [x, y] pair in metres per joint";
const MEMBERS_HINT: &str = "members='[[0,1],[1,2,800],{\"a\":0,\"b\":2,\"A_mm2\":800,\"E_GPa\":70}]' : node numbers start at 0; area and modulus default to A_mm2 and E_GPa";
const SUPPORTS_HINT: &str = "supports='[{\"node\":0,\"fix\":\"xy\"},{\"node\":1,\"fix\":\"y\"}]' : fix is \"xy\" (pin), \"x\" or \"y\" (roller)";
const LOADS_HINT: &str = "loads='[{\"node\":2,\"fx_kN\":0,\"fy_kN\":-10}]' : y is up, so a weight is a negative fy_kN";

struct Node {
    x: f64,
    y: f64,
    name: String,
}

struct Member {
    a: usize,
    b: usize,
    /// MPa
    e: f64,
    /// mm²
    area: f64,
    /// mm
    len: f64,
    c: f64,
    s: f64,
    name: String,
}

/// A number for the result: null when it is not finite, and never a negative zero.
fn num(x: f64) -> Value {
    if !x.is_finite() {
        Value::Null
    } else if x == 0.0 {
        json!(0.0)
    } else {
        json!(x)
    }
}

fn finite(v: Option<&Value>) -> Option<f64> {
    v.and_then(Value::as_f64).filter(|x| x.is_finite())
}

/// A whole number from 0 to n − 1.
fn index(v: Option<&Value>, n: usize) -> Option<usize> {
    let f = finite(v)?;
    (f.fract() == 0.0 && f >= 0.0 && f < n as f64).then_some(f as usize)
}

fn list<'a>(req: &'a Request, key: &str, hint: &str) -> &'a Vec<Value> {
    match req.inputs.get(key).and_then(Value::as_array) {
        Some(a) => a,
        None => fail(&format!("input '{key}' must be a list"), Some(hint)),
    }
}

fn positive(req: &Request, key: &str, default: f64) -> f64 {
    let v = req.f64(key).unwrap_or(default);
    if !(v.is_finite() && v > 0.0) {
        fail(&format!("input '{key}' must be a positive number, got {v}"), Some(&format!("{key}={default}")));
    }
    v
}

fn check_keys(o: &Map<String, Value>, allowed: &[&str], what: &str, hint: &str) {
    if let Some(k) = o.keys().find(|k| !allowed.contains(&k.as_str())) {
        fail(&format!("{what}: unknown field '{k}'; allowed: {}", allowed.join(", ")), Some(hint));
    }
}

/// An optional number inside a member, from `lo` to `hi` (absent or null: the default).
fn member_value(v: Option<&Value>, default: f64, what: &str, lo: f64, hi: f64) -> f64 {
    match v {
        None | Some(Value::Null) => default,
        Some(x) => match finite(Some(x)).filter(|x| *x >= lo && *x <= hi) {
            Some(x) => x,
            None => fail(&format!("{what} must be a number from {lo} to {hi}, got {x}"), Some(MEMBERS_HINT)),
        },
    }
}

/// An optional load component (absent or null: zero), at most 1e9 kN either way.
fn load_value(v: Option<&Value>, what: &str) -> f64 {
    match v {
        None | Some(Value::Null) => 0.0,
        Some(x) => match finite(Some(x)).filter(|x| x.abs() <= 1e9) {
            Some(x) => x,
            None => fail(&format!("{what} must be a number in kN from -1e9 to 1e9, got {x}"), Some(LOADS_HINT)),
        },
    }
}

/// Solves K u = f for a symmetric positive definite K by Cholesky (K = L·Lᵀ). `Err(j)` is the
/// first equation whose pivot vanished: the structure can move there without straining a member.
fn cholesky_solve(k: &[Vec<f64>], f: &[f64]) -> Result<Vec<f64>, usize> {
    let n = f.len();
    let max_diag = (0..n).map(|i| k[i][i]).fold(0.0_f64, f64::max);
    let mut l = vec![vec![0.0_f64; n]; n];
    for j in 0..n {
        let mut d = k[j][j];
        for p in 0..j {
            d -= l[j][p] * l[j][p];
        }
        if !(k[j][j] > 1e-12 * max_diag) || !(d > PIVOT_TOL * k[j][j]) {
            return Err(j);
        }
        let ljj = d.sqrt();
        l[j][j] = ljj;
        for i in (j + 1)..n {
            let mut s = k[i][j];
            for p in 0..j {
                s -= l[i][p] * l[j][p];
            }
            l[i][j] = s / ljj;
        }
    }
    let mut y = vec![0.0_f64; n];
    for i in 0..n {
        let mut s = f[i];
        for p in 0..i {
            s -= l[i][p] * y[p];
        }
        y[i] = s / l[i][i];
    }
    let mut u = vec![0.0_f64; n];
    for i in (0..n).rev() {
        let mut s = y[i];
        for p in (i + 1)..n {
            s -= l[p][i] * u[p];
        }
        u[i] = s / l[i][i];
    }
    Ok(u)
}

fn csv_name(s: &str) -> String {
    s.replace([',', '\n', '\r', '"'], " ")
}

fn main() {
    let req = Request::read();
    let e_default = positive(&req, "E_GPa", 200.0);
    let a_default = positive(&req, "A_mm2", 1000.0);
    let yield_mpa = positive(&req, "yield_MPa", 250.0);
    let factor = req.f64("load_factor").unwrap_or(1.0);
    if !factor.is_finite() {
        fail("input 'load_factor' must be a finite number", Some("load_factor=1"));
    }

    // ---- joints ----
    let nodes_in = list(&req, "nodes", NODES_HINT);
    if nodes_in.len() < 2 || nodes_in.len() > MAX_NODES {
        fail(&format!("input 'nodes' must hold 2 to {MAX_NODES} joints, got {}", nodes_in.len()), Some(NODES_HINT));
    }
    let n = nodes_in.len();
    let mut nodes: Vec<Node> = Vec::with_capacity(n);
    for (i, v) in nodes_in.iter().enumerate() {
        let (x, y, name) = match v {
            Value::Array(p) if p.len() == 2 => (finite(p.first()), finite(p.get(1)), None),
            Value::Object(o) => {
                check_keys(o, &["x_m", "y_m", "name"], &format!("node {i}"), NODES_HINT);
                (finite(o.get("x_m")), finite(o.get("y_m")), o.get("name").and_then(Value::as_str))
            }
            _ => (None, None, None),
        };
        let (Some(x), Some(y)) = (x, y) else {
            fail(&format!("node {i} must be [x, y] in metres (two finite numbers), got {v}"), Some(NODES_HINT));
        };
        if x.abs() > 1e5 || y.abs() > 1e5 {
            fail(&format!("node {i} is at ({x}, {y}) m; coordinates must lie within ±100000 m"), Some(NODES_HINT));
        }
        nodes.push(Node { x: x * 1000.0, y: y * 1000.0, name: name.map(String::from).unwrap_or_else(|| format!("N{i}")) });
    }
    let (mut xmin, mut xmax, mut ymin, mut ymax) = (f64::INFINITY, f64::NEG_INFINITY, f64::INFINITY, f64::NEG_INFINITY);
    for p in &nodes {
        xmin = xmin.min(p.x);
        xmax = xmax.max(p.x);
        ymin = ymin.min(p.y);
        ymax = ymax.max(p.y);
    }
    let span = (xmax - xmin).max(ymax - ymin);
    if !(span > 0.0) {
        fail("all joints are at the same point", Some(NODES_HINT));
    }
    for i in 0..n {
        for j in (i + 1)..n {
            if (nodes[i].x - nodes[j].x).hypot(nodes[i].y - nodes[j].y) <= 1e-9 * span {
                fail(&format!("nodes {i} and {j} are at the same point; a joint is listed once and members share it"), Some(NODES_HINT));
            }
        }
    }

    // ---- members ----
    let members_in = list(&req, "members", MEMBERS_HINT);
    if members_in.is_empty() || members_in.len() > MAX_MEMBERS {
        fail(&format!("input 'members' must hold 1 to {MAX_MEMBERS} members, got {}", members_in.len()), Some(MEMBERS_HINT));
    }
    let mut members: Vec<Member> = Vec::with_capacity(members_in.len());
    let mut touched = vec![false; n];
    for (k, v) in members_in.iter().enumerate() {
        let (a, b, area, e, name) = match v {
            Value::Array(p) if (2..=4).contains(&p.len()) => (p.first(), p.get(1), p.get(2), p.get(3), None),
            Value::Object(o) => {
                check_keys(o, &["a", "b", "A_mm2", "E_GPa", "name"], &format!("member {k}"), MEMBERS_HINT);
                (o.get("a"), o.get("b"), o.get("A_mm2"), o.get("E_GPa"), o.get("name").and_then(Value::as_str))
            }
            _ => fail(&format!("member {k} must be [a, b], [a, b, A_mm2], [a, b, A_mm2, E_GPa] or an object, got {v}"), Some(MEMBERS_HINT)),
        };
        let (Some(a), Some(b)) = (index(a, n), index(b, n)) else {
            fail(&format!("member {k}: its two ends must be node numbers from 0 to {} (whole numbers), got {v}", n - 1), Some(MEMBERS_HINT));
        };
        if a == b {
            fail(&format!("member {k} joins node {a} to itself"), Some(MEMBERS_HINT));
        }
        let area = member_value(area, a_default, &format!("member {k}: A_mm2"), 1e-6, 1e6);
        let e = member_value(e, e_default, &format!("member {k}: E_GPa"), 1e-6, 2000.0) * 1000.0;
        let (dx, dy) = (nodes[b].x - nodes[a].x, nodes[b].y - nodes[a].y);
        let len = dx.hypot(dy);
        if !(len > 0.0) {
            fail(&format!("member {k} has zero length"), Some(MEMBERS_HINT));
        }
        touched[a] = true;
        touched[b] = true;
        members.push(Member { a, b, e, area, len, c: dx / len, s: dy / len, name: name.map(String::from).unwrap_or_else(|| format!("M{k} ({a}-{b})")) });
    }
    if let Some(i) = touched.iter().position(|t| !t) {
        fail(&format!("node {i} has no member; every joint must be an end of at least one member"), Some("remove the node or add a member to it"));
    }
    let m = members.len();

    // ---- supports ----
    let supports_in = list(&req, "supports", SUPPORTS_HINT);
    let mut fixed = vec![false; 2 * n];
    for (k, v) in supports_in.iter().enumerate() {
        let (node, fix) = match v {
            Value::Array(p) if p.len() == 2 => (p.first(), p.get(1)),
            Value::Object(o) => {
                check_keys(o, &["node", "fix"], &format!("support {k}"), SUPPORTS_HINT);
                (o.get("node"), o.get("fix"))
            }
            _ => (None, None),
        };
        let Some(i) = index(node, n) else {
            fail(&format!("support {k}: 'node' must be a node number from 0 to {}, got {v}", n - 1), Some(SUPPORTS_HINT));
        };
        let (fx, fy) = match fix.and_then(Value::as_str) {
            Some("xy" | "pin") => (true, true),
            Some("x") => (true, false),
            Some("y" | "roller") => (false, true),
            _ => fail(&format!("support {k}: 'fix' must be \"xy\", \"x\" or \"y\", got {v}"), Some(SUPPORTS_HINT)),
        };
        fixed[2 * i] |= fx;
        fixed[2 * i + 1] |= fy;
    }
    let r = fixed.iter().filter(|f| **f).count();
    if r < 3 {
        fail(&format!("the truss is held in {r} direction(s); a plane structure needs at least 3 (for example a pin and a roller)"), Some(SUPPORTS_HINT));
    }
    if m + r < 2 * n {
        fail(
            &format!("the truss is a mechanism: {m} members + {r} restrained directions = {} is less than 2 x {n} joints = {}", m + r, 2 * n),
            Some("add members (triangulate every panel) or supports until members + restrained directions >= 2 x joints"),
        );
    }

    // ---- loads ----
    let loads_in = list(&req, "loads", LOADS_HINT);
    if loads_in.is_empty() {
        fail("input 'loads' is empty; a truss without a load has nothing to report", Some(LOADS_HINT));
    }
    let mut f = vec![0.0_f64; 2 * n];
    for (k, v) in loads_in.iter().enumerate() {
        let (node, fx, fy) = match v {
            Value::Array(p) if p.len() == 3 => (p.first(), load_value(p.get(1), &format!("load {k}: fx")), load_value(p.get(2), &format!("load {k}: fy"))),
            Value::Object(o) => {
                check_keys(o, &["node", "fx_kN", "fy_kN"], &format!("load {k}"), LOADS_HINT);
                (o.get("node"), load_value(o.get("fx_kN"), &format!("load {k}: fx_kN")), load_value(o.get("fy_kN"), &format!("load {k}: fy_kN")))
            }
            _ => fail(&format!("load {k} must be [node, fx_kN, fy_kN] or an object, got {v}"), Some(LOADS_HINT)),
        };
        let Some(i) = index(node, n) else {
            fail(&format!("load {k}: 'node' must be a node number from 0 to {}, got {v}", n - 1), Some(LOADS_HINT));
        };
        f[2 * i] += fx * 1000.0 * factor;
        f[2 * i + 1] += fy * 1000.0 * factor;
    }

    // ---- assemble and solve ----
    let ndof = 2 * n;
    let mut k = vec![vec![0.0_f64; ndof]; ndof];
    for mb in &members {
        let ke = mb.e * mb.area / mb.len;
        let dofs = [2 * mb.a, 2 * mb.a + 1, 2 * mb.b, 2 * mb.b + 1];
        let t = [-mb.c, -mb.s, mb.c, mb.s];
        for p in 0..4 {
            for q in 0..4 {
                k[dofs[p]][dofs[q]] += ke * t[p] * t[q];
            }
        }
    }
    let free: Vec<usize> = (0..ndof).filter(|d| !fixed[*d]).collect();
    let kff: Vec<Vec<f64>> = free.iter().map(|&p| free.iter().map(|&q| k[p][q]).collect()).collect();
    let ff: Vec<f64> = free.iter().map(|&p| f[p]).collect();
    let uf = match cholesky_solve(&kff, &ff) {
        Ok(u) => u,
        Err(j) => {
            let d = free.get(j).copied().unwrap_or(0);
            fail(
                &format!("the truss is a mechanism (or too close to one to solve): node {} can move in {} without straining any member", d / 2, if d % 2 == 0 { "x" } else { "y" }),
                Some("add a member or a support that holds that joint; a joint between two members in one line needs a third member or a support across the line"),
            );
        }
    };
    let fmax = ff.iter().fold(0.0_f64, |a, b| a.max(b.abs()));
    for (p, row) in kff.iter().enumerate() {
        let res = row.iter().zip(&uf).map(|(a, b)| a * b).sum::<f64>() - ff[p];
        if !res.is_finite() || res.abs() > 1e-8 * fmax.max(f64::MIN_POSITIVE) {
            fail("the stiffness equations did not solve to 1e-8 of the largest load: the truss is too ill-conditioned", Some("check for members that are almost in one line at a joint, or stiffnesses that differ by many orders of magnitude"));
        }
    }
    let mut u = vec![0.0_f64; ndof];
    for (p, &d) in free.iter().enumerate() {
        u[d] = uf[p];
    }

    // ---- recover ----
    // Member force from the stretch along the member; joint forces from the member forces
    // (not from K·u), so the joint residual checks the recovery against the solve.
    let mut force = vec![0.0_f64; m];
    let mut joint = f.clone();
    let mut energy = 0.0;
    for (i, mb) in members.iter().enumerate() {
        let stretch = (u[2 * mb.b] - u[2 * mb.a]) * mb.c + (u[2 * mb.b + 1] - u[2 * mb.a + 1]) * mb.s;
        let nf = mb.e * mb.area / mb.len * stretch;
        force[i] = nf;
        energy += 0.5 * nf * stretch;
        joint[2 * mb.a] += nf * mb.c;
        joint[2 * mb.a + 1] += nf * mb.s;
        joint[2 * mb.b] -= nf * mb.c;
        joint[2 * mb.b + 1] -= nf * mb.s;
    }
    // On a restrained direction the reaction closes the joint; on a free one the sum is the residual.
    let mut reaction = vec![0.0_f64; ndof];
    let mut joint_residual = 0.0_f64;
    for d in 0..ndof {
        if fixed[d] {
            reaction[d] = -joint[d];
        } else {
            joint_residual = joint_residual.max(joint[d].abs());
        }
    }
    let (mut rsx, mut rsy, mut lsx, mut lsy, mut moment) = (0.0, 0.0, 0.0, 0.0, 0.0);
    for i in 0..n {
        rsx += reaction[2 * i];
        rsy += reaction[2 * i + 1];
        lsx += f[2 * i];
        lsy += f[2 * i + 1];
        // N·mm about the origin, loads and reactions together.
        moment += nodes[i].x * (f[2 * i + 1] + reaction[2 * i + 1]) - nodes[i].y * (f[2 * i] + reaction[2 * i]);
    }
    let work: f64 = 0.5 * (0..ndof).map(|d| f[d] * u[d]).sum::<f64>();

    let mut rows = Vec::with_capacity(m);
    let mut util = vec![0.0_f64; m];
    let (mut worst, mut worst_i) = (0.0_f64, 0usize);
    let (mut max_t, mut max_c, mut max_stress) = (0.0_f64, 0.0_f64, 0.0_f64);
    let mut warnings: Vec<String> = vec![];
    let mut any_compression = false;
    let mut members_csv = String::from("member,name,node_a,node_b,length_m,area_mm2,E_GPa,force_kN,stress_MPa,utilisation,elongation_mm,euler_I_min_mm4\n");
    for (i, mb) in members.iter().enumerate() {
        let nf = force[i];
        let stress = nf / mb.area;
        let ut = stress.abs() / yield_mpa;
        util[i] = ut;
        if ut > worst {
            worst = ut;
            worst_i = i;
        }
        max_t = max_t.max(nf);
        max_c = max_c.max(-nf);
        max_stress = max_stress.max(stress.abs());
        // Below 1e-9 of the largest load a force is roundoff, not a load path.
        let tiny = 1e-9 * f.iter().fold(0.0_f64, |a, b| a.max(b.abs()));
        let state = if nf > tiny {
            "tension"
        } else if nf < -tiny {
            "compression"
        } else {
            "zero"
        };
        let euler = if state == "compression" {
            any_compression = true;
            Some(-nf * mb.len * mb.len / (PI * PI * mb.e))
        } else {
            None
        };
        if ut > 1.0 {
            warnings.push(format!("{}: {:.1} MPa in {state} is {:.2} x the yield stress {yield_mpa} MPa", mb.name, stress.abs(), ut));
        }
        let elong = nf * mb.len / (mb.e * mb.area);
        rows.push(json!({
            "name": mb.name, "a": mb.a, "b": mb.b,
            "length_m": num(mb.len / 1000.0), "area_mm2": num(mb.area), "E_GPa": num(mb.e / 1000.0),
            "force_kN": num(nf / 1000.0), "stress_MPa": num(stress), "utilisation": num(ut),
            "elongation_mm": num(elong), "state": state, "ok": ut <= 1.0,
            "euler_I_min_mm4": euler.map(num).unwrap_or(Value::Null),
        }));
        let _ = writeln!(
            members_csv,
            "{i},{},{},{},{},{},{},{},{},{},{},{}",
            csv_name(&mb.name), mb.a, mb.b, mb.len / 1000.0, mb.area, mb.e / 1000.0, nf / 1000.0, stress, ut, elong,
            euler.map(|x| x.to_string()).unwrap_or_default()
        );
    }

    let mut node_rows = Vec::with_capacity(n);
    let (mut umax, mut umax_i) = (0.0_f64, 0usize);
    let mut nodes_csv = String::from("node,name,x_m,y_m,ux_mm,uy_mm,load_x_kN,load_y_kN,reaction_x_kN,reaction_y_kN\n");
    for (i, p) in nodes.iter().enumerate() {
        let (ux, uy) = (u[2 * i], u[2 * i + 1]);
        let d = ux.hypot(uy);
        if d > umax {
            umax = d;
            umax_i = i;
        }
        let rx = fixed[2 * i].then_some(reaction[2 * i] / 1000.0);
        let ry = fixed[2 * i + 1].then_some(reaction[2 * i + 1] / 1000.0);
        node_rows.push(json!({
            "name": p.name, "x_m": num(p.x / 1000.0), "y_m": num(p.y / 1000.0),
            "ux_mm": num(ux), "uy_mm": num(uy), "displacement_mm": num(d),
            "load_x_kN": num(f[2 * i] / 1000.0), "load_y_kN": num(f[2 * i + 1] / 1000.0),
            "rx_kN": rx.map(num).unwrap_or(Value::Null), "ry_kN": ry.map(num).unwrap_or(Value::Null),
        }));
        let _ = writeln!(
            nodes_csv,
            "{i},{},{},{},{},{},{},{},{},{}",
            csv_name(&p.name), p.x / 1000.0, p.y / 1000.0, ux, uy, f[2 * i] / 1000.0, f[2 * i + 1] / 1000.0,
            rx.map(|x| x.to_string()).unwrap_or_default(), ry.map(|x| x.to_string()).unwrap_or_default()
        );
    }
    let all_finite = force.iter().chain(u.iter()).chain(reaction.iter()).all(|x| x.is_finite());
    if !all_finite {
        fail("the solution is not finite: stiffnesses or loads are out of range", Some("use metres, mm², GPa and kN; check for a value that is many orders of magnitude off"));
    }
    let _ = std::fs::write(out("members.csv"), members_csv);
    let _ = std::fs::write(out("nodes.csv"), nodes_csv);
    write_scene(&nodes, &members, &util, &u, &fixed, span, worst, umax);

    let mut notes = vec!["Pinned joints, loads at joints, small displacements, linear elastic: members carry axial force only.".to_string()];
    if any_compression {
        notes.push("Compression members are checked against yield only, not buckling: compare each member's second moment of area with euler_I_min_mm4 (pinned ends, no safety factor).".into());
    }
    let worst_name = members.get(worst_i).map(|mb| mb.name.clone()).unwrap_or_default();
    done(json!({
        "n_nodes": n, "n_members": m, "n_restrained": r,
        "static_indeterminacy": (m + r) as i64 - (2 * n) as i64,
        "all_ok": warnings.is_empty(),
        "warnings": warnings,
        "notes": notes,
        "worst_utilisation": num(worst),
        "worst_member": worst_i,
        "worst_member_name": worst_name,
        "max_tension_kN": num(max_t / 1000.0),
        "max_compression_kN": num(max_c / 1000.0),
        "max_abs_stress_MPa": num(max_stress),
        "max_displacement_mm": num(umax),
        "max_displacement_node": umax_i,
        "load_sum_x_kN": num(lsx / 1000.0),
        "load_sum_y_kN": num(lsy / 1000.0),
        "reaction_sum_x_kN": num(rsx / 1000.0),
        "reaction_sum_y_kN": num(rsy / 1000.0),
        "joint_residual_kN": num(joint_residual / 1000.0),
        "moment_residual_kN_m": num(moment / 1e6),
        "strain_energy_J": num(energy / 1000.0),
        "external_work_J": num(work / 1000.0),
        "members": rows,
        "nodes": node_rows,
    }));
}

/// The truss in metres: members coloured by utilisation, joints (dark where supported), and the
/// deformed shape as lines, displacements magnified so the largest shows as 5 % of the span.
fn write_scene(nodes: &[Node], members: &[Member], util: &[f64], u: &[f64], fixed: &[bool], span_mm: f64, worst: f64, umax: f64) {
    let at = |i: usize, scale: f64| -> [f32; 3] { [((nodes[i].x + scale * u[2 * i]) / 1000.0) as f32, ((nodes[i].y + scale * u[2 * i + 1]) / 1000.0) as f32, 0.0] };
    let radius = (0.012 * span_mm / 1000.0) as f32;
    let top = if worst > 0.0 { worst } else { 1.0 };
    let mut bars = Mesh::new("members by utilisation");
    for (i, mb) in members.iter().enumerate() {
        cylinder(&mut bars, at(mb.a, 0.0), at(mb.b, 0.0), radius, band_color(util[i] / top, 8), 12);
    }
    let mut joints = Mesh::new("joints (dark: supported)");
    for i in 0..nodes.len() {
        let color = if fixed[2 * i] || fixed[2 * i + 1] { [45, 45, 45] } else { [205, 205, 205] };
        sphere(&mut joints, at(i, 0.0), 1.8 * radius, color, 8, 12);
    }
    let mut scene = Scene::new("truss2d", "m");
    scene.meshes.push(bars);
    scene.meshes.push(joints);
    if umax > 0.0 && umax.is_finite() {
        let scale = 0.05 * span_mm / umax;
        let mut lines = Lines { name: format!("deformed shape, displacements x{scale:.0}"), positions: vec![], color: [215, 60, 60] };
        for mb in members {
            lines.positions.push(at(mb.a, scale));
            lines.positions.push(at(mb.b, scale));
        }
        scene.lines.push(lines);
    }
    scene.legend = Some(Legend { title: "Utilisation |stress| / yield".into(), unit: "1".into(), min: 0.0, max: top, bands: 8 });
    if let Ok(glb) = scene.to_glb() {
        let _ = std::fs::write(out("scene.glb"), glb);
    }
}
