use serde_json::{json, Value};

use crate::dispatch;
use crate::thermo::{Catalog, R_MOL};

fn assert_rel(label: &str, got: f64, want: f64, rel_tol: f64) {
    let diff = (got - want).abs();
    let scale = want.abs().max(1e-30);
    assert!(
        diff <= rel_tol * scale,
        "{label}: got {got:.12e}, want {want:.12e}, rel={:.3e} > {rel_tol:.1e}",
        diff / scale
    );
}

fn run_ok(inputs: Value) -> Value {
    let obj = inputs.as_object().unwrap();
    dispatch(obj).unwrap_or_else(|e| panic!("unexpected refusal: {} ({:?})", e.error, e.hint))
}

#[test]
fn tp2002_211556_standard_state_298k() {
    // NASA TP-2002-211556 Tables B1 & B2 at 298.15 K
    let cat = Catalog::load().unwrap();
    let t = 298.15;
    let cases = [
        ("H2O", -241.826, 33.588, 188.829),
        ("CO2", -393.510, 37.135, 213.787),
        ("CH4", -74.600, 35.691, 186.371),
        ("NH3", -45.940, 35.630, 192.770),
        ("H2O(L)", -285.830, 75.351, 69.942),
    ];
    for (name, h_kj, cp_j, s_j) in cases {
        let sp = cat.find(name).unwrap();
        let pr = sp.standard_props(t).unwrap();
        let h_calc = pr.h_rt * R_MOL * t / 1000.0;
        let cp_calc = pr.cp_r * R_MOL;
        let s_calc = pr.s_r * R_MOL;
        assert_rel(&format!("{name} H(298.15)"), h_calc, h_kj, 2e-4);
        assert_rel(&format!("{name} Cp(298.15)"), cp_calc, cp_j, 5e-4);
        assert_rel(&format!("{name} S(298.15)"), s_calc, s_j, 2e-4);
    }
}

#[test]
fn nasa_cea_example1_tp_h2_air() {
    // NASA CEA2 reference_output/example1.out: phi=1.0 (O/F = 34.2962255762164), 1 atm, 3000 K & 2000 K
    let only = json!([
        "Ar", "C", "CO", "CO2", "H", "H2", "H2O", "HNO", "HO2", "HNO2",
        "HNO3", "N", "NH", "NO", "N2", "N2O3", "O", "O2", "OH", "O3"
    ]);
    let v3000 = run_ok(json!({
        "mode": "tp",
        "temperature": 3000.0,
        "pressure": 1.01325,
        "reactants": [
            {"species": "H2", "mass": 1.0},
            {"species": "Air", "mass": 34.2962255762164}
        ],
        "product_species": only
    }));
    assert_rel("Ex1 3000K M", v3000["molar_mass"].as_f64().unwrap(), 22.5941146347, 1e-5);
    assert_rel("Ex1 3000K rho", v3000["density"].as_f64().unwrap(), 0.09178126213, 1e-5);
    assert_rel("Ex1 3000K h", v3000["h"].as_f64().unwrap(), 663.7141835786 * 4.184, 1e-5);
    assert_rel("Ex1 3000K cp_eq", v3000["cp_eq"].as_f64().unwrap(), 1.681641955146 * 4.184, 1e-5);
    assert_rel("Ex1 3000K dlnV/dlnT", v3000["dlnv_dlnt_p"].as_f64().unwrap(), 1.6957400222, 1e-5);
    assert_rel("Ex1 3000K dlnV/dlnP", v3000["dlnv_dlnp_t"].as_f64().unwrap(), -1.0344181562, 1e-5);
    assert_rel("Ex1 3000K gamma_s", v3000["gamma_isentropic"].as_f64().unwrap(), 1.1311926486, 1e-5);
    assert_rel("Ex1 3000K a", v3000["sonic_velocity"].as_f64().unwrap(), 1117.5052714, 1e-5);
    assert_rel("Ex1 3000K y(H2O)", v3000["gas_mole_fractions"]["H2O"].as_f64().unwrap(), 0.2072957342, 1e-5);
    assert_rel("Ex1 3000K y(OH)", v3000["gas_mole_fractions"]["OH"].as_f64().unwrap(), 0.0451741772, 1e-5);
    assert!(v3000["element_balance_max_residual"].as_f64().unwrap() < 1e-10);

    let v2000 = run_ok(json!({
        "mode": "tp",
        "temperature": 2000.0,
        "pressure": 1.01325,
        "reactants": [
            {"species": "H2", "mass": 1.0},
            {"species": "Air", "mass": 34.2962255762164}
        ],
        "product_species": only
    }));
    assert_rel("Ex1 2000K M", v2000["molar_mass"].as_f64().unwrap(), 24.6000515271, 1e-5);
    assert_rel("Ex1 2000K gamma_s", v2000["gamma_isentropic"].as_f64().unwrap(), 1.2257640870, 1e-5);
    assert_rel("Ex1 2000K a", v2000["sonic_velocity"].as_f64().unwrap(), 910.2669318, 1e-5);
}

#[test]
fn nasa_cea_example3_hp_and_example4_uv() {
    // NASA CEA2 reference_output/example3.out (hp, 100 bar & 1 bar) and example4.out (uv)
    let reactants = json!([
        {"species": "Air", "mass": 17.0, "temperature": 700.0},
        {"species": "C7H8(L)", "mass": 0.4, "temperature": 298.15},
        {"species": "C8H18(L),n-octa", "mass": 0.6, "temperature": 298.15}
    ]);
    let v100 = run_ok(json!({
        "mode": "hp",
        "pressure": 100.0,
        "reactants": reactants
    }));
    assert_rel("Ex3 100bar T", v100["temperature"].as_f64().unwrap(), 2418.6601555, 5e-5);
    assert_rel("Ex3 100bar rho", v100["density"].as_f64().unwrap(), 14.43105819, 5e-5);
    assert_rel("Ex3 100bar h", v100["h"].as_f64().unwrap(), 317.8375961, 2e-4);
    assert_rel("Ex3 100bar u", v100["u"].as_f64().unwrap(), -375.1122812, 2e-4);
    assert_rel("Ex3 100bar s", v100["s"].as_f64().unwrap(), 8.16809091, 5e-5);
    assert_rel("Ex3 100bar M", v100["molar_mass"].as_f64().unwrap(), 29.02082056, 5e-5);
    assert_rel("Ex3 100bar cp_eq", v100["cp_eq"].as_f64().unwrap(), 1.60940975, 1e-4);
    assert_rel("Ex3 100bar gamma_s", v100["gamma_isentropic"].as_f64().unwrap(), 1.22569934, 5e-5);
    assert_rel("Ex3 100bar a", v100["sonic_velocity"].as_f64().unwrap(), 921.600893, 5e-5);
    assert_rel("Ex3 100bar y(CO2)", v100["gas_mole_fractions"]["CO2"].as_f64().unwrap(), 0.115368981, 1e-4);

    let v1 = run_ok(json!({
        "mode": "hp",
        "pressure": 1.0,
        "reactants": reactants
    }));
    assert_rel("Ex3 1bar T", v1["temperature"].as_f64().unwrap(), 2338.8399226, 5e-5);
    assert_rel("Ex3 1bar cp_eq", v1["cp_eq"].as_f64().unwrap(), 2.20662436, 1e-4);
    assert_rel("Ex3 1bar a", v1["sonic_velocity"].as_f64().unwrap(), 891.894157, 5e-5);

    // Example 4 (uv): u/R = -45.1343 => u = -375.269591 kJ/kg, rho = 14.428 kg/m^3
    let v_uv = run_ok(json!({
        "mode": "uv",
        "density": 14.428,
        "assigned_internal_energy": -45.1343 * R_MOL,
        "reactants": reactants
    }));
    assert_rel("Ex4 uv P", v_uv["pressure"].as_f64().unwrap(), 99.97369385, 5e-5);
    assert_rel("Ex4 uv T", v_uv["temperature"].as_f64().unwrap(), 2418.5382574, 5e-5);
    assert_rel("Ex4 uv h", v_uv["h"].as_f64().unwrap(), 317.6448672, 2e-4);
    assert_rel("Ex4 uv s", v_uv["s"].as_f64().unwrap(), 8.16808660, 5e-5);
    assert_rel("Ex4 uv cp_eq", v_uv["cp_eq"].as_f64().unwrap(), 1.60933992, 1e-4);
    assert_rel("Ex4 uv gamma_s", v_uv["gamma_isentropic"].as_f64().unwrap(), 1.22570711, 5e-5);
    assert_rel("Ex4 uv a", v_uv["sonic_velocity"].as_f64().unwrap(), 921.580242, 5e-5);
}

#[test]
fn nasa_cea_example14_condensed_h2o_liquid() {
    // NASA CEA2 reference_output/example14.out: H2(L) 100 mol + O2(L) 60 mol at 0.05 atm
    let reactants = json!([
        {"species": "H2(L)", "moles": 100.0},
        {"species": "O2(L)", "moles": 60.0}
    ]);
    let p_bar = 0.05 * 1.01325;

    // 305 K: pure gas (just above condensation onset)
    let v305 = run_ok(json!({
        "mode": "tp", "temperature": 305.0, "pressure": p_bar, "reactants": reactants
    }));
    assert!(v305["condensed_moles"].as_object().unwrap().is_empty());
    assert_rel("Ex14 305K M", v305["molar_mass"].as_f64().unwrap(), 19.28650909, 1e-6);
    assert_rel("Ex14 305K cp_eq", v305["cp_eq"].as_f64().unwrap(), 1.72331137, 1e-5);

    // 304.3 K: H2O(L) condensation onset
    let v3043 = run_ok(json!({
        "mode": "tp", "temperature": 304.3, "pressure": p_bar, "reactants": reactants
    }));
    assert!(v3043["condensed_moles"]["H2O(L)"].as_f64().unwrap() > 0.0);
    assert!(!v3043["warnings"].as_array().unwrap().is_empty());
    assert_rel("Ex14 304.3K M", v3043["molar_mass"].as_f64().unwrap(), 22.46596994, 5e-5);
    assert_rel("Ex14 304.3K rho", v3043["density"].as_f64().unwrap(), 0.0449855648, 5e-5);
    assert_rel("Ex14 304.3K h", v3043["h"].as_f64().unwrap(), -11709.15835, 5e-5);
    assert_rel("Ex14 304.3K dlnV/dlnT", v3043["dlnv_dlnt_p"].as_f64().unwrap(), 146.9895924, 5e-4);
    assert_rel("Ex14 304.3K dlnV/dlnP", v3043["dlnv_dlnp_t"].as_f64().unwrap(), -9.44324240, 5e-4);
    assert_rel("Ex14 304.3K cp_eq", v3043["cp_eq"].as_f64().unwrap(), 936.242678, 5e-4);
    assert_rel("Ex14 304.3K gamma_s", v3043["gamma_isentropic"].as_f64().unwrap(), 1.10804773, 1e-4);
    assert_rel("Ex14 304.3K a", v3043["sonic_velocity"].as_f64().unwrap(), 353.253077, 1e-4);

    // 300 K: heavy condensation
    let v300 = run_ok(json!({
        "mode": "tp", "temperature": 300.0, "pressure": p_bar, "reactants": reactants
    }));
    assert_rel("Ex14 300K M", v300["molar_mass"].as_f64().unwrap(), 64.17948891, 5e-5);
    assert_rel("Ex14 300K a", v300["sonic_velocity"].as_f64().unwrap(), 200.504037, 1e-4);
}

#[test]
fn closed_form_wgs_nh3_and_boudouard_soot() {
    let cat = Catalog::load().unwrap();

    // 1. Water-gas shift: CO + H2O <-> CO2 + H2 at 1000 K, 1 bar
    let t_wgs = 1000.0;
    let dg_wgs = cat.find("CO2").unwrap().standard_props(t_wgs).unwrap().g_rt
        + cat.find("H2").unwrap().standard_props(t_wgs).unwrap().g_rt
        - cat.find("CO").unwrap().standard_props(t_wgs).unwrap().g_rt
        - cat.find("H2O").unwrap().standard_props(t_wgs).unwrap().g_rt;
    let kp_wgs = libm::exp(-dg_wgs);
    let x_co2_exact = kp_wgs.sqrt() / (2.0 * (1.0 + kp_wgs.sqrt()));
    let v_wgs = run_ok(json!({
        "mode": "tp", "temperature": t_wgs, "pressure": 1.0,
        "reactants": [{"species": "CO", "moles": 1.0}, {"species": "H2O", "moles": 1.0}],
        "product_species": ["CO", "H2O", "CO2", "H2"]
    }));
    assert_rel("WGS y(CO2)", v_wgs["gas_mole_fractions"]["CO2"].as_f64().unwrap(), x_co2_exact, 1e-9);
    assert_rel("WGS y(H2)", v_wgs["gas_mole_fractions"]["H2"].as_f64().unwrap(), x_co2_exact, 1e-9);

    // 2. Ammonia synthesis: N2 + 3 H2 <-> 2 NH3 at 700 K, 100 bar
    let t_nh3 = 700.0;
    let p_nh3 = 100.0;
    let dg_nh3 = 2.0 * cat.find("NH3").unwrap().standard_props(t_nh3).unwrap().g_rt
        - cat.find("N2").unwrap().standard_props(t_nh3).unwrap().g_rt
        - 3.0 * cat.find("H2").unwrap().standard_props(t_nh3).unwrap().g_rt;
    let kp_nh3 = libm::exp(-dg_nh3);
    let a_nh3 = 0.75 * 3.0_f64.sqrt() * p_nh3 * kp_nh3.sqrt();
    let xi_nh3 = 1.0 - 1.0 / (1.0 + a_nh3).sqrt();
    let y_nh3_exact = (2.0 * xi_nh3) / (4.0 - 2.0 * xi_nh3);
    let v_nh3 = run_ok(json!({
        "mode": "tp", "temperature": t_nh3, "pressure": p_nh3,
        "reactants": [{"species": "N2", "moles": 1.0}, {"species": "H2", "moles": 3.0}],
        "product_species": ["N2", "H2", "NH3"]
    }));
    let y_n2 = v_nh3["gas_mole_fractions"]["N2"].as_f64().unwrap();
    let y_h2 = v_nh3["gas_mole_fractions"]["H2"].as_f64().unwrap();
    let y_nh3 = v_nh3["gas_mole_fractions"]["NH3"].as_f64().unwrap();
    let kp_got = (y_nh3 * y_nh3) / (y_n2 * y_h2.powi(3) * p_nh3 * p_nh3);
    assert_rel("NH3 Kp", kp_got, kp_nh3, 1e-8);
    assert_rel("NH3 y(NH3)", y_nh3, y_nh3_exact, 1e-8);

    // 3. Boudouard soot formation: 2 CO <-> C(gr) + CO2 at 800 K, 1 bar
    let t_soot = 800.0;
    let dg_soot = cat.find("C(gr)").unwrap().standard_props(t_soot).unwrap().g_rt
        + cat.find("CO2").unwrap().standard_props(t_soot).unwrap().g_rt
        - 2.0 * cat.find("CO").unwrap().standard_props(t_soot).unwrap().g_rt;
    let kp_soot = libm::exp(-dg_soot);
    let y_co_exact = (-1.0 + (1.0 + 4.0 * kp_soot).sqrt()) / (2.0 * kp_soot);
    let y_co2_exact = 1.0 - y_co_exact;
    let mass_2co_kg = 2.0 * cat.find("CO").unwrap().molar_mass / 1000.0;
    let n_cgr_exact = (2.0 * y_co2_exact / (1.0 + y_co2_exact)) / mass_2co_kg;
    let v_soot = run_ok(json!({
        "mode": "tp", "temperature": t_soot, "pressure": 1.0,
        "reactants": [{"species": "CO", "moles": 2.0}]
    }));
    let n_cgr = v_soot["condensed_moles"]["C(gr)"].as_f64().unwrap();
    let y_co = v_soot["gas_mole_fractions"]["CO"].as_f64().unwrap();
    let y_co2 = v_soot["gas_mole_fractions"]["CO2"].as_f64().unwrap();
    assert_rel("Boudouard Kp", y_co2 / (y_co * y_co), kp_soot, 1e-7);
    assert_rel("Boudouard y(CO2)", y_co2, y_co2_exact, 1e-7);
    assert_rel("Boudouard n(C(gr))", n_cgr, n_cgr_exact, 1e-7);

    // 4. NASA TP-2002-211556 Table B1 pure CO2 at 298.15 K, 1 bar through full equilibrium solver
    let v_co2 = run_ok(json!({
        "mode": "tp", "temperature": 298.15, "pressure": 1.0,
        "reactants": [{"species": "CO2", "moles": 1.0}]
    }));
    assert_rel("CO2 298.15K h", v_co2["h"].as_f64().unwrap(), -393510.0 / 44.0095, 2e-4);
    assert_rel("CO2 298.15K cp_frozen", v_co2["cp_frozen"].as_f64().unwrap(), 37.135 / 44.0095, 5e-4);
    assert_rel("CO2 298.15K s", v_co2["s"].as_f64().unwrap(), 213.787 / 44.0095, 2e-4);
}

#[test]
fn thermodynamic_identities_and_refusals() {
    // Verify g = h - T s, u = h - P/rho, and cp_eq >= cp_frozen
    let v = run_ok(json!({
        "mode": "hp", "pressure": 10.0,
        "reactants": [{"species": "CH4", "moles": 1.0}, {"species": "O2", "moles": 2.0}]
    }));
    let t = v["temperature"].as_f64().unwrap();
    let p_kpa = v["pressure"].as_f64().unwrap() * 100.0;
    let rho = v["density"].as_f64().unwrap();
    assert_rel("g = h - Ts", v["g"].as_f64().unwrap(), v["h"].as_f64().unwrap() - t * v["s"].as_f64().unwrap(), 1e-12);
    assert_rel("u = h - P/rho", v["u"].as_f64().unwrap(), v["h"].as_f64().unwrap() - p_kpa / rho, 1e-10);
    assert!(v["cp_eq"].as_f64().unwrap() >= v["cp_frozen"].as_f64().unwrap());

    // Refusals: unknown species, bad mode, missing required fields, conflicting inputs
    assert!(dispatch(json!({"mode": "tp", "temperature": 1000.0, "pressure": 1.0, "reactants": [{"species": "Unobtainium", "moles": 1.0}]}).as_object().unwrap()).is_err());
    assert!(dispatch(json!({"mode": "sp", "pressure": 1.0, "reactants": [{"species": "H2", "moles": 1.0}]}).as_object().unwrap()).is_err());
    assert!(dispatch(json!({"mode": "tp", "temperature": 1000.0, "reactants": [{"species": "H2", "moles": 1.0}]}).as_object().unwrap()).is_err());
    assert!(dispatch(json!({"mode": "tp", "temperature": 300.0, "pressure": 1.0, "reactants": [{"species": "H2O", "moles": 1.0}]}).as_object().unwrap()).is_err()); // complete condensation
}

#[test]
fn nasa_cea_example8_rocket_chamber_hp_and_example1_low_p() {
    // NASA CEA2 reference_output/example8.out: H2(L) + O2(L), O/F = 5.55157, P = 53.3172 bar
    let v8 = run_ok(json!({
        "mode": "hp",
        "pressure": 53.3172,
        "reactants": [
            {"species": "H2(L)", "mass": 1.0},
            {"species": "O2(L)", "mass": 5.55157}
        ]
    }));
    assert_rel("Ex8 T", v8["temperature"].as_f64().unwrap(), 3383.8446259, 1e-5);
    assert_rel("Ex8 rho", v8["density"].as_f64().unwrap(), 2.409677318, 1e-5);
    assert_rel("Ex8 h", v8["h"].as_f64().unwrap(), -1026.054935, 1e-5);
    assert_rel("Ex8 s", v8["s"].as_f64().unwrap(), 18.65856774, 1e-5);
    assert_rel("Ex8 M", v8["molar_mass"].as_f64().unwrap(), 12.71565187, 1e-5);
    assert_rel("Ex8 cp_eq", v8["cp_eq"].as_f64().unwrap(), 8.32530666, 1e-5);
    assert_rel("Ex8 gamma_s", v8["gamma_isentropic"].as_f64().unwrap(), 1.14469529, 1e-5);
    assert_rel("Ex8 a", v8["sonic_velocity"].as_f64().unwrap(), 1591.472614, 1e-5);
    assert_rel("Ex8 y(H2O)", v8["gas_mole_fractions"]["H2O"].as_f64().unwrap(), 0.634556201, 1e-5);

    // NASA CEA2 reference_output/example1.out: phi=1.5 (O/F = 22.852550068), 0.01 atm, 3000 K
    let only = json!([
        "Ar", "C", "CO", "CO2", "H", "H2", "H2O", "HNO", "HO2", "HNO2",
        "HNO3", "N", "NH", "NO", "N2", "N2O3", "O", "O2", "OH", "O3"
    ]);
    let v1_lowp = run_ok(json!({
        "mode": "tp",
        "temperature": 3000.0,
        "pressure": 0.01 * 1.01325,
        "reactants": [
            {"species": "H2", "mass": 1.0},
            {"species": "Air", "mass": 22.8525500680035}
        ],
        "product_species": only
    }));
    assert_rel("Ex1 phi1.5 0.01atm M", v1_lowp["molar_mass"].as_f64().unwrap(), 13.96194773, 1e-5);
    assert_rel("Ex1 phi1.5 0.01atm a", v1_lowp["sonic_velocity"].as_f64().unwrap(), 1420.583063, 1e-5);
    assert_rel("Ex1 phi1.5 0.01atm y(H)", v1_lowp["gas_mole_fractions"]["H"].as_f64().unwrap(), 0.393120652, 1e-5);
}

#[test]
fn edge_cases_ice_soot_hp_uv_reactant_energy_and_trace_element() {
    // 1. H2O(cr) ice condensation at 260 K, 0.05 atm
    let v_ice = run_ok(json!({
        "mode": "tp", "temperature": 260.0, "pressure": 0.05 * 1.01325,
        "reactants": [{"species": "H2(L)", "moles": 100.0}, {"species": "O2(L)", "moles": 60.0}]
    }));
    assert!(v_ice["condensed_moles"]["H2O(cr)"].as_f64().unwrap() > 40.0);

    // 2. Fuel-rich C2H2 + O2 hp combustion precipitating solid graphite soot C(gr)
    let v_soot_hp = run_ok(json!({
        "mode": "hp", "pressure": 10.0,
        "reactants": [
            {"species": "C2H2,acetylene", "moles": 3.0, "temperature": 298.15},
            {"species": "O2", "moles": 1.0, "temperature": 298.15}
        ]
    }));
    assert!(v_soot_hp["condensed_moles"]["C(gr)"].as_f64().unwrap() > 10.0);
    assert!(v_soot_hp["element_balance_max_residual"].as_f64().unwrap() < 1e-9);

    // 3. UV mode using reactant-computed internal energy (no assigned_internal_energy)
    let v_uv_auto = run_ok(json!({
        "mode": "uv", "density": 1.0,
        "reactants": [
            {"species": "CH4", "moles": 1.0, "temperature": 298.15},
            {"species": "O2", "moles": 2.0, "temperature": 298.15}
        ]
    }));
    assert!(v_uv_auto["temperature"].as_f64().unwrap() > 3000.0);
    assert!(v_uv_auto["pressure"].as_f64().unwrap() > 10.0);

    // 4. Trace element (1 ppm Ar in H2 + O2, bratio < 1e-5)
    let v_trace = run_ok(json!({
        "mode": "tp", "temperature": 2500.0, "pressure": 1.0,
        "reactants": [
            {"species": "H2", "moles": 2.0},
            {"species": "O2", "moles": 1.0},
            {"species": "Ar", "moles": 1e-6}
        ]
    }));
    assert!(v_trace["gas_mole_fractions"]["Ar"].as_f64().unwrap() > 1e-7);
    assert!(v_trace["element_balance_max_residual"].as_f64().unwrap() < 1e-9);
}

#[test]
fn humid_carrier_gas_condensation_raoult_closed_form() {
    let cat = Catalog::load().unwrap();
    let h2o_g = cat.find("H2O").unwrap();
    let h2o_l = cat.find("H2O(L)").unwrap();
    let h2o_cr = cat.find("H2O(cr)").unwrap();

    for carrier in ["N2", "Ar"] {
        let m_carrier = cat.find(carrier).unwrap().molar_mass;
        let mass_kg = (h2o_g.molar_mass + 10.0 * m_carrier) / 1000.0;
        for t in [300.0, 290.0, 280.0, 273.15, 270.0, 260.0] {
            let v = run_ok(json!({
                "mode": "tp",
                "temperature": t,
                "pressure": 1.0,
                "reactants": [
                    {"species": "H2O", "moles": 1.0},
                    {"species": carrier, "moles": 10.0}
                ]
            }));
            let (cond_name, cond_sp) = if t < 273.15 {
                ("H2O(cr)", h2o_cr)
            } else {
                ("H2O(L)", h2o_l)
            };
            let dg = h2o_g.standard_props(t).unwrap().g_rt - cond_sp.standard_props(t).unwrap().g_rt;
            let x_h2o_exact = libm::exp(-dg); // P = 1 bar = P°
            let x_carrier_exact = 1.0 - x_h2o_exact;
            let n_gas_mol = 10.0 / x_carrier_exact;
            let n_cond_exact = (1.0 - n_gas_mol * x_h2o_exact) / mass_kg;

            assert_rel(&format!("{carrier} {t}K x(H2O)"), v["gas_mole_fractions"]["H2O"].as_f64().unwrap(), x_h2o_exact, 1e-8);
            assert_rel(&format!("{carrier} {t}K x({carrier})"), v["gas_mole_fractions"][carrier].as_f64().unwrap(), x_carrier_exact, 1e-8);
            assert_rel(&format!("{carrier} {t}K n({cond_name})"), v["condensed_moles"][cond_name].as_f64().unwrap(), n_cond_exact, 1e-8);
            assert!(v["element_balance_max_residual"].as_f64().unwrap() < 1e-10);
        }
    }
}

#[test]
fn trace_threshold_decoupled_and_pure_h2o_400k_no_spurious_o2() {
    let v_def = run_ok(json!({
        "mode": "tp", "temperature": 400.0, "pressure": 1.0,
        "reactants": [{"species": "H2O", "moles": 1.0}]
    }));
    let gas_def = v_def["gas_mole_fractions"].as_object().unwrap();
    assert!(gas_def.contains_key("H2O"));
    assert!(!gas_def.contains_key("O2"), "spurious O2 reported: {gas_def:?}");
    assert!(!gas_def.contains_key("H2"), "spurious H2 reported: {gas_def:?}");

    // Changing trace_threshold must never alter the Newton solver solution or iteration count.
    let v_1e10 = run_ok(json!({
        "mode": "tp", "temperature": 400.0, "pressure": 1.0,
        "trace_threshold": 1e-10,
        "reactants": [{"species": "H2O", "moles": 1.0}]
    }));
    let v_1e15 = run_ok(json!({
        "mode": "tp", "temperature": 400.0, "pressure": 1.0,
        "trace_threshold": 1e-15,
        "reactants": [{"species": "H2O", "moles": 1.0}]
    }));
    for key in ["temperature", "molar_mass", "h", "s", "cp_eq", "element_balance_max_residual", "iterations"] {
        assert_eq!(v_def[key], v_1e10[key], "trace_threshold altered {key}");
        assert_eq!(v_def[key], v_1e15[key], "trace_threshold altered {key}");
    }
}

#[test]
fn refusals_complete_condensation_temp_bounds_ionization_and_trace_sulfur() {
    // 1. Complete condensation: pure H2O at 300 K, 1 bar
    let err_h2o = dispatch(json!({
        "mode": "tp", "temperature": 300.0, "pressure": 1.0,
        "reactants": [{"species": "H2O", "moles": 1.0}]
    }).as_object().unwrap()).unwrap_err();
    assert!(
        err_h2o.error.to_ascii_lowercase().contains("complete condensation"),
        "expected complete condensation refusal, got: {}", err_h2o.error
    );

    // 2. Complete condensation: stoichiometric 2 H2 + O2 at 200 K, 1e5 bar
    let err_ice = dispatch(json!({
        "mode": "tp", "temperature": 200.0, "pressure": 1e5,
        "reactants": [{"species": "H2", "moles": 2.0}, {"species": "O2", "moles": 1.0}]
    }).as_object().unwrap()).unwrap_err();
    assert!(
        err_ice.error.to_ascii_lowercase().contains("complete condensation"),
        "expected complete condensation refusal, got: {}", err_ice.error
    );

    // 3. Out-of-range equilibrium T > 6000 K in uv mode
    let err_hot = dispatch(json!({
        "mode": "uv", "density": 1.0, "assigned_internal_energy": 12000.0,
        "reactants": [{"species": "N2", "moles": 1.0}]
    }).as_object().unwrap()).unwrap_err();
    assert!(
        err_hot.error.contains("[200, 6000]"),
        "expected out-of-range T refusal, got: {}", err_hot.error
    );

    // 4. Out-of-range equilibrium T < 200 K in hp mode
    let err_cold = dispatch(json!({
        "mode": "hp", "pressure": 1.0, "assigned_enthalpy": -200.0,
        "reactants": [{"species": "N2", "moles": 1.0}]
    }).as_object().unwrap()).unwrap_err();
    assert!(
        err_cold.error.contains("[200, 6000]"),
        "expected out-of-range T refusal, got: {}", err_cold.error
    );

    // 5. Ionization omission warning above 3500 K (N2 at 6000 K, 1e-6 bar)
    let v_n2_hot = run_ok(json!({
        "mode": "tp", "temperature": 6000.0, "pressure": 1e-6,
        "reactants": [{"species": "N2", "moles": 1.0}]
    }));
    let warns = v_n2_hot["warnings"].as_array().unwrap();
    assert!(
        warns.iter().any(|w| w.as_str().is_some_and(|s| s.to_ascii_lowercase().contains("ionization"))),
        "expected ionization omission warning, got: {warns:?}"
    );

    // 6. Trace element conservation (1e-12 mol S in H2O at 2000 K and 1000 K)
    for t in [2000.0, 1000.0] {
        let v_s = run_ok(json!({
            "mode": "tp", "temperature": t, "pressure": 1.0,
            "trace_threshold": 1e-15,
            "reactants": [
                {"species": "H2O", "moles": 1.0},
                {"species": "S", "moles": 1e-12}
            ]
        }));
        let res = v_s["element_balance_max_residual"].as_f64().unwrap();
        assert!(res < 1e-9, "H2O + 1e-12 S at {t} K residual {res:.3e} >= 1e-9");
        assert!(v_s["gas_mole_fractions"]["SO2"].as_f64().unwrap() > 5e-13);
        assert!(v_s["warnings"].as_array().unwrap().is_empty());
    }
}
