//! Internal forced-convection correlations, duct geometry, Darcy-Weisbach friction, and hydraulics.
//!
//! Sources:
//! - Gnielinski (1976), Int. Chem. Eng. 16(2):359-368; Lienhard & Lienhard (2024) Eq. (7.41)-(7.46).
//! - Filonenko (1954), Teploenergetika 1(4):40-44; Lienhard Eq. (7.42).
//! - McAdams (1942) / Dittus-Boelter (1930); Incropera & DeWitt Eq. (8.60).
//! - Colebrook (1939), J. Inst. Civ. Eng. 11:133-156; Haaland (1983), J. Fluids Eng. 105:89-90.
//! - Bhatti & Shah (1987); Lienhard Eq. (7.49).
//! - Shah & London (1978), Laminar Flow Forced Convection in Ducts; Incropera Table 8.2, Lienhard Table 7.4.

use std::f64::consts::PI;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StreamRole {
    HotCooling,
    ColdHeating,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConvectionModel {
    Auto,
    Gnielinski,
    DittusBoelter,
    Laminar,
    BhattiShah,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FrictionModel {
    Auto,
    Filonenko,
    Colebrook,
    Haaland,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WallBc {
    ConstT,
    ConstQ,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AnnulusWall {
    Inner,
    Outer,
}

#[derive(Clone, Copy, Debug)]
pub enum DuctGeometry {
    Circular { d_m: f64 },
    Annulus { d_inner_m: f64, d_outer_m: f64, heated_wall: AnnulusWall },
    Rectangular { width_m: f64, height_m: f64 },
    General { d_h_m: f64, flow_area_m2: f64 },
}

#[derive(Clone, Copy, Debug)]
pub struct GeomMetrics {
    pub d_h_m: f64,
    pub flow_area_m2: f64,
    pub heated_perimeter_m: Option<f64>,
}

#[derive(Clone, Debug)]
pub struct StreamHydroInput {
    pub label: &'static str,
    pub role: StreamRole,
    pub m_dot_kg_per_s: f64,
    pub channels: u32,
    pub passes: u32,
    pub geometry: DuctGeometry,
    pub length_m: Option<f64>,
    pub rho_kg_m3: Option<f64>,
    pub mu_pa_s: f64,
    pub mu_wall_pa_s: Option<f64>,
    pub k_w_per_m_k: f64,
    pub cp_j_per_kg_k: f64,
    pub roughness_m: f64,
    pub k_minor: f64,
    pub conv_model: ConvectionModel,
    pub fric_model: FrictionModel,
    pub wall_bc: WallBc,
    pub entry_correction: bool,
}

#[derive(Clone, Debug)]
pub struct StreamHydroOutput {
    pub d_h_m: f64,
    pub flow_area_m2: f64,
    pub heated_perimeter_m: Option<f64>,
    pub velocity_m_per_s: Option<f64>,
    pub re: f64,
    pub pr: f64,
    pub f_darcy: f64,
    pub nu: f64,
    pub h_w_per_m2_k: f64,
    pub dp_pa: Option<f64>,
    pub pump_power_w: Option<f64>,
    pub correlation_used: &'static str,
    pub warnings: Vec<String>,
}

#[derive(Clone, Debug)]
pub struct HydroError {
    pub error: String,
    pub hint: Option<String>,
}

impl HydroError {
    pub fn new(error: impl Into<String>, hint: impl Into<String>) -> Self {
        Self { error: error.into(), hint: Some(hint.into()) }
    }
}

pub fn geometry_metrics(g: DuctGeometry, label: &str) -> Result<GeomMetrics, HydroError> {
    match g {
        DuctGeometry::Circular { d_m } => {
            if d_m <= 0.0 || !d_m.is_finite() {
                return Err(HydroError::new(
                    format!("{label} circular tube diameter d_m={d_m} m must be > 0 m"),
                    "Provide a strictly positive tube diameter in metres.",
                ));
            }
            let ac = 0.25 * PI * d_m * d_m;
            let pw = PI * d_m;
            Ok(GeomMetrics {
                d_h_m: d_m,
                flow_area_m2: ac,
                heated_perimeter_m: Some(pw),
            })
        }
        DuctGeometry::Annulus { d_inner_m, d_outer_m, heated_wall } => {
            if d_inner_m <= 0.0 || d_outer_m <= d_inner_m {
                return Err(HydroError::new(
                    format!(
                        "{label} annulus requires 0 < d_inner_m ({d_inner_m} m) < d_outer_m ({d_outer_m} m)"
                    ),
                    "Increase annulus outer diameter or decrease inner tube outer diameter.",
                ));
            }
            let ac = 0.25 * PI * (d_outer_m * d_outer_m - d_inner_m * d_inner_m);
            let p_heat = match heated_wall {
                AnnulusWall::Inner => PI * d_inner_m,
                AnnulusWall::Outer => PI * d_outer_m,
            };
            Ok(GeomMetrics {
                d_h_m: d_outer_m - d_inner_m,
                flow_area_m2: ac,
                heated_perimeter_m: Some(p_heat),
            })
        }
        DuctGeometry::Rectangular { width_m, height_m } => {
            if width_m <= 0.0 || height_m <= 0.0 {
                return Err(HydroError::new(
                    format!("{label} rectangular duct dimensions ({width_m} m x {height_m} m) must be > 0 m"),
                    "Provide positive width_m and height_m.",
                ));
            }
            let ac = width_m * height_m;
            let pw = 2.0 * (width_m + height_m);
            Ok(GeomMetrics {
                d_h_m: 4.0 * ac / pw,
                flow_area_m2: ac,
                heated_perimeter_m: Some(pw),
            })
        }
        DuctGeometry::General { d_h_m, flow_area_m2 } => {
            if d_h_m <= 0.0 || flow_area_m2 <= 0.0 {
                return Err(HydroError::new(
                    format!("{label} general duct requires D_h ({d_h_m} m) > 0 m and flow_area ({flow_area_m2} m^2) > 0 m^2"),
                    "Provide positive hydraulic diameter and cross-sectional flow area.",
                ));
            }
            Ok(GeomMetrics {
                d_h_m,
                flow_area_m2,
                heated_perimeter_m: None,
            })
        }
    }
}

/// Natural cubic spline in x with natural (second-derivative zero) boundaries.
fn natural_cubic_spline(xs: &[f64], ys: &[f64], xq: f64) -> f64 {
    let n = xs.len() - 1;
    let x = xq.clamp(xs[0], xs[n]);
    let mut h = vec![0.0; n];
    for i in 0..n {
        h[i] = xs[i + 1] - xs[i];
    }
    let mut alpha = vec![0.0; n + 1];
    for i in 1..n {
        alpha[i] = 3.0 / h[i] * (ys[i + 1] - ys[i]) - 3.0 / h[i - 1] * (ys[i] - ys[i - 1]);
    }
    let mut l = vec![1.0; n + 1];
    let mut mu = vec![0.0; n + 1];
    let mut z = vec![0.0; n + 1];
    for i in 1..n {
        l[i] = 2.0 * (xs[i + 1] - xs[i - 1]) - h[i - 1] * mu[i - 1];
        mu[i] = h[i] / l[i];
        z[i] = (alpha[i] - h[i - 1] * z[i - 1]) / l[i];
    }
    let mut c = vec![0.0; n + 1];
    let mut b = vec![0.0; n];
    let mut d = vec![0.0; n];
    for j in (0..n).rev() {
        c[j] = z[j] - mu[j] * c[j + 1];
        b[j] = (ys[j + 1] - ys[j]) / h[j] - h[j] * (c[j + 1] + 2.0 * c[j]) / 3.0;
        d[j] = (c[j + 1] - c[j]) / (3.0 * h[j]);
    }
    let mut idx = 0;
    for i in 0..n {
        if x >= xs[i] {
            idx = i;
        }
    }
    let dx = x - xs[idx];
    ys[idx] + dx * (b[idx] + dx * (c[idx] + dx * d[idx]))
}

/// Shah & London (1978) Table 100 / Incropera Table 8.2 fully developed laminar annulus Nu (const T).
pub fn annulus_laminar_nu(r_star: f64, wall: AnnulusWall) -> f64 {
    match wall {
        AnnulusWall::Inner => {
            // Spline in (ln r*, ln Nu_ii) captures the 1/(r* ln(1/r*)) behavior smoothly.
            let xs = [0.05_f64.ln(), 0.10_f64.ln(), 0.25_f64.ln(), 0.50_f64.ln(), 1.00_f64.ln()];
            let ys = [17.46_f64.ln(), 11.56_f64.ln(), 7.37_f64.ln(), 5.74_f64.ln(), 4.86_f64.ln()];
            if r_star < 0.05 {
                // Smooth monotone power-law extrapolation below r* = 0.05 based on first segment slope.
                let slope = (ys[1] - ys[0]) / (xs[1] - xs[0]);
                return (ys[0] + slope * (r_star.ln() - xs[0])).exp();
            }
            natural_cubic_spline(&xs, &ys, r_star.ln()).exp()
        }
        AnnulusWall::Outer => {
            let xs = [0.0, 0.05, 0.10, 0.25, 0.50, 1.00];
            let ys = [3.657, 4.06, 4.11, 4.23, 4.43, 4.86];
            natural_cubic_spline(&xs, &ys, r_star)
        }
    }
}

/// Exact Shah & London (1978) Eq. (521) fully developed laminar f * Re for concentric annulus.
pub fn annulus_laminar_f_re(r_star: f64) -> f64 {
    if r_star <= 1e-12 {
        return 64.0;
    }
    let eps = 1.0 - r_star;
    if eps < 1e-3 {
        // Taylor expansion avoids 0/0 cancellation as r* -> 1 (parallel plates limit = 96).
        return 96.0 * (1.0 - eps * eps / 30.0 - eps * eps * eps / 30.0);
    }
    let r2 = r_star * r_star;
    let denom = 1.0 + r2 - (1.0 - r2) / (1.0 / r_star).ln();
    64.0 * eps * eps / denom
}

/// Shah & London (1978) Eq. (339) laminar f * Re polynomial for rectangular duct.
pub fn rectangular_laminar_f_re(aspect: f64) -> f64 {
    let a = aspect.clamp(0.0, 1.0);
    96.0 * (1.0 - 1.3553 * a + 1.9467 * a * a - 1.7012 * a.powi(3) + 0.9564 * a.powi(4)
        - 0.2537 * a.powi(5))
}

/// Shah & London (1978) Eqs. (342)-(343) laminar Nu polynomials for rectangular duct (Lienhard Table 7.4).
pub fn rectangular_laminar_nu(aspect: f64, bc: WallBc) -> f64 {
    let a = aspect.clamp(0.0, 1.0);
    match bc {
        WallBc::ConstT => {
            7.541
                * (1.0 - 2.610 * a + 4.970 * a * a - 5.119 * a.powi(3) + 2.702 * a.powi(4)
                    - 0.548 * a.powi(5))
        }
        WallBc::ConstQ => {
            8.235
                * (1.0 - 2.0421 * a + 3.0853 * a * a - 2.4765 * a.powi(3) + 1.0578 * a.powi(4)
                    - 0.1861 * a.powi(5))
        }
    }
}

pub fn filonenko_friction(re: f64) -> f64 {
    let d = 1.82 * re.log10() - 1.64;
    1.0 / (d * d)
}

pub fn haaland_friction(re: f64, rel_roughness: f64) -> f64 {
    let inner = (rel_roughness / 3.7).powf(1.11) + 6.9 / re;
    let d = -1.8 * inner.log10();
    1.0 / (d * d)
}

pub fn colebrook_white_friction(re: f64, rel_roughness: f64) -> f64 {
    // Seed with Haaland, then polish with damped Newton on x = 1/sqrt(f).
    let f0 = haaland_friction(re, rel_roughness);
    let mut x = 1.0 / f0.sqrt();
    let ln10 = 10.0_f64.ln();
    for _ in 0..30 {
        let arg = rel_roughness / 3.7 + 2.51 * x / re;
        let g = x + 2.0 * arg.log10();
        let dg = 1.0 + 2.0 * (2.51 / re) / (arg * ln10);
        let dx = g / dg;
        x -= dx;
        if dx.abs() <= 1e-14 * x.abs().max(1.0) {
            break;
        }
    }
    1.0 / (x * x)
}

pub fn compute_bulk_friction(
    re: f64,
    rel_roughness: f64,
    geom: DuctGeometry,
    fric_model: FrictionModel,
    label: &str,
    warnings: &mut Vec<String>,
) -> f64 {
    if re < 2300.0 {
        return match geom {
            DuctGeometry::Circular { .. } | DuctGeometry::General { .. } => 64.0 / re,
            DuctGeometry::Annulus { d_inner_m, d_outer_m, .. } => {
                annulus_laminar_f_re(d_inner_m / d_outer_m) / re
            }
            DuctGeometry::Rectangular { width_m, height_m } => {
                let aspect = width_m.min(height_m) / width_m.max(height_m);
                rectangular_laminar_f_re(aspect) / re
            }
        };
    }

    if re < 4000.0 && matches!(fric_model, FrictionModel::Haaland | FrictionModel::Colebrook) {
        warnings.push(format!(
            "{label} stream: Reynolds number Re = {re:.1} (dimensionless) is in transitional/low-Re range below the Colebrook/Haaland standard lower limit of 4000 (dimensionless)"
        ));
    }
    if re > 1e8 {
        warnings.push(format!(
            "{label} stream: Reynolds number Re = {re:.3e} (dimensionless) exceeds Haaland upper limit of 1.0e8 (dimensionless)"
        ));
    }
    if rel_roughness > 0.05 {
        warnings.push(format!(
            "{label} stream: relative roughness eps/D_h = {rel_roughness:.4} (dimensionless) exceeds Moody/Haaland upper limit of 0.05 (dimensionless)"
        ));
    }

    match fric_model {
        FrictionModel::Filonenko => {
            if rel_roughness > 0.0 {
                warnings.push(format!(
                    "{label} stream: Filonenko correlation assumes smooth walls (eps/D_h = 0), but eps/D_h = {rel_roughness:.5} (dimensionless) was supplied"
                ));
            }
            if re < 3000.0 || re > 5e6 {
                warnings.push(format!(
                    "{label} stream: Reynolds number Re = {re:.1} (dimensionless) is outside Filonenko range [3000, 5.0e6] (dimensionless)"
                ));
            }
            filonenko_friction(re)
        }
        FrictionModel::Haaland => haaland_friction(re, rel_roughness),
        FrictionModel::Colebrook => colebrook_white_friction(re, rel_roughness),
        FrictionModel::Auto => {
            if rel_roughness <= 0.0 {
                filonenko_friction(re)
            } else {
                colebrook_white_friction(re, rel_roughness)
            }
        }
    }
}

pub fn solve_stream_convection(inp: &StreamHydroInput) -> Result<StreamHydroOutput, HydroError> {
    let metrics = geometry_metrics(inp.geometry, inp.label)?;
    if inp.m_dot_kg_per_s <= 0.0 {
        return Err(HydroError::new(
            format!("{} stream mass flow rate ({} kg/s) must be > 0 kg/s", inp.label, inp.m_dot_kg_per_s),
            "Provide a positive mass flow rate.",
        ));
    }
    if inp.mu_pa_s <= 0.0 || inp.k_w_per_m_k <= 0.0 || inp.cp_j_per_kg_k <= 0.0 {
        return Err(HydroError::new(
            format!(
                "{} stream thermophysical properties mu ({} Pa s), k ({} W/(m K)), cp ({} J/(kg K)) must be strictly positive",
                inp.label, inp.mu_pa_s, inp.k_w_per_m_k, inp.cp_j_per_kg_k
            ),
            "Check fluid dynamic viscosity, thermal conductivity, and specific heat.",
        ));
    }
    if inp.channels == 0 || inp.passes == 0 {
        return Err(HydroError::new(
            format!("{} channels and passes must be >= 1", inp.label),
            "Use positive integer channel and pass counts.",
        ));
    }

    let m_dot_ch = inp.m_dot_kg_per_s / (inp.channels as f64);
    let velocity = inp.rho_kg_m3.map(|rho| m_dot_ch / (rho * metrics.flow_area_m2));
    // Re = rho * V * D_h / mu = m_dot_ch * D_h / (mu * A_c) so rho is not required for Nu/h.
    let re = m_dot_ch * metrics.d_h_m / (inp.mu_pa_s * metrics.flow_area_m2);
    let pr = inp.cp_j_per_kg_k * inp.mu_pa_s / inp.k_w_per_m_k;
    let rel_roughness = inp.roughness_m / metrics.d_h_m;
    let l_over_dh = inp.length_m.map(|l| l / metrics.d_h_m);

    let mut warnings = Vec::new();

    if re >= 2300.0 {
        if let DuctGeometry::Annulus { d_inner_m, d_outer_m, heated_wall: AnnulusWall::Inner } =
            inp.geometry
        {
            if d_inner_m / d_outer_m < 0.2 {
                warnings.push(format!(
                    "{} stream: turbulent inner-wall annulus Nusselt number using hydraulic diameter has reduced accuracy for D_i/D_o = {:.3} < 0.2 (dimensionless)",
                    inp.label,
                    d_inner_m / d_outer_m
                ));
            }
        }
    }

    let active_model = match inp.conv_model {
        ConvectionModel::Auto => {
            if re < 2300.0 {
                ConvectionModel::Laminar
            } else {
                ConvectionModel::Gnielinski
            }
        }
        m => m,
    };

    let f_bulk = compute_bulk_friction(
        re,
        rel_roughness,
        inp.geometry,
        inp.fric_model,
        inp.label,
        &mut warnings,
    );

    let (mut nu, corr_name) = match active_model {
        ConvectionModel::Auto => unreachable!(),
        ConvectionModel::Gnielinski => {
            if re <= 1000.0 {
                return Err(HydroError::new(
                    format!(
                        "{} stream: Gnielinski correlation cannot be used at Re = {re:.2} <= 1000 (dimensionless); formula yields non-positive Nu",
                        inp.label
                    ),
                    "Switch correlation to `laminar` or `auto`, or increase mass flow rate above Re = 2300.",
                ));
            }
            if re < 2300.0 {
                warnings.push(format!(
                    "{} stream: Gnielinski correlation applied in laminar regime Re = {re:.1} < 2300 (dimensionless; standard turbulent range starts at 3000 dimensionless)",
                    inp.label
                ));
            } else if re < 3000.0 {
                warnings.push(format!(
                    "{} stream: Re = {re:.1} (dimensionless) is in transitional zone below conservative Gnielinski lower limit of 3000 (dimensionless)",
                    inp.label
                ));
            } else if re > 5e6 {
                warnings.push(format!(
                    "{} stream: Re = {re:.3e} (dimensionless) exceeds Gnielinski upper limit of 5.0e6 (dimensionless)",
                    inp.label
                ));
            }
            if pr < 0.5 || pr > 2000.0 {
                warnings.push(format!(
                    "{} stream: Pr = {pr:.4} (dimensionless) is outside Gnielinski validity range [0.5, 2000] (dimensionless)",
                    inp.label
                ));
            }
            if let Some(ratio) = l_over_dh {
                if ratio < 10.0 && !inp.entry_correction {
                    warnings.push(format!(
                        "{} stream: L/D_h = {ratio:.2} (dimensionless) is below fully developed turbulent threshold 10 (dimensionless); enable entry_correction for short tubes",
                        inp.label
                    ));
                }
            }
            // Gnielinski uses smooth-pipe Filonenko friction unless wall roughness is non-zero;
            // warn when roughness moves flow out of the hydraulically smooth regime (Re_eps > 5).
            let f_g = if rel_roughness <= 0.0 && !matches!(inp.fric_model, FrictionModel::Colebrook | FrictionModel::Haaland) {
                filonenko_friction(re)
            } else {
                f_bulk
            };
            if rel_roughness > 0.0 {
                let re_eps = re * rel_roughness * (f_g / 8.0).sqrt();
                if re_eps > 5.0 {
                    warnings.push(format!(
                        "{} stream: roughness Reynolds number Re_eps = {re_eps:.1} > 5 (dimensionless); Gnielinski assumes hydraulically smooth walls (consider bhatti_shah for fully rough Re_eps > 70)",
                        inp.label
                    ));
                }
            }
            let sq = (f_g / 8.0).sqrt();
            let denom = 1.0 + 12.7 * sq * (pr.powf(2.0 / 3.0) - 1.0);
            if denom <= 0.0 {
                return Err(HydroError::new(
                    format!(
                        "{} stream: Gnielinski denominator <= 0 at Re = {re:.1}, Pr = {pr:.5} (dimensionless, below valid lower Pr limit of 0.5 dimensionless)",
                        inp.label
                    ),
                    "Verify Prandtl number >= 0.5 (liquid metals require dedicated correlations not in Gnielinski).",
                ));
            }
            let mut nu_val = (f_g / 8.0) * (re - 1000.0) * pr / denom;
            if inp.entry_correction {
                if let Some(ratio) = l_over_dh {
                    nu_val *= 1.0 + (1.0 / ratio).powf(2.0 / 3.0);
                }
            }
            (nu_val, "gnielinski")
        }
        ConvectionModel::DittusBoelter => {
            if re < 10000.0 {
                warnings.push(format!(
                    "{} stream: Re = {re:.1} (dimensionless) is below Dittus-Boelter lower limit of 10000 (dimensionless)",
                    inp.label
                ));
            }
            if pr < 0.6 || pr > 160.0 {
                warnings.push(format!(
                    "{} stream: Pr = {pr:.4} (dimensionless) is outside Dittus-Boelter validity range [0.6, 160] (dimensionless)",
                    inp.label
                ));
            }
            if let Some(ratio) = l_over_dh {
                if ratio < 10.0 {
                    warnings.push(format!(
                        "{} stream: L/D_h = {ratio:.2} (dimensionless) is below Dittus-Boelter fully developed limit L/D >= 10 (dimensionless)",
                        inp.label
                    ));
                }
            }
            let n = match inp.role {
                StreamRole::ColdHeating => 0.4,
                StreamRole::HotCooling => 0.3,
            };
            (0.023 * re.powf(0.8) * pr.powf(n), "dittus_boelter")
        }
        ConvectionModel::Laminar => {
            if re >= 2300.0 {
                warnings.push(format!(
                    "{} stream: Re = {re:.1} (dimensionless) >= 2300 (dimensionless) exceeds laminar pipe-flow limit",
                    inp.label
                ));
            }
            let nu_val = match inp.geometry {
                DuctGeometry::Circular { .. } | DuctGeometry::General { .. } => {
                    let base = match inp.wall_bc {
                        WallBc::ConstT => 3.657,
                        WallBc::ConstQ => 4.364,
                    };
                    if inp.entry_correction && matches!(inp.geometry, DuctGeometry::Circular { .. }) {
                        if let Some(ratio) = l_over_dh {
                            let gz = re * pr / ratio;
                            if matches!(inp.wall_bc, WallBc::ConstT) && gz > 0.0 {
                                // Lienhard & Lienhard (2024) Eq. (7.29) average Nu_D for isothermal wall.
                                let t1 = (2.264 * gz.powf(-1.0 / 3.0) + 1.7 * gz.powf(-2.0 / 3.0)).tanh();
                                3.657 / t1 + 0.0499 * gz * (1.0 / gz).tanh()
                            } else {
                                base
                            }
                        } else {
                            base
                        }
                    } else {
                        base
                    }
                }
                DuctGeometry::Annulus { d_inner_m, d_outer_m, heated_wall } => {
                    let r_star = d_inner_m / d_outer_m;
                    if matches!(heated_wall, AnnulusWall::Inner) && r_star < 0.05 {
                        warnings.push(format!(
                            "{} stream: annulus diameter ratio D_i/D_o = {r_star:.4} (dimensionless) is below tabulated Table 8.2 minimum 0.05 (extrapolated)",
                            inp.label
                        ));
                    }
                    if matches!(inp.wall_bc, WallBc::ConstQ) {
                        warnings.push(format!(
                            "{} stream: annular laminar table uses constant wall temperature boundary condition (Incropera Table 8.2)",
                            inp.label
                        ));
                    }
                    annulus_laminar_nu(r_star, heated_wall)
                }
                DuctGeometry::Rectangular { width_m, height_m } => {
                    let aspect = width_m.min(height_m) / width_m.max(height_m);
                    rectangular_laminar_nu(aspect, inp.wall_bc)
                }
            };
            (nu_val, "laminar")
        }
        ConvectionModel::BhattiShah => {
            if rel_roughness <= 0.0 {
                return Err(HydroError::new(
                    format!(
                        "{} stream: Bhatti-Shah rough-wall correlation requires roughness_m > 0 m (got 0 m)",
                        inp.label
                    ),
                    "Specify wall roughness_m > 0 m or select Gnielinski/auto for smooth tubes.",
                ));
            }
            let re_eps = re * rel_roughness * (f_bulk / 8.0).sqrt();
            if re < 1e4 {
                warnings.push(format!(
                    "{} stream: Re = {re:.1} (dimensionless) is below Bhatti-Shah lower limit of 10000 (dimensionless)",
                    inp.label
                ));
            }
            if pr < 0.5 || pr > 10.0 {
                warnings.push(format!(
                    "{} stream: Pr = {pr:.4} (dimensionless) is outside Bhatti-Shah range [0.5, 10] (dimensionless)",
                    inp.label
                ));
            }
            if rel_roughness < 0.002 || rel_roughness > 0.05 {
                warnings.push(format!(
                    "{} stream: eps/D_h = {rel_roughness:.5} (dimensionless) is outside Bhatti-Shah range [0.002, 0.05] (dimensionless)",
                    inp.label
                ));
            }
            if re_eps <= 70.0 {
                warnings.push(format!(
                    "{} stream: roughness Reynolds number Re_eps = {re_eps:.1} <= 70 (dimensionless); Bhatti-Shah correlation assumes fully rough Re_eps > 70",
                    inp.label
                ));
            }
            let sq = (f_bulk / 8.0).sqrt();
            let denom = 1.0 + sq * (4.5 * re_eps.powf(0.2) * pr.sqrt() - 8.48);
            if denom <= 0.0 {
                return Err(HydroError::new(
                    format!("{} stream: Bhatti-Shah denominator <= 0 at Re_eps={re_eps:.2}, Pr={pr:.4}", inp.label),
                    "Verify Prandtl number and roughness parameters.",
                ));
            }
            ((f_bulk / 8.0) * re * pr / denom, "bhatti_shah")
        }
    };

    // Petukhov (1970) liquid variable-viscosity corrections (Lienhard Eqs. 7.44 & 7.46).
    let mut f_dp = f_bulk;
    if let Some(mu_w) = inp.mu_wall_pa_s {
        if mu_w <= 0.0 {
            return Err(HydroError::new(
                format!("{} stream wall viscosity mu_wall_Pa_s ({mu_w} Pa s) must be > 0 Pa s", inp.label),
                "Provide a positive dynamic viscosity in Pa s.",
            ));
        }
        let ratio = inp.mu_pa_s / mu_w;
        if rel_roughness > 0.0 {
            warnings.push(format!(
                "{} stream: Petukhov variable-viscosity correction applies to smooth walls only (Lienhard Ex. 7.4), but roughness_m = {} m > 0",
                inp.label, inp.roughness_m
            ));
        }
        if matches!(active_model, ConvectionModel::Gnielinski | ConvectionModel::DittusBoelter) {
            if ratio < 0.025 || ratio > 12.5 {
                warnings.push(format!(
                    "{} stream: viscosity ratio mu_b/mu_w = {ratio:.3} (dimensionless) is outside Petukhov Nu range [0.025, 12.5] (dimensionless)",
                    inp.label
                ));
            }
            let exp_n = match inp.role {
                StreamRole::ColdHeating => 0.11,
                StreamRole::HotCooling => 0.25,
            };
            nu *= ratio.powf(exp_n);
        }
        if re >= 2300.0 && rel_roughness <= 0.0 {
            if ratio < 0.5 || ratio > 3.0 {
                warnings.push(format!(
                    "{} stream: viscosity ratio mu_b/mu_w = {ratio:.3} (dimensionless) is outside Petukhov friction range [0.5, 3.0] (dimensionless)",
                    inp.label
                ));
            }
            if matches!(inp.role, StreamRole::ColdHeating) && ratio >= 6.9 {
                return Err(HydroError::new(
                    format!(
                        "{} stream: viscosity ratio mu_b/mu_w = {ratio:.3} >= 6.9 exceeds Petukhov Eq. (7.46) smooth-wall friction validity range [0.5, 3.0] where (7 - mu_b/mu_w)/6 becomes non-positive",
                        inp.label
                    ),
                    "Verify mu_Pa_s and mu_wall_Pa_s, or omit mu_wall_Pa_s for extreme viscosity ratios.",
                ));
            }
            f_dp = match inp.role {
                StreamRole::ColdHeating => f_bulk * (7.0 - ratio) / 6.0,
                StreamRole::HotCooling => f_bulk * ratio.powf(-0.24),
            };
        }
    }

    let h_w_per_m2_k = nu * inp.k_w_per_m_k / metrics.d_h_m;
    let (dp_pa, pump_power_w) = match (velocity, inp.rho_kg_m3) {
        (Some(v), Some(rho)) => {
            if inp.length_m.is_some() || inp.k_minor > 0.0 {
                let l_tot = inp.length_m.unwrap_or(0.0) * (inp.passes as f64);
                let dp = (f_dp * l_tot / metrics.d_h_m + inp.k_minor) * 0.5 * rho * v * v;
                let w_p = (inp.m_dot_kg_per_s / rho) * dp;
                (Some(dp), Some(w_p))
            } else {
                (None, None)
            }
        }
        _ => (None, None),
    };

    Ok(StreamHydroOutput {
        d_h_m: metrics.d_h_m,
        flow_area_m2: metrics.flow_area_m2,
        heated_perimeter_m: metrics.heated_perimeter_m,
        velocity_m_per_s: velocity,
        re,
        pr,
        f_darcy: f_dp,
        nu,
        h_w_per_m2_k,
        dp_pa,
        pump_power_w,
        correlation_used: corr_name,
        warnings,
    })
}
