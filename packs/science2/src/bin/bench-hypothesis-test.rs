#![forbid(unsafe_code)]
//! Classical hypothesis tests on small data sets: one-sample, paired and two-sample t (Student and
//! Welch), one-way ANOVA, chi-square goodness of fit and independence, and plain p-values from a
//! statistic (t, z, chi-square, F). Exact p-values from our own log-gamma (Stirling series with
//! Bernoulli coefficients after an upward shift), regularized incomplete beta (Lentz continued
//! fraction) and regularized incomplete gamma (series / continued fraction). Critical values by
//! bisection on those tails.

use bench_protocol::{Request, done, fail, out};
use bench_science::finite_json;
use serde_json::{Value, json};
use std::f64::consts::PI;
use std::fmt::Write as _;

// ---------------------------------------------------------------- special functions

/// ln Gamma(x) for x > 0. Shift up to x >= 15, then the Stirling series with the exact
/// coefficients B_2k / (2k (2k-1)); the first dropped term is below 1e-19 at x = 15.
fn ln_gamma(x: f64) -> f64 {
    if !(x > 0.0) || !x.is_finite() {
        return f64::NAN;
    }
    let mut z = x;
    let mut shift = 0.0;
    while z < 15.0 {
        shift += z.ln();
        z += 1.0;
    }
    let z2 = 1.0 / (z * z);
    let series = (1.0 / 12.0) + z2 * (-1.0 / 360.0 + z2 * (1.0 / 1260.0 + z2 * (-1.0 / 1680.0 + z2 * (1.0 / 1188.0 + z2 * (-691.0 / 360360.0 + z2 * (1.0 / 156.0))))));
    (z - 0.5) * z.ln() - z + 0.5 * (2.0 * PI).ln() + series / z - shift
}

fn ln_beta(a: f64, b: f64) -> f64 {
    ln_gamma(a) + ln_gamma(b) - ln_gamma(a + b)
}

/// Continued fraction for the incomplete beta (modified Lentz).
fn betacf(a: f64, b: f64, x: f64) -> f64 {
    const TINY: f64 = 1e-300;
    let (qab, qap, qam) = (a + b, a + 1.0, a - 1.0);
    let mut c = 1.0;
    let mut d = 1.0 - qab * x / qap;
    if d.abs() < TINY {
        d = TINY;
    }
    d = 1.0 / d;
    let mut h = d;
    for m in 1..=200_000 {
        let m = m as f64;
        let m2 = 2.0 * m;
        let aa = m * (b - m) * x / ((qam + m2) * (a + m2));
        d = 1.0 + aa * d;
        if d.abs() < TINY {
            d = TINY;
        }
        c = 1.0 + aa / c;
        if c.abs() < TINY {
            c = TINY;
        }
        d = 1.0 / d;
        h *= d * c;
        let aa = -(a + m) * (qab + m) * x / ((a + m2) * (qap + m2));
        d = 1.0 + aa * d;
        if d.abs() < TINY {
            d = TINY;
        }
        c = 1.0 + aa / c;
        if c.abs() < TINY {
            c = TINY;
        }
        d = 1.0 / d;
        let del = d * c;
        h *= del;
        if (del - 1.0).abs() < 1e-16 {
            break;
        }
    }
    h
}

/// Regularized incomplete beta (I_x(a,b), 1 - I_x(a,b)), with y = 1 - x given separately so a
/// tail near 0 or 1 keeps its digits.
fn inc_beta(a: f64, b: f64, x: f64, y: f64) -> (f64, f64) {
    if x <= 0.0 {
        return (0.0, 1.0);
    }
    if y <= 0.0 {
        return (1.0, 0.0);
    }
    let front = (a * x.ln() + b * y.ln() - ln_beta(a, b)).exp();
    if x < (a + 1.0) / (a + b + 2.0) {
        let i = (front * betacf(a, b, x) / a).clamp(0.0, 1.0);
        (i, 1.0 - i)
    } else {
        let ic = (front * betacf(b, a, y) / b).clamp(0.0, 1.0);
        (1.0 - ic, ic)
    }
}

/// Regularized incomplete gamma (P(a,x), Q(a,x)).
fn inc_gamma(a: f64, x: f64) -> (f64, f64) {
    if x <= 0.0 {
        return (0.0, 1.0);
    }
    let front = (-x + a * x.ln() - ln_gamma(a)).exp();
    if x < a + 1.0 {
        let mut ap = a;
        let mut sum = 1.0 / a;
        let mut del = sum;
        for _ in 0..1_000_000 {
            ap += 1.0;
            del *= x / ap;
            sum += del;
            if del.abs() < sum.abs() * 1e-17 {
                break;
            }
        }
        let p = (sum * front).clamp(0.0, 1.0);
        (p, 1.0 - p)
    } else {
        const TINY: f64 = 1e-300;
        let mut b = x + 1.0 - a;
        let mut c = 1.0 / TINY;
        let mut d = 1.0 / b;
        let mut h = d;
        for i in 1..=1_000_000 {
            let an = -(i as f64) * (i as f64 - a);
            b += 2.0;
            d = an * d + b;
            if d.abs() < TINY {
                d = TINY;
            }
            c = b + an / c;
            if c.abs() < TINY {
                c = TINY;
            }
            d = 1.0 / d;
            let del = d * c;
            h *= del;
            if (del - 1.0).abs() < 1e-16 {
                break;
            }
        }
        let q = (front * h).clamp(0.0, 1.0);
        (1.0 - q, q)
    }
}

// ---------------------------------------------------------------- distributions

#[derive(Clone, Copy, PartialEq)]
enum Dist {
    T(f64),
    Z,
    Chi2(f64),
    F(f64, f64),
}

impl Dist {
    fn name(&self) -> &'static str {
        match self {
            Dist::T(_) => "t",
            Dist::Z => "z",
            Dist::Chi2(_) => "chi2",
            Dist::F(_, _) => "F",
        }
    }
    fn symmetric(&self) -> bool {
        matches!(self, Dist::T(_) | Dist::Z)
    }
    /// (P(S < s), P(S > s)).
    fn tails(&self, s: f64) -> (f64, f64) {
        match *self {
            Dist::T(nu) => {
                let t2 = s * s;
                // Two-sided p = I_{nu/(nu+t^2)}(nu/2, 1/2).
                let (two, _) = inc_beta(nu / 2.0, 0.5, nu / (nu + t2), t2 / (nu + t2));
                if s >= 0.0 { (1.0 - 0.5 * two, 0.5 * two) } else { (0.5 * two, 1.0 - 0.5 * two) }
            }
            Dist::Z => {
                // Two-sided p = erfc(|z|/sqrt2) = Q(1/2, z^2/2).
                let (_, two) = inc_gamma(0.5, 0.5 * s * s);
                if s >= 0.0 { (1.0 - 0.5 * two, 0.5 * two) } else { (0.5 * two, 1.0 - 0.5 * two) }
            }
            Dist::Chi2(k) => {
                if s <= 0.0 {
                    return (0.0, 1.0);
                }
                inc_gamma(k / 2.0, s / 2.0)
            }
            Dist::F(d1, d2) => {
                if s <= 0.0 {
                    return (0.0, 1.0);
                }
                let den = d2 + d1 * s;
                // P(F > f) = I_{d2/(d2+d1 f)}(d2/2, d1/2).
                let (upper, lower) = inc_beta(d2 / 2.0, d1 / 2.0, d2 / den, d1 * s / den);
                (lower, upper)
            }
        }
    }
    fn two_sided(&self, s: f64) -> f64 {
        let (lo, up) = self.tails(s);
        (2.0 * lo.min(up)).min(1.0)
    }
    fn pdf(&self, s: f64) -> f64 {
        match *self {
            Dist::T(nu) => (ln_gamma((nu + 1.0) / 2.0) - ln_gamma(nu / 2.0) - 0.5 * (nu * PI).ln() - (nu + 1.0) / 2.0 * (s * s / nu).ln_1p()).exp(),
            Dist::Z => (-0.5 * s * s).exp() / (2.0 * PI).sqrt(),
            Dist::Chi2(k) => {
                if s <= 0.0 {
                    return f64::NAN;
                }
                ((k / 2.0 - 1.0) * s.ln() - s / 2.0 - (k / 2.0) * 2f64.ln() - ln_gamma(k / 2.0)).exp()
            }
            Dist::F(d1, d2) => {
                if s <= 0.0 {
                    return f64::NAN;
                }
                (0.5 * (d1 * (d1 * s).ln() + d2 * d2.ln() - (d1 + d2) * (d1 * s + d2).ln()) - s.ln() - ln_beta(d1 / 2.0, d2 / 2.0)).exp()
            }
        }
    }
    /// The statistic s >= 0 with f(s) = target, f decreasing from f(0) >= target.
    fn invert(&self, target: f64, f: impl Fn(f64) -> f64) -> f64 {
        if !(target > 0.0 && target < 1.0) {
            return f64::NAN;
        }
        let mut lo = 0.0;
        let mut hi = 1.0;
        let mut guard = 0;
        while f(hi) > target {
            lo = hi;
            hi *= 2.0;
            guard += 1;
            // Past 1e150 the square of the statistic overflows: the quantile is out of range.
            if guard > 1100 || hi > 1e150 {
                return f64::NAN;
            }
        }
        for _ in 0..400 {
            let mid = 0.5 * (lo + hi);
            if mid <= lo || mid >= hi {
                break;
            }
            if f(mid) > target {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        0.5 * (lo + hi)
    }
    /// s with P(S > s) = p (upper quantile).
    fn upper_quantile(&self, p: f64) -> f64 {
        // A symmetric distribution has a negative upper quantile above p = 1/2: reflect it.
        if self.symmetric() && p > 0.5 {
            return -self.invert(1.0 - p, |s| self.tails(s).1);
        }
        self.invert(p, |s| self.tails(s).1)
    }
    /// s >= 0 with the two-sided p equal to p (symmetric distributions).
    fn two_sided_quantile(&self, p: f64) -> f64 {
        self.invert(p, |s| self.two_sided(s))
    }
}

// ---------------------------------------------------------------- inputs

fn num_list(v: &Value, name: &str) -> Vec<f64> {
    let Some(a) = v.as_array() else {
        fail(&format!("'{name}' must be a list of numbers"), Some(&format!("write {name}='[1.2, 3.4, 5.6]'")));
    };
    a.iter()
        .enumerate()
        .map(|(i, x)| match x.as_f64() {
            Some(f) if f.is_finite() => f,
            _ => fail(&format!("'{name}' item {} is not a finite number: {x}", i + 1), Some(&format!("write only numbers in {name}"))),
        })
        .collect()
}

fn input_list(req: &Request, name: &str) -> Vec<f64> {
    match req.inputs.get(name) {
        Some(v) if !v.is_null() => num_list(v, name),
        _ => Vec::new(),
    }
}

fn input_matrix(req: &Request, name: &str, example: &str) -> Vec<Vec<f64>> {
    let Some(a) = req.inputs.get(name).and_then(Value::as_array) else {
        fail(&format!("'{name}' must be a list of lists of numbers"), Some(&format!("write {name}='{example}'")));
    };
    a.iter().enumerate().map(|(i, row)| num_list(row, &format!("{name}[{}]", i + 1))).collect()
}

struct Summary {
    n: usize,
    mean: f64,
    var: f64,
}

fn summarize(x: &[f64]) -> Summary {
    let n = x.len();
    let mean = x.iter().sum::<f64>() / n as f64;
    let ss: f64 = x.iter().map(|v| (v - mean).powi(2)).sum();
    let var = if n > 1 { ss / (n as f64 - 1.0) } else { f64::NAN };
    Summary { n, mean, var }
}

/// Small-sample bias correction for Cohen's d: J(df) = Gamma(df/2) / (sqrt(df/2) Gamma((df-1)/2)).
fn hedges_j(df: f64) -> f64 {
    if df <= 1.0 {
        return f64::NAN;
    }
    (ln_gamma(df / 2.0) - ln_gamma((df - 1.0) / 2.0)).exp() / (df / 2.0).sqrt()
}

fn fx(x: f64) -> Value {
    finite_json(x)
}

fn csv_num(x: f64) -> String {
    if x.is_finite() { format!("{x}") } else { String::new() }
}

struct Ctx {
    alpha: f64,
    confidence: f64,
    alternative: String,
    warnings: Vec<String>,
}

/// The p-value and critical value of a statistic under the chosen alternative.
fn decide(ctx: &Ctx, d: Dist, s: f64) -> (f64, f64, f64, f64, f64) {
    let (lo, up) = d.tails(s);
    let two = d.two_sided(s);
    let (p, crit) = if d.symmetric() {
        match ctx.alternative.as_str() {
            "greater" => (up, d.upper_quantile(ctx.alpha)),
            "less" => (lo, -d.upper_quantile(ctx.alpha)),
            _ => (two, d.two_sided_quantile(ctx.alpha)),
        }
    } else {
        (up, d.upper_quantile(ctx.alpha))
    };
    (p, crit, two, lo, up)
}

fn main() {
    let req = Request::read();
    let test = req.str("test").unwrap_or("welch_t").to_string();
    let alpha = req.f64("alpha").unwrap_or(0.05);
    let confidence = req.f64("confidence").unwrap_or(0.95);
    let alternative = req.str("alternative").unwrap_or("two_sided").to_string();
    if !(alpha > 0.0 && alpha < 1.0) {
        fail(&format!("alpha must lie between 0 and 1, got {alpha}"), Some("write alpha=0.05"));
    }
    if !(confidence > 0.0 && confidence < 1.0) {
        fail(&format!("confidence must lie between 0 and 1, got {confidence}"), Some("write confidence=0.95"));
    }
    if !matches!(alternative.as_str(), "two_sided" | "less" | "greater") {
        fail(&format!("alternative '{alternative}' is not known"), Some("write alternative='\"two_sided\"', '\"less\"' or '\"greater\"'"));
    }
    let mut ctx = Ctx { alpha, confidence, alternative, warnings: Vec::new() };
    let mut v = serde_json::Map::new();
    let mut groups: Vec<Value> = Vec::new();
    let mut csv_groups = String::from("group,n,mean,sd,se,ci_low,ci_high\n");
    let dist: Dist;
    let statistic: f64;
    let mut effect = (String::new(), f64::NAN);

    // A group row: n, mean, sd, se and its own two-sided t interval.
    let group_row = |name: &str, s: &Summary, conf: f64, csv: &mut String| -> Value {
        let sd = s.var.sqrt();
        let se = sd / (s.n as f64).sqrt();
        let half = if s.n > 1 { Dist::T(s.n as f64 - 1.0).two_sided_quantile(1.0 - conf) * se } else { f64::NAN };
        let _ = writeln!(csv, "{name},{},{},{},{},{},{}", s.n, csv_num(s.mean), csv_num(sd), csv_num(se), csv_num(s.mean - half), csv_num(s.mean + half));
        json!({"name": name, "n": s.n, "mean": fx(s.mean), "sd": fx(sd), "se": fx(se), "ci_low": fx(s.mean - half), "ci_high": fx(s.mean + half)})
    };

    match test.as_str() {
        "one_sample_t" | "paired_t" | "two_sample_t" | "welch_t" => {
            let mu0 = req.f64("mu0").unwrap_or(0.0);
            let x = input_list(&req, "x");
            let y = input_list(&req, "y");
            if x.len() < 2 {
                fail(&format!("'x' needs at least 2 values for a t test, got {}", x.len()), Some("write x='[5.1, 4.9, 5.3]'"));
            }
            let (est, se, df, d_eff, d_df);
            if test == "one_sample_t" || test == "paired_t" {
                let data: Vec<f64> = if test == "paired_t" {
                    if y.len() != x.len() {
                        fail(&format!("paired_t needs x and y of the same length, got {} and {}", x.len(), y.len()), Some("give one y per x, in the same order (before and after on the same subject)"));
                    }
                    x.iter().zip(&y).map(|(a, b)| a - b).collect()
                } else {
                    x.clone()
                };
                let s = summarize(&data);
                let sd = s.var.sqrt();
                if !(sd > 0.0) {
                    fail("all values (or all differences) are equal: the standard deviation is 0 and t is undefined", Some("give data with some spread, or no test is needed"));
                }
                if test == "paired_t" {
                    groups.push(group_row("x", &summarize(&x), confidence, &mut csv_groups));
                    groups.push(group_row("y", &summarize(&y), confidence, &mut csv_groups));
                    groups.push(group_row("x - y", &s, confidence, &mut csv_groups));
                } else {
                    groups.push(group_row("x", &s, confidence, &mut csv_groups));
                }
                est = s.mean;
                se = sd / (s.n as f64).sqrt();
                df = s.n as f64 - 1.0;
                d_eff = (s.mean - mu0) / sd;
                d_df = df;
                v.insert("n_total".into(), json!(s.n));
            } else {
                if y.len() < 2 {
                    fail(&format!("'y' needs at least 2 values for a two-sample t test, got {}", y.len()), Some("write y='[4.2, 4.8, 4.5]'"));
                }
                let (a, b) = (summarize(&x), summarize(&y));
                groups.push(group_row("x", &a, confidence, &mut csv_groups));
                groups.push(group_row("y", &b, confidence, &mut csv_groups));
                let (n1, n2) = (a.n as f64, b.n as f64);
                est = a.mean - b.mean;
                let pooled_df = n1 + n2 - 2.0;
                let sp2 = ((n1 - 1.0) * a.var + (n2 - 1.0) * b.var) / pooled_df;
                if test == "two_sample_t" {
                    if !(sp2 > 0.0) {
                        fail("both groups have zero spread: the pooled standard deviation is 0 and t is undefined", Some("give data with some spread"));
                    }
                    se = (sp2 * (1.0 / n1 + 1.0 / n2)).sqrt();
                    df = pooled_df;
                    d_eff = (est - mu0) / sp2.sqrt();
                    let ratio = a.var.max(b.var) / a.var.min(b.var);
                    if !ratio.is_finite() {
                        ctx.warnings.push("one group has zero spread and the other does not; Student's pooled t assumes equal variances, use welch_t".into());
                    } else if ratio > 4.0 {
                        ctx.warnings.push(format!("the group variances differ by a factor {ratio:.3}; Student's pooled t assumes equal variances, use welch_t"));
                    }
                } else {
                    let (v1, v2) = (a.var / n1, b.var / n2);
                    if !(v1 + v2 > 0.0) {
                        fail("both groups have zero spread: the standard error is 0 and t is undefined", Some("give data with some spread"));
                    }
                    se = (v1 + v2).sqrt();
                    // Welch-Satterthwaite.
                    df = (v1 + v2).powi(2) / (v1 * v1 / (n1 - 1.0) + v2 * v2 / (n2 - 1.0));
                    d_eff = (est - mu0) / ((a.var + b.var) / 2.0).sqrt();
                }
                d_df = pooled_df;
                v.insert("n_total".into(), json!(a.n + b.n));
                v.insert("pooled_sd".into(), fx(sp2.sqrt()));
            }
            if !(se.is_finite() && est.is_finite() && df.is_finite()) {
                fail("the values are too large to square without overflow: mean or spread is not finite", Some("rescale the data (subtract a common offset or change the unit) and run again"));
            }
            statistic = (est - mu0) / se;
            dist = Dist::T(df);
            let half = dist.two_sided_quantile(1.0 - confidence) * se;
            v.insert("estimate".into(), fx(est));
            v.insert("null_value".into(), fx(mu0));
            v.insert("se".into(), fx(se));
            v.insert("ci_low".into(), fx(est - half));
            v.insert("ci_high".into(), fx(est + half));
            v.insert("cohen_d".into(), fx(d_eff));
            v.insert("hedges_g".into(), fx(d_eff * hedges_j(d_df)));
            effect = ("Cohen's d".into(), d_eff);
            if x.len() + y.len() < 6 {
                ctx.warnings.push("very small samples: the t test leans entirely on the data being near normal".into());
            }
        }
        "anova" => {
            let g = input_matrix(&req, "groups", "[[1.0, 2.0, 3.0], [4.0, 5.0, 6.0]]");
            if g.len() < 2 {
                fail(&format!("one-way ANOVA needs at least 2 groups, got {}", g.len()), Some("write groups='[[1,2,3],[4,5,6]]'"));
            }
            if let Some(i) = g.iter().position(|r| r.is_empty()) {
                fail(&format!("group {} is empty", i + 1), Some("remove the empty group or give it values"));
            }
            let k = g.len() as f64;
            let n: usize = g.iter().map(Vec::len).sum();
            if n as f64 <= k {
                fail(&format!("one-way ANOVA needs more values ({n}) than groups ({k})"), Some("give at least one group two or more values"));
            }
            let grand = g.iter().flatten().sum::<f64>() / n as f64;
            let mut ssb = 0.0;
            let mut ssw = 0.0;
            for (i, r) in g.iter().enumerate() {
                let s = summarize(r);
                ssb += s.n as f64 * (s.mean - grand).powi(2);
                ssw += r.iter().map(|x| (x - s.mean).powi(2)).sum::<f64>();
                groups.push(group_row(&format!("group {}", i + 1), &s, confidence, &mut csv_groups));
            }
            if !(ssw > 0.0) {
                fail("every group has zero spread: the within-group mean square is 0 and F is undefined", Some("give data with some spread"));
            }
            let (df1, df2) = (k - 1.0, n as f64 - k);
            let (msb, msw) = (ssb / df1, ssw / df2);
            statistic = msb / msw;
            dist = Dist::F(df1, df2);
            let sst = ssb + ssw;
            let eta2 = ssb / sst;
            let omega2 = (ssb - df1 * msw) / (sst + msw);
            v.insert("eta_squared".into(), fx(eta2));
            v.insert("omega_squared".into(), fx(omega2));
            v.insert("ss_between".into(), fx(ssb));
            v.insert("ss_within".into(), fx(ssw));
            v.insert("ms_between".into(), fx(msb));
            v.insert("ms_within".into(), fx(msw));
            v.insert("grand_mean".into(), fx(grand));
            v.insert("n_total".into(), json!(n));
            let p = dist.tails(statistic).1;
            v.insert(
                "anova_table".into(),
                json!([
                    {"name": "Between groups", "ss": fx(ssb), "df": df1, "ms": fx(msb), "F": fx(statistic), "p": fx(p)},
                    {"name": "Within groups", "ss": fx(ssw), "df": df2, "ms": fx(msw), "F": null, "p": null},
                    {"name": "Total", "ss": fx(sst), "df": df1 + df2, "ms": null, "F": null, "p": null}
                ]),
            );
            let mut csv = String::from("source,ss,df,ms,F,p\n");
            let _ = writeln!(csv, "between,{},{df1},{},{},{}", csv_num(ssb), csv_num(msb), csv_num(statistic), csv_num(p));
            let _ = writeln!(csv, "within,{},{df2},{},,", csv_num(ssw), csv_num(msw));
            let _ = writeln!(csv, "total,{},{},,,", csv_num(sst), df1 + df2);
            let _ = std::fs::write(out("anova_table.csv"), csv);
            effect = ("eta squared".into(), eta2);
            if ctx.alternative != "two_sided" {
                ctx.warnings.push("alternative is ignored for ANOVA: the F test is upper-tailed".into());
            }
        }
        "chi2_gof" | "chi2_independence" => {
            let mut cells: Vec<Value> = Vec::new();
            let mut csv = String::from("cell,observed,expected,pearson_residual,contribution\n");
            let mut chi2 = 0.0;
            let mut low_e = 0usize;
            let total: f64;
            let df: f64;
            let mut add = |name: String, o: f64, e: f64, yates: bool, chi2: &mut f64| {
                let dev = if yates { ((o - e).abs() - 0.5).max(0.0) } else { (o - e).abs() };
                let contrib = dev * dev / e;
                *chi2 += contrib;
                let res = (o - e) / e.sqrt();
                if e < 5.0 {
                    low_e += 1;
                }
                let _ = writeln!(csv, "{name},{},{},{},{}", csv_num(o), csv_num(e), csv_num(res), csv_num(contrib));
                cells.push(json!({"name": name, "observed": fx(o), "expected": fx(e), "residual": fx(res), "contribution": fx(contrib)}));
            };
            if test == "chi2_gof" {
                let obs = input_list(&req, "observed");
                if obs.len() < 2 {
                    fail(&format!("'observed' needs at least 2 categories, got {}", obs.len()), Some("write observed='[30, 10, 20]'"));
                }
                if let Some(o) = obs.iter().find(|o| **o < 0.0) {
                    fail(&format!("observed counts cannot be negative, got {o}"), Some("give counts (0 or more) per category"));
                }
                total = obs.iter().sum();
                if !(total > 0.0) {
                    fail("observed counts sum to 0", Some("give at least one non-zero count"));
                }
                let mut exp = input_list(&req, "expected");
                if exp.is_empty() {
                    exp = vec![1.0; obs.len()];
                } else if exp.len() != obs.len() {
                    fail(&format!("'expected' has {} entries, 'observed' has {}", exp.len(), obs.len()), Some("give one expected count or proportion per category, or leave expected out for equal shares"));
                }
                if let Some(e) = exp.iter().find(|e| !(**e > 0.0)) {
                    fail(&format!("expected counts or proportions must be above 0, got {e}"), Some("drop or merge categories with zero expected share"));
                }
                let esum: f64 = exp.iter().sum();
                if ((esum - total) / total).abs() > 1e-9 && (esum - 1.0).abs() > 1e-9 {
                    ctx.warnings.push(format!("expected sums to {esum}, observed to {total}: expected was rescaled to the observed total"));
                }
                if obs.iter().any(|o| (o - o.round()).abs() > 1e-9) {
                    ctx.warnings.push("observed has non-integer entries: a chi-square test is for counts".into());
                }
                for (i, (o, e)) in obs.iter().zip(&exp).enumerate() {
                    add(format!("category {}", i + 1), *o, e * total / esum, false, &mut chi2);
                }
                let ddof = req.f64("ddof").unwrap_or(0.0);
                df = obs.len() as f64 - 1.0 - ddof;
                if !(df >= 1.0) {
                    fail(&format!("degrees of freedom k - 1 - ddof = {df} is below 1"), Some("use more categories or a smaller ddof"));
                }
                let w = (chi2 / total).sqrt();
                v.insert("cohens_w".into(), fx(w));
                effect = ("Cohen's w".into(), w);
            } else {
                let t = input_matrix(&req, "table", "[[20, 10], [10, 20]]");
                let r = t.len();
                let c = t.first().map_or(0, Vec::len);
                if r < 2 || c < 2 {
                    fail(&format!("'table' must be at least 2 x 2, got {r} x {c}"), Some("write table='[[20, 10], [10, 20]]' (rows are one factor, columns the other)"));
                }
                if let Some(i) = t.iter().position(|row| row.len() != c) {
                    fail(&format!("row {} of 'table' has {} entries, row 1 has {c}", i + 1, t[i].len()), Some("give every row the same number of columns"));
                }
                if t.iter().flatten().any(|x| *x < 0.0) {
                    fail("table counts cannot be negative", Some("give counts (0 or more) in every cell"));
                }
                let rows: Vec<f64> = t.iter().map(|row| row.iter().sum()).collect();
                let cols: Vec<f64> = (0..c).map(|j| t.iter().map(|row| row[j]).sum()).collect();
                total = rows.iter().sum();
                if let Some(i) = rows.iter().position(|s| !(*s > 0.0)) {
                    fail(&format!("row {} of 'table' sums to 0", i + 1), Some("drop the empty row"));
                }
                if let Some(j) = cols.iter().position(|s| !(*s > 0.0)) {
                    fail(&format!("column {} of 'table' sums to 0", j + 1), Some("drop the empty column"));
                }
                let yates = req.bool("yates").unwrap_or(false);
                if yates && !(r == 2 && c == 2) {
                    ctx.warnings.push("Yates' correction applies to 2 x 2 tables only: not applied".into());
                }
                let use_yates = yates && r == 2 && c == 2;
                for i in 0..r {
                    for j in 0..c {
                        add(format!("r{}c{}", i + 1, j + 1), t[i][j], rows[i] * cols[j] / total, use_yates, &mut chi2);
                    }
                }
                df = ((r - 1) * (c - 1)) as f64;
                let cv = (chi2 / (total * (r.min(c) as f64 - 1.0))).sqrt();
                v.insert("cramers_v".into(), fx(cv));
                v.insert("yates_applied".into(), json!(use_yates));
                if r == 2 && c == 2 {
                    v.insert("phi".into(), fx((chi2 / total).sqrt()));
                }
                effect = ("Cramer's V".into(), cv);
            }
            let ncells = cells.len();
            if low_e > 0 {
                ctx.warnings.push(format!("{low_e} of {ncells} expected counts are below 5: the chi-square approximation is rough there"));
            }
            statistic = chi2;
            dist = Dist::Chi2(df);
            v.insert("n_total".into(), fx(total));
            v.insert("cells".into(), Value::Array(cells));
            let _ = std::fs::write(out("cells.csv"), csv);
            if ctx.alternative != "two_sided" {
                ctx.warnings.push("alternative is ignored for chi-square tests: they are upper-tailed".into());
            }
        }
        "p_value" => {
            let s = req.f64("statistic").unwrap_or_else(|| fail("p_value needs 'statistic'", Some("write statistic=2.1")));
            let name = req.str("distribution").unwrap_or("t");
            let df1 = req.f64("df").unwrap_or(f64::NAN);
            let df2 = req.f64("df2").unwrap_or(f64::NAN);
            let need = |d: f64, k: &str| {
                if !(d > 0.0) {
                    fail(&format!("distribution '{name}' needs '{k}' above 0"), Some(&format!("write {k}=10")));
                }
            };
            dist = match name {
                "t" => {
                    need(df1, "df");
                    Dist::T(df1)
                }
                "z" => Dist::Z,
                "chi2" => {
                    need(df1, "df");
                    if s < 0.0 {
                        fail("a chi-square statistic cannot be negative", Some("give the sum of (O - E)^2 / E, which is 0 or more"));
                    }
                    Dist::Chi2(df1)
                }
                "F" => {
                    need(df1, "df");
                    need(df2, "df2");
                    if s < 0.0 {
                        fail("an F statistic cannot be negative", Some("give a ratio of two mean squares, 0 or more"));
                    }
                    Dist::F(df1, df2)
                }
                other => fail(&format!("distribution '{other}' is not known"), Some("write distribution='\"t\"', '\"z\"', '\"chi2\"' or '\"F\"'")),
            };
            statistic = s;
            if !dist.symmetric() && ctx.alternative != "two_sided" {
                ctx.warnings.push("alternative is ignored for chi2 and F: the p-value is the upper tail".into());
            }
        }
        other => fail(&format!("test '{other}' is not known"), Some("write test='\"one_sample_t\"', '\"paired_t\"', '\"two_sample_t\"', '\"welch_t\"', '\"anova\"', '\"chi2_gof\"', '\"chi2_independence\"' or '\"p_value\"'")),
    }

    if !statistic.is_finite() {
        fail("the test statistic is not finite for these data", Some("check the data for zero spread or empty groups"));
    }
    // Above 1e6 degrees of freedom the log-gamma differences inside the incomplete beta and gamma
    // functions lose digits (about 1e-9 relative at 1e6, 1e-7 at 1e8, nonsense by 1e15).
    const DF_MAX: f64 = 1e6;
    match dist {
        Dist::T(n) if n > DF_MAX => fail(&format!("{n:e} degrees of freedom is above the 1e6 this instrument computes accurately"), Some("above 1e6 degrees of freedom t equals the normal to 6 digits: write distribution='\"z\"'")),
        Dist::Chi2(n) if n > DF_MAX => fail(&format!("{n:e} degrees of freedom is above the 1e6 this instrument computes accurately"), Some("use df of 1e6 or less; for larger df compare (chi2 - df)/sqrt(2 df) with distribution='\"z\"'")),
        Dist::F(a, b) if a > DF_MAX || b > DF_MAX => fail(&format!("degrees of freedom {a:e}, {b:e} are above the 1e6 this instrument computes accurately"), Some("use df and df2 of 1e6 or less")),
        _ => {}
    }
    let (p, crit, two, lo, up) = decide(&ctx, dist, statistic);
    if !(p.is_finite() && lo.is_finite() && up.is_finite()) {
        fail("the p-value could not be computed for this statistic and these degrees of freedom", Some("check the statistic and the degrees of freedom; df between 0.1 and 1e6 is the tested range"));
    }
    let reject = p < ctx.alpha;
    let (df, df2) = match dist {
        Dist::T(n) | Dist::Chi2(n) => (fx(n), Value::Null),
        Dist::F(a, b) => (fx(a), fx(b)),
        Dist::Z => (Value::Null, Value::Null),
    };
    v.insert("test".into(), json!(test));
    v.insert("distribution".into(), json!(dist.name()));
    v.insert("statistic".into(), fx(statistic));
    v.insert("df".into(), df);
    v.insert("df2".into(), df2);
    v.insert("p_value".into(), fx(p));
    v.insert("p_two_sided".into(), if dist.symmetric() { fx(two) } else { Value::Null });
    v.insert("p_upper".into(), fx(up));
    v.insert("p_lower".into(), fx(lo));
    v.insert("alternative".into(), json!(if dist.symmetric() { ctx.alternative.as_str() } else { "greater" }));
    v.insert("alpha".into(), fx(ctx.alpha));
    v.insert("confidence".into(), fx(ctx.confidence));
    v.insert("critical_value".into(), fx(crit));
    v.insert("reject_null".into(), json!(reject));
    v.insert("null_retained".into(), json!(!reject));
    v.insert("effect_size_name".into(), if effect.0.is_empty() { Value::Null } else { json!(effect.0) });
    v.insert("effect_size".into(), fx(effect.1));
    if !groups.is_empty() {
        v.insert("groups".into(), Value::Array(groups));
        let _ = std::fs::write(out("groups.csv"), csv_groups);
    }
    for k in ["estimate", "null_value", "se", "ci_low", "ci_high", "cohen_d", "hedges_g", "eta_squared", "omega_squared", "cohens_w", "cramers_v", "pooled_sd", "n_total"] {
        v.entry(k).or_insert(Value::Null);
    }

    // The null distribution with the statistic and the rejection boundary, as a curve.
    let (a, b) = match dist {
        Dist::T(_) | Dist::Z => {
            let m = (statistic.abs() * 1.25).max(crit.abs() * 1.25).clamp(4.0, 60.0);
            (-m, m)
        }
        Dist::Chi2(k) => (0.0, (statistic * 1.25).max(crit * 1.25).max(k + 6.0 * (2.0 * k).sqrt()).min(1e7)),
        Dist::F(_, _) => (0.0, (statistic * 1.25).max(crit * 1.25).max(5.0).min(1e7)),
    };
    let mut curve = String::from("statistic,pdf,p_upper\n");
    for i in 0..=400 {
        let s = a + (b - a) * i as f64 / 400.0;
        let _ = writeln!(curve, "{},{},{}", csv_num(s), csv_num(dist.pdf(s)), csv_num(dist.tails(s).1));
    }
    let _ = std::fs::write(out("null_distribution.csv"), curve);
    let mut summary = String::from("reading,value\n");
    for (k, x) in &v {
        if let Some(f) = x.as_f64() {
            let _ = writeln!(summary, "{k},{}", csv_num(f));
        }
    }
    let _ = std::fs::write(out("summary.csv"), summary);

    let shown = if statistic.abs() >= 1e6 { format!("{statistic:.4e}") } else { format!("{statistic:.4}") };
    let headline = format!(
        "{} = {} ({}), p = {:.4e}: {} at alpha = {}",
        dist.name(),
        shown,
        match dist {
            Dist::T(n) => format!("df {n:.4}"),
            Dist::Chi2(n) => format!("df {n}"),
            Dist::F(a, b) => format!("df {a}, {b}"),
            Dist::Z => "normal".into(),
        },
        p,
        if reject { "H0 rejected" } else { "H0 kept" },
        ctx.alpha
    );
    v.insert("summary".into(), json!(headline));
    v.insert("warnings".into(), json!(ctx.warnings));
    done(Value::Object(v))
}
