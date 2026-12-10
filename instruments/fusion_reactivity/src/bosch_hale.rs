//! Bosch-Hale thermal reactivity parameterisation (H.-S. Bosch and G. M. Hale, Nucl. Fusion 32
//! (1992) 611), written from the published formula:
//!
//!   θ   = T / (1 − T(C2 + T(C4 + T C6)) / (1 + T(C3 + T(C5 + T C7))))
//!   ξ   = (B_G² / (4θ))^(1/3)
//!   ⟨σv⟩ = C1 θ √(ξ / (m_r c² T³)) exp(−3ξ)          [cm³/s, T in keV]
//!
//! as printed in arXiv:2506.06672, Appendix E, Eqs. (E1)-(E3). Coefficients: TRITA-ALF-2003-02
//! (KTH, 2003), Appendix A, p. 44, all four reactions; D-T also arXiv:2506.06672 App. E (same
//! digits); every value also agrees with UWFDM-1268 (2005) Table 5 to its 3 significant figures.
//! Validity ranges: UWFDM-1268 Table 7 (D-T also arXiv:2506.06672 Eq. E1).

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Reaction {
    DT,
    DDnHe3,
    DDpT,
    DHe3,
}

pub const ALL: [Reaction; 4] = [Reaction::DT, Reaction::DDnHe3, Reaction::DDpT, Reaction::DHe3];

pub struct Coef {
    /// Gamow constant B_G, √keV.
    pub bg: f64,
    /// Reduced mass energy m_r c², keV.
    pub mrc2: f64,
    pub c: [f64; 7],
    /// Validity range of the fit in ion temperature, keV.
    pub t_min: f64,
    pub t_max: f64,
}

impl Reaction {
    pub fn key(self) -> &'static str {
        match self {
            Reaction::DT => "DT",
            Reaction::DDnHe3 => "DD_nHe3",
            Reaction::DDpT => "DD_pT",
            Reaction::DHe3 => "DHe3",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Reaction::DT => "T(d,n)4He (D + T -> 4He + n)",
            Reaction::DDnHe3 => "D(d,n)3He (D + D -> 3He + n)",
            Reaction::DDpT => "D(d,p)T (D + D -> T + p)",
            Reaction::DHe3 => "3He(d,p)4He (D + 3He -> 4He + p)",
        }
    }

    pub fn from_key(s: &str) -> Option<Reaction> {
        ALL.iter().copied().find(|r| r.key() == s)
    }

    pub fn coef(self) -> Coef {
        match self {
            Reaction::DT => Coef {
                bg: 34.3827,
                mrc2: 1_124_656.0,
                c: [1.17302e-9, 1.51361e-2, 7.51886e-2, 4.60643e-3, 1.35000e-2, -1.06750e-4, 1.36600e-5],
                t_min: 0.2,
                t_max: 100.0,
            },
            Reaction::DDnHe3 => Coef {
                bg: 31.3970,
                mrc2: 937_814.0,
                c: [5.43360e-12, 5.85778e-3, 7.68222e-3, 0.0, -2.96400e-6, 0.0, 0.0],
                t_min: 0.2,
                t_max: 100.0,
            },
            Reaction::DDpT => Coef {
                bg: 31.3970,
                mrc2: 937_814.0,
                c: [5.65718e-12, 3.41267e-3, 1.99167e-3, 0.0, 1.05060e-5, 0.0, 0.0],
                t_min: 0.2,
                t_max: 100.0,
            },
            Reaction::DHe3 => Coef {
                bg: 68.7508,
                mrc2: 1_124_572.0,
                c: [5.51036e-10, 6.41918e-3, -2.02896e-3, -1.91080e-5, 1.35776e-4, 0.0, 0.0],
                t_min: 0.5,
                t_max: 190.0,
            },
        }
    }
}

pub struct Point {
    /// ⟨σv⟩ in cm³/s.
    pub sigmav_cm3_s: f64,
    /// d ln⟨σv⟩ / d ln T (analytic).
    pub slope: f64,
}

/// ⟨σv⟩ and its logarithmic temperature derivative at ion temperature `t` keV.
/// The caller checks the validity range.
pub fn eval(r: Reaction, t: f64) -> Point {
    let k = r.coef();
    let [c1, c2, c3, c4, c5, c6, c7] = k.c;
    let num = t * (c2 + t * (c4 + t * c6));
    let den = 1.0 + t * (c3 + t * (c5 + t * c7));
    let g = num / den;
    let theta = t / (1.0 - g);
    let xi = libm::cbrt(k.bg * k.bg / (4.0 * theta));
    let sigmav = c1 * theta * libm::sqrt(xi / (k.mrc2 * t * t * t)) * libm::exp(-3.0 * xi);

    // ln⟨σv⟩ = ln C1 + ln θ + ½ ln ξ − ½ ln m_r c² − (3/2) ln T − 3ξ, with ξ ∝ θ^(−1/3):
    // d ln⟨σv⟩/d ln T = L (5/6 + ξ) − 3/2, where L = d ln θ / d ln T = 1 + T g′ / (1 − g).
    let dnum = c2 + t * (2.0 * c4 + 3.0 * c6 * t);
    let dden = c3 + t * (2.0 * c5 + 3.0 * c7 * t);
    let dg = (dnum * den - num * dden) / (den * den);
    let l = 1.0 + t * dg / (1.0 - g);
    let slope = l * (5.0 / 6.0 + xi) - 1.5;
    Point { sigmav_cm3_s: sigmav, slope }
}

/// Temperature of the maximum of ⟨σv⟩ inside the validity range, by bisection on the sign of the
/// analytic log-slope in ln T (fixed 200 halvings: the same steps on every machine).
/// `None` when ⟨σv⟩ has no interior maximum in the range.
pub fn peak(r: Reaction) -> Option<f64> {
    let k = r.coef();
    let (mut lo, mut hi) = (libm::log(k.t_min), libm::log(k.t_max));
    if !(eval(r, k.t_min).slope > 0.0 && eval(r, k.t_max).slope < 0.0) {
        return None;
    }
    for _ in 0..200 {
        let mid = 0.5 * (lo + hi);
        if mid <= lo || mid >= hi {
            break;
        }
        if eval(r, libm::exp(mid)).slope > 0.0 {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    Some(libm::exp(0.5 * (lo + hi)))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The analytic log-slope against a central difference of ln⟨σv⟩.
    #[test]
    fn slope_matches_finite_difference() {
        for r in ALL {
            let k = r.coef();
            for &t in &[k.t_min * 1.01, 1.0, 5.0, 20.0, 60.0, k.t_max * 0.99] {
                let h = 1e-5;
                let a = libm::log(eval(r, t * libm::exp(h)).sigmav_cm3_s);
                let b = libm::log(eval(r, t * libm::exp(-h)).sigmav_cm3_s);
                let fd = (a - b) / (2.0 * h);
                let an = eval(r, t).slope;
                assert!((fd - an).abs() < 1e-6 * (1.0 + an.abs()), "{:?} T={t}: fd {fd} analytic {an}", r);
            }
        }
    }

    /// B_G = π α Z1 Z2 √(2 m_r c²) and m_r c² from the nuclear masses: a consistency check on the
    /// transcribed B_G and m_r c² digits (Bosch-Hale's own definition of B_G).
    #[test]
    fn gamow_constant_consistent_with_reduced_mass() {
        let alpha = 7.2973525693e-3; // CODATA 2018
        // D-T and D-D agree to about 1e-6. The printed D-3He value, 68.7508, is 1.75e-4 below
        // π α · 2 · √(2 · 1124572) = 68.7628; it is the published number (the same value heads the
        // cross-section table, Xie 2024 Fig. A.2) and the C_i were fitted with it, so it is kept.
        for r in [Reaction::DT, Reaction::DDnHe3, Reaction::DDpT] {
            let k = r.coef();
            let bg = core::f64::consts::PI * alpha * libm::sqrt(2.0 * k.mrc2);
            assert!((bg / k.bg - 1.0).abs() < 1e-5, "{:?}: {bg} vs {}", r, k.bg);
        }
        let k = Reaction::DHe3.coef();
        let bg = core::f64::consts::PI * alpha * 2.0 * libm::sqrt(2.0 * k.mrc2);
        assert!((bg / k.bg - 1.0 - 1.75e-4).abs() < 1e-5);
    }
}
