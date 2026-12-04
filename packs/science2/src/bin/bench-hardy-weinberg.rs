#![forbid(unsafe_code)]
//! Hardy-Weinberg analysis from genotype counts, for two or more alleles at one autosomal locus.
//!
//! mode "genotypes": allele frequencies, expected counts, Pearson chi-square with k(k-1)/2 degrees
//! of freedom, the exact test (Levene 1949 / Haldane 1954 probability of a genotype table given
//! its allele counts, summed over every table no more probable than the observed one), and the
//! inbreeding coefficient F = 1 - H_obs / H_exp.
//! mode "carrier": allele and carrier frequency from the incidence of a recessive condition,
//! with Wright's F for an inbred population (affected = q^2 + F p q).
//! mode "chi_square_p": the upper tail of the chi-square distribution.
//!
//! No tables: ln n! is a running sum of logs (small n) or the Stirling series with Bernoulli
//! numbers computed from their recurrence; the chi-square tail is the regularised incomplete
//! gamma function by its series and continued fraction.

use bench_protocol::{Request, done, fail, out};
use bench_science::finite_json;
use serde_json::{Map, Value, json};
use std::fmt::Write as _;

const MAX_ALLELES: usize = 12;
const MAX_INDIVIDUALS: f64 = 1e9;
/// Search nodes the exact enumeration may visit before the instrument turns to Monte Carlo.
const ENUM_BUDGET: u64 = 20_000_000;
/// Allele draws (permutations x 2N) the Monte Carlo test may spend.
const MC_BUDGET: f64 = 4e8;
/// Two tables count as equally probable within this relative difference (ties in the exact test).
const TIE_TOL: f64 = 1e-7;

// ------------------------------------------------------------------ special functions

/// Bernoulli numbers B_0..B_n from sum_{j=0}^{m} C(m+1, j) B_j = 0.
fn bernoulli(n: usize) -> Vec<f64> {
    let mut b = vec![0.0; n + 1];
    b[0] = 1.0;
    for m in 1..=n {
        let mut s = 0.0;
        let mut c = 1.0; // C(m+1, j)
        for j in 0..m {
            s += c * b[j];
            c = c * (m + 1 - j) as f64 / (j + 1) as f64;
        }
        b[m] = -s / (m + 1) as f64;
    }
    b
}

struct Math {
    /// B_2k / (2k (2k-1)), k = 1..6: the Stirling series coefficients.
    stirling: Vec<f64>,
    /// ln n! for small n, by summing logs.
    lnfact: Vec<f64>,
}

impl Math {
    fn new() -> Math {
        let b = bernoulli(12);
        let stirling = (1..=6).map(|k| b[2 * k] / ((2 * k) as f64 * (2 * k - 1) as f64)).collect();
        let mut lnfact = vec![0.0; 4097];
        for n in 1..lnfact.len() {
            lnfact[n] = lnfact[n - 1] + (n as f64).ln();
        }
        Math { stirling, lnfact }
    }

    /// ln Gamma(z) for z > 0: the recurrence up to z >= 15, then the Stirling series
    /// (the first neglected term is below 1e-17 there).
    fn ln_gamma(&self, z: f64) -> f64 {
        let mut z = z;
        let mut shift = 0.0;
        while z < 15.0 {
            shift += z.ln();
            z += 1.0;
        }
        let mut s = (z - 0.5) * z.ln() - z + 0.5 * (2.0 * std::f64::consts::PI).ln();
        let z2 = z * z;
        let mut zp = z;
        for c in &self.stirling {
            s += c / zp;
            zp *= z2;
        }
        s - shift
    }

    fn ln_fact(&self, n: u64) -> f64 {
        if (n as usize) < self.lnfact.len() { self.lnfact[n as usize] } else { self.ln_gamma(n as f64 + 1.0) }
    }

    /// Regularised upper incomplete gamma function Q(a, x) = Gamma(a, x) / Gamma(a).
    fn gamma_q(&self, a: f64, x: f64) -> f64 {
        if x <= 0.0 {
            return 1.0;
        }
        let lead = (-x + a * x.ln() - self.ln_gamma(a)).exp();
        if x < a + 1.0 {
            // Series for P(a, x); Q is not small on this side, so 1 - P keeps its digits.
            let mut term = 1.0 / a;
            let mut sum = term;
            let mut ap = a;
            for _ in 0..200_000 {
                ap += 1.0;
                term *= x / ap;
                sum += term;
                if term < sum * 1e-17 {
                    break;
                }
            }
            (1.0 - lead * sum).clamp(0.0, 1.0)
        } else {
            // Continued fraction for Q(a, x), modified Lentz.
            let tiny = 1e-300;
            let mut b = x + 1.0 - a;
            let mut c = 1.0 / tiny;
            let mut d = 1.0 / b;
            let mut h = d;
            for i in 1..200_000 {
                let an = -(i as f64) * (i as f64 - a);
                b += 2.0;
                d = an * d + b;
                if d.abs() < tiny {
                    d = tiny;
                }
                c = b + an / c;
                if c.abs() < tiny {
                    c = tiny;
                }
                d = 1.0 / d;
                let del = d * c;
                h *= del;
                if (del - 1.0).abs() < 3e-16 {
                    break;
                }
            }
            (lead * h).clamp(0.0, 1.0)
        }
    }

    /// Upper tail of the chi-square distribution with `df` degrees of freedom.
    fn chi_square_sf(&self, x: f64, df: f64) -> f64 {
        self.gamma_q(0.5 * df, 0.5 * x)
    }
}

// ------------------------------------------------------------------ the exact test

/// Sums the Levene-Haldane probability over every genotype table with the observed allele counts.
struct Exact<'a> {
    m: &'a Math,
    k: usize,
    /// ln N! + sum ln n_i! - ln (2N)!
    ln_const: f64,
    ln_obs: f64,
    h_obs: u64,
    visited: u64,
    over: bool,
    tables: u64,
    total: f64,
    mean_h: f64,
    p_two: f64,
    p_deficit: f64,
    p_excess: f64,
    /// Probability by number of heterozygotes (kept only for modest samples).
    dist: Vec<f64>,
}

impl Exact<'_> {
    fn leaf(&mut self, ln_den: f64, h: u64) {
        let lp = self.ln_const + h as f64 * std::f64::consts::LN_2 - ln_den;
        let p = lp.exp();
        self.tables += 1;
        self.total += p;
        self.mean_h += p * h as f64;
        if lp <= self.ln_obs + TIE_TOL {
            self.p_two += p;
        }
        if h <= self.h_obs {
            self.p_deficit += p;
        }
        if h >= self.h_obs {
            self.p_excess += p;
        }
        if let Some(slot) = self.dist.get_mut(h as usize) {
            *slot += p;
        }
    }

    /// Allele `i` onwards still has `r[..]` copies to place.
    fn allele(&mut self, i: usize, r: &mut [u64], ln_den: f64, h: u64) {
        if i + 1 == self.k {
            if r[i] % 2 == 0 {
                let hom = r[i] / 2;
                self.leaf(ln_den + self.m.ln_fact(hom), h);
            }
            return;
        }
        self.partner(i, i + 1, r, ln_den, h);
    }

    /// Chooses the number of i/j heterozygotes for j onwards; what is left of i are homozygotes.
    fn partner(&mut self, i: usize, j: usize, r: &mut [u64], ln_den: f64, h: u64) {
        if j == self.k {
            if r[i] % 2 == 0 {
                let hom = r[i] / 2;
                self.allele(i + 1, r, ln_den + self.m.ln_fact(hom), h);
            }
            return;
        }
        let max = r[i].min(r[j]);
        for x in 0..=max {
            self.visited += 1;
            if self.visited > ENUM_BUDGET {
                self.over = true;
            }
            if self.over {
                return;
            }
            r[i] -= x;
            r[j] -= x;
            self.partner(i, j + 1, r, ln_den + self.m.ln_fact(x), h + x);
            r[i] += x;
            r[j] += x;
        }
    }
}

/// splitmix64: a small seeded generator for the permutation test.
struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    /// Uniform in 0..n (multiply-shift; the bias is below n / 2^64).
    fn below(&mut self, n: u64) -> u64 {
        ((self.next() as u128 * n as u128) >> 64) as u64
    }
}

// ------------------------------------------------------------------ inputs

fn count_of(v: &Value, what: &str) -> u64 {
    let hint = Some("write whole numbers of individuals, e.g. counts=[298,489,213]");
    let Some(x) = v.as_f64() else { fail(&format!("{what} must be a number, got {v}"), hint) };
    if !x.is_finite() || x < 0.0 || x.fract() != 0.0 {
        fail(&format!("{what} must be a whole number of individuals, zero or more, got {x}"), hint);
    }
    if x > MAX_INDIVIDUALS {
        fail(&format!("{what} is {x}: at most {MAX_INDIVIDUALS} individuals per genotype"), Some("scale the sample down, or test a subsample"));
    }
    x as u64
}

fn allele_names(req: &Request) -> Vec<String> {
    let Some(v) = req.inputs.get("alleles") else { return vec![] };
    let Some(a) = v.as_array() else { fail("alleles must be a list of names", Some("alleles=[\"M\",\"N\"]")) };
    let mut names: Vec<String> = vec![];
    for x in a {
        let Some(s) = x.as_str().map(str::trim).filter(|s| !s.is_empty() && !s.contains('/') && !s.contains('|')) else {
            fail(&format!("allele name {x} is not usable"), Some("allele names are non-empty strings without '/' or '|', e.g. alleles=[\"M\",\"N\"]"))
        };
        if names.iter().any(|n| n == s) {
            fail(&format!("allele '{s}' is listed twice"), Some("give each allele once"));
        }
        names.push(s.to_string());
    }
    names
}

/// The allele names and the genotype counts g[i][j] (i <= j).
fn read_genotypes(req: &Request) -> (Vec<String>, Vec<Vec<u64>>) {
    let mut names = allele_names(req);
    let object = req.inputs.get("genotypes").and_then(Value::as_object).filter(|o| !o.is_empty());
    let list = req.inputs.get("counts").and_then(Value::as_array).filter(|a| !a.is_empty());
    let how = "counts=[298,489,213] (AA, AB, BB), or genotypes={\"M/M\":298,\"M/N\":489,\"N/N\":213}";
    match (object, list) {
        (Some(_), Some(_)) => fail("both 'genotypes' and 'counts' are given", Some("give one of them")),
        (None, None) => fail("no genotype counts given", Some(how)),
        (Some(o), None) => {
            let fixed = !names.is_empty();
            let mut pairs: Vec<(usize, usize, u64)> = vec![];
            for (key, v) in o {
                let parts: Vec<&str> = key.split(['/', '|']).map(str::trim).collect();
                if parts.len() != 2 || parts.iter().any(|s| s.is_empty()) {
                    fail(&format!("genotype '{key}' is not two allele names"), Some("name a genotype as two alleles joined by '/', e.g. \"M/N\""));
                }
                let n = count_of(v, &format!("genotypes[\"{key}\"]"));
                let mut idx = [0usize; 2];
                for (t, part) in parts.iter().enumerate() {
                    idx[t] = match names.iter().position(|a| a == part) {
                        Some(i) => i,
                        None if fixed => fail(&format!("genotype '{key}' uses allele '{part}', which is not in 'alleles'"), Some("add it to 'alleles', or leave 'alleles' out")),
                        None => {
                            names.push(part.to_string());
                            names.len() - 1
                        }
                    };
                }
                pairs.push((idx[0].min(idx[1]), idx[0].max(idx[1]), n));
            }
            let k = names.len();
            if k > MAX_ALLELES {
                fail(&format!("{k} alleles: at most {MAX_ALLELES}"), Some("pool the rare alleles into one class"));
            }
            let mut g = vec![vec![0u64; k]; k];
            for (i, j, n) in pairs {
                g[i][j] += n;
            }
            (names, g)
        }
        (None, Some(a)) => {
            let len = a.len();
            let k = (2..=MAX_ALLELES).find(|k| k * (k + 1) / 2 == len).unwrap_or_else(|| {
                fail(
                    &format!("counts has {len} entries: k alleles need k(k+1)/2 genotype counts (3, 6, 10, 15, ... up to {MAX_ALLELES} alleles)"),
                    Some("order: A1A1, A1A2, A2A2, A1A3, A2A3, A3A3, ...; for two alleles counts=[AA, AB, BB]"),
                )
            });
            if names.is_empty() {
                names = if k == 2 { vec!["A".into(), "B".into()] } else { (1..=k).map(|i| format!("A{i}")).collect() };
            } else if names.len() != k {
                fail(&format!("{} allele names for {k} alleles ({len} genotype counts)", names.len()), Some("give one name per allele, or leave 'alleles' out"));
            }
            let mut g = vec![vec![0u64; k]; k];
            let mut t = 0;
            for j in 0..k {
                for i in 0..=j {
                    g[i][j] = count_of(&a[t], &format!("counts[{t}]"));
                    t += 1;
                }
            }
            (names, g)
        }
    }
}

fn num(req: &Request, key: &str, default: f64) -> f64 {
    match req.inputs.get(key) {
        None | Some(Value::Null) => default,
        Some(v) => v.as_f64().filter(|x| x.is_finite()).unwrap_or_else(|| fail(&format!("{key} must be a finite number, got {v}"), None)),
    }
}

// ------------------------------------------------------------------ modes

fn genotype_mode(req: &Request, m: &Math) -> Value {
    let (names, g) = read_genotypes(req);
    let k = names.len();
    let alpha = num(req, "alpha", 0.05);
    if !(alpha > 0.0 && alpha < 1.0) {
        fail(&format!("alpha is {alpha}: it must lie between 0 and 1"), Some("alpha=0.05"));
    }
    let n_ind: u64 = g.iter().flatten().sum();
    if n_ind == 0 {
        fail("every genotype count is zero", Some("counts=[298,489,213]"));
    }
    if n_ind as f64 > MAX_INDIVIDUALS {
        fail(&format!("{n_ind} individuals: at most {MAX_INDIVIDUALS}"), Some("test a subsample"));
    }
    let n = n_ind as f64;
    // Allele copies and frequencies.
    let mut copies = vec![0u64; k];
    for i in 0..k {
        for j in i..k {
            if i == j {
                copies[i] += 2 * g[i][i];
            } else {
                copies[i] += g[i][j];
                copies[j] += g[i][j];
            }
        }
    }
    let present = copies.iter().filter(|&&c| c > 0).count();
    if present < 2 {
        let only = names[copies.iter().position(|&c| c > 0).unwrap_or(0)].clone();
        fail(
            &format!("only allele '{only}' is present: the sample is monomorphic, so there is nothing to test"),
            Some("Hardy-Weinberg proportions need at least two alleles with copies in the sample"),
        );
    }
    let freq: Vec<f64> = copies.iter().map(|&c| c as f64 / (2.0 * n)).collect();
    let mut warnings: Vec<String> = vec![];
    if present < k {
        let absent: Vec<&str> = (0..k).filter(|&i| copies[i] == 0).map(|i| names[i].as_str()).collect();
        warnings.push(format!("no copies of {}: left out of the degrees of freedom", absent.join(", ")));
    }

    // Expected counts, chi-square, heterozygosity.
    let mut chi2 = 0.0;
    let mut hets = 0u64;
    let mut min_expected = f64::INFINITY;
    let mut geno_table = Map::new();
    let mut geno_csv = String::from("genotype,observed,expected,observed_minus_expected,chi_square_term\n");
    for j in 0..k {
        for i in 0..=j {
            let e = if i == j { n * freq[i] * freq[i] } else { 2.0 * n * freq[i] * freq[j] };
            let o = g[i][j] as f64;
            let term = if e > 0.0 { (o - e) * (o - e) / e } else { 0.0 };
            chi2 += term;
            if i != j {
                hets += g[i][j];
            }
            if e > 0.0 {
                min_expected = min_expected.min(e);
            }
            let label = format!("{}/{}", names[i], names[j]);
            let _ = writeln!(geno_csv, "{label},{},{e},{},{term}", g[i][j], o - e);
            geno_table.insert(label, json!({"observed": g[i][j], "expected": e, "difference": o - e, "chi_square_term": term}));
        }
    }
    let df = (present * (present - 1) / 2) as f64;
    let chi2_p = m.chi_square_sf(chi2, df);
    let h_obs = hets as f64 / n;
    let h_exp = 1.0 - freq.iter().map(|p| p * p).sum::<f64>();
    let h_exp_unbiased = h_exp * 2.0 * n / (2.0 * n - 1.0);
    let f_is = 1.0 - h_obs / h_exp;
    if min_expected < 5.0 {
        warnings.push(format!("smallest expected count is {min_expected:.3} (< 5): the chi-square p-value is unreliable, read the exact p-value"));
    }

    let mut allele_table = Map::new();
    let mut allele_freq = Map::new();
    let mut allele_csv = String::from("allele,copies,frequency,standard_error\n");
    for i in 0..k {
        // Var(p_i) = (p_i + P_ii - 2 p_i^2) / (2N): multinomial sampling of genotypes, no HWE assumed.
        let se = ((freq[i] + g[i][i] as f64 / n - 2.0 * freq[i] * freq[i]) / (2.0 * n)).max(0.0).sqrt();
        let _ = writeln!(allele_csv, "{},{},{},{se}", names[i], copies[i], freq[i]);
        allele_freq.insert(names[i].clone(), json!(freq[i]));
        allele_table.insert(names[i].clone(), json!({"copies": copies[i], "frequency": freq[i], "standard_error": se}));
    }
    let _ = std::fs::write(out("genotypes.csv"), geno_csv);
    let _ = std::fs::write(out("alleles.csv"), allele_csv);

    // The exact test.
    let method = req.str("exact_method").unwrap_or("auto");
    if !["auto", "enumerate", "monte_carlo", "none"].contains(&method) {
        fail(&format!("exact_method '{method}' is not known"), Some("exact_method is \"auto\", \"enumerate\", \"monte_carlo\" or \"none\" (chi-square only)"));
    }
    let ln_const = m.ln_fact(n_ind) + copies.iter().map(|&c| m.ln_fact(c)).sum::<f64>() - m.ln_fact(2 * n_ind);
    let ln_den_obs: f64 = g.iter().flatten().map(|&x| m.ln_fact(x)).sum();
    let ln_obs = ln_const + hets as f64 * std::f64::consts::LN_2 - ln_den_obs;
    let mut v = Map::new();
    let mut exact_p: Option<f64> = None;
    let mut exact_used = "none";
    if method == "auto" || method == "enumerate" {
        let mut ex = Exact {
            m,
            k,
            ln_const,
            ln_obs,
            h_obs: hets,
            visited: 0,
            over: false,
            tables: 0,
            total: 0.0,
            mean_h: 0.0,
            p_two: 0.0,
            p_deficit: 0.0,
            p_excess: 0.0,
            dist: if n_ind <= 200_000 { vec![0.0; n_ind as usize + 1] } else { vec![] },
        };
        let mut r = copies.clone();
        ex.allele(0, &mut r, 0.0, 0);
        if ex.over {
            if method == "enumerate" {
                warnings.push(format!("the exact test needs more than {ENUM_BUDGET} search steps: not enumerated (exact_method=\"monte_carlo\" estimates it)"));
            }
        } else {
            exact_used = "enumeration";
            exact_p = Some(ex.p_two.min(1.0));
            v.insert("exact_p_het_deficit".into(), finite_json(ex.p_deficit.min(1.0)));
            v.insert("exact_p_het_excess".into(), finite_json(ex.p_excess.min(1.0)));
            v.insert("exact_tables".into(), json!(ex.tables));
            v.insert("exact_prob_sum".into(), finite_json(ex.total));
            v.insert("exact_mean_het_count".into(), finite_json(ex.mean_h / ex.total));
            if !ex.dist.is_empty() {
                let mut csv = String::from("heterozygotes,probability\n");
                for (h, p) in ex.dist.iter().enumerate() {
                    if *p > 0.0 {
                        let _ = writeln!(csv, "{h},{p}");
                    }
                }
                let _ = std::fs::write(out("exact_het_distribution.csv"), csv);
            }
        }
    }
    if exact_p.is_none() && (method == "monte_carlo" || method == "auto") {
        let asked = num(req, "mc_draws", 20000.0).max(1.0);
        let afford = (MC_BUDGET / (2.0 * n)).floor();
        if afford < 100.0 {
            warnings.push(format!("the sample is too large for the Monte Carlo exact test here ({n_ind} individuals): only the chi-square p-value is given"));
        } else {
            let draws = asked.min(afford) as u64;
            if (draws as f64) < asked {
                warnings.push(format!("Monte Carlo draws cut from {asked} to {draws} to keep the run short"));
            }
            let mut pool: Vec<u8> = Vec::with_capacity(2 * n_ind as usize);
            for i in 0..k {
                pool.extend(std::iter::repeat_n(i as u8, copies[i] as usize));
            }
            let mut rng = Rng(num(req, "seed", 1.0) as u64);
            let (mut two, mut deficit, mut excess) = (0u64, 0u64, 0u64);
            let mut tab = vec![0u64; k * k];
            for _ in 0..draws {
                for t in (1..pool.len()).rev() {
                    let s = rng.below(t as u64 + 1) as usize;
                    pool.swap(t, s);
                }
                tab.iter_mut().for_each(|x| *x = 0);
                let mut h = 0u64;
                for pair in pool.chunks_exact(2) {
                    let (a, b) = (pair[0].min(pair[1]) as usize, pair[0].max(pair[1]) as usize);
                    tab[a * k + b] += 1;
                    if a != b {
                        h += 1;
                    }
                }
                let lp = ln_const + h as f64 * std::f64::consts::LN_2 - tab.iter().map(|&x| m.ln_fact(x)).sum::<f64>();
                if lp <= ln_obs + TIE_TOL {
                    two += 1;
                }
                if h <= hets {
                    deficit += 1;
                }
                if h >= hets {
                    excess += 1;
                }
            }
            // (hits + 1) / (draws + 1): the observed table counts as one draw, so p is never 0
            // (Phipson and Smyth 2010).
            let d = draws as f64;
            let p = (two as f64 + 1.0) / (d + 1.0);
            exact_used = "monte_carlo";
            exact_p = Some(p);
            v.insert("exact_p_se".into(), finite_json((p * (1.0 - p) / d).sqrt()));
            v.insert("exact_p_het_deficit".into(), finite_json((deficit as f64 + 1.0) / (d + 1.0)));
            v.insert("exact_p_het_excess".into(), finite_json((excess as f64 + 1.0) / (d + 1.0)));
            v.insert("mc_draws_used".into(), json!(draws));
            warnings.push(format!("exact p-value estimated from {draws} random matings of the allele pool (seed {}), not enumerated", num(req, "seed", 1.0) as u64));
        }
    }

    let (hwe_p, source) = match exact_p {
        Some(p) => (p, exact_used),
        None => (chi2_p, "chi_square"),
    };
    v.insert("mode".into(), json!("genotypes"));
    v.insert("n_individuals".into(), json!(n_ind));
    v.insert("n_alleles".into(), json!(present));
    v.insert("allele_freq".into(), Value::Object(allele_freq));
    v.insert("p".into(), if k == 2 { finite_json(freq[0]) } else { Value::Null });
    v.insert("q".into(), if k == 2 { finite_json(freq[1]) } else { Value::Null });
    v.insert("chi_square".into(), finite_json(chi2));
    v.insert("df".into(), json!(df as u64));
    v.insert("chi_square_p".into(), finite_json(chi2_p));
    v.insert("exact_p".into(), exact_p.map(finite_json).unwrap_or(Value::Null));
    v.insert("exact_method_used".into(), json!(exact_used));
    v.insert("observed_het".into(), finite_json(h_obs));
    v.insert("expected_het".into(), finite_json(h_exp));
    v.insert("expected_het_unbiased".into(), finite_json(h_exp_unbiased));
    v.insert("inbreeding_F".into(), finite_json(f_is));
    v.insert("min_expected_count".into(), finite_json(min_expected));
    v.insert("hwe_p".into(), finite_json(hwe_p));
    v.insert("hwe_p_source".into(), json!(source));
    v.insert("alpha".into(), json!(alpha));
    v.insert("hwe_ok".into(), json!(hwe_p >= alpha));
    v.insert(
        "departure".into(),
        json!(if hwe_p >= alpha {
            "none detected"
        } else if f_is > 0.0 {
            "heterozygote deficit"
        } else {
            "heterozygote excess"
        }),
    );
    v.insert("genotype_table".into(), Value::Object(geno_table));
    v.insert("allele_table".into(), Value::Object(allele_table));
    v.insert("warnings".into(), json!(warnings));
    Value::Object(v)
}

/// Allele frequency from the frequency of affected homozygotes: (1 - F) q^2 + F q = incidence.
fn q_from_incidence(incidence: f64, f: f64) -> f64 {
    2.0 * incidence / (f + (f * f + 4.0 * (1.0 - f) * incidence).sqrt())
}

fn carrier_mode(req: &Request) -> Value {
    let one_in = match req.inputs.get("incidence_one_in") {
        None | Some(Value::Null) => None,
        Some(v) => match v.as_f64().filter(|x| x.is_finite() && *x >= 1.0) {
            Some(x) => Some(x),
            None => fail(&format!("incidence_one_in must be a number of 1 or more, got {v}"), Some("incidence_one_in=2500 for 1 affected in 2500")),
        },
    };
    let incidence = match (req.f64("incidence"), one_in) {
        (Some(_), Some(_)) => fail("both 'incidence' and 'incidence_one_in' are given", Some("give one of them")),
        (Some(x), None) => x,
        (None, Some(n)) => 1.0 / n,
        (None, None) => fail("mode \"carrier\" needs 'incidence' (the fraction affected) or 'incidence_one_in'", Some("incidence=0.0004, or incidence_one_in=2500")),
    };
    if !(incidence > 0.0 && incidence <= 1.0) {
        fail(&format!("incidence is {incidence}: it is a fraction, above 0 and at most 1"), Some("1 in 2500 is incidence=0.0004"));
    }
    let f = num(req, "inbreeding_F", 0.0);
    if !(0.0..=1.0).contains(&f) {
        fail(&format!("inbreeding_F is {f}: it must lie between 0 and 1"), Some("inbreeding_F=0 for random mating; 0.0625 for the children of first cousins"));
    }
    let q = q_from_incidence(incidence, f);
    let p = 1.0 - q;
    let carriers = 2.0 * p * q * (1.0 - f);
    let mut csv = String::from("incidence,q,carrier_frequency\n");
    for t in 0..=50 {
        let inc = 10f64.powf(-6.0 + 5.0 * t as f64 / 50.0);
        let qq = q_from_incidence(inc, f);
        let _ = writeln!(csv, "{inc},{qq},{}", 2.0 * qq * (1.0 - qq) * (1.0 - f));
    }
    let _ = std::fs::write(out("carrier_curve.csv"), csv);
    let mut warnings: Vec<String> = vec![];
    warnings.push("assumes one autosomal recessive allele class, full penetrance, and incidence counted at birth".into());
    json!({
        "mode": "carrier",
        "incidence": incidence,
        "inbreeding_F": f,
        "q": finite_json(q),
        "p": finite_json(p),
        "carrier_frequency": finite_json(carriers),
        "carriers_one_in": if carriers > 0.0 { finite_json(1.0 / carriers) } else { Value::Null },
        "carrier_frequency_among_unaffected": if incidence < 1.0 { finite_json(carriers / (1.0 - incidence)) } else { Value::Null },
        "carriers_per_affected": finite_json(carriers / incidence),
        "warnings": warnings,
    })
}

fn chi_square_mode(req: &Request, m: &Math) -> Value {
    let Some(x) = req.f64("chi_square") else { fail("mode \"chi_square_p\" needs 'chi_square'", Some("chi_square=3.84 df=1")) };
    if !(x.is_finite() && x >= 0.0) {
        fail(&format!("chi_square is {x}: it must be zero or more"), Some("chi_square=3.84"));
    }
    let df = num(req, "df", 1.0);
    if !(df >= 1.0 && df <= 10000.0 && df.fract() == 0.0) {
        fail(&format!("df is {df}: a whole number from 1 to 10000"), Some("df=1 for two alleles, 3 for three, k(k-1)/2 for k"));
    }
    json!({"mode": "chi_square_p", "chi_square": x, "df": df as u64, "chi_square_p": finite_json(m.chi_square_sf(x, df))})
}

fn main() {
    let req = Request::read();
    let m = Math::new();
    let mut values = match req.str("mode").unwrap_or("genotypes") {
        "genotypes" => genotype_mode(&req, &m),
        "carrier" => carrier_mode(&req),
        "chi_square_p" => chi_square_mode(&req, &m),
        other => fail(&format!("unknown mode '{other}'"), Some("mode is \"genotypes\", \"carrier\" or \"chi_square_p\"")),
    };
    // Every reading the manifest's present block names exists in every mode: null where the mode
    // does not compute it (the window hides nulls and shows no verdict without hwe_ok).
    if let Value::Object(v) = &mut values {
        for key in [
            "n_individuals", "allele_freq", "p", "q", "chi_square", "df", "chi_square_p", "exact_p", "observed_het", "expected_het",
            "inbreeding_F", "departure", "hwe_p", "hwe_ok", "genotype_table", "allele_table", "incidence", "carrier_frequency",
            "carriers_one_in",
        ] {
            v.entry(key).or_insert(Value::Null);
        }
        v.entry("warnings").or_insert_with(|| json!([]));
    }
    done(values);
}
