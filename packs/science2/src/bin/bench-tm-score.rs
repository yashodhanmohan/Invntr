#![forbid(unsafe_code)]
//! TM-score, GDT-TS and RMSD between two structures that share residues.
//!
//! CA atoms are read from PDB or mmCIF text (or given as coordinate lists) and paired by residue
//! number. Three frames are offered:
//!   - `tm_search` (default): the rigid superposition that maximises the TM-score, found with the
//!     fragment-seeded iterative search of the TM-score program (Zhang & Skolnick 2004). It is a
//!     heuristic: the value is the best found, a lower bound of the true maximum.
//!   - `kabsch`: the least-squares (minimum RMSD) superposition of all pairs.
//!   - `none`: the coordinates as given.
//!
//! Definitions (nothing here is a table):
//!   d0(L)  = 1.24 (L - 15)^(1/3) - 1.8 Å, not below 0.5 Å (the floor of the TM-score program)
//!   TM     = (1/L) sum over pairs of 1 / (1 + (d_i/d0)^2), L = reference length
//!   GDT-TS = mean of the percentages of reference residues within 1, 2, 4 and 8 Å
//!   GDT-HA = the same with 0.5, 1, 2 and 4 Å
//!   RMSD   = sqrt(mean d_i^2) over the pairs after least-squares superposition

use bench_protocol::{Request, done, fail, out};
use bench_science::linalg::{add3, dist3, kabsch, mat3_vec};
use bench_science::pdb::parse_structure;
use serde_json::{Value, json};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::fmt::Write as _;

type V3 = [f64; 3];
type M3 = [[f64; 3]; 3];

const IDENT: M3 = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
/// Distance cutoffs of GDT-HA and GDT-TS, in Å (the definitions of the two scores).
const CUTS: [f64; 5] = [0.5, 1.0, 2.0, 4.0, 8.0];
const MAX_RES: usize = 20000;
/// Fragment starts tried per fragment length before the search thins them.
const STARTS_PER_LENGTH: usize = 300;

#[derive(Clone)]
struct Res {
    chain: String,
    num: i64,
    name: String,
    xyz: V3,
}

fn bad(msg: &str, hint: &str) -> ! {
    fail(msg, Some(hint))
}

fn first_model(text: &str) -> String {
    let mut s = String::with_capacity(text.len());
    for line in text.lines() {
        if line.starts_with("ENDMDL") {
            break;
        }
        s.push_str(line);
        s.push('\n');
    }
    s
}

fn load(req: &Request, who: &str, warnings: &mut Vec<String>) -> Vec<Res> {
    let xyz_key = format!("{who}_xyz");
    let nums_key = format!("{who}_resnums");
    let text_key = format!("{who}_text");
    let file_key = format!("{who}_file");
    let chain_key = format!("{who}_chain");
    let chain = req.str(&chain_key).unwrap_or("").trim().to_string();
    let mut res: Vec<Res> = Vec::new();

    let arr = req.inputs.get(&xyz_key).and_then(Value::as_array).filter(|a| !a.is_empty());
    if let Some(a) = arr {
        let nums = req.inputs.get(&nums_key).and_then(Value::as_array).filter(|n| !n.is_empty());
        if let Some(ns) = nums {
            if ns.len() != a.len() {
                bad(
                    &format!("{nums_key} has {} entries but {xyz_key} has {} points", ns.len(), a.len()),
                    &format!("give one residue number per point, or leave {nums_key} out to number the points 1, 2, 3, ..."),
                );
            }
        }
        for (i, p) in a.iter().enumerate() {
            let c = match p.as_array().filter(|c| c.len() == 3) {
                Some(c) => c,
                None => bad(
                    &format!("{xyz_key}[{i}] is not a list of three numbers"),
                    &format!("write {xyz_key} as [[x, y, z], ...] in Å, one CA atom per entry"),
                ),
            };
            let mut xyz = [0.0; 3];
            for k in 0..3 {
                xyz[k] = match c[k].as_f64().filter(|v| v.is_finite() && v.abs() <= 1e9) {
                    Some(v) => v,
                    None => bad(
                        &format!("{xyz_key}[{i}][{k}] is not a finite number within ±1e9 Å"),
                        &format!("write {xyz_key} as [[x, y, z], ...] with plain numbers in Å"),
                    ),
                };
            }
            let num = match nums {
                Some(ns) => match ns[i].as_i64() {
                    Some(v) => v,
                    None => bad(
                        &format!("{nums_key}[{i}] is not a whole number"),
                        &format!("write {nums_key} as whole residue numbers, e.g. [1, 2, 3]"),
                    ),
                },
                None => i as i64 + 1,
            };
            res.push(Res { chain: "A".into(), num, name: "UNK".into(), xyz });
        }
    } else {
        let has_text = req.str(&text_key).map(|s| !s.trim().is_empty()).unwrap_or(false);
        let has_file = req.str(&file_key).map(|s| !s.trim().is_empty()).unwrap_or(false);
        if !has_text && !has_file {
            bad(
                &format!("no {who} structure was given"),
                &format!("write {text_key} (PDB or mmCIF text), {file_key} (a staged file), or {xyz_key}=[[x,y,z],...] in Å"),
            );
        }
        let text = match bench_science::read_text_or_file(req, &text_key, &file_key) {
            Ok(t) => first_model(&t),
            Err(e) => bad(&format!("{who}: {e}"), &format!("check {file_key}, or paste the structure into {text_key}")),
        };
        let atoms = match parse_structure(&text) {
            Ok(a) => a,
            Err(e) => bad(
                &format!("{who}: {e}"),
                &format!("{text_key} must hold PDB ATOM records (fixed columns) or an mmCIF _atom_site loop"),
            ),
        };
        for a in atoms.iter() {
            if a.name != "CA" {
                continue;
            }
            // A calcium ion is also named CA: it sits in a HETATM record of residue CA.
            if a.is_hetatm && (a.res_name == "CA" || !a.element.eq_ignore_ascii_case("C")) {
                continue;
            }
            if !a.coord.iter().all(|v| v.is_finite()) {
                bad(
                    &format!("{who}: residue {} {} has a coordinate that is not a finite number", a.res_name, a.res_seq),
                    "remove or repair that ATOM record",
                );
            }
            res.push(Res { chain: a.chain.clone(), num: a.res_seq as i64, name: a.res_name.clone(), xyz: a.coord });
        }
        if res.is_empty() {
            bad(
                &format!("{who}: the structure has atoms but no CA atoms"),
                "this instrument compares CA traces: give a protein structure with CA atoms (atom name CA in columns 13-16)",
            );
        }
    }

    if !chain.is_empty() {
        let present: BTreeSet<String> = res.iter().map(|r| r.chain.clone()).collect();
        res.retain(|r| r.chain == chain);
        if res.is_empty() {
            let list: Vec<String> = present.into_iter().collect();
            bad(
                &format!("{chain_key} '{chain}' has no CA atoms; chains present: {}", list.join(", ")),
                &format!("write {chain_key} as one of the chains present, or leave it empty to use every chain"),
            );
        }
    }

    let mut seen: HashSet<(String, i64)> = HashSet::new();
    let before = res.len();
    res.retain(|r| seen.insert((r.chain.clone(), r.num)));
    if res.len() < before {
        warnings.push(format!(
            "{who}: {} CA atoms repeated a chain and residue number (insertion codes or further models) and were dropped; the first of each was kept",
            before - res.len()
        ));
    }
    if res.len() > MAX_RES {
        bad(
            &format!("{who} has {} residues; the limit is {MAX_RES}", res.len()),
            &format!("pick one chain with {chain_key}"),
        );
    }
    res
}

fn apply(rot: &M3, t: &V3, p: V3) -> V3 {
    add3(mat3_vec(*rot, p), *t)
}

fn distances(m: &[V3], r: &[V3], rot: &M3, t: &V3, d: &mut Vec<f64>) {
    d.clear();
    for i in 0..m.len() {
        d.push(dist3(apply(rot, t, m[i]), r[i]));
    }
}

fn tm_sum(d: &[f64], d0: f64) -> f64 {
    d.iter().map(|x| 1.0 / (1.0 + (x / d0) * (x / d0))).sum::<f64>()
}

fn counts_of(d: &[f64]) -> [usize; 5] {
    let mut c = [0usize; 5];
    for x in d {
        for k in 0..5 {
            if *x <= CUTS[k] {
                c[k] += 1;
            }
        }
    }
    c
}

struct Best {
    tm_sum: f64,
    rot: M3,
    trans: V3,
    counts: [usize; 5],
    starts: usize,
    frames: usize,
    thinned: bool,
}

/// Scores one frame: keeps it if its TM sum is the best so far, and keeps the largest number of
/// pairs seen within each GDT cutoff (each cutoff has its own best superposition).
fn consider(m: &[V3], r: &[V3], rot: &M3, t: &V3, d0: f64, dist: &mut Vec<f64>, best: &mut Best) {
    distances(m, r, rot, t, dist);
    let s = tm_sum(dist, d0);
    best.frames += 1;
    let c = counts_of(dist);
    for k in 0..5 {
        if c[k] > best.counts[k] {
            best.counts[k] = c[k];
        }
    }
    if s > best.tm_sum {
        best.tm_sum = s;
        best.rot = *rot;
        best.trans = *t;
    }
}

/// The pairs closer than `d`; if fewer than three, the cutoff grows to the third smallest distance
/// (the TM-score program grows it in 0.5 Å steps until three pairs are in).
fn select(dist: &[f64], d: f64, grow: bool, sel: &mut Vec<usize>) {
    sel.clear();
    for (i, x) in dist.iter().enumerate() {
        if *x < d {
            sel.push(i);
        }
    }
    if grow && sel.len() < 3 && dist.len() > 3 {
        let mut sorted: Vec<f64> = dist.to_vec();
        sorted.sort_by(|a, b| a.total_cmp(b));
        let third = sorted[2];
        sel.clear();
        for (i, x) in dist.iter().enumerate() {
            if *x <= third {
                sel.push(i);
            }
        }
    }
}

fn refine(m: &[V3], r: &[V3], d0: f64, cut: f64, grow: bool, strict: bool, dist: &mut Vec<f64>, sel: &mut Vec<usize>, best: &mut Best) {
    let mut sel2: Vec<usize> = Vec::new();
    let mut ms: Vec<V3> = Vec::new();
    let mut rs: Vec<V3> = Vec::new();
    for _ in 0..20 {
        if sel.len() < 3 {
            break;
        }
        ms.clear();
        rs.clear();
        for &i in sel.iter() {
            ms.push(m[i]);
            rs.push(r[i]);
        }
        let (rot, t) = match kabsch(&ms, &rs) {
            Ok((rot, t, _)) => (rot, t),
            Err(_) => break,
        };
        consider(m, r, &rot, &t, d0, dist, best);
        if strict {
            sel2.clear();
            for (i, x) in dist.iter().enumerate() {
                if *x <= cut {
                    sel2.push(i);
                }
            }
        } else {
            select(dist, cut, grow, &mut sel2);
        }
        if sel2 == *sel {
            break;
        }
        std::mem::swap(sel, &mut sel2);
    }
}

/// The search of the TM-score program: every fragment of length L, L/2, L/4, ... down to 4 seeds a
/// superposition, which is then refined by re-superposing on the pairs that came out close.
fn tm_search(m: &[V3], r: &[V3], d0: f64) -> Best {
    let n = m.len();
    let d0_search = d0.clamp(4.5, 8.0);
    let l_min = n.min(4);
    let mut lens: Vec<usize> = Vec::new();
    for i in 0..5 {
        let l = n >> i;
        if l <= l_min {
            break;
        }
        lens.push(l);
    }
    lens.push(l_min);

    let mut best = Best { tm_sum: -1.0, rot: IDENT, trans: [0.0; 3], counts: [0; 5], starts: 0, frames: 0, thinned: false };
    let mut dist: Vec<f64> = Vec::with_capacity(n);
    let mut sel: Vec<usize> = Vec::with_capacity(n);
    for &l in &lens {
        let il_max = n - l;
        let stride = (il_max + 1).div_ceil(STARTS_PER_LENGTH).max(1);
        if stride > 1 {
            best.thinned = true;
        }
        let mut starts: Vec<usize> = (0..=il_max).step_by(stride).collect();
        if starts.last().copied() != Some(il_max) {
            starts.push(il_max);
        }
        for il in starts {
            best.starts += 1;
            let (rot, t) = match kabsch(&m[il..il + l], &r[il..il + l]) {
                Ok((rot, t, _)) => (rot, t),
                Err(_) => continue,
            };
            consider(m, r, &rot, &t, d0, &mut dist, &mut best);
            select(&dist, d0_search - 1.0, true, &mut sel);
            refine(m, r, d0, d0_search + 1.0, true, false, &mut dist, &mut sel, &mut best);
        }
    }

    // One more pass per GDT cutoff, from the best TM frame: superpose on the pairs within the cutoff.
    let (rot, t) = (best.rot, best.trans);
    for &c in CUTS.iter() {
        distances(m, r, &rot, &t, &mut dist);
        sel.clear();
        for (i, x) in dist.iter().enumerate() {
            if *x <= c {
                sel.push(i);
            }
        }
        refine(m, r, d0, c, false, true, &mut dist, &mut sel, &mut best);
    }
    best
}

fn fj(x: f64) -> Value {
    bench_science::finite_json(x)
}

fn main() {
    let req = Request::read();
    let mut warnings: Vec<String> = Vec::new();

    let mode = req.str("superposition").unwrap_or("tm_search").to_string();
    if !["tm_search", "kabsch", "none"].contains(&mode.as_str()) {
        bad(
            &format!("superposition '{mode}' is not known"),
            "write superposition as \"tm_search\" (best TM-score), \"kabsch\" (least-squares) or \"none\" (coordinates as given)",
        );
    }
    let threshold = req.f64("tm_threshold").unwrap_or(0.5);
    if !(threshold.is_finite() && (0.0..=1.0).contains(&threshold)) {
        bad("tm_threshold must lie between 0 and 1", "write tm_threshold=0.5 (the usual same-fold line)");
    }

    let reference = load(&req, "reference", &mut warnings);
    let model = load(&req, "model", &mut warnings);
    let n_ref = reference.len();
    let n_model = model.len();

    // Pairing by residue number; by chain as well when either structure has several chains.
    let ref_chains: BTreeSet<&str> = reference.iter().map(|r| r.chain.as_str()).collect();
    let model_chains: BTreeSet<&str> = model.iter().map(|r| r.chain.as_str()).collect();
    let by_chain = ref_chains.len() > 1 || model_chains.len() > 1;
    let key = |r: &Res| -> (String, i64) { (if by_chain { r.chain.clone() } else { String::new() }, r.num) };
    let mut index: HashMap<(String, i64), usize> = HashMap::new();
    for (i, r) in model.iter().enumerate() {
        index.entry(key(r)).or_insert(i);
    }
    let mut pairs: Vec<(usize, usize)> = Vec::new();
    for (i, r) in reference.iter().enumerate() {
        if let Some(&j) = index.get(&key(r)) {
            pairs.push((i, j));
        }
    }
    let n = pairs.len();
    let span = |v: &[Res]| -> String {
        let lo = v.iter().map(|r| r.num).min().unwrap_or(0);
        let hi = v.iter().map(|r| r.num).max().unwrap_or(0);
        format!("{lo} to {hi}")
    };
    if n == 0 {
        bad(
            &format!(
                "no residue of the model matches a residue of the reference (reference numbers {} in chains {:?}, model numbers {} in chains {:?})",
                span(&reference),
                ref_chains,
                span(&model),
                model_chains
            ),
            "residues are paired by residue number (and by chain when a structure has several chains): renumber one structure, or pick one chain of each with reference_chain and model_chain",
        );
    }
    if n < 3 && mode != "none" {
        bad(
            &format!("only {n} residues are shared; a superposition needs at least 3"),
            "give structures with at least 3 residues in common, or write superposition=\"none\" to score the coordinates as given",
        );
    }

    let rxyz: Vec<V3> = pairs.iter().map(|&(i, _)| reference[i].xyz).collect();
    let mxyz: Vec<V3> = pairs.iter().map(|&(_, j)| model[j].xyz).collect();

    // Normalisation length and d0.
    // 0 (the default) or null: use the reference length.
    let l_norm = match req.inputs.get("norm_length").filter(|v| !v.is_null() && v.as_f64() != Some(0.0)) {
        Some(v) => match v.as_f64().filter(|x| x.is_finite() && *x >= 1.0 && x.fract() == 0.0 && *x <= 1e7) {
            Some(x) => {
                if (x as usize) < n {
                    bad(
                        &format!("norm_length {x} is below the {n} matched residues, which would let the score pass 1"),
                        &format!("write norm_length of at least {n}, or leave it out to use the reference length ({n_ref})"),
                    );
                }
                x
            }
            None => bad("norm_length must be a whole number from 1 to 1e7 (or 0)", "write norm_length=0 (or leave it out) to use the reference length"),
        },
        None => n_ref as f64,
    };
    let d0_formula = 1.24 * (l_norm - 15.0).cbrt() - 1.8;
    // 0 (the default) or null: use the formula.
    let (d0, d0_floored, d0_source) = match req.inputs.get("d0_A").filter(|v| !v.is_null() && v.as_f64() != Some(0.0)) {
        Some(v) => match v.as_f64().filter(|x| x.is_finite() && *x > 0.0 && *x <= 1000.0) {
            Some(x) => (x, false, "input"),
            None => bad("d0_A must be above 0 and at most 1000 Å (or 0)", "write d0_A=0 (or leave it out) to use d0 = 1.24 (L - 15)^(1/3) - 1.8 Å"),
        },
        None => {
            if d0_formula < 0.5 {
                (0.5, true, "floor 0.5 Å")
            } else {
                (d0_formula, false, "formula")
            }
        }
    };
    if d0_floored {
        warnings.push(format!(
            "d0 is held at 0.5 Å: the formula gives {:.3} Å for a length of {} (it is meant for chains of more than about 21 residues)",
            d0_formula, l_norm
        ));
    }

    // Least-squares frame: the RMSD reading always comes from it.
    let ls = if n >= 3 { kabsch(&mxyz, &rxyz).ok() } else { None };
    let mut dist: Vec<f64> = Vec::with_capacity(n);
    let (rmsd, tm_kabsch, dist_kabsch) = match &ls {
        Some((rot, t, _)) => {
            distances(&mxyz, &rxyz, rot, t, &mut dist);
            let ms = dist.iter().map(|d| d * d).sum::<f64>() / n as f64;
            (ms.sqrt(), tm_sum(&dist, d0) / l_norm, Some(dist.clone()))
        }
        None => (f64::NAN, f64::NAN, None),
    };
    if n < 3 {
        warnings.push("fewer than 3 shared residues: no least-squares superposition, rmsd_A is null".into());
    }

    // The scoring frame.
    let (rot, trans, counts, starts, frames) = match mode.as_str() {
        "tm_search" => {
            let b = tm_search(&mxyz, &rxyz, d0);
            if b.thinned {
                warnings.push(format!(
                    "the chain is long: fragment starts were thinned to about {STARTS_PER_LENGTH} per fragment length"
                ));
            }
            (b.rot, b.trans, b.counts, b.starts, b.frames)
        }
        "kabsch" => {
            let (rot, t, _) = ls.unwrap_or((IDENT, [0.0; 3], 0.0));
            distances(&mxyz, &rxyz, &rot, &t, &mut dist);
            (rot, t, counts_of(&dist), 1, 1)
        }
        _ => {
            distances(&mxyz, &rxyz, &IDENT, &[0.0; 3], &mut dist);
            (IDENT, [0.0; 3], counts_of(&dist), 1, 1)
        }
    };
    distances(&mxyz, &rxyz, &rot, &trans, &mut dist);
    let tm = tm_sum(&dist, d0) / l_norm;
    let rmsd_frame = (dist.iter().map(|d| d * d).sum::<f64>() / n as f64).sqrt();
    let max_d = dist.iter().cloned().fold(0.0_f64, f64::max);
    let mean_d = dist.iter().sum::<f64>() / n as f64;
    let pct: Vec<f64> = counts.iter().map(|&c| 100.0 * c as f64 / l_norm).collect();
    let gdt_ha = (pct[0] + pct[1] + pct[2] + pct[3]) / 4.0;
    let gdt_ts = (pct[1] + pct[2] + pct[3] + pct[4]) / 4.0;
    let coverage = n as f64 / n_ref as f64;
    if n < n_ref {
        warnings.push(format!(
            "the model has {n} of the {n_ref} reference residues; the missing ones count as zero in the TM-score and GDT"
        ));
    }
    if mode == "tm_search" {
        warnings.push("the TM-score and GDT come from a heuristic search over superpositions: they are the best found, not a proven maximum".into());
    }
    let above = tm >= threshold;

    // Per-residue table.
    let mut csv = String::from("chain,residue_number,residue_name,distance_A,tm_term,distance_least_squares_A\n");
    for (k, &(i, _)) in pairs.iter().enumerate() {
        let r = &reference[i];
        let term = 1.0 / (1.0 + (dist[k] / d0) * (dist[k] / d0));
        let dk = dist_kabsch.as_ref().map(|d| format!("{:.6}", d[k])).unwrap_or_default();
        let _ = writeln!(csv, "{},{},{},{:.6},{:.6},{}", r.chain, r.num, r.name, dist[k], term, dk);
    }
    if let Err(e) = std::fs::write(out("per_residue.csv"), csv) {
        bad(&format!("cannot write out/per_residue.csv: {e}"), "run again; the scratch folder was not writable");
    }
    // Share of the reference within a distance, in the scoring frame.
    let mut curve = String::from("cutoff_A,residues_within,percent_of_reference\n");
    for step in 1..=20 {
        let c = 0.5 * step as f64;
        let k = dist.iter().filter(|d| **d <= c).count();
        let _ = writeln!(curve, "{:.1},{},{:.6}", c, k, 100.0 * k as f64 / l_norm);
    }
    if let Err(e) = std::fs::write(out("distance_cutoff_curve.csv"), curve) {
        bad(&format!("cannot write out/distance_cutoff_curve.csv: {e}"), "run again; the scratch folder was not writable");
    }

    let rot_json: Vec<Vec<f64>> = rot.iter().map(|row| row.to_vec()).collect();
    done(json!({
        "tm_score": fj(tm),
        "above_threshold": above,
        "tm_threshold": threshold,
        "d0_A": fj(d0),
        "d0_source": d0_source,
        "norm_length": l_norm,
        "rmsd_A": fj(rmsd),
        "rmsd_frame_A": fj(rmsd_frame),
        "tm_score_least_squares_frame": fj(tm_kabsch),
        "gdt_ts_pct": fj(gdt_ts),
        "gdt_ha_pct": fj(gdt_ha),
        "within_0p5A_pct": fj(pct[0]),
        "within_1A_pct": fj(pct[1]),
        "within_2A_pct": fj(pct[2]),
        "within_4A_pct": fj(pct[3]),
        "within_8A_pct": fj(pct[4]),
        "n_reference": n_ref,
        "n_model": n_model,
        "n_matched": n,
        "coverage": fj(coverage),
        "max_distance_A": fj(max_d),
        "mean_distance_A": fj(mean_d),
        "rotation": rot_json,
        "translation_A": trans.to_vec(),
        "superposition": mode,
        "paired_by": if by_chain { "chain and residue number" } else { "residue number" },
        "search_starts": starts,
        "frames_scored": frames,
        "warnings": warnings,
    }))
}
