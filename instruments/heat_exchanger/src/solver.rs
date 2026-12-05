//! Request parsing, domain validation, thermal-hydraulic coupling, and rating/sizing dispatch.

use crate::convection::{
    solve_stream_convection, AnnulusWall, ConvectionModel, DuctGeometry, FrictionModel,
    HydroError, StreamHydroInput, StreamHydroOutput, StreamRole, WallBc,
};
use crate::hx::{
    crossflow_both_mixed_peak, effectiveness, f_factor, lmtd, max_effectiveness,
    ntu_from_effectiveness, Arrangement,
};
use serde_json::{json, Map, Value};
use std::f64::consts::PI;

#[derive(Debug)]
pub struct SolverError {
    pub error: String,
    pub hint: Option<String>,
}

impl SolverError {
    pub fn new(error: impl Into<String>, hint: impl Into<String>) -> Self {
        Self { error: error.into(), hint: Some(hint.into()) }
    }
}

impl From<HydroError> for SolverError {
    fn from(e: HydroError) -> Self {
        Self { error: e.error, hint: e.hint }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AreaBasis {
    Planar,
    TubeInner,
    TubeOuter,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TubeSide {
    Hot,
    Cold,
}

fn opt_f64(inputs: &Map<String, Value>, key: &str) -> Result<Option<f64>, SolverError> {
    match inputs.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v.as_f64().filter(|x| x.is_finite()).map(Some).ok_or_else(|| {
            SolverError::new(
                format!("input '{key}' must be a finite number"),
                "Check JSON numeric formatting.",
            )
        }),
    }
}

fn req_f64(inputs: &Map<String, Value>, key: &str) -> Result<f64, SolverError> {
    opt_f64(inputs, key)?.ok_or_else(|| {
        SolverError::new(
            format!("missing required numeric input '{key}'"),
            "Provide all required temperatures and stream specifications.",
        )
    })
}

fn opt_str<'a>(inputs: &'a Map<String, Value>, key: &str) -> Result<Option<&'a str>, SolverError> {
    match inputs.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v.as_str().map(Some).ok_or_else(|| {
            SolverError::new(format!("input '{key}' must be a string"), "Check option spelling.")
        }),
    }
}

fn opt_bool(inputs: &Map<String, Value>, key: &str, default: bool) -> Result<bool, SolverError> {
    match inputs.get(key) {
        None | Some(Value::Null) => Ok(default),
        Some(v) => v.as_bool().ok_or_else(|| {
            SolverError::new(format!("input '{key}' must be a boolean"), "Use true or false.")
        }),
    }
}

fn opt_u32(inputs: &Map<String, Value>, key: &str, default: u32) -> Result<u32, SolverError> {
    match inputs.get(key) {
        None | Some(Value::Null) => Ok(default),
        Some(v) => {
            let n = v.as_u64().ok_or_else(|| {
                SolverError::new(
                    format!("input '{key}' must be a positive integer"),
                    "Provide an integer >= 1.",
                )
            })?;
            u32::try_from(n).map_err(|_| {
                SolverError::new(format!("input '{key}' out of u32 range"), "Use a smaller count.")
            })
        }
    }
}

fn parse_conv_model(s: Option<&str>) -> Result<ConvectionModel, SolverError> {
    match s.unwrap_or("auto") {
        "auto" => Ok(ConvectionModel::Auto),
        "gnielinski" => Ok(ConvectionModel::Gnielinski),
        "dittus_boelter" => Ok(ConvectionModel::DittusBoelter),
        "laminar" => Ok(ConvectionModel::Laminar),
        "bhatti_shah" => Ok(ConvectionModel::BhattiShah),
        other => Err(SolverError::new(
            format!("unknown convection correlation '{other}'"),
            "Use auto, gnielinski, dittus_boelter, laminar, or bhatti_shah.",
        )),
    }
}

fn parse_fric_model(s: Option<&str>) -> Result<FrictionModel, SolverError> {
    match s.unwrap_or("auto") {
        "auto" => Ok(FrictionModel::Auto),
        "filonenko" => Ok(FrictionModel::Filonenko),
        "colebrook" => Ok(FrictionModel::Colebrook),
        "haaland" => Ok(FrictionModel::Haaland),
        other => Err(SolverError::new(
            format!("unknown friction_model '{other}'"),
            "Use auto, filonenko, colebrook, or haaland.",
        )),
    }
}

fn parse_geometry(inputs: &Map<String, Value>, prefix: &str) -> Result<Option<DuctGeometry>, SolverError> {
    let geom_key = format!("{prefix}_geometry");
    let explicit_geom = opt_str(inputs, &geom_key)?;
    let d_k = format!("{prefix}_diameter_m");
    let ai_k = format!("{prefix}_annulus_d_inner_m");
    let ao_k = format!("{prefix}_annulus_d_outer_m");
    let aw_k = format!("{prefix}_annulus_heated_wall");
    let w_k = format!("{prefix}_width_m");
    let h_k = format!("{prefix}_height_m");
    let dh_k = format!("{prefix}_D_h_m");
    let ac_k = format!("{prefix}_flow_area_m2");

    let has_circ = opt_f64(inputs, &d_k)?.is_some();
    let has_ann = opt_f64(inputs, &ai_k)?.is_some() || opt_f64(inputs, &ao_k)?.is_some();
    let has_rect = opt_f64(inputs, &w_k)?.is_some() || opt_f64(inputs, &h_k)?.is_some();
    let has_gen = opt_f64(inputs, &dh_k)?.is_some() || opt_f64(inputs, &ac_k)?.is_some();

    let kind = match explicit_geom {
        Some(g) => g,
        None => {
            if has_ann {
                "annulus"
            } else if has_rect {
                "rectangular"
            } else if has_gen {
                "general"
            } else if has_circ {
                "circular"
            } else {
                return Ok(None);
            }
        }
    };

    match kind {
        "circular" => match opt_f64(inputs, &d_k)? {
            Some(d_m) => Ok(Some(DuctGeometry::Circular { d_m })),
            None => {
                if explicit_geom.is_some() {
                    Err(SolverError::new(
                        format!("{prefix}_geometry='circular' requires '{d_k}'"),
                        "Provide circular tube diameter in metres.",
                    ))
                } else {
                    Ok(None)
                }
            }
        },
        "annulus" => {
            let d_inner_m = req_f64(inputs, &ai_k)?;
            let d_outer_m = req_f64(inputs, &ao_k)?;
            let heated_wall = match opt_str(inputs, &aw_k)?.unwrap_or("inner") {
                "inner" => AnnulusWall::Inner,
                "outer" => AnnulusWall::Outer,
                other => {
                    return Err(SolverError::new(
                        format!("unknown {aw_k} '{other}'"),
                        "Use 'inner' or 'outer'.",
                    ))
                }
            };
            Ok(Some(DuctGeometry::Annulus { d_inner_m, d_outer_m, heated_wall }))
        }
        "rectangular" => {
            let width_m = req_f64(inputs, &w_k)?;
            let height_m = req_f64(inputs, &h_k)?;
            Ok(Some(DuctGeometry::Rectangular { width_m, height_m }))
        }
        "general" => {
            let d_h_m = req_f64(inputs, &dh_k)?;
            let flow_area_m2 = req_f64(inputs, &ac_k)?;
            Ok(Some(DuctGeometry::General { d_h_m, flow_area_m2 }))
        }
        other => Err(SolverError::new(
            format!("unknown {geom_key} '{other}'"),
            "Use circular, annulus, rectangular, or general.",
        )),
    }
}

struct StreamBundle {
    c_w_per_k: Option<f64>, // None means isothermal phase change (C -> infinity)
    geom: Option<DuctGeometry>,
    length_m: Option<f64>,
    channels: u32,
    passes: u32,
    fouling_m2_k_per_w: f64,
    h_explicit: Option<f64>,
    hydro: Option<StreamHydroOutput>,
}

fn process_stream(
    inputs: &Map<String, Value>,
    prefix: &'static str,
    role: StreamRole,
    fric_model: FrictionModel,
) -> Result<StreamBundle, SolverError> {
    let iso = opt_bool(inputs, &format!("{prefix}_isothermal"), false)?;
    let m_dot = opt_f64(inputs, &format!("{prefix}_m_dot_kg_per_s"))?;
    let cp = opt_f64(inputs, &format!("{prefix}_cp_J_per_kg_K"))?;
    let c_direct = opt_f64(inputs, &format!("{prefix}_C_W_per_K"))?;
    let h_explicit = opt_f64(inputs, &format!("{prefix}_h_W_per_m2_K"))?;
    let length_m = opt_f64(inputs, &format!("{prefix}_length_m"))?;
    let channels = opt_u32(inputs, &format!("{prefix}_channels"), 1)?;
    let passes = opt_u32(inputs, &format!("{prefix}_passes"), 1)?;
    let fouling = opt_f64(inputs, &format!("{prefix}_fouling_m2_K_per_W"))?.unwrap_or(0.0);

    if channels == 0 || passes == 0 {
        return Err(SolverError::new(
            format!("{prefix}_channels and {prefix}_passes must be >= 1"),
            "Provide positive integer counts.",
        ));
    }

    let c_w_per_k = if iso {
        if c_direct.is_some() {
            return Err(SolverError::new(
                format!("{prefix}_isothermal=true conflicts with finite {prefix}_C_W_per_K"),
                "Omit C_W_per_K when modeling an isothermal condensing or boiling stream.",
            ));
        }
        None
    } else {
        match (c_direct, m_dot, cp) {
            (Some(c), Some(m), Some(cp_v)) => {
                let prod = m * cp_v;
                if (c - prod).abs() / c.max(1e-30) > 1e-3 {
                    return Err(SolverError::new(
                        format!(
                            "{prefix}_C_W_per_K ({c} W/K) disagrees with {prefix}_m_dot_kg_per_s * {prefix}_cp_J_per_kg_K ({prod} W/K)"
                        ),
                        "Supply either C_W_per_K or consistent (m_dot, cp) values.",
                    ));
                }
                Some(c)
            }
            (Some(c), _, _) => Some(c),
            (None, Some(m), Some(cp_v)) => Some(m * cp_v),
            _ => {
                return Err(SolverError::new(
                    format!(
                        "{prefix} stream heat capacity rate is underdetermined: provide {prefix}_m_dot_kg_per_s and {prefix}_cp_J_per_kg_K, or {prefix}_C_W_per_K, or set {prefix}_isothermal=true"
                    ),
                    "Specify stream flow rate and specific heat or direct C_W_per_K.",
                ));
            }
        }
    };

    let geom = parse_geometry(inputs, prefix)?;
    let mu = opt_f64(inputs, &format!("{prefix}_mu_Pa_s"))?;
    let mu_wall = opt_f64(inputs, &format!("{prefix}_mu_wall_Pa_s"))?;
    let k = opt_f64(inputs, &format!("{prefix}_k_W_per_m_K"))?;
    let rho = opt_f64(inputs, &format!("{prefix}_rho_kg_m3"))?;
    let roughness = opt_f64(inputs, &format!("{prefix}_roughness_m"))?.unwrap_or(0.0);
    let k_minor = opt_f64(inputs, &format!("{prefix}_K_minor"))?.unwrap_or(0.0);
    let conv_model = parse_conv_model(opt_str(inputs, &format!("{prefix}_correlation"))?)?;
    let wall_bc = match opt_str(inputs, &format!("{prefix}_boundary_condition"))?.unwrap_or("const_T") {
        "const_T" => WallBc::ConstT,
        "const_q" => WallBc::ConstQ,
        other => {
            return Err(SolverError::new(
                format!("unknown {prefix}_boundary_condition '{other}'"),
                "Use 'const_T' or 'const_q'.",
            ))
        }
    };
    let entry_corr = opt_bool(inputs, &format!("{prefix}_entry_correction"), false)?;

    let has_any_transport = mu.is_some() || k.is_some();
    let hydro = match (geom, m_dot, cp, mu, k) {
        (Some(g), Some(m_v), Some(cp_v), Some(mu_v), Some(k_v)) => {
            let out = solve_stream_convection(&StreamHydroInput {
                label: prefix,
                role,
                m_dot_kg_per_s: m_v,
                channels,
                passes,
                geometry: g,
                length_m,
                rho_kg_m3: rho,
                mu_pa_s: mu_v,
                mu_wall_pa_s: mu_wall,
                k_w_per_m_k: k_v,
                cp_j_per_kg_k: cp_v,
                roughness_m: roughness,
                k_minor,
                conv_model,
                fric_model,
                wall_bc,
                entry_correction: entry_corr,
            })?;
            Some(out)
        }
        _ => {
            if has_any_transport && h_explicit.is_none() {
                return Err(SolverError::new(
                    format!(
                        "{prefix} stream has partial transport properties without complete geometry/flow inputs needed for convection (requires geometry dimensions, {prefix}_m_dot_kg_per_s, {prefix}_cp_J_per_kg_K, {prefix}_mu_Pa_s, and {prefix}_k_W_per_m_K)"
                    ),
                    "Supply all convection inputs for this side, or supply explicit h_W_per_m2_K / U_W_per_m2_K.",
                ));
            }
            None
        }
    };

    Ok(StreamBundle {
        c_w_per_k,
        geom,
        length_m,
        channels,
        passes,
        fouling_m2_k_per_w: fouling,
        h_explicit,
        hydro,
    })
}

fn infer_tube_diam(geom: Option<DuctGeometry>) -> Option<f64> {
    match geom? {
        DuctGeometry::Circular { d_m } => Some(d_m),
        DuctGeometry::Annulus { d_inner_m, .. } => Some(d_inner_m),
        _ => None,
    }
}

fn insert_side_outputs(
    out: &mut Map<String, Value>,
    prefix: &str,
    s: &StreamBundle,
    h_used: Option<f64>,
) {
    let mut put = |suffix: &str, val: Option<f64>| {
        let key = format!("{prefix}_{suffix}");
        match val {
            Some(x) if x.is_finite() => {
                out.insert(key, json!(x));
            }
            _ => {
                out.insert(key, Value::Null);
            }
        }
    };
    if let Some(hy) = &s.hydro {
        put("D_h_m", Some(hy.d_h_m));
        put("flow_area_m2", Some(hy.flow_area_m2));
        put("velocity_m_per_s", hy.velocity_m_per_s);
        put("Re", Some(hy.re));
        put("Pr", Some(hy.pr));
        put("f_darcy", Some(hy.f_darcy));
        put("Nu", Some(hy.nu));
        put("h_W_per_m2_K", Some(h_used.unwrap_or(hy.h_w_per_m2_k)));
        put("dp_Pa", hy.dp_pa);
        put("pump_power_W", hy.pump_power_w);
        let corr = if s.h_explicit.is_some() { "specified" } else { hy.correlation_used };
        out.insert(format!("{prefix}_correlation_used"), json!(corr));
    } else {
        put("D_h_m", None);
        put("flow_area_m2", None);
        put("velocity_m_per_s", None);
        put("Re", None);
        put("Pr", None);
        put("f_darcy", None);
        put("Nu", None);
        put("h_W_per_m2_K", h_used);
        put("dp_Pa", None);
        put("pump_power_W", None);
        let corr = if s.h_explicit.is_some() {
            json!("specified")
        } else {
            Value::Null
        };
        out.insert(format!("{prefix}_correlation_used"), corr);
    }
}

pub fn dispatch(inputs: &Map<String, Value>) -> Result<Map<String, Value>, SolverError> {
    let mode = opt_str(inputs, "mode")?.unwrap_or("rating");
    if mode != "rating" && mode != "sizing" {
        return Err(SolverError::new(
            format!("unknown mode '{mode}'"),
            "Use 'rating' or 'sizing'.",
        ));
    }

    let arr_str = opt_str(inputs, "arrangement")?.unwrap_or("counterflow");
    let shell_passes_in = opt_u32(inputs, "shell_passes", 1)?;
    let arr = match arr_str {
        "counterflow" => Arrangement::Counterflow,
        "parallel_flow" => Arrangement::ParallelFlow,
        "shell_and_tube_1_2n" => {
            if inputs.contains_key("shell_passes") && shell_passes_in != 1 {
                return Err(SolverError::new(
                    format!("arrangement 'shell_and_tube_1_2n' requires shell_passes=1 (got {shell_passes_in})"),
                    "Use 'shell_and_tube_n_2n' for multi-shell exchangers.",
                ));
            }
            Arrangement::ShellAndTube1To2n
        }
        "shell_and_tube_n_2n" => {
            if shell_passes_in < 1 {
                return Err(SolverError::new(
                    format!("shell_passes ({shell_passes_in}) must be >= 1"),
                    "Specify a positive number of shell passes.",
                ));
            }
            Arrangement::ShellAndTubeNTo2n { shells: shell_passes_in }
        }
        "crossflow_both_unmixed" => Arrangement::CrossflowBothUnmixed,
        "crossflow_cmax_mixed" => Arrangement::CrossflowCmaxMixed,
        "crossflow_cmin_mixed" => Arrangement::CrossflowCminMixed,
        "crossflow_both_mixed" => Arrangement::CrossflowBothMixed,
        other => {
            return Err(SolverError::new(
                format!("unknown arrangement '{other}'"),
                "Select one of counterflow, parallel_flow, shell_and_tube_1_2n, shell_and_tube_n_2n, crossflow_both_unmixed, crossflow_cmax_mixed, crossflow_cmin_mixed, crossflow_both_mixed.",
            ))
        }
    };

    let t_h_in = req_f64(inputs, "hot_T_in_K")?;
    let t_c_in = req_f64(inputs, "cold_T_in_K")?;
    if t_h_in <= t_c_in {
        return Err(SolverError::new(
            format!(
                "hot_T_in_K ({t_h_in} K) must exceed cold_T_in_K ({t_c_in} K) by the Second Law"
            ),
            "Swap stream labels or provide valid hot > cold inlet temperatures.",
        ));
    }

    let fric_model = parse_fric_model(opt_str(inputs, "friction_model")?)?;
    let hot = process_stream(inputs, "hot", StreamRole::HotCooling, fric_model)?;
    let cold = process_stream(inputs, "cold", StreamRole::ColdHeating, fric_model)?;

    if hot.c_w_per_k.is_none() && cold.c_w_per_k.is_none() {
        return Err(SolverError::new(
            "hot_isothermal and cold_isothermal cannot both be true",
            "At least one stream must have finite heat capacity rate C = m_dot * cp > 0 W/K.",
        ));
    }

    let mut warnings = Vec::new();
    if let Some(hy) = &hot.hydro {
        warnings.extend(hy.warnings.clone());
    }
    if let Some(hy) = &cold.hydro {
        warnings.extend(hy.warnings.clone());
    }

    let h_h = hot.h_explicit.or_else(|| hot.hydro.as_ref().map(|h| h.h_w_per_m2_k));
    let h_c = cold.h_explicit.or_else(|| cold.hydro.as_ref().map(|h| h.h_w_per_m2_k));

    let area_basis = match opt_str(inputs, "area_basis")?.unwrap_or("planar") {
        "planar" => AreaBasis::Planar,
        "tube_inner" => AreaBasis::TubeInner,
        "tube_outer" => AreaBasis::TubeOuter,
        other => {
            return Err(SolverError::new(
                format!("unknown area_basis '{other}'"),
                "Use planar, tube_inner, or tube_outer.",
            ))
        }
    };

    let tube_side = match opt_str(inputs, "tube_side")?.unwrap_or("auto") {
        "hot" => TubeSide::Hot,
        "cold" => TubeSide::Cold,
        "auto" => {
            if matches!(hot.geom, Some(DuctGeometry::Annulus { .. })) {
                TubeSide::Cold
            } else if matches!(cold.geom, Some(DuctGeometry::Annulus { .. })) {
                TubeSide::Hot
            } else {
                TubeSide::Cold
            }
        }
        other => {
            return Err(SolverError::new(
                format!("unknown tube_side '{other}'"),
                "Use auto, hot, or cold.",
            ))
        }
    };

    let wall_t = opt_f64(inputs, "wall_thickness_m")?.unwrap_or(0.0);
    let wall_k = opt_f64(inputs, "wall_k_W_per_m_K")?;
    let r_tot_foul = opt_f64(inputs, "R_total_fouling_m2_K_per_W")?.unwrap_or(0.0);
    let r_f_all = r_tot_foul + hot.fouling_m2_k_per_w + cold.fouling_m2_k_per_w;

    let wall_di_opt = opt_f64(inputs, "wall_d_inner_m")?;
    let wall_do_opt = opt_f64(inputs, "wall_d_outer_m")?;
    let (wall_di, wall_do) = match (wall_di_opt, wall_do_opt) {
        (Some(di), Some(do_)) => {
            if do_ < di || di <= 0.0 {
                return Err(SolverError::new(
                    format!("cylindrical wall requires 0 < wall_d_inner_m ({di} m) <= wall_d_outer_m ({do_} m)"),
                    "Check tube inner and outer diameters.",
                ));
            }
            (Some(di), Some(do_))
        }
        (Some(d), None) | (None, Some(d)) => {
            if wall_t > 0.0 {
                if wall_di_opt.is_some() {
                    (Some(d), Some(d + 2.0 * wall_t))
                } else {
                    if d <= 2.0 * wall_t {
                        return Err(SolverError::new(
                            format!("wall_d_outer_m ({d} m) <= 2 * wall_thickness_m ({wall_t} m)"),
                            "Check tube outer diameter and wall thickness.",
                        ));
                    }
                    (Some(d - 2.0 * wall_t), Some(d))
                }
            } else {
                (Some(d), Some(d))
            }
        }
        (None, None) => {
            if !matches!(area_basis, AreaBasis::Planar) {
                let d_inf = match tube_side {
                    TubeSide::Cold => infer_tube_diam(cold.geom).or_else(|| infer_tube_diam(hot.geom)),
                    TubeSide::Hot => infer_tube_diam(hot.geom).or_else(|| infer_tube_diam(cold.geom)),
                };
                match d_inf {
                    Some(d) => {
                        if wall_t > 0.0 {
                            (Some(d), Some(d + 2.0 * wall_t))
                        } else {
                            (Some(d), Some(d))
                        }
                    }
                    None => {
                        return Err(SolverError::new(
                            format!("area_basis='{:?}' requires wall_d_inner_m / wall_d_outer_m or circular tube geometry", area_basis),
                            "Provide tube diameters or switch area_basis to 'planar'.",
                        ));
                    }
                }
            } else {
                (None, None)
            }
        }
    };

    let u_in = opt_f64(inputs, "U_W_per_m2_K")?;
    let ua_in = opt_f64(inputs, "UA_W_per_K")?;
    let area_in = opt_f64(inputs, "area_m2")?;

    // Compute clean and overall U if possible.
    let (u_clean_opt, u_opt) = if let Some(u_clean) = u_in {
        if u_clean <= 0.0 {
            return Err(SolverError::new(
                format!("U_W_per_m2_K ({u_clean} W/(m^2 K)) must be > 0"),
                "Provide a strictly positive overall heat transfer coefficient.",
            ));
        }
        let u_eff = 1.0 / (1.0 / u_clean + r_f_all);
        (Some(u_clean), Some(u_eff))
    } else if let (Some(hh), Some(hc)) = (h_h, h_c) {
        match area_basis {
            AreaBasis::Planar => {
                let r_wall = if wall_t > 0.0 {
                    let kw = wall_k.ok_or_else(|| {
                        SolverError::new(
                            "wall_k_W_per_m_K is required when wall_thickness_m > 0 m",
                            "Provide wall thermal conductivity in W/(m K).",
                        )
                    })?;
                    if kw <= 0.0 {
                        return Err(SolverError::new(
                            format!("wall_k_W_per_m_K ({kw} W/(m K)) must be > 0"),
                            "Provide positive wall thermal conductivity.",
                        ));
                    }
                    wall_t / kw
                } else {
                    0.0
                };
                let r_clean = 1.0 / hh + r_wall + 1.0 / hc;
                let r_eff = r_clean + r_f_all;
                (Some(1.0 / r_clean), Some(1.0 / r_eff))
            }
            AreaBasis::TubeInner | AreaBasis::TubeOuter => {
                let di = wall_di.expect("validated above");
                let do_ = wall_do.expect("validated above");
                let (h_i, rf_i, h_o, rf_o) = match tube_side {
                    TubeSide::Cold => (hc, cold.fouling_m2_k_per_w, hh, hot.fouling_m2_k_per_w),
                    TubeSide::Hot => (hh, hot.fouling_m2_k_per_w, hc, cold.fouling_m2_k_per_w),
                };
                let r_wall_i = if do_ > di {
                    let kw = wall_k.ok_or_else(|| {
                        SolverError::new(
                            "wall_k_W_per_m_K is required when wall_d_outer_m > wall_d_inner_m",
                            "Provide wall thermal conductivity in W/(m K).",
                        )
                    })?;
                    if kw <= 0.0 {
                        return Err(SolverError::new(
                            format!("wall_k_W_per_m_K ({kw} W/(m K)) must be > 0"),
                            "Provide positive wall thermal conductivity.",
                        ));
                    }
                    0.5 * di * (do_ / di).ln() / kw
                } else {
                    0.0
                };
                let area_ratio = di / do_;
                let inv_u_i_clean = 1.0 / h_i + r_wall_i + area_ratio / h_o;
                let inv_u_i = inv_u_i_clean + rf_i + area_ratio * rf_o + r_tot_foul;
                let scale = match area_basis {
                    AreaBasis::TubeInner => 1.0,
                    AreaBasis::TubeOuter => do_ / di,
                    AreaBasis::Planar => unreachable!(),
                };
                (Some(1.0 / (scale * inv_u_i_clean)), Some(1.0 / (scale * inv_u_i)))
            }
        }
    } else if ua_in.is_some() {
        match area_in {
            Some(a) if a > 0.0 => (None, Some(ua_in.unwrap() / a)),
            _ => (None, None),
        }
    } else {
        return Err(SolverError::new(
            "overall thermal conductance is underdetermined: provide U_W_per_m2_K, UA_W_per_K, or both hot and cold convection inputs / explicit h_W_per_m2_K",
            "Specify both stream heat transfer coefficients or geometry/fluid properties, or pass U_W_per_m2_K / UA_W_per_K directly.",
        ));
    };

    // Total heated perimeter per unit exchanger length, if geometry/wall diameters define one.
    let ref_perimeter_per_m: Option<f64> = match area_basis {
        AreaBasis::TubeInner => wall_di.map(|di| {
            let side = match tube_side {
                TubeSide::Cold => &cold,
                TubeSide::Hot => &hot,
            };
            (side.channels as f64) * (side.passes as f64) * PI * di
        }),
        AreaBasis::TubeOuter => wall_do.map(|do_| {
            let side = match tube_side {
                TubeSide::Cold => &cold,
                TubeSide::Hot => &hot,
            };
            (side.channels as f64) * (side.passes as f64) * PI * do_
        }),
        AreaBasis::Planar => {
            let side = match tube_side {
                TubeSide::Cold => &cold,
                TubeSide::Hot => &hot,
            };
            side.hydro
                .as_ref()
                .and_then(|hy| hy.heated_perimeter_m.map(|p| (side.channels as f64) * (side.passes as f64) * p))
                .or_else(|| {
                    let other = match tube_side {
                        TubeSide::Cold => &hot,
                        TubeSide::Hot => &cold,
                    };
                    other.hydro.as_ref().and_then(|hy| {
                        hy.heated_perimeter_m
                            .map(|p| (other.channels as f64) * (other.passes as f64) * p)
                    })
                })
        }
    };

    let (c_min, c_max_opt, cr, c_min_side) = match (hot.c_w_per_k, cold.c_w_per_k) {
        (Some(ch), Some(cc)) => {
            if ch <= cc {
                (ch, Some(cc), ch / cc, "hot")
            } else {
                (cc, Some(ch), cc / ch, "cold")
            }
        }
        (None, Some(cc)) => (cc, None, 0.0, "cold"),
        (Some(ch), None) => (ch, None, 0.0, "hot"),
        (None, None) => unreachable!(),
    };

    let q_max = c_min * (t_h_in - t_c_in);
    let eps_max = max_effectiveness(arr, cr);

    let (ntu, eps, q_w, area_out, ua_out, required_len_out) = if mode == "rating" {
        let (ua, area_opt) = if let Some(ua) = ua_in {
            if ua <= 0.0 {
                return Err(SolverError::new(
                    format!("UA_W_per_K ({ua} W/K) must be > 0"),
                    "Provide positive UA.",
                ));
            }
            if let (Some(a), Some(_)) = (area_in, u_in) {
                let prod = u_opt.unwrap() * a;
                if (ua - prod).abs() / ua > 1e-3 {
                    return Err(SolverError::new(
                        format!("UA_W_per_K ({ua} W/K) conflicts with U_eff * area_m2 ({prod:.3} W/K)"),
                        "Omit one of UA_W_per_K or area_m2/U_W_per_m2_K.",
                    ));
                }
            }
            (ua, area_in.or_else(|| u_opt.map(|u| ua / u)))
        } else {
            let u = u_opt.expect("u_opt present when UA omitted");
            let area = match area_in {
                Some(a) => a,
                None => {
                    let ref_l = match tube_side {
                        TubeSide::Cold => cold.length_m.or(hot.length_m),
                        TubeSide::Hot => hot.length_m.or(cold.length_m),
                    };
                    match (ref_l, ref_perimeter_per_m) {
                        (Some(l), Some(p)) => l * p,
                        _ => {
                            return Err(SolverError::new(
                                "rating mode requires area_m2, UA_W_per_K, or passage length_m with computable heated perimeter",
                                "Provide heat transfer surface area_m2 or UA_W_per_K.",
                            ));
                        }
                    }
                }
            };
            if area <= 0.0 {
                return Err(SolverError::new(
                    format!("area_m2 ({area} m^2) must be > 0"),
                    "Provide positive surface area.",
                ));
            }
            (u * area, Some(area))
        };

        let ntu = ua / c_min;
        if matches!(arr, Arrangement::CrossflowBothMixed) && cr > 1e-12 {
            let (n_peak, e_peak) = crossflow_both_mixed_peak(cr);
            if ntu > n_peak {
                warnings.push(format!(
                    "crossflow_both_mixed: NTU = {ntu:.4} (dimensionless) exceeds turning point NTU_peak = {n_peak:.4} (dimensionless, eps_peak = {e_peak:.4}); beyond this point effectiveness drops toward 1/(1+Cr)"
                ));
            }
        }
        let eps = effectiveness(arr, ntu, cr);
        let q_w = eps * q_max;
        (ntu, eps, q_w, area_opt, ua, None)
    } else {
        // Sizing mode: derive unique target effectiveness from target_Q_W / target_T_*_out_K / target_effectiveness.
        let t_q = opt_f64(inputs, "target_Q_W")?;
        let t_tho = opt_f64(inputs, "target_T_h_out_K")?;
        let t_tco = opt_f64(inputs, "target_T_c_out_K")?;
        let t_eps = opt_f64(inputs, "target_effectiveness")?;

        let mut candidates: Vec<(&str, f64)> = Vec::new();
        if let Some(q) = t_q {
            if q <= 0.0 || q >= q_max {
                return Err(SolverError::new(
                    format!("target_Q_W ({q} W) must satisfy 0 < Q < Q_max = {q_max:.3} W"),
                    "Target heat duty exceeds the thermodynamic maximum for the given inlet temperatures and C_min.",
                ));
            }
            candidates.push(("target_Q_W", q / q_max));
        }
        if let Some(tho) = t_tho {
            let ch = hot.c_w_per_k.ok_or_else(|| {
                SolverError::new(
                    "cannot specify target_T_h_out_K when hot_isothermal=true",
                    "Specify target_Q_W, target_T_c_out_K, or target_effectiveness instead.",
                )
            })?;
            if tho < t_c_in || tho >= t_h_in {
                return Err(SolverError::new(
                    format!(
                        "target_T_h_out_K ({tho} K) must satisfy cold_T_in_K ({t_c_in} K) <= T_h_out < hot_T_in_K ({t_h_in} K)"
                    ),
                    "Check target hot outlet temperature against the inlet bounds.",
                ));
            }
            let q = ch * (t_h_in - tho);
            if q >= q_max {
                return Err(SolverError::new(
                    format!(
                        "target_T_h_out_K ({tho} K) implies Q = {q:.3} W >= Q_max = {q_max:.3} W"
                    ),
                    "Raise target_T_h_out_K because cold stream temperature pinch limits achievable cooling.",
                ));
            }
            candidates.push(("target_T_h_out_K", q / q_max));
        }
        if let Some(tco) = t_tco {
            let cc = cold.c_w_per_k.ok_or_else(|| {
                SolverError::new(
                    "cannot specify target_T_c_out_K when cold_isothermal=true",
                    "Specify target_Q_W, target_T_h_out_K, or target_effectiveness instead.",
                )
            })?;
            if tco <= t_c_in || tco > t_h_in {
                return Err(SolverError::new(
                    format!(
                        "target_T_c_out_K ({tco} K) must satisfy cold_T_in_K ({t_c_in} K) < T_c_out <= hot_T_in_K ({t_h_in} K)"
                    ),
                    "Check target cold outlet temperature against the inlet bounds.",
                ));
            }
            let q = cc * (tco - t_c_in);
            if q >= q_max {
                return Err(SolverError::new(
                    format!(
                        "target_T_c_out_K ({tco} K) implies Q = {q:.3} W >= Q_max = {q_max:.3} W"
                    ),
                    "Lower target_T_c_out_K because hot stream temperature pinch limits achievable heating.",
                ));
            }
            candidates.push(("target_T_c_out_K", q / q_max));
        }
        if let Some(e) = t_eps {
            candidates.push(("target_effectiveness", e));
        }

        if candidates.is_empty() {
            return Err(SolverError::new(
                "sizing mode requires one target: target_Q_W, target_T_h_out_K, target_T_c_out_K, or target_effectiveness",
                "Supply a sizing target duty, outlet temperature, or effectiveness.",
            ));
        }

        let (ref_name, eps_target) = candidates[0];
        for &(name, val) in &candidates[1..] {
            if (val - eps_target).abs() / eps_target.max(1e-12) > 1e-3 {
                return Err(SolverError::new(
                    format!(
                        "inconsistent sizing targets: '{ref_name}' implies eps = {eps_target:.6}, while '{name}' implies eps = {val:.6}"
                    ),
                    "Provide a single sizing target or consistent energy-balanced outlet/duty values.",
                ));
            }
        }

        let ntu = ntu_from_effectiveness(arr, eps_target, cr)
            .map_err(|msg| SolverError::new(msg, "Use counterflow, more shell passes, or a less stringent target."))?;
        let ua = ntu * c_min;
        let q_w = eps_target * q_max;
        let area_opt = u_opt.map(|u| ua / u);
        let req_len = match (area_opt, ref_perimeter_per_m) {
            (Some(a), Some(p)) if p > 0.0 => Some(a / p),
            _ => None,
        };
        (ntu, eps_target, q_w, area_opt, ua, req_len)
    };

    let t_h_out = match hot.c_w_per_k {
        Some(ch) => t_h_in - q_w / ch,
        None => t_h_in,
    };
    let t_c_out = match cold.c_w_per_k {
        Some(cc) => t_c_in + q_w / cc,
        None => t_c_in,
    };

    let (dt1, dt2) = match arr {
        Arrangement::ParallelFlow => (t_h_in - t_c_in, t_h_out - t_c_out),
        _ => (t_h_in - t_c_out, t_h_out - t_c_in),
    };
    let lmtd_k = lmtd(dt1, dt2).map_err(|msg| {
        SolverError::new(
            msg,
            "Temperature cross prevents physical LMTD; inspect terminal temperatures.",
        )
    })?;
    let f_val = f_factor(arr, ntu, eps, cr).map_err(|msg| SolverError::new(msg, "Check arrangement limits."))?;

    if cr > 1e-12
        && !matches!(arr, Arrangement::Counterflow | Arrangement::ParallelFlow)
        && f_val < 0.75
    {
        warnings.push(format!(
            "TEMA/design warning: LMTD correction factor F = {f_val:.4} < 0.75 (dimensionless); temperature cross severely degrades effective driving temperature — consider additional shell passes or counterflow"
        ));
    }

    let dt_mean = f_val * lmtd_k;
    let lmtd_residual_rel = if q_w > 0.0 {
        (q_w - ua_out * dt_mean).abs() / q_w
    } else {
        0.0
    };

    // Bowman-Mueller-Nagle P and R referenced to tube/shell streams (when finite).
    let (p_ratio, r_ratio) = match tube_side {
        TubeSide::Cold => {
            let p = (t_c_out - t_c_in) / (t_h_in - t_c_in);
            let r = if (t_c_out - t_c_in).abs() > 1e-12 {
                (t_h_in - t_h_out) / (t_c_out - t_c_in)
            } else {
                0.0
            };
            (p, r)
        }
        TubeSide::Hot => {
            let p = (t_h_in - t_h_out) / (t_h_in - t_c_in);
            let r = if (t_h_in - t_h_out).abs() > 1e-12 {
                (t_c_out - t_c_in) / (t_h_in - t_h_out)
            } else {
                0.0
            };
            (p, r)
        }
    };

    let ds_h = match hot.c_w_per_k {
        Some(ch) => ch * (t_h_out / t_h_in).ln(),
        None => -q_w / t_h_in,
    };
    let ds_c = match cold.c_w_per_k {
        Some(cc) => cc * (t_c_out / t_c_in).ln(),
        None => q_w / t_c_in,
    };
    let s_gen = ds_h + ds_c;

    let mut out = Map::new();
    out.insert("mode".into(), json!(mode));
    out.insert("arrangement".into(), json!(arr.as_str()));
    out.insert("shell_passes".into(), json!(match arr {
        Arrangement::ShellAndTubeNTo2n { shells } => shells,
        _ => 1,
    }));
    out.insert("Q_W".into(), json!(q_w));
    out.insert("Q_max_W".into(), json!(q_max));
    out.insert("effectiveness".into(), json!(eps));
    out.insert("effectiveness_max".into(), json!(eps_max));
    out.insert("NTU".into(), json!(ntu));
    out.insert("C_r".into(), json!(cr));
    out.insert("C_h_W_per_K".into(), match hot.c_w_per_k { Some(v) => json!(v), None => Value::Null });
    out.insert("C_c_W_per_K".into(), match cold.c_w_per_k { Some(v) => json!(v), None => Value::Null });
    out.insert("C_min_W_per_K".into(), json!(c_min));
    out.insert("C_max_W_per_K".into(), match c_max_opt { Some(v) => json!(v), None => Value::Null });
    out.insert("C_min_side".into(), json!(c_min_side));
    out.insert("T_h_in_K".into(), json!(t_h_in));
    out.insert("T_h_out_K".into(), json!(t_h_out));
    out.insert("T_c_in_K".into(), json!(t_c_in));
    out.insert("T_c_out_K".into(), json!(t_c_out));
    out.insert("delta_T_1_K".into(), json!(dt1));
    out.insert("delta_T_2_K".into(), json!(dt2));
    out.insert("LMTD_K".into(), json!(lmtd_k));
    out.insert("F_factor".into(), json!(f_val));
    out.insert("delta_T_mean_K".into(), json!(dt_mean));
    out.insert("P_ratio".into(), json!(p_ratio));
    out.insert("R_ratio".into(), json!(r_ratio));
    out.insert("U_W_per_m2_K".into(), match u_opt { Some(v) => json!(v), None => Value::Null });
    out.insert("U_clean_W_per_m2_K".into(), match u_clean_opt { Some(v) => json!(v), None => Value::Null });
    out.insert("area_m2".into(), match area_out { Some(v) => json!(v), None => Value::Null });
    out.insert("UA_W_per_K".into(), json!(ua_out));
    out.insert("required_length_m".into(), match required_len_out { Some(v) => json!(v), None => Value::Null });
    out.insert("LMTD_residual_rel".into(), json!(lmtd_residual_rel));
    out.insert("S_gen_W_per_K".into(), json!(s_gen));

    insert_side_outputs(&mut out, "hot", &hot, h_h);
    insert_side_outputs(&mut out, "cold", &cold, h_c);

    let within_limits = warnings.is_empty();
    out.insert("warnings".into(), json!(warnings));
    out.insert("within_correlation_limits".into(), json!(within_limits));
    out.insert("all_ok".into(), json!(true));
    Ok(out)
}
