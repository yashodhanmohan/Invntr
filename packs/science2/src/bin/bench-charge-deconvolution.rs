#![forbid(unsafe_code)]
//! Electrospray charge-state deconvolution.
//!
//! A molecule of neutral mass M carrying z charge carriers of mass m_c shows at
//!   positive mode  m/z = (M + z m_c) / z        negative mode  m/z = (M - z m_c) / z
//! so x = m/z -/+ m_c = M / z for every peak of the envelope.
//!
//! `deconvolute`: two peaks of the same molecule with charges z and z + k give
//!   z = k x2 / (x1 - x2)   (x1 > x2; k = 1 is the adjacent-peak rule of Mann, Meng and Fenn 1989).
//! Every pair of peaks proposes masses that way (k = 1..4); each proposal is scored first by how
//! many peaks land on an integer charge (within `tol_ppm`) next to another taken charge, then by
//! how many land at all. A multiple k M explains the same peaks with charges k apart and may catch
//! a stray peak by chance; counting consecutive charges first keeps it out. Among equals the
//! smallest mass wins (2M with doubled charges fits the same peaks and is never the answer).
//! The mass is then the mean of z x over the assigned peaks (weighted by intensity when given)
//! and its spread their standard deviation. Peaks that fit no charge are listed, not dropped
//! silently.
//!
//! `predict`: the m/z of every charge from z_from to z_to for a given mass.

use bench_protocol::{Request, done, fail, out};
use bench_science::finite_json;
use serde_json::{Value, json};
use std::fmt::Write as _;

/// Proton mass in Da (CODATA 2018: 1.007 276 466 621 u). The default charge carrier.
const PROTON_MASS_DA: f64 = 1.007276466621;
/// Largest charge gap between two peaks that may propose a mass.
const MAX_GAP: i64 = 4;
const MAX_PEAKS: usize = 300;

fn numbers(req: &Request, key: &str) -> Option<Vec<f64>> {
    let v = req.inputs.get(key)?;
    if v.is_null() {
        return None;
    }
    let Some(a) = v.as_array() else {
        fail(&format!("'{key}' must be a list of numbers"), Some(&format!("write {key}='[1696.157, 1542.053, 1413.632]'")));
    };
    let mut xs = Vec::with_capacity(a.len());
    for (i, x) in a.iter().enumerate() {
        match x.as_f64() {
            Some(f) if f.is_finite() => xs.push(f),
            _ => fail(&format!("'{key}' entry {} is not a finite number", i + 1), Some(&format!("give every entry of '{key}' as a plain number"))),
        }
    }
    Some(xs)
}

fn integer(req: &Request, key: &str, default: i64, lo: i64, hi: i64) -> i64 {
    let Some(v) = req.inputs.get(key).filter(|v| !v.is_null()) else { return default };
    let z = match v.as_f64() {
        Some(f) if f.is_finite() && f.fract() == 0.0 => f as i64,
        _ => fail(&format!("'{key}' must be a whole number"), Some(&format!("write {key}={default}"))),
    };
    if z < lo || z > hi {
        fail(&format!("'{key}' = {z} is outside {lo} to {hi}"), Some(&format!("give '{key}' between {lo} and {hi}")));
    }
    z
}

/// Charge of each peak for a trial mass: the nearest integer to mass / x, kept when it is inside
/// the allowed range and the predicted m/z is within `tol` (relative). When two peaks claim the
/// same charge the closer one keeps it.
fn assign(mass: f64, x: &[f64], mz: &[f64], shift: f64, tol: f64, z_lo: i64, z_hi: i64) -> Vec<Option<i64>> {
    let mut z: Vec<Option<i64>> = vec![None; x.len()];
    let mut err = vec![f64::INFINITY; x.len()];
    for p in 0..x.len() {
        let zr = (mass / x[p]).round();
        if !zr.is_finite() || zr < z_lo as f64 || zr > z_hi as f64 {
            continue;
        }
        let pred = mass / zr + shift;
        let e = ((mz[p] - pred) / pred).abs();
        if e <= tol {
            z[p] = Some(zr as i64);
            err[p] = e;
        }
    }
    for p in 0..x.len() {
        for q in (p + 1)..x.len() {
            if z[p].is_some() && z[p] == z[q] {
                if err[p] <= err[q] {
                    z[q] = None;
                } else {
                    z[p] = None;
                }
            }
        }
    }
    z
}

/// Root mean square of the relative m/z error (in ppm) over the assigned peaks.
fn rms_ppm(mass: f64, z: &[Option<i64>], mz: &[f64], shift: f64) -> f64 {
    let mut s = 0.0;
    let mut n = 0.0;
    for p in 0..z.len() {
        if let Some(zp) = z[p] {
            let pred = mass / zp as f64 + shift;
            s += ((mz[p] - pred) / pred * 1e6).powi(2);
            n += 1.0;
        }
    }
    if n > 0.0 { (s / n).sqrt() } else { f64::INFINITY }
}

/// Weighted mean of z x over the assigned peaks, with the normalised weights used.
fn consensus(z: &[Option<i64>], x: &[f64], w: &[f64]) -> Option<(f64, Vec<(usize, f64, f64)>)> {
    let mut rows: Vec<(usize, f64, f64)> = vec![];
    for p in 0..z.len() {
        if let Some(zp) = z[p] {
            rows.push((p, zp as f64 * x[p], w[p]));
        }
    }
    let mut wsum: f64 = rows.iter().map(|r| r.2).sum();
    if rows.is_empty() {
        return None;
    }
    if wsum <= 0.0 {
        // Every assigned peak has zero intensity: fall back to equal weights.
        for r in rows.iter_mut() {
            r.2 = 1.0;
        }
        wsum = rows.len() as f64;
    }
    for r in rows.iter_mut() {
        r.2 /= wsum;
    }
    let mean = rows.iter().map(|r| r.1 * r.2).sum();
    Some((mean, rows))
}

fn gcd(a: i64, b: i64) -> i64 {
    if b == 0 { a.abs() } else { gcd(b, a % b) }
}

fn predict(req: &Request, carrier: f64, sign: f64, polarity: &str) -> ! {
    let Some(mass) = req.f64("mass_Da") else {
        fail("mode 'predict' needs 'mass_Da', the neutral mass", Some("write mass_Da=16951.5 z_from=10 z_to=20"));
    };
    if !mass.is_finite() || mass <= 0.0 || mass > 1e9 {
        fail(&format!("'mass_Da' = {mass} must be above 0 and at most 1e9 Da"), Some("write mass_Da=16951.5"));
    }
    let z_from = integer(req, "z_from", 1, 1, 1000);
    let z_to = integer(req, "z_to", z_from, 1, 1000);
    if z_to < z_from {
        fail(&format!("'z_to' = {z_to} is below 'z_from' = {z_from}"), Some("give z_from as the lowest charge and z_to as the highest"));
    }
    let shift = sign * carrier;
    let mut rows = vec![];
    let mut csv = String::from("z,mz\n");
    for z in z_from..=z_to {
        let mz = mass / z as f64 + shift;
        if mz <= 0.0 {
            fail(
                &format!("charge {z} gives m/z = {mz:.4}, not above 0: the molecule cannot lose {z} carriers of {carrier} Da"),
                Some("lower z_to, or check 'carrier_mass_Da' and 'polarity'"),
            );
        }
        let _ = writeln!(csv, "{z},{mz:.6}");
        rows.push(json!({"name": format!("z = {z}"), "z": z, "mz": mz}));
    }
    let mz_highest = mass / z_from as f64 + shift;
    let mz_lowest = mass / z_to as f64 + shift;
    // Gap between the two most highly charged (closest) peaks.
    let spacing = if z_to > z_from { finite_json(mass / (z_to - 1) as f64 - mass / z_to as f64) } else { Value::Null };
    if let Err(e) = std::fs::write(out("envelope.csv"), csv) {
        fail(&format!("cannot write out/envelope.csv: {e}"), None);
    }
    done(json!({
        "mode": "predict",
        "polarity": polarity,
        "carrier_mass_Da": carrier,
        "mass_Da": mass,
        "z_lowest": z_from,
        "z_highest": z_to,
        "n_charges": z_to - z_from + 1,
        "mz_highest": mz_highest,
        "mz_lowest": mz_lowest,
        "mz_spacing_min": spacing,
        "envelope": rows,
        "warnings": Vec::<String>::new(),
    }))
}

fn main() {
    let req = Request::read();
    // A given input of the wrong JSON type is an error, not a silent default.
    for (key, want, eg) in [
        ("mode", "a text", "mode='\"predict\"'"),
        ("polarity", "a text", "polarity='\"negative\"'"),
        ("carrier_mass_Da", "a number", "carrier_mass_Da=22.989218"),
        ("tol_ppm", "a number", "tol_ppm=200"),
        ("mass_Da", "a number", "mass_Da=16951.5"),
    ] {
        if let Some(v) = req.inputs.get(key).filter(|v| !v.is_null()) {
            let ok = if want == "a text" { v.is_string() } else { v.is_number() };
            if !ok {
                fail(&format!("'{key}' must be {want}, got {v}"), Some(&format!("write {eg}")));
            }
        }
    }
    let mode = req.str("mode").unwrap_or("deconvolute");
    let polarity = req.str("polarity").unwrap_or("positive");
    let sign = match polarity {
        "positive" => 1.0,
        "negative" => -1.0,
        other => fail(&format!("unknown polarity '{other}'"), Some("use 'positive' ([M+zH]z+) or 'negative' ([M-zH]z-)")),
    };
    let carrier = req.f64("carrier_mass_Da").unwrap_or(PROTON_MASS_DA);
    if !carrier.is_finite() || !(0.0..=500.0).contains(&carrier) {
        fail(&format!("'carrier_mass_Da' = {carrier} must be from 0 to 500 Da"), Some("leave it out for the proton (1.007276466621 Da), or give the cation mass, e.g. 22.989218 for Na+"));
    }
    match mode {
        "deconvolute" => {}
        "predict" => predict(&req, carrier, sign, polarity),
        other => fail(&format!("unknown mode '{other}'"), Some("use 'deconvolute' (peaks to mass) or 'predict' (mass to peaks)")),
    }

    // ---- deconvolute ----
    let Some(mz) = numbers(&req, "mz") else {
        fail("mode 'deconvolute' needs 'mz', the list of peak m/z values", Some("write mz='[1696.157, 1542.053, 1413.632]'"));
    };
    let n = mz.len();
    if n < 2 {
        fail(&format!("'mz' has {n} peak(s); one peak cannot fix a charge"), Some("give at least two peaks of the same envelope"));
    }
    if n > MAX_PEAKS {
        fail(&format!("'mz' has {n} peaks, more than {MAX_PEAKS}"), Some("pick the peaks first (centroids of one envelope), not the raw profile"));
    }
    let shift = sign * carrier;
    // x = M / z for every peak.
    let x: Vec<f64> = mz.iter().map(|m| m - shift).collect();
    for p in 0..n {
        if mz[p] <= 0.0 || x[p] <= 0.0 {
            fail(
                &format!("'mz' entry {} = {} leaves no mass after taking off the charge carrier ({carrier} Da)", p + 1, mz[p]),
                Some("give m/z values above the carrier mass, or check 'carrier_mass_Da'"),
            );
        }
    }
    let intensity = numbers(&req, "intensity");
    if let Some(w) = &intensity {
        if w.len() != n {
            fail(&format!("'intensity' has {} entries but 'mz' has {n}", w.len()), Some("give one intensity per peak, in the same order, or leave 'intensity' out"));
        }
        if let Some(p) = w.iter().position(|v| *v < 0.0) {
            fail(&format!("'intensity' entry {} = {} is negative", p + 1, w[p]), Some("give intensities of zero or more"));
        }
        if w.iter().sum::<f64>() <= 0.0 {
            fail("every 'intensity' is zero", Some("give the peak heights or areas, or leave 'intensity' out for equal weights"));
        }
    }
    let w: Vec<f64> = intensity.clone().unwrap_or_else(|| vec![1.0; n]);
    let tol_ppm = req.f64("tol_ppm").unwrap_or(200.0);
    if !tol_ppm.is_finite() || tol_ppm <= 0.0 || tol_ppm > 5000.0 {
        fail(&format!("'tol_ppm' = {tol_ppm} must be above 0 and at most 5000 ppm"), Some("write tol_ppm=200 for a unit-resolution instrument, tol_ppm=20 for a high-resolution one"));
    }
    let tol = tol_ppm * 1e-6;
    let z_lo = integer(&req, "z_min", 1, 1, 1000);
    let z_hi = integer(&req, "z_max", 100, 1, 1000);
    if z_hi < z_lo {
        fail(&format!("'z_max' = {z_hi} is below 'z_min' = {z_lo}"), Some("give z_min as the lowest charge allowed and z_max as the highest"));
    }

    // Every pair proposes masses; score each by the peaks it explains.
    let mut cands: Vec<(usize, f64, f64)> = vec![]; // (score, mass, rms ppm)
    for i in 0..n {
        for j in 0..n {
            let d = x[i] - x[j];
            if d <= 0.0 {
                continue;
            }
            let ratio = x[j] / d; // charge of peak i per unit of charge gap
            for k in 1..=MAX_GAP {
                let zi = (k as f64 * ratio).round();
                if !zi.is_finite() || zi < z_lo as f64 || zi > z_hi as f64 {
                    continue;
                }
                let mass = zi * x[i];
                let z = assign(mass, &x, &mz, shift, tol, z_lo, z_hi);
                let count = z.iter().flatten().count();
                if count >= 2 {
                    // An envelope is a series of consecutive charges. A multiple k M of the true
                    // mass also explains every peak (charges k z) and can catch a stray peak by
                    // chance, but its charges are k apart. So the score counts first the peaks
                    // whose charge z - 1 or z + 1 is also taken, then all assigned peaks.
                    let taken: Vec<i64> = z.iter().flatten().copied().collect();
                    let series = taken.iter().filter(|c| taken.contains(&(**c - 1)) || taken.contains(&(**c + 1))).count();
                    cands.push((series * (MAX_PEAKS + 1) + count, mass, rms_ppm(mass, &z, &mz, shift)));
                }
            }
        }
    }
    let Some(best_count) = cands.iter().map(|c| c.0).max() else {
        fail(
            &format!("no mass puts two or more peaks on whole charges between {z_lo} and {z_hi} within {tol_ppm} ppm"),
            Some("raise tol_ppm or z_max, or check 'polarity' and 'carrier_mass_Da'; the peaks may not belong to one molecule"),
        );
    };
    let lowest = cands.iter().filter(|c| c.0 == best_count).map(|c| c.1).fold(f64::INFINITY, f64::min);
    let window = lowest * (1.0 + 2.0 * tol);
    let mut mass = lowest;
    let mut best_rms = f64::INFINITY;
    for c in cands.iter().filter(|c| c.0 == best_count && c.1 <= window) {
        if c.2 < best_rms {
            best_rms = c.2;
            mass = c.1;
        }
    }

    // Refine: mean of z x over the assigned peaks, then assign again, until nothing moves.
    let mut z = assign(mass, &x, &mz, shift, tol, z_lo, z_hi);
    for _ in 0..20 {
        let Some((mean, _)) = consensus(&z, &x, &w) else { break };
        let z_new = assign(mean, &x, &mz, shift, tol, z_lo, z_hi);
        if z_new == z {
            break;
        }
        if z_new.iter().flatten().count() < 2 {
            break; // keep the last assignment that still explains two peaks
        }
        z = z_new;
    }
    let Some((mean, rows)) = consensus(&z, &x, &w) else {
        fail("no peak could be assigned a charge", Some("raise tol_ppm or z_max"));
    };
    mass = mean;
    let n_assigned = rows.len();
    if n_assigned < 2 {
        fail("fewer than two peaks agree on a mass", Some("raise tol_ppm or z_max, or check that the peaks belong to one envelope"));
    }

    // Spread of the per-peak masses z x about the mean. With normalised weights w the unbiased
    // variance is sum w (m - mean)^2 / (1 - sum w^2); equal weights make it the sample variance.
    let sum_w2: f64 = rows.iter().map(|r| r.2 * r.2).sum();
    let ss: f64 = rows.iter().map(|r| r.2 * (r.1 - mass).powi(2)).sum();
    let sd = if 1.0 - sum_w2 > 1e-12 { (ss / (1.0 - sum_w2)).sqrt() } else { f64::NAN };
    let sem = sd * sum_w2.sqrt();

    let charges: Vec<i64> = z.iter().flatten().copied().collect();
    let z_lowest = charges.iter().copied().min().unwrap_or(0);
    let z_highest = charges.iter().copied().max().unwrap_or(0);
    let consecutive = (z_highest - z_lowest + 1) as usize == n_assigned;
    let common = charges.iter().fold(0, |g, c| gcd(g, *c));

    // The adjacent-peak rule on the two assigned peaks of highest m/z with charges z and z + 1.
    let mut order: Vec<usize> = (0..n).filter(|p| z[*p].is_some()).collect();
    order.sort_by(|a, b| mz[*b].total_cmp(&mz[*a]));
    let mut pair_z_raw = f64::NAN;
    let mut pair_z = Value::Null;
    for wnd in order.windows(2) {
        let (a, b) = (wnd[0], wnd[1]);
        if let (Some(za), Some(zb)) = (z[a], z[b]) {
            if zb == za + 1 && x[a] > x[b] {
                pair_z_raw = x[b] / (x[a] - x[b]);
                pair_z = json!(za);
                break;
            }
        }
    }

    let mut peaks = vec![];
    let mut csv = String::from("peak,mz,intensity,z,mass_Da,mz_predicted,error_ppm,assigned\n");
    let mut unassigned = vec![];
    let mut max_err = 0.0_f64;
    let mut sq = 0.0;
    for p in 0..n {
        let inten = intensity.as_ref().map(|v| v[p]);
        let inten_txt = inten.map(|v| format!("{v}")).unwrap_or_default();
        match z[p] {
            Some(zp) => {
                let pred = mass / zp as f64 + shift;
                let err = (mz[p] - pred) / pred * 1e6;
                let m_p = zp as f64 * x[p];
                max_err = max_err.max(err.abs());
                sq += err * err;
                let _ = writeln!(csv, "{},{},{inten_txt},{zp},{m_p:.6},{pred:.6},{err:.4},true", p + 1, mz[p]);
                peaks.push(json!({"name": format!("m/z {}", mz[p]), "mz": mz[p], "intensity": inten, "z": zp, "mass_Da": m_p, "mz_predicted": pred, "error_ppm": finite_json(err), "assigned": true}));
            }
            None => {
                // Nearest charge and how far off it is, so the reader sees why it was left out.
                let zr = (mass / x[p]).round().clamp(z_lo as f64, z_hi as f64);
                let pred = mass / zr + shift;
                let err = (mz[p] - pred) / pred * 1e6;
                unassigned.push(mz[p]);
                let _ = writeln!(csv, "{},{},{inten_txt},,,{pred:.6},{err:.4},false", p + 1, mz[p]);
                peaks.push(json!({"name": format!("m/z {}", mz[p]), "mz": mz[p], "intensity": inten, "z": Value::Null, "mass_Da": Value::Null, "mz_predicted": pred, "error_ppm": finite_json(err), "assigned": false, "nearest_z": zr as i64}));
            }
        }
    }
    let rms = (sq / n_assigned as f64).sqrt();

    // The envelope the mass predicts over the charges seen, next to what was observed.
    let mut env = String::from("z,mz_predicted,mz_observed,intensity\n");
    for zc in z_lowest..=z_highest {
        let pred = mass / zc as f64 + shift;
        let seen = (0..n).find(|p| z[*p] == Some(zc));
        let obs = seen.map(|p| format!("{}", mz[p])).unwrap_or_default();
        let inten = seen.and_then(|p| intensity.as_ref().map(|v| format!("{}", v[p]))).unwrap_or_default();
        let _ = writeln!(env, "{zc},{pred:.6},{obs},{inten}");
    }
    for (name, text) in [("peaks.csv", &csv), ("envelope.csv", &env)] {
        if let Err(e) = std::fs::write(out(name), text) {
            fail(&format!("cannot write out/{name}: {e}"), None);
        }
    }

    let mut warnings: Vec<String> = vec![];
    if !unassigned.is_empty() {
        let list: Vec<String> = unassigned.iter().map(|m| format!("{m}")).collect();
        warnings.push(format!("{} of {n} peaks fit no charge within {tol_ppm} ppm and were left out of the mass: m/z {}", unassigned.len(), list.join(", ")));
    }
    if !consecutive {
        warnings.push(format!("charges {z_lowest} to {z_highest} are not all present ({n_assigned} peaks): a smaller mass with fewer charges cannot be ruled out by counting alone"));
    }
    if common > 1 {
        warnings.push(format!("every assigned charge is a multiple of {common}: the mass may be {common} times smaller"));
    }
    if n_assigned == 2 {
        warnings.push("only two peaks carry the mass: the spread is from two values and the charge rests on one spacing".to_string());
    }
    if z_highest == z_hi {
        warnings.push(format!("the highest charge sits on the limit z_max = {z_hi}: raise z_max and run again to check the mass is not a multiple"));
    }

    done(json!({
        "mode": "deconvolute",
        "polarity": polarity,
        "carrier_mass_Da": carrier,
        "mass_Da": mass,
        "mass_sd_Da": finite_json(sd),
        "mass_sem_Da": finite_json(sem),
        "mass_sd_ppm": finite_json(sd / mass * 1e6),
        "z_lowest": z_lowest,
        "z_highest": z_highest,
        "n_peaks": n,
        "n_assigned": n_assigned,
        "n_unassigned": n - n_assigned,
        "all_assigned": n_assigned == n,
        "charges_consecutive": consecutive,
        "pair_z": pair_z,
        "pair_z_raw": finite_json(pair_z_raw),
        "max_error_ppm": finite_json(max_err),
        "rms_error_ppm": finite_json(rms),
        "charges": z.iter().map(|c| c.map(Value::from).unwrap_or(Value::Null)).collect::<Vec<Value>>(),
        "unassigned_mz": unassigned,
        "peaks": peaks,
        "weighted_by_intensity": intensity.is_some(),
        "warnings": warnings,
    }))
}
