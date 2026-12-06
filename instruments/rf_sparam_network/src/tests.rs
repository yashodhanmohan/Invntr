use crate::dispatch;
use serde_json::json;

fn assert_close(got: f64, want: f64, tol: f64, label: &str) {
    assert!(
        (got - want).abs() <= tol,
        "{label}: got {got}, expected {want} (diff {:.3e} > tol {:.3e})",
        (got - want).abs(),
        tol
    );
}

#[test]
fn orfanidis_ex_13_5_1_stability_1ghz_and_2ghz() {
    // Orfanidis EWA (1999-2010) Example 13.5.1, pp. 538-539: HP AT-41511 at 1 GHz (potentially unstable)
    let inp_1g = json!({
        "mode": "stability_gain",
        "matrix": {
            "s11": {"mag": 0.48, "deg": -149.0},
            "s21": {"mag": 5.189, "deg": 89.0},
            "s12": {"mag": 0.073, "deg": 43.0},
            "s22": {"mag": 0.49, "deg": -39.0}
        }
    });
    let (v1, w1) = dispatch(&inp_1g).unwrap();
    assert_eq!(v1["unconditionally_stable"], false);
    assert!(v1["mag_db"].is_null());
    assert!(!w1.is_empty());
    assert_close(v1["rollett_k"].as_f64().unwrap(), 0.781, 2e-3, "K 1GHz");
    assert_close(v1["mu"].as_f64().unwrap(), 0.847, 2e-3, "mu 1GHz");
    assert_close(v1["delta_mag"].as_f64().unwrap(), 0.250, 2e-3, "|Delta| 1GHz");
    assert_close(v1["b1"].as_f64().unwrap(), 0.928, 2e-3, "B1 1GHz");
    assert_close(v1["b2"].as_f64().unwrap(), 0.947, 2e-3, "B2 1GHz");
    assert_close(v1["load_stability_circle"]["center"]["mag"].as_f64().unwrap(), 2.978, 3e-3, "cL mag");
    assert_close(v1["load_stability_circle"]["radius"].as_f64().unwrap(), 2.131, 3e-3, "rL");
    assert_close(v1["source_stability_circle"]["center"]["mag"].as_f64().unwrap(), 3.098, 3e-3, "cS mag");
    assert_close(v1["source_stability_circle"]["radius"].as_f64().unwrap(), 2.254, 3e-3, "rS");

    // Refusal when require_unconditional_mag = true on conditionally unstable network
    let mut inp_refuse = inp_1g.clone();
    inp_refuse["require_unconditional_mag"] = json!(true);
    assert!(dispatch(&inp_refuse).is_err());

    // HP AT-41511 at 2 GHz (unconditionally stable)
    let inp_2g = json!({
        "mode": "stability_gain",
        "matrix": {
            "s11": {"mag": 0.46, "deg": 162.0},
            "s21": {"mag": 2.774, "deg": 59.0},
            "s12": {"mag": 0.103, "deg": 45.0},
            "s22": {"mag": 0.42, "deg": -47.0}
        }
    });
    let (v2, _) = dispatch(&inp_2g).unwrap();
    assert_eq!(v2["unconditionally_stable"], true);
    assert_close(v2["rollett_k"].as_f64().unwrap(), 1.089, 2e-3, "K 2GHz");
    assert_close(v2["mu"].as_f64().unwrap(), 1.056, 2e-3, "mu 2GHz");
    assert_close(v2["delta_mag"].as_f64().unwrap(), 0.103, 2e-3, "|Delta| 2GHz");
}

#[test]
fn orfanidis_ex_13_6_1_13_8_1_13_11_1_13_12_1_at41410() {
    // HP AT-41410 at 2 GHz: MAG, MSG, simultaneous conjugate match, gain circles, noise circles
    let s_mat = json!({
        "s11": {"mag": 0.61, "deg": 165.0},
        "s21": {"mag": 3.72, "deg": 59.0},
        "s12": {"mag": 0.05, "deg": 42.0},
        "s22": {"mag": 0.45, "deg": -48.0}
    });

    // Orfanidis EWA (1999-2010) Examples 13.6.1 (pp. 544-545), 13.8.1 (pp. 550-554),
    // 13.11.1 (pp. 559-561), and 13.12.1 (pp. 565-567): AT-41410 at 2 GHz.
    let inp_op = json!({
        "mode": "stability_gain",
        "matrix": s_mat,
        "gain_circle": {"type": "operating", "gain_db": 15.0},
        "noise": {
            "f_min_db": 1.6,
            "rn_norm": 0.16,
            "gamma_opt": {"mag": 0.26, "deg": 172.0},
            "target_f_db": 1.8
        },
        "gamma_source": {"mag": 0.8179, "deg": -162.6697}
    });
    let (v, _) = dispatch(&inp_op).unwrap();
    assert_eq!(v["unconditionally_stable"], true);
    assert_close(v["rollett_k"].as_f64().unwrap(), 1.1752, 5e-4, "K AT41410");
    assert_close(v["delta_mag"].as_f64().unwrap(), 0.1086, 5e-4, "|Delta| AT41410");
    assert_close(v["mag_db"].as_f64().unwrap(), 16.18, 1e-2, "MAG dB");
    assert_close(v["msg_db"].as_f64().unwrap(), 18.72, 1e-2, "MSG dB");
    assert_close(v["gamma_match_source"]["mag"].as_f64().unwrap(), 0.8179, 5e-4, "|Gamma_Ms|");
    assert_close(v["gamma_match_source"]["deg"].as_f64().unwrap(), -162.6697, 2e-2, "arg Gamma_Ms");
    assert_close(v["gamma_match_load"]["mag"].as_f64().unwrap(), 0.7495, 5e-4, "|Gamma_ML|");
    assert_close(v["gamma_match_load"]["deg"].as_f64().unwrap(), 52.5658, 2e-2, "arg Gamma_ML");
    // Operating 15 dB circle (Ex 13.11.1)
    assert_close(v["gain_circle"]["center"]["mag"].as_f64().unwrap(), 0.6253, 5e-4, "op 15dB c mag");
    assert_close(v["gain_circle"]["center"]["deg"].as_f64().unwrap(), 52.56, 2e-2, "op 15dB c deg");
    assert_close(v["gain_circle"]["radius"].as_f64().unwrap(), 0.2968, 5e-4, "op 15dB r");
    // Noise figure at Gamma_Ms = 4.28 dB (Ex 13.12.1)
    assert_close(v["noise"]["at_gamma_source"]["f_db"].as_f64().unwrap(), 4.28, 2e-2, "NF at Gamma_Ms");

    // Available 15 dB circle (Ex 13.11.1)
    let inp_av = json!({
        "mode": "stability_gain",
        "matrix": s_mat,
        "gain_circle": {"type": "available", "gain_db": 15.0}
    });
    let (va, _) = dispatch(&inp_av).unwrap();
    assert_close(va["gain_circle"]["center"]["mag"].as_f64().unwrap(), 0.7111, 5e-4, "av 15dB c mag");
    assert_close(va["gain_circle"]["center"]["deg"].as_f64().unwrap(), -162.67, 2e-2, "av 15dB c deg");
    assert_close(va["gain_circle"]["radius"].as_f64().unwrap(), 0.2337, 5e-4, "av 15dB r");

    // Noise refusal for F < F_min
    let inp_nf_bad = json!({
        "mode": "stability_gain",
        "matrix": s_mat,
        "noise": {
            "f_min_db": 1.6,
            "rn_norm": 0.16,
            "gamma_opt": {"mag": 0.26, "deg": 172.0},
            "target_f_db": 1.2
        }
    });
    assert!(dispatch(&inp_nf_bad).is_err());
}

#[test]
fn orfanidis_ex_13_10_1_unilateral_gain_circle() {
    // Orfanidis EWA (1999-2010) Example 13.10.1, pp. 555-557
    let inp = json!({
        "mode": "stability_gain",
        "matrix": {
            "s11": {"mag": 0.8, "deg": 120.0},
            "s21": {"mag": 4.0, "deg": 60.0},
            "s12": 0.0,
            "s22": {"mag": 0.2, "deg": -30.0}
        },
        "gain_circle": {"type": "unilateral_input", "gain_db": 3.0}
    });
    let (v, _) = dispatch(&inp).unwrap();
    assert_eq!(v["unconditionally_stable"], true);
    // Delta = 0.8*0.2 angle(120 - 30) = 0.16j: real part must snap cleanly to exact 0.0
    assert_eq!(v["delta"]["re"].as_f64().unwrap(), 0.0);
    assert_close(v["unilateral_max_gain_db"].as_f64().unwrap(), 16.66, 1e-2, "G_Tu,max");
    assert_close(v["gain_circle"]["center"]["mag"].as_f64().unwrap(), 0.701, 2e-3, "u c3 mag");
    assert_close(v["gain_circle"]["center"]["deg"].as_f64().unwrap(), -120.0, 2e-2, "u c3 deg");
    assert_close(v["gain_circle"]["radius"].as_f64().unwrap(), 0.233, 2e-3, "u r3");
}

#[test]
fn orfanidis_ex_12_11_1_l_section_matching() {
    // Orfanidis EWA (1999-2010) Example 12.11.1, pp. 511-512
    let inp = json!({
        "mode": "match",
        "match_type": "l_section",
        "z_source_ohm": {"re": 50.0, "im": 10.0},
        "z_load_ohm": {"re": 100.0, "im": 50.0},
        "frequency_hz": 500e6
    });
    let (v, _) = dispatch(&inp).unwrap();
    assert_eq!(v["solution_count"], 2);
    let s0 = &v["solutions"][0];
    let s1 = &v["solutions"][1];
    assert_eq!(s0["topology"], "series_first");
    assert_close(s0["shunt_reactance_ohm"].as_f64().unwrap(), 172.4745, 5e-4, "X1 sol0");
    assert_close(s0["series_reactance_ohm"].as_f64().unwrap(), -71.2372, 5e-4, "X2 sol0");
    assert_close(s0["shunt_element"]["inductance_h"].as_f64().unwrap(), 54.90e-9, 5e-12, "L sol0");
    assert_close(s0["series_element"]["capacitance_f"].as_f64().unwrap(), 4.47e-12, 5e-15, "C sol0");
    assert_close(s1["shunt_reactance_ohm"].as_f64().unwrap(), -72.4745, 5e-4, "X1 sol1");
    assert_close(s1["series_reactance_ohm"].as_f64().unwrap(), 51.2372, 5e-4, "X2 sol1");
    assert!(s0["zin_match_error_ohm"].as_f64().unwrap() < 1e-11);
    assert!(s1["zin_match_error_ohm"].as_f64().unwrap() < 1e-11);
}

#[test]
fn orfanidis_ex_12_8_1_single_stub_all_four_configs() {
    // Orfanidis EWA (1999-2010) Example 12.8.1, pp. 504-505
    // zL = 0.2 - 0.1j -> ZL = 10 - 5j ohm at Z0 = 50 ohm
    let cases = [
        ("shunt_short", 0.0831, 0.4194, 0.4499, 0.0806),
        ("shunt_open", 0.0831, 0.1694, 0.4499, 0.3306),
        ("series_short", 0.1999, 0.3306, 0.3331, 0.1694),
        ("series_open", 0.1999, 0.0806, 0.3331, 0.4194),
    ];
    for (cfg, d0, l0, d1, l1) in cases {
        let inp = json!({
            "mode": "match",
            "match_type": "single_stub",
            "z0_ohm": 50.0,
            "z_load_ohm": {"re": 10.0, "im": -5.0},
            "stub_config": cfg
        });
        let (v, _) = dispatch(&inp).unwrap();
        assert_close(v["solutions"][0]["d_over_lambda"].as_f64().unwrap(), d0, 5e-4, &format!("{cfg} d0"));
        assert_close(v["solutions"][0]["l_over_lambda"].as_f64().unwrap(), l0, 5e-4, &format!("{cfg} l0"));
        assert_close(v["solutions"][1]["d_over_lambda"].as_f64().unwrap(), d1, 5e-4, &format!("{cfg} d1"));
        assert_close(v["solutions"][1]["l_over_lambda"].as_f64().unwrap(), l1, 5e-4, &format!("{cfg} l1"));
        assert!(v["solutions"][0]["gamma_in_residual"].as_f64().unwrap() < 1e-12);
        assert!(v["solutions"][1]["gamma_in_residual"].as_f64().unwrap() < 1e-12);
    }
}

#[test]
fn double_stub_valid_and_forbidden_region() {
    // Pozar 4th ed. Example 5.3: ZL = 60 - 80j ohm, Z0 = 50 ohm, d_sep = 0.125 lambda, open stubs
    // yL = 50 / (60 - 80j) = 0.3 + 0.4j -> gL = 0.3 <= gmax = 2.0
    let inp = json!({
        "mode": "match",
        "match_type": "double_stub",
        "z0_ohm": 50.0,
        "z_load_ohm": {"re": 60.0, "im": -80.0},
        "d_sep_lambda": 0.125,
        "stub1_termination": "open",
        "stub2_termination": "open"
    });
    let (v, _) = dispatch(&inp).unwrap();
    assert_eq!(v["solution_count"], 2);
    assert_close(v["g_load_norm"].as_f64().unwrap(), 0.3, 1e-12, "gL");
    assert_close(v["g_max_norm"].as_f64().unwrap(), 2.0, 1e-12, "gmax");
    assert_close(v["solutions"][0]["l1_over_lambda"].as_f64().unwrap(), 0.146, 5e-4, "l1 sol0");
    assert_close(v["solutions"][0]["l2_over_lambda"].as_f64().unwrap(), 0.204, 5e-4, "l2 sol0");
    assert_close(v["solutions"][1]["l1_over_lambda"].as_f64().unwrap(), 0.482, 5e-4, "l1 sol1");
    assert_close(v["solutions"][1]["l2_over_lambda"].as_f64().unwrap(), 0.350, 5e-4, "l2 sol1");
    assert!(v["solutions"][0]["gamma_in_residual"].as_f64().unwrap() < 1e-12);
    assert!(v["solutions"][1]["gamma_in_residual"].as_f64().unwrap() < 1e-12);

    // Forbidden region: ZL = 20 ohm -> yL = 2.5 > gmax = 2.0 at d_sep = 0.125 lambda
    let bad = json!({
        "mode": "match",
        "match_type": "double_stub",
        "z0_ohm": 50.0,
        "z_load_ohm": 20.0,
        "d_sep_lambda": 0.125
    });
    let err = dispatch(&bad).unwrap_err();
    assert!(err.contains("forbidden region"), "unexpected error: {err}");
}

#[test]
fn refusals_for_non_positive_z0_and_active_gamma() {
    let bad_z0 = json!({
        "mode": "convert",
        "from": "s",
        "matrix": {"s11": 0.0, "s12": 1.0, "s21": 1.0, "s22": 0.0},
        "z0_port1": {"re": 0.0, "im": 50.0}
    });
    assert!(dispatch(&bad_z0).is_err());

    let bad_gamma = json!({
        "mode": "stability_gain",
        "matrix": {"s11": 0.1, "s12": 0.1, "s21": 2.0, "s22": 0.1},
        "gamma_source": {"mag": 1.05, "deg": 0.0}
    });
    assert!(dispatch(&bad_gamma).is_err());
}
