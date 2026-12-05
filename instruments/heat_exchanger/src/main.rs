//! Invntr instrument: Heat exchanger rating and sizing (epsilon-NTU, LMTD/F-factor,
//! internal forced convection with Gnielinski/Dittus-Boelter/laminar/Bhatti-Shah,
//! Darcy-Weisbach friction via Filonenko/Colebrook-White/Haaland, and range warnings).

mod convection;
mod hx;
mod solver;

use serde_json::{json, Map, Value};
use std::fs;
use std::process;

fn fail(msg: &str, hint: Option<&str>) -> ! {
    let mut obj = Map::new();
    obj.insert("error".into(), json!(msg));
    if let Some(h) = hint {
        obj.insert("hint".into(), json!(h));
    }
    let _ = fs::write("result.json", serde_json::to_string_pretty(&Value::Object(obj)).unwrap());
    process::exit(0);
}

fn main() {
    let raw = match fs::read_to_string("request.json") {
        Ok(s) => s,
        Err(e) => fail(&format!("cannot read request.json: {e}"), None),
    };
    let req: Value = match serde_json::from_str(&raw) {
        Ok(v) => v,
        Err(e) => fail(&format!("invalid request.json: {e}"), None),
    };
    let Some(inputs) = req["inputs"].as_object() else {
        fail("request.json missing inputs object", None);
    };

    match solver::dispatch(inputs) {
        Ok(values) => {
            let out = json!({ "values": values });
            if let Err(e) = fs::write("result.json", serde_json::to_string_pretty(&out).unwrap()) {
                eprintln!("cannot write result.json: {e}");
                process::exit(1);
            }
        }
        Err(err) => fail(&err.error, err.hint.as_deref()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use convection::*;
    use hx::*;
    use solver::dispatch;

    fn assert_rel(name: &str, got: f64, want: f64, rel_tol: f64) {
        let diff = (got - want).abs();
        let bound = rel_tol * want.abs().max(1e-30);
        assert!(
            diff <= bound,
            "{name}: got {got:.12e}, expected {want:.12e}, rel diff {:.3e} > {rel_tol:.1e}",
            diff / want.abs().max(1e-30)
        );
    }

    fn call(inputs: Value) -> Map<String, Value> {
        let obj = inputs.as_object().unwrap();
        dispatch(obj).unwrap_or_else(|e| panic!("unexpected refusal: {} ({:?})", e.error, e.hint))
    }

    fn bessel_i(nu: u32, z: f64) -> f64 {
        let mut term = (0.5 * z).powi(nu as i32);
        for k in 1..=nu {
            term /= k as f64;
        }
        let mut sum = term;
        let mut k = 0u32;
        while term.abs() > 1e-17 * sum.abs() {
            k += 1;
            term *= (0.25 * z * z) / ((k as f64) * ((k + nu) as f64));
            sum += term;
        }
        sum
    }

    #[test]
    fn mason_series_matches_exact_bessel_identity() {
        for ntu in [0.5, 1.0, 2.0, 3.0, 5.0, 10.0, 25.0] {
            let eps_m = effectiveness(Arrangement::CrossflowBothUnmixed, ntu, 1.0);
            let eps_b = 1.0 - (-2.0 * ntu).exp() * (bessel_i(0, 2.0 * ntu) + bessel_i(1, 2.0 * ntu));
            assert_rel(&format!("Mason vs Bessel at NTU={ntu}"), eps_m, eps_b, 1e-13);
        }
        // Check against Abramowitz & Stegun Table 9.8 at 2*NTU = 2 and 4:
        // e^-2 I0(2) = 0.3085083226, e^-2 I1(2) = 0.2152692892 -> 0.4762223882
        let e1 = effectiveness(Arrangement::CrossflowBothUnmixed, 1.0, 1.0);
        assert_rel("A&S Table 9.8 x=2", e1, 1.0 - 0.3085083226 - 0.2152692892, 1e-9);
        let e2 = effectiveness(Arrangement::CrossflowBothUnmixed, 2.0, 1.0);
        assert_rel("A&S Table 9.8 x=4", e2, 0.6142472393, 1e-9);
    }

    #[test]
    fn physical_ordering_and_limiting_laws() {
        let cr = 0.5;
        let ntu = 2.0;
        let cf = effectiveness(Arrangement::Counterflow, ntu, cr);
        let unm = effectiveness(Arrangement::CrossflowBothUnmixed, ntu, cr);
        let cmx = effectiveness(Arrangement::CrossflowCmaxMixed, ntu, cr);
        let cmn = effectiveness(Arrangement::CrossflowCminMixed, ntu, cr);
        let bmx = effectiveness(Arrangement::CrossflowBothMixed, ntu, cr);
        let s24 = effectiveness(Arrangement::ShellAndTubeNTo2n { shells: 2 }, ntu, cr);
        let s12 = effectiveness(Arrangement::ShellAndTube1To2n, ntu, cr);
        let pf = effectiveness(Arrangement::ParallelFlow, ntu, cr);

        assert!(cf > unm && unm > cmn && cmn > cmx && cmx > bmx && bmx > pf);
        assert!(cf > s24 && s24 > s12 && s12 > pf);

        // Cr = 0 collapse across all configurations
        for arr in [
            Arrangement::Counterflow,
            Arrangement::ParallelFlow,
            Arrangement::ShellAndTube1To2n,
            Arrangement::ShellAndTubeNTo2n { shells: 3 },
            Arrangement::CrossflowBothUnmixed,
            Arrangement::CrossflowCmaxMixed,
            Arrangement::CrossflowCminMixed,
            Arrangement::CrossflowBothMixed,
        ] {
            assert_rel("Cr=0 limit", effectiveness(arr, 1.5, 0.0), 1.0 - (-1.5_f64).exp(), 1e-12);
        }
    }

    #[test]
    fn bowman_mueller_nagle_and_lmtd_singularities() {
        // Check 1-2 shell-and-tube direct Bowman-Mueller-Nagle (1940) Eq. against ntu_cf / ntu,
        // including R = 1.0 singular limit and Shamsundar R > 1 reciprocity.
        for cr in [0.2, 0.5, 1.0] {
            for ntu in [0.4, 1.0, 2.5] {
                let eps = effectiveness(Arrangement::ShellAndTube1To2n, ntu, cr);
                let f_ntu = f_factor(Arrangement::ShellAndTube1To2n, ntu, eps, cr).unwrap();
                let s = (1.0 + cr * cr).sqrt();
                let p = eps;
                let r = cr;
                let num = if (r - 1.0).abs() < 1e-9 {
                    s * (p / (1.0 - p))
                } else {
                    (s / (r - 1.0)) * ((1.0 - p) / (1.0 - p * r)).ln()
                };
                let den = ((2.0 - p * (r + 1.0 - s)) / (2.0 - p * (r + 1.0 + s))).ln();
                let f_bmn = num / den;
                assert_rel(&format!("BMN F vs NTU ratio cr={cr} ntu={ntu}"), f_ntu, f_bmn, 1e-11);
            }
        }
        assert_rel("LMTD exact equality", lmtd(35.0, 35.0).unwrap(), 35.0, 1e-14);
        assert_rel("LMTD near equality", lmtd(35.0 + 1e-6, 35.0 - 1e-6).unwrap(), 35.0, 1e-12);
    }

    #[test]
    fn sizing_rating_roundtrip_all_arrangements() {
        let crs = [0.0, 0.25, 0.5, 0.9999999, 1.0];
        let ntus = [0.2, 0.8, 1.5, 2.5];
        let arrs = [
            Arrangement::Counterflow,
            Arrangement::ParallelFlow,
            Arrangement::ShellAndTube1To2n,
            Arrangement::ShellAndTubeNTo2n { shells: 2 },
            Arrangement::ShellAndTubeNTo2n { shells: 4 },
            Arrangement::CrossflowBothUnmixed,
            Arrangement::CrossflowCmaxMixed,
            Arrangement::CrossflowCminMixed,
            Arrangement::CrossflowBothMixed,
        ];
        for arr in arrs {
            for &cr in &crs {
                for &ntu in &ntus {
                    if matches!(arr, Arrangement::CrossflowBothMixed) && cr > 0.0 && ntu >= crossflow_both_mixed_peak(cr).0 {
                        continue;
                    }
                    let eps = effectiveness(arr, ntu, cr);
                    let ntu_back = ntu_from_effectiveness(arr, eps, cr).unwrap();
                    assert_rel(&format!("roundtrip {:?} cr={cr} ntu={ntu}", arr), ntu_back, ntu, 1e-8);
                }
            }
        }
    }

    #[test]
    fn colebrook_moody_and_shah_london_tables() {
        // Moody / Colebrook benchmarks at Re = 1e5 and 1e6
        assert_rel("CW smooth 1e5", colebrook_white_friction(1e5, 0.0), 0.017990, 1e-4);
        assert_rel("CW smooth 1e6", colebrook_white_friction(1e6, 0.0), 0.011645, 1e-4);
        assert_rel("CW 0.001 1e5", colebrook_white_friction(1e5, 0.001), 0.022175, 1e-4);
        assert_rel("CW 0.001 1e6", colebrook_white_friction(1e6, 0.001), 0.019943, 1e-4);
        assert_rel("CW 0.01 1e6", colebrook_white_friction(1e6, 0.01), 0.037965, 1e-4);

        // Shah & London (1978) Table 100 / Incropera Table 8.2 annular Nu_ii & Nu_oo
        assert_rel("annulus Nu_ii r*=0.05", annulus_laminar_nu(0.05, AnnulusWall::Inner), 17.46, 1e-4);
        assert_rel("annulus Nu_ii r*=0.50", annulus_laminar_nu(0.50, AnnulusWall::Inner), 5.74, 1e-4);
        assert_rel("annulus Nu_ii r*=1.00", annulus_laminar_nu(1.00, AnnulusWall::Inner), 4.86, 1e-4);
        assert_rel("annulus Nu_oo r*=0.25", annulus_laminar_nu(0.25, AnnulusWall::Outer), 4.23, 1e-4);
        assert_rel("annulus fRe r*->1", annulus_laminar_f_re(0.9999), 96.0, 1e-5);
        assert_rel("annulus fRe r*=0.5", annulus_laminar_f_re(0.5), 64.0 * 0.25 / (1.25 - 0.75 / 2.0_f64.ln()), 1e-12);

        // Lienhard Table 7.4 rectangular Nu & fRe
        assert_rel("rect NuT sq", rectangular_laminar_nu(1.0, WallBc::ConstT), 2.976, 2e-3);
        assert_rel("rect NuQ 4:1", rectangular_laminar_nu(0.25, WallBc::ConstQ), 5.331, 2e-3);
        assert_rel("rect fRe sq", rectangular_laminar_f_re(1.0), 56.91, 2e-3);
    }

    #[test]
    fn lienhard_and_incropera_worked_examples() {
        // Lienhard Ex 3.5 parallel flow rating
        let r35 = call(json!({
            "mode": "rating",
            "arrangement": "parallel_flow",
            "hot_T_in_K": 423.15,
            "cold_T_in_K": 313.15,
            "hot_C_W_per_K": 10000.0,
            "cold_C_W_per_K": 20000.0,
            "U_W_per_m2_K": 500.0,
            "area_m2": 30.0
        }));
        assert_rel("Ex3.5 eps", r35["effectiveness"].as_f64().unwrap(), 0.596401, 1e-5);
        assert_rel("Ex3.5 LMTD res", r35["LMTD_residual_rel"].as_f64().unwrap() + 1.0, 1.0, 1e-12);

        // Lienhard Ex 3.4 (2-4 shell-and-tube oil cooler)
        let r34 = call(json!({
            "mode": "sizing",
            "arrangement": "shell_and_tube_n_2n",
            "shell_passes": 2,
            "hot_T_in_K": 454.15,
            "hot_m_dot_kg_per_s": 5.795,
            "hot_cp_J_per_kg_K": 2282.0,
            "cold_T_in_K": 305.15,
            "cold_C_W_per_K": 5.795 * 2282.0 * (454.15 - 311.15) / (322.15 - 305.15),
            "U_W_per_m2_K": 416.0,
            "target_T_h_out_K": 311.15,
            "tube_side": "cold"
        }));
        assert_rel("Ex3.4 LMTD", r34["LMTD_K"].as_f64().unwrap(), 40.7629, 1e-4);
        assert_rel("Ex3.4 F", r34["F_factor"].as_f64().unwrap(), 0.926589, 1e-4);
        assert_rel("Ex3.4 A", r34["area_m2"].as_f64().unwrap(), 120.3535, 1e-4);

        // Lienhard Ex 7.7 square duct + single-stream exchanger
        let r77 = call(json!({
            "mode": "rating",
            "arrangement": "counterflow",
            "hot_T_in_K": 310.15,
            "hot_isothermal": true,
            "hot_h_W_per_m2_K": 5.0,
            "cold_T_in_K": 290.15,
            "cold_geometry": "rectangular",
            "cold_width_m": 0.3,
            "cold_height_m": 0.3,
            "cold_length_m": 15.0,
            "cold_m_dot_kg_per_s": 1.217 * 1.0 * 0.09,
            "cold_rho_kg_m3": 1.217,
            "cold_mu_Pa_s": 1.217 * 1.578e-5,
            "cold_k_W_per_m_K": 0.02623,
            "cold_cp_J_per_kg_K": 1007.0
        }));
        assert_rel("Ex7.7 Re", r77["cold_Re"].as_f64().unwrap(), 19011.4, 1e-3);
        assert_rel("Ex7.7 f", r77["cold_f_darcy"].as_f64().unwrap(), 0.02646, 1e-3);

        // Incropera Ex 11.1 counterflow oil-water concentric tube
        let r111 = call(json!({
            "mode": "sizing",
            "arrangement": "counterflow",
            "hot_T_in_K": 373.15,
            "hot_m_dot_kg_per_s": 0.1,
            "hot_cp_J_per_kg_K": 2131.0,
            "hot_geometry": "annulus",
            "hot_annulus_d_inner_m": 0.025,
            "hot_annulus_d_outer_m": 0.045,
            "hot_annulus_heated_wall": "inner",
            "hot_mu_Pa_s": 3.25e-2,
            "hot_k_W_per_m_K": 0.138,
            "cold_T_in_K": 303.15,
            "cold_m_dot_kg_per_s": 0.2,
            "cold_cp_J_per_kg_K": 4178.0,
            "cold_geometry": "circular",
            "cold_diameter_m": 0.025,
            "cold_mu_Pa_s": 725e-6,
            "cold_k_W_per_m_K": 0.625,
            "cold_correlation": "dittus_boelter",
            "area_basis": "tube_inner",
            "target_T_h_out_K": 333.15
        }));
        assert_rel("Ex11.1 Q", r111["Q_W"].as_f64().unwrap(), 8524.0, 1e-6);
        assert_rel("Ex11.1 L", r111["required_length_m"].as_f64().unwrap(), 66.45, 5e-3);

        // Lienhard Ex 7.4 rough pipe (Colebrook + Bhatti-Shah)
        let r74 = call(json!({
            "mode": "rating",
            "arrangement": "counterflow",
            "hot_T_in_K": 363.15,
            "hot_isothermal": true,
            "hot_h_W_per_m2_K": 1e7,
            "cold_T_in_K": 323.15,
            "cold_geometry": "circular",
            "cold_diameter_m": 0.12,
            "cold_length_m": 10.0,
            "cold_m_dot_kg_per_s": 21.5,
            "cold_rho_kg_m3": 988.0,
            "cold_mu_Pa_s": 988.0 * 5.60e-7,
            "cold_k_W_per_m_K": 0.642,
            "cold_cp_J_per_kg_K": 3.61 * 0.642 / (988.0 * 5.60e-7),
            "cold_roughness_m": 360e-6,
            "cold_correlation": "bhatti_shah",
            "friction_model": "colebrook"
        }));
        assert_rel("Ex7.4 f", r74["cold_f_darcy"].as_f64().unwrap(), 0.02650, 1e-3);
        assert_rel("Ex7.4 Nu", r74["cold_Nu"].as_f64().unwrap(), 2958.0, 1e-3);
        assert_rel("Ex7.4 h", r74["cold_h_W_per_m2_K"].as_f64().unwrap(), 15825.0, 2e-3);

        // Lienhard Ex 7.3 smooth pipe Gnielinski + Filonenko + Petukhov (both Nu and f_dp)
        let r73 = call(json!({
            "mode": "rating",
            "arrangement": "counterflow",
            "hot_T_in_K": 363.15,
            "hot_isothermal": true,
            "hot_h_W_per_m2_K": 1e7,
            "cold_T_in_K": 323.15,
            "cold_geometry": "circular",
            "cold_diameter_m": 0.12,
            "cold_length_m": 10.0,
            "cold_m_dot_kg_per_s": 21.5,
            "cold_rho_kg_m3": 988.0,
            "cold_mu_Pa_s": 5.54e-4,
            "cold_mu_wall_Pa_s": 3.16e-4,
            "cold_k_W_per_m_K": 0.642,
            "cold_cp_J_per_kg_K": 4182.0,
            "cold_correlation": "gnielinski",
            "friction_model": "filonenko"
        }));
        assert_rel("Ex7.3 V", r73["cold_velocity_m_per_s"].as_f64().unwrap(), 1.924, 1e-3);
        assert_rel("Ex7.3 Nu", r73["cold_Nu"].as_f64().unwrap(), 1570.0, 2e-3);
        assert_rel("Ex7.3 h", r73["cold_h_W_per_m2_K"].as_f64().unwrap(), 8400.0, 2e-3);
        assert_rel("Ex7.3 f_dp", r73["cold_f_darcy"].as_f64().unwrap(), 0.0119, 3e-3);

        // Lienhard Ex 2.10 composite planar wall resistance
        let r210 = call(json!({
            "mode": "rating",
            "arrangement": "counterflow",
            "hot_T_in_K": 400.0,
            "hot_isothermal": true,
            "hot_h_W_per_m2_K": 200.0,
            "cold_T_in_K": 373.15,
            "cold_C_W_per_K": 1000.0,
            "cold_h_W_per_m2_K": 5000.0,
            "area_basis": "planar",
            "wall_thickness_m": 0.001,
            "wall_k_W_per_m_K": 160.0,
            "area_m2": 1.0
        }));
        assert_rel("Ex2.10 U", r210["U_W_per_m2_K"].as_f64().unwrap(), 192.0768, 1e-5);

        // Lienhard Ex 7.6 laminar circular Graetz entry length (Gz = 11.8 -> Nu = 4.27)
        let r76 = call(json!({
            "mode": "rating",
            "arrangement": "counterflow",
            "hot_T_in_K": 333.15,
            "hot_isothermal": true,
            "hot_h_W_per_m2_K": 1e7,
            "cold_T_in_K": 293.15,
            "cold_geometry": "circular",
            "cold_diameter_m": 0.01,
            "cold_length_m": 0.25,
            "cold_m_dot_kg_per_s": 1.13 * 0.7 * std::f64::consts::FRAC_PI_4 * 0.01 * 0.01,
            "cold_rho_kg_m3": 1.13,
            "cold_mu_Pa_s": 1.13 * 1.69e-5,
            "cold_k_W_per_m_K": 0.0270,
            "cold_cp_J_per_kg_K": 1007.0,
            "cold_correlation": "laminar",
            "cold_boundary_condition": "const_T",
            "cold_entry_correction": true
        }));
        assert_rel("Ex7.6 Nu", r76["cold_Nu"].as_f64().unwrap(), 4.266, 2e-2);
    }

    #[test]
    fn cylindrical_wall_basis_reciprocity_and_both_mixed_turning_point() {
        // Thick-walled pipe: UA referenced to tube_inner MUST equal UA referenced to tube_outer!
        let inner = call(json!({
            "mode": "rating",
            "arrangement": "counterflow",
            "hot_T_in_K": 380.0,
            "hot_C_W_per_K": 2500.0,
            "hot_h_W_per_m2_K": 120.0,
            "hot_fouling_m2_K_per_W": 0.0002,
            "cold_T_in_K": 300.0,
            "cold_C_W_per_K": 1800.0,
            "cold_h_W_per_m2_K": 1800.0,
            "cold_fouling_m2_K_per_W": 0.0001,
            "tube_side": "cold",
            "area_basis": "tube_inner",
            "wall_d_inner_m": 0.020,
            "wall_d_outer_m": 0.026,
            "wall_k_W_per_m_K": 15.0,
            "area_m2": std::f64::consts::PI * 0.020 * 10.0
        }));
        let outer = call(json!({
            "mode": "rating",
            "arrangement": "counterflow",
            "hot_T_in_K": 380.0,
            "hot_C_W_per_K": 2500.0,
            "hot_h_W_per_m2_K": 120.0,
            "hot_fouling_m2_K_per_W": 0.0002,
            "cold_T_in_K": 300.0,
            "cold_C_W_per_K": 1800.0,
            "cold_h_W_per_m2_K": 1800.0,
            "cold_fouling_m2_K_per_W": 0.0001,
            "tube_side": "cold",
            "area_basis": "tube_outer",
            "wall_d_inner_m": 0.020,
            "wall_d_outer_m": 0.026,
            "wall_k_W_per_m_K": 15.0,
            "area_m2": std::f64::consts::PI * 0.026 * 10.0
        }));
        assert_rel("UiAi == UoAo", inner["UA_W_per_K"].as_f64().unwrap(), outer["UA_W_per_K"].as_f64().unwrap(), 1e-12);
        assert_rel("Q matches", inner["Q_W"].as_f64().unwrap(), outer["Q_W"].as_f64().unwrap(), 1e-12);

        // crossflow_both_mixed turning point check: refusal above peak and warning when rating past peak
        let (n_peak, e_peak) = crossflow_both_mixed_peak(1.0);
        assert_rel("both_mixed Cr=1 NTU_peak", n_peak, 2.98, 2e-2);
        assert_rel("both_mixed Cr=1 eps_peak", e_peak, 0.5645, 1e-3);
        let past = call(json!({
            "mode": "rating",
            "arrangement": "crossflow_both_mixed",
            "hot_T_in_K": 400.0,
            "cold_T_in_K": 300.0,
            "hot_C_W_per_K": 1000.0,
            "cold_C_W_per_K": 1000.0,
            "UA_W_per_K": 5000.0
        }));
        assert!(past["warnings"].as_array().unwrap().iter().any(|x| x.as_str().unwrap().contains("NTU_peak")));
        assert!(dispatch(json!({
            "mode": "sizing",
            "arrangement": "crossflow_both_mixed",
            "hot_T_in_K": 400.0,
            "cold_T_in_K": 300.0,
            "hot_C_W_per_K": 1000.0,
            "cold_C_W_per_K": 1000.0,
            "UA_W_per_K": 1000.0,
            "target_effectiveness": 0.60
        }).as_object().unwrap()).is_err());
    }

    #[test]
    fn refusals_and_warnings() {
        // 1. Lienhard Ex 3.4 target impossible in 1-shell-pass exchanger
        let e1 = dispatch(
            json!({
                "mode": "sizing",
                "arrangement": "shell_and_tube_1_2n",
                "hot_T_in_K": 454.15,
                "hot_m_dot_kg_per_s": 5.795,
                "hot_cp_J_per_kg_K": 2282.0,
                "cold_T_in_K": 305.15,
                "cold_C_W_per_K": 5.795 * 2282.0 * 143.0 / 17.0,
                "U_W_per_m2_K": 416.0,
                "target_T_h_out_K": 311.15
            })
            .as_object()
            .unwrap(),
        )
        .unwrap_err();
        assert!(e1.error.contains("eps_max"));

        // 2. Gnielinski refused at Re <= 1000
        let e2 = dispatch(
            json!({
                "mode": "rating",
                "arrangement": "counterflow",
                "hot_T_in_K": 400.0,
                "hot_isothermal": true,
                "hot_h_W_per_m2_K": 5000.0,
                "cold_T_in_K": 300.0,
                "cold_geometry": "circular",
                "cold_diameter_m": 0.02,
                "cold_length_m": 1.0,
                "cold_m_dot_kg_per_s": 0.005,
                "cold_mu_Pa_s": 1e-3,
                "cold_k_W_per_m_K": 0.6,
                "cold_cp_J_per_kg_K": 4180.0,
                "cold_correlation": "gnielinski"
            })
            .as_object()
            .unwrap(),
        )
        .unwrap_err();
        assert!(e2.error.contains("1000"));

        // 3. Second law inlet refusal & both isothermal refusal
        assert!(dispatch(json!({
            "hot_T_in_K": 300.0, "cold_T_in_K": 310.0,
            "hot_C_W_per_K": 1000.0, "cold_C_W_per_K": 1000.0, "UA_W_per_K": 500.0
        }).as_object().unwrap()).is_err());

        assert!(dispatch(json!({
            "hot_T_in_K": 400.0, "cold_T_in_K": 300.0,
            "hot_isothermal": true, "cold_isothermal": true, "UA_W_per_K": 500.0
        }).as_object().unwrap()).is_err());

        // 4. Dittus-Boelter warning when Re < 10000 and Pr > 160; TEMA F < 0.75 warning
        let w = call(json!({
            "mode": "rating",
            "arrangement": "shell_and_tube_1_2n",
            "hot_T_in_K": 400.0,
            "hot_C_W_per_K": 2000.0,
            "hot_h_W_per_m2_K": 1000.0,
            "cold_T_in_K": 300.0,
            "cold_geometry": "circular",
            "cold_diameter_m": 0.025,
            "cold_length_m": 0.1,
            "cold_m_dot_kg_per_s": 0.2,
            "cold_mu_Pa_s": 2e-3,
            "cold_k_W_per_m_K": 0.04,
            "cold_cp_J_per_kg_K": 4000.0,
            "cold_correlation": "dittus_boelter",
            "area_m2": 20.0
        }));
        let warns = w["warnings"].as_array().unwrap();
        assert!(warns.iter().any(|x| x.as_str().unwrap().contains("10000")));
        assert!(warns.iter().any(|x| x.as_str().unwrap().contains("160")));
        assert!(warns.iter().any(|x| x.as_str().unwrap().contains("L/D_h")));
        assert!(warns.iter().any(|x| x.as_str().unwrap().contains("0.75")));
        assert_eq!(w["within_correlation_limits"], json!(false));
    }
}
