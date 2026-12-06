//! Core kinematical X-ray powder diffraction (XRD) solver.
//!
//! Computes Bragg positions, complex structure factors, exact multiplicities,
//! Bragg-Brentano Lorentz-polarization factors, relative intensities, and
//! optional pseudo-Voigt 1D powder patterns from general triclinic-to-cubic
//! unit cells and space-group symmetry.

use crate::constants::{lookup_radiation, match_bc_anode_by_wavelength};
use crate::form_factors::{lookup_brennan_cowan, lookup_form_factor, FormFactorEntry};
use crate::lattice::UnitCell;
use crate::symmetry::{
    expand_orbit, periodic_cheb, space_group_preset, validate_cell_for_system, validate_sym_ops,
    SymOp,
};
use serde_json::{json, Map, Value};
use std::f64::consts::{LN_2, PI};

/// Structured refusal returned to the Invntr kernel via `result.json`.
#[derive(Clone, Debug)]
pub struct Refusal {
    pub error: String,
    pub hint: Option<String>,
}

impl Refusal {
    pub fn new(error: impl Into<String>, hint: Option<&str>) -> Self {
        Refusal {
            error: error.into(),
            hint: hint.map(String::from),
        }
    }
}

/// Expanded asymmetric-unit site ready for structure-factor summation.
struct ExpandedSite {
    form_factor: &'static FormFactorEntry,
    occupancy: f64,
    b_iso: f64,
    f_prime: f64,
    f_double_prime: f64,
    positions: Vec<[f64; 3]>,
}

/// Single allowed Bragg reflection before d-spacing merging.
struct RawReflection {
    h: i32,
    k: i32,
    l: i32,
    d: f64,
    two_theta_deg: f64,
    f_sq: f64,
}

/// Merged powder diffraction peak.
struct MergedPeak {
    h: i32,
    k: i32,
    l: i32,
    d: f64,
    q: f64,
    s: f64,
    two_theta_deg: f64,
    multiplicity: usize,
    f_hkl_mag: f64,
    f_hkl_sq_sum: f64,
    lp_factor: f64,
    intensity_raw: f64,
    intensity_rel: f64,
    fwhm_deg: f64,
}

fn req_f64(inputs: &Map<String, Value>, key: &str) -> Result<f64, Refusal> {
    let val = inputs.get(key).ok_or_else(|| {
        Refusal::new(
            format!("missing required input '{key}'"),
            Some("supply all required crystal and scan parameters"),
        )
    })?;
    let x = val.as_f64().ok_or_else(|| {
        Refusal::new(format!("input '{key}' must be a finite number"), None)
    })?;
    if !x.is_finite() {
        return Err(Refusal::new(
            format!("input '{key}' must be finite"),
            None,
        ));
    }
    Ok(x)
}

fn opt_f64(inputs: &Map<String, Value>, key: &str) -> Result<Option<f64>, Refusal> {
    match inputs.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => {
            let x = v.as_f64().ok_or_else(|| {
                Refusal::new(format!("input '{key}' must be a finite number"), None)
            })?;
            if !x.is_finite() {
                return Err(Refusal::new(
                    format!("input '{key}' must be finite"),
                    None,
                ));
            }
            Ok(Some(x))
        }
    }
}

fn opt_bool(inputs: &Map<String, Value>, key: &str, default: bool) -> Result<bool, Refusal> {
    match inputs.get(key) {
        None | Some(Value::Null) => Ok(default),
        Some(v) => v.as_bool().ok_or_else(|| {
            Refusal::new(format!("input '{key}' must be a boolean"), None)
        }),
    }
}

fn opt_str<'a>(inputs: &'a Map<String, Value>, key: &str) -> Result<Option<&'a str>, Refusal> {
    match inputs.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v
            .as_str()
            .map(Some)
            .ok_or_else(|| Refusal::new(format!("input '{key}' must be a string"), None)),
    }
}

fn parse_sym_ops(val: &Value) -> Result<Vec<SymOp>, Refusal> {
    let arr = val.as_array().ok_or_else(|| {
        Refusal::new(
            "symmetry_ops must be an array of {r: [[i32;3];3], t: [f64;3]} objects",
            None,
        )
    })?;
    let mut ops = Vec::with_capacity(arr.len());
    for (idx, item) in arr.iter().enumerate() {
        let obj = item.as_object().ok_or_else(|| {
            Refusal::new(format!("symmetry_ops[{idx}] must be an object"), None)
        })?;
        let r_arr = obj.get("r").and_then(Value::as_array).ok_or_else(|| {
            Refusal::new(
                format!("symmetry_ops[{idx}].r must be a 3x3 integer matrix"),
                None,
            )
        })?;
        if r_arr.len() != 3 {
            return Err(Refusal::new(
                format!("symmetry_ops[{idx}].r must have 3 rows"),
                None,
            ));
        }
        let mut r = [[0i32; 3]; 3];
        for (ri, row_v) in r_arr.iter().enumerate() {
            let row = row_v.as_array().ok_or_else(|| {
                Refusal::new(
                    format!("symmetry_ops[{idx}].r[{ri}] must be an array of 3 integers"),
                    None,
                )
            })?;
            if row.len() != 3 {
                return Err(Refusal::new(
                    format!("symmetry_ops[{idx}].r[{ri}] must have 3 entries"),
                    None,
                ));
            }
            for (ci, cv) in row.iter().enumerate() {
                let iv = cv.as_i64().ok_or_else(|| {
                    Refusal::new(
                        format!("symmetry_ops[{idx}].r[{ri}][{ci}] must be an integer"),
                        None,
                    )
                })?;
                if !(-2..=2).contains(&iv) {
                    return Err(Refusal::new(
                        format!("symmetry_ops[{idx}].r[{ri}][{ci}] = {iv} outside valid crystallographic range"),
                        None,
                    ));
                }
                r[ri][ci] = iv as i32;
            }
        }
        let t_arr = obj.get("t").and_then(Value::as_array).ok_or_else(|| {
            Refusal::new(
                format!("symmetry_ops[{idx}].t must be a 3-element translation vector"),
                None,
            )
        })?;
        if t_arr.len() != 3 {
            return Err(Refusal::new(
                format!("symmetry_ops[{idx}].t must have 3 elements"),
                None,
            ));
        }
        let mut t = [0.0f64; 3];
        for (ti, tv) in t_arr.iter().enumerate() {
            let fv = tv.as_f64().ok_or_else(|| {
                Refusal::new(
                    format!("symmetry_ops[{idx}].t[{ti}] must be a number"),
                    None,
                )
            })?;
            t[ti] = fv;
        }
        ops.push(SymOp { r, t });
    }
    validate_sym_ops(&ops).map_err(|e| Refusal::new(e, None))?;
    Ok(ops)
}

/// Normalized unit-area pseudo-Voigt profile pV(delta; fwhm, eta).
///
/// Satisfies:
///   integral_{-inf}^{+inf} pV(delta; H, eta) d(delta) = 1
///   pV(+- H/2; H, eta) = 0.5 * pV(0; H, eta)
#[inline]
pub fn pseudo_voigt(delta: f64, fwhm: f64, eta: f64) -> f64 {
    let inv_h = 1.0 / fwhm;
    let u = delta * inv_h;
    let u2 = u * u;
    let gauss = (2.0 * (LN_2 / PI).sqrt() * inv_h) * libm::exp(-4.0 * LN_2 * u2);
    let lorentz = (2.0 / (PI * fwhm)) / (1.0 + 4.0 * u2);
    eta * lorentz + (1.0 - eta) * gauss
}

/// Bragg-Brentano Lorentz-polarization factor LP(theta).
///
/// Unpolarized: P(theta) = (1 + cos^2(2*theta)) / 2
/// Monochromated (2*theta_m): P(theta) = (1 + cos^2(2*theta_m) cos^2(2*theta)) / (1 + cos^2(2*theta_m))
/// Lorentz: L(theta) = 1 / (sin^2(theta) cos(theta))
#[inline]
pub fn lorentz_polarization(theta_rad: f64, mono_two_theta_deg: Option<f64>) -> f64 {
    let sin_t = libm::sin(theta_rad);
    let cos_t = libm::cos(theta_rad);
    let cos_2t = libm::cos(2.0 * theta_rad);
    let c2t_sq = cos_2t * cos_2t;
    let pol = match mono_two_theta_deg {
        None => 0.5 * (1.0 + c2t_sq),
        Some(m_deg) => {
            let c2tm = libm::cos(m_deg * PI / 180.0);
            let c2tm_sq = c2tm * c2tm;
            (1.0 + c2tm_sq * c2t_sq) / (1.0 + c2tm_sq)
        }
    };
    pol / (sin_t * sin_t * cos_t)
}

/// Canonical Miller-index preference key so symmetry-equivalent reflections select a clean,
/// standard representative (all non-negative first, then largest (h, k, l) lexicographically).
fn canonical_hkl_key(h: i32, k: i32, l: i32) -> (u8, i32, i32, i32) {
    let nonneg_count = u8::from(h >= 0) + u8::from(k >= 0) + u8::from(l >= 0);
    (nonneg_count, h, k, l)
}

/// Main dispatch entry point called by `main.rs` and unit tests.
pub fn dispatch(inputs: &Map<String, Value>) -> Result<Map<String, Value>, Refusal> {
    let mut warnings: Vec<String> = Vec::new();

    // 1. Unit cell parameters
    let a = req_f64(inputs, "a_angstrom")?;
    let b = opt_f64(inputs, "b_angstrom")?.unwrap_or(a);
    let c = opt_f64(inputs, "c_angstrom")?.unwrap_or(a);
    let alpha = opt_f64(inputs, "alpha_deg")?.unwrap_or(90.0);
    let beta = opt_f64(inputs, "beta_deg")?.unwrap_or(90.0);
    let gamma = opt_f64(inputs, "gamma_deg")?.unwrap_or(90.0);

    let cell = UnitCell::new(a, b, c, alpha, beta, gamma).map_err(|e| {
        Refusal::new(
            e,
            Some("check that a, b, c > 0 and angles yield a positive-definite metric tensor G"),
        )
    })?;

    // 2. Space-group symmetry
    let sg_name = opt_str(inputs, "space_group")?;
    let sym_ops_val = inputs.get("symmetry_ops").filter(|v| !v.is_null());
    if sg_name.is_some() && sym_ops_val.is_some() {
        return Err(Refusal::new(
            "provide either 'space_group' or 'symmetry_ops', not both",
            Some("omit one of the two symmetry inputs to avoid ambiguity"),
        ));
    }
    let (ops, sg_label) = if let Some(raw_ops) = sym_ops_val {
        (parse_sym_ops(raw_ops)?, "custom".to_string())
    } else {
        let name = sg_name.unwrap_or("P1");
        let (ops, sys) = space_group_preset(name).map_err(|e| {
            Refusal::new(
                e,
                Some("choose a supported space_group preset or supply explicit symmetry_ops"),
            )
        })?;
        let cell_warnings =
            validate_cell_for_system(sys, a, b, c, alpha, beta, gamma).map_err(|e| {
                Refusal::new(
                    e,
                    Some("ensure unit-cell lengths and angles satisfy the space group's crystal system constraints"),
                )
            })?;
        warnings.extend(cell_warnings);
        (ops, name.to_string())
    };

    let site_merge_tol = opt_f64(inputs, "site_merge_tol")?.unwrap_or(1e-4);
    if !(1e-7..=1e-2).contains(&site_merge_tol) {
        return Err(Refusal::new(
            format!("site_merge_tol = {site_merge_tol} must lie in [1e-7, 1e-2]"),
            None,
        ));
    }

    // 3. Wavelength & radiation preset
    let rad_name = opt_str(inputs, "radiation")?;
    let custom_wl = opt_f64(inputs, "wavelength_angstrom")?;
    if rad_name.is_some() && custom_wl.is_some() {
        return Err(Refusal::new(
            "provide either 'radiation' or 'wavelength_angstrom', not both",
            Some("omit 'radiation' when specifying a custom 'wavelength_angstrom'"),
        ));
    }
    let (wavelength, radiation_used, bc_anode_idx) = if let Some(wl) = custom_wl {
        if !(0.05..=10.0).contains(&wl) {
            return Err(Refusal::new(
                format!("wavelength_angstrom = {wl} must lie in [0.05, 10.0] A"),
                None,
            ));
        }
        (wl, "custom".to_string(), match_bc_anode_by_wavelength(wl))
    } else {
        let name = rad_name.unwrap_or("CuKa1");
        let line = lookup_radiation(name).ok_or_else(|| {
            Refusal::new(
                format!("unknown radiation preset '{name}'"),
                Some("use CuKa1, CuKa2, CuKa_avg, CuKb, MoKa1, CoKa1, FeKa1, CrKa1, AgKa1, or supply wavelength_angstrom"),
            )
        })?;
        (line.wavelength_angstrom, line.name.to_string(), line.bc_anode_idx)
    };

    let anomalous_mode = opt_str(inputs, "anomalous_dispersion")?.unwrap_or("brennan_cowan");
    if anomalous_mode != "none" && anomalous_mode != "brennan_cowan" {
        return Err(Refusal::new(
            format!("unknown anomalous_dispersion mode '{anomalous_mode}' (expected 'none' or 'brennan_cowan')"),
            None,
        ));
    }

    let mono_two_theta = opt_f64(inputs, "monochromator_two_theta_deg")?;
    if let Some(m2t) = mono_two_theta {
        if !(0.0..=175.0).contains(&m2t) {
            return Err(Refusal::new(
                format!("monochromator_two_theta_deg = {m2t} must lie in [0, 175] deg"),
                None,
            ));
        }
    }

    // 4. Parse & expand atomic sites
    let sites_arr = inputs
        .get("sites")
        .and_then(Value::as_array)
        .ok_or_else(|| {
            Refusal::new(
                "missing or invalid required input 'sites' (must be a non-empty array of site objects)",
                Some("provide at least one atomic site: [{\"species\": \"Si\", \"x\": 0, \"y\": 0, \"z\": 0}]"),
            )
        })?;
    if sites_arr.is_empty() {
        return Err(Refusal::new(
            "'sites' must contain at least one atomic site",
            None,
        ));
    }

    let mut expanded_sites: Vec<ExpandedSite> = Vec::with_capacity(sites_arr.len());
    let mut expanded_atom_count: usize = 0;
    let mut any_anomalous_defaulted_zero = false;
    let mut any_bc_missing = false;
    let mut total_occupancy = 0.0f64;

    for (idx, site_v) in sites_arr.iter().enumerate() {
        let obj = site_v.as_object().ok_or_else(|| {
            Refusal::new(format!("sites[{idx}] must be an object"), None)
        })?;
        let species = obj
            .get("species")
            .and_then(Value::as_str)
            .ok_or_else(|| {
                Refusal::new(format!("sites[{idx}].species must be a string"), None)
            })?;
        let ff = lookup_form_factor(species).ok_or_else(|| {
            Refusal::new(
                format!("unknown scatterer species '{species}' at sites[{idx}]"),
                Some("use neutral element symbols (e.g. 'Si', 'Al', 'O', 'Fe', 'Cu') or IT1992 ion labels (e.g. 'Al3+', 'O2-', 'Na1+', 'Cl1-')"),
            )
        })?;
        let x = req_f64(obj, "x")?;
        let y = req_f64(obj, "y")?;
        let z = req_f64(obj, "z")?;
        let occupancy = opt_f64(obj, "occupancy")?.unwrap_or(1.0);
        if !(0.0..=1.0).contains(&occupancy) {
            return Err(Refusal::new(
                format!("sites[{idx}].occupancy = {occupancy} must lie in [0, 1]"),
                None,
            ));
        }
        let b_iso = opt_f64(obj, "b_iso_angstrom2")?.unwrap_or(0.0);
        if !(0.0..=50.0).contains(&b_iso) {
            return Err(Refusal::new(
                format!("sites[{idx}].b_iso_angstrom2 = {b_iso} must lie in [0, 50] A^2"),
                None,
            ));
        }

        let user_fp = opt_f64(obj, "f_prime")?;
        let user_fpp = opt_f64(obj, "f_double_prime")?;
        if let Some(fpp) = user_fpp {
            if fpp < 0.0 {
                return Err(Refusal::new(
                    format!("sites[{idx}].f_double_prime = {fpp} must be non-negative"),
                    None,
                ));
            }
        }

        let (f_prime, f_double_prime) = match (user_fp, user_fpp) {
            (Some(fp), Some(fpp)) => (fp, fpp),
            (Some(fp), None) => {
                any_anomalous_defaulted_zero = true;
                (fp, 0.0)
            }
            (None, Some(fpp)) => {
                any_anomalous_defaulted_zero = true;
                (0.0, fpp)
            }
            (None, None) => {
                if anomalous_mode == "brennan_cowan" {
                    if let Some(anode) = bc_anode_idx {
                        if let Some(pair) = lookup_brennan_cowan(ff.z, anode) {
                            pair
                        } else {
                            any_bc_missing = true;
                            (0.0, 0.0)
                        }
                    } else {
                        any_bc_missing = true;
                        (0.0, 0.0)
                    }
                } else {
                    any_anomalous_defaulted_zero = true;
                    (0.0, 0.0)
                }
            }
        };

        let orbit = expand_orbit([x, y, z], &ops, site_merge_tol);
        if let Some((max_diam, unmerged_count, rep)) = orbit.snapped_cluster {
            warnings.push(format!(
                "sites[{idx}] ({species} at ({x:.6}, {y:.6}, {z:.6})): symmetry images formed tight clusters (max fractional separation {max_diam:.5} > site_merge_tol={site_merge_tol:.1e}, < 0.005); snapped each cluster to its periodic Wyckoff centroid (e.g. ({:.6}, {:.6}, {:.6})), yielding {} atoms instead of {}",
                rep[0],
                rep[1],
                rep[2],
                orbit.positions.len(),
                unmerged_count
            ));
        }
        if let Some((min_sep, max_diam)) = orbit.close_images {
            warnings.push(format!(
                "CLOSE CONTACT WARNING: sites[{idx}] ({species} at ({x:.6}, {y:.6}, {z:.6})) produced distinct symmetry images within [0.005, 0.01) fractional separation (min separation {min_sep:.5}, cluster diameter {max_diam:.5}); check for rounded or distorted special-position coordinates"
            ));
        }
        if sg_label == "Fd-3m:2"
            && orbit
                .positions
                .iter()
                .any(|p| periodic_cheb(*p, [0.0, 0.0, 0.0]) < 1e-4)
        {
            warnings.push(format!(
                "sites[{idx}] ({species}) lies on Wyckoff 16c (0, 0, 0) under Fd-3m:2 (origin choice 2 at -3m), generating {} atoms/cell; if you intended the 8-atom diamond 8a site, use (1/8, 1/8, 1/8) under Fd-3m:2 or switch to Fd-3m:1",
                orbit.positions.len()
            ));
        } else if sg_label == "Fd-3m:1"
            && orbit
                .positions
                .iter()
                .any(|p| periodic_cheb(*p, [0.125, 0.125, 0.125]) < 1e-4)
        {
            warnings.push(format!(
                "sites[{idx}] ({species}) lies on Wyckoff 16c (1/8, 1/8, 1/8) under Fd-3m:1 (origin choice 1 at -43m), generating {} atoms/cell; if you intended the 8-atom diamond 8a site, use (0, 0, 0) under Fd-3m:1 or switch to Fd-3m:2",
                orbit.positions.len()
            ));
        }

        let positions = orbit.positions;
        expanded_atom_count += positions.len();
        total_occupancy += occupancy * (positions.len() as f64);
        expanded_sites.push(ExpandedSite {
            form_factor: ff,
            occupancy,
            b_iso,
            f_prime,
            f_double_prime,
            positions,
        });
    }

    if total_occupancy <= 0.0 {
        return Err(Refusal::new(
            "total atomic occupancy across all sites is zero; cannot compute structure factors",
            Some("set occupancy > 0 for at least one site"),
        ));
    }

    // Check for unphysical interatomic close contacts (< 0.5 A) within or between sites
    const CLOSE_CONTACT_ANGSTROM: f64 = 0.5;
    let check_all_pairs = expanded_atom_count <= 2000;
    for i in 0..expanded_sites.len() {
        let si = &expanded_sites[i];
        let mut min_self_d = f64::INFINITY;
        let a_limit = if check_all_pairs {
            si.positions.len()
        } else {
            si.positions.len().min(1)
        };
        for a in 0..a_limit {
            for b in (a + 1)..si.positions.len() {
                let d = cell.min_periodic_distance(si.positions[a], si.positions[b]);
                if d < min_self_d {
                    min_self_d = d;
                }
            }
        }
        if min_self_d < CLOSE_CONTACT_ANGSTROM {
            warnings.push(format!(
                "CLOSE CONTACT WARNING: sites[{i}] ({}) has distinct symmetry images separated by {min_self_d:.4} A (< {CLOSE_CONTACT_ANGSTROM} A); verify coordinates and space-group setting",
                si.form_factor.symbol
            ));
        }

        for j in (i + 1)..expanded_sites.len() {
            let sj = &expanded_sites[j];
            let mut min_ij_d = f64::INFINITY;
            let pa_limit = if check_all_pairs {
                si.positions.len()
            } else {
                si.positions.len().min(1)
            };
            for pa in &si.positions[..pa_limit] {
                for pb in &sj.positions {
                    let d = cell.min_periodic_distance(*pa, *pb);
                    if d < min_ij_d {
                        min_ij_d = d;
                    }
                }
            }
            if min_ij_d < CLOSE_CONTACT_ANGSTROM {
                let is_valid_cooccupied =
                    min_ij_d < 1e-4 && (si.occupancy + sj.occupancy) <= 1.0 + 1e-6;
                if !is_valid_cooccupied {
                    warnings.push(format!(
                        "CLOSE CONTACT WARNING: sites[{i}] ({}) and sites[{j}] ({}) overlap at {min_ij_d:.4} A (< {CLOSE_CONTACT_ANGSTROM} A, combined occupancy {:.3}); verify asymmetric-unit coordinates",
                        si.form_factor.symbol,
                        sj.form_factor.symbol,
                        si.occupancy + sj.occupancy
                    ));
                }
            }
        }
    }

    if any_anomalous_defaulted_zero {
        warnings.push(
            "anomalous dispersion (f', f'') not supplied for one or more sites and defaulted to (0, 0); supply per-site f_prime/f_double_prime or set anomalous_dispersion='brennan_cowan' for absorption-edge accuracy".into(),
        );
    }
    if any_bc_missing {
        warnings.push(
            "Brennan-Cowan anomalous dispersion unavailable for this wavelength (e.g. non-Cu Kb or unmatched custom wavelength) or atomic number (Z > 92); defaulted to (0, 0) for affected sites".into(),
        );
    }

    // 5. Angular range & peak/profile controls
    let two_theta_min = opt_f64(inputs, "two_theta_min_deg")?.unwrap_or(10.0);
    let two_theta_max = opt_f64(inputs, "two_theta_max_deg")?.unwrap_or(140.0);
    if !(0.5..=175.0).contains(&two_theta_min) || !(1.0..=179.0).contains(&two_theta_max) {
        return Err(Refusal::new(
            format!("2theta range [{two_theta_min}, {two_theta_max}] deg out of valid bounds"),
            Some("use two_theta_min_deg in [0.5, 175] and two_theta_max_deg in [1.0, 179]"),
        ));
    }
    if two_theta_min >= two_theta_max {
        return Err(Refusal::new(
            format!("invalid 2theta range: two_theta_min_deg ({two_theta_min}) >= two_theta_max_deg ({two_theta_max})"),
            Some("ensure two_theta_min_deg < two_theta_max_deg"),
        ));
    }

    let d_merge_rel_tol = opt_f64(inputs, "d_merge_rel_tol")?.unwrap_or(1e-5);
    if !(1e-9..=1e-2).contains(&d_merge_rel_tol) {
        return Err(Refusal::new(
            format!("d_merge_rel_tol = {d_merge_rel_tol} must lie in [1e-9, 1e-2]"),
            None,
        ));
    }
    let min_rel_intensity = opt_f64(inputs, "min_rel_intensity")?.unwrap_or(1e-4);
    if !(0.0..=50.0).contains(&min_rel_intensity) {
        return Err(Refusal::new(
            format!("min_rel_intensity = {min_rel_intensity} must lie in [0, 50]"),
            None,
        ));
    }

    let synthesize_profile = opt_bool(inputs, "synthesize_profile", false)?;
    let two_theta_step = opt_f64(inputs, "two_theta_step_deg")?.unwrap_or(0.05);
    if !(0.002..=1.0).contains(&two_theta_step) {
        return Err(Refusal::new(
            format!("two_theta_step_deg = {two_theta_step} must lie in [0.002, 1.0] deg"),
            None,
        ));
    }
    let cag_u = opt_f64(inputs, "caglioti_u_deg2")?.unwrap_or(0.004);
    let cag_v = opt_f64(inputs, "caglioti_v_deg2")?.unwrap_or(-0.002);
    let cag_w = opt_f64(inputs, "caglioti_w_deg2")?.unwrap_or(0.008);
    let mixing_eta = opt_f64(inputs, "mixing_eta")?.unwrap_or(0.5);
    if !(0.0..=1.0).contains(&mixing_eta) {
        return Err(Refusal::new(
            format!("mixing_eta = {mixing_eta} must lie in [0, 1]"),
            None,
        ));
    }
    let crystallite_size_nm = opt_f64(inputs, "crystallite_size_nm")?;
    if let Some(size_nm) = crystallite_size_nm {
        if size_nm < 1.0 {
            return Err(Refusal::new(
                format!("crystallite_size_nm = {size_nm} must be >= 1.0 nm"),
                None,
            ));
        }
    }
    let scherrer_k = opt_f64(inputs, "scherrer_k")?.unwrap_or(0.9);
    if !(0.5..=1.5).contains(&scherrer_k) {
        return Err(Refusal::new(
            format!("scherrer_k = {scherrer_k} must lie in [0.5, 1.5]"),
            None,
        ));
    }
    let background = opt_f64(inputs, "background")?.unwrap_or(0.0);
    if !(0.0..=1000.0).contains(&background) {
        return Err(Refusal::new(
            format!("background = {background} must lie in [0, 1000]"),
            None,
        ));
    }

    // 6. Ewald sphere bounds and Cromer-Mann validity check
    let sin_theta_min = libm::sin(0.5 * two_theta_min * PI / 180.0);
    let sin_theta_max = libm::sin(0.5 * two_theta_max * PI / 180.0);
    let d_min = wavelength / (2.0 * sin_theta_max);
    let s_max = sin_theta_max / wavelength;
    let q_min_root = 2.0 * sin_theta_min / wavelength;
    let q_min = q_min_root * q_min_root;
    let q_max = 1.0 / (d_min * d_min);

    if s_max > 2.0 {
        warnings.push(format!(
            "maximum sin(theta)/lambda = {s_max:.4} A^-1 exceeds the 2.0 A^-1 fitting range of IT Vol. C Table 6.1.1.4 Cromer-Mann form factors; high-angle intensities are extrapolated"
        ));
    }

    let (h_max, k_max, l_max) = cell.hkl_bounds(d_min * (1.0 - 1e-9));
    let total_grid = (2 * h_max as u64 + 1)
        .saturating_mul(2 * k_max as u64 + 1)
        .saturating_mul(2 * l_max as u64 + 1);
    if total_grid > 5_000_000 {
        return Err(Refusal::new(
            format!("Ewald-sphere hkl search grid ({total_grid} points) exceeds safety cap of 5,000,000"),
            Some("reduce two_theta_max_deg or increase wavelength_angstrom for very large unit cells"),
        ));
    }

    // 7. Enumerate full Ewald sphere
    let mut raw_reflections: Vec<RawReflection> = Vec::new();
    let mut n_systematic_absences: usize = 0;

    let q_lo = q_min * (1.0 - 1e-12);
    let q_hi = q_max * (1.0 + 1e-12);

    for h in -h_max..=h_max {
        for k in -k_max..=k_max {
            for l in -l_max..=l_max {
                if h == 0 && k == 0 && l == 0 {
                    continue;
                }
                let q = cell.inv_d_squared(h, k, l);
                if q < q_lo || q > q_hi || q <= 0.0 {
                    continue;
                }
                let d = 1.0 / q.sqrt();
                let sin_t = wavelength / (2.0 * d);
                if sin_t >= 1.0 {
                    continue;
                }
                let two_theta_deg = 2.0 * libm::asin(sin_t) * (180.0 / PI);
                if two_theta_deg < two_theta_min - 1e-9 || two_theta_deg > two_theta_max + 1e-9 {
                    continue;
                }

                let s = 0.5 / d;
                let s2 = s * s;
                let mut f_re = 0.0f64;
                let mut f_im = 0.0f64;
                // Exact Debye-Waller-weighted scattering amplitude envelope at this s
                let mut f_max_s = 0.0f64;

                for site in &expanded_sites {
                    let dw = libm::exp(-site.b_iso * s2);
                    let scale = site.occupancy * dw;
                    let a_re = scale * (site.form_factor.f0(s) + site.f_prime);
                    let a_im = scale * site.f_double_prime;
                    let a_mag = (a_re * a_re + a_im * a_im).sqrt();
                    f_max_s += (site.positions.len() as f64) * a_mag;

                    let mut sum_cos = 0.0f64;
                    let mut sum_sin = 0.0f64;
                    for pos in &site.positions {
                        let phase = 2.0 * PI * ((h as f64) * pos[0] + (k as f64) * pos[1] + (l as f64) * pos[2]);
                        let (sp, cp) = libm::sincos(phase);
                        sum_cos += cp;
                        sum_sin += sp;
                    }
                    f_re += a_re * sum_cos - a_im * sum_sin;
                    f_im += a_re * sum_sin + a_im * sum_cos;
                }

                let f_sq = f_re * f_re + f_im * f_im;
                if f_max_s == 0.0 || f_sq < 1e-12 * f_max_s * f_max_s {
                    n_systematic_absences += 1;
                    continue;
                }
                raw_reflections.push(RawReflection {
                    h,
                    k,
                    l,
                    d,
                    two_theta_deg,
                    f_sq,
                });
            }
        }
    }

    if raw_reflections.is_empty() {
        return Err(Refusal::new(
            format!(
                "no allowed Bragg reflections found in 2theta = [{two_theta_min}, {two_theta_max}] deg at lambda = {wavelength:.6} A"
            ),
            Some("widen two_theta_max_deg or decrease wavelength_angstrom"),
        ));
    }

    // 8. Sort by ascending 2theta (descending d) and merge equivalent / overlapping reflections
    raw_reflections.sort_by(|a, b| {
        a.two_theta_deg
            .total_cmp(&b.two_theta_deg)
            .then_with(|| a.h.cmp(&b.h))
            .then_with(|| a.k.cmp(&b.k))
            .then_with(|| a.l.cmp(&b.l))
    });

    let n_raw_reflections = raw_reflections.len();
    let mut peaks: Vec<MergedPeak> = Vec::new();
    let mut start = 0usize;
    let mut any_caglioti_clamped = false;

    while start < raw_reflections.len() {
        let d_ref = raw_reflections[start].d;
        let mut end = start + 1;
        while end < raw_reflections.len()
            && (raw_reflections[end].d - d_ref).abs() <= d_merge_rel_tol * d_ref
        {
            end += 1;
        }
        let cluster = &raw_reflections[start..end];
        let multiplicity = cluster.len();
        let mut f_sq_sum = 0.0f64;
        let mut d_wsum = 0.0f64;
        let mut tth_wsum = 0.0f64;
        let mut max_f_sq = 0.0f64;
        for r in cluster {
            f_sq_sum += r.f_sq;
            d_wsum += r.f_sq * r.d;
            tth_wsum += r.f_sq * r.two_theta_deg;
            if r.f_sq > max_f_sq {
                max_f_sq = r.f_sq;
            }
        }
        let d_mean = d_wsum / f_sq_sum;
        let two_theta_deg = tth_wsum / f_sq_sum;
        let q = 1.0 / (d_mean * d_mean);
        let s = 0.5 / d_mean;

        // Canonical representative Miller index among strongest members of cluster
        let rep = cluster
            .iter()
            .filter(|r| r.f_sq >= 0.999 * max_f_sq)
            .max_by_key(|r| canonical_hkl_key(r.h, r.k, r.l))
            .unwrap();

        let theta_rad = 0.5 * two_theta_deg * PI / 180.0;
        let lp_factor = lorentz_polarization(theta_rad, mono_two_theta);
        let intensity_raw = lp_factor * f_sq_sum;

        // Caglioti + optional Scherrer FWHM
        let tan_t = libm::tan(theta_rad);
        let h_inst_sq = cag_u * tan_t * tan_t + cag_v * tan_t + cag_w;
        let h_inst_sq_pos = if h_inst_sq <= 0.0 {
            if synthesize_profile {
                return Err(Refusal::new(
                    format!(
                        "Caglioti FWHM^2 = {h_inst_sq:.6e} deg^2 <= 0 at 2theta = {two_theta_deg:.3} deg"
                    ),
                    Some("adjust caglioti_u_deg2, caglioti_v_deg2, caglioti_w_deg2 so U*tan^2(theta) + V*tan(theta) + W > 0 across the scan range"),
                ));
            }
            any_caglioti_clamped = true;
            1e-8
        } else {
            h_inst_sq
        };

        let h_scherrer_sq = if let Some(size_nm) = crystallite_size_nm {
            let size_ang = 10.0 * size_nm;
            let beta_deg =
                (scherrer_k * wavelength / (size_ang * libm::cos(theta_rad))) * (180.0 / PI);
            beta_deg * beta_deg
        } else {
            0.0
        };
        let fwhm_deg = (h_inst_sq_pos + h_scherrer_sq).sqrt();

        peaks.push(MergedPeak {
            h: rep.h,
            k: rep.k,
            l: rep.l,
            d: d_mean,
            q,
            s,
            two_theta_deg,
            multiplicity,
            f_hkl_mag: (f_sq_sum / (multiplicity as f64)).sqrt(),
            f_hkl_sq_sum: f_sq_sum,
            lp_factor,
            intensity_raw,
            intensity_rel: 0.0,
            fwhm_deg,
        });
        start = end;
    }

    if any_caglioti_clamped {
        warnings.push(
            "Caglioti U*tan^2(theta) + V*tan(theta) + W became non-positive for at least one peak; peak FWHM clamped to 1e-4 deg".into(),
        );
    }

    let i_max = peaks
        .iter()
        .map(|p| p.intensity_raw)
        .fold(0.0f64, f64::max);
    if !(i_max > 0.0 && i_max.is_finite()) {
        return Err(Refusal::new(
            "maximum calculated peak intensity is non-positive or non-finite",
            None,
        ));
    }

    for p in &mut peaks {
        p.intensity_rel = 100.0 * p.intensity_raw / i_max;
    }
    peaks.retain(|p| p.intensity_rel >= min_rel_intensity);

    if peaks.is_empty() {
        return Err(Refusal::new(
            "no Bragg reflections remain after applying min_rel_intensity filter",
            Some("lower min_rel_intensity"),
        ));
    }

    let strongest = peaks
        .iter()
        .max_by(|a, b| a.intensity_raw.total_cmp(&b.intensity_raw))
        .unwrap();
    let first = &peaks[0];

    let site0_f0_at_zero = expanded_sites[0].form_factor.f0(0.0);
    let first_peak_site0_f0 = expanded_sites[0].form_factor.f0(first.s);

    // 9. Optional 1D pseudo-Voigt pattern synthesis
    let mut profile_out: Option<(Vec<f64>, Vec<f64>, f64, f64, f64)> = None;
    if synthesize_profile {
        let n_steps_f = ((two_theta_max - two_theta_min) / two_theta_step).floor();
        if !n_steps_f.is_finite() || n_steps_f < 1.0 {
            return Err(Refusal::new(
                "two_theta_step_deg is larger than the 2theta scan span",
                Some("reduce two_theta_step_deg"),
            ));
        }
        let n_pts = (n_steps_f as usize) + 1;
        if n_pts > 100_000 {
            return Err(Refusal::new(
                format!("synthesized profile grid ({n_pts} points) exceeds cap of 100,000 points"),
                Some("increase two_theta_step_deg or narrow the 2theta range"),
            ));
        }
        let mut grid_2t = Vec::with_capacity(n_pts);
        let mut grid_i = Vec::with_capacity(n_pts);
        let mut max_i = 0.0f64;

        for j in 0..n_pts {
            let tth = two_theta_min + (j as f64) * two_theta_step;
            let mut val = background;
            for p in &peaks {
                val += p.intensity_rel * pseudo_voigt(tth - p.two_theta_deg, p.fwhm_deg, mixing_eta);
            }
            if val > max_i {
                max_i = val;
            }
            grid_2t.push(tth);
            grid_i.push(val);
        }

        // Trapezoidal integrated intensity above flat background
        let mut area = 0.0f64;
        for j in 0..(n_pts - 1) {
            let y0 = grid_i[j] - background;
            let y1 = grid_i[j + 1] - background;
            area += 0.5 * (y0 + y1) * (grid_2t[j + 1] - grid_2t[j]);
        }
        let sum_i_rel: f64 = peaks.iter().map(|p| p.intensity_rel).sum();
        let area_ratio = if sum_i_rel > 0.0 { area / sum_i_rel } else { 0.0 };
        profile_out = Some((grid_2t, grid_i, area, max_i, area_ratio));
    }

    // 10. Assemble output readings
    let peaks_json: Vec<Value> = peaks
        .iter()
        .map(|p| {
            json!({
                "h": p.h,
                "k": p.k,
                "l": p.l,
                "hkl_label": format!("{} {} {}", p.h, p.k, p.l),
                "d_angstrom": p.d,
                "q_inv_angstrom2": p.q,
                "s_inv_angstrom": p.s,
                "two_theta_deg": p.two_theta_deg,
                "multiplicity": p.multiplicity,
                "f_hkl_mag": p.f_hkl_mag,
                "f_hkl_sq_sum": p.f_hkl_sq_sum,
                "lp_factor": p.lp_factor,
                "intensity_raw": p.intensity_raw,
                "intensity_rel": p.intensity_rel,
                "fwhm_deg": p.fwhm_deg
            })
        })
        .collect();

    let mut out = Map::new();
    out.insert("space_group_used".into(), json!(sg_label));
    out.insert("space_group_order".into(), json!(ops.len()));
    out.insert("radiation_used".into(), json!(radiation_used));
    out.insert("wavelength_angstrom".into(), json!(wavelength));
    out.insert("cell_volume_angstrom3".into(), json!(cell.volume));
    out.insert("a_star_inv_angstrom".into(), json!(cell.a_star));
    out.insert("b_star_inv_angstrom".into(), json!(cell.b_star));
    out.insert("c_star_inv_angstrom".into(), json!(cell.c_star));
    out.insert("alpha_star_deg".into(), json!(cell.alpha_star_deg));
    out.insert("beta_star_deg".into(), json!(cell.beta_star_deg));
    out.insert("gamma_star_deg".into(), json!(cell.gamma_star_deg));
    out.insert("metric_tensor_angstrom2".into(), json!(cell.g));
    out.insert("reciprocal_metric_tensor_inv_angstrom2".into(), json!(cell.g_inv));
    out.insert("expanded_atom_count".into(), json!(expanded_atom_count));
    out.insert("d_min_angstrom".into(), json!(d_min));
    out.insert("s_max_inv_angstrom".into(), json!(s_max));
    out.insert("n_raw_reflections".into(), json!(n_raw_reflections));
    out.insert("n_systematic_absences".into(), json!(n_systematic_absences));
    out.insert("n_peaks".into(), json!(peaks.len()));
    out.insert("strongest_two_theta_deg".into(), json!(strongest.two_theta_deg));
    out.insert("strongest_d_angstrom".into(), json!(strongest.d));
    out.insert(
        "strongest_hkl".into(),
        json!(format!("{} {} {}", strongest.h, strongest.k, strongest.l)),
    );
    out.insert("first_peak_two_theta_deg".into(), json!(first.two_theta_deg));
    out.insert("first_peak_d_angstrom".into(), json!(first.d));
    out.insert("first_peak_multiplicity".into(), json!(first.multiplicity));
    out.insert("site0_f0_at_zero".into(), json!(site0_f0_at_zero));
    out.insert("first_peak_site0_f0".into(), json!(first_peak_site0_f0));
    out.insert("peaks".into(), Value::Array(peaks_json));

    if let Some((grid_2t, grid_i, area, max_i, area_ratio)) = profile_out {
        out.insert("profile_n_points".into(), json!(grid_2t.len()));
        out.insert("profile_integrated_area_deg".into(), json!(area));
        out.insert("profile_area_to_sum_I_ratio".into(), json!(area_ratio));
        out.insert("profile_max_intensity".into(), json!(max_i));
        out.insert("profile_two_theta_deg".into(), json!(grid_2t));
        out.insert("profile_intensity".into(), json!(grid_i));
    }

    out.insert("n_warnings".into(), json!(warnings.len()));
    out.insert("warnings".into(), json!(warnings));
    out.insert("all_ok".into(), json!(warnings.is_empty()));

    Ok(out)
}
