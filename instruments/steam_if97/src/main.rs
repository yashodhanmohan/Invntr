//! Invntr instrument: water and steam thermodynamic properties by IAPWS-IF97 (all five regions).

mod constants;
mod regions;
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
    use constants::*;
    use regions::*;
    use solver::{dispatch, region3_rho_from_pt, R3Branch};

    fn assert_rel(name: &str, got: f64, want: f64, rel_tol: f64) {
        let diff = (got - want).abs();
        let bound = rel_tol * want.abs().max(1e-30);
        assert!(
            diff <= bound,
            "{name}: got {got:.12e}, expected {want:.12e}, rel diff {:.3e} > {rel_tol:.1e}",
            diff / want.abs().max(1e-30)
        );
    }

    fn call(inputs: Value) -> Value {
        let obj = inputs.as_object().unwrap();
        dispatch(obj).unwrap_or_else(|e| panic!("unexpected refusal: {} ({:?})", e.error, e.hint))
    }

    #[test]
    fn table1_b23_boundary_point() {
        let p = b23_p_from_t(623.15);
        assert_rel("B23 p(623.15)", p, 0.165291643e2, 1e-8);
        let t = b23_t_from_p(0.165291643e2);
        assert_rel("B23 T(16.5291643)", t, 623.15, 1e-8);
    }

    #[test]
    fn table5_region1_all_three_states() {
        let cases = [
            (
                300.0,
                3.0,
                0.100215168e-2,
                0.115331273e3,
                0.112324818e3,
                0.392294792,
                0.417301218e1,
                0.150773921e4,
            ),
            (
                300.0,
                80.0,
                0.971180894e-3,
                0.184142828e3,
                0.106448356e3,
                0.368563852,
                0.401008987e1,
                0.163469054e4,
            ),
            (
                500.0,
                3.0,
                0.120241800e-2,
                0.975542239e3,
                0.971934985e3,
                0.258041912e1,
                0.465580682e1,
                0.124071337e4,
            ),
        ];
        for (t, p, v, h, u, s, cp, w) in cases {
            let st = region1(p, t);
            assert_rel("R1 v", st.v_m3_per_kg, v, 1e-8);
            assert_rel("R1 h", st.h_kj_per_kg, h, 1e-8);
            assert_rel("R1 u", st.u_kj_per_kg, u, 1e-8);
            assert_rel("R1 s", st.s_kj_per_kg_k, s, 1e-8);
            assert_rel("R1 cp", st.cp_kj_per_kg_k.unwrap(), cp, 1e-8);
            assert_rel("R1 w", st.w_m_per_s.unwrap(), w, 1e-8);
        }
    }

    #[test]
    fn table15_region2_all_three_states() {
        let cases = [
            (
                300.0,
                0.0035,
                0.394913866e2,
                0.254991145e4,
                0.241169160e4,
                0.852238967e1,
                0.191300162e1,
                0.427920172e3,
            ),
            (
                700.0,
                0.0035,
                0.923015898e2,
                0.333568375e4,
                0.301262819e4,
                0.101749996e2,
                0.208141274e1,
                0.644289068e3,
            ),
            (
                700.0,
                30.0,
                0.542946619e-2,
                0.263149474e4,
                0.246861076e4,
                0.517540298e1,
                0.103505092e2,
                0.480386523e3,
            ),
        ];
        for (t, p, v, h, u, s, cp, w) in cases {
            let st = region2(p, t);
            assert_rel("R2 v", st.v_m3_per_kg, v, 1e-8);
            assert_rel("R2 h", st.h_kj_per_kg, h, 1e-8);
            assert_rel("R2 u", st.u_kj_per_kg, u, 1e-8);
            assert_rel("R2 s", st.s_kj_per_kg_k, s, 1e-8);
            assert_rel("R2 cp", st.cp_kj_per_kg_k.unwrap(), cp, 1e-8);
            assert_rel("R2 w", st.w_m_per_s.unwrap(), w, 1e-8);
        }
    }

    #[test]
    fn table18_region2_metastable_all_three_states() {
        let cases = [
            (
                450.0,
                1.0,
                0.192516540,
                0.276881115e4,
                0.257629461e4,
                0.656660377e1,
                0.276349265e1,
                0.498408101e3,
            ),
            (
                440.0,
                1.0,
                0.186212297,
                0.274015123e4,
                0.255393894e4,
                0.650218759e1,
                0.298166443e1,
                0.489363295e3,
            ),
            (
                450.0,
                1.5,
                0.121685206,
                0.272134539e4,
                0.253881758e4,
                0.629170440e1,
                0.362795578e1,
                0.481941819e3,
            ),
        ];
        for (t, p, v, h, u, s, cp, w) in cases {
            let res = call(json!({"mode": "pt", "T_K": t, "p_MPa": p, "metastable": true}));
            assert_eq!(res["region"], 2);
            assert_eq!(res["phase"], "metastable_vapor");
            assert_rel("R2m v", res["v_m3_per_kg"].as_f64().unwrap(), v, 1e-8);
            assert_rel("R2m h", res["h_kJ_per_kg"].as_f64().unwrap(), h, 1e-8);
            assert_rel("R2m u", res["u_kJ_per_kg"].as_f64().unwrap(), u, 1e-8);
            assert_rel("R2m s", res["s_kJ_per_kg_K"].as_f64().unwrap(), s, 1e-8);
            assert_rel("R2m cp", res["cp_kJ_per_kg_K"].as_f64().unwrap(), cp, 1e-8);
            assert_rel("R2m w", res["w_m_per_s"].as_f64().unwrap(), w, 1e-8);
        }
    }

    #[test]
    fn table33_region3_direct_and_pt_inversion() {
        let cases = [
            (
                650.0,
                500.0,
                0.255837018e2,
                0.186343019e4,
                0.181226279e4,
                0.405427273e1,
                0.138935717e2,
                0.502005554e3,
            ),
            (
                650.0,
                200.0,
                0.222930643e2,
                0.237512401e4,
                0.226365868e4,
                0.485438792e1,
                0.446579342e2,
                0.383444594e3,
            ),
            (
                750.0,
                500.0,
                0.783095639e2,
                0.225868845e4,
                0.210206932e4,
                0.446971906e1,
                0.634165359e1,
                0.760696041e3,
            ),
        ];
        for (t, rho, p, h, u, s, cp, w) in cases {
            // Direct (T, rho)
            let st = region3(rho, t);
            assert_rel("R3 p", st.p_mpa, p, 1e-8);
            assert_rel("R3 h", st.h_kj_per_kg, h, 1e-8);
            assert_rel("R3 u", st.u_kj_per_kg, u, 1e-8);
            assert_rel("R3 s", st.s_kj_per_kg_k, s, 1e-8);
            assert_rel("R3 cp", st.cp_kj_per_kg_k.unwrap(), cp, 1e-8);
            assert_rel("R3 w", st.w_m_per_s.unwrap(), w, 1e-8);

            // Round-trip via (p, T) dispatch
            let pt = call(json!({"mode": "pt", "T_K": t, "p_MPa": p}));
            assert_eq!(pt["region"], 3);
            assert_rel("R3 pt rho", pt["rho_kg_m3"].as_f64().unwrap(), rho, 1e-7);
            assert_rel("R3 pt h", pt["h_kJ_per_kg"].as_f64().unwrap(), h, 1e-7);
            assert_rel("R3 pt cp", pt["cp_kJ_per_kg_K"].as_f64().unwrap(), cp, 1e-6);
        }
    }

    #[test]
    fn table35_and_table36_region4_saturation() {
        let t_cases = [
            (300.0, 0.353658941e-2),
            (500.0, 0.263889776e1),
            (600.0, 0.123443146e2),
        ];
        for (t, p_want) in t_cases {
            let res = call(json!({"mode": "sat_t", "T_K": t}));
            assert_eq!(res["region"], 4);
            assert_rel("R4 ps", res["p_sat_MPa"].as_f64().unwrap(), p_want, 1e-8);
        }

        let p_cases = [
            (0.1, 0.372755919e3),
            (1.0, 0.453035632e3),
            (10.0, 0.584149488e3),
        ];
        for (p, t_want) in p_cases {
            let res = call(json!({"mode": "sat_p", "p_MPa": p}));
            assert_eq!(res["region"], 4);
            assert_rel("R4 Ts", res["T_sat_K"].as_f64().unwrap(), t_want, 1e-8);
        }
    }

    #[test]
    fn table42_region5_revised_2012_all_three_states() {
        let cases = [
            (
                1500.0,
                0.5,
                0.138455090e1,
                0.521976855e4,
                0.452749310e4,
                0.965408875e1,
                0.261609445e1,
                0.917068690e3,
            ),
            (
                1500.0,
                30.0,
                0.230761299e-1,
                0.516723514e4,
                0.447495124e4,
                0.772970133e1,
                0.272724317e1,
                0.928548002e3,
            ),
            (
                2000.0,
                30.0,
                0.311385219e-1,
                0.657122604e4,
                0.563707038e4,
                0.853640523e1,
                0.288569882e1,
                0.106736948e4,
            ),
        ];
        for (t, p, v, h, u, s, cp, w) in cases {
            let res = call(json!({"mode": "pt", "T_K": t, "p_MPa": p}));
            assert_eq!(res["region"], 5);
            assert_rel("R5 v", res["v_m3_per_kg"].as_f64().unwrap(), v, 1e-8);
            assert_rel("R5 h", res["h_kJ_per_kg"].as_f64().unwrap(), h, 1e-8);
            assert_rel("R5 u", res["u_kJ_per_kg"].as_f64().unwrap(), u, 1e-8);
            assert_rel("R5 s", res["s_kJ_per_kg_K"].as_f64().unwrap(), s, 1e-8);
            assert_rel("R5 cp", res["cp_kJ_per_kg_K"].as_f64().unwrap(), cp, 1e-8);
            assert_rel("R5 w", res["w_m_per_s"].as_f64().unwrap(), w, 1e-8);
        }
    }

    #[test]
    fn subcritical_region3_spinodal_branch_separation() {
        // Hard corner: 640 K lies inside Region 3 (623.15 < T < 647.096) where the
        // subcritical isotherm has three roots for p near p_sat.
        let t = 640.0;
        let p_sat = region4_psat(t);

        let liq_above = call(json!({"mode": "pt", "T_K": t, "p_MPa": p_sat + 0.1}));
        assert_eq!(liq_above["region"], 3);
        assert_eq!(liq_above["phase"], "compressed_liquid");
        assert!(liq_above["rho_kg_m3"].as_f64().unwrap() > RHO_CRIT);

        let vap_below = call(json!({"mode": "pt", "T_K": t, "p_MPa": p_sat - 0.1}));
        assert_eq!(vap_below["region"], 3);
        assert_eq!(vap_below["phase"], "superheated_vapor");
        assert!(vap_below["rho_kg_m3"].as_f64().unwrap() < RHO_CRIT);

        // Verify direct R3 solver avoids unstable spinodal root even very close to p_sat
        let liq_near = region3_rho_from_pt(p_sat + 1e-4, t, R3Branch::Liquid).unwrap();
        let vap_near = region3_rho_from_pt(p_sat - 1e-4, t, R3Branch::Vapor).unwrap();
        assert!(liq_near.dp_drho_mpa > 0.0 && liq_near.rho_kg_m3 > RHO_CRIT);
        assert!(vap_near.dp_drho_mpa > 0.0 && vap_near.rho_kg_m3 < RHO_CRIT);
    }

    #[test]
    fn backward_table_consistency_and_roundtrips_all_regions() {
        // Table 7 (R1 T(p, h)) and Table 9 (R1 T(p, s)): exact solver matches backward polynomial <= 25 mK
        let t7 = [(3.0, 500.0, 391.798509), (80.0, 500.0, 378.108626), (80.0, 1500.0, 611.041229)];
        for (p, h, t_bwd) in t7 {
            let r = call(json!({"mode": "ph", "p_MPa": p, "h_kJ_per_kg": h}));
            assert_eq!(r["region"], 1);
            assert!((r["T_K"].as_f64().unwrap() - t_bwd).abs() < 0.025);
        }
        let t9 = [(3.0, 0.5, 307.842258), (80.0, 0.5, 309.979785), (80.0, 3.0, 565.899909)];
        for (p, s, t_bwd) in t9 {
            let r = call(json!({"mode": "ps", "p_MPa": p, "s_kJ_per_kg_K": s}));
            assert_eq!(r["region"], 1);
            assert!((r["T_K"].as_f64().unwrap() - t_bwd).abs() < 0.025);
        }

        // Table 24 (R2 T(p, h)) and Table 29 (R2 T(p, s)): exact solver matches backward polynomial <= 25 mK
        let t24 = [
            (0.001, 3000.0, 534.433241),
            (3.0, 3000.0, 575.373370),
            (3.0, 4000.0, 1010.77577),
            (5.0, 3500.0, 801.299102),
            (5.0, 4000.0, 1015.31583),
            (25.0, 3500.0, 875.279054),
            (40.0, 2700.0, 743.056411),
            (60.0, 2700.0, 791.137067),
            (60.0, 3200.0, 882.756860),
        ];
        for (p, h, t_bwd) in t24 {
            let r = call(json!({"mode": "ph", "p_MPa": p, "h_kJ_per_kg": h}));
            assert_eq!(r["region"], 2);
            assert!((r["T_K"].as_f64().unwrap() - t_bwd).abs() < 0.025);
        }
        let t29 = [
            (0.1, 7.5, 399.517097),
            (0.1, 8.0, 514.127081),
            (2.5, 8.0, 1039.84917),
            (8.0, 6.0, 600.484040),
            (8.0, 7.5, 1064.95556),
            (90.0, 6.0, 1038.01126),
            (20.0, 5.75, 697.992849),
            (80.0, 5.25, 854.011484),
            (80.0, 5.75, 949.017998),
        ];
        for (p, s, t_bwd) in t29 {
            let r = call(json!({"mode": "ps", "p_MPa": p, "s_kJ_per_kg_K": s}));
            assert_eq!(r["region"], 2);
            assert!((r["T_K"].as_f64().unwrap() - t_bwd).abs() < 0.025);
        }

        // Exact round-trips across all 5 regions + two-phase dome via ph, ps, and t_rho
        let pt_points = [
            (3.0, 300.0, 1u64),
            (0.0035, 700.0, 2),
            (25.5837018, 650.0, 3),
            (22.2930643, 650.0, 3),
            (78.3095639, 750.0, 3),
            (30.0, 2000.0, 5),
        ];
        for (p, t, reg) in pt_points {
            let pt = call(json!({"mode": "pt", "p_MPa": p, "T_K": t}));
            assert_eq!(pt["region"], reg);
            let h = pt["h_kJ_per_kg"].as_f64().unwrap();
            let s = pt["s_kJ_per_kg_K"].as_f64().unwrap();
            let rho = pt["rho_kg_m3"].as_f64().unwrap();

            let ph = call(json!({"mode": "ph", "p_MPa": p, "h_kJ_per_kg": h}));
            assert_rel("ph round-trip T", ph["T_K"].as_f64().unwrap(), t, 1e-10);
            assert_rel("ph round-trip rho", ph["rho_kg_m3"].as_f64().unwrap(), rho, 1e-9);

            let ps = call(json!({"mode": "ps", "p_MPa": p, "s_kJ_per_kg_K": s}));
            assert_rel("ps round-trip T", ps["T_K"].as_f64().unwrap(), t, 1e-10);
            assert_rel("ps round-trip rho", ps["rho_kg_m3"].as_f64().unwrap(), rho, 1e-9);

            let tr = call(json!({"mode": "t_rho", "T_K": t, "rho_kg_m3": rho}));
            assert_rel("t_rho round-trip p", tr["p_MPa"].as_f64().unwrap(), p, 1e-9);
        }

        // Two-phase dome round-trip via sat_p -> ph / ps / t_rho
        let sat = call(json!({"mode": "sat_p", "p_MPa": 1.0, "quality": 0.4}));
        assert_eq!(sat["region"], 4);
        assert_eq!(sat["phase"], "two_phase");
        let h_mix = sat["h_kJ_per_kg"].as_f64().unwrap();
        let s_mix = sat["s_kJ_per_kg_K"].as_f64().unwrap();
        let rho_mix = sat["rho_kg_m3"].as_f64().unwrap();
        let t_sat = sat["T_sat_K"].as_f64().unwrap();

        let ph_mix = call(json!({"mode": "ph", "p_MPa": 1.0, "h_kJ_per_kg": h_mix}));
        assert_rel("dome ph quality", ph_mix["quality"].as_f64().unwrap(), 0.4, 1e-12);
        let ps_mix = call(json!({"mode": "ps", "p_MPa": 1.0, "s_kJ_per_kg_K": s_mix}));
        assert_rel("dome ps quality", ps_mix["quality"].as_f64().unwrap(), 0.4, 1e-12);
        let tr_mix = call(json!({"mode": "t_rho", "T_K": t_sat, "rho_kg_m3": rho_mix}));
        assert_rel("dome t_rho quality", tr_mix["quality"].as_f64().unwrap(), 0.4, 1e-12);
    }

    #[test]
    fn critical_point_and_refusals_and_warnings() {
        // Exact critical point via t_rho
        let crit = call(json!({"mode": "t_rho", "T_K": T_CRIT, "rho_kg_m3": RHO_CRIT}));
        assert_eq!(crit["phase"], "critical_point");
        assert_rel("crit p", crit["p_MPa"].as_f64().unwrap(), P_CRIT, 1e-9);
        assert!(crit["cp_kJ_per_kg_K"].is_null());
        assert!(!crit["warnings"].as_array().unwrap().is_empty());

        // Region 5 warning + pressure limit (> 50 MPa refused)
        let r5 = call(json!({"mode": "pt", "T_K": 1500.0, "p_MPa": 10.0}));
        assert!(!r5["warnings"].as_array().unwrap().is_empty());
        let err_r5 = dispatch(json!({"mode": "pt", "T_K": 1500.0, "p_MPa": 60.0}).as_object().unwrap()).unwrap_err();
        assert!(err_r5.error.contains("p_MPa") && err_r5.error.contains("50 MPa"));

        // Saturation out-of-range
        let err_sat = dispatch(json!({"mode": "sat_t", "T_K": 700.0}).as_object().unwrap()).unwrap_err();
        assert!(err_sat.error.contains("T_K") && err_sat.error.contains("647.096 K"));

        // Metastable > 5% moisture refused
        let err_meta = dispatch(json!({"mode": "pt", "T_K": 400.0, "p_MPa": 1.5, "metastable": true}).as_object().unwrap()).unwrap_err();
        assert!(err_meta.error.contains("5%") && err_meta.error.contains("T_K"));

        // On saturation line in pt mode refused with hint
        let err_on_sat = dispatch(json!({"mode": "pt", "T_K": 372.755919, "p_MPa": 0.1}).as_object().unwrap()).unwrap_err();
        assert!(err_on_sat.error.contains("saturation line") && err_on_sat.hint.is_some());
    }

    #[test]
    fn near_critical_and_boundary_stress_test() {
        // Near-critical (p, h) at exact critical pressure P_CRIT = 22.064 MPa
        for h_val in [1950.0, 2086.0, 2250.0] {
            let ph = call(json!({"mode": "ph", "p_MPa": P_CRIT, "h_kJ_per_kg": h_val}));
            assert_eq!(ph["region"], 3);
            assert_rel("crit isobar ph p", ph["p_MPa"].as_f64().unwrap(), P_CRIT, 1e-10);
            assert_rel("crit isobar ph h", ph["h_kJ_per_kg"].as_f64().unwrap(), h_val, 1e-10);
        }

        // Near-critical (p, s) at P_CRIT = 22.064 MPa
        for s_val in [4.2, 4.412, 4.7] {
            let ps = call(json!({"mode": "ps", "p_MPa": P_CRIT, "s_kJ_per_kg_K": s_val}));
            assert_eq!(ps["region"], 3);
            assert_rel("crit isobar ps p", ps["p_MPa"].as_f64().unwrap(), P_CRIT, 1e-10);
            assert_rel("crit isobar ps s", ps["s_kJ_per_kg_K"].as_f64().unwrap(), s_val, 1e-10);
        }

        // Subcritical Region 3 extremely close to T_c (647.0 K) on both liquid and vapor sides
        let p_sat_647 = region4_psat(647.0);
        let r_liq = call(json!({"mode": "pt", "T_K": 647.0, "p_MPa": p_sat_647 + 0.01}));
        let r_vap = call(json!({"mode": "pt", "T_K": 647.0, "p_MPa": p_sat_647 - 0.01}));
        assert_eq!(r_liq["phase"], "compressed_liquid");
        assert_eq!(r_vap["phase"], "superheated_vapor");
        assert!(r_liq["rho_kg_m3"].as_f64().unwrap() > RHO_CRIT);
        assert!(r_vap["rho_kg_m3"].as_f64().unwrap() < RHO_CRIT);

        // Exact Region boundaries: T = 273.15 K liquid warning, T = 623.15 K, T = 1073.15 K, T = 2273.15 K, p = 100 MPa
        let t273 = call(json!({"mode": "pt", "T_K": 273.15, "p_MPa": 0.1}));
        assert_eq!(t273["region"], 1);
        assert!(!t273["warnings"].as_array().unwrap().is_empty());

        let r1_max = call(json!({"mode": "pt", "T_K": 623.15, "p_MPa": 100.0}));
        assert_eq!(r1_max["region"], 1);
        let r3_max = call(json!({"mode": "pt", "T_K": 863.0, "p_MPa": 100.0}));
        assert_eq!(r3_max["region"], 3);
        let r2_b23_top = call(json!({"mode": "pt", "T_K": 863.15, "p_MPa": 100.0}));
        assert_eq!(r2_b23_top["region"], 2);
        let r2_max = call(json!({"mode": "pt", "T_K": 1073.15, "p_MPa": 100.0}));
        assert_eq!(r2_max["region"], 2);
        let r5_max = call(json!({"mode": "pt", "T_K": 2273.15, "p_MPa": 50.0}));
        assert_eq!(r5_max["region"], 5);

        // Region 1/2/3/4/5 junction checks via ph & ps at p = 18 MPa (crosses 1 -> 3L -> 4 -> 3V -> 2 -> 5)
        for t in [500.0, 625.0, 650.0, 800.0, 1200.0] {
            let st = call(json!({"mode": "pt", "T_K": t, "p_MPa": 18.0}));
            let h = st["h_kJ_per_kg"].as_f64().unwrap();
            let s = st["s_kJ_per_kg_K"].as_f64().unwrap();
            let ph = call(json!({"mode": "ph", "p_MPa": 18.0, "h_kJ_per_kg": h}));
            let ps = call(json!({"mode": "ps", "p_MPa": 18.0, "s_kJ_per_kg_K": s}));
            assert_rel("18 MPa ph T", ph["T_K"].as_f64().unwrap(), t, 1e-10);
            assert_rel("18 MPa ps T", ps["T_K"].as_f64().unwrap(), t, 1e-10);
        }
    }
}
