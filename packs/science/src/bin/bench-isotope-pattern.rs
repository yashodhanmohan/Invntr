#![forbid(unsafe_code)]

use bench_protocol::{Request, done, fail};
use serde_json::{Value, json};
use std::collections::BTreeMap;

/// Isotopes of each supported element: (mass number, mass in u, representative abundance), every isotope
/// the NIST page lists with a composition, transcribed by script from
/// https://physics.nist.gov/cgi-bin/Compositions/stand_alone.pl?ele=&ascii=ascii2&isotype=all (read 2026-12-11).
/// Then the valence used for RDBE and the average (standard) atomic weight.
const TABLE: &[(&str, &[(u32, f64, f64)], i32, f64)] = &[
    ("H", &[(1, 1.00782503223, 0.999885), (2, 2.01410177812, 0.000115)], 1, 1.00794),
    ("B", &[(10, 10.01293695, 0.199), (11, 11.00930536, 0.801)], 3, 10.811),
    ("C", &[(12, 12.0, 0.9893), (13, 13.00335483507, 0.0107)], 4, 12.0107),
    ("N", &[(14, 14.00307400443, 0.99636), (15, 15.00010889888, 0.00364)], 3, 14.0067),
    ("O", &[(16, 15.99491461957, 0.99757), (17, 16.99913175650, 0.00038), (18, 17.99915961286, 0.00205)], 2, 15.9994),
    ("F", &[(19, 18.99840316273, 1.0)], 1, 18.998403163),
    ("Na", &[(23, 22.9897692820, 1.0)], 1, 22.98976928),
    ("Mg", &[(24, 23.985041697, 0.7899), (25, 24.985836976, 0.1000), (26, 25.982592968, 0.1101)], 2, 24.3050),
    ("Si", &[(28, 27.97692653465, 0.92223), (29, 28.97649466490, 0.04685), (30, 29.973770136, 0.03092)], 4, 28.0855),
    ("P", &[(31, 30.97376199842, 1.0)], 3, 30.973762),
    ("S", &[(32, 31.9720711744, 0.9499), (33, 32.9714589098, 0.0075), (34, 33.967867004, 0.0425), (36, 35.96708071, 0.0001)], 2, 32.065),
    ("Cl", &[(35, 34.968852682, 0.7576), (37, 36.965902602, 0.2424)], 1, 35.453),
    ("K", &[(39, 38.9637064864, 0.932581), (40, 39.963998166, 0.000117), (41, 40.9618252579, 0.067302)], 1, 39.0983),
    ("Ca", &[(40, 39.962590863, 0.96941), (42, 41.95861783, 0.00647), (43, 42.95876644, 0.00135), (44, 43.95548156, 0.02086), (46, 45.9536890, 0.00004), (48, 47.95252276, 0.00187)], 2, 40.078),
    ("Fe", &[(54, 53.93960899, 0.05845), (56, 55.93493633, 0.91754), (57, 56.93539284, 0.02119), (58, 57.93327443, 0.00282)], 2, 55.845),
    ("Zn", &[(64, 63.92914201, 0.4917), (66, 65.92603381, 0.2773), (67, 66.92712775, 0.0404), (68, 67.92484455, 0.1845), (70, 69.9253192, 0.0061)], 2, 65.38),
    ("Se", &[(74, 73.922475934, 0.0089), (76, 75.919213704, 0.0937), (77, 76.919914154, 0.0763), (78, 77.91730928, 0.2377), (80, 79.9165218, 0.4961), (82, 81.9166995, 0.0873)], 2, 78.971),
    ("Br", &[(79, 78.9183376, 0.5069), (81, 80.9162897, 0.4931)], 1, 79.904),
    ("I", &[(127, 126.9044719, 1.0)], 1, 126.90447),
];

struct El {
    /// (mass number, mass, abundance), lightest first.
    iso: &'static [(u32, f64, f64)],
    valence: i32,
    avg: f64,
}

impl El {
    fn lightest(&self) -> (u32, f64, f64) {
        self.iso[0]
    }
    /// The most abundant isotope: its mass is the element's monoisotopic mass.
    fn most_abundant(&self) -> (u32, f64, f64) {
        *self.iso.iter().max_by(|a, b| a.2.total_cmp(&b.2)).unwrap()
    }
}

fn el(sym: &str) -> Option<El> {
    TABLE.iter().find(|t| t.0 == sym).map(|t| El { iso: t.1, valence: t.2, avg: t.3 })
}

/// Parses a plain formula (element symbols and counts, no brackets, charges or zero counts).
fn parse(formula: &str) -> Result<BTreeMap<String, usize>, String> {
    let b = formula.trim().as_bytes();
    if b.is_empty() {
        return Err("empty formula".into());
    }
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    let mut i = 0;
    while i < b.len() {
        if !b[i].is_ascii_uppercase() {
            return Err(format!("unexpected '{}' at position {i} in formula '{formula}': write element symbols and counts only (no brackets, charges or spaces)", b[i] as char));
        }
        let s = i;
        i += 1;
        while i < b.len() && b[i].is_ascii_lowercase() {
            i += 1;
        }
        let sym = std::str::from_utf8(&b[s..i]).unwrap();
        if el(sym).is_none() {
            let known: Vec<&str> = TABLE.iter().map(|t| t.0).collect();
            return Err(format!("element '{sym}' in '{formula}' is not supported; supported: {}", known.join(", ")));
        }
        let ns = i;
        while i < b.len() && b[i].is_ascii_digit() {
            i += 1;
        }
        let n: usize = if ns == i { 1 } else { std::str::from_utf8(&b[ns..i]).unwrap().parse().map_err(|_| format!("count after '{sym}' is too large"))? };
        if n == 0 || n > 1_000_000 {
            return Err(format!("count {n} after '{sym}' must be from 1 to 1,000,000"));
        }
        *counts.entry(sym.to_string()).or_insert(0) += n;
    }
    Ok(counts)
}

fn hill(counts: &BTreeMap<String, usize>) -> String {
    let mut out = String::new();
    let mut push = |s: &str, n: usize| {
        out.push_str(s);
        if n > 1 {
            out.push_str(&n.to_string());
        }
    };
    if let Some(&c) = counts.get("C") {
        push("C", c);
        if let Some(&h) = counts.get("H") {
            push("H", h);
        }
        for (k, &v) in counts.iter().filter(|(k, _)| *k != "C" && *k != "H") {
            push(k, v);
        }
    } else {
        for (k, &v) in counts {
            push(k, v);
        }
    }
    out
}

/// A peak: (probability, probability x mean mass). Products of two independent peaks multiply
/// the probabilities and add the masses: (p1 p2, w1 p2 + p1 w2).
type Pk = (f64, f64);

/// Convolution truncated to offsets below `len`. The probabilities are summed in the same order
/// as in 0.1.2, so they are the same bits.
fn convolve(a: &[Pk], b: &[Pk], len: usize) -> Vec<Pk> {
    let n = (a.len() + b.len() - 1).min(len);
    let mut out = vec![(0.0, 0.0); n];
    for (i, &(pa, wa)) in a.iter().enumerate() {
        if pa == 0.0 {
            continue;
        }
        for (j, &(pb, wb)) in b.iter().enumerate() {
            if i + j < n {
                out[i + j].0 += pa * pb;
                out[i + j].1 += wa * pb + pa * wb;
            }
        }
    }
    out
}

fn power(base: &[Pk], mut e: usize, len: usize) -> Vec<Pk> {
    let mut res = vec![(1.0, 0.0)];
    let mut b = base.to_vec();
    while e > 0 {
        if e & 1 == 1 {
            res = convolve(&res, &b, len);
        }
        e >>= 1;
        if e > 0 {
            b = convolve(&b, &b, len);
        }
    }
    res
}

/// The envelope by nominal offset from the lightest isotopologue, offsets 0 to len - 1.
fn envelope(counts: &BTreeMap<String, usize>, len: usize) -> Vec<Pk> {
    let mut dist = vec![(1.0, 0.0)];
    for (sym, &n) in counts {
        let e = el(sym).unwrap();
        let a0 = e.lightest().0;
        let span = (e.iso.last().unwrap().0 - a0) as usize;
        let mut poly = vec![(0.0, 0.0); span + 1];
        for &(a, m, p) in e.iso {
            poly[(a - a0) as usize] = (p, p * m);
        }
        dist = convolve(&dist, &power(&poly, n, len), len);
    }
    dist
}

fn formula_mode(req: &Request, f: &str) -> ! {
    let max_peaks = match req.inputs.get("max_isotopes") {
        None | Some(Value::Null) => 5,
        Some(v) => match v.as_u64() {
            Some(k) if k <= 200 => k as usize,
            _ => fail(&format!("max_isotopes must be a whole number from 0 to 200, got {v}"), None),
        },
    };
    let counts = parse(f).unwrap_or_else(|e| fail(&e, Some("use a formula like C9H8O4")));
    let g = |s: &str| el(s).unwrap();
    let mono: f64 = counts.iter().map(|(s, &n)| g(s).most_abundant().1 * n as f64).sum();
    let avg: f64 = counts.iter().map(|(s, &n)| g(s).avg * n as f64).sum();
    let lightest: f64 = counts.iter().map(|(s, &n)| g(s).lightest().1 * n as f64).sum();
    let nominal: u64 = counts.iter().map(|(s, &n)| g(s).most_abundant().0 as u64 * n as u64).sum();
    let mono_offset: usize = counts.iter().map(|(s, &n)| (g(s).most_abundant().0 - g(s).lightest().0) as usize * n).sum();
    let full: usize = counts.iter().map(|(s, &n)| (g(s).iso.last().unwrap().0 - g(s).lightest().0) as usize * n).sum();
    // RDBE = 1 + sum n (v - 2) / 2: C and Si count 1 each, N, P and B 1/2, H, the halogens, Na
    // and K -1/2, divalent atoms 0.
    let rdbe: f64 = 1.0 + counts.iter().map(|(s, &n)| n as f64 * (g(s).valence - 2) as f64 / 2.0).sum::<f64>();

    // Work far enough past the mean that the true top of the envelope is inside: the stretch left
    // out holds less probability than the largest peak found, so no peak beyond can be larger.
    let (mut mean, mut var) = (0.0, 0.0);
    for (s, &n) in &counts {
        let e = g(s);
        let a0 = e.lightest().0 as f64;
        let m1: f64 = e.iso.iter().map(|&(a, _, p)| (a as f64 - a0) * p).sum();
        let m2: f64 = e.iso.iter().map(|&(a, _, p)| (a as f64 - a0).powi(2) * p).sum();
        mean += n as f64 * m1;
        var += n as f64 * (m2 - m1 * m1);
    }
    let mut len = ((mean + 40.0 * var.sqrt() + 50.0).ceil() as usize).max(max_peaks + 1).min(full + 1);
    let dist = loop {
        if len > 40_000 {
            fail("the isotope envelope of this formula is too wide to compute (more than 40,000 nominal masses)", None);
        }
        let d = envelope(&counts, len);
        let top = d.iter().map(|p| p.0).fold(0.0_f64, f64::max);
        let tail = 1.0 - d.iter().map(|p| p.0).sum::<f64>();
        if len > full || tail < top {
            break d;
        }
        len = (2 * len).min(full + 1);
        if len == full + 1 {
            break envelope(&counts, len);
        }
    };
    let (top_k, top_p) = dist.iter().enumerate().fold((0, 0.0_f64), |b, (k, p)| if p.0 > b.1 { (k, p.0) } else { b });
    let rel: Vec<f64> = dist.iter().map(|p| if top_p > 0.0 { p.0 / top_p * 100.0 } else { 0.0 }).collect();
    let shown = dist.len().min(max_peaks + 1);
    let peaks: Vec<Value> = dist[..shown]
        .iter()
        .enumerate()
        .map(|(k, &(p, w))| {
            json!({
                "offset": k,
                "mass_Da": if p > 0.0 { Some(w / p) } else { None },
                "approx_mass_Da": lightest + k as f64 * 1.003355,
                "probability": p,
                "rel_intensity_pct": rel[k],
            })
        })
        .collect();
    done(json!({
        "formula": hill(&counts),
        "exact_mass_Da": mono,
        "avg_mass_Da": avg,
        "rdbe": rdbe,
        "nominal_mass": nominal,
        "nitrogen_rule_even_nominal": nominal % 2 == 0,
        "monoisotopic_offset": mono_offset,
        "most_abundant_offset": top_k,
        "m0_rel_pct": rel.first().copied().unwrap_or(0.0),
        "m1_rel_pct": rel.get(1).copied().unwrap_or(0.0),
        "m2_rel_pct": rel.get(2).copied().unwrap_or(0.0),
        "isotopes": peaks,
    }))
}

fn target_mode(req: &Request, target: f64) -> ! {
    if !(target.is_finite() && target > 0.0 && target <= 1500.0) {
        fail(&format!("target_mass must be above 0 and at most 1500 Da, got {target}"), None);
    }
    let tol_ppm = match req.inputs.get("tol_ppm") {
        None | Some(Value::Null) => 10.0,
        Some(v) => match v.as_f64() {
            Some(t) if t.is_finite() && t > 0.0 && t <= 1000.0 => t,
            _ => fail(&format!("tol_ppm must be above 0 and at most 1000, got {v}"), None),
        },
    };
    let tol_da = target * tol_ppm * 1e-6;
    let mc = 12.0_f64;
    let mh = 1.00782503223_f64;
    let mn = 14.00307400443_f64;
    let mo = 15.99491461957_f64;
    // Every C_c H_h N_n O_o with c >= 1 inside the window (0.1.2 stopped at 40 C, 12 O, 8 N and
    // tried only the nearest H count).
    let mut hits: Vec<(f64, [usize; 4], f64)> = Vec::new();
    let max_c = ((target + tol_da) / mc).floor() as usize;
    for c in 1..=max_c {
        let rem_c = target + tol_da - c as f64 * mc;
        for o in 0..=((rem_c / mo).floor() as usize) {
            let rem_o = rem_c - o as f64 * mo;
            for n in 0..=((rem_o / mn).floor() as usize) {
                let rest = target - (c as f64 * mc + o as f64 * mo + n as f64 * mn);
                let h_lo = ((rest - tol_da) / mh).ceil().max(0.0) as usize;
                let h_hi = ((rest + tol_da) / mh).floor();
                if h_hi < 0.0 {
                    continue;
                }
                for h in h_lo..=(h_hi as usize) {
                    let m = c as f64 * mc + h as f64 * mh + n as f64 * mn + o as f64 * mo;
                    let err = m - target;
                    // A whole RDBE of 0 or more: c - h/2 + n/2 + 1, i.e. h + n even, h <= 2c + n + 2.
                    if err.abs() <= tol_da && (h + n) % 2 == 0 && h <= 2 * c + n + 2 {
                        hits.push((err / target * 1e6, [c, h, n, o], m));
                    }
                }
            }
        }
    }
    hits.sort_by(|a, b| a.0.abs().total_cmp(&b.0.abs()).then(a.1.cmp(&b.1)));
    let total = hits.len();
    let listed: Vec<Value> = hits
        .iter()
        .take(20)
        .map(|(ppm, [c, h, n, o], m)| {
            let mut counts = BTreeMap::new();
            counts.insert("C".to_string(), *c);
            for (s, k) in [("H", *h), ("N", *n), ("O", *o)] {
                if k > 0 {
                    counts.insert(s.to_string(), k);
                }
            }
            json!({
                "formula": hill(&counts),
                "exact_mass_Da": m,
                "ppm_error": ppm,
                "rdbe": *c as f64 - *h as f64 / 2.0 + *n as f64 / 2.0 + 1.0,
            })
        })
        .collect();
    done(json!({
        "target_mass_Da": target,
        "candidate_count": total,
        "candidates_listed": listed.len(),
        "top_formula": listed.first().and_then(|h| h["formula"].as_str()),
        "candidates": listed,
    }))
}

fn main() {
    let req = Request::read();
    let formula = req.str("formula").filter(|s| !s.trim().is_empty());
    let target = req.inputs.get("target_mass").filter(|v| !v.is_null());
    match (formula, target) {
        (Some(_), Some(_)) => fail("give formula or target_mass, not both", None),
        (Some(f), None) => formula_mode(&req, f),
        (None, Some(t)) => target_mode(&req, t.as_f64().unwrap_or_else(|| fail(&format!("target_mass must be a number, got {t}"), None))),
        (None, None) => fail("provide either 'formula' or 'target_mass'", Some("e.g. formula=\"C9H8O4\" or target_mass=180.042259")),
    }
}
