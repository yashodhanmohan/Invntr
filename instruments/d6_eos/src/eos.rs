//! The D6 (dodecamethylcyclohexasiloxane) equation of state: Colonna, Nannan & Guardone,
//! Fluid Phase Equilib. 263 (2008) 115-130, as documented in N. R. Nannan, *Advancements in
//! nonclassical gas dynamics*, PhD thesis, TU Delft (2009), Sec. 3.3.3:
//!
//! - reduced Helmholtz energy $\psi = \psi^0(\tau,\delta) + \psi^R(\tau,\delta)$, Eqs. (3.15)-(3.16);
//! - residual part: the 12-term Span-Wagner form for nonpolar fluids, Eq. (3.17), with the D6
//!   column of Table 3.14 (p. 70);
//! - ideal part from the Aly-Lee ideal-gas isobaric heat capacity, Eq. (3.18), D6 row of
//!   Table 3.13 (p. 69);
//! - reducing constants and molar mass, Table 3.15 (p. 71); $\bar R = 8.314472$ J/(mol K) (p. 64).
//!
//! All maths goes through `libm` so every machine computes the same bits.

/// Universal gas constant, J/(mol K) (thesis p. 64: "used throughout this study").
pub const RBAR: f64 = 8.314472;
/// Molar mass, kg/mol (Table 3.15: 444.924 kg/kmol).
pub const MOLAR_MASS: f64 = 0.444924;
/// Specific gas constant, J/(kg K).
pub const R: f64 = RBAR / MOLAR_MASS;
/// Reducing temperature = stated critical temperature, K (Table 3.15).
pub const TC: f64 = 645.78;
/// Stated critical specific volume, m^3/kg (Table 3.15: 3.583 dm^3/kg).
pub const VC: f64 = 3.583e-3;
/// Reducing density = 1 / vc, kg/m^3.
pub const RHOC: f64 = 1.0 / VC;
/// Stated critical pressure, Pa (Table 3.15: 961 kPa). Not used in any equation.
pub const PC_STATED: f64 = 961.0e3;
/// Stated normal boiling point, K (Table 3.15): the reference state h = s = 0 is the
/// saturated liquid at this temperature (thesis p. 70).
pub const T_BP: f64 = 518.14;
/// Stated acentric factor (Table 3.15).
pub const OMEGA: f64 = 0.7361;

/// Aly-Lee ideal-gas heat capacity, Eq. (3.18), Table 3.13 row D6:
/// $\bar C_P^0 = \hat\alpha + \hat\gamma [(\hat\chi/T)/\sinh(\hat\chi/T)]^2 + \hat\varrho [(\hat\epsilon/T)/\cosh(\hat\epsilon/T)]^2$.
pub const AL_ALPHA: f64 = 468.7; // J/(mol K)
pub const AL_GAMMA: f64 = 981.2; // J/(mol K)
pub const AL_CHI: f64 = 1792.1; // K
pub const AL_RHO: f64 = 686.7; // J/(mol K)
pub const AL_EPS: f64 = 786.8; // K

/// Table 3.14, column D6: n_1 ... n_12.
const N: [f64; 12] = [
    1.6915619,
    -3.3796257,
    0.3860904,
    0.6459900e-1,
    0.1058901,
    0.4545683e-4,
    0.7416928,
    -0.8810265e-1,
    -0.1737334,
    -0.1095137,
    -0.6269570e-1,
    0.3745999e-1,
];
/// Eq. (3.17): density exponents d_i.
const D: [i32; 12] = [1, 1, 1, 2, 3, 7, 2, 5, 1, 4, 3, 4];
/// Eq. (3.17): temperature exponents t_i.
const T: [f64; 12] = [0.250, 1.125, 1.500, 1.375, 0.250, 0.875, 0.625, 1.750, 3.625, 3.625, 14.5, 12.0];
/// Eq. (3.17): exponential exponents l_i (0 = no exponential).
const L: [i32; 12] = [0, 0, 0, 0, 0, 0, 1, 1, 2, 2, 3, 3];

fn powi(x: f64, n: i32) -> f64 {
    let mut r = 1.0;
    for _ in 0..n {
        r *= x;
    }
    r
}

/// Residual part and its scaled derivatives:
/// `d` = δ φ_δ, `dd` = δ² φ_δδ, `ddd` = δ³ φ_δδδ, `t` = τ φ_τ, `tt` = τ² φ_ττ,
/// `ttt` = τ³ φ_τττ, `dt` = δτ φ_δτ, `ddt` = δ²τ φ_δδτ, `dtt` = δτ² φ_δττ.
#[derive(Debug, Clone, Copy, Default)]
pub struct Res {
    pub phi: f64,
    pub d: f64,
    pub dd: f64,
    pub ddd: f64,
    pub t: f64,
    pub tt: f64,
    pub ttt: f64,
    pub dt: f64,
    pub ddt: f64,
    pub dtt: f64,
}

pub fn residual(delta: f64, tau: f64) -> Res {
    let mut r = Res::default();
    for i in 0..12 {
        let l = L[i];
        let dl = if l == 0 { 0.0 } else { powi(delta, l) };
        let g = if l == 0 { 1.0 } else { libm::exp(-dl) };
        let base = N[i] * powi(delta, D[i]) * libm::pow(tau, T[i]) * g;
        let lf = l as f64;
        let u = D[i] as f64 - lf * dl;
        let p = u * (u - 1.0) - lf * lf * dl;
        let q = (u - 2.0) * p - lf * lf * dl * (2.0 * u - 1.0 + lf);
        let t = T[i];
        r.phi += base;
        r.d += base * u;
        r.dd += base * p;
        r.ddd += base * q;
        r.t += base * t;
        r.tt += base * t * (t - 1.0);
        r.ttt += base * t * (t - 1.0) * (t - 2.0);
        r.dt += base * u * t;
        r.ddt += base * p * t;
        r.dtt += base * u * t * (t - 1.0);
    }
    r
}

/// Ideal part, φ0 = ln δ + (a-1) ln τ + b ln sinh(θ1 τ) - d ln cosh(θ2 τ) (+ k1 + k2 τ, the
/// reference-state constants, applied as offsets on h and s). Returns (φ0, τφ0_τ, τ²φ0_ττ, τ³φ0_τττ).
pub fn ideal(delta: f64, tau: f64) -> (f64, f64, f64, f64) {
    let a = AL_ALPHA / RBAR;
    let b = AL_GAMMA / RBAR;
    let d = AL_RHO / RBAR;
    let x1 = AL_CHI / TC * tau; // = chi / T
    let x2 = AL_EPS / TC * tau; // = eps / T
    let (sh, ch1) = (libm::sinh(x1), libm::cosh(x1));
    let (sh2, ch) = (libm::sinh(x2), libm::cosh(x2));
    let phi = libm::log(delta) + (a - 1.0) * libm::log(tau) + b * libm::log(sh) - d * libm::log(ch);
    let t1 = (a - 1.0) + b * x1 * ch1 / sh - d * x2 * sh2 / ch;
    let t2 = -(a - 1.0) - b * x1 * x1 / (sh * sh) - d * x2 * x2 / (ch * ch);
    let t3 = 2.0 * (a - 1.0) + 2.0 * b * x1 * x1 * x1 * ch1 / (sh * sh * sh) + 2.0 * d * x2 * x2 * x2 * sh2 / (ch * ch * ch);
    (phi, t1, t2, t3)
}

/// Ideal-gas isobaric heat capacity, J/(kg K), Eq. (3.18).
pub fn cp0(t: f64) -> f64 {
    let x1 = AL_CHI / t;
    let x2 = AL_EPS / t;
    let f1 = x1 / libm::sinh(x1);
    let f2 = x2 / libm::cosh(x2);
    (AL_ALPHA + AL_GAMMA * f1 * f1 + AL_RHO * f2 * f2) / MOLAR_MASS
}

/// Pressure and its first two density derivatives at constant T (only the residual part is needed).
pub fn p_and_derivs(t: f64, rho: f64) -> (f64, f64, f64) {
    let r = residual(rho / RHOC, TC / t);
    let p = rho * R * t * (1.0 + r.d);
    let p_r = R * t * (1.0 + 2.0 * r.d + r.dd);
    let p_rr = R * t / rho * (2.0 * r.d + 4.0 * r.dd + r.ddd);
    (p, p_r, p_rr)
}

pub fn pressure(t: f64, rho: f64) -> f64 {
    let r = residual(rho / RHOC, TC / t);
    rho * R * t * (1.0 + r.d)
}

/// Reduced Gibbs energy g/(RT) = φ0 + φr + Z without the τ-only ideal terms and the constant 1,
/// which cancel between two phases at the same T: ln δ + φr + δφr_δ.
pub fn g_part(t: f64, rho: f64) -> f64 {
    let delta = rho / RHOC;
    let r = residual(delta, TC / t);
    libm::log(delta) + r.phi + r.d
}

#[derive(Debug, Clone, Copy)]
pub struct Props {
    pub t: f64,
    pub rho: f64,
    pub p: f64,
    pub z: f64,
    pub cv: f64,
    pub cp: f64,
    pub c: f64,
    /// Entropy and enthalpy before the reference-state offsets.
    pub s_raw: f64,
    pub h_raw: f64,
    pub gamma: f64,
}

/// All single-phase properties at (T, ρ). The fundamental derivative is analytic:
/// Γ = 1 + (ρ / 2c²) (∂c²/∂ρ)_s, with (∂c²/∂ρ)_s written out by the chain rule along the isentrope
/// T(ρ) (dT/dρ)_s = T p_T / (ρ² c_v) in terms of Helmholtz derivatives up to third order.
pub fn props(t: f64, rho: f64) -> Props {
    let delta = rho / RHOC;
    let tau = TC / t;
    let r = residual(delta, tau);
    let (i0, it, itt, ittt) = ideal(delta, tau);

    let z = 1.0 + r.d;
    let p = rho * R * t * z;
    let p_r = R * t * (1.0 + 2.0 * r.d + r.dd);
    let p_t = rho * R * (1.0 + r.d - r.dt);
    let p_rr = R * t / rho * (2.0 * r.d + 4.0 * r.dd + r.ddd);
    let p_rt = R * (1.0 + 2.0 * r.d + r.dd - 2.0 * r.dt - r.ddt);
    let p_tt = rho * R * r.dtt / t;

    let x = itt + r.tt; // τ² φ_ττ
    let y = ittt + r.ttt; // τ³ φ_τττ
    let cv = -R * x;
    let cv_t = R / t * (2.0 * x + y);
    let cv_r = -R / rho * r.dtt;

    let cp = cv + t * p_t * p_t / (rho * rho * p_r);
    let c2 = p_r + t * p_t * p_t / (rho * rho * cv);

    let tp = t * p_t / (rho * rho * cv); // (dT/dρ)_s
    let tpp = (tp * p_t + t * (p_rt + p_tt * tp)) / (rho * rho * cv) - 2.0 * t * p_t / (rho * rho * rho * cv) - t * p_t * (cv_r + cv_t * tp) / (rho * rho * cv * cv);
    let dc2 = p_rr + 2.0 * p_rt * tp + p_tt * tp * tp + p_t * tpp;
    let gamma = 1.0 + rho * dc2 / (2.0 * c2);

    let s_raw = R * (it + r.t - i0 - r.phi);
    let h_raw = R * t * (1.0 + it + r.t + r.d);
    Props { t, rho, p, z, cv, cp, c: if c2 > 0.0 { libm::sqrt(c2) } else { f64::NAN }, s_raw, h_raw, gamma }
}
