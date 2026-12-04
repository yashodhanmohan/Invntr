#![forbid(unsafe_code)]
//! bench-crystal-lattice: crystallography of one unit cell.
//!
//! From the lattice parameters of any of the seven crystal systems it gives the cell volume, the
//! reciprocal cell, the spacing d of any plane (hkl) from the reciprocal metric tensor, the Bragg
//! angle at a wavelength, which reflections the centring (P, I, F, A, B, C, R) or the diamond and
//! hcp structures extinguish, the theoretical density from the atoms in the cell, and, for the
//! one-element structures sc, bcc, fcc, hcp and diamond, the nearest-neighbour distance, the
//! coordination number and the hard-sphere packing fraction, all three found from the atom
//! positions and not from a stored constant. It lists the powder lines (position and multiplicity,
//! no intensities) as a csv.

use bench_protocol::{Request, done, fail, out};
use bench_science::finite_json;
use serde_json::{Value, json};
use std::f64::consts::PI;
use std::fmt::Write as _;

/// Avogadro constant, 1/mol: exact since the 2019 SI (CODATA 2018).
const N_A: f64 = 6.022_140_76e23;
/// 1 cubic angstrom in cubic centimetres.
const A3_TO_CM3: f64 = 1e-24;
/// The powder listing enumerates indices up to this on each axis.
const MAX_INDEX: i64 = 40;
/// Powder lines returned in result.json (the csv holds all of them).
const LINES_IN_RESULT: usize = 40;

/// Cosine of an angle in degrees, exact at the angles lattices are built from.
fn cosd(x: f64) -> f64 {
    for (ang, c) in [(90.0, 0.0), (60.0, 0.5), (120.0, -0.5)] {
        if (x - ang).abs() < 1e-12 {
            return c;
        }
    }
    x.to_radians().cos()
}

fn fixed(name: &str, given: Option<f64>, must: f64, system: &str, why: &str) -> f64 {
    if let Some(v) = given {
        if (v - must).abs() > 1e-9 * must.abs().max(1.0) {
            fail(
                &format!("{name} = {v} does not fit a {system} cell, which has {why}"),
                Some(&format!("leave {name} out, or choose the system that allows it (triclinic takes any cell)")),
            );
        }
    }
    must
}

fn need(name: &str, given: Option<f64>, system: &str, example: &str) -> f64 {
    given.unwrap_or_else(|| fail(&format!("a {system} cell needs {name}"), Some(&format!("add {name}={example}"))))
}

/// The reflection condition of a lattice centring or structure.
fn allowed(rule: &str, h: i64, k: i64, l: i64) -> bool {
    let even = |x: i64| x.rem_euclid(2) == 0;
    let unmixed = even(h) == even(k) && even(k) == even(l);
    match rule {
        "I" => even(h + k + l),
        "F" => unmixed,
        "A" => even(k + l),
        "B" => even(h + l),
        "C" => even(h + k),
        "R" => (-h + k + l).rem_euclid(3) == 0,
        "diamond" => unmixed && (!even(h) || (h + k + l).rem_euclid(4) == 0),
        "hcp" => even(l) || (h + 2 * k).rem_euclid(3) != 0,
        _ => true,
    }
}

fn rule_text(rule: &str) -> &'static str {
    match rule {
        "I" => "I: present when h+k+l is even",
        "F" => "F: present when h, k, l are all odd or all even",
        "A" => "A: present when k+l is even",
        "B" => "B: present when h+l is even",
        "C" => "C: present when h+k is even",
        "R" => "R (obverse, hexagonal axes): present when -h+k+l = 3n",
        "diamond" => "diamond: present when h, k, l are all odd, or all even with h+k+l = 4n",
        "hcp" => "hcp: absent when l is odd and h+2k = 3n",
        _ => "P: every reflection present",
    }
}

fn hkl_name(h: i64, k: i64, l: i64) -> String {
    if [h, k, l].iter().all(|x| (0..=9).contains(x)) { format!("{h}{k}{l}") } else { format!("{h} {k} {l}") }
}

fn parse_hkl(v: Option<&Value>) -> Vec<[i64; 3]> {
    let hint = Some("write hkl as a list of index triples, for example hkl='[[1,1,1],[2,0,0]]'");
    // Left out: the plane (111).
    let Some(v) = v.filter(|v| !v.is_null()) else { return vec![[1, 1, 1]] };
    let Some(list) = v.as_array() else { fail("hkl must be a list of [h, k, l] triples", hint) };
    if list.is_empty() {
        fail("hkl is an empty list", Some("leave hkl out for the plane (111), or name at least one plane: hkl='[[1,1,1]]'"));
    }
    if list.len() > 500 {
        fail(&format!("hkl lists {} reflections; at most 500 are taken", list.len()), Some("the powder pattern csv already lists every line up to two_theta_max_deg"));
    }
    let mut res = Vec::with_capacity(list.len());
    for (i, item) in list.iter().enumerate() {
        let t: Vec<i64> = item
            .as_array()
            .map(|a| a.iter().filter_map(|x| x.as_i64().or_else(|| x.as_f64().filter(|f| f.fract() == 0.0 && f.abs() < 1e6).map(|f| f as i64))).collect())
            .unwrap_or_default();
        if t.len() != 3 || item.as_array().is_none_or(|a| a.len() != 3) {
            fail(&format!("hkl entry {} is {item}: three whole numbers are needed", i + 1), hint);
        }
        if t.iter().all(|x| *x == 0) {
            fail(&format!("hkl entry {} is [0,0,0], which is not a plane", i + 1), Some("remove it"));
        }
        if t.iter().any(|x| x.abs() > 1000) {
            fail(&format!("hkl entry {} has an index beyond 1000", i + 1), Some("use indices between -1000 and 1000"));
        }
        res.push([t[0], t[1], t[2]]);
    }
    res
}

fn main() {
    let req = Request::read();
    let structure = req.str("structure").unwrap_or("custom").to_string();
    let mut system = req.str("system").unwrap_or("cubic").to_string();
    let mut centring = req.str("centring").unwrap_or("P").to_string();

    // A named structure fixes the system, the centring and the atom positions (fractions of the cell).
    let preset: Option<(&str, &str, &str, Vec<[f64; 3]>)> = match structure.as_str() {
        "custom" => None,
        "sc" => Some(("cubic", "P", "P", vec![[0.0, 0.0, 0.0]])),
        "bcc" => Some(("cubic", "I", "I", vec![[0.0, 0.0, 0.0], [0.5, 0.5, 0.5]])),
        "fcc" => Some(("cubic", "F", "F", vec![[0.0, 0.0, 0.0], [0.0, 0.5, 0.5], [0.5, 0.0, 0.5], [0.5, 0.5, 0.0]])),
        "diamond" => {
            let f = [[0.0, 0.0, 0.0], [0.0, 0.5, 0.5], [0.5, 0.0, 0.5], [0.5, 0.5, 0.0]];
            let mut b = f.to_vec();
            b.extend(f.iter().map(|p| [p[0] + 0.25, p[1] + 0.25, p[2] + 0.25]));
            Some(("cubic", "F", "diamond", b))
        }
        "hcp" => Some(("hexagonal", "P", "hcp", vec![[1.0 / 3.0, 2.0 / 3.0, 0.25], [2.0 / 3.0, 1.0 / 3.0, 0.75]])),
        other => fail(&format!("unknown structure '{other}'"), Some("use custom, sc, bcc, fcc, hcp or diamond")),
    };
    let mut rule = centring.clone();
    if let Some((psys, pcen, prule, _)) = &preset {
        if system != "cubic" && system != *psys {
            fail(&format!("structure {structure} is {psys}, but system is {system}"), Some("leave system out, or set structure to custom"));
        }
        if centring != "P" && centring != *pcen {
            fail(&format!("structure {structure} has centring {pcen}, but centring is {centring}"), Some("leave centring out, or set structure to custom"));
        }
        system = psys.to_string();
        centring = pcen.to_string();
        rule = prule.to_string();
    }

    // The cell: what the system fixes may be left out; what it leaves free must be given.
    let get = |k: &str| req.f64(k);
    let a = need("a_A", get("a_A"), &system, "<length in angstrom>");
    let (b, c, al, be, ga);
    match system.as_str() {
        "cubic" => {
            b = fixed("b_A", get("b_A"), a, &system, "a = b = c");
            c = fixed("c_A", get("c_A"), a, &system, "a = b = c");
            al = fixed("alpha_deg", get("alpha_deg"), 90.0, &system, "all angles 90 deg");
            be = fixed("beta_deg", get("beta_deg"), 90.0, &system, "all angles 90 deg");
            ga = fixed("gamma_deg", get("gamma_deg"), 90.0, &system, "all angles 90 deg");
        }
        "tetragonal" => {
            b = fixed("b_A", get("b_A"), a, &system, "a = b");
            c = need("c_A", get("c_A"), &system, "<length in angstrom>");
            al = fixed("alpha_deg", get("alpha_deg"), 90.0, &system, "all angles 90 deg");
            be = fixed("beta_deg", get("beta_deg"), 90.0, &system, "all angles 90 deg");
            ga = fixed("gamma_deg", get("gamma_deg"), 90.0, &system, "all angles 90 deg");
        }
        "orthorhombic" => {
            b = need("b_A", get("b_A"), &system, "<length in angstrom>");
            c = need("c_A", get("c_A"), &system, "<length in angstrom>");
            al = fixed("alpha_deg", get("alpha_deg"), 90.0, &system, "all angles 90 deg");
            be = fixed("beta_deg", get("beta_deg"), 90.0, &system, "all angles 90 deg");
            ga = fixed("gamma_deg", get("gamma_deg"), 90.0, &system, "all angles 90 deg");
        }
        "hexagonal" => {
            b = fixed("b_A", get("b_A"), a, &system, "a = b");
            c = match (get("c_A"), structure.as_str()) {
                (Some(c), _) => c,
                // Ideal close packing of equal spheres: c/a = sqrt(8/3).
                (None, "hcp") => a * (8.0_f64 / 3.0).sqrt(),
                (None, _) => need("c_A", None, &system, "<length in angstrom>"),
            };
            al = fixed("alpha_deg", get("alpha_deg"), 90.0, &system, "alpha = beta = 90 deg, gamma = 120 deg");
            be = fixed("beta_deg", get("beta_deg"), 90.0, &system, "alpha = beta = 90 deg, gamma = 120 deg");
            ga = fixed("gamma_deg", get("gamma_deg"), 120.0, &system, "alpha = beta = 90 deg, gamma = 120 deg");
        }
        "trigonal" => {
            b = fixed("b_A", get("b_A"), a, &system, "a = b = c on rhombohedral axes (use system hexagonal for hexagonal axes)");
            c = fixed("c_A", get("c_A"), a, &system, "a = b = c on rhombohedral axes (use system hexagonal for hexagonal axes)");
            al = need("alpha_deg", get("alpha_deg"), &system, "<angle in deg, under 120>");
            be = fixed("beta_deg", get("beta_deg"), al, &system, "alpha = beta = gamma");
            ga = fixed("gamma_deg", get("gamma_deg"), al, &system, "alpha = beta = gamma");
        }
        "monoclinic" => {
            b = need("b_A", get("b_A"), &system, "<length in angstrom>");
            c = need("c_A", get("c_A"), &system, "<length in angstrom>");
            al = fixed("alpha_deg", get("alpha_deg"), 90.0, &system, "alpha = gamma = 90 deg (unique axis b)");
            be = need("beta_deg", get("beta_deg"), &system, "<angle in deg>");
            ga = fixed("gamma_deg", get("gamma_deg"), 90.0, &system, "alpha = gamma = 90 deg (unique axis b)");
        }
        "triclinic" => {
            b = need("b_A", get("b_A"), &system, "<length in angstrom>");
            c = need("c_A", get("c_A"), &system, "<length in angstrom>");
            al = need("alpha_deg", get("alpha_deg"), &system, "<angle in deg>");
            be = need("beta_deg", get("beta_deg"), &system, "<angle in deg>");
            ga = need("gamma_deg", get("gamma_deg"), &system, "<angle in deg>");
        }
        other => fail(&format!("unknown system '{other}'"), Some("use cubic, tetragonal, orthorhombic, hexagonal, trigonal, monoclinic or triclinic")),
    }
    for (name, x) in [("a_A", a), ("b_A", b), ("c_A", c)] {
        if !(x.is_finite() && x > 0.0) {
            fail(&format!("{name} = {x} is not a length"), Some("give cell edges in angstrom, larger than zero"));
        }
    }
    for (name, x) in [("alpha_deg", al), ("beta_deg", be), ("gamma_deg", ga)] {
        if !(x.is_finite() && x > 0.0 && x < 180.0) {
            fail(&format!("{name} = {x} deg is not a cell angle"), Some("cell angles lie between 0 and 180 deg"));
        }
    }
    let centring_fits = match system.as_str() {
        "cubic" => matches!(centring.as_str(), "P" | "I" | "F"),
        // A or B alone breaks the fourfold axis along c.
        "tetragonal" => matches!(centring.as_str(), "P" | "I" | "C" | "F"),
        "hexagonal" => matches!(centring.as_str(), "P" | "R"),
        "trigonal" | "triclinic" => centring == "P",
        _ => centring != "R",
    };
    if !centring_fits {
        let hint = match system.as_str() {
            "cubic" => "a cubic lattice is P, I or F",
            "tetragonal" => "a tetragonal lattice is P or I (C and F are taken as larger cells of those); for A or B use system orthorhombic",
            "hexagonal" => "a hexagonal cell is P, or R for a rhombohedral lattice on hexagonal axes",
            "trigonal" => "on rhombohedral axes the cell is primitive: use P, or system hexagonal with centring R",
            "triclinic" => "a triclinic lattice is always P",
            _ => "R needs system hexagonal",
        };
        fail(&format!("centring {centring} does not occur in a {system} cell"), Some(hint));
    }

    // Volume and the reciprocal metric tensor (the inverse of the metric tensor).
    let (ca, cb, cg) = (cosd(al), cosd(be), cosd(ga));
    let radicand = 1.0 - ca * ca - cb * cb - cg * cg + 2.0 * ca * cb * cg;
    if !(radicand > 1e-12) {
        fail(
            &format!("angles {al}, {be}, {ga} deg do not close a cell (volume would be zero or imaginary)"),
            Some("each angle must be smaller than the sum of the other two, and the three must add to less than 360 deg"),
        );
    }
    let vol = a * b * c * radicand.sqrt();
    let (g11, g22, g33) = (a * a, b * b, c * c);
    let (g12, g13, g23) = (a * b * cg, a * c * cb, b * c * ca);
    let det = vol * vol;
    let r11 = (g22 * g33 - g23 * g23) / det;
    let r22 = (g11 * g33 - g13 * g13) / det;
    let r33 = (g11 * g22 - g12 * g12) / det;
    let r12 = (g13 * g23 - g12 * g33) / det;
    let r13 = (g12 * g23 - g13 * g22) / det;
    let r23 = (g12 * g13 - g23 * g11) / det;
    let inv_d2 = |h: i64, k: i64, l: i64| -> f64 {
        let (h, k, l) = (h as f64, k as f64, l as f64);
        h * h * r11 + k * k * r22 + l * l * r33 + 2.0 * (h * k * r12 + h * l * r13 + k * l * r23)
    };
    let (ra, rb, rc) = (r11.sqrt(), r22.sqrt(), r33.sqrt());
    let acosd = |x: f64| x.clamp(-1.0, 1.0).acos().to_degrees();

    // Nearest neighbours and packing of a named structure, from the atom positions.
    let mut nn = None;
    let mut coordination = None;
    let mut packing = None;
    let preset_atoms = preset.as_ref().map(|p| p.3.len());
    if let Some((_, _, _, basis)) = &preset {
        let sg = (1.0 - cg * cg).sqrt();
        let va = [a, 0.0, 0.0];
        let vb = [b * cg, b * sg, 0.0];
        let vc = [c * cb, c * (ca - cb * cg) / sg, vol / (a * b * sg)];
        let cart = |f: [f64; 3]| -> [f64; 3] { [0, 1, 2].map(|i| f[0] * va[i] + f[1] * vb[i] + f[2] * vc[i]) };
        let mut dmin = f64::INFINITY;
        let mut from_first = vec![];
        for (i, pi) in basis.iter().enumerate() {
            let p0 = cart(*pi);
            for pj in basis {
                for tx in -2..=2 {
                    for ty in -2..=2 {
                        for tz in -2..=2 {
                            let p1 = cart([pj[0] + tx as f64, pj[1] + ty as f64, pj[2] + tz as f64]);
                            let d = ((p1[0] - p0[0]).powi(2) + (p1[1] - p0[1]).powi(2) + (p1[2] - p0[2]).powi(2)).sqrt();
                            if d > 1e-9 {
                                dmin = dmin.min(d);
                                if i == 0 {
                                    from_first.push(d);
                                }
                            }
                        }
                    }
                }
            }
        }
        nn = Some(dmin);
        coordination = Some(from_first.iter().filter(|d| **d <= dmin * (1.0 + 1e-6)).count());
        // Equal hard spheres touching at the nearest-neighbour distance.
        packing = Some(basis.len() as f64 * (4.0 / 3.0) * PI * (dmin / 2.0).powi(3) / vol);
    }

    // Mass in the cell and the theoretical density.
    let atoms = req.inputs.get("atoms").and_then(Value::as_array).cloned().unwrap_or_default();
    let molar = req.f64("molar_mass_g_per_mol");
    let z_given = req.f64("formula_units");
    let atoms_hint = Some("write atoms='[{\"label\":\"Na\",\"count\":4,\"molar_mass_g_per_mol\":22.98977}, ...]'");
    let mut atom_count = 0.0;
    let mut atom_mass = 0.0;
    for (i, at) in atoms.iter().enumerate() {
        let n = at["count"].as_f64().unwrap_or(f64::NAN);
        let m = at["molar_mass_g_per_mol"].as_f64().unwrap_or(f64::NAN);
        if !(n.is_finite() && n > 0.0 && m.is_finite() && m > 0.0) {
            fail(&format!("atoms entry {} needs a count and a molar_mass_g_per_mol, both above zero; got {at}", i + 1), atoms_hint);
        }
        atom_count += n;
        atom_mass += n * m;
    }
    if !atoms.is_empty() && (molar.is_some() || z_given.is_some()) {
        fail("atoms was given together with molar_mass_g_per_mol or formula_units", Some("give the mass one way: atoms alone, or molar_mass_g_per_mol with formula_units"));
    }
    if let Some(m) = molar {
        if !(m.is_finite() && m > 0.0) {
            fail(&format!("molar_mass_g_per_mol = {m} is not a molar mass"), Some("give it in g/mol, above zero, or leave it out for no density"));
        }
    }
    if let Some(z) = z_given {
        if !(z.is_finite() && z > 0.0) {
            fail(&format!("formula_units = {z} is not a count"), Some("give the number of formula units in the cell, above zero"));
        }
    }
    let (mass_per_cell, atoms_per_cell, formula_units): (Option<f64>, Option<f64>, Option<f64>) = if !atoms.is_empty() {
        if let Some(n) = preset_atoms {
            if (atom_count - n as f64).abs() > 1e-9 {
                fail(
                    &format!("structure {structure} holds {n} atoms in its cell, but atoms adds up to {atom_count}"),
                    Some("for a compound use structure custom with its system and centring (rock salt: cubic, F, 4 Na and 4 Cl)"),
                );
            }
        }
        (Some(atom_mass), Some(atom_count), None)
    } else if let Some(m) = molar {
        let z = match (preset_atoms, z_given) {
            (Some(n), Some(z)) if (z - n as f64).abs() > 1e-9 => {
                fail(&format!("structure {structure} holds {n} atoms in its cell, but formula_units is {z}"), Some("leave formula_units out, or set structure to custom"))
            }
            (Some(n), _) => n as f64,
            (None, Some(z)) => z,
            (None, None) => fail("molar_mass_g_per_mol needs the number of formula units in the cell", Some("add formula_units=<Z>, or pick a structure (sc, bcc, fcc, hcp, diamond)")),
        };
        (Some(z * m), preset_atoms.map(|n| n as f64), Some(z))
    } else {
        (None, preset_atoms.map(|n| n as f64), z_given)
    };
    let density = mass_per_cell.map(|m| m / (N_A * vol * A3_TO_CM3));

    // Bragg's law, first order: lambda = 2 d sin(theta).
    let lambda = req.f64("wavelength_A").unwrap_or(1.5406);
    if !(lambda.is_finite() && lambda > 0.0) {
        fail(&format!("wavelength_A = {lambda} is not a wavelength"), Some("give it in angstrom, above zero (Cu K-alpha1 is 1.5406)"));
    }
    let tt_max = req.f64("two_theta_max_deg").unwrap_or(120.0);
    if !(tt_max.is_finite() && tt_max > 0.0 && tt_max <= 180.0) {
        fail(&format!("two_theta_max_deg = {tt_max} is outside a diffractometer's range"), Some("give an angle above 0 and at most 180 deg"));
    }
    let bragg = |d: f64| -> Option<f64> {
        let s = lambda / (2.0 * d);
        (s <= 1.0).then(|| s.asin().to_degrees())
    };

    let mut warnings: Vec<String> = vec![];
    let requested = parse_hkl(req.inputs.get("hkl"));
    let mut refl_csv = String::from("h,k,l,d_A,allowed,theta_deg,two_theta_deg\n");
    let mut reflections = vec![];
    for [h, k, l] in &requested {
        let d = 1.0 / inv_d2(*h, *k, *l).sqrt();
        let ok = allowed(&rule, *h, *k, *l);
        let theta = bragg(d);
        let _ = writeln!(
            refl_csv,
            "{h},{k},{l},{d:.6},{ok},{},{}",
            theta.map(|t| format!("{t:.5}")).unwrap_or_default(),
            theta.map(|t| format!("{:.5}", 2.0 * t)).unwrap_or_default()
        );
        reflections.push(json!({
            "name": hkl_name(*h, *k, *l), "h": h, "k": k, "l": l,
            "d_A": finite_json(d),
            "allowed": ok,
            "reachable": theta.is_some(),
            "theta_deg": theta.map(finite_json),
            "two_theta_deg": theta.map(|t| finite_json(2.0 * t)),
        }));
    }
    if std::fs::write(out("reflections.csv"), refl_csv).is_err() {
        fail("cannot write out/reflections.csv", None);
    }

    // The powder lines up to two_theta_max: every hkl with d >= d_min. Since d <= a/|h| (and
    // likewise for k and l), indices up to a/d_min on each axis hold all of them.
    let d_min = lambda / (2.0 * (tt_max / 2.0).to_radians().sin());
    let mut d_cut = d_min;
    let mut limit = [0_i64; 3];
    for (i, edge) in [a, b, c].into_iter().enumerate() {
        let n = (edge / d_min + 1e-9).floor();
        if n > MAX_INDEX as f64 {
            limit[i] = MAX_INDEX;
            d_cut = d_cut.max(edge / (MAX_INDEX as f64 + 1.0));
        } else {
            limit[i] = n as i64;
        }
    }
    let complete = d_cut <= d_min;
    if !complete {
        let tt_cut = bragg(d_cut).map(|t| 2.0 * t).unwrap_or(0.0);
        warnings.push(format!(
            "the powder pattern stops at 2 theta = {tt_cut:.4} deg (d = {d_cut:.4} A), short of the {tt_max} deg asked for: indices are enumerated to {MAX_INDEX} only. Lower two_theta_max_deg or use a longer wavelength."
        ));
    }
    let mut all: Vec<(f64, [i64; 3])> = vec![];
    for h in -limit[0]..=limit[0] {
        for k in -limit[1]..=limit[1] {
            for l in -limit[2]..=limit[2] {
                if (h, k, l) == (0, 0, 0) || !allowed(&rule, h, k, l) {
                    continue;
                }
                let q = inv_d2(h, k, l);
                if q > 0.0 && q <= (1.0 + 1e-12) / (d_cut * d_cut) {
                    all.push((q, [h, k, l]));
                }
            }
        }
    }
    all.sort_by(|x, y| x.0.total_cmp(&y.0).then(y.1.cmp(&x.1)));
    let mut csv = String::from("h,k,l,d_A,two_theta_deg,multiplicity,lorentz_polarisation\n");
    let mut lines = vec![];
    let mut n_lines = 0_usize;
    let mut i = 0;
    while i < all.len() {
        let q0 = all[i].0;
        let mut j = i;
        let mut rep = all[i].1;
        while j < all.len() && all[j].0 - q0 <= 1e-9 * q0 {
            rep = rep.max(all[j].1);
            j += 1;
        }
        let mult = j - i;
        let d = 1.0 / q0.sqrt();
        let theta = (lambda / (2.0 * d)).min(1.0).asin();
        let tt = 2.0 * theta.to_degrees();
        let lp = (1.0 + (2.0 * theta).cos().powi(2)) / (theta.sin().powi(2) * theta.cos());
        let _ = writeln!(csv, "{},{},{},{d:.6},{tt:.5},{mult},{}", rep[0], rep[1], rep[2], if lp.is_finite() { format!("{lp:.5}") } else { String::new() });
        if lines.len() < LINES_IN_RESULT {
            lines.push(json!({
                "name": hkl_name(rep[0], rep[1], rep[2]), "h": rep[0], "k": rep[1], "l": rep[2],
                "d_A": finite_json(d), "two_theta_deg": finite_json(tt), "multiplicity": mult,
                "lorentz_polarisation": finite_json(lp),
            }));
        }
        n_lines += 1;
        i = j;
    }
    if std::fs::write(out("powder_pattern.csv"), csv).is_err() {
        fail("cannot write out/powder_pattern.csv", None);
    }
    if n_lines == 0 {
        warnings.push(format!("no reflection below 2 theta = {tt_max} deg at {lambda} A: the wavelength is too long for this cell, or the angle limit too low"));
    }
    if lines.len() < n_lines {
        warnings.push(format!("result.json lists the first {} of {n_lines} powder lines; out/powder_pattern.csv holds all of them", lines.len()));
    }
    let first = reflections.first().cloned().unwrap_or(Value::Null);
    let first_line = lines.first().cloned().unwrap_or(Value::Null);

    done(json!({
        "structure": structure,
        "system": system,
        "centring": centring,
        "reflection_rule": rule_text(&rule),
        "a_A": a, "b_A": b, "c_A": c,
        "alpha_deg": al, "beta_deg": be, "gamma_deg": ga,
        "c_over_a": finite_json(c / a),
        "volume_A3": finite_json(vol),
        "reciprocal": {
            "a_star_per_A": finite_json(ra), "b_star_per_A": finite_json(rb), "c_star_per_A": finite_json(rc),
            "alpha_star_deg": finite_json(acosd(r23 / (rb * rc))),
            "beta_star_deg": finite_json(acosd(r13 / (ra * rc))),
            "gamma_star_deg": finite_json(acosd(r12 / (ra * rb))),
        },
        "atoms_per_cell": atoms_per_cell.map(finite_json),
        "formula_units": formula_units.map(finite_json),
        "mass_per_cell_g_per_mol": mass_per_cell.map(finite_json),
        "density_g_per_cm3": density.map(finite_json),
        "nearest_neighbour_A": nn.map(finite_json),
        "atomic_radius_A": nn.map(|d| finite_json(d / 2.0)),
        "coordination_number": coordination,
        "packing_fraction": packing.map(finite_json),
        "wavelength_A": lambda,
        "d_min_A": finite_json(d_min),
        "d_A": first["d_A"],
        "two_theta_deg": first["two_theta_deg"],
        "allowed": first["allowed"],
        "reflections": reflections,
        "n_lines": n_lines,
        "first_line": first_line["name"],
        "first_line_two_theta_deg": first_line["two_theta_deg"],
        "lines": lines,
        "pattern_complete": complete && n_lines > 0,
        "warnings": warnings,
    }))
}
