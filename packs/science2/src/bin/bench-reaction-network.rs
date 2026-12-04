#![forbid(unsafe_code)]
//! bench-reaction-network: mass-action kinetics of a reaction network written as text.
//!
//! Text: reactions and their rate constants, separated by `;` or new lines.
//!   `A + B -> C; k = 0.5`            one way, rate = k [A][B]
//!   `N2O4 <=> 2 NO2; kf = 1; kr = 2` both ways, forward k [N2O4], reverse k [NO2]^2
//!   `0 -> A; k = 1e-3`, `A -> 0; k = 2` a source and a sink
//! The rate of a reaction is k times the product of the reactant concentrations, each raised to
//! its coefficient (so `2A -> B` runs at k [A]^2 per reaction and removes A twice as fast).
//!
//! Method: 3-stage Radau IIA (order 5, L-stable, stiffly accurate) with an exact Jacobian and a
//! simplified Newton iteration; the step is controlled by step doubling (one step of h against
//! two of h/2, the difference over 2^5 - 1 is the error of the finer result, which is kept).
//! Events (half-life crossings, maxima) are bracketed between accepted steps and refined by
//! integrating again from the bracket start, so they are as accurate as the integration itself.
//! Conserved totals are the left null space of the stoichiometric matrix, computed, not asked for.

use bench_protocol::{Request, done, fail, out};
use bench_science::finite_json;
use serde_json::{Map, Value, json};
use std::fmt::Write as _;

const MAX_SPECIES: usize = 40;
const MAX_REACTIONS: usize = 200;
const MAX_COEF: u32 = 6;
const MAX_STEPS: u64 = 400_000;
const MAX_NEWTON: usize = 15;

struct Rxn {
    lhs: Vec<(usize, u32)>,
    net: Vec<(usize, f64)>,
    k: f64,
    label: String,
}

struct Net {
    species: Vec<String>,
    rxns: Vec<Rxn>,
}

impl Net {
    fn n(&self) -> usize {
        self.species.len()
    }
    fn rate(&self, r: &Rxn, y: &[f64]) -> f64 {
        let mut v = r.k;
        for &(i, nu) in &r.lhs {
            v *= y[i].powi(nu as i32);
        }
        v
    }
    fn f(&self, y: &[f64]) -> Vec<f64> {
        let mut d = vec![0.0; self.n()];
        for r in &self.rxns {
            let v = self.rate(r, y);
            for &(i, s) in &r.net {
                d[i] += s * v;
            }
        }
        d
    }
    /// Sum of the magnitudes of every flux touching a species: the scale its net rate is judged against.
    fn gross(&self, y: &[f64]) -> Vec<f64> {
        let mut d = vec![0.0; self.n()];
        for r in &self.rxns {
            let v = self.rate(r, y).abs();
            for &(i, s) in &r.net {
                d[i] += s.abs() * v;
            }
        }
        d
    }
    /// Exact Jacobian, row-major n x n.
    fn jac(&self, y: &[f64]) -> Vec<f64> {
        let n = self.n();
        let mut j = vec![0.0; n * n];
        for r in &self.rxns {
            for (a, &(l, nu)) in r.lhs.iter().enumerate() {
                let mut d = r.k * nu as f64 * y[l].powi(nu as i32 - 1);
                for (b, &(m, mu)) in r.lhs.iter().enumerate() {
                    if a != b {
                        d *= y[m].powi(mu as i32);
                    }
                }
                for &(i, s) in &r.net {
                    j[i * n + l] += s * d;
                }
            }
        }
        j
    }
}

// ---------------------------------------------------------------- text -> network

type ParseErr = (String, String);

fn side(text: &str, species: &mut Vec<String>, whole: &str) -> Result<Vec<(usize, u32)>, ParseErr> {
    let t = text.trim();
    if t.is_empty() || t == "0" || t == "∅" {
        return Ok(vec![]);
    }
    let mut terms: Vec<(usize, u32)> = vec![];
    for term in t.split('+') {
        let term = term.trim();
        let digits: String = term.chars().take_while(|c| c.is_ascii_digit()).collect();
        let name = term[digits.len()..].trim_start().trim_start_matches('*').trim();
        let coef: u32 = if digits.is_empty() { 1 } else { digits.parse().unwrap_or(0) };
        if coef == 0 || coef > MAX_COEF {
            return Err((format!("coefficient '{digits}' in '{whole}' must be a whole number from 1 to {MAX_COEF}"), "write e.g. '2 A -> B'; mass-action orders above 6 are not supported".into()));
        }
        let starts_ok = name.chars().next().is_some_and(|c| c.is_ascii_alphabetic());
        if !starts_ok || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
            return Err((
                format!("'{term}' in '{whole}' is not a species"),
                "a species is a letter followed by letters, digits or '_' (A, B2, H2O, E_S), with an optional whole coefficient in front (2 A); separate species with ' + '".into(),
            ));
        }
        let idx = match species.iter().position(|s| s == name) {
            Some(i) => i,
            None => {
                if species.len() >= MAX_SPECIES {
                    return Err((format!("more than {MAX_SPECIES} species"), format!("keep the network to {MAX_SPECIES} species or fewer")));
                }
                species.push(name.to_string());
                species.len() - 1
            }
        };
        match terms.iter_mut().find(|(i, _)| *i == idx) {
            Some(tm) => tm.1 += coef,
            None => terms.push((idx, coef)),
        }
    }
    if terms.iter().map(|t| t.1).sum::<u32>() > MAX_COEF {
        return Err((format!("one side of '{whole}' has an overall order above {MAX_COEF}"), "split it into elementary steps".into()));
    }
    Ok(terms)
}

struct Pending {
    lhs: Vec<(usize, u32)>,
    rhs: Vec<(usize, u32)>,
    rev: bool,
    kf: Option<f64>,
    kr: Option<f64>,
    text: String,
}

fn parse_network(text: &str) -> Result<Net, ParseErr> {
    const SYNTAX: &str = "write reactions as 'A + B -> C; k = 0.5' or 'A <=> B; kf = 2; kr = 0.5', separated by ';' or new lines";
    let mut species: Vec<String> = vec![];
    let mut pend: Vec<Pending> = vec![];
    for line in text.lines() {
        let line = line.split('#').next().unwrap_or("");
        for seg in line.split(';') {
            let seg = seg.trim();
            if seg.is_empty() {
                continue;
            }
            let arrow = ["<=>", "<->", "⇌", "->", "=>", "→"].iter().find(|a| seg.contains(**a));
            if let Some(arrow) = arrow {
                let rev = matches!(*arrow, "<=>" | "<->" | "⇌");
                let (l, r) = seg.split_once(arrow).unwrap_or((seg, ""));
                if ["<", ">", "="].iter().any(|c| l.contains(c) || r.contains(c)) {
                    return Err((format!("'{seg}' has more than one arrow"), SYNTAX.into()));
                }
                let lhs = side(l, &mut species, seg)?;
                let rhs = side(r, &mut species, seg)?;
                let mut net_zero = true;
                for i in 0..species.len() {
                    let a = lhs.iter().find(|t| t.0 == i).map_or(0, |t| t.1);
                    let b = rhs.iter().find(|t| t.0 == i).map_or(0, |t| t.1);
                    net_zero &= a == b;
                }
                if net_zero {
                    return Err((format!("reaction '{seg}' changes nothing"), "the two sides must differ".into()));
                }
                pend.push(Pending { lhs, rhs, rev, kf: None, kr: None, text: seg.to_string() });
            } else if let Some((name, val)) = seg.split_once('=') {
                let Some(last) = pend.last_mut() else {
                    return Err((format!("rate constant '{seg}' comes before any reaction"), SYNTAX.into()));
                };
                let v: f64 = val.trim().parse().map_err(|_| (format!("rate constant '{seg}' is not a number"), "write e.g. 'k = 0.5' or 'k = 1e6'".to_string()))?;
                if !v.is_finite() || v < 0.0 {
                    return Err((format!("rate constant '{seg}' must be a finite number, zero or more"), "use a positive value; units are (mol/L)^(1-order)/s".into()));
                }
                let key = name.trim().to_ascii_lowercase();
                let slot = match (key.as_str(), last.rev) {
                    ("k", false) | ("kf", _) | ("k_f", _) => &mut last.kf,
                    ("kr", true) | ("k_r", true) | ("kb", true) => &mut last.kr,
                    ("k", true) => return Err((format!("'{}' runs both ways and needs kf and kr, not k", last.text), "write 'A <=> B; kf = 2; kr = 0.5'".into())),
                    ("kr", false) | ("k_r", false) | ("kb", false) => return Err((format!("'{}' runs one way and has no reverse constant", last.text), "write it with '<=>' to make it reversible".into())),
                    _ => return Err((format!("unknown name '{}' in '{seg}'", name.trim()), "use k for a one-way reaction, kf and kr for a reversible one".into())),
                };
                if slot.is_some() {
                    return Err((format!("'{}' has the constant '{}' twice", last.text, name.trim()), "give each rate constant once".into()));
                }
                *slot = Some(v);
            } else {
                return Err((format!("cannot read '{seg}'"), SYNTAX.into()));
            }
        }
    }
    if pend.is_empty() {
        return Err(("the network has no reaction".into(), SYNTAX.into()));
    }
    let mut rxns = vec![];
    for p in &pend {
        let net_of = |from: &[(usize, u32)], to: &[(usize, u32)]| -> Vec<(usize, f64)> {
            let mut v: Vec<(usize, f64)> = vec![];
            for i in 0..species.len() {
                let a = from.iter().find(|t| t.0 == i).map_or(0.0, |t| t.1 as f64);
                let b = to.iter().find(|t| t.0 == i).map_or(0.0, |t| t.1 as f64);
                if a != b {
                    v.push((i, b - a));
                }
            }
            v
        };
        let Some(kf) = p.kf else {
            let want = if p.rev { "kf = ...; kr = ..." } else { "k = ..." };
            return Err((format!("reaction '{}' has no rate constant", p.text), format!("write '{}; {want}'", p.text)));
        };
        rxns.push(Rxn { lhs: p.lhs.clone(), net: net_of(&p.lhs, &p.rhs), k: kf, label: p.text.clone() });
        if p.rev {
            let Some(kr) = p.kr else {
                return Err((format!("reversible reaction '{}' has no kr", p.text), format!("write '{}; kf = {kf}; kr = ...'", p.text)));
            };
            rxns.push(Rxn { lhs: p.rhs.clone(), net: net_of(&p.rhs, &p.lhs), k: kr, label: format!("{} (reverse)", p.text) });
        }
    }
    if rxns.len() > MAX_REACTIONS {
        return Err((format!("more than {MAX_REACTIONS} elementary reactions"), format!("keep the network to {MAX_REACTIONS} one-way steps or fewer")));
    }
    Ok(Net { species, rxns })
}

/// "N2O4" -> [("N", 2), ("O", 4)]. Symbols are an upper-case letter and optional lower-case letters;
/// no brackets, no charges. The symbols are not checked against a periodic table.
fn formula(name: &str) -> Option<Vec<(String, f64)>> {
    let c: Vec<char> = name.chars().collect();
    let mut i = 0;
    let mut out: Vec<(String, f64)> = vec![];
    while i < c.len() {
        if !c[i].is_ascii_uppercase() {
            return None;
        }
        let mut sym = c[i].to_string();
        i += 1;
        while i < c.len() && c[i].is_ascii_lowercase() {
            sym.push(c[i]);
            i += 1;
        }
        let mut digits = String::new();
        while i < c.len() && c[i].is_ascii_digit() {
            digits.push(c[i]);
            i += 1;
        }
        let count: f64 = if digits.is_empty() { 1.0 } else { digits.parse().ok()? };
        match out.iter_mut().find(|(s, _)| *s == sym) {
            Some(e) => e.1 += count,
            None => out.push((sym, count)),
        }
    }
    if out.is_empty() { None } else { Some(out) }
}

// ---------------------------------------------------------------- linear algebra

struct Lu {
    n: usize,
    a: Vec<f64>,
    piv: Vec<usize>,
}

fn lu_factor(mut a: Vec<f64>, n: usize) -> Option<Lu> {
    let mut piv = vec![0usize; n];
    for c in 0..n {
        let mut p = c;
        let mut big = a[c * n + c].abs();
        for r in (c + 1)..n {
            let v = a[r * n + c].abs();
            if v > big {
                big = v;
                p = r;
            }
        }
        if !(big > 0.0) || !big.is_finite() {
            return None;
        }
        piv[c] = p;
        if p != c {
            for k in 0..n {
                a.swap(c * n + k, p * n + k);
            }
        }
        let d = a[c * n + c];
        for r in (c + 1)..n {
            let m = a[r * n + c] / d;
            a[r * n + c] = m;
            if m != 0.0 {
                for k in (c + 1)..n {
                    a[r * n + k] -= m * a[c * n + k];
                }
            }
        }
    }
    Some(Lu { n, a, piv })
}

impl Lu {
    fn solve(&self, b: &mut [f64]) {
        let n = self.n;
        for c in 0..n {
            b.swap(c, self.piv[c]);
            let bc = b[c];
            if bc != 0.0 {
                for r in (c + 1)..n {
                    b[r] -= self.a[r * n + c] * bc;
                }
            }
        }
        for r in (0..n).rev() {
            let mut s = b[r];
            for k in (r + 1)..n {
                s -= self.a[r * n + k] * b[k];
            }
            b[r] = s / self.a[r * n + r];
        }
    }
}

/// Conserved totals: integer vectors c with c . (net change of every reaction) = 0.
fn conservation_laws(net: &Net) -> Vec<Vec<f64>> {
    let n = net.n();
    let mut m: Vec<Vec<f64>> = net
        .rxns
        .iter()
        .map(|r| {
            let mut row = vec![0.0; n];
            for &(i, s) in &r.net {
                row[i] = s;
            }
            row
        })
        .collect();
    let nr = m.len();
    let mut pivots: Vec<usize> = vec![];
    let mut row = 0;
    for col in 0..n {
        if row >= nr {
            break;
        }
        let (mut p, mut big) = (row, m[row][col].abs());
        for r in (row + 1)..nr {
            if m[r][col].abs() > big {
                big = m[r][col].abs();
                p = r;
            }
        }
        if big < 1e-9 {
            continue;
        }
        m.swap(row, p);
        let d = m[row][col];
        for k in 0..n {
            m[row][k] /= d;
        }
        for r in 0..nr {
            if r != row && m[r][col] != 0.0 {
                let fac = m[r][col];
                for k in 0..n {
                    let v = m[row][k];
                    m[r][k] -= fac * v;
                }
            }
        }
        pivots.push(col);
        row += 1;
    }
    let mut laws = vec![];
    for free in (0..n).filter(|c| !pivots.contains(c)) {
        let mut c = vec![0.0; n];
        c[free] = 1.0;
        for (ri, &pc) in pivots.iter().enumerate() {
            c[pc] = -m[ri][free];
        }
        // The entries are ratios of small whole numbers: clear the denominators.
        if let Some(mult) = (1..=2520).find(|&q| c.iter().all(|v| ((v * q as f64).round() - v * q as f64).abs() < 1e-7)) {
            for v in c.iter_mut() {
                *v = (*v * mult as f64).round();
            }
        }
        if c.iter().find(|v| **v != 0.0).is_some_and(|v| *v < 0.0) {
            for v in c.iter_mut() {
                *v = -*v;
            }
        }
        laws.push(c);
    }
    laws
}

fn law_text(c: &[f64], species: &[String]) -> String {
    let mut s = String::new();
    for (i, &v) in c.iter().enumerate() {
        if v == 0.0 {
            continue;
        }
        let mag = v.abs();
        let coef = if (mag - 1.0).abs() < 1e-12 { String::new() } else if mag.fract() == 0.0 { format!("{mag:.0} ") } else { format!("{mag} ") };
        if s.is_empty() {
            let _ = write!(s, "{}{coef}[{}]", if v < 0.0 { "-" } else { "" }, species[i]);
        } else {
            let _ = write!(s, " {} {coef}[{}]", if v < 0.0 { "-" } else { "+" }, species[i]);
        }
    }
    s
}

// ---------------------------------------------------------------- integrator

/// Radau IIA, 3 stages: the collocation method on the Radau points (4 -+ sqrt 6)/10 and 1.
fn radau_a() -> [[f64; 3]; 3] {
    let s = 6f64.sqrt();
    [
        [(88.0 - 7.0 * s) / 360.0, (296.0 - 169.0 * s) / 1800.0, (-2.0 + 3.0 * s) / 225.0],
        [(296.0 + 169.0 * s) / 1800.0, (88.0 + 7.0 * s) / 360.0, (-2.0 - 3.0 * s) / 225.0],
        [(16.0 - s) / 36.0, (16.0 + s) / 36.0, 1.0 / 9.0],
    ]
}

struct Ctl {
    rtol: f64,
    atol: f64,
    h: f64,
    tscale: f64,
    steps: u64,
    rejected: u64,
    newton_fail: u64,
}

/// One Radau IIA step of size h by simplified Newton (Jacobian at the step start). None when the
/// iteration does not converge: the caller shortens the step.
fn radau_step(net: &Net, y: &[f64], h: f64, rtol: f64, atol: f64) -> Option<Vec<f64>> {
    let n = y.len();
    let a = radau_a();
    let jac = net.jac(y);
    let m = 3 * n;
    let mut mat = vec![0.0; m * m];
    for bi in 0..3 {
        for bj in 0..3 {
            let w = -h * a[bi][bj];
            for i in 0..n {
                for l in 0..n {
                    mat[(bi * n + i) * m + bj * n + l] = w * jac[i * n + l];
                }
            }
        }
    }
    for d in 0..m {
        mat[d * m + d] += 1.0;
    }
    let lu = lu_factor(mat, m)?;
    let mut z = vec![0.0; m];
    let mut ys = vec![0.0; n];
    let mut prev = f64::INFINITY;
    for it in 0..MAX_NEWTON {
        let mut fs: Vec<Vec<f64>> = Vec::with_capacity(3);
        for s in 0..3 {
            for i in 0..n {
                ys[i] = y[i] + z[s * n + i];
            }
            fs.push(net.f(&ys));
        }
        let mut rhs = vec![0.0; m];
        for bi in 0..3 {
            for i in 0..n {
                let mut acc = 0.0;
                for bj in 0..3 {
                    acc += a[bi][bj] * fs[bj][i];
                }
                rhs[bi * n + i] = h * acc - z[bi * n + i];
            }
        }
        lu.solve(&mut rhs);
        let mut norm: f64 = 0.0;
        for bi in 0..3 {
            for i in 0..n {
                let sc = atol + rtol * y[i].abs().max((y[i] + z[2 * n + i]).abs());
                norm = norm.max(rhs[bi * n + i].abs() / sc);
            }
        }
        if !norm.is_finite() {
            return None;
        }
        for k in 0..m {
            z[k] += rhs[k];
        }
        // Converged when the correction is far below the step tolerance; a correction that has
        // stopped shrinking below a tenth of the tolerance is the round-off floor.
        if norm < 0.03 || (it >= 2 && norm > 0.8 * prev && norm < 0.1) {
            let out: Vec<f64> = (0..n).map(|i| y[i] + z[2 * n + i]).collect();
            return out.iter().all(|v| v.is_finite()).then_some(out);
        }
        if it >= 2 && norm > 2.0 * prev {
            return None;
        }
        prev = norm;
    }
    None
}

/// One step of h against two of h/2: (the finer result, its error over the tolerance).
fn step_pair(net: &Net, y: &[f64], h: f64, rtol: f64, atol: f64) -> Option<(Vec<f64>, f64)> {
    let y1 = radau_step(net, y, h, rtol, atol)?;
    let ym = radau_step(net, y, 0.5 * h, rtol, atol)?;
    let y2 = radau_step(net, &ym, 0.5 * h, rtol, atol)?;
    let mut err: f64 = 0.0;
    for i in 0..y.len() {
        let sc = atol + rtol * y[i].abs().max(y2[i].abs());
        err = err.max((y2[i] - y1[i]).abs() / 31.0 / sc);
    }
    err.is_finite().then_some((y2, err))
}

/// Takes one accepted step of at most `hmax`. Returns (step taken, whether it reached hmax exactly).
fn one_step(net: &Net, y: &mut Vec<f64>, hmax: f64, ctl: &mut Ctl) -> Result<(f64, bool), String> {
    loop {
        if ctl.steps + ctl.rejected + ctl.newton_fail > MAX_STEPS {
            return Err(format!("more than {MAX_STEPS} steps"));
        }
        let landed = ctl.h >= 0.99 * hmax;
        let h = if landed { hmax } else { ctl.h };
        if !(h > 1e-13 * ctl.tscale) && !landed {
            return Err("the step size fell below 1e-13 of the run".into());
        }
        match step_pair(net, y, h, ctl.rtol, ctl.atol) {
            None => {
                ctl.newton_fail += 1;
                ctl.h = 0.25 * h;
                if ctl.h < 1e-13 * ctl.tscale {
                    return Err("the implicit step did not converge at any step size".into());
                }
            }
            Some((y2, err)) => {
                let fac = if err > 0.0 { (0.9 * err.powf(-1.0 / 6.0)).clamp(0.2, 5.0) } else { 5.0 };
                if err <= 1.0 {
                    *y = y2;
                    ctl.steps += 1;
                    ctl.h = if landed { (h * fac).max(ctl.h) } else { h * fac };
                    return Ok((h, landed));
                }
                ctl.rejected += 1;
                ctl.h = h * fac.min(0.9);
                if ctl.h < 1e-13 * ctl.tscale {
                    return Err("the step size fell below 1e-13 of the run".into());
                }
            }
        }
    }
}

/// The state a time dt after y0, integrated on its own (used to refine events).
fn advance(net: &Net, y0: &[f64], dt: f64, rtol: f64, atol: f64) -> Result<Vec<f64>, String> {
    let mut y = y0.to_vec();
    if !(dt > 0.0) {
        return Ok(y);
    }
    let mut ctl = Ctl { rtol, atol, h: dt, tscale: dt, steps: 0, rejected: 0, newton_fail: 0 };
    let mut t = 0.0;
    loop {
        let (h, landed) = one_step(net, &mut y, dt - t, &mut ctl)?;
        if landed {
            return Ok(y);
        }
        t += h;
    }
}

/// The zero of g on (0, b), g(0) = ga > 0 > gb = g(b): false position with the Illinois fix.
fn find_root(mut g: impl FnMut(f64) -> Result<f64, String>, ga: f64, b: f64, gb: f64, ttol: f64) -> Result<f64, String> {
    let (mut a, mut fa, mut b, mut fb) = (0.0, ga, b, gb);
    let mut side = 0i8;
    let mut last = f64::NAN;
    for _ in 0..80 {
        if b - a <= ttol {
            break;
        }
        let mut x = (a * fb - b * fa) / (fb - fa);
        if !(x > a && x < b) {
            x = 0.5 * (a + b);
        }
        if (x - last).abs() <= ttol {
            return Ok(x);
        }
        last = x;
        let fx = g(x)?;
        if fx == 0.0 {
            return Ok(x);
        }
        if fx > 0.0 {
            a = x;
            fa = fx;
            if side == 1 {
                fb *= 0.5;
            }
            side = 1;
        } else {
            b = x;
            fb = fx;
            if side == -1 {
                fa *= 0.5;
            }
            side = -1;
        }
    }
    Ok(0.5 * (a + b))
}

fn num(x: f64) -> String {
    if x.is_finite() { format!("{x:e}") } else { String::new() }
}

fn obj(species: &[String], f: impl Fn(usize) -> Value) -> Value {
    let mut m = Map::new();
    for (i, s) in species.iter().enumerate() {
        m.insert(s.clone(), f(i));
    }
    Value::Object(m)
}

fn main() {
    let req = Request::read();

    // ---- inputs
    let text = req.str("network").unwrap_or("");
    if text.trim().is_empty() {
        fail("network is empty", Some("write reactions as 'A -> B; k = 0.3' (';' or new lines between entries)"));
    }
    let net = match parse_network(text) {
        Ok(n) => n,
        Err((e, h)) => fail(&e, Some(&h)),
    };
    let n = net.n();
    let t_end = req.f64("t_end_s").unwrap_or(10.0);
    if !t_end.is_finite() || t_end <= 0.0 {
        fail("t_end_s must be a positive time", Some("give the length of the run in seconds, e.g. t_end_s=10"));
    }
    let n_out = req.f64("n_out").unwrap_or(201.0);
    if !(2.0..=5001.0).contains(&n_out) || n_out.fract() != 0.0 {
        fail("n_out must be a whole number from 2 to 5001", Some("n_out=201 gives 200 equal intervals"));
    }
    let n_out = n_out as usize;
    let rtol = req.f64("rel_tol").unwrap_or(1e-9);
    if !(1e-11..=1e-3).contains(&rtol) {
        fail("rel_tol must be between 1e-11 and 1e-3", Some("rel_tol=1e-9 is the default; double precision does not support less than 1e-11"));
    }
    let atol = req.f64("abs_tol_mol_per_L").unwrap_or(1e-12);
    if !atol.is_finite() || atol <= 0.0 || atol > 1.0 {
        fail("abs_tol_mol_per_L must be above 0 and at most 1 mol/L", Some("abs_tol_mol_per_L=1e-12 is the default: concentrations below it are not resolved"));
    }
    let mut y0 = vec![0.0; n];
    let empty = Map::new();
    let init = req.inputs.get("initial").and_then(Value::as_object).unwrap_or(&empty);
    for (k, v) in init {
        let Some(i) = net.species.iter().position(|s| s == k) else {
            fail(&format!("initial names '{k}', which is in no reaction"), Some(&format!("the species of this network are: {}", net.species.join(", "))));
        };
        match v.as_f64() {
            Some(c) if c.is_finite() && (0.0..=1e6).contains(&c) => y0[i] = c,
            _ => fail(&format!("initial concentration of '{k}' must be a number from 0 to 1e6 mol/L, got {v}"), Some("write initial='{\"A\": 1.0}' in mol/L; species left out start at 0")),
        }
    }

    // ---- atoms per species (optional): given, or read from the names as formulas
    let comp_in = req.inputs.get("composition").and_then(Value::as_object).filter(|o| !o.is_empty());
    let formulas = req.bool("formulas").unwrap_or(false);
    let mut elements: Vec<String> = vec![];
    let mut comp: Vec<Vec<f64>> = vec![]; // [element][species]
    if comp_in.is_some() || formulas {
        let mut per_species: Vec<Vec<(String, f64)>> = vec![];
        for s in &net.species {
            let atoms: Vec<(String, f64)> = if let Some(c) = comp_in {
                let Some(o) = c.get(s).and_then(Value::as_object) else {
                    fail(&format!("composition has no entry for species '{s}'"), Some("give every species its atoms, e.g. composition='{\"N2O4\": {\"N\": 2, \"O\": 4}, \"NO2\": {\"N\": 1, \"O\": 2}}'"));
                };
                let mut v = vec![];
                for (el, cnt) in o {
                    match cnt.as_f64() {
                        Some(x) if x.is_finite() && x >= 0.0 => v.push((el.clone(), x)),
                        _ => fail(&format!("composition of '{s}': the count of '{el}' must be a number, zero or more"), Some("write atom counts as numbers, e.g. {\"C\": 2, \"H\": 6}")),
                    }
                }
                v
            } else {
                match formula(s) {
                    Some(v) => v,
                    None => fail(&format!("formulas is on, but species '{s}' does not read as a plain formula"), Some("name species like H2O, N2O4, CH3OH (no brackets or charges), or turn formulas off and give composition instead")),
                }
            };
            per_species.push(atoms);
        }
        if let Some(c) = comp_in {
            if let Some(extra) = c.keys().find(|k| !net.species.contains(k)) {
                fail(&format!("composition names '{extra}', which is in no reaction"), Some(&format!("the species of this network are: {}", net.species.join(", "))));
            }
        }
        for atoms in &per_species {
            for (el, _) in atoms {
                if !elements.contains(el) {
                    elements.push(el.clone());
                }
            }
        }
        for el in &elements {
            comp.push(per_species.iter().map(|a| a.iter().find(|(e, _)| e == el).map_or(0.0, |e| e.1)).collect());
        }
    }
    let mut warnings: Vec<String> = vec![];
    let mut atoms_balanced = true;
    for (e, el) in elements.iter().enumerate() {
        for r in net.rxns.iter().filter(|r| !r.label.ends_with("(reverse)")) {
            let d: f64 = r.net.iter().map(|&(i, s)| s * comp[e][i]).sum();
            if d.abs() > 1e-9 {
                atoms_balanced = false;
                warnings.push(format!("reaction '{}' does not balance {el}: it changes the count by {d:+}", r.label));
            }
        }
    }

    // ---- conserved totals and what is tracked along the run
    let laws = conservation_laws(&net);
    let dotp = |c: &[f64], y: &[f64]| -> f64 { c.iter().zip(y).map(|(a, b)| a * b).sum() };
    let law0: Vec<f64> = laws.iter().map(|c| dotp(c, &y0)).collect();
    let mut law_dev = vec![0.0f64; laws.len()];
    let mut law_scale: Vec<f64> = laws.iter().map(|c| c.iter().zip(&y0).map(|(a, b)| (a * b).abs()).sum()).collect();
    let atom0: Vec<f64> = comp.iter().map(|c| dotp(c, &y0)).collect();
    let mut atom_dev = vec![0.0f64; comp.len()];

    let mut ctl = Ctl { rtol, atol, h: 0.0, tscale: t_end, steps: 0, rejected: 0, newton_fail: 0 };
    let dt_grid = t_end / (n_out - 1) as f64;
    {
        let j0 = net.jac(&y0);
        let f0 = net.f(&y0);
        let ymax = y0.iter().fold(0.0f64, |a, b| a.max(b.abs()));
        let mut lam = 0.0f64;
        for i in 0..n {
            lam = lam.max((0..n).map(|l| j0[i * n + l].abs()).sum());
            lam = lam.max(f0[i].abs() / (y0[i].abs() + 1e-3 * ymax + atol));
        }
        // A species that starts at zero but is made at once (a source) gives a huge lam; the guess is
        // only a start, the error control shrinks it, so it is floored well above the 1e-13 limit.
        ctl.h = if lam > 0.0 { dt_grid.min(0.01 / lam) } else { dt_grid };
        ctl.h = ctl.h.max(1e-9 * t_end);
    }

    let half: Vec<f64> = y0.iter().map(|c| 0.5 * c).collect();
    let mut half_life: Vec<Option<f64>> = vec![None; n];
    let mut above: Vec<Option<(f64, Vec<f64>)>> = vec![None; n];
    let mut rising: Vec<Option<(f64, Vec<f64>)>> = vec![None; n];
    let mut maxima: Vec<Vec<(f64, f64)>> = vec![vec![]; n];
    let mut most_negative = 0.0f64;
    let mut cmax = y0.iter().fold(0.0f64, |a, b| a.max(*b));
    let mut stiff = 0.0f64;

    let mut rows: Vec<(f64, Vec<f64>)> = Vec::with_capacity(n_out);
    let mut y = y0.clone();
    let mut t = 0.0f64;
    rows.push((0.0, y.clone()));

    // Looks at one accepted state: events, drift of the conserved totals.
    let mut look = |t: f64, y: &[f64], half_life: &mut Vec<Option<f64>>, maxima: &mut Vec<Vec<(f64, f64)>>| -> Result<(), String> {
        let f = net.f(y);
        let gross = net.gross(y);
        for i in 0..n {
            most_negative = most_negative.min(y[i]);
            cmax = cmax.max(y[i]);
            // half-life: first fall through half the starting concentration
            if y0[i] > 0.0 && half_life[i].is_none() {
                let g = y[i] - half[i];
                if g > 0.0 {
                    above[i] = Some((t, y.to_vec()));
                } else if g < -10.0 * (atol + rtol * half[i]) {
                    if let Some((ta, ya)) = above[i].take() {
                        let tau = find_root(|x| Ok(advance(&net, &ya, x, rtol, atol)?[i] - half[i]), ya[i] - half[i], t - ta, g, 1e-12 * t)?;
                        half_life[i] = Some(ta + tau);
                    }
                }
            }
            // maximum: the net rate goes from clearly positive to clearly negative
            let thr = 10.0 * rtol * gross[i] + f64::MIN_POSITIVE;
            if f[i] > thr {
                rising[i] = Some((t, y.to_vec()));
            } else if f[i] < -thr {
                if let Some((ta, ya)) = rising[i].take() {
                    let fa = net.f(&ya)[i];
                    let tau = find_root(|x| Ok(net.f(&advance(&net, &ya, x, rtol, atol)?)[i]), fa, t - ta, f[i], 1e-12 * t)?;
                    let yp = advance(&net, &ya, tau, rtol, atol)?;
                    if maxima[i].len() < 200 {
                        maxima[i].push((ta + tau, yp[i]));
                    }
                }
            }
        }
        for (l, c) in laws.iter().enumerate() {
            law_dev[l] = law_dev[l].max((dotp(c, y) - law0[l]).abs());
            law_scale[l] = law_scale[l].max(c.iter().zip(y).map(|(a, b)| (a * b).abs()).sum());
        }
        for (e, c) in comp.iter().enumerate() {
            atom_dev[e] = atom_dev[e].max((dotp(c, y) - atom0[e]).abs());
        }
        Ok(())
    };

    let hint = "loosen rel_tol, shorten t_end_s, or check the rate constants and concentrations for a runaway (for example an order above one with no sink)";
    if let Err(e) = look(0.0, &y, &mut half_life, &mut maxima) {
        fail(&format!("integration failed at t = 0: {e}"), Some(hint));
    }
    for m in 1..n_out {
        let target = if m == n_out - 1 { t_end } else { dt_grid * m as f64 };
        loop {
            let (h, landed) = match one_step(&net, &mut y, target - t, &mut ctl) {
                Ok(v) => v,
                Err(e) => fail(&format!("integration failed at t = {t:.6e} s: {e}"), Some(hint)),
            };
            t = if landed { target } else { t + h };
            if let Err(e) = look(t, &y, &mut half_life, &mut maxima) {
                fail(&format!("integration failed near t = {t:.6e} s while refining an event: {e}"), Some(hint));
            }
            if landed {
                break;
            }
        }
        let j = net.jac(&y);
        for i in 0..n {
            stiff = stiff.max((0..n).map(|l| j[i * n + l].abs()).sum::<f64>() * t_end);
        }
        rows.push((t, y.clone()));
    }
    drop(look);

    // ---- readings
    let f_end = net.f(&y);
    let total_end: f64 = y.iter().map(|v| v.abs()).sum();
    let residual = if total_end > 0.0 { f_end.iter().fold(0.0f64, |a, b| a.max(b.abs())) / total_end } else { 0.0 };
    let steady = residual * t_end < 1e-6;

    let mut peak_t = vec![0.0; n];
    let mut peak_c = vec![0.0; n];
    let mut peak_kind = vec!["start"; n];
    for i in 0..n {
        peak_c[i] = y0[i];
        for &(tm, cm) in &maxima[i] {
            if cm > peak_c[i] {
                peak_c[i] = cm;
                peak_t[i] = tm;
                peak_kind[i] = "interior";
            }
        }
        if y[i] > peak_c[i] {
            peak_c[i] = y[i];
            peak_t[i] = t_end;
            peak_kind[i] = "end";
        }
    }

    let law_rel: Vec<f64> = (0..laws.len()).map(|l| if law_scale[l] > 0.0 { law_dev[l] / law_scale[l] } else { 0.0 }).collect();
    let mut drift = law_rel.iter().fold(0.0f64, |a, b| a.max(*b));
    let mut drift_abs = law_dev.iter().chain(atom_dev.iter()).fold(0.0f64, |a, b| a.max(*b));
    // A drift counts only when it is above 1e-8 of the total AND above what abs_tol resolves
    // (abs_tol times the sum of the law's coefficients): round-off from large species leaks into
    // a small total (1 µM of enzyme beside 1 mM of substrate) at about that level.
    let unresolved = |dev: f64, scale: f64, c: &[f64]| dev > 1e-8 * scale && dev > atol * c.iter().map(|v| v.abs()).sum::<f64>();
    let mut drift_bad = (0..laws.len()).any(|l| unresolved(law_dev[l], law_scale[l], &laws[l]));
    let mut atoms = Map::new();
    for (e, el) in elements.iter().enumerate() {
        let scale = atom0[e].abs().max(dotp(&comp[e], &y).abs());
        let rel = if scale > 0.0 { atom_dev[e] / scale } else { 0.0 };
        drift = drift.max(rel);
        drift_abs = drift_abs.max(atom_dev[e]);
        drift_bad |= unresolved(atom_dev[e], scale, &comp[e]);
        atoms.insert(el.clone(), json!({"initial_mol_per_L": finite_json(atom0[e]), "final_mol_per_L": finite_json(dotp(&comp[e], &y)), "drift_rel": finite_json(rel)}));
    }
    let has_balance = !laws.is_empty() || !elements.is_empty();

    let neg_limit = 100.0 * (atol + rtol * cmax);
    if most_negative < -neg_limit {
        warnings.push(format!("a concentration went negative ({most_negative:.3e} mol/L): tighten rel_tol"));
    }
    if drift_bad {
        warnings.push(format!("a conserved total drifted by {drift:.3e} of its size ({drift_abs:.3e} mol/L), above both 1e-8 and abs_tol: tighten rel_tol"));
    }
    let ok = warnings.is_empty();
    if !steady {
        warnings.push("the network is still changing at the end of the run".into());
    }
    if laws.is_empty() {
        warnings.push("the network conserves no total (sources or sinks): there is no mass balance to check".into());
    }

    // ---- files
    let mut csv = String::from("t_s");
    for s in &net.species {
        let _ = write!(csv, ",{s}_mol_per_L");
    }
    csv.push('\n');
    for (tr, yr) in &rows {
        csv.push_str(&num(*tr));
        for v in yr {
            csv.push(',');
            csv.push_str(&num(*v));
        }
        csv.push('\n');
    }
    if let Err(e) = std::fs::write(out("concentrations.csv"), csv) {
        fail(&format!("cannot write out/concentrations.csv: {e}"), None);
    }
    let mut sum = String::from("species,initial_mol_per_L,final_mol_per_L,half_life_s,peak_time_s,peak_mol_per_L,peak_kind,final_rate_mol_per_L_per_s\n");
    for i in 0..n {
        let _ = writeln!(sum, "{},{},{},{},{},{},{},{}", net.species[i], num(y0[i]), num(y[i]), half_life[i].map(num).unwrap_or_default(), num(peak_t[i]), num(peak_c[i]), peak_kind[i], num(f_end[i]));
    }
    if let Err(e) = std::fs::write(out("species.csv"), sum) {
        fail(&format!("cannot write out/species.csv: {e}"), None);
    }

    let sp = &net.species;
    let table = obj(sp, |i| {
        json!({
            "initial_mol_per_L": finite_json(y0[i]),
            "final_mol_per_L": finite_json(y[i]),
            "half_life_s": half_life[i].map(finite_json).unwrap_or(Value::Null),
            "peak_time_s": finite_json(peak_t[i]),
            "peak_mol_per_L": finite_json(peak_c[i]),
            "peak_kind": peak_kind[i],
        })
    });
    let conserved: Vec<Value> = laws
        .iter()
        .enumerate()
        .map(|(l, c)| json!({"name": law_text(c, sp), "total_mol_per_L": finite_json(law0[l]), "final_mol_per_L": finite_json(dotp(c, &y)), "drift_rel": finite_json(law_rel[l])}))
        .collect();

    done(json!({
        "ok": ok,
        "warnings": warnings,
        "species": sp,
        "n_species": n,
        "n_reactions": net.rxns.len(),
        "reactions": net.rxns.iter().map(|r| json!({"name": r.label, "k": finite_json(r.k), "order": r.lhs.iter().map(|t| t.1).sum::<u32>()})).collect::<Vec<_>>(),
        "t_end_s": t_end,
        "initial_mol_per_L": obj(sp, |i| finite_json(y0[i])),
        "final_mol_per_L": obj(sp, |i| finite_json(y[i])),
        "final_rate_mol_per_L_per_s": obj(sp, |i| finite_json(f_end[i])),
        "half_life_s": obj(sp, |i| half_life[i].map(finite_json).unwrap_or(Value::Null)),
        "peak_time_s": obj(sp, |i| finite_json(peak_t[i])),
        "peak_mol_per_L": obj(sp, |i| finite_json(peak_c[i])),
        "peak_kind": obj(sp, |i| json!(peak_kind[i])),
        "maxima_s": obj(sp, |i| json!(maxima[i].iter().map(|m| finite_json(m.0)).collect::<Vec<_>>())),
        "species_table": table,
        "conserved": conserved,
        "mass_balance_drift_rel": if has_balance { finite_json(drift) } else { Value::Null },
        "mass_balance_drift_mol_per_L": if has_balance { finite_json(drift_abs) } else { Value::Null },
        "atoms": if elements.is_empty() { Value::Null } else { Value::Object(atoms) },
        "atoms_balanced": if elements.is_empty() { Value::Null } else { json!(atoms_balanced) },
        "steady": steady,
        "residual_rate_per_s": finite_json(residual),
        "stiffness_index": finite_json(stiff),
        "most_negative_mol_per_L": finite_json(most_negative),
        "n_steps": ctl.steps,
        "n_rejected": ctl.rejected + ctl.newton_fail,
        "files": ["concentrations.csv", "species.csv"],
    }))
}
