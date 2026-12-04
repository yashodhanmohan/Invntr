#![forbid(unsafe_code)]
//! Kendrick mass analysis of a peak list.
//!
//! For a repeat unit of exact mass R and an integer divisor X (1 for the classical scale):
//!   scale = round(R/X) / (R/X)            (CH2, X = 1: 14 / 14.01565)
//!   KM    = m * scale                     (the repeat unit weighs the integer P = X * round(R/X))
//!   KMD   = round(KM) - KM                (or KM - round(KM), by `convention`)
//! Members of one homologous series differ by whole repeat units, so they share KM mod P. Peaks
//! are grouped by single linkage on that remainder, taken on a circle of circumference P, which
//! keeps a series together when its defect sits at the +-0.5 rounding edge.
//!
//! Element masses come from bench_science::iupac (single IUPAC values); nothing is tabulated here.

use bench_protocol::{Request, done, fail, out};
use bench_science::iupac::{formula_masses, parse_formula};
use serde_json::{Value, json};
use std::fmt::Write as _;

const MAX_PEAKS: usize = 20_000;
const MAX_MASS_DA: f64 = 1e7;
/// Peaks listed in result.json; the csv always holds all of them.
const MAX_PEAKS_IN_RESULT: usize = 500;

fn num(x: f64) -> Value {
    if x.is_finite() { json!(x) } else { Value::Null }
}

fn opt_num(x: Option<f64>) -> Value {
    x.map(num).unwrap_or(Value::Null)
}

fn mono_mass(formula: &str, what: &str) -> f64 {
    let counts = parse_formula(formula).unwrap_or_else(|e| {
        fail(
            &format!("{what} '{formula}' is not a formula this instrument can read: {e}"),
            Some("write element symbols with counts and no brackets or charges, like C2H4O; for anything else give the mass as a number"),
        )
    });
    let (mono, _) = formula_masses(&counts).unwrap_or_else(|e| fail(&format!("{what} '{formula}': {e}"), None));
    mono
}

fn number_list(req: &Request, key: &str) -> Vec<f64> {
    match req.inputs.get(key) {
        None | Some(Value::Null) => vec![],
        Some(Value::Array(a)) => a
            .iter()
            .enumerate()
            .map(|(i, v)| {
                v.as_f64().filter(|x| x.is_finite()).unwrap_or_else(|| {
                    fail(&format!("{key}[{i}] is not a number ({v})"), Some(&format!("{key} is a list of plain numbers, like [100.1, 114.2]")))
                })
            })
            .collect(),
        Some(other) => fail(&format!("{key} must be a list of numbers, got {other}"), Some(&format!("write {key}=[100.1, 114.2]"))),
    }
}

struct Peak {
    mass: f64,
    intensity: Option<f64>,
    formula: Option<String>,
    km: f64,
    nkm: f64,
    kmd: f64,
    rem: f64,
    series: Option<usize>,
    repeat_index: Option<i64>,
    repeat_count: Option<i64>,
}

struct Series {
    members: Vec<usize>,
    length: usize,
    span: i64,
    kmd: f64,
    kmd_spread: f64,
    nominal_class: i64,
    first_mass: f64,
    last_mass: f64,
    residual: Option<f64>,
    count_min: Option<i64>,
    count_max: Option<i64>,
    end_group_match: Option<bool>,
    intensity_sum: Option<f64>,
    mn: Option<f64>,
    mw: Option<f64>,
}

fn main() {
    let req = Request::read();

    // ---- repeat unit ----------------------------------------------------------------------
    let unit_text = req.str("repeat_unit").unwrap_or("CH2").trim().to_string();
    let repeat_mass = match req.f64("repeat_mass_Da") {
        Some(m) if m.is_finite() && m > 100_000.0 => fail(&format!("repeat_mass_Da = {m} Da is above the 100000 Da limit"), Some("give the exact mass of one repeat unit, like 44.02621")),
        Some(m) if m.is_finite() && m > 0.0 => m,
        Some(m) => fail(&format!("repeat_mass_Da = {m} Da is not a positive mass"), Some("give the exact mass of one repeat unit in Da, like 44.02621, or leave it out and set repeat_unit")),
        None => {
            if unit_text.is_empty() {
                fail("no repeat unit given", Some("set repeat_unit to a formula like CH2, C2H4O or CF2, or repeat_mass_Da to its exact mass"));
            }
            mono_mass(&unit_text, "repeat_unit")
        }
    };
    if repeat_mass < 0.5 {
        fail(&format!("the repeat unit weighs {repeat_mass} Da, too light to have a nominal mass"), Some("use a repeat unit of at least 1 Da"));
    }
    let divisor = req.f64("divisor").unwrap_or(1.0);
    if !(divisor >= 1.0 && divisor.fract() == 0.0 && divisor <= 1000.0) {
        fail(&format!("divisor = {divisor} must be a whole number from 1 to 1000"), Some("use divisor=1 for the classical Kendrick scale"));
    }
    let base = repeat_mass / divisor;
    let base_nominal = base.round();
    if base_nominal < 1.0 {
        fail(
            &format!("divisor = {divisor} is too large for a {repeat_mass:.5} Da repeat unit: unit/divisor rounds to zero"),
            Some(&format!("use a divisor of at most {}", (repeat_mass * 2.0).floor().max(1.0))),
        );
    }
    let scale = base_nominal / base;
    let period = divisor * base_nominal; // Kendrick mass of one repeat unit, a whole number

    let sign = match req.str("convention").unwrap_or("nominal_minus_kendrick") {
        "nominal_minus_kendrick" => 1.0,
        "kendrick_minus_nominal" => -1.0,
        other => fail(&format!("unknown convention '{other}'"), Some("use 'nominal_minus_kendrick' (Hughey 2001) or 'kendrick_minus_nominal'")),
    };
    let tol_mda = req.f64("tolerance_mDa").unwrap_or(2.0);
    if !(tol_mda > 0.0 && tol_mda.is_finite()) {
        fail(&format!("tolerance_mDa = {tol_mda} must be above zero"), Some("use the mass accuracy of the spectrum, for example 2 (mDa)"));
    }
    let tol = tol_mda / 1000.0;
    if 2.0 * tol >= period {
        fail(
            &format!("tolerance_mDa = {tol_mda} covers the whole {period} Da repeat: every peak would fall in one series"),
            Some("use a tolerance well below half the repeat mass"),
        );
    }
    let min_len = req.f64("min_series_length").unwrap_or(3.0);
    if !(min_len >= 2.0 && min_len.fract() == 0.0) {
        fail(&format!("min_series_length = {min_len} must be a whole number of at least 2"), Some("use 3: three peaks one repeat apart"));
    }
    let min_len = min_len as usize;
    let adduct = req.f64("adduct_mass_Da").unwrap_or(0.0);
    if !adduct.is_finite() {
        fail("adduct_mass_Da is not a number", Some("use 0 for neutral masses, 22.98922 for [M+Na]+, 1.00728 for [M+H]+"));
    }
    let end_text = req.str("end_group").unwrap_or("").trim().to_string();
    let end_mass = if end_text.is_empty() { None } else { Some(mono_mass(&end_text, "end_group")) };

    // ---- peaks ----------------------------------------------------------------------------
    let mut peaks: Vec<Peak> = vec![];
    let blank = |mass: f64, formula: Option<String>| Peak {
        mass,
        intensity: None,
        formula,
        km: 0.0,
        nkm: 0.0,
        kmd: 0.0,
        rem: 0.0,
        series: None,
        repeat_index: None,
        repeat_count: None,
    };
    for (i, m) in number_list(&req, "masses").into_iter().enumerate() {
        if m <= 0.0 {
            fail(&format!("masses[{i}] = {m} Da is not a positive mass"), Some("remove it or correct it: masses are in Da and above zero"));
        }
        if m > MAX_MASS_DA {
            // above this a 64-bit float no longer resolves a mDa defect reliably after scaling
            fail(&format!("masses[{i}] = {m} Da is above the {MAX_MASS_DA} Da limit"), Some("give neutral or singly charged masses up to 1e7 Da; deconvolute multiply charged ions first"));
        }
        peaks.push(blank(m, None));
    }
    match req.inputs.get("formulas") {
        None | Some(Value::Null) => {}
        Some(Value::Array(a)) => {
            for (i, v) in a.iter().enumerate() {
                let Some(f) = v.as_str() else {
                    fail(&format!("formulas[{i}] is not text ({v})"), Some("formulas is a list of strings, like [\"C10H22\", \"C11H24\"]"))
                };
                let m = mono_mass(f, &format!("formulas[{i}]"));
                if m <= 0.0 {
                    fail(&format!("formulas[{i}] '{f}' has no mass"), Some("give a formula with at least one atom"));
                }
                peaks.push(blank(m, Some(f.trim().to_string())));
            }
        }
        Some(other) => fail(&format!("formulas must be a list of strings, got {other}"), Some("write formulas=[\"C10H22\", \"C11H24\"]")),
    }
    if peaks.is_empty() {
        fail("no peaks given", Some("pass masses=[...] in Da, or formulas=[\"C10H22\", ...], or both"));
    }
    if peaks.len() > MAX_PEAKS {
        fail(&format!("{} peaks given; the limit is {MAX_PEAKS}", peaks.len()), Some("keep the strongest peaks, or split the mass range into several runs"));
    }
    let intensities = number_list(&req, "intensities");
    let have_int = !intensities.is_empty();
    if have_int {
        if intensities.len() != peaks.len() {
            fail(
                &format!("intensities has {} values for {} peaks", intensities.len(), peaks.len()),
                Some("give one intensity per peak, masses first and then formulas, or leave intensities out"),
            );
        }
        for (i, &x) in intensities.iter().enumerate() {
            if x < 0.0 {
                fail(&format!("intensities[{i}] = {x} is negative"), Some("intensities are zero or above"));
            }
            peaks[i].intensity = Some(x);
        }
    }

    // ---- Kendrick scale -------------------------------------------------------------------
    for p in &mut peaks {
        p.km = p.mass * scale;
        p.nkm = p.km.round();
        p.kmd = sign * (p.nkm - p.km);
        p.rem = p.km.rem_euclid(period);
        if p.rem >= period {
            p.rem = 0.0;
        }
    }

    // ---- grouping: single linkage on the remainder, on a circle of circumference `period` ----
    let mut order: Vec<usize> = (0..peaks.len()).collect();
    order.sort_by(|&a, &b| peaks[a].rem.total_cmp(&peaks[b].rem).then(peaks[a].mass.total_cmp(&peaks[b].mass)));
    // each cluster: (peak index, unwrapped remainder)
    let mut clusters: Vec<Vec<(usize, f64)>> = vec![];
    for (j, &i) in order.iter().enumerate() {
        let r = peaks[i].rem;
        if j > 0 && r - peaks[order[j - 1]].rem <= tol {
            clusters.last_mut().unwrap().push((i, r));
        } else {
            clusters.push(vec![(i, r)]);
        }
    }
    if clusters.len() > 1 {
        let first_r = clusters[0][0].1;
        let last_r = clusters.last().unwrap().last().unwrap().1;
        if first_r + period - last_r <= tol {
            let tail = clusters.pop().unwrap();
            let head = &mut clusters[0];
            head.extend(tail.into_iter().map(|(i, r)| (i, r - period)));
        }
    }

    let mut series: Vec<Series> = vec![];
    for cl in &clusters {
        let mut members: Vec<(usize, f64)> = cl.clone();
        members.sort_by(|a, b| peaks[a.0].mass.total_cmp(&peaks[b.0].mass));
        let (ref_i, ref_r) = members[0];
        let ref_km = peaks[ref_i].km;
        let ks: Vec<i64> = members.iter().map(|&(i, _)| ((peaks[i].km - ref_km) / period).round() as i64).collect();
        let mut distinct = ks.clone();
        distinct.sort_unstable();
        distinct.dedup();
        if distinct.len() < min_len {
            continue;
        }
        // defects measured from the reference member, so a series astride the rounding edge
        // does not show a spread of one
        let defects: Vec<f64> = members.iter().map(|&(_, r)| peaks[ref_i].kmd - sign * (r - ref_r)).collect();
        let mean = defects.iter().sum::<f64>() / defects.len() as f64;
        let lo = defects.iter().copied().fold(f64::INFINITY, f64::min);
        let hi = defects.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        let kmd = if mean > 0.5 {
            mean - 1.0
        } else if mean < -0.5 {
            mean + 1.0
        } else {
            mean
        };

        // what is left of the lightest member after taking out whole repeat units
        let neutral_ref = peaks[ref_i].mass - adduct;
        let residual = if neutral_ref > 0.0 {
            let n0 = (neutral_ref / repeat_mass + 1e-9).floor();
            let rs: Vec<f64> = members.iter().zip(&ks).map(|(&(i, _), &k)| peaks[i].mass - adduct - (n0 + k as f64) * repeat_mass).collect();
            Some(rs.iter().sum::<f64>() / rs.len() as f64)
        } else {
            None
        };

        let (mut count_min, mut count_max, mut matched) = (None, None, None);
        if let Some(e) = end_mass {
            let mut all = true;
            let mut counts: Vec<i64> = vec![];
            for &(i, _) in &members {
                let n = (peaks[i].mass - adduct - e) / repeat_mass;
                let nr = n.round();
                if nr >= 0.0 && ((n - nr) * repeat_mass).abs() <= tol {
                    peaks[i].repeat_count = Some(nr as i64);
                    counts.push(nr as i64);
                } else {
                    all = false;
                }
            }
            matched = Some(all);
            if all {
                count_min = counts.iter().copied().min();
                count_max = counts.iter().copied().max();
            }
        }

        let (mut isum, mut mn, mut mw) = (None, None, None);
        if have_int {
            let (mut s0, mut s1, mut s2) = (0.0, 0.0, 0.0);
            for &(i, _) in &members {
                let w = peaks[i].intensity.unwrap_or(0.0);
                let m = peaks[i].mass - adduct;
                s0 += w;
                s1 += w * m;
                s2 += w * m * m;
            }
            isum = Some(s0);
            if s0 > 0.0 && s1 > 0.0 {
                mn = Some(s1 / s0);
                mw = Some(s2 / s1);
            }
        }

        let id = series.len();
        for (&(i, _), &k) in members.iter().zip(&ks) {
            peaks[i].series = Some(id);
            peaks[i].repeat_index = Some(k);
        }
        series.push(Series {
            length: distinct.len(),
            span: distinct.last().unwrap() - distinct[0] + 1,
            kmd,
            kmd_spread: hi - lo,
            nominal_class: (peaks[ref_i].nkm.rem_euclid(period)) as i64,
            first_mass: peaks[ref_i].mass,
            last_mass: peaks[members.last().unwrap().0].mass,
            residual,
            count_min,
            count_max,
            end_group_match: matched,
            intensity_sum: isum,
            mn,
            mw,
            members: members.iter().map(|m| m.0).collect(),
        });
    }

    // longest first, then lightest first; peaks follow the new numbering
    let mut rank: Vec<usize> = (0..series.len()).collect();
    rank.sort_by(|&a, &b| series[b].length.cmp(&series[a].length).then(series[a].first_mass.total_cmp(&series[b].first_mass)));
    let mut new_id = vec![0usize; series.len()];
    for (new, &old) in rank.iter().enumerate() {
        new_id[old] = new;
    }
    for p in &mut peaks {
        p.series = p.series.map(|s| new_id[s]);
    }
    let mut sorted: Vec<Option<Series>> = series.into_iter().map(Some).collect();
    let series: Vec<Series> = rank.iter().map(|&old| sorted[old].take().unwrap()).collect();

    // ---- summary --------------------------------------------------------------------------
    let assigned = peaks.iter().filter(|p| p.series.is_some()).count();
    let unassigned = peaks.len() - assigned;
    let mut separation: Option<f64> = None;
    for a in 0..series.len() {
        for b in a + 1..series.len() {
            let d = (series[a].kmd - series[b].kmd).abs();
            let d = d.min(1.0 - d);
            separation = Some(separation.map_or(d, |s: f64| s.min(d)));
        }
    }
    let mut warnings: Vec<String> = vec![];
    if unassigned > 0 && !series.is_empty() {
        warnings.push(format!("{unassigned} of {} peaks are in no series of {min_len} or more members", peaks.len()));
    }
    let gaps = series.iter().filter(|s| s.span as usize > s.length).count();
    if gaps > 0 {
        warnings.push(format!("{gaps} series have missing members (see 'missing')"));
    }
    if end_mass.is_some() {
        let off = series.iter().filter(|s| s.end_group_match == Some(false)).count();
        if off > 0 {
            warnings.push(format!("{off} series do not fit end group {end_text} with adduct {adduct} Da within {tol_mda} mDa: no repeat counts for them"));
        }
    }
    if series.is_empty() {
        warnings.push(format!("no {min_len} peaks share a Kendrick remainder within {tol_mda} mDa for this repeat unit"));
    }

    let series_json: Vec<Value> = series
        .iter()
        .enumerate()
        .map(|(n, s)| {
            json!({
                "id": format!("S{}", n + 1),
                "length": s.length,
                "peak_count": s.members.len(),
                "span": s.span,
                "missing": s.span - s.length as i64,
                "nominal_class": s.nominal_class,
                "kmd": num(s.kmd),
                "kmd_spread": num(s.kmd_spread),
                "first_mass_Da": num(s.first_mass),
                "last_mass_Da": num(s.last_mass),
                "residual_mass_Da": opt_num(s.residual),
                "repeat_count_min": s.count_min,
                "repeat_count_max": s.count_max,
                "end_group_match": s.end_group_match,
                "intensity_sum": opt_num(s.intensity_sum),
                "mn_Da": opt_num(s.mn),
                "mw_Da": opt_num(s.mw),
                "dispersity": opt_num(match (s.mn, s.mw) { (Some(a), Some(b)) => Some(b / a), _ => None }),
            })
        })
        .collect();

    let sid = |p: &Peak| p.series.map(|s| format!("S{}", s + 1));
    let peaks_json: Vec<Value> = peaks
        .iter()
        .take(MAX_PEAKS_IN_RESULT)
        .map(|p| {
            json!({
                "mass_Da": num(p.mass),
                "formula": p.formula,
                "intensity": opt_num(p.intensity),
                "kendrick_mass": num(p.km),
                "nominal_kendrick_mass": num(p.nkm),
                "kmd": num(p.kmd),
                "series": sid(p),
                "repeat_index": p.repeat_index,
                "repeat_count": p.repeat_count,
            })
        })
        .collect();

    // ---- csv ------------------------------------------------------------------------------
    let cell = |x: Option<f64>| x.filter(|v| v.is_finite()).map(|v| format!("{v}")).unwrap_or_default();
    let icell = |x: Option<i64>| x.map(|v| v.to_string()).unwrap_or_default();
    let mut csv = String::from("mass_Da,formula,intensity,kendrick_mass,nominal_kendrick_mass,kmd,series,repeat_index,repeat_count\n");
    for p in &peaks {
        let _ = writeln!(
            csv,
            "{},{},{},{},{},{},{},{},{}",
            p.mass,
            p.formula.clone().unwrap_or_default(),
            cell(p.intensity),
            p.km,
            p.nkm,
            p.kmd,
            sid(p).unwrap_or_default(),
            icell(p.repeat_index),
            icell(p.repeat_count)
        );
    }
    if let Err(e) = std::fs::write(out("peaks.csv"), csv) {
        fail(&format!("cannot write out/peaks.csv: {e}"), None);
    }
    let mut csv = String::from(
        "series,length,peak_count,span,missing,nominal_class,kmd,kmd_spread,first_mass_Da,last_mass_Da,residual_mass_Da,repeat_count_min,repeat_count_max,intensity_sum,mn_Da,mw_Da,dispersity\n",
    );
    for (n, s) in series.iter().enumerate() {
        let d = match (s.mn, s.mw) {
            (Some(a), Some(b)) => Some(b / a),
            _ => None,
        };
        let _ = writeln!(
            csv,
            "S{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{}",
            n + 1,
            s.length,
            s.members.len(),
            s.span,
            s.span - s.length as i64,
            s.nominal_class,
            s.kmd,
            s.kmd_spread,
            s.first_mass,
            s.last_mass,
            cell(s.residual),
            icell(s.count_min),
            icell(s.count_max),
            cell(s.intensity_sum),
            cell(s.mn),
            cell(s.mw),
            cell(d)
        );
    }
    if let Err(e) = std::fs::write(out("series.csv"), csv) {
        fail(&format!("cannot write out/series.csv: {e}"), None);
    }

    let kmd_min = peaks.iter().map(|p| p.kmd).fold(f64::INFINITY, f64::min);
    let kmd_max = peaks.iter().map(|p| p.kmd).fold(f64::NEG_INFINITY, f64::max);
    let top = series.first();
    done(json!({
        "repeat_unit": if req.f64("repeat_mass_Da").is_some() { Value::Null } else { json!(unit_text) },
        "repeat_exact_mass_Da": num(repeat_mass),
        "repeat_nominal_mass": num(repeat_mass.round()),
        "repeat_kendrick_mass": num(period),
        "divisor": divisor,
        "scale_factor": num(scale),
        "convention": if sign > 0.0 { "nominal_minus_kendrick" } else { "kendrick_minus_nominal" },
        "tolerance_mDa": tol_mda,
        "end_group_mass_Da": opt_num(end_mass),
        "peak_count": peaks.len(),
        "series_count": series.len(),
        "has_series": !series.is_empty(),
        "assigned_peak_count": assigned,
        "unassigned_peak_count": unassigned,
        "longest_series_length": top.map(|s| s.length).unwrap_or(0),
        "min_kmd_separation": opt_num(separation),
        "kmd_min": num(kmd_min),
        "kmd_max": num(kmd_max),
        "top_series_kmd": opt_num(top.map(|s| s.kmd)),
        "top_series_residual_mass_Da": opt_num(top.and_then(|s| s.residual)),
        "top_series_repeat_count_min": top.and_then(|s| s.count_min),
        "top_series_repeat_count_max": top.and_then(|s| s.count_max),
        "top_series_mn_Da": opt_num(top.and_then(|s| s.mn)),
        "top_series_mw_Da": opt_num(top.and_then(|s| s.mw)),
        "top_series_dispersity": opt_num(top.and_then(|s| match (s.mn, s.mw) { (Some(a), Some(b)) => Some(b / a), _ => None })),
        "series": series_json,
        "peaks": peaks_json,
        "peaks_listed": peaks.len().min(MAX_PEAKS_IN_RESULT),
        "warnings": warnings,
    }));
}
