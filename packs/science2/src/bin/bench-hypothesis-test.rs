#![forbid(unsafe_code)]
//! Classical and exact hypothesis tests:
//! - Parametric: one-sample, paired and two-sample t (Student and Welch), one-way ANOVA,
//!   chi-square goodness of fit and independence, and plain p-values from t, z, chi-square, F.
//! - Exact & nonparametric (v0.2.0): Fisher's exact 2x2 test (with exact conditional odds-ratio CI
//!   and exact conditional Poisson rate-ratio CI), exact two-sample Poisson rate-ratio test,
//!   exact binomial test (Clopper-Pearson & Wilson CIs), Mann-Whitney U / Wilcoxon rank-sum
//!   (exact DP for small untied samples, tie-corrected asymptotic normal otherwise, rank-biserial
//!   correlation & Hodges-Lehmann shift), and two-sample Kolmogorov-Smirnov (exact Smirnov
//!   lattice-path recurrence for untied samples, asymptotic Kolmogorov series otherwise).
//! - Optional `csv` file input (fingerprinted by the kernel via `format: "bench-file"`) with
//!   `x_col`, `y_col`, `group_col`, `group_a`, `group_b`, `skip_rows`.

use bench_protocol::{Request, done, fail, out};
use bench_science::finite_json;
use serde_json::{Value, json};
use std::collections::BTreeMap;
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

fn ln_choose(n: u64, k: u64) -> f64 {
    if k > n {
        return f64::NEG_INFINITY;
    }
    if k == 0 || k == n {
        return 0.0;
    }
    ln_gamma(n as f64 + 1.0) - ln_gamma(k as f64 + 1.0) - ln_gamma((n - k) as f64 + 1.0)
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

/// Inverse regularized incomplete beta: x in (0, 1) with I_x(a, b) = p.
fn inv_beta(p: f64, a: f64, b: f64) -> f64 {
    if p <= 0.0 {
        return 0.0;
    }
    if p >= 1.0 {
        return 1.0;
    }
    let mut lo = 0.0_f64;
    let mut hi = 1.0_f64;
    for _ in 0..100 {
        let mid = 0.5 * (lo + hi);
        if mid <= lo || mid >= hi {
            break;
        }
        let (cdf, _) = inc_beta(a, b, mid, 1.0 - mid);
        if cdf < p {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    0.5 * (lo + hi)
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

// ---------------------------------------------------------------- exact & nonparametric math

/// Clopper-Pearson exact confidence interval for binomial proportion k / n.
fn clopper_pearson(k: u64, n: u64, confidence: f64) -> (f64, f64) {
    let tail = 0.5 * (1.0 - confidence);
    let lo = if k == 0 { 0.0 } else { inv_beta(tail, k as f64, (n - k + 1) as f64) };
    let hi = if k >= n { 1.0 } else { inv_beta(1.0 - tail, (k + 1) as f64, (n - k) as f64) };
    (lo, hi)
}

/// Wilson score confidence interval for binomial proportion k / n.
fn wilson_ci(k: u64, n: u64, confidence: f64) -> (f64, f64) {
    let nf = n as f64;
    let p = k as f64 / nf;
    let z = Dist::Z.two_sided_quantile(1.0 - confidence);
    let z2 = z * z;
    let denom = 1.0 + z2 / nf;
    let center = (p + z2 / (2.0 * nf)) / denom;
    let half = (z / denom) * (p * (1.0 - p) / nf + z2 / (4.0 * nf * nf)).sqrt();
    ((center - half).clamp(0.0, 1.0), (center + half).clamp(0.0, 1.0))
}

/// Exact binomial PMF log P(X = k) for X ~ Bin(n, p).
fn ln_binom_pmf(k: u64, n: u64, p: f64) -> f64 {
    if p <= 0.0 {
        return if k == 0 { 0.0 } else { f64::NEG_INFINITY };
    }
    if p >= 1.0 {
        return if k == n { 0.0 } else { f64::NEG_INFINITY };
    }
    ln_choose(n, k) + (k as f64) * p.ln() + ((n - k) as f64) * (1.0 - p).ln()
}

/// Exact binomial test (p_lower = P(X<=k), p_upper = P(X>=k), p_two_sided via exact prob ordering).
fn exact_binomial_tails(k: u64, n: u64, p0: f64) -> (f64, f64, f64) {
    // Exact lower/upper tails via regularized incomplete beta work for ANY n (even n = 10^9):
    // P(X <= k) = I_{1-p0}(n - k, k + 1), P(X >= k) = I_{p0}(k, n - k + 1).
    let p_lower = if k >= n {
        1.0
    } else if p0 <= 0.0 {
        1.0
    } else if p0 >= 1.0 {
        0.0
    } else {
        inc_beta((n - k) as f64, (k + 1) as f64, 1.0 - p0, p0).0
    };
    let p_upper = if k == 0 {
        1.0
    } else if p0 <= 0.0 {
        0.0
    } else if p0 >= 1.0 {
        1.0
    } else {
        inc_beta(k as f64, (n - k + 1) as f64, p0, 1.0 - p0).0
    };

    // Two-sided exact p-value: sum of PMFs <= P(X=k) (matches R binom.test & scipy binomtest).
    let p_two = if p0 <= 0.0 {
        if k == 0 { 1.0 } else { 0.0 }
    } else if p0 >= 1.0 {
        if k == n { 1.0 } else { 0.0 }
    } else if n <= 500_000 {
        let lp_obs = ln_binom_pmf(k, n, p0);
        let cutoff = lp_obs + 1e-12;
        let mut sum = 0.0_f64;
        for j in 0..=n {
            let lp = ln_binom_pmf(j, n, p0);
            if lp <= cutoff {
                sum += lp.exp();
            }
        }
        sum.min(1.0)
    } else {
        // For very large n > 500k, binary-search the opposite tail threshold where PMF <= PMF(k).
        let mode = (((n as f64 + 1.0) * p0).floor() as u64).min(n);
        let lp_obs = ln_binom_pmf(k, n, p0);
        let cutoff = lp_obs + 1e-12;
        if k == mode {
            1.0
        } else if k < mode {
            // Lower tail is k; find smallest j in (mode..=n) with ln_pmf(j) <= cutoff.
            let mut lo = mode;
            let mut hi = n;
            if ln_binom_pmf(n, n, p0) > cutoff {
                p_lower.min(1.0)
            } else {
                while lo < hi {
                    let mid = lo + (hi - lo) / 2;
                    if ln_binom_pmf(mid, n, p0) <= cutoff {
                        hi = mid;
                    } else {
                        lo = mid + 1;
                    }
                }
                let opp = inc_beta(lo as f64, (n - lo + 1) as f64, p0, 1.0 - p0).0;
                (p_lower + opp).min(1.0)
            }
        } else {
            // Upper tail is k; find largest j in (0..=mode) with ln_pmf(j) <= cutoff.
            let mut lo = 0_u64;
            let mut hi = mode;
            if ln_binom_pmf(0, n, p0) > cutoff {
                p_upper.min(1.0)
            } else {
                while lo < hi {
                    let mid = lo + (hi - lo + 1) / 2;
                    if ln_binom_pmf(mid, n, p0) <= cutoff {
                        lo = mid;
                    } else {
                        hi = mid - 1;
                    }
                }
                let opp = inc_beta((n - lo) as f64, (lo + 1) as f64, 1.0 - p0, p0).0;
                (p_upper + opp).min(1.0)
            }
        }
    };
    (p_lower.clamp(0.0, 1.0), p_upper.clamp(0.0, 1.0), p_two.clamp(0.0, 1.0))
}

/// Noncentral hypergeometric upper/lower tail probabilities P_omega(X >= a) and P_omega(X <= a).
fn nchypergeom_tails(a: u64, r1: u64, r2: u64, c1: u64, k_min: u64, k_max: u64, ln_omega: f64) -> (f64, f64) {
    let mut max_lw = f64::NEG_INFINITY;
    let mut lws = Vec::with_capacity((k_max - k_min + 1) as usize);
    for k in k_min..=k_max {
        let lw = ln_choose(r1, k) + ln_choose(r2, c1 - k) + (k as f64) * ln_omega;
        if lw > max_lw {
            max_lw = lw;
        }
        lws.push(lw);
    }
    let mut total = 0.0_f64;
    let mut lo_sum = 0.0_f64;
    let mut hi_sum = 0.0_f64;
    for (idx, lw) in lws.into_iter().enumerate() {
        let k = k_min + idx as u64;
        let w = (lw - max_lw).exp();
        total += w;
        if k <= a {
            lo_sum += w;
        }
        if k >= a {
            hi_sum += w;
        }
    }
    ((lo_sum / total).clamp(0.0, 1.0), (hi_sum / total).clamp(0.0, 1.0))
}

/// Exact conditional confidence interval for the 2x2 odds ratio via noncentral hypergeometric inversion.
fn fisher_or_ci(a: u64, r1: u64, r2: u64, c1: u64, k_min: u64, k_max: u64, confidence: f64) -> (f64, f64) {
    let tail = 0.5 * (1.0 - confidence);
    let ci_low = if a <= k_min {
        0.0
    } else {
        // Solve P_omega(X >= a) = tail; P_omega(X >= a) is strictly increasing in ln_omega.
        let mut lo = -1.0_f64;
        let mut hi = 1.0_f64;
        while nchypergeom_tails(a, r1, r2, c1, k_min, k_max, lo).1 > tail && lo > -500.0 {
            lo *= 2.0;
        }
        while nchypergeom_tails(a, r1, r2, c1, k_min, k_max, hi).1 < tail && hi < 500.0 {
            hi *= 2.0;
        }
        for _ in 0..80 {
            let mid = 0.5 * (lo + hi);
            if nchypergeom_tails(a, r1, r2, c1, k_min, k_max, mid).1 < tail {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        (0.5 * (lo + hi)).exp()
    };
    let ci_high = if a >= k_max {
        f64::INFINITY
    } else {
        // Solve P_omega(X <= a) = tail; P_omega(X <= a) is strictly decreasing in ln_omega.
        let mut lo = -1.0_f64;
        let mut hi = 1.0_f64;
        while nchypergeom_tails(a, r1, r2, c1, k_min, k_max, lo).0 < tail && lo > -500.0 {
            lo *= 2.0;
        }
        while nchypergeom_tails(a, r1, r2, c1, k_min, k_max, hi).0 > tail && hi < 500.0 {
            hi *= 2.0;
        }
        for _ in 0..80 {
            let mid = 0.5 * (lo + hi);
            if nchypergeom_tails(a, r1, r2, c1, k_min, k_max, mid).0 > tail {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        (0.5 * (lo + hi)).exp()
    };
    (ci_low, ci_high)
}

/// Exact Mann-Whitney U null PMF counts for untied samples (n1, n2) via exact DP.
/// Returns `counts[u]` for `u in 0..=(n1 * n2)` summing to C(n1 + n2, n1).
fn mann_whitney_exact_counts(n1: usize, n2: usize) -> Vec<f64> {
    let max_u = n1 * n2;
    let total = n1 + n2;
    let mut dp = vec![vec![0.0_f64; max_u + 1]; n1 + 1];
    dp[0][0] = 1.0;
    for step in 1..=total {
        let a_max = n1.min(step);
        for a in (1..=a_max).rev() {
            let b = step - a;
            if b > n2 {
                continue;
            }
            let u_hi = (a * b).min(max_u);
            for u in b..=u_hi {
                let add = dp[a - 1][u - b];
                if add != 0.0 {
                    dp[a][u] += add;
                }
            }
        }
    }
    dp.pop().unwrap()
}

/// Exact two-sample Kolmogorov-Smirnov p-value via complement lattice-path probability recurrence.
/// Never overflows and avoids catastrophic cancellation near p = 0.
fn ks_exact_p(n1: usize, n2: usize, d_stat: f64, mode: &str) -> f64 {
    if d_stat <= 0.0 {
        return 1.0;
    }
    let eps = 1e-12;
    let (f1, f2) = (n1 as f64, n2 as f64);
    let outside = |i: usize, j: usize| -> bool {
        let diff = (i as f64) / f1 - (j as f64) / f2;
        match mode {
            "greater" => diff >= d_stat - eps,
            "less" => -diff >= d_stat - eps,
            _ => diff.abs() >= d_stat - eps,
        }
    };
    let mut prev = vec![0.0_f64; n2 + 1];
    let mut curr = vec![0.0_f64; n2 + 1];
    for i in 0..=n1 {
        for j in 0..=n2 {
            if i == 0 && j == 0 {
                curr[0] = 0.0;
            } else if outside(i, j) {
                curr[j] = 1.0;
            } else {
                let s = (i + j) as f64;
                let from_i = if i > 0 { (i as f64 / s) * prev[j] } else { 0.0 };
                let from_j = if j > 0 { (j as f64 / s) * curr[j - 1] } else { 0.0 };
                curr[j] = from_i + from_j;
            }
        }
        std::mem::swap(&mut prev, &mut curr);
    }
    prev[n2].clamp(0.0, 1.0)
}

/// Asymptotic two-sided Kolmogorov survival probability Q_KS(lambda).
fn ks_asymptotic_two_sided(n1: usize, n2: usize, d: f64) -> f64 {
    if d <= 0.0 {
        return 1.0;
    }
    let ne = (n1 as f64 * n2 as f64) / (n1 + n2) as f64;
    let sq = ne.sqrt();
    let lam = (sq + 0.12 + 0.11 / sq) * d;
    if lam <= 0.0 {
        return 1.0;
    }
    let mut sum = 0.0_f64;
    let a2 = -2.0 * lam * lam;
    for k in 1..=200 {
        let term = (a2 * (k * k) as f64).exp();
        if k % 2 == 1 {
            sum += term;
        } else {
            sum -= term;
        }
        if term < 1e-16 * sum.abs().max(1e-300) {
            break;
        }
    }
    (2.0 * sum).clamp(0.0, 1.0)
}

/// Asymptotic one-sided Smirnov survival probability exp(-2 * lambda^2).
fn ks_asymptotic_one_sided(n1: usize, n2: usize, d: f64) -> f64 {
    if d <= 0.0 {
        return 1.0;
    }
    let ne = (n1 as f64 * n2 as f64) / (n1 + n2) as f64;
    let sq = ne.sqrt();
    let lam = (sq + 0.12 + 0.11 / sq) * d;
    (-2.0 * lam * lam).exp().clamp(0.0, 1.0)
}

// ---------------------------------------------------------------- CSV input loader

fn parse_csv_row(line: &str) -> Vec<String> {
    let mut fields = Vec::new();
    let mut cur = String::new();
    let mut in_quotes = false;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        if in_quotes {
            if c == '"' {
                if chars.peek() == Some(&'"') {
                    chars.next();
                    cur.push('"');
                } else {
                    in_quotes = false;
                }
            } else {
                cur.push(c);
            }
        } else if c == '"' && cur.is_empty() {
            in_quotes = true;
        } else if c == ',' {
            fields.push(cur.trim().to_string());
            cur.clear();
        } else {
            cur.push(c);
        }
    }
    fields.push(cur.trim().to_string());
    fields
}

struct CsvSamples {
    x: Vec<f64>,
    y: Vec<f64>,
    groups: Vec<(String, Vec<f64>)>,
    rows_read: usize,
}

fn load_csv_samples(req: &Request) -> Option<CsvSamples> {
    let path = req.str("csv")?;
    let raw = std::fs::read_to_string(path).unwrap_or_else(|e| fail(&format!("cannot read csv '{path}': {e}"), Some("pass csv=\"@r0001/file.csv\" from invntr import or table_query")));
    let text = raw.strip_prefix('\u{feff}').unwrap_or(&raw);
    let skip_rows = req.inputs.get("skip_rows").and_then(Value::as_u64).unwrap_or(0) as usize;
    let mut lines = text.lines().skip(skip_rows).filter(|l| !l.trim().is_empty());
    let header_line = lines.next().unwrap_or_else(|| fail("csv has no header row after skip_rows", Some("check skip_rows and the CSV contents")));
    let header = parse_csv_row(header_line);
    let find_col = |name: &str| -> usize {
        header.iter().position(|h| h == name).unwrap_or_else(|| {
            fail(&format!("csv has no column '{name}'; header has: {}", header.join(", ")), Some("pass x_col / y_col / group_col matching a header name, or set skip_rows"))
        })
    };

    let x_name = req.str("x_col").unwrap_or_else(|| header.first().map(String::as_str).unwrap_or(""));
    let xi = find_col(x_name);

    if let Some(g_name) = req.str("group_col") {
        let gi = find_col(g_name);
        let mut by_group: BTreeMap<String, Vec<f64>> = BTreeMap::new();
        let mut rows_read = 0usize;
        for line in lines {
            let cols = parse_csv_row(line);
            let Some(gval) = cols.get(gi).filter(|s| !s.is_empty()) else { continue };
            let Some(Ok(xv)) = cols.get(xi).map(|s| s.parse::<f64>()) else { continue };
            if xv.is_finite() {
                by_group.entry(gval.clone()).or_default().push(xv);
                rows_read += 1;
            }
        }
        let groups: Vec<(String, Vec<f64>)> = by_group.into_iter().collect();
        let (x, y) = if let (Some(ga), Some(gb)) = (req.str("group_a"), req.str("group_b")) {
            let xv = groups.iter().find(|(k, _)| k == ga).map(|(_, v)| v.clone()).unwrap_or_else(|| {
                fail(&format!("group_a '{ga}' not found in column '{g_name}'"), Some("check group labels in the CSV"))
            });
            let yv = groups.iter().find(|(k, _)| k == gb).map(|(_, v)| v.clone()).unwrap_or_else(|| {
                fail(&format!("group_b '{gb}' not found in column '{g_name}'"), Some("check group labels in the CSV"))
            });
            (xv, yv)
        } else if groups.len() == 2 {
            (groups[0].1.clone(), groups[1].1.clone())
        } else {
            (groups.first().map(|(_, v)| v.clone()).unwrap_or_default(), Vec::new())
        };
        return Some(CsvSamples { x, y, groups, rows_read });
    }

    let yi = req.str("y_col").map(&find_col);
    let mut x = Vec::new();
    let mut y = Vec::new();
    let mut rows_read = 0usize;
    for line in lines {
        let cols = parse_csv_row(line);
        let mut used = false;
        if let Some(Ok(xv)) = cols.get(xi).map(|s| s.parse::<f64>()) {
            if xv.is_finite() {
                x.push(xv);
                used = true;
            }
        }
        if let Some(j) = yi {
            if let Some(Ok(yv)) = cols.get(j).map(|s| s.parse::<f64>()) {
                if yv.is_finite() {
                    y.push(yv);
                    used = true;
                }
            }
        }
        if used {
            rows_read += 1;
        }
    }
    Some(CsvSamples { x, y, groups: Vec::new(), rows_read })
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

fn as_nonneg_u64(x: f64, label: &str) -> u64 {
    if !x.is_finite() || x < 0.0 || (x - x.round()).abs() > 1e-9 || x > 1e15 {
        fail(&format!("{label} must be a non-negative integer count, got {x}"), Some("give integer counts >= 0"));
    }
    x.round() as u64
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

fn write_summary_csv(v: &serde_json::Map<String, Value>) {
    let mut summary = String::from("reading,value\n");
    for (k, x) in v {
        if let Some(f) = x.as_f64() {
            let _ = writeln!(summary, "{k},{}", csv_num(f));
        }
    }
    let _ = std::fs::write(out("summary.csv"), summary);
}

fn fill_standard_nulls(v: &mut serde_json::Map<String, Value>) {
    for k in [
        "df", "df2", "critical_value", "estimate", "null_value", "se", "ci_low", "ci_high",
        "cohen_d", "hedges_g", "eta_squared", "omega_squared", "cohens_w", "cramers_v", "pooled_sd", "n_total",
    ] {
        v.entry(k).or_insert(Value::Null);
    }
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

    let csv_samples = load_csv_samples(&req);
    let mut ctx = Ctx { alpha, confidence, alternative, warnings: Vec::new() };
    let mut v = serde_json::Map::new();
    if let Some(ref cs) = csv_samples {
        v.insert("csv_rows_read".into(), json!(cs.rows_read));
    }
    let mut groups: Vec<Value> = Vec::new();
    let mut csv_groups = String::from("group,n,mean,sd,se,ci_low,ci_high\n");

    // A group row: n, mean, sd, se and its own two-sided t interval.
    let group_row = |name: &str, s: &Summary, conf: f64, csv: &mut String| -> Value {
        let sd = s.var.sqrt();
        let se = sd / (s.n as f64).sqrt();
        let half = if s.n > 1 { Dist::T(s.n as f64 - 1.0).two_sided_quantile(1.0 - conf) * se } else { f64::NAN };
        let _ = writeln!(csv, "{name},{},{},{},{},{},{}", s.n, csv_num(s.mean), csv_num(sd), csv_num(se), csv_num(s.mean - half), csv_num(s.mean + half));
        json!({"name": name, "n": s.n, "mean": fx(s.mean), "sd": fx(sd), "se": fx(se), "ci_low": fx(s.mean - half), "ci_high": fx(s.mean + half)})
    };

    // Helper to resolve x/y from either inline arrays or staged CSV.
    let resolve_xy = |req: &Request, cs: &Option<CsvSamples>| -> (Vec<f64>, Vec<f64>) {
        let x_in = input_list(req, "x");
        let y_in = input_list(req, "y");
        if let Some(c) = cs {
            (if x_in.is_empty() { c.x.clone() } else { x_in }, if y_in.is_empty() { c.y.clone() } else { y_in })
        } else {
            (x_in, y_in)
        }
    };

    // ---------------------------------------------------------------- exact & nonparametric tests
    match test.as_str() {
        "fisher_exact" => {
            let t = input_matrix(&req, "table", "[[144, 107711], [1, 33398]]");
            if t.len() != 2 || t[0].len() != 2 || t[1].len() != 2 {
                fail("fisher_exact requires a 2 x 2 table [[a, b], [c, d]] of non-negative integers", Some("write table='[[a, b], [c, d]]'"));
            }
            let a = as_nonneg_u64(t[0][0], "table[1][1]");
            let b = as_nonneg_u64(t[0][1], "table[1][2]");
            let c = as_nonneg_u64(t[1][0], "table[2][1]");
            let d = as_nonneg_u64(t[1][1], "table[2][2]");
            let r1 = a + b;
            let r2 = c + d;
            let c1 = a + c;
            let c2 = b + d;
            let n_tot = r1 + r2;
            if r1 == 0 || r2 == 0 || c1 == 0 || c2 == 0 {
                fail("fisher_exact requires all row and column totals to be > 0", Some("check that no row or column of the 2x2 table sums to 0"));
            }
            let k_min = (r1 + c1).saturating_sub(n_tot);
            let k_max = r1.min(c1);
            let span = k_max - k_min;
            if span > 1_000_000 {
                fail(&format!("fisher_exact hypergeometric support span ({span}) exceeds 1,000,000"), Some("for huge dense contingency tables use chi2_independence or rate_ratio"));
            }
            let ln_denom = ln_choose(n_tot, c1);
            let ln_p = |k: u64| -> f64 { ln_choose(r1, k) + ln_choose(r2, c1 - k) - ln_denom };
            let lp_obs = ln_p(a);
            let cutoff = lp_obs + 1e-12;
            let mut p_lower = 0.0_f64;
            let mut p_upper = 0.0_f64;
            let mut p_two = 0.0_f64;
            for k in k_min..=k_max {
                let lp = ln_p(k);
                let pk = lp.exp();
                if k <= a {
                    p_lower += pk;
                }
                if k >= a {
                    p_upper += pk;
                }
                if lp <= cutoff {
                    p_two += pk;
                }
            }
            p_lower = p_lower.clamp(0.0, 1.0);
            p_upper = p_upper.clamp(0.0, 1.0);
            p_two = p_two.clamp(0.0, 1.0);
            let p = match ctx.alternative.as_str() {
                "less" => p_lower,
                "greater" => p_upper,
                _ => p_two,
            };

            let odds_ratio = if b == 0 || c == 0 {
                if a == 0 || d == 0 { f64::NAN } else { f64::INFINITY }
            } else {
                (a as f64 * d as f64) / (b as f64 * c as f64)
            };
            let (or_lo, or_hi) = if span <= 20_000 {
                fisher_or_ci(a, r1, r2, c1, k_min, k_max, ctx.confidence)
            } else {
                ctx.warnings.push("table support > 20,000: exact noncentral hypergeometric OR CI skipped; using Woolf log-OR CI".into());
                if a > 0 && b > 0 && c > 0 && d > 0 {
                    let z = Dist::Z.two_sided_quantile(1.0 - ctx.confidence);
                    let se_ln = (1.0 / a as f64 + 1.0 / b as f64 + 1.0 / c as f64 + 1.0 / d as f64).sqrt();
                    ((odds_ratio.ln() - z * se_ln).exp(), (odds_ratio.ln() + z * se_ln).exp())
                } else {
                    (f64::NAN, f64::NAN)
                }
            };
            if !odds_ratio.is_finite() {
                ctx.warnings.push("zero cell in off-diagonal: sample odds ratio is unbounded (reported as null; lower CI bound is still finite)".into());
            }

            // Rate ratio (p1/p2) and exact conditional Poisson rate-ratio CI treating row totals as exposures.
            let p1 = a as f64 / r1 as f64;
            let p2 = c as f64 / r2 as f64;
            let rate_ratio = if c == 0 { f64::INFINITY } else { p1 / p2 };
            let (theta_lo, theta_hi) = clopper_pearson(a, a + c, ctx.confidence);
            let rr_lo = if a == 0 { 0.0 } else { (r2 as f64 / r1 as f64) * theta_lo / (1.0 - theta_lo) };
            let rr_hi = if c == 0 || theta_hi >= 1.0 { f64::INFINITY } else { (r2 as f64 / r1 as f64) * theta_hi / (1.0 - theta_hi) };

            let reject = p < ctx.alpha;
            v.insert("test".into(), json!("fisher_exact"));
            v.insert("distribution".into(), json!("hypergeometric"));
            v.insert("statistic".into(), fx(odds_ratio));
            v.insert("odds_ratio".into(), fx(odds_ratio));
            v.insert("estimate".into(), fx(odds_ratio));
            v.insert("ci_low".into(), fx(or_lo));
            v.insert("ci_high".into(), fx(or_hi));
            v.insert("rate_1".into(), fx(p1));
            v.insert("rate_2".into(), fx(p2));
            v.insert("rate_ratio".into(), fx(rate_ratio));
            v.insert("rate_ratio_ci_low".into(), fx(rr_lo));
            v.insert("rate_ratio_ci_high".into(), fx(rr_hi));
            v.insert("p_value".into(), fx(p));
            v.insert("p_two_sided".into(), fx(p_two));
            v.insert("p_lower".into(), fx(p_lower));
            v.insert("p_upper".into(), fx(p_upper));
            v.insert("alternative".into(), json!(ctx.alternative));
            v.insert("alpha".into(), fx(ctx.alpha));
            v.insert("confidence".into(), fx(ctx.confidence));
            v.insert("reject_null".into(), json!(reject));
            v.insert("null_retained".into(), json!(!reject));
            v.insert("effect_size_name".into(), json!("Odds ratio"));
            v.insert("effect_size".into(), fx(odds_ratio));
            v.insert("n_total".into(), json!(n_tot));
            v.insert("table".into(), json!([[a, b], [c, d]]));
            fill_standard_nulls(&mut v);
            let headline = format!(
                "Fisher exact OR = {}, p = {:.4e}: {} at alpha = {}",
                if odds_ratio.is_finite() { format!("{odds_ratio:.4}") } else { "inf".into() },
                p,
                if reject { "H0 rejected" } else { "H0 kept" },
                ctx.alpha
            );
            v.insert("summary".into(), json!(headline));
            v.insert("warnings".into(), json!(ctx.warnings));
            write_summary_csv(&v);
            done(Value::Object(v));
        }

        "rate_ratio" => {
            let counts = input_list(&req, "counts");
            let exposures = input_list(&req, "exposures");
            if counts.len() != 2 || exposures.len() != 2 {
                fail("rate_ratio requires counts=[k1, k2] and exposures=[t1, t2]", Some("write counts='[144, 1]' exposures='[107855, 33399]'"));
            }
            let k1 = as_nonneg_u64(counts[0], "counts[1]");
            let k2 = as_nonneg_u64(counts[1], "counts[2]");
            let t1 = exposures[0];
            let t2 = exposures[1];
            if !(t1 > 0.0 && t2 > 0.0) {
                fail("exposures must both be > 0", Some("write positive exposures=[t1, t2]"));
            }
            let n_events = k1 + k2;
            if n_events == 0 {
                fail("counts sum to 0: cannot test a rate ratio with zero events", Some("provide at least one observed event"));
            }
            let r0 = req.f64("mu0").filter(|&m| m > 0.0).unwrap_or(1.0);
            let p0 = (t1 * r0) / (t1 * r0 + t2);
            let (p_lower, p_upper, p_two) = exact_binomial_tails(k1, n_events, p0);
            let p = match ctx.alternative.as_str() {
                "less" => p_lower,
                "greater" => p_upper,
                _ => p_two,
            };
            let rate1 = k1 as f64 / t1;
            let rate2 = k2 as f64 / t2;
            let rr = if k2 == 0 { f64::INFINITY } else { rate1 / rate2 };
            let (theta_lo, theta_hi) = clopper_pearson(k1, n_events, ctx.confidence);
            let ci_low = if k1 == 0 { 0.0 } else { (t2 / t1) * theta_lo / (1.0 - theta_lo) };
            let ci_high = if k2 == 0 || theta_hi >= 1.0 { f64::INFINITY } else { (t2 / t1) * theta_hi / (1.0 - theta_hi) };
            if !rr.is_finite() {
                ctx.warnings.push("k2 = 0: sample rate ratio and upper CI bound are unbounded (reported as null; lower CI bound is exact)".into());
            }

            let reject = p < ctx.alpha;
            v.insert("test".into(), json!("rate_ratio"));
            v.insert("distribution".into(), json!("binomial_conditional"));
            v.insert("statistic".into(), fx(rr));
            v.insert("estimate".into(), fx(rr));
            v.insert("null_value".into(), fx(r0));
            v.insert("rate_1".into(), fx(rate1));
            v.insert("rate_2".into(), fx(rate2));
            v.insert("rate_ratio".into(), fx(rr));
            v.insert("ci_low".into(), fx(ci_low));
            v.insert("ci_high".into(), fx(ci_high));
            v.insert("p_value".into(), fx(p));
            v.insert("p_two_sided".into(), fx(p_two));
            v.insert("p_lower".into(), fx(p_lower));
            v.insert("p_upper".into(), fx(p_upper));
            v.insert("alternative".into(), json!(ctx.alternative));
            v.insert("alpha".into(), fx(ctx.alpha));
            v.insert("confidence".into(), fx(ctx.confidence));
            v.insert("reject_null".into(), json!(reject));
            v.insert("null_retained".into(), json!(!reject));
            v.insert("effect_size_name".into(), json!("Rate ratio"));
            v.insert("effect_size".into(), fx(rr));
            v.insert("n_total".into(), json!(n_events));
            fill_standard_nulls(&mut v);
            let headline = format!(
                "Poisson rate ratio = {}, p = {:.4e}: {} at alpha = {}",
                if rr.is_finite() { format!("{rr:.4}") } else { "inf".into() },
                p,
                if reject { "H0 rejected" } else { "H0 kept" },
                ctx.alpha
            );
            v.insert("summary".into(), json!(headline));
            v.insert("warnings".into(), json!(ctx.warnings));
            write_summary_csv(&v);
            done(Value::Object(v));
        }

        "binomial" => {
            let k_val = req.f64("k").or_else(|| req.f64("successes")).unwrap_or_else(|| fail("binomial test requires 'k' (successes)", Some("write k=27 n=27 p0=0.5")));
            let n_val = req.f64("n").or_else(|| req.f64("trials")).unwrap_or_else(|| fail("binomial test requires 'n' (trials)", Some("write k=27 n=27 p0=0.5")));
            let k = as_nonneg_u64(k_val, "k");
            let n = as_nonneg_u64(n_val, "n");
            if n == 0 || k > n {
                fail(&format!("binomial test requires 0 <= k <= n and n >= 1, got k={k}, n={n}"), Some("write k and n with 0 <= k <= n"));
            }
            let p0 = req.f64("p0").unwrap_or(0.5);
            if !(0.0..=1.0).contains(&p0) {
                fail(&format!("p0 must be in [0, 1], got {p0}"), Some("write p0=0.5"));
            }
            let (p_lower, p_upper, p_two) = exact_binomial_tails(k, n, p0);
            let p = match ctx.alternative.as_str() {
                "less" => p_lower,
                "greater" => p_upper,
                _ => p_two,
            };
            let est = k as f64 / n as f64;
            let (cp_lo, cp_hi) = clopper_pearson(k, n, ctx.confidence);
            let (w_lo, w_hi) = wilson_ci(k, n, ctx.confidence);
            let reject = p < ctx.alpha;

            v.insert("test".into(), json!("binomial"));
            v.insert("distribution".into(), json!("binomial"));
            v.insert("statistic".into(), json!(k));
            v.insert("k".into(), json!(k));
            v.insert("n".into(), json!(n));
            v.insert("estimate".into(), fx(est));
            v.insert("null_value".into(), fx(p0));
            v.insert("ci_low".into(), fx(cp_lo));
            v.insert("ci_high".into(), fx(cp_hi));
            v.insert("clopper_pearson_low".into(), fx(cp_lo));
            v.insert("clopper_pearson_high".into(), fx(cp_hi));
            v.insert("wilson_low".into(), fx(w_lo));
            v.insert("wilson_high".into(), fx(w_hi));
            v.insert("p_value".into(), fx(p));
            v.insert("p_two_sided".into(), fx(p_two));
            v.insert("p_lower".into(), fx(p_lower));
            v.insert("p_upper".into(), fx(p_upper));
            v.insert("alternative".into(), json!(ctx.alternative));
            v.insert("alpha".into(), fx(ctx.alpha));
            v.insert("confidence".into(), fx(ctx.confidence));
            v.insert("reject_null".into(), json!(reject));
            v.insert("null_retained".into(), json!(!reject));
            v.insert("effect_size_name".into(), json!("Proportion difference (p - p0)"));
            v.insert("effect_size".into(), fx(est - p0));
            v.insert("n_total".into(), json!(n));
            fill_standard_nulls(&mut v);
            let headline = format!(
                "Binomial k = {k}/{n} ({est:.4} vs p0 = {p0}), p = {:.4e}: {} at alpha = {}",
                p,
                if reject { "H0 rejected" } else { "H0 kept" },
                ctx.alpha
            );
            v.insert("summary".into(), json!(headline));
            v.insert("warnings".into(), json!(ctx.warnings));
            write_summary_csv(&v);
            done(Value::Object(v));
        }

        "mann_whitney" => {
            let (x, y) = resolve_xy(&req, &csv_samples);
            if x.is_empty() || y.is_empty() {
                fail("mann_whitney needs non-empty samples x and y (inline or from csv)", Some("write x='[1,2,3]' y='[4,5,6]'"));
            }
            let (n1, n2) = (x.len(), y.len());
            let n_tot = n1 + n2;
            groups.push(group_row("x", &summarize(&x), confidence, &mut csv_groups));
            groups.push(group_row("y", &summarize(&y), confidence, &mut csv_groups));

            let mut combined: Vec<(f64, bool)> = Vec::with_capacity(n_tot);
            for &xv in &x { combined.push((xv, true)); }
            for &yv in &y { combined.push((yv, false)); }
            combined.sort_by(|a, b| a.0.total_cmp(&b.0));

            let mut r1 = 0.0_f64;
            let mut tie_sum = 0.0_f64;
            let mut has_ties = false;
            let mut i = 0usize;
            while i < n_tot {
                let mut j = i + 1;
                while j < n_tot && combined[j].0 == combined[i].0 {
                    j += 1;
                }
                let t = (j - i) as f64;
                if j - i > 1 {
                    has_ties = true;
                    tie_sum += t * t * t - t;
                }
                let avg_rank = 0.5 * ((i + 1) as f64 + j as f64);
                for k in i..j {
                    if combined[k].1 {
                        r1 += avg_rank;
                    }
                }
                i = j;
            }
            let u1 = r1 - (n1 as f64 * (n1 as f64 + 1.0)) / 2.0;
            let n1n2 = (n1 as f64) * (n2 as f64);
            let u2 = n1n2 - u1;
            let mu = 0.5 * n1n2;
            let nf = n_tot as f64;
            let var = (n1n2 / 12.0) * ((nf + 1.0) - if n_tot > 1 { tie_sum / (nf * (nf - 1.0)) } else { 0.0 });
            let continuity = req.bool("continuity").unwrap_or(true);

            let (p_lower, p_upper, p_two, method, z_score) = if !has_ties && n_tot <= 50 && n1 * n2 <= 40_000 {
                let counts = mann_whitney_exact_counts(n1, n2);
                let denom: f64 = counts.iter().sum();
                let u_idx = u1.round() as usize;
                let lo: f64 = counts[..=u_idx].iter().sum::<f64>() / denom;
                let up: f64 = counts[u_idx..].iter().sum::<f64>() / denom;
                let two = (2.0 * lo.min(up)).min(1.0);
                let z = if var > 0.0 { (u1 - mu) / var.sqrt() } else { 0.0 };
                (lo.clamp(0.0, 1.0), up.clamp(0.0, 1.0), two.clamp(0.0, 1.0), "exact", z)
            } else {
                if !(var > 0.0) {
                    fail("all values in x and y are identical: variance of U is 0", Some("give samples with at least two distinct values"));
                }
                let sd = var.sqrt();
                let cc = if continuity { 0.5 } else { 0.0 };
                let z_up = (u1 - mu - cc) / sd;
                let z_lo = (u1 - mu + cc) / sd;
                let p_up = Dist::Z.tails(z_up).1;
                let p_lo = Dist::Z.tails(z_lo).0;
                let z_two = ((u1 - mu).abs() - cc).max(0.0) / sd;
                let p_two = Dist::Z.two_sided(z_two);
                let z_signed = if u1 >= mu { z_two } else { -z_two };
                (p_lo.clamp(0.0, 1.0), p_up.clamp(0.0, 1.0), p_two.clamp(0.0, 1.0), "asymptotic", z_signed)
            };

            let p = match ctx.alternative.as_str() {
                "less" => p_lower,
                "greater" => p_upper,
                _ => p_two,
            };
            let rank_biserial = (2.0 * u1 / n1n2) - 1.0;

            // Hodges-Lehmann location shift = median of all pairwise differences (x_i - y_j).
            let hl = if n1 * n2 <= 250_000 {
                let mut diffs = Vec::with_capacity(n1 * n2);
                for &xv in &x {
                    for &yv in &y {
                        diffs.push(xv - yv);
                    }
                }
                diffs.sort_by(|a, b| a.total_cmp(b));
                let m = diffs.len();
                if m % 2 == 1 { diffs[m / 2] } else { 0.5 * (diffs[m / 2 - 1] + diffs[m / 2]) }
            } else {
                f64::NAN
            };

            let reject = p < ctx.alpha;
            v.insert("test".into(), json!("mann_whitney"));
            v.insert("distribution".into(), json!(if method == "exact" { "mann_whitney_exact" } else { "z" }));
            v.insert("method".into(), json!(method));
            v.insert("statistic".into(), fx(u1));
            v.insert("u1".into(), fx(u1));
            v.insert("u2".into(), fx(u2));
            v.insert("z_score".into(), fx(z_score));
            v.insert("rank_biserial".into(), fx(rank_biserial));
            v.insert("cliffs_delta".into(), fx(rank_biserial));
            v.insert("estimate".into(), fx(hl));
            v.insert("hodges_lehmann".into(), fx(hl));
            v.insert("has_ties".into(), json!(has_ties));
            v.insert("p_value".into(), fx(p));
            v.insert("p_two_sided".into(), fx(p_two));
            v.insert("p_lower".into(), fx(p_lower));
            v.insert("p_upper".into(), fx(p_upper));
            v.insert("alternative".into(), json!(ctx.alternative));
            v.insert("alpha".into(), fx(ctx.alpha));
            v.insert("confidence".into(), fx(ctx.confidence));
            v.insert("reject_null".into(), json!(reject));
            v.insert("null_retained".into(), json!(!reject));
            v.insert("effect_size_name".into(), json!("Rank-biserial correlation"));
            v.insert("effect_size".into(), fx(rank_biserial));
            v.insert("n_total".into(), json!(n_tot));
            v.insert("groups".into(), Value::Array(groups));
            let _ = std::fs::write(out("groups.csv"), csv_groups);
            fill_standard_nulls(&mut v);
            let headline = format!(
                "Mann-Whitney U = {u1:.4} ({method}), r_rb = {rank_biserial:.4}, p = {:.4e}: {} at alpha = {}",
                p,
                if reject { "H0 rejected" } else { "H0 kept" },
                ctx.alpha
            );
            v.insert("summary".into(), json!(headline));
            v.insert("warnings".into(), json!(ctx.warnings));
            write_summary_csv(&v);
            done(Value::Object(v));
        }

        "ks_two_sample" => {
            let (mut x, mut y) = resolve_xy(&req, &csv_samples);
            if x.is_empty() || y.is_empty() {
                fail("ks_two_sample needs non-empty samples x and y (inline or from csv)", Some("write x='[1,2,3]' y='[4,5,6]'"));
            }
            let (n1, n2) = (x.len(), y.len());
            groups.push(group_row("x", &summarize(&x), confidence, &mut csv_groups));
            groups.push(group_row("y", &summarize(&y), confidence, &mut csv_groups));
            x.sort_by(|a, b| a.total_cmp(b));
            y.sort_by(|a, b| a.total_cmp(b));

            let (mut ix, mut iy) = (0usize, 0usize);
            let mut d_plus = 0.0_f64;
            let mut d_minus = 0.0_f64;
            let mut has_ties = false;
            let mut prev_v: Option<f64> = None;
            while ix < n1 || iy < n2 {
                let next_v = match (x.get(ix), y.get(iy)) {
                    (Some(&a), Some(&b)) => a.min(b),
                    (Some(&a), None) => a,
                    (None, Some(&b)) => b,
                    (None, None) => break,
                };
                if prev_v == Some(next_v) {
                    has_ties = true;
                }
                let mut count_here = 0usize;
                while ix < n1 && x[ix] == next_v {
                    ix += 1;
                    count_here += 1;
                }
                while iy < n2 && y[iy] == next_v {
                    iy += 1;
                    count_here += 1;
                }
                if count_here > 1 {
                    has_ties = true;
                }
                prev_v = Some(next_v);
                let diff = (ix as f64 / n1 as f64) - (iy as f64 / n2 as f64);
                if diff > d_plus { d_plus = diff; }
                if -diff > d_minus { d_minus = -diff; }
            }
            let d_two = d_plus.max(d_minus);
            let stat = match ctx.alternative.as_str() {
                "greater" => d_plus,
                "less" => d_minus,
                _ => d_two,
            };

            let use_exact = !has_ties && n1.saturating_mul(n2) <= 200_000;
            let (p_two, p_up, p_lo, method) = if use_exact {
                (
                    ks_exact_p(n1, n2, d_two, "two_sided"),
                    ks_exact_p(n1, n2, d_plus, "greater"),
                    ks_exact_p(n1, n2, d_minus, "less"),
                    "exact",
                )
            } else {
                if has_ties {
                    ctx.warnings.push("ties present in samples: using asymptotic Kolmogorov-Smirnov p-value".into());
                }
                (
                    ks_asymptotic_two_sided(n1, n2, d_two),
                    ks_asymptotic_one_sided(n1, n2, d_plus),
                    ks_asymptotic_one_sided(n1, n2, d_minus),
                    "asymptotic",
                )
            };
            let p = match ctx.alternative.as_str() {
                "greater" => p_up,
                "less" => p_lo,
                _ => p_two,
            };
            let reject = p < ctx.alpha;

            v.insert("test".into(), json!("ks_two_sample"));
            v.insert("distribution".into(), json!(if method == "exact" { "smirnov_exact" } else { "kolmogorov_asymptotic" }));
            v.insert("method".into(), json!(method));
            v.insert("statistic".into(), fx(stat));
            v.insert("d_two_sided".into(), fx(d_two));
            v.insert("d_plus".into(), fx(d_plus));
            v.insert("d_minus".into(), fx(d_minus));
            v.insert("estimate".into(), fx(stat));
            v.insert("has_ties".into(), json!(has_ties));
            v.insert("p_value".into(), fx(p));
            v.insert("p_two_sided".into(), fx(p_two));
            v.insert("p_upper".into(), fx(p_up));
            v.insert("p_lower".into(), fx(p_lo));
            v.insert("alternative".into(), json!(ctx.alternative));
            v.insert("alpha".into(), fx(ctx.alpha));
            v.insert("confidence".into(), fx(ctx.confidence));
            v.insert("reject_null".into(), json!(reject));
            v.insert("null_retained".into(), json!(!reject));
            v.insert("effect_size_name".into(), json!("KS statistic D"));
            v.insert("effect_size".into(), fx(stat));
            v.insert("n_total".into(), json!(n1 + n2));
            v.insert("groups".into(), Value::Array(groups));
            let _ = std::fs::write(out("groups.csv"), csv_groups);
            fill_standard_nulls(&mut v);
            let headline = format!(
                "KS two-sample D = {stat:.4} ({method}), p = {:.4e}: {} at alpha = {}",
                p,
                if reject { "H0 rejected" } else { "H0 kept" },
                ctx.alpha
            );
            v.insert("summary".into(), json!(headline));
            v.insert("warnings".into(), json!(ctx.warnings));
            write_summary_csv(&v);
            done(Value::Object(v));
        }

        _ => {}
    }

    // ---------------------------------------------------------------- classical parametric tests
    let dist: Dist;
    let statistic: f64;
    let mut effect = (String::new(), f64::NAN);

    match test.as_str() {
        "one_sample_t" | "paired_t" | "two_sample_t" | "welch_t" => {
            let mu0 = req.f64("mu0").unwrap_or(0.0);
            let (x, y) = resolve_xy(&req, &csv_samples);
            if x.len() < 2 {
                fail(&format!("'x' needs at least 2 values for a t test, got {}", x.len()), Some("write x='[5.1, 4.9, 5.3]' or pass csv"));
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
                    fail(&format!("'y' needs at least 2 values for a two-sample t test, got {}", y.len()), Some("write y='[4.2, 4.8, 4.5]' or pass csv with y_col / group_col"));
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
            let (g_names, g): (Vec<String>, Vec<Vec<f64>>) = if req.inputs.get("groups").is_some_and(|v| !v.is_null()) {
                let raw = input_matrix(&req, "groups", "[[1.0, 2.0, 3.0], [4.0, 5.0, 6.0]]");
                let names = (0..raw.len()).map(|i| format!("group {}", i + 1)).collect();
                (names, raw)
            } else if let Some(ref cs) = csv_samples {
                (cs.groups.iter().map(|(k, _)| k.clone()).collect(), cs.groups.iter().map(|(_, vals)| vals.clone()).collect())
            } else {
                fail("anova needs 'groups' or a csv with 'group_col' and 'x_col'", Some("write groups='[[1,2,3],[4,5,6]]'"));
            };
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
                groups.push(group_row(&g_names[i], &s, confidence, &mut csv_groups));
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
                ctx.warnings.push(format!("{low_e} of {ncells} expected counts are below 5: the chi-square approximation is rough there (use fisher_exact for 2x2 tables)"));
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
        other => fail(
            &format!("test '{other}' is not known"),
            Some("write test='\"one_sample_t\"', '\"paired_t\"', '\"two_sample_t\"', '\"welch_t\"', '\"anova\"', '\"chi2_gof\"', '\"chi2_independence\"', '\"fisher_exact\"', '\"rate_ratio\"', '\"binomial\"', '\"mann_whitney\"', '\"ks_two_sample\"' or '\"p_value\"'"),
        ),
    }

    if !statistic.is_finite() {
        fail("the test statistic is not finite for these data", Some("check the data for zero spread or empty groups"));
    }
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
    fill_standard_nulls(&mut v);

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
    write_summary_csv(&v);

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
