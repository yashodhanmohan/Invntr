//! Heat exchanger thermal relations: effectiveness-NTU, inverse NTU-effectiveness,
//! log-mean temperature difference (LMTD), and LMTD correction factor F.
//!
//! Sources:
//! - Kays & London (1984), Compact Heat Exchangers, 3rd ed.
//! - Shah & Sekulic (2003), Fundamentals of Heat Exchanger Design, Chapter 3.
//! - Bowman, Mueller & Nagle (1940), Trans. ASME 62(4):283-294.
//! - Shamsundar (1982), Mech. Eng. News 19(3):14-15.
//! - Mason (1954), Proc. 2nd U.S. Natl. Congr. Appl. Mech., pp. 801-805; Baclic (1978), J. Heat Transfer 100:746-747.
//! - Lienhard & Lienhard (2024), A Heat Transfer Textbook, 6th ed., Chapter 3.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Arrangement {
    Counterflow,
    ParallelFlow,
    ShellAndTube1To2n,
    ShellAndTubeNTo2n { shells: u32 },
    CrossflowBothUnmixed,
    CrossflowCmaxMixed,
    CrossflowCminMixed,
    CrossflowBothMixed,
}

impl Arrangement {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Counterflow => "counterflow",
            Self::ParallelFlow => "parallel_flow",
            Self::ShellAndTube1To2n => "shell_and_tube_1_2n",
            Self::ShellAndTubeNTo2n { .. } => "shell_and_tube_n_2n",
            Self::CrossflowBothUnmixed => "crossflow_both_unmixed",
            Self::CrossflowCmaxMixed => "crossflow_cmax_mixed",
            Self::CrossflowCminMixed => "crossflow_cmin_mixed",
            Self::CrossflowBothMixed => "crossflow_both_mixed",
        }
    }
}

/// Lanczos approximation (g = 7, 9 coefficients) for ln Gamma(z), z > 0.
fn ln_gamma(z: f64) -> f64 {
    const COEFFS: [f64; 9] = [
        0.99999999999980993,
        676.5203681218851,
        -1259.1392167224028,
        771.32342877765313,
        -176.61502916214059,
        12.507343278686905,
        -0.13857109526572012,
        9.9843695780195716e-6,
        1.5056327351493116e-7,
    ];
    let z = z - 1.0;
    let mut x = COEFFS[0];
    for (i, &c) in COEFFS.iter().enumerate().skip(1) {
        x += c / (z + i as f64);
    }
    let t = z + 7.5;
    0.5 * (2.0 * std::f64::consts::PI).ln() + (z + 0.5) * t.ln() - t + x.ln()
}

/// Regularized upper incomplete Poisson tails P[n] = sum_{k=n+1}^inf e^{-x} x^k / k! for n = 0..=nmax.
fn poisson_tails(x: f64, nmax: usize) -> Vec<f64> {
    if x <= 0.0 {
        return vec![0.0; nmax + 1];
    }
    let k_top = (nmax + 48).max((x + 12.0 * (x + 1.0).sqrt() + 64.0).ceil() as usize);
    let m = (x.floor() as usize).min(k_top);
    let mut pmf = vec![0.0; k_top + 1];
    // Anchor at the mode where Poisson probability peaks so recurrence neither overflows nor underflows.
    let log_pm = -x + (m as f64) * x.ln() - ln_gamma((m + 1) as f64);
    pmf[m] = log_pm.exp();
    for k in m..k_top {
        let next = pmf[k] * x / ((k + 1) as f64);
        pmf[k + 1] = next;
        if next == 0.0 {
            break;
        }
    }
    for k in (1..=m).rev() {
        let prev = pmf[k] * (k as f64) / x;
        pmf[k - 1] = prev;
        if prev == 0.0 {
            break;
        }
    }
    let mut tails = vec![0.0_f64; nmax + 1];
    let mut acc = 0.0_f64;
    for k in (0..=k_top).rev() {
        if k <= nmax {
            tails[k] = acc.min(1.0);
        }
        acc += pmf[k];
    }
    tails
}

/// Exact Mason (1954) series for crossflow with both fluids unmixed:
/// eps = (1 / (Cr * NTU)) * sum_{n=0}^inf P(n+1, NTU) * P(n+1, Cr * NTU).
fn crossflow_unmixed_mason(ntu: f64, cr: f64) -> f64 {
    if ntu <= 0.0 {
        return 0.0;
    }
    if cr <= 1e-12 {
        return -(-ntu).exp_m1();
    }
    if ntu < 1e-8 {
        return ntu * (1.0 - 0.5 * (1.0 + cr) * ntu);
    }
    if ntu > 5000.0 {
        if (1.0 - cr).abs() < 1e-9 {
            return 1.0 - 1.0 / (std::f64::consts::PI * ntu).sqrt();
        }
        return 1.0;
    }
    let a = ntu;
    let b = cr * ntu;
    let hi = a.max(b);
    let nmax = (hi + 12.0 * (hi + 1.0).sqrt() + 60.0).ceil() as usize;
    let pa = poisson_tails(a, nmax);
    let pb = if (1.0 - cr).abs() < 1e-15 {
        pa.clone()
    } else {
        poisson_tails(b, nmax)
    };
    let s: f64 = pa.iter().zip(pb.iter()).map(|(&x, &y)| x * y).sum();
    (s / b).min(1.0)
}

/// Helper (1 - e^{-u}) / u with cancellation-free behavior around u = 0.
fn phi_expm1(u: f64) -> f64 {
    if u.abs() < 1e-4 {
        1.0 - 0.5 * u + (u * u) / 6.0 - (u * u * u) / 24.0
    } else {
        -(-u).exp_m1() / u
    }
}

fn shell_1_2_eps(ntu: f64, cr: f64) -> f64 {
    if ntu <= 0.0 {
        return 0.0;
    }
    if cr <= 1e-12 {
        return -(-ntu).exp_m1();
    }
    let s = (1.0 + cr * cr).sqrt();
    let gamma = ntu * s;
    let coth_half = if gamma > 40.0 {
        1.0
    } else if gamma < 1e-4 {
        (2.0 / gamma) * (1.0 + gamma * gamma / 12.0)
    } else {
        (1.0 + (-gamma).exp()) / -(-gamma).exp_m1()
    };
    2.0 / (1.0 + cr + s * coth_half)
}

/// Evaluate effectiveness eps(arrangement, NTU, C_r) with C_r in [0, 1].
pub fn effectiveness(arr: Arrangement, ntu: f64, cr: f64) -> f64 {
    if ntu <= 0.0 {
        return 0.0;
    }
    let cr = cr.clamp(0.0, 1.0);
    if cr <= 1e-12 {
        return -(-ntu).exp_m1();
    }
    match arr {
        Arrangement::Counterflow => {
            let u = ntu * (1.0 - cr);
            let t = ntu * phi_expm1(u);
            t / (1.0 + cr * t)
        }
        Arrangement::ParallelFlow => -(-(1.0 + cr) * ntu).exp_m1() / (1.0 + cr),
        Arrangement::ShellAndTube1To2n => shell_1_2_eps(ntu, cr),
        Arrangement::ShellAndTubeNTo2n { shells } => {
            let n = shells.max(1) as f64;
            let eps1 = shell_1_2_eps(ntu / n, cr);
            if shells <= 1 {
                return eps1;
            }
            let delta = 1.0 - cr;
            let eta = eps1 / (1.0 - eps1);
            let x = eta * delta;
            if x.abs() < 1e-7 {
                // Smooth Taylor continuation across the Cr = 1 singularity.
                let poly = 1.0 + 0.5 * (n - 1.0) * x + ((n - 1.0) * (n - 2.0) / 6.0) * x * x;
                let t = n * eta * poly;
                t / (1.0 + t)
            } else {
                let u = n * x.ln_1p();
                let emu = (-u).exp();
                -(-u).exp_m1() / (1.0 - cr * emu)
            }
        }
        Arrangement::CrossflowBothUnmixed => crossflow_unmixed_mason(ntu, cr),
        Arrangement::CrossflowCmaxMixed => {
            let inner = -(-ntu).exp_m1();
            -(-cr * inner).exp_m1() / cr
        }
        Arrangement::CrossflowCminMixed => {
            let inner = -(-cr * ntu).exp_m1() / cr;
            -(-inner).exp_m1()
        }
        Arrangement::CrossflowBothMixed => {
            let a = 1.0 / -(-ntu).exp_m1();
            let y = cr * ntu;
            let b = if y > 1e-4 {
                cr / -(-y).exp_m1() - 1.0 / ntu
            } else {
                (0.5 * y + y * y / 12.0 - y.powi(4) / 720.0) / ntu
            };
            1.0 / (a + b)
        }
    }
}

/// For crossflow with both fluids mixed, return (ntu_peak, eps_peak) because effectiveness
/// rises to a maximum and then decreases asymptotically toward 1/(1 + Cr) as NTU -> infinity.
pub fn crossflow_both_mixed_peak(cr: f64) -> (f64, f64) {
    if cr <= 1e-12 {
        return (f64::INFINITY, 1.0);
    }
    let dg = |n: f64| -> f64 {
        let e1 = (-n).exp();
        let d1 = -(-n).exp_m1();
        let e2 = (-cr * n).exp();
        let d2 = -(-cr * n).exp_m1();
        -(e1 / (d1 * d1)) - (cr * cr * e2 / (d2 * d2)) + 1.0 / (n * n)
    };
    let mut lo = 0.05;
    let mut hi = (200.0 / cr.max(0.01)).max(10.0);
    while dg(hi) <= 0.0 && hi < 1e6 {
        hi *= 2.0;
    }
    for _ in 0..80 {
        let mid = 0.5 * (lo + hi);
        if dg(mid) < 0.0 {
            lo = mid;
        } else {
            hi = mid;
        }
        if hi - lo <= 1e-13 * mid {
            break;
        }
    }
    let n_peak = 0.5 * (lo + hi);
    (n_peak, effectiveness(Arrangement::CrossflowBothMixed, n_peak, cr))
}

/// Thermodynamic maximum effectiveness for (arrangement, C_r).
pub fn max_effectiveness(arr: Arrangement, cr: f64) -> f64 {
    let cr = cr.clamp(0.0, 1.0);
    if cr <= 1e-12 {
        return 1.0;
    }
    match arr {
        Arrangement::Counterflow | Arrangement::CrossflowBothUnmixed => 1.0,
        Arrangement::ParallelFlow => 1.0 / (1.0 + cr),
        Arrangement::ShellAndTube1To2n => 2.0 / (1.0 + cr + (1.0 + cr * cr).sqrt()),
        Arrangement::ShellAndTubeNTo2n { shells } => {
            let n = shells.max(1) as f64;
            let e1_max = 2.0 / (1.0 + cr + (1.0 + cr * cr).sqrt());
            let delta = 1.0 - cr;
            let eta = e1_max / (1.0 - e1_max);
            let x = eta * delta;
            if x.abs() < 1e-7 {
                let poly = 1.0 + 0.5 * (n - 1.0) * x + ((n - 1.0) * (n - 2.0) / 6.0) * x * x;
                let t = n * eta * poly;
                t / (1.0 + t)
            } else {
                let u = n * x.ln_1p();
                let emu = (-u).exp();
                -(-u).exp_m1() / (1.0 - cr * emu)
            }
        }
        Arrangement::CrossflowCmaxMixed => -(-cr).exp_m1() / cr,
        Arrangement::CrossflowCminMixed => -(-1.0 / cr).exp_m1(),
        Arrangement::CrossflowBothMixed => crossflow_both_mixed_peak(cr).1,
    }
}

/// Invert eps(arrangement, NTU, C_r) = eps for NTU > 0.
pub fn ntu_from_effectiveness(arr: Arrangement, eps: f64, cr: f64) -> Result<f64, String> {
    if !eps.is_finite() || eps <= 0.0 {
        return Err(format!("effectiveness ({eps}) must be > 0 (dimensionless)"));
    }
    let cr = cr.clamp(0.0, 1.0);
    let eps_max = max_effectiveness(arr, cr);
    if matches!(arr, Arrangement::CrossflowBothMixed) && cr > 1e-12 {
        let (n_peak, e_peak) = crossflow_both_mixed_peak(cr);
        if eps > e_peak * (1.0 + 1e-12) {
            return Err(format!(
                "target effectiveness eps = {eps:.5} (dimensionless) exceeds maximum achievable peak eps_max = {e_peak:.5} (dimensionless) at NTU_peak = {n_peak:.3} for crossflow_both_mixed at C_r = {cr:.4}"
            ));
        }
        if (eps - e_peak).abs() <= 1e-11 * e_peak {
            return Ok(n_peak);
        }
        // Bisection on strictly increasing branch [0, n_peak].
        let mut lo = 0.0;
        let mut hi = n_peak;
        for _ in 0..90 {
            let mid = 0.5 * (lo + hi);
            let val = effectiveness(arr, mid, cr);
            if val < eps {
                lo = mid;
            } else {
                hi = mid;
            }
            if hi - lo <= 1e-13 * mid.max(1e-12) {
                break;
            }
        }
        return Ok(0.5 * (lo + hi));
    }

    if eps >= eps_max * (1.0 - 1e-12) {
        return Err(format!(
            "target effectiveness eps = {eps:.5} (dimensionless) meets or exceeds theoretical limit eps_max = {eps_max:.5} (dimensionless) for {} at C_r = {cr:.4}",
            arr.as_str()
        ));
    }
    if cr <= 1e-12 {
        return Ok(-(1.0 - eps).ln());
    }

    match arr {
        Arrangement::Counterflow => {
            let gamma = eps / (1.0 - eps);
            let delta = 1.0 - cr;
            let x = gamma * delta;
            if x.abs() < 1e-7 {
                Ok(gamma * (1.0 - 0.5 * x + (x * x) / 3.0 - (x * x * x) / 4.0))
            } else {
                Ok(x.ln_1p() / delta)
            }
        }
        Arrangement::ParallelFlow => Ok(-(-(eps * (1.0 + cr))).ln_1p() / (1.0 + cr)),
        Arrangement::ShellAndTube1To2n => {
            let s = (1.0 + cr * cr).sqrt();
            let e_term = (2.0 / eps - (1.0 + cr)) / s;
            if e_term <= 1.0 {
                return Err(format!(
                    "target effectiveness eps = {eps:.5} (dimensionless) exceeds 1-2 shell-and-tube limit eps_max = {eps_max:.5} (dimensionless) at C_r = {cr:.4}"
                ));
            }
            let x = 1.0 / e_term;
            let gamma = if x < 1e-4 {
                2.0 * (x + x.powi(3) / 3.0 + x.powi(5) / 5.0)
            } else {
                (2.0 / (e_term - 1.0)).ln_1p()
            };
            Ok(gamma / s)
        }
        Arrangement::ShellAndTubeNTo2n { shells } => {
            let n = shells.max(1) as f64;
            let eps1 = if shells <= 1 {
                eps
            } else {
                let gamma = eps / (1.0 - eps);
                let delta = 1.0 - cr;
                let x = gamma * delta;
                let eta = if x.abs() < 1e-7 {
                    (gamma / n)
                        * (1.0 - ((n - 1.0) / (2.0 * n)) * x
                            + ((n - 1.0) * (2.0 * n - 1.0) / (6.0 * n * n)) * x * x)
                } else {
                    (x.ln_1p() / n).exp_m1() / delta
                };
                eta / (1.0 + eta)
            };
            let ntu1 = ntu_from_effectiveness(Arrangement::ShellAndTube1To2n, eps1, cr)?;
            Ok(n * ntu1)
        }
        Arrangement::CrossflowCmaxMixed => {
            let inner = -(-cr * eps).ln_1p() / cr;
            Ok(-(-inner).ln_1p())
        }
        Arrangement::CrossflowCminMixed => {
            let outer = -(-eps).ln_1p();
            Ok(-(-(cr * outer)).ln_1p() / cr)
        }
        Arrangement::CrossflowBothUnmixed => {
            let mut lo = 0.0;
            let mut hi = 2.0 * eps;
            while effectiveness(arr, hi, cr) < eps {
                lo = hi;
                hi *= 2.0;
                if hi > 4000.0 {
                    return Err(format!(
                        "required NTU exceeds solver cap (4000) for crossflow_both_unmixed at eps={eps:.6}, C_r={cr:.4}"
                    ));
                }
            }
            for _ in 0..90 {
                let mid = 0.5 * (lo + hi);
                let val = effectiveness(arr, mid, cr);
                if val < eps {
                    lo = mid;
                } else {
                    hi = mid;
                }
                if hi - lo <= 1e-13 * mid.max(1e-12) {
                    break;
                }
            }
            Ok(0.5 * (lo + hi))
        }
        Arrangement::CrossflowBothMixed => unreachable!(),
    }
}

/// Exact counterflow-referenced log-mean temperature difference (K), singularity-free at dt1 == dt2.
pub fn lmtd(dt1: f64, dt2: f64) -> Result<f64, String> {
    if !dt1.is_finite() || !dt2.is_finite() || dt1 <= 0.0 || dt2 <= 0.0 {
        return Err(format!(
            "terminal temperature differences must both be > 0 K (got dt1={dt1:.4} K, dt2={dt2:.4} K)"
        ));
    }
    let m = 0.5 * (dt1 + dt2);
    let d = (dt1 - dt2) / (2.0 * m);
    if d.abs() < 1e-4 {
        let d2 = d * d;
        Ok(m / (1.0 + d2 / 3.0 + d2 * d2 / 5.0 + d2 * d2 * d2 / 7.0))
    } else {
        Ok((dt1 - dt2) / (dt1 / dt2).ln())
    }
}

/// LMTD correction factor F referenced to counterflow LMTD: Q = U * A * F * LMTD_counterflow.
pub fn f_factor(arr: Arrangement, ntu: f64, eps: f64, cr: f64) -> Result<f64, String> {
    if cr <= 1e-12 || matches!(arr, Arrangement::Counterflow | Arrangement::ParallelFlow) {
        return Ok(1.0);
    }
    if ntu <= 1e-12 || eps <= 1e-12 {
        return Ok(1.0);
    }
    let ntu_cf = ntu_from_effectiveness(Arrangement::Counterflow, eps, cr)?;
    Ok((ntu_cf / ntu).clamp(0.0, 1.0))
}
