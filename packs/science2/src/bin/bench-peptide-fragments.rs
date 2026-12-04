#![forbid(unsafe_code)]
//! Peptide fragment ions for tandem mass spectrometry (Roepstorff-Fohlman / Biemann names).
//!
//! Every mass is built from element monoisotopic masses (bench_science::iupac) and the residue
//! compositions written below from the amino-acid structures; nothing is a tabulated residue mass.
//!
//!   prefix_i = N-term mod + sum of the first i residues      suffix_i = C-term mod + sum of the last i
//!   a = prefix - CO        b = prefix            c = prefix + NH3
//!   x = suffix + H2O + CO - 2H     y = suffix + H2O     z = y - NH3     zdot = z + H (the z+1 radical)
//!   m/z at charge q = (neutral + q * proton) / q
//!
//! An observed peak list is matched within a ppm window (error = (observed - theory) / theory).
//! Coverage counts the n-1 backbone bonds with at least one matched fragment on either side.

use bench_protocol::{Request, done, fail, out};
use bench_science::finite_json;
use bench_science::iupac::{PROTON_MASS, element, formula_masses, parse_formula};
use serde_json::{Map, Value, json};
use std::fmt::Write as _;

const MAX_LEN: usize = 500;
const MAX_PEAKS: usize = 50_000;
const SERIES: [&str; 7] = ["a", "b", "c", "x", "y", "z", "zdot"];

/// Residue composition (amino acid minus water) as (C, H, N, O, S, Se), from the structures.
fn residue_comp(c: char) -> Option<[u32; 6]> {
    Some(match c {
        'G' => [2, 3, 1, 1, 0, 0],
        'A' => [3, 5, 1, 1, 0, 0],
        'S' => [3, 5, 1, 2, 0, 0],
        'P' => [5, 7, 1, 1, 0, 0],
        'V' => [5, 9, 1, 1, 0, 0],
        'T' => [4, 7, 1, 2, 0, 0],
        'C' => [3, 5, 1, 1, 1, 0],
        'L' | 'I' => [6, 11, 1, 1, 0, 0],
        'N' => [4, 6, 2, 2, 0, 0],
        'D' => [4, 5, 1, 3, 0, 0],
        'Q' => [5, 8, 2, 2, 0, 0],
        'K' => [6, 12, 2, 1, 0, 0],
        'E' => [5, 7, 1, 3, 0, 0],
        'M' => [5, 9, 1, 1, 1, 0],
        'H' => [6, 7, 3, 1, 0, 0],
        'F' => [9, 9, 1, 1, 0, 0],
        'R' => [6, 12, 4, 1, 0, 0],
        'Y' => [9, 9, 1, 2, 0, 0],
        'W' => [11, 10, 2, 1, 0, 0],
        'U' => [3, 5, 1, 1, 0, 1],
        'O' => [12, 19, 3, 2, 0, 0],
        _ => return None,
    })
}

const COMP_SYMS: [&str; 6] = ["C", "H", "N", "O", "S", "Se"];

fn el(sym: &str) -> f64 {
    match element(sym) {
        Some(e) => e.mono_mass,
        None => fail(&format!("element {sym} is missing from the element table"), None),
    }
}

fn comp_mass(c: &[u32; 6]) -> f64 {
    COMP_SYMS.iter().zip(c.iter()).map(|(s, &n)| el(s) * n as f64).sum()
}

/// A mass shift written as a number of Da ("+15.994915", "-18.0106") or as a formula with an
/// optional sign ("HPO3", "+C2H3NO", "-H2O").
fn delta_from_text(s: &str) -> Result<f64, String> {
    let t = s.trim();
    if t.is_empty() {
        return Err("an empty modification".into());
    }
    if let Ok(x) = t.parse::<f64>() {
        return if x.is_finite() { Ok(x) } else { Err(format!("modification '{t}' is not a finite number")) };
    }
    let (sign, rest) = match t.strip_prefix('-') {
        Some(r) => (-1.0, r),
        None => (1.0, t.strip_prefix('+').unwrap_or(t)),
    };
    let counts = parse_formula(rest).map_err(|e| format!("modification '{t}' is neither a number of Da nor a formula ({e})"))?;
    let (mono, _) = formula_masses(&counts)?;
    Ok(sign * mono)
}

const MAX_DELTA: f64 = 1.0e5;

fn delta_from_value(v: &Value) -> Result<f64, String> {
    let d = delta_raw(v)?;
    if d.abs() > MAX_DELTA {
        return Err(format!("a modification of {d:.4e} Da is beyond the {MAX_DELTA} Da limit"));
    }
    Ok(d)
}

fn delta_raw(v: &Value) -> Result<f64, String> {
    match v {
        Value::Number(n) => n.as_f64().filter(|x| x.is_finite()).ok_or_else(|| "a modification mass must be a finite number".to_string()),
        Value::String(s) => delta_from_text(s),
        other => Err(format!("a modification must be a number of Da or a formula string, got {other}")),
    }
}

enum Site {
    NTerm,
    CTerm,
    Residue(char),
}

fn site_from_key(k: &str) -> Option<Site> {
    let t: String = k.trim().to_ascii_lowercase().chars().filter(|c| *c != '-' && *c != '_' && *c != ' ').collect();
    match t.as_str() {
        "nterm" | "nterminus" => return Some(Site::NTerm),
        "cterm" | "cterminus" => return Some(Site::CTerm),
        _ => {}
    }
    let mut it = k.trim().chars();
    match (it.next(), it.next()) {
        (Some(c), None) if residue_comp(c).is_some() => Some(Site::Residue(c)),
        _ => None,
    }
}

struct Peptide {
    residues: Vec<char>,
    delta: Vec<f64>,
    nterm: f64,
    cterm: f64,
}

const SEQ_HINT: &str = "write one-letter codes in upper case, e.g. \"PEPTIDE\"; a modification goes in brackets after its residue, \"PEPM[+15.994915]K\", \"[+42.010565]-PEPK\" for the N-terminus, \"PEPK-[-0.984016]\" for the C-terminus";

fn parse_sequence(raw: &str) -> Result<Peptide, (String, String)> {
    let chars: Vec<char> = raw.chars().collect();
    let mut p = Peptide { residues: vec![], delta: vec![], nterm: 0.0, cterm: 0.0 };
    let mut i = 0;
    let mut after_dash = false; // a '-' was read after the last residue: what follows is the C-terminal bracket
    let mut closed = false; // the C-terminal bracket has been read
    let err = |m: String| (m, SEQ_HINT.to_string());
    while i < chars.len() {
        let c = chars[i];
        if c.is_whitespace() {
            i += 1;
            continue;
        }
        if closed {
            return Err(err(format!("'{c}' follows the C-terminal modification in the sequence")));
        }
        if c == '[' {
            let Some(len) = chars[i + 1..].iter().position(|&x| x == ']') else {
                return Err(err("a '[' in the sequence is never closed".into()));
            };
            let text: String = chars[i + 1..i + 1 + len].iter().collect();
            let d = delta_from_value(&Value::String(text)).map_err(|e| err(format!("sequence: {e}")))?;
            i += len + 2;
            if p.residues.is_empty() {
                p.nterm += d;
                while i < chars.len() && chars[i].is_whitespace() {
                    i += 1;
                }
                if i < chars.len() && chars[i] == '-' {
                    i += 1;
                } else {
                    return Err(err("a bracket before the first residue is an N-terminal modification and must be followed by '-'".into()));
                }
            } else if after_dash {
                p.cterm += d;
                closed = true;
            } else {
                *p.delta.last_mut().unwrap() += d;
            }
            continue;
        }
        if c == '-' {
            if p.residues.is_empty() || after_dash {
                return Err(err("a '-' in the sequence must sit between a terminal bracket and the peptide".into()));
            }
            after_dash = true;
            i += 1;
            continue;
        }
        if after_dash {
            return Err(err(format!("'{c}' follows '-' in the sequence; only a C-terminal bracket may")));
        }
        if residue_comp(c).is_none() {
            let why = match c {
                'B' | 'Z' | 'J' | 'X' => format!("'{c}' is an ambiguous residue code with no single mass"),
                c if c.is_ascii_lowercase() => format!("'{c}' is lower case"),
                c => format!("'{c}' is not an amino-acid code"),
            };
            return Err(err(format!("sequence: {why}")));
        }
        p.residues.push(c);
        p.delta.push(0.0);
        i += 1;
    }
    if after_dash && !closed {
        return Err(err("the sequence ends in '-' with no C-terminal bracket".into()));
    }
    Ok(p)
}

fn int_list(v: Option<&Value>, name: &str, lo: i64, hi: i64, default: &[i64]) -> Vec<i64> {
    let Some(v) = v.filter(|v| !v.is_null()) else { return default.to_vec() };
    let hint = format!("write {name} as a list of whole numbers from {lo} to {hi}, e.g. [1, 2]");
    let items: Vec<Value> = match v {
        Value::Array(a) => a.clone(),
        Value::Number(_) => vec![v.clone()],
        _ => fail(&format!("{name} must be a list of whole numbers"), Some(&hint)),
    };
    let mut outv: Vec<i64> = vec![];
    for it in &items {
        let x = it.as_f64().unwrap_or(f64::NAN);
        if !x.is_finite() || x.fract() != 0.0 || x < lo as f64 || x > hi as f64 {
            fail(&format!("{name} holds {it}, which is not a whole number from {lo} to {hi}"), Some(&hint));
        }
        if !outv.contains(&(x as i64)) {
            outv.push(x as i64);
        }
    }
    if outv.is_empty() {
        fail(&format!("{name} is empty"), Some(&hint));
    }
    outv.sort_unstable();
    outv
}

fn num_list(v: Option<&Value>, name: &str, positive: bool) -> Vec<f64> {
    let Some(v) = v.filter(|v| !v.is_null()) else { return vec![] };
    let hint = format!("write {name} as a list of numbers, e.g. [148.0604, 263.0874]");
    let Some(a) = v.as_array() else { fail(&format!("{name} must be a list of numbers"), Some(&hint)) };
    if a.len() > MAX_PEAKS {
        fail(&format!("{name} holds {} values; the limit is {MAX_PEAKS}", a.len()), Some("centroid the spectrum or keep the most intense peaks"));
    }
    a.iter()
        .enumerate()
        .map(|(i, it)| match it.as_f64() {
            Some(x) if x.is_finite() && (x > 0.0 || (!positive && x == 0.0)) => x,
            _ => fail(&format!("{name}[{i}] is {it}; every value must be a finite number {}", if positive { "above 0" } else { "of 0 or more" }), Some(&hint)),
        })
        .collect()
}

/// The entry of `sorted` (ascending by .0) nearest to `x`, as (value, tag).
fn nearest(sorted: &[(f64, usize)], x: f64) -> Option<(f64, usize)> {
    if sorted.is_empty() {
        return None;
    }
    let i = sorted.partition_point(|p| p.0 < x);
    let mut best: Option<(f64, usize)> = None;
    for j in [i.wrapping_sub(1), i] {
        if let Some(&c) = sorted.get(j) {
            if best.is_none_or(|b| (c.0 - x).abs() < (b.0 - x).abs()) {
                best = Some(c);
            }
        }
    }
    best
}

/// An optional number input: absent or null is None, anything that is not a number is refused.
fn opt_num(req: &Request, k: &str, hint: &str) -> Option<f64> {
    match req.inputs.get(k) {
        None | Some(Value::Null) => None,
        Some(v) => match v.as_f64() {
            Some(x) => Some(x),
            None => fail(&format!("{k} must be a number, got {v}"), Some(hint)),
        },
    }
}

struct Ion {
    name: String,
    series: &'static str,
    index: usize,
    charge: i64,
    fragment: String,
    bond: usize,
    mz: f64,
    obs: Option<f64>,
    err_ppm: Option<f64>,
    matched: bool,
}

fn main() {
    let req = Request::read();

    // ---- sequence and modifications ----
    if let Some(v) = req.inputs.get("sequence").filter(|v| !v.is_null() && !v.is_string()) {
        fail(&format!("sequence must be text, got {v}"), Some(SEQ_HINT));
    }
    let raw = req.str("sequence").unwrap_or("").to_string();
    if raw.trim().is_empty() {
        fail("sequence is empty", Some(SEQ_HINT));
    }
    let mut pep = match parse_sequence(&raw) {
        Ok(p) => p,
        Err((e, h)) => fail(&e, Some(&h)),
    };
    let n = pep.residues.len();
    if n < 2 {
        fail(&format!("the sequence has {n} residue(s); a peptide needs at least 2 to have a backbone bond to break"), Some("give at least two residues, e.g. \"GG\""));
    }
    if n > MAX_LEN {
        fail(&format!("the sequence has {n} residues; the limit is {MAX_LEN}"), Some("fragment a peptide, not a whole protein"));
    }
    let mut notes: Vec<String> = vec![];

    if let Some(v) = req.inputs.get("fixed_mods").filter(|v| !v.is_null()) {
        let hint = "write fixed_mods as {\"C\": 57.021464} or {\"C\": \"C2H3NO\", \"N-term\": \"C2H2O\"}: a residue letter, N-term or C-term, then Da or a formula";
        let Some(o) = v.as_object() else { fail("fixed_mods must be an object", Some(hint)) };
        for (k, val) in o {
            let d = delta_from_value(val).unwrap_or_else(|e| fail(&format!("fixed_mods[{k:?}]: {e}"), Some(hint)));
            match site_from_key(k) {
                Some(Site::NTerm) => pep.nterm += d,
                Some(Site::CTerm) => pep.cterm += d,
                Some(Site::Residue(c)) => {
                    let mut hit = 0;
                    for i in 0..n {
                        if pep.residues[i] == c {
                            pep.delta[i] += d;
                            hit += 1;
                        }
                    }
                    if hit == 0 {
                        notes.push(format!("fixed modification on {c} changed nothing: the sequence has no {c}"));
                    }
                }
                None => fail(&format!("fixed_mods key {k:?} is not a residue letter, \"N-term\" or \"C-term\""), Some(hint)),
            }
        }
    }
    if let Some(v) = req.inputs.get("variable_mods").filter(|v| !v.is_null()) {
        let hint = format!("write variable_mods as [{{\"position\": 3, \"delta_Da\": 79.966331}}] or [{{\"position\": \"N-term\", \"formula\": \"C2H2O\"}}]; positions run from 1 to {n}");
        let Some(a) = v.as_array() else { fail("variable_mods must be a list", Some(&hint)) };
        for (j, m) in a.iter().enumerate() {
            let Some(o) = m.as_object() else { fail(&format!("variable_mods[{j}] must be an object"), Some(&hint)) };
            let d = match (o.get("delta_Da").filter(|x| !x.is_null()), o.get("formula").filter(|x| !x.is_null())) {
                (Some(x), None) | (None, Some(x)) => delta_from_value(x).unwrap_or_else(|e| fail(&format!("variable_mods[{j}]: {e}"), Some(&hint))),
                (Some(_), Some(_)) => fail(&format!("variable_mods[{j}] gives both delta_Da and formula"), Some("give one of the two")),
                (None, None) => fail(&format!("variable_mods[{j}] has neither delta_Da nor formula"), Some(&hint)),
            };
            match o.get("position") {
                Some(Value::Number(x)) => {
                    let p = x.as_f64().unwrap_or(f64::NAN);
                    if !p.is_finite() || p.fract() != 0.0 || p < 1.0 || p > n as f64 {
                        fail(&format!("variable_mods[{j}].position is {x}; the peptide has residues 1 to {n}"), Some(&hint));
                    }
                    pep.delta[p as usize - 1] += d;
                }
                Some(Value::String(s)) => match site_from_key(s) {
                    Some(Site::NTerm) => pep.nterm += d,
                    Some(Site::CTerm) => pep.cterm += d,
                    _ => fail(&format!("variable_mods[{j}].position is {s:?}"), Some(&hint)),
                },
                _ => fail(&format!("variable_mods[{j}] has no position"), Some(&hint)),
            }
        }
    }

    // ---- what to compute ----
    let series: Vec<&'static str> = match req.inputs.get("ion_types").filter(|v| !v.is_null()) {
        None => vec!["b", "y"],
        Some(v) => {
            let hint = "write ion_types as a list out of a, b, c, x, y, z, zdot, e.g. [\"b\", \"y\"]";
            let Some(a) = v.as_array() else { fail("ion_types must be a list", Some(hint)) };
            let mut s: Vec<&'static str> = vec![];
            for it in a {
                let t = it.as_str().unwrap_or("").trim().to_ascii_lowercase();
                let t = if t == "z." || t == "z+1" || t == "z•" { "zdot".to_string() } else { t };
                match SERIES.iter().find(|k| **k == t) {
                    Some(k) if !s.contains(k) => s.push(k),
                    Some(_) => {}
                    None => fail(&format!("ion_types holds {it}, which is not an ion series"), Some(hint)),
                }
            }
            if s.is_empty() {
                fail("ion_types is empty", Some(hint));
            }
            s
        }
    };
    let charges = int_list(req.inputs.get("charges"), "charges", 1, 20, &[1]);
    let z_list = int_list(req.inputs.get("precursor_charge"), "precursor_charge", 1, 100, &[2]);
    if z_list.len() > 1 {
        fail("precursor_charge holds more than one charge", Some("give one whole number, e.g. 2; run again for another charge"));
    }
    let z_pre = z_list[0];
    let tol_ppm = opt_num(&req, "tolerance_ppm", "write a number of ppm, e.g. 20").unwrap_or(20.0);
    if !tol_ppm.is_finite() || tol_ppm <= 0.0 || tol_ppm > 1e5 {
        fail(&format!("tolerance_ppm is {tol_ppm}; it must be above 0 and at most 100000"), Some("10 to 20 suits an Orbitrap or TOF, 500 an ion trap"));
    }
    let obs = num_list(req.inputs.get("observed_mz"), "observed_mz", true);
    let inten = num_list(req.inputs.get("observed_intensity"), "observed_intensity", false);
    if !inten.is_empty() && inten.len() != obs.len() {
        fail(&format!("observed_intensity has {} values and observed_mz has {}", inten.len(), obs.len()), Some("give one intensity per peak, or leave observed_intensity out"));
    }
    let pre_obs = opt_num(&req, "precursor_observed_mz", "write the measured precursor m/z as a number, or leave it out");
    if let Some(x) = pre_obs {
        if !x.is_finite() || x <= 0.0 {
            fail(&format!("precursor_observed_mz is {x}; it must be above 0"), Some("leave it out when the precursor was not measured"));
        }
    }

    // ---- masses, all from element masses ----
    let h = el("H");
    let water = 2.0 * h + el("O");
    let ammonia = el("N") + 3.0 * h;
    let co = el("C") + el("O");
    let proton = PROTON_MASS;

    let mut comp_sum = [0u32; 6];
    let mut res_mass = vec![0.0; n];
    for i in 0..n {
        let c = residue_comp(pep.residues[i]).unwrap();
        for k in 0..6 {
            comp_sum[k] += c[k];
        }
        res_mass[i] = comp_mass(&c) + pep.delta[i];
        if res_mass[i] <= 0.0 {
            fail(&format!("residue {} ({}) has mass {:.4} Da after its modifications", i + 1, pep.residues[i], res_mass[i]), Some("a modification cannot remove more mass than the residue has"));
        }
    }
    comp_sum[1] += 2;
    comp_sum[3] += 1;
    let formula_unmodified: String = COMP_SYMS.iter().zip(comp_sum.iter()).filter(|(_, c)| **c > 0).map(|(s, c)| if *c == 1 { s.to_string() } else { format!("{s}{c}") }).collect();
    let modified = pep.nterm != 0.0 || pep.cterm != 0.0 || pep.delta.iter().any(|d| *d != 0.0);

    // prefix[i]: the first i residues, summed forwards; suffix[i]: the last i, summed backwards.
    let mut prefix = vec![0.0; n + 1];
    prefix[0] = pep.nterm;
    for i in 1..=n {
        prefix[i] = prefix[i - 1] + res_mass[i - 1];
    }
    let mut suffix = vec![0.0; n + 1];
    suffix[0] = pep.cterm;
    for i in 1..=n {
        suffix[i] = suffix[i - 1] + res_mass[n - i];
    }
    let neutral = prefix[n] + pep.cterm + water;
    let mh = neutral + proton;
    let precursor_mz = (neutral + z_pre as f64 * proton) / z_pre as f64;

    let offset = |s: &str| -> f64 {
        match s {
            "a" => -co,
            "b" => 0.0,
            "c" => ammonia,
            "x" => water + co - 2.0 * h,
            "y" => water,
            "z" => water - ammonia,
            _ => water - ammonia + h,
        }
    };
    let n_side = |s: &str| matches!(s, "a" | "b" | "c");

    let seq: String = pep.residues.iter().collect();
    let mut ions: Vec<Ion> = vec![];
    let mut series_mz = Map::new();
    for &s in &series {
        let mut singly = vec![];
        for i in 1..n {
            let base = if n_side(s) { prefix[i] } else { suffix[i] } + offset(s);
            if base <= 0.0 {
                fail(&format!("fragment {s}{i} has a mass of {base:.4} Da"), Some("check the signs of the modifications"));
            }
            singly.push(json!(base + proton));
            for &q in &charges {
                let name = if q == 1 { format!("{s}{i}") } else { format!("{s}{i}({q}+)") };
                let fragment = if n_side(s) { seq[..i].to_string() } else { seq[n - i..].to_string() };
                ions.push(Ion { name, series: s, index: i, charge: q, fragment, bond: if n_side(s) { i } else { n - i }, mz: (base + q as f64 * proton) / q as f64, obs: None, err_ppm: None, matched: false });
            }
        }
        series_mz.insert(s.to_string(), Value::Array(singly));
    }

    // b_i + y_(n-i) = [M+H]+ + proton, from two sums that run in opposite directions.
    let mut complement_residual = 0.0f64;
    for i in 1..n {
        let b = prefix[i] + proton;
        let y = suffix[n - i] + water + proton;
        complement_residual = complement_residual.max((b + y - (mh + proton)).abs());
    }

    if *charges.last().unwrap() > z_pre {
        notes.push(format!("fragment charge {} is above the precursor charge {z_pre}: such fragments cannot come from this precursor", charges.last().unwrap()));
    }
    if series.iter().any(|s| matches!(*s, "c" | "z" | "zdot")) && pep.residues[1..].contains(&'P') {
        notes.push("c and z fragments on the N-terminal side of a proline are listed but are not formed in ECD/ETD (the ring keeps the pieces joined)".into());
    }
    if pep.residues.iter().any(|c| *c == 'L' || *c == 'I') {
        notes.push("leucine and isoleucine have the same mass: these fragments cannot tell them apart".into());
    }

    // ---- matching ----
    let matching = !obs.is_empty();
    let mut peak_rows: Vec<Value> = vec![];
    let mut cover = Map::new();
    let mut stats = json!({});
    if matching {
        let mut by_obs: Vec<(f64, usize)> = obs.iter().cloned().enumerate().map(|(i, x)| (x, i)).collect();
        by_obs.sort_by(|a, b| a.0.total_cmp(&b.0));
        for ion in ions.iter_mut() {
            if let Some((x, _)) = nearest(&by_obs, ion.mz) {
                let e = (x - ion.mz) / ion.mz * 1e6;
                if e.abs() <= tol_ppm {
                    ion.obs = Some(x);
                    ion.err_ppm = Some(e);
                    ion.matched = true;
                }
            }
        }
        let mut by_theo: Vec<(f64, usize)> = ions.iter().enumerate().map(|(i, x)| (x.mz, i)).collect();
        by_theo.sort_by(|a, b| a.0.total_cmp(&b.0));
        let (mut n_hit, mut sum, mut sum2, mut worst, mut i_hit, mut i_all) = (0usize, 0.0, 0.0, 0.0f64, 0.0, 0.0);
        for (k, &x) in obs.iter().enumerate() {
            let w = inten.get(k).copied();
            i_all += w.unwrap_or(0.0);
            // The nearest ion in ppm is one of the two neighbours in m/z.
            let pos = by_theo.partition_point(|p| p.0 < x);
            let mut best: Option<(usize, f64)> = None;
            for j in [pos.wrapping_sub(1), pos] {
                if let Some(&(t, id)) = by_theo.get(j) {
                    let e = (x - t) / t * 1e6;
                    if best.is_none_or(|b| e.abs() < b.1.abs()) {
                        best = Some((id, e));
                    }
                }
            }
            let hit = best.filter(|b| b.1.abs() <= tol_ppm);
            if let Some((_, e)) = hit {
                n_hit += 1;
                sum += e;
                sum2 += e * e;
                worst = worst.max(e.abs());
                i_hit += w.unwrap_or(0.0);
            }
            peak_rows.push(json!({
                "name": format!("peak {}", k + 1),
                "observed_mz": x,
                "intensity": w,
                "matched": hit.is_some(),
                "ion": hit.map(|b| ions[b.0].name.clone()),
                "theoretical_mz": hit.map(|b| ions[b.0].mz),
                "error_ppm": hit.map(|b| b.1),
            }));
        }
        let mut bond_hit = vec![false; n];
        for &s in &series {
            let mut idx = vec![false; n];
            for ion in ions.iter().filter(|x| x.series == s && x.matched) {
                idx[ion.index] = true;
                bond_hit[ion.bond] = true;
            }
            cover.insert(s.to_string(), json!(idx.iter().filter(|x| **x).count() as f64 / (n - 1) as f64));
        }
        let bonds = bond_hit.iter().filter(|x| **x).count();
        let ladder: String = (0..n).map(|i| if i + 1 < n { format!("{}{}", pep.residues[i], if bond_hit[i + 1] { '|' } else { '.' }) } else { pep.residues[i].to_string() }).collect();
        stats = json!({
            "ions_matched": ions.iter().filter(|x| x.matched).count(),
            "peaks_total": obs.len(),
            "peaks_matched": n_hit,
            "peaks_explained_fraction": n_hit as f64 / obs.len() as f64,
            "intensity_explained_fraction": if !inten.is_empty() && i_all > 0.0 { finite_json(i_hit / i_all) } else { Value::Null },
            "bonds_covered": bonds,
            "sequence_coverage": bonds as f64 / (n - 1) as f64,
            "mean_error_ppm": if n_hit > 0 { finite_json(sum / n_hit as f64) } else { Value::Null },
            "rms_error_ppm": if n_hit > 0 { finite_json((sum2 / n_hit as f64).sqrt()) } else { Value::Null },
            "max_abs_error_ppm": if n_hit > 0 { finite_json(worst) } else { Value::Null },
            "ladder": ladder,
        });
    }

    // ---- files ----
    let mut csv = String::from("ion,series,index,charge,fragment,mz,matched,observed_mz,error_ppm\n");
    for x in &ions {
        let _ = writeln!(
            csv,
            "{},{},{},{},{},{:.6},{},{},{}",
            x.name,
            x.series,
            x.index,
            x.charge,
            x.fragment,
            x.mz,
            if matching { if x.matched { "yes" } else { "no" } } else { "" },
            x.obs.map(|v| format!("{v:.6}")).unwrap_or_default(),
            x.err_ppm.map(|v| format!("{v:.3}")).unwrap_or_default()
        );
    }
    if let Err(e) = std::fs::write(out("fragments.csv"), csv) {
        fail(&format!("cannot write out/fragments.csv: {e}"), None);
    }
    if matching {
        let mut csv = String::from("peak,observed_mz,intensity,matched,ion,theoretical_mz,error_ppm\n");
        for (k, r) in peak_rows.iter().enumerate() {
            let f = |key: &str, d: usize| r[key].as_f64().map(|v| format!("{v:.d$}")).unwrap_or_default();
            let _ = writeln!(csv, "{},{},{},{},{},{},{}", k + 1, f("observed_mz", 6), f("intensity", 3), if r["matched"] == true { "yes" } else { "no" }, r["ion"].as_str().unwrap_or(""), f("theoretical_mz", 6), f("error_ppm", 3));
        }
        if let Err(e) = std::fs::write(out("peaks.csv"), csv) {
            fail(&format!("cannot write out/peaks.csv: {e}"), None);
        }
    }

    // ---- readings ----
    let ion_rows: Vec<Value> = ions
        .iter()
        .map(|x| {
            json!({
                "name": x.name, "series": x.series, "index": x.index, "charge": x.charge, "fragment": x.fragment,
                "mz": finite_json(x.mz),
                "matched": if matching { json!(x.matched) } else { Value::Null },
                "observed_mz": x.obs, "error_ppm": x.err_ppm,
            })
        })
        .collect();
    let mut v = json!({
        "sequence": seq,
        "length": n,
        "modified": modified,
        "formula_unmodified": formula_unmodified,
        "residue_masses_Da": res_mass,
        "n_term_delta_Da": pep.nterm,
        "c_term_delta_Da": pep.cterm,
        "neutral_mass_Da": finite_json(neutral),
        "mh_mz": finite_json(mh),
        "precursor_charge": z_pre,
        "precursor_mz": finite_json(precursor_mz),
        "precursor_error_ppm": pre_obs.map(|x| (x - precursor_mz) / precursor_mz * 1e6),
        "constants": {"proton_Da": proton, "water_Da": water, "ammonia_Da": ammonia, "carbon_monoxide_Da": co, "hydrogen_atom_Da": h},
        "series_mz": series_mz,
        "ions": ion_rows,
        "ions_total": ions.len(),
        "complement_residual_max_Da": finite_json(complement_residual),
        "matching": matching,
        "tolerance_ppm": tol_ppm,
        "series_coverage": if matching { Value::Object(cover) } else { Value::Null },
        "peaks": if matching { Value::Array(peak_rows) } else { Value::Null },
        "notes": notes,
    });
    for k in ["ions_matched", "peaks_total", "peaks_matched", "peaks_explained_fraction", "intensity_explained_fraction", "bonds_covered", "sequence_coverage", "mean_error_ppm", "rms_error_ppm", "max_abs_error_ppm", "ladder"] {
        v[k] = stats.get(k).cloned().unwrap_or(Value::Null);
    }
    v["bonds_total"] = json!(n - 1);
    done(v)
}
