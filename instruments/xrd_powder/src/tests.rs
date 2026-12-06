use crate::form_factors::{lookup_brennan_cowan, lookup_form_factor, IT1992_TABLE};
use crate::lattice::UnitCell;
use crate::solver::{dispatch, lorentz_polarization, pseudo_voigt};
use crate::symmetry::space_group_preset;
use serde_json::{json, Value};
use std::f64::consts::PI;

fn call(inputs: Value) -> Value {
    let obj = inputs.as_object().unwrap();
    Value::Object(
        dispatch(obj).unwrap_or_else(|e| panic!("unexpected refusal: {} ({:?})", e.error, e.hint)),
    )
}

fn find_peak<'a>(res: &'a Value, hkl: &str) -> &'a Value {
    res["peaks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["hkl_label"].as_str() == Some(hkl))
        .unwrap_or_else(|| panic!("peak '{hkl}' not found"))
}

#[test]
fn nist_srm_640g_silicon_positions_and_absences() {
    // NIST SRM 640g (27 Feb 2024): certified a = 0.5431109 nm = 5.431109 A, Cu Ka1 = 1.5405929 A.
    let res1 = call(json!({
        "a_angstrom": 5.431109,
        "space_group": "Fd-3m:1",
        "radiation": "CuKa1",
        "two_theta_min_deg": 10.0,
        "two_theta_max_deg": 140.0,
        "sites": [{"species": "Si", "x": 0.0, "y": 0.0, "z": 0.0, "b_iso_angstrom2": 0.46}]
    }));
    assert_eq!(res1["expanded_atom_count"], 8);
    assert_eq!(res1["space_group_order"], 192);
    assert_eq!(res1["n_warnings"], 0);

    // Table A1 non-certified peak positions (deg 2theta) for all 11 reflections up to 140 deg.
    let table_a1: &[(&str, f64)] = &[
        ("1 1 1", 28.441),
        ("2 2 0", 47.301),
        ("3 1 1", 56.120),
        ("4 0 0", 69.127),
        ("3 3 1", 76.373),
        ("4 2 2", 88.026),
        ("5 1 1", 94.948),
        ("4 4 0", 106.703),
        ("5 3 1", 114.086),
        ("6 2 0", 127.537),
        ("5 3 3", 136.883),
    ];
    let peaks = res1["peaks"].as_array().unwrap();
    assert_eq!(peaks.len(), table_a1.len(), "Si should have exactly 11 peaks in [10, 140] deg");
    for (p, &(hkl, want_2t)) in peaks.iter().zip(table_a1.iter()) {
        let got_2t = p["two_theta_deg"].as_f64().unwrap();
        assert!(
            (got_2t - want_2t).abs() < 0.0015,
            "Si {hkl}: got 2theta={got_2t:.4}, SRM 640g Table A1={want_2t:.3}"
        );
    }
    // Diamond-glide forbidden reflections (200) and (222) must be absent.
    assert!(peaks.iter().all(|p| p["hkl_label"] != "2 0 0" && p["hkl_label"] != "2 2 2"));
    assert_eq!(res1["strongest_hkl"], "1 1 1");

    // Origin choice 2 (Si at 1/8, 1/8, 1/8) must produce identical intensities and positions.
    let res2 = call(json!({
        "a_angstrom": 5.431109,
        "space_group": "Fd-3m:2",
        "radiation": "CuKa1",
        "two_theta_min_deg": 10.0,
        "two_theta_max_deg": 140.0,
        "sites": [{"species": "Si", "x": 0.125, "y": 0.125, "z": 0.125, "b_iso_angstrom2": 0.46}]
    }));
    assert_eq!(res2["expanded_atom_count"], 8);
    for (p1, p2) in peaks.iter().zip(res2["peaks"].as_array().unwrap().iter()) {
        assert!((p1["two_theta_deg"].as_f64().unwrap() - p2["two_theta_deg"].as_f64().unwrap()).abs() < 1e-12);
        assert!((p1["intensity_rel"].as_f64().unwrap() - p2["intensity_rel"].as_f64().unwrap()).abs() < 1e-10);
    }

    // Exact analytical structure factor |F(111)| = 4*sqrt(2)*f0(s) when f'=f''=0 and B_iso=0.
    let res0 = call(json!({
        "a_angstrom": 5.431109,
        "space_group": "Fd-3m:1",
        "radiation": "CuKa1",
        "anomalous_dispersion": "none",
        "two_theta_min_deg": 20.0,
        "two_theta_max_deg": 35.0,
        "sites": [{"species": "Si", "x": 0.0, "y": 0.0, "z": 0.0}]
    }));
    let p111 = find_peak(&res0, "1 1 1");
    let f0_111 = res0["first_peak_site0_f0"].as_f64().unwrap();
    let f_mag = p111["f_hkl_mag"].as_f64().unwrap();
    assert!((f_mag - 4.0 * 2.0f64.sqrt() * f0_111).abs() < 1e-10);
}

#[test]
fn nist_srm_676a_corundum_positions_and_intensities() {
    // NIST SRM 676a (04 Nov 2015): certified a = 4.759355 A, c = 12.99231 A, R-3c hexagonal axes.
    // Structural parameters from Lewis et al. (1982) / Cline et al. (2011):
    // Al on 12c (0, 0, 0.35216), B_iso = 0.25 A^2; O on 18e (0.30624, 0, 0.25), B_iso = 0.30 A^2.
    let res = call(json!({
        "a_angstrom": 4.759355,
        "b_angstrom": 4.759355,
        "c_angstrom": 12.99231,
        "alpha_deg": 90.0,
        "beta_deg": 90.0,
        "gamma_deg": 120.0,
        "space_group": "R-3c",
        "radiation": "CuKa1",
        "two_theta_min_deg": 20.0,
        "two_theta_max_deg": 154.0,
        "sites": [
            {"species": "Al3+", "x": 0.0, "y": 0.0, "z": 0.35216, "b_iso_angstrom2": 0.25},
            {"species": "O2-", "x": 0.30624, "y": 0.0, "z": 0.25, "b_iso_angstrom2": 0.30}
        ]
    }));
    assert_eq!(res["expanded_atom_count"], 30);
    assert_eq!(res["space_group_order"], 36);
    assert_eq!(res["n_warnings"], 0);

    // SRM 676a Table 2 peak positions & Table 3 relative intensities for the 8 certified major lines.
    // Note: in R-3c hexagonal axes, (0 1 2) and (1 0 -2) are equivalent; match by 2theta proximity.
    let table23: &[(f64, f64, &str)] = &[
        (25.574, 57.06, "0 1 2"),
        (35.149, 88.41, "1 0 4"),
        (37.773, 37.75, "1 1 0"),
        (43.351, 100.0, "1 1 3"),
        (52.548, 47.33, "0 2 4"),
        (57.497, 95.78, "1 1 6"),
        (66.513, 37.74, "2 1 4"),
        (68.203, 57.49, "3 0 0"),
    ];
    let peaks = res["peaks"].as_array().unwrap();
    for &(want_2t, want_irel, label) in table23 {
        let p = peaks
            .iter()
            .min_by(|a, b| {
                let da = (a["two_theta_deg"].as_f64().unwrap() - want_2t).abs();
                let db = (b["two_theta_deg"].as_f64().unwrap() - want_2t).abs();
                da.total_cmp(&db)
            })
            .unwrap();
        let got_2t = p["two_theta_deg"].as_f64().unwrap();
        let got_irel = p["intensity_rel"].as_f64().unwrap();
        assert!(
            (got_2t - want_2t).abs() < 0.002,
            "SRM 676a {label}: got 2theta={got_2t:.4}, Table 2={want_2t:.3}"
        );
        assert!(
            (got_irel - want_irel).abs() < 6.5,
            "SRM 676a {label}: got I_rel={got_irel:.2}, Table 3={want_irel:.2}"
        );
    }
    assert_eq!(res["strongest_hkl"], "1 1 3");
    // High-angle Table 2 check: (3 3 0) at 152.380 deg
    let p330 = peaks
        .iter()
        .min_by(|a, b| {
            let da = (a["two_theta_deg"].as_f64().unwrap() - 152.380).abs();
            let db = (b["two_theta_deg"].as_f64().unwrap() - 152.380).abs();
            da.total_cmp(&db)
        })
        .unwrap();
    assert!((p330["two_theta_deg"].as_f64().unwrap() - 152.380).abs() < 0.003);

    // Verify (1 1 3) strongest depends on ionic Al3+/O2- form factors (neutral Al/O yields 1 1 6).
    let neutral = call(json!({
        "a_angstrom": 4.759355,
        "b_angstrom": 4.759355,
        "c_angstrom": 12.99231,
        "alpha_deg": 90.0,
        "beta_deg": 90.0,
        "gamma_deg": 120.0,
        "space_group": "R-3c",
        "radiation": "CuKa1",
        "two_theta_min_deg": 20.0,
        "two_theta_max_deg": 70.0,
        "sites": [
            {"species": "Al", "x": 0.0, "y": 0.0, "z": 0.35216, "b_iso_angstrom2": 0.25},
            {"species": "O", "x": 0.30624, "y": 0.0, "z": 0.25, "b_iso_angstrom2": 0.30}
        ]
    }));
    assert_eq!(neutral["strongest_hkl"], "1 1 6");
}

#[test]
fn closed_form_fcc_cu_bcc_fe_nacl_and_hcp_zn() {
    // 1. Cu FCC (Fm-3m, a = 3.6149 A): unmixed parity, m(111)=8, m(200)=6, m(220)=12, m(311)=24, m(222)=8
    let cu = call(json!({
        "a_angstrom": 3.6149,
        "space_group": "Fm-3m",
        "radiation": "CuKa1",
        "two_theta_min_deg": 20.0,
        "two_theta_max_deg": 100.0,
        "sites": [{"species": "Cu", "x": 0.0, "y": 0.0, "z": 0.0}]
    }));
    assert_eq!(cu["expanded_atom_count"], 4);
    let cu_peaks = cu["peaks"].as_array().unwrap();
    let expected_cu = [("1 1 1", 8), ("2 0 0", 6), ("2 2 0", 12), ("3 1 1", 24), ("2 2 2", 8)];
    assert_eq!(cu_peaks.len(), expected_cu.len());
    for (p, &(hkl, mult)) in cu_peaks.iter().zip(expected_cu.iter()) {
        assert_eq!(p["hkl_label"], hkl);
        assert_eq!(p["multiplicity"], mult);
    }

    // 2. alpha-Fe BCC (Im-3m, a = 2.8665 A): h+k+l even only, m(110)=12, m(200)=6, m(211)=24, m(220)=12
    let fe = call(json!({
        "a_angstrom": 2.8665,
        "space_group": "Im-3m",
        "radiation": "CuKa1",
        "two_theta_min_deg": 20.0,
        "two_theta_max_deg": 105.0,
        "sites": [{"species": "Fe", "x": 0.0, "y": 0.0, "z": 0.0}]
    }));
    assert_eq!(fe["expanded_atom_count"], 2);
    let fe_peaks = fe["peaks"].as_array().unwrap();
    let expected_fe = [("1 1 0", 12), ("2 0 0", 6), ("2 1 1", 24), ("2 2 0", 12)];
    assert_eq!(fe_peaks.len(), expected_fe.len());
    for (p, &(hkl, mult)) in fe_peaks.iter().zip(expected_fe.iter()) {
        assert_eq!(p["hkl_label"], hkl);
        assert_eq!(p["multiplicity"], mult);
    }

    // 3. NaCl rocksalt (Fm-3m, a = 5.6402 A): |F(111)| = 4|f_Na - f_Cl|, |F(200)| = 4|f_Na + f_Cl|
    let nacl = call(json!({
        "a_angstrom": 5.6402,
        "space_group": "Fm-3m",
        "radiation": "CuKa1",
        "anomalous_dispersion": "none",
        "two_theta_min_deg": 20.0,
        "two_theta_max_deg": 40.0,
        "sites": [
            {"species": "Na+", "x": 0.0, "y": 0.0, "z": 0.0},
            {"species": "Cl-", "x": 0.5, "y": 0.5, "z": 0.5}
        ]
    }));
    assert_eq!(nacl["expanded_atom_count"], 8);
    let na_ff = lookup_form_factor("Na1+").unwrap();
    let cl_ff = lookup_form_factor("Cl1-").unwrap();
    let p111 = find_peak(&nacl, "1 1 1");
    let p200 = find_peak(&nacl, "2 0 0");
    let s111 = p111["s_inv_angstrom"].as_f64().unwrap();
    let s200 = p200["s_inv_angstrom"].as_f64().unwrap();
    assert!((p111["f_hkl_mag"].as_f64().unwrap() - 4.0 * (na_ff.f0(s111) - cl_ff.f0(s111)).abs()).abs() < 1e-10);
    assert!((p200["f_hkl_mag"].as_f64().unwrap() - 4.0 * (na_ff.f0(s200) + cl_ff.f0(s200))).abs() < 1e-10);
    assert_eq!(nacl["strongest_hkl"], "2 0 0");

    // 4. Zn HCP (P6_3/mmc, a = 2.6649 A, c = 4.9468 A, Zn on 2c (1/3, 2/3, 1/4))
    let zn = call(json!({
        "a_angstrom": 2.6649,
        "b_angstrom": 2.6649,
        "c_angstrom": 4.9468,
        "alpha_deg": 90.0,
        "beta_deg": 90.0,
        "gamma_deg": 120.0,
        "space_group": "P6_3/mmc",
        "radiation": "CuKa1",
        "anomalous_dispersion": "none",
        "two_theta_min_deg": 15.0,
        "two_theta_max_deg": 50.0,
        "sites": [{"species": "Zn", "x": 1.0 / 3.0, "y": 2.0 / 3.0, "z": 0.25}]
    }));
    assert_eq!(zn["expanded_atom_count"], 2);
    let zn_ff = lookup_form_factor("Zn").unwrap();
    let zn_peaks = zn["peaks"].as_array().unwrap();
    // (001) forbidden by h+2k=3n, l odd; (002), (100), (101) allowed with |F|/f = 2, 1, sqrt(3)
    assert!(zn_peaks.iter().all(|p| p["hkl_label"] != "0 0 1"));
    let p002 = find_peak(&zn, "0 0 2");
    let p100 = find_peak(&zn, "1 0 0");
    let p101 = find_peak(&zn, "1 0 1");
    assert!((p002["f_hkl_mag"].as_f64().unwrap() - 2.0 * zn_ff.f0(p002["s_inv_angstrom"].as_f64().unwrap())).abs() < 1e-10);
    assert!((p100["f_hkl_mag"].as_f64().unwrap() - 1.0 * zn_ff.f0(p100["s_inv_angstrom"].as_f64().unwrap())).abs() < 1e-10);
    assert!((p101["f_hkl_mag"].as_f64().unwrap() - 3.0f64.sqrt() * zn_ff.f0(p101["s_inv_angstrom"].as_f64().unwrap())).abs() < 1e-10);
}

#[test]
fn triclinic_metric_tensor_volume_and_d_spacing() {
    // General triclinic cell (CuSO4.5H2O-like angles): a=6.12, b=10.70, c=5.97, alpha=82.27, beta=107.43, gamma=102.67
    let (a, b, c) = (6.12, 10.70, 5.97);
    let (al, be, ga) = (82.27, 107.43, 102.67);
    let cell = UnitCell::new(a, b, c, al, be, ga).unwrap();

    let (ca, cb, cg) = ((al * PI / 180.0).cos(), (be * PI / 180.0).cos(), (ga * PI / 180.0).cos());
    let v_exact = a * b * c * (1.0 - ca * ca - cb * cb - cg * cg + 2.0 * ca * cb * cg).sqrt();
    assert!((cell.volume - v_exact).abs() < 1e-11);

    // Verify G * G^-1 = I to machine precision
    for i in 0..3 {
        for j in 0..3 {
            let dot = cell.g[i][0] * cell.g_inv[0][j]
                + cell.g[i][1] * cell.g_inv[1][j]
                + cell.g[i][2] * cell.g_inv[2][j];
            let target = if i == j { 1.0 } else { 0.0 };
            assert!((dot - target).abs() < 1e-13);
        }
    }

    // Verify d(100) = 1 / a*, d(010) = 1 / b*, d(001) = 1 / c*
    assert!((cell.d_spacing(1, 0, 0) - 1.0 / cell.a_star).abs() < 1e-13);
    assert!((cell.d_spacing(0, 1, 0) - 1.0 / cell.b_star).abs() < 1e-13);
    assert!((cell.d_spacing(0, 0, 1) - 1.0 / cell.c_star).abs() < 1e-13);
    // Friedel pair symmetry: d(h,k,l) == d(-h,-k,-l), whereas d(1,1,1) != d(1,-1,1) in triclinic
    assert!((cell.d_spacing(1, 2, -1) - cell.d_spacing(-1, -2, 1)).abs() < 1e-14);
    assert!((cell.d_spacing(1, 1, 1) - cell.d_spacing(1, -1, 1)).abs() > 0.05);
}

#[test]
fn cromer_mann_f0_at_zero_and_brennan_cowan_lookup() {
    // For every neutral element (symbol has no '+' or '-' and is not Hiso/Cval/Sival),
    // Cromer-Mann fit sum(a_i) + c = f0(0) matches Z within <= 0.06 e- (IT Vol. C Table 6.1.1.4).
    let mut neutral_checked = 0usize;
    for entry in IT1992_TABLE {
        if !entry.symbol.contains('+')
            && !entry.symbol.contains('-')
            && !matches!(entry.symbol, "Hiso" | "Cval" | "Sival")
        {
            let f0_0 = entry.f0(0.0);
            let z_f = entry.z as f64;
            assert!(
                (f0_0 - z_f).abs() < 0.06,
                "neutral {} (Z={}): f0(0) = {f0_0:.4}",
                entry.symbol,
                entry.z
            );
            neutral_checked += 1;
        }
    }
    assert!(neutral_checked >= 92, "expected >= 92 neutral elements, got {neutral_checked}");
    // Spot-check Si f0(0) = 13.9976 and Fe at CuKa1 Brennan-Cowan (f' ~ -1.124, f'' ~ 3.148)
    let si = lookup_form_factor("Si").unwrap();
    assert!((si.f0(0.0) - 13.9976).abs() < 1e-4);
    let (fp_fe, fpp_fe) = lookup_brennan_cowan(26, 0).unwrap();
    assert!((fp_fe - (-1.12408)).abs() < 1e-4 && (fpp_fe - 3.14842).abs() < 1e-4);
}

#[test]
fn pseudo_voigt_unit_area_and_profile_synthesis() {
    // Numerical Simpson/trapezoidal integration of unit-area pseudo-Voigt over wide window
    let h = 0.20;
    for &eta in &[0.0, 0.5, 1.0] {
        // Exact FWHM definition: pV(+- H/2) == 0.5 * pV(0)
        let peak0 = pseudo_voigt(0.0, h, eta);
        let half = pseudo_voigt(0.5 * h, h, eta);
        assert!((half - 0.5 * peak0).abs() < 1e-13);

        // Analytical tail-corrected integral over [-L, L] equals 1
        let lim = 400.0 * h;
        let n = 80_000usize;
        let dx = (2.0 * lim) / (n as f64);
        let mut area = 0.0;
        for i in 0..n {
            let x0 = -lim + (i as f64) * dx;
            let x1 = x0 + dx;
            area += 0.5 * (pseudo_voigt(x0, h, eta) + pseudo_voigt(x1, h, eta)) * dx;
        }
        // Lorentzian tail outside [-400H, 400H] is (2/pi)*atan(1/(800)) ~ 7.96e-4 * eta
        let tail = eta * (1.0 - (2.0 / PI) * (2.0 * lim / h).atan());
        assert!((area + tail - 1.0).abs() < 1e-5, "eta={eta}: area={area}, tail={tail}");
    }

    // Pure Gaussian (eta=0) 1D synthesized pattern preserves integrated area = sum(I_rel)
    let res = call(json!({
        "a_angstrom": 5.431109,
        "space_group": "Fd-3m:1",
        "radiation": "CuKa1",
        "two_theta_min_deg": 20.0,
        "two_theta_max_deg": 65.0,
        "synthesize_profile": true,
        "two_theta_step_deg": 0.01,
        "mixing_eta": 0.0,
        "crystallite_size_nm": 25.0,
        "background": 2.5,
        "sites": [{"species": "Si", "x": 0.0, "y": 0.0, "z": 0.0}]
    }));
    let ratio = res["profile_area_to_sum_I_ratio"].as_f64().unwrap();
    assert!((ratio - 1.0).abs() < 1e-4, "Gaussian profile area ratio = {ratio}");
    // Scherrer broadening at 25 nm must visibly widen FWHM beyond Caglioti baseline (~0.09 deg)
    let fwhm_111 = res["peaks"][0]["fwhm_deg"].as_f64().unwrap();
    assert!(fwhm_111 > 0.30, "expected Scherrer-broadened FWHM > 0.30 deg, got {fwhm_111}");
}

#[test]
fn symmetry_orders_custom_ops_monochromator_warnings_and_refusals() {
    // Verify built-in space-group orders against IT Vol. A
    let expected_orders = [
        ("P1", 1), ("P-1", 2), ("P2_1/c", 4), ("C2/m", 8), ("Pnma", 8),
        ("Cmcm", 16), ("P4/mmm", 16), ("I4/mmm", 32), ("I4_1/amd:2", 32),
        ("P-3m1", 12), ("R-3c", 36), ("P6/mmm", 24), ("P6_3/mmc", 24),
        ("Pm-3m", 48), ("Im-3m", 96), ("Fm-3m", 192), ("F-43m", 96),
        ("Fd-3m:1", 192), ("Fd-3m:2", 192),
    ];
    for (name, order) in expected_orders {
        let (ops, _) = space_group_preset(name).unwrap();
        assert_eq!(ops.len(), order, "space group {name}");
    }

    // Custom symmetry_ops matching P-1 produces identical output to preset "P-1"
    let p_inv_preset = call(json!({
        "a_angstrom": 4.2, "b_angstrom": 5.1, "c_angstrom": 6.3,
        "alpha_deg": 85.0, "beta_deg": 95.0, "gamma_deg": 100.0,
        "space_group": "P-1", "two_theta_max_deg": 50.0,
        "sites": [{"species": "Fe", "x": 0.15, "y": 0.25, "z": 0.35}]
    }));
    let p_inv_custom = call(json!({
        "a_angstrom": 4.2, "b_angstrom": 5.1, "c_angstrom": 6.3,
        "alpha_deg": 85.0, "beta_deg": 95.0, "gamma_deg": 100.0,
        "symmetry_ops": [
            {"r": [[1,0,0],[0,1,0],[0,0,1]], "t": [0.0,0.0,0.0]},
            {"r": [[-1,0,0],[0,-1,0],[0,0,-1]], "t": [0.0,0.0,0.0]}
        ],
        "two_theta_max_deg": 50.0,
        "sites": [{"species": "Fe", "x": 0.15, "y": 0.25, "z": 0.35}]
    }));
    assert_eq!(p_inv_preset["expanded_atom_count"], 2);
    assert_eq!(p_inv_custom["expanded_atom_count"], 2);
    assert!((p_inv_preset["first_peak_two_theta_deg"].as_f64().unwrap()
        - p_inv_custom["first_peak_two_theta_deg"].as_f64().unwrap()).abs() < 1e-12);

    // Monochromator polarization matches closed-form ratio at 2theta = 90 deg
    let lp_unpol = lorentz_polarization(PI / 4.0, None);
    let lp_mono = lorentz_polarization(PI / 4.0, Some(26.57));
    let c2m = (26.57 * PI / 180.0).cos();
    let expected_ratio = (1.0 / (1.0 + c2m * c2m)) / 0.5;
    assert!((lp_mono / lp_unpol - expected_ratio).abs() < 1e-12);

    // Warning 1: sin(theta)/lambda > 2.0 A^-1 (short synchrotron wavelength 0.35 A at 2theta_max=130 deg)
    let hi_s = call(json!({
        "a_angstrom": 3.6149, "space_group": "Fm-3m",
        "wavelength_angstrom": 0.35, "two_theta_min_deg": 5.0, "two_theta_max_deg": 130.0,
        "sites": [{"species": "Cu", "x": 0.0, "y": 0.0, "z": 0.0}]
    }));
    let warns = hi_s["warnings"].as_array().unwrap();
    assert!(warns.iter().any(|w| w.as_str().unwrap().contains("2.0 A^-1")));
    assert!(warns.iter().any(|w| w.as_str().unwrap().contains("anomalous")));
    assert_eq!(hi_s["all_ok"], false);

    // Clean refusals: impossible triclinic angles (130, 130, 130), unknown species, bad occupancy, bad 2theta, empty range
    for bad in [
        json!({"a_angstrom": 5.0, "alpha_deg": 130.0, "beta_deg": 130.0, "gamma_deg": 130.0,
               "sites": [{"species": "Si", "x": 0.0, "y": 0.0, "z": 0.0}]}),
        json!({"a_angstrom": 5.0, "sites": [{"species": "Unobtainium", "x": 0.0, "y": 0.0, "z": 0.0}]}),
        json!({"a_angstrom": 5.0, "sites": [{"species": "Si", "x": 0.0, "y": 0.0, "z": 0.0, "occupancy": -0.1}]}),
        json!({"a_angstrom": 5.0, "two_theta_min_deg": 90.0, "two_theta_max_deg": 40.0,
               "sites": [{"species": "Si", "x": 0.0, "y": 0.0, "z": 0.0}]}),
        json!({"a_angstrom": 2.0, "radiation": "CrKa1", "two_theta_min_deg": 10.0, "two_theta_max_deg": 20.0,
               "sites": [{"species": "Cu", "x": 0.0, "y": 0.0, "z": 0.0}]}),
        json!({"a_angstrom": 5.0, "radiation": "CuKa1", "wavelength_angstrom": 1.54,
               "sites": [{"species": "Si", "x": 0.0, "y": 0.0, "z": 0.0}]}),
    ] {
        assert!(dispatch(bad.as_object().unwrap()).is_err(), "expected refusal for {bad}");
    }
}

#[test]
fn cmcm_and_i41amd2_wyckoff_and_absences() {
    let cmcm = call(json!({
        "a_angstrom": 4.0,
        "b_angstrom": 9.0,
        "c_angstrom": 5.0,
        "space_group": "Cmcm",
        "radiation": "CuKa1",
        "two_theta_min_deg": 15.0,
        "two_theta_max_deg": 60.0,
        "sites": [{"species": "Ti", "x": 0.0, "y": 0.14, "z": 0.25}]
    }));
    assert_eq!(cmcm["space_group_order"], 16);
    assert_eq!(cmcm["expanded_atom_count"], 4);
    let cmcm_peaks = cmcm["peaks"].as_array().unwrap();
    assert!(cmcm_peaks.iter().all(|p| p["hkl_label"] != "1 0 1"));
    assert!(cmcm_peaks.iter().any(|p| p["hkl_label"] == "0 2 1"));

    let anatase = call(json!({
        "a_angstrom": 3.785,
        "c_angstrom": 9.514,
        "space_group": "I4_1/amd:2",
        "radiation": "CuKa1",
        "two_theta_min_deg": 15.0,
        "two_theta_max_deg": 80.0,
        "sites": [
            {"species": "Ti", "x": 0.0, "y": 0.75, "z": 0.125},
            {"species": "O", "x": 0.0, "y": 0.25, "z": 0.0831}
        ]
    }));
    assert_eq!(anatase["space_group_order"], 32);
    assert_eq!(anatase["expanded_atom_count"], 12);
    assert_eq!(anatase["strongest_hkl"], "1 0 1");
    assert!(
        (anatase["strongest_two_theta_deg"].as_f64().unwrap() - 25.30).abs() < 0.15,
        "unexpected anatase (101) angle: {}",
        anatase["strongest_two_theta_deg"]
    );
}

#[test]
fn debye_waller_high_angle_no_false_absences() {
    // Cu Fm-3m MoKa1 135-170 deg with B = 6.0 must retain all 4 peaks (N = 91, 96, 99, 100)
    // and match exact closed-form Bragg d, 2theta, multiplicity, and relative intensity.
    let res = call(json!({
        "a_angstrom": 3.6149,
        "space_group": "Fm-3m",
        "radiation": "MoKa1",
        "two_theta_min_deg": 135.0,
        "two_theta_max_deg": 170.0,
        "sites": [{"species": "Cu", "x": 0.0, "y": 0.0, "z": 0.0, "b_iso_angstrom2": 6.0}]
    }));
    let peaks = res["peaks"].as_array().unwrap();
    assert_eq!(peaks.len(), 4, "Cu Fm-3m MoKa1 135-170 deg B=6 must retain all 4 peaks");

    let a = 3.6149f64;
    let lam = 0.709_317_2f64;
    let cu_ff = lookup_form_factor("Cu").unwrap();
    let (fp, fpp) = lookup_brennan_cowan(29, 3).unwrap();
    let expected = [
        (91, 48usize, "9 3 1"),
        (96, 24usize, "8 4 4"),
        (99, 72usize, "9 3 3"),
        (100, 30usize, "10 0 0"),
    ];
    let mut raw_i = Vec::new();
    for &(n, mult, _) in &expected {
        let d = a / (n as f64).sqrt();
        let s = 0.5 / d;
        let th = libm::asin(lam / (2.0 * d));
        let dw = libm::exp(-6.0 * s * s);
        let f_mag = 4.0 * ((cu_ff.f0(s) + fp).powi(2) + fpp * fpp).sqrt() * dw;
        let lp = lorentz_polarization(th, None);
        raw_i.push((mult as f64) * f_mag * f_mag * lp);
    }
    let i_max = raw_i.iter().copied().fold(0.0f64, f64::max);
    for ((p, &(n, mult, label)), &iraw) in peaks.iter().zip(expected.iter()).zip(raw_i.iter()) {
        let d_want = a / (n as f64).sqrt();
        let t2_want = 2.0 * libm::asin(lam / (2.0 * d_want)) * (180.0 / PI);
        let irel_want = 100.0 * iraw / i_max;
        assert_eq!(p["hkl_label"], label);
        assert_eq!(p["multiplicity"], mult);
        assert!((p["d_angstrom"].as_f64().unwrap() - d_want).abs() < 1e-10);
        assert!((p["two_theta_deg"].as_f64().unwrap() - t2_want).abs() < 1e-8);
        assert!((p["intensity_rel"].as_f64().unwrap() - irel_want).abs() < 1e-7);
    }

    // Cu Fm-3m MoKa1 10-170 deg retains all 35 peaks at B=0, B=6, and B=10 (with min_rel_intensity=0).
    let ref_b0 = call(json!({
        "a_angstrom": 3.6149,
        "space_group": "Fm-3m",
        "radiation": "MoKa1",
        "two_theta_min_deg": 10.0,
        "two_theta_max_deg": 170.0,
        "min_rel_intensity": 0.0,
        "sites": [{"species": "Cu", "x": 0.0, "y": 0.0, "z": 0.0, "b_iso_angstrom2": 0.0}]
    }));
    assert_eq!(ref_b0["n_peaks"], 35);
    let abs_b0 = ref_b0["n_systematic_absences"].as_u64().unwrap();
    for b_iso in [6.0, 10.0] {
        let r = call(json!({
            "a_angstrom": 3.6149,
            "space_group": "Fm-3m",
            "radiation": "MoKa1",
            "two_theta_min_deg": 10.0,
            "two_theta_max_deg": 170.0,
            "min_rel_intensity": 0.0,
            "sites": [{"species": "Cu", "x": 0.0, "y": 0.0, "z": 0.0, "b_iso_angstrom2": b_iso}]
        }));
        assert_eq!(r["n_peaks"], 35, "Cu MoKa1 10-170 deg at B={b_iso} must retain all 35 peaks");
        assert_eq!(
            r["n_systematic_absences"].as_u64().unwrap(),
            abs_b0,
            "B={b_iso} must not create false systematic absences"
        );
    }
}

#[test]
fn wyckoff_cif_rounded_snapping_and_close_contacts() {
    // CIF-rounded Zn in P6_3/mmc at (0.333, 0.667, 0.25) must snap to 2 atoms at (1/3, 2/3, 1/4)
    // with exact |F002| = 2 * f0_Zn(1/c) ~ 48.3850 and emit a clear snapping warning.
    let zn_rounded = call(json!({
        "a_angstrom": 2.6649,
        "b_angstrom": 2.6649,
        "c_angstrom": 4.9468,
        "alpha_deg": 90.0,
        "beta_deg": 90.0,
        "gamma_deg": 120.0,
        "space_group": "P6_3/mmc",
        "radiation": "CuKa1",
        "anomalous_dispersion": "none",
        "two_theta_min_deg": 15.0,
        "two_theta_max_deg": 50.0,
        "sites": [{"species": "Zn", "x": 0.333, "y": 0.667, "z": 0.25}]
    }));
    assert_eq!(zn_rounded["expanded_atom_count"], 2);
    let zn_ff = lookup_form_factor("Zn").unwrap();
    let p002 = find_peak(&zn_rounded, "0 0 2");
    let expected_f002 = 2.0 * zn_ff.f0(1.0 / 4.9468);
    assert!(
        (p002["f_hkl_mag"].as_f64().unwrap() - expected_f002).abs() < 1e-8,
        "expected |F002|={expected_f002}, got {}",
        p002["f_hkl_mag"]
    );
    let warns = zn_rounded["warnings"].as_array().unwrap();
    assert!(
        warns.iter().any(|w| {
            let s = w.as_str().unwrap();
            s.contains("sites[0]") && s.contains("snapped")
        }),
        "expected Wyckoff snapping warning, got {warns:?}"
    );
    assert_eq!(zn_rounded["all_ok"], false);

    // Distinct images in [0.005, 0.01) fractional separation (e.g. (0.330, 0.670, 0.25), sep = 0.006)
    // must NOT silently snap, and must emit a loud close-contact warning.
    let zn_distorted = call(json!({
        "a_angstrom": 2.6649,
        "b_angstrom": 2.6649,
        "c_angstrom": 4.9468,
        "alpha_deg": 90.0,
        "beta_deg": 90.0,
        "gamma_deg": 120.0,
        "space_group": "P6_3/mmc",
        "radiation": "CuKa1",
        "two_theta_min_deg": 15.0,
        "two_theta_max_deg": 50.0,
        "sites": [{"species": "Zn", "x": 0.330, "y": 0.670, "z": 0.25}]
    }));
    assert_eq!(zn_distorted["expanded_atom_count"], 6);
    let d_warns = zn_distorted["warnings"].as_array().unwrap();
    assert!(
        d_warns.iter().any(|w| w.as_str().unwrap().contains("CLOSE CONTACT WARNING")),
        "expected loud close-contact warning, got {d_warns:?}"
    );

    // Two different asymmetric-unit sites overlapping closer than 0.5 A must emit a close-contact warning.
    let clash = call(json!({
        "a_angstrom": 5.6402,
        "space_group": "Fm-3m",
        "radiation": "CuKa1",
        "two_theta_min_deg": 20.0,
        "two_theta_max_deg": 40.0,
        "sites": [
            {"species": "Na+", "x": 0.0, "y": 0.0, "z": 0.0},
            {"species": "Cl-", "x": 0.02, "y": 0.0, "z": 0.0}
        ]
    }));
    let c_warns = clash["warnings"].as_array().unwrap();
    assert!(
        c_warns.iter().any(|w| w.as_str().unwrap().contains("CLOSE CONTACT WARNING") && w.as_str().unwrap().contains("overlap")),
        "expected cross-site close-contact warning, got {c_warns:?}"
    );

    // Valid substitutional solid solution (0.5 Fe + 0.5 Ni at exact same position) must NOT trigger close-contact warning.
    let alloy = call(json!({
        "a_angstrom": 3.59,
        "space_group": "Fm-3m",
        "radiation": "CuKa1",
        "two_theta_min_deg": 35.0,
        "two_theta_max_deg": 55.0,
        "sites": [
            {"species": "Fe", "x": 0.0, "y": 0.0, "z": 0.0, "occupancy": 0.5},
            {"species": "Ni", "x": 0.0, "y": 0.0, "z": 0.0, "occupancy": 0.5}
        ]
    }));
    assert_eq!(alloy["n_warnings"], 0);
}

#[test]
fn fd3m_origin_choice_and_crystal_system_tolerance_warnings() {
    // 1. (0,0,0) under Fd-3m:2 is Wyckoff 16c (16 atoms), not diamond 8a -> must warn.
    let fd2_zero = call(json!({
        "a_angstrom": 5.431109,
        "space_group": "Fd-3m:2",
        "radiation": "CuKa1",
        "two_theta_min_deg": 20.0,
        "two_theta_max_deg": 60.0,
        "sites": [{"species": "Si", "x": 0.0, "y": 0.0, "z": 0.0}]
    }));
    assert_eq!(fd2_zero["expanded_atom_count"], 16);
    assert!(fd2_zero["warnings"]
        .as_array()
        .unwrap()
        .iter()
        .any(|w| w.as_str().unwrap().contains("Wyckoff 16c") && w.as_str().unwrap().contains("Fd-3m:2")));

    // 2. (1/8,1/8,1/8) under Fd-3m:1 is Wyckoff 16c (16 atoms), not diamond 8a -> must warn.
    let fd1_eighth = call(json!({
        "a_angstrom": 5.431109,
        "space_group": "Fd-3m:1",
        "radiation": "CuKa1",
        "two_theta_min_deg": 20.0,
        "two_theta_max_deg": 60.0,
        "sites": [{"species": "Si", "x": 0.125, "y": 0.125, "z": 0.125}]
    }));
    assert_eq!(fd1_eighth["expanded_atom_count"], 16);
    assert!(fd1_eighth["warnings"]
        .as_array()
        .unwrap()
        .iter()
        .any(|w| w.as_str().unwrap().contains("Wyckoff 16c") && w.as_str().unwrap().contains("Fd-3m:1")));

    // 3. gamma = 120.0005 deg in hexagonal P6_3/mmc (> 1e-6, within 1e-3 refusal tol) must warn cleanly.
    let hex_dev = call(json!({
        "a_angstrom": 2.6649,
        "b_angstrom": 2.6649,
        "c_angstrom": 4.9468,
        "alpha_deg": 90.0,
        "beta_deg": 90.0,
        "gamma_deg": 120.0005,
        "space_group": "P6_3/mmc",
        "radiation": "CuKa1",
        "two_theta_min_deg": 15.0,
        "two_theta_max_deg": 50.0,
        "sites": [{"species": "Zn", "x": 1.0 / 3.0, "y": 2.0 / 3.0, "z": 0.25}]
    }));
    assert!(hex_dev["warnings"]
        .as_array()
        .unwrap()
        .iter()
        .any(|w| w.as_str().unwrap().contains("deviate from exact") && w.as_str().unwrap().contains("gamma")));

    // Gross violation (gamma = 120.01 deg) still refuses cleanly.
    let hex_bad = json!({
        "a_angstrom": 2.6649,
        "b_angstrom": 2.6649,
        "c_angstrom": 4.9468,
        "alpha_deg": 90.0,
        "beta_deg": 90.0,
        "gamma_deg": 120.01,
        "space_group": "P6_3/mmc",
        "radiation": "CuKa1",
        "sites": [{"species": "Zn", "x": 1.0 / 3.0, "y": 2.0 / 3.0, "z": 0.25}]
    });
    assert!(dispatch(hex_bad.as_object().unwrap()).is_err());

    // 4. Accidental degeneracy merging: Si (333) + (511) -> single merged peak "5 1 1" with m = 32.
    let si = call(json!({
        "a_angstrom": 5.431109,
        "space_group": "Fd-3m:1",
        "radiation": "CuKa1",
        "two_theta_min_deg": 90.0,
        "two_theta_max_deg": 100.0,
        "sites": [{"species": "Si", "x": 0.0, "y": 0.0, "z": 0.0}]
    }));
    let p511 = find_peak(&si, "5 1 1");
    assert_eq!(p511["multiplicity"], 32);

    // 5. Non-Cu Kb line (MoKb) falls back to (0, 0) anomalous dispersion with a warning.
    let mokb = call(json!({
        "a_angstrom": 3.6149,
        "space_group": "Fm-3m",
        "radiation": "MoKb",
        "two_theta_min_deg": 15.0,
        "two_theta_max_deg": 40.0,
        "sites": [{"species": "Cu", "x": 0.0, "y": 0.0, "z": 0.0}]
    }));
    assert!(mokb["warnings"]
        .as_array()
        .unwrap()
        .iter()
        .any(|w| w.as_str().unwrap().contains("Brennan-Cowan")));

    // 6. Hexagonal reciprocal metric tensor off-diagonals must be exact +0.0 (no -0.0).
    let hex_cell = UnitCell::new(4.759355, 4.759355, 12.99231, 90.0, 90.0, 120.0).unwrap();
    assert_eq!(hex_cell.g_inv[0][2], 0.0);
    assert!(hex_cell.g_inv[0][2].is_sign_positive());
    assert_eq!(hex_cell.g_inv[1][2], 0.0);
    assert!(hex_cell.g_inv[1][2].is_sign_positive());
}

