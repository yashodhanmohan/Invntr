//! Root finding on the D6 equation of state: the EoS's own critical point, spinodals, phase
//! equilibrium at T, the single-phase density at (T, p), and the minimum of Γ along the dew line.
//!
//! Every search is bracketed bisection or golden section run until the bracket stops shrinking
//! in floating point, so the result does not depend on a starting guess or an iteration count.

use crate::eos::{self, RHOC};

/// Highest reduced density searched (ρ ≈ 1395 kg/m³, well above any liquid state in range).
pub const DELTA_MAX: f64 = 5.0;

/// Bisection for a sign change of `f` on [a, b] (f(a) and f(b) of opposite sign).
pub fn bisect(mut a: f64, mut b: f64, f: impl Fn(f64) -> f64) -> f64 {
    let mut fa = f(a);
    for _ in 0..400 {
        let m = 0.5 * (a + b);
        if m <= a.min(b) || m >= a.max(b) {
            break;
        }
        let fm = f(m);
        if fm == 0.0 {
            return m;
        }
        if (fm > 0.0) == (fa > 0.0) {
            a = m;
            fa = fm;
        } else {
            b = m;
        }
    }
    0.5 * (a + b)
}

/// Golden-section minimum of a unimodal `f` on [a, b].
pub fn golden_min(mut a: f64, mut b: f64, f: impl Fn(f64) -> f64) -> f64 {
    let g = 0.5 * (libm::sqrt(5.0) - 1.0);
    let mut x1 = b - g * (b - a);
    let mut x2 = a + g * (b - a);
    let mut f1 = f(x1);
    let mut f2 = f(x2);
    for _ in 0..200 {
        if !(x1 > a && x2 < b && x1 < x2) {
            break;
        }
        if f1 <= f2 {
            b = x2;
            x2 = x1;
            f2 = f1;
            x1 = b - g * (b - a);
            f1 = f(x1);
        } else {
            a = x1;
            x1 = x2;
            f1 = f2;
            x2 = a + g * (b - a);
            f2 = f(x2);
        }
    }
    0.5 * (a + b)
}

fn p_rho(t: f64, delta: f64) -> f64 {
    eos::p_and_derivs(t, delta * RHOC).1
}

/// Minimum of (∂p/∂ρ)_T over δ in (0, DELTA_MAX] at T: (δ at the minimum, the minimum).
/// A grid locates the basin, golden section refines it within one grid step on each side.
pub fn min_p_rho(t: f64) -> (f64, f64) {
    let n = 500;
    let h = DELTA_MAX / n as f64;
    let mut best = (h, p_rho(t, h));
    for k in 2..=n {
        let d = h * k as f64;
        let v = p_rho(t, d);
        if v < best.1 {
            best = (d, v);
        }
    }
    let lo = (best.0 - h).max(h * 0.5);
    let hi = (best.0 + h).min(DELTA_MAX);
    let d = golden_min(lo, hi, |x| p_rho(t, x));
    (d, p_rho(t, d))
}

#[derive(Debug, Clone, Copy)]
pub struct Critical {
    pub t: f64,
    pub rho: f64,
    pub p: f64,
}

/// The EoS's own critical point: the temperature above which (∂p/∂ρ)_T > 0 everywhere, and the
/// density where its minimum touches zero. Not the reducing point (645.78 K, 1/v_c).
pub fn critical() -> Critical {
    // min over δ of (∂p/∂ρ)_T near the critical density; unimodal there.
    let m = |t: f64| p_rho(t, golden_min(0.5, 1.8, |x| p_rho(t, x)));
    let t = bisect(640.0, 650.0, m);
    let delta = golden_min(0.5, 1.8, |x| p_rho(t, x));
    let rho = delta * RHOC;
    Critical { t, rho, p: eos::pressure(t, rho) }
}

#[derive(Debug, Clone, Copy)]
pub struct Spinodals {
    /// Vapour spinodal (local maximum of p on the vapour branch): δ and p.
    pub d_vap: f64,
    pub p_vap: f64,
    /// Liquid spinodal (local minimum of p on the liquid branch): δ and p.
    pub d_liq: f64,
    pub p_liq: f64,
}

/// Spinodals at T, or None when (∂p/∂ρ)_T > 0 for every density (T at or above the EoS critical T).
///
/// Below about 0.9 T_c the 12-term form has more than one loop inside the dome ((∂p/∂ρ)_T changes
/// sign four times), so the vapour spinodal is the *first* zero of (∂p/∂ρ)_T coming up from
/// δ = 0 and the liquid spinodal the *last* zero coming down from DELTA_MAX; only the branches
/// outside those two are physical. Close to T_c the unstable window can be narrower than the grid,
/// and the refined minimum of (∂p/∂ρ)_T supplies the bracket.
pub fn spinodals(t: f64) -> Option<Spinodals> {
    let n = 1000;
    let h = DELTA_MAX / n as f64;
    let neg: Vec<usize> = (1..=n).filter(|&k| p_rho(t, h * k as f64) < 0.0).collect();
    let (d_vap, d_liq) = match (neg.first(), neg.last()) {
        (Some(&k0), Some(&k1)) => {
            let lo = if k0 == 1 { 1e-12 } else { h * (k0 - 1) as f64 };
            let d_vap = bisect(lo, h * k0 as f64, |x| p_rho(t, x));
            let d_liq = bisect(h * k1 as f64, (h * (k1 + 1) as f64).min(DELTA_MAX), |x| p_rho(t, x));
            (d_vap, d_liq)
        }
        _ => {
            let (dm, vm) = min_p_rho(t);
            if !(vm < 0.0) {
                return None;
            }
            (bisect((dm - h).max(1e-12), dm, |x| p_rho(t, x)), bisect(dm, (dm + h).min(DELTA_MAX), |x| p_rho(t, x)))
        }
    };
    Some(Spinodals { d_vap, p_vap: eos::pressure(t, d_vap * RHOC), d_liq, p_liq: eos::pressure(t, d_liq * RHOC) })
}

/// Vapour-branch density (kg/m³) at (T, p), for 0 < p < p at the vapour spinodal.
pub fn rho_vapour(t: f64, p: f64, d_vap: f64) -> f64 {
    let d_ig = p / (RHOC * eos::R * t);
    let lo = libm::log((0.5 * d_ig).min(0.5 * d_vap));
    let hi = libm::log(d_vap);
    let ld = bisect(lo, hi, |x| eos::pressure(t, libm::exp(x) * RHOC) - p);
    libm::exp(ld) * RHOC
}

/// Liquid-branch density (kg/m³) at (T, p), for p above p at the liquid spinodal.
pub fn rho_liquid(t: f64, p: f64, d_liq: f64) -> f64 {
    bisect(d_liq, DELTA_MAX, |x| eos::pressure(t, x * RHOC) - p) * RHOC
}

#[derive(Debug, Clone, Copy)]
pub struct Sat {
    pub p: f64,
    pub rho_liq: f64,
    pub rho_vap: f64,
    pub spin: Spinodals,
}

/// Phase equilibrium at T (equal p and equal Gibbs energy), or None above the EoS critical T.
/// Outer bisection on ln p between the spinodal pressures; inner bisections on each branch.
pub fn saturation(t: f64) -> Option<Sat> {
    let sp = spinodals(t)?;
    let hi = libm::log(sp.p_vap);
    let lo = if sp.p_liq > 0.0 { libm::log(sp.p_liq) } else { hi - 120.0 };
    // f > 0: liquid has the higher Gibbs energy, p is below p_sat.
    let f = |lp: f64| {
        let p = libm::exp(lp);
        let rv = rho_vapour(t, p, sp.d_vap);
        let rl = rho_liquid(t, p, sp.d_liq);
        eos::g_part(t, rl) - eos::g_part(t, rv)
    };
    let lp = bisect(lo, hi, f);
    let p = libm::exp(lp);
    Some(Sat { p, rho_liq: rho_liquid(t, p, sp.d_liq), rho_vap: rho_vapour(t, p, sp.d_vap), spin: sp })
}
