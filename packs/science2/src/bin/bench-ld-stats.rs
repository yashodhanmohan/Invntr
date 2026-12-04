#![forbid(unsafe_code)]
//! Linkage disequilibrium between two biallelic loci (alleles A/a and B/b).
//!
//! Data: either the four haplotype counts (phased chromosomes) or the 3x3 table of unphased
//! genotype counts. In the second case only the double heterozygote Aa Bb is phase-ambiguous;
//! the haplotype frequencies are the maximum-likelihood ones under random mating, found by EM
//! (gene counting) over the number of double heterozygotes that are cis (AB/ab).
//!
//! Readings: D = p_AB p_ab - p_Ab p_aB (= p_AB - p_A p_B), Lewontin's D' = D / D_max,
//! r = D / sqrt(p_A (1 - p_A) p_B (1 - p_B)), r^2, chi-square = n r^2 on one degree of freedom
//! with its tail probability erfc(sqrt(chi^2 / 2)), and the decay D_t = D_0 (1 - c)^t under
//! random mating with recombination fraction c (no selection, no drift, no mutation).
//!
//! No tables: everything is computed from the counts.

use bench_protocol::{Request, done, fail, out};
use bench_science::finite_json;
use serde_json::{Value, json};
use std::fmt::Write as _;

const MAX_COUNT: f64 = 1.0e12;
const MAX_GENERATIONS: f64 = 1.0e6;
const HAP_NAMES: [&str; 4] = ["AB", "Ab", "aB", "ab"];
const HAP_HINT: &str = "write n_AB=30 n_Ab=20 n_aB=20 n_ab=30 (chromosomes carrying each haplotype)";
const GENO_HINT: &str = "write genotype_counts='[[AABB,AABb,AAbb],[AaBB,AaBb,Aabb],[aaBB,aaBb,aabb]]': nine counts of individuals, rows AA, Aa, aa and columns BB, Bb, bb";

/// Complementary error function for z >= 0: the Maclaurin series of erf below 2, the
/// continued fraction of erfc above.
fn erfc(z: f64) -> f64 {
    let sqrt_pi = std::f64::consts::PI.sqrt();
    if z < 2.0 {
        let z2 = z * z;
        let mut term = z;
        let mut sum = z;
        for n in 1..400 {
            term *= -z2 / n as f64;
            let add = term / (2 * n + 1) as f64;
            sum += add;
            if add.abs() <= 1e-18 * sum.abs() {
                break;
            }
        }
        (1.0 - 2.0 / sqrt_pi * sum).max(0.0)
    } else {
        // erfc(z) = exp(-z^2)/sqrt(pi) * 1/(z + (1/2)/(z + (2/2)/(z + (3/2)/(z + ...))))
        let mut f = z;
        for k in (1..=400).rev() {
            f = z + (k as f64 * 0.5) / f;
        }
        (-z * z).exp() / (sqrt_pi * f)
    }
}

/// One haplotype count, if given.
fn count(req: &Request, key: &str) -> Option<f64> {
    match req.inputs.get(key) {
        None | Some(Value::Null) => None,
        Some(v) => match v.as_f64() {
            Some(x) if x.is_finite() && (0.0..=MAX_COUNT).contains(&x) => Some(x),
            _ => fail(&format!("'{key}' must be a count between 0 and 1e12, got {v}"), Some(HAP_HINT)),
        },
    }
}

fn genotype_table(v: &Value) -> [[f64; 3]; 3] {
    let rows = v
        .as_array()
        .filter(|r| r.len() == 3)
        .unwrap_or_else(|| fail("'genotype_counts' must have 3 rows (AA, Aa, aa)", Some(GENO_HINT)));
    let mut g = [[0.0; 3]; 3];
    for i in 0..3 {
        let row = rows[i]
            .as_array()
            .filter(|r| r.len() == 3)
            .unwrap_or_else(|| fail(&format!("row {} of 'genotype_counts' must have 3 counts (BB, Bb, bb)", i + 1), Some(GENO_HINT)));
        for j in 0..3 {
            match row[j].as_f64() {
                Some(x) if x.is_finite() && (0.0..=MAX_COUNT).contains(&x) => g[i][j] = x,
                _ => fail(
                    &format!("'genotype_counts' row {} column {} must be a count between 0 and 1e12, got {}", i + 1, j + 1, row[j]),
                    Some(GENO_HINT),
                ),
            }
        }
    }
    g
}

/// Log-likelihood of the genotype table for haplotype frequencies h (AB, Ab, aB, ab) under
/// random union of haplotypes, without the multinomial constant.
fn log_likelihood(g: &[[f64; 3]; 3], h: [f64; 4]) -> f64 {
    let p = [
        [h[0] * h[0], 2.0 * h[0] * h[1], h[1] * h[1]],
        [2.0 * h[0] * h[2], 2.0 * (h[0] * h[3] + h[1] * h[2]), 2.0 * h[1] * h[3]],
        [h[2] * h[2], 2.0 * h[2] * h[3], h[3] * h[3]],
    ];
    let mut ll = 0.0;
    for i in 0..3 {
        for j in 0..3 {
            if g[i][j] > 0.0 {
                ll += g[i][j] * p[i][j].ln();
            }
        }
    }
    ll
}

/// EM over x, the number of double heterozygotes that are cis (AB/ab). `u` are the haplotype
/// counts of the phase-known genotypes, `dh` the number of double heterozygotes.
/// Returns (x, iterations, converged).
fn em(u: [f64; 4], dh: f64, x0: f64, tol: f64, max_iter: u64) -> (f64, u64, bool) {
    let n = u.iter().sum::<f64>() + 2.0 * dh;
    let mut x = x0;
    for it in 1..=max_iter {
        let cis = (u[0] + x) * (u[3] + x);
        let trans = (u[1] + dh - x) * (u[2] + dh - x);
        let den = cis + trans;
        let next = if den > 0.0 { dh * cis / den } else { x };
        let step = (next - x).abs();
        x = next;
        if step <= tol * n {
            return (x, it, true);
        }
    }
    (x, max_iter, false)
}

fn main() {
    let req = Request::read();
    let mut warnings: Vec<String> = Vec::new();

    // ---- inputs -------------------------------------------------------------------------
    let c = match req.inputs.get("recomb_rate") {
        None | Some(Value::Null) => 0.01,
        Some(v) => match v.as_f64() {
            Some(x) if (0.0..=0.5).contains(&x) => x,
            _ => fail(
                &format!("'recomb_rate' must be a recombination fraction between 0 and 0.5 per generation, got {v}"),
                Some("write recomb_rate=0.01 for loci about 1 cM apart, 0.5 for unlinked loci"),
            ),
        },
    };
    let generations = match req.inputs.get("generations") {
        None | Some(Value::Null) => 100.0,
        Some(v) => match v.as_f64() {
            Some(x) if x >= 0.0 && x <= MAX_GENERATIONS && x.fract() == 0.0 => x,
            _ => fail(&format!("'generations' must be a whole number between 0 and 1000000, got {v}"), Some("write generations=100")),
        },
    };
    let r2_threshold = match req.inputs.get("r2_threshold") {
        None | Some(Value::Null) => 0.2,
        Some(v) => match v.as_f64() {
            Some(x) if x > 0.0 && x <= 1.0 => x,
            _ => fail(&format!("'r2_threshold' must be above 0 and at most 1, got {v}"), Some("write r2_threshold=0.2")),
        },
    };
    let alpha = match req.inputs.get("alpha") {
        None | Some(Value::Null) => 0.05,
        Some(v) => match v.as_f64() {
            Some(x) if x > 0.0 && x < 1.0 => x,
            _ => fail(&format!("'alpha' must be a probability strictly between 0 and 1, got {v}"), Some("write alpha=0.05")),
        },
    };
    let em_tol = match req.inputs.get("em_tol") {
        None | Some(Value::Null) => 1e-13,
        Some(v) => match v.as_f64() {
            Some(x) if (1e-15..=1e-3).contains(&x) => x,
            _ => fail(&format!("'em_tol' must be between 1e-15 and 1e-3 (step in haplotype frequency), got {v}"), Some("write em_tol=1e-13")),
        },
    };
    let em_max_iter = match req.inputs.get("em_max_iter") {
        None | Some(Value::Null) => 100_000u64,
        Some(v) => match v.as_f64() {
            Some(x) if (1.0..=1.0e7).contains(&x) && x.fract() == 0.0 => x as u64,
            _ => fail(&format!("'em_max_iter' must be a whole number between 1 and 10000000, got {v}"), Some("write em_max_iter=100000")),
        },
    };

    let hap_given: Vec<Option<f64>> = ["n_AB", "n_Ab", "n_aB", "n_ab"].iter().map(|k| count(&req, k)).collect();
    let n_hap_given = hap_given.iter().filter(|x| x.is_some()).count();
    let geno = match req.inputs.get("genotype_counts") {
        None | Some(Value::Null) => None,
        Some(v) => Some(genotype_table(v)),
    };

    // ---- haplotype counts: given, or estimated by EM --------------------------------------
    // counts[k] for AB, Ab, aB, ab; n = number of chromosomes.
    let counts: [f64; 4];
    let mode: &str;
    let mut em_values = json!({});
    match (geno, n_hap_given) {
        (Some(_), k) if k > 0 => fail(
            "both haplotype counts (n_AB ...) and 'genotype_counts' were given",
            Some("give the four haplotype counts for phased data, or only genotype_counts for unphased data"),
        ),
        (None, 4) => {
            counts = [hap_given[0].unwrap_or(0.0), hap_given[1].unwrap_or(0.0), hap_given[2].unwrap_or(0.0), hap_given[3].unwrap_or(0.0)];
            mode = "haplotypes";
        }
        (None, 0) => fail("no data: neither haplotype counts nor 'genotype_counts' were given", Some(&format!("{HAP_HINT}; or, for unphased data, {GENO_HINT}"))),
        (None, _) => {
            let missing: Vec<&str> = ["n_AB", "n_Ab", "n_aB", "n_ab"].iter().zip(&hap_given).filter(|(_, v)| v.is_none()).map(|(k, _)| *k).collect();
            fail(&format!("haplotype counts are incomplete: missing {}", missing.join(", ")), Some(HAP_HINT))
        }
        (Some(g), _) => {
            mode = "genotypes_em";
            let n_ind: f64 = g.iter().flatten().sum();
            if n_ind <= 0.0 {
                fail("'genotype_counts' holds no individuals (all nine counts are 0)", Some(GENO_HINT));
            }
            // Haplotypes of the eight phase-known genotypes, by gene counting.
            let u = [
                2.0 * g[0][0] + g[0][1] + g[1][0],
                2.0 * g[0][2] + g[0][1] + g[1][2],
                2.0 * g[2][0] + g[1][0] + g[2][1],
                2.0 * g[2][2] + g[2][1] + g[1][2],
            ];
            let dh = g[1][1];
            let n = 2.0 * n_ind;
            let freqs = |x: f64| [(u[0] + x) / n, (u[1] + dh - x) / n, (u[2] + dh - x) / n, (u[3] + x) / n];
            let (mut best_x, mut best_it, mut best_conv) = (0.0, 0u64, true);
            let mut best_ll = log_likelihood(&g, freqs(0.0));
            let mut optima: Vec<(f64, f64)> = Vec::new();
            if dh > 0.0 {
                // Start at equilibrium (half cis), then near all-trans and near all-cis: the
                // likelihood can have two maxima, and EM climbs to the nearest.
                best_ll = f64::NEG_INFINITY;
                for (k, start) in [0.5, 0.01, 0.99].iter().enumerate() {
                    let (x, it, conv) = em(u, dh, dh * start, em_tol, em_max_iter);
                    let ll = log_likelihood(&g, freqs(x));
                    if !optima.iter().any(|(ox, _)| (ox - x).abs() <= 1e-7 * n) {
                        optima.push((x, ll));
                    }
                    if k == 0 || ll > best_ll + 1e-9 * best_ll.abs().max(1.0) {
                        (best_x, best_it, best_conv, best_ll) = (x, it, conv, ll);
                    }
                }
                let tied = optima.iter().filter(|(x, ll)| (x - best_x).abs() > 1e-7 * n && (ll - best_ll).abs() <= 1e-9 * best_ll.abs().max(1.0)).count();
                if tied > 0 {
                    warnings.push("Phase is not identifiable: a cis and a trans assignment of the double heterozygotes fit equally well, so the sign and size of D are not determined by these genotypes.".into());
                } else if optima.len() > 1 {
                    warnings.push(format!("EM found {} different fixed points from three starts; the one with the highest likelihood is reported.", optima.len()));
                }
                if !best_conv {
                    warnings.push(format!("EM did not reach em_tol in {em_max_iter} iterations; raise em_max_iter or loosen em_tol."));
                }
            }
            counts = [u[0] + best_x, u[1] + dh - best_x, u[2] + dh - best_x, u[3] + best_x];
            em_values = json!({
                "n_individuals": n_ind,
                "n_double_het": dh,
                "double_het_cis_fraction": if dh > 0.0 { finite_json(best_x / dh) } else { Value::Null },
                "em_iterations": best_it,
                "em_converged": best_conv,
                "em_optima": optima.len().max(1),
                "log_likelihood": finite_json(best_ll),
            });
        }
    }

    let n: f64 = counts.iter().sum();
    if n <= 0.0 {
        fail("the haplotype counts sum to 0: there is no data", Some(HAP_HINT));
    }
    let h = [counts[0] / n, counts[1] / n, counts[2] / n, counts[3] / n];
    let p_a = h[0] + h[1];
    let p_b = h[0] + h[2];
    let q_a = h[2] + h[3];
    let q_b = h[1] + h[3];

    // ---- disequilibrium ------------------------------------------------------------------
    let d = h[0] * h[3] - h[1] * h[2];
    let var = p_a * q_a * p_b * q_b;
    let polymorphic = var > 0.0;
    let d_max = if d >= 0.0 { (p_a * q_b).min(q_a * p_b) } else { (p_a * p_b).min(q_a * q_b) };
    let (d_prime, r, r2, chi2, p_value) = if polymorphic {
        let d_prime = if d == 0.0 || d_max <= 0.0 { 0.0 } else { (d / d_max).clamp(-1.0, 1.0) };
        let r = (d / var.sqrt()).clamp(-1.0, 1.0);
        let r2 = (d * d / var).min(1.0);
        let chi2 = n * r2;
        (Some(d_prime), Some(r), Some(r2), Some(chi2), Some(erfc((chi2 / 2.0).sqrt()).min(1.0)))
    } else {
        warnings.push("One locus has a single allele in this sample: D is 0 and D', r^2 and chi-square are undefined.".into());
        (None, None, None, None, None)
    };
    let expected = [n * p_a * p_b, n * p_a * q_b, n * q_a * p_b, n * q_a * q_b];
    let min_expected = expected.iter().copied().fold(f64::INFINITY, f64::min);
    if polymorphic && min_expected < 5.0 {
        warnings.push(format!(
            "The smallest haplotype count expected under equilibrium is {min_expected:.3} (below 5): the chi-square tail probability is rough at this sample size."
        ));
    }
    let significant = p_value.map(|p| p < alpha);

    // ---- decay under random mating -------------------------------------------------------
    let factor_at = |t: f64| if c == 0.0 || t == 0.0 { 1.0 } else { (1.0 - c).powf(t) };
    let factor = factor_at(generations);
    let half_life = if c > 0.0 { Some(std::f64::consts::LN_2 / -(1.0 - c).ln()) } else { None };
    // Generations until r^2 is at or below the threshold: r2_0 (1-c)^(2t) = threshold.
    let to_threshold = match r2 {
        Some(r2_0) if r2_0 <= r2_threshold => Some(0.0),
        Some(r2_0) if c > 0.0 => Some((r2_threshold / r2_0).ln() / (2.0 * (1.0 - c).ln())),
        _ => None,
    };

    let opt = |x: Option<f64>| x.map(finite_json).unwrap_or(Value::Null);
    let scaled = |x: Option<f64>, f: f64| opt(x.map(|v| v * f));

    // Curve: every generation up to 2000 points, evenly spaced whole generations beyond that.
    let n_points = if generations <= 2000.0 { generations as usize + 1 } else { 2001 };
    let mut csv = String::from("generation,D,D_prime,r2\n");
    let mut last_t = -1.0;
    for i in 0..n_points {
        let t = if n_points == 1 { 0.0 } else { (generations * i as f64 / (n_points - 1) as f64).round() };
        if t == last_t {
            continue;
        }
        last_t = t;
        let f = factor_at(t);
        let cell = |x: Option<f64>, f: f64| x.map(|v| format!("{:e}", v * f)).unwrap_or_default();
        let _ = writeln!(csv, "{},{:e},{},{}", t as u64, d * f, cell(d_prime, f), cell(r2, f * f));
    }
    if let Err(e) = std::fs::write(out("decay.csv"), csv) {
        fail(&format!("cannot write out/decay.csv: {e}"), None);
    }
    let mut decay_table: Vec<Value> = Vec::new();
    let mut last_t = -1.0;
    for i in 0..=10 {
        let t = (generations * i as f64 / 10.0).round();
        if t == last_t {
            continue;
        }
        last_t = t;
        let f = factor_at(t);
        decay_table.push(json!({
            "name": format!("gen {}", t as u64),
            "generation": t,
            "D": finite_json(d * f),
            "D_prime": scaled(d_prime, f),
            "r2": scaled(r2, f * f),
        }));
    }

    // ---- haplotype table -----------------------------------------------------------------
    let mut hap_csv = String::from("haplotype,count,frequency,expected_count_at_equilibrium\n");
    let mut haplotypes = serde_json::Map::new();
    for k in 0..4 {
        let _ = writeln!(hap_csv, "{},{:e},{:e},{:e}", HAP_NAMES[k], counts[k], h[k], expected[k]);
        haplotypes.insert(
            HAP_NAMES[k].to_string(),
            json!({"count": finite_json(counts[k]), "frequency": finite_json(h[k]), "expected_count": finite_json(expected[k])}),
        );
    }
    if let Err(e) = std::fs::write(out("haplotypes.csv"), hap_csv) {
        fail(&format!("cannot write out/haplotypes.csv: {e}"), None);
    }

    let mut values = json!({
        "mode": mode,
        "n_haplotypes": n,
        "count_AB": finite_json(counts[0]),
        "count_Ab": finite_json(counts[1]),
        "count_aB": finite_json(counts[2]),
        "count_ab": finite_json(counts[3]),
        "p_AB": finite_json(h[0]),
        "p_Ab": finite_json(h[1]),
        "p_aB": finite_json(h[2]),
        "p_ab": finite_json(h[3]),
        "p_A": finite_json(p_a),
        "p_B": finite_json(p_b),
        "D": finite_json(d),
        "D_max": finite_json(d_max),
        "D_prime": opt(d_prime),
        "D_prime_abs": opt(d_prime.map(f64::abs)),
        "r": opt(r),
        "r2": opt(r2),
        "chi_square": opt(chi2),
        "p_value": opt(p_value),
        "alpha": alpha,
        "ld_significant": significant,
        "min_expected_count": finite_json(min_expected),
        "recomb_rate": c,
        "generations": generations,
        "decay_factor": finite_json(factor),
        "D_after": finite_json(d * factor),
        "D_prime_after": scaled(d_prime, factor),
        "r2_after": scaled(r2, factor * factor),
        "half_life_generations": opt(half_life),
        "r2_threshold": r2_threshold,
        "generations_to_r2_threshold": opt(to_threshold),
        "haplotypes": Value::Object(haplotypes),
        "decay_table": decay_table,
        "warnings": warnings,
    });
    if let (Some(v), Some(e)) = (values.as_object_mut(), em_values.as_object()) {
        for (k, x) in e {
            v.insert(k.clone(), x.clone());
        }
    }
    done(values);
}
