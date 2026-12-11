#![forbid(unsafe_code)]
//! bench-backbone-build: a protein backbone (N, CA, C, O) from a sequence and phi, psi, omega.
//!
//! Method. Atoms are placed one at a time from internal coordinates (bond length, bond angle,
//! dihedral; the "natural extension reference frame" construction). Bond lengths and bond angles
//! are inputs, the same for every residue ("ideal geometry"); their defaults are the usual
//! rounded peptide values. phi(i) = C(i-1)-N(i)-CA(i)-C(i), psi(i) = N(i)-CA(i)-C(i)-N(i+1),
//! omega(i) = CA(i)-C(i)-N(i+1)-CA(i+1), IUPAC sign. O(i) lies in the peptide plane, trans to
//! N(i+1) across CA-C: dihedral N(i)-CA(i)-C(i)-O(i) = psi(i) + 180.
//!
//! Helix parameters. When every residue has the same phi, psi and omega, the rigid motion that
//! carries the (N, CA, C) frame of residue i onto residue i+1 is one screw: a rotation theta about
//! an axis and a shift d along it. rise = d, residues per turn = 360 / |theta|, right-handed when
//! the rotation is anticlockwise seen against the direction of advance. Nothing is fitted.
//!
//! Everything measured (bond lengths, angles, dihedrals, CA-CA) is read back from the built
//! coordinates, with a dihedral routine that shares no code with the builder. Dihedrals are
//! reported in (-180, 180]: a planar trans angle is +180 whatever the sign of the rounding zero, and
//! a dihedral whose middle atoms are within 1 degree of straight is refused (null, with the reason
//! in `dihedral_refusals`) instead of being read from rounding noise.

use bench_protocol::{Request, done, fail, out};
use bench_scene::{Mesh, Scene, cylinder, sphere};
use bench_science::bio::aa1_to_3;
use bench_science::finite_json;
use bench_science::linalg::{add3, cross3, dihedral_checked, dist3, dot3, norm3, sub3};
use serde_json::{Value, json};
use std::fmt::Write as _;

type V3 = [f64; 3];

const MAX_RESIDUES: usize = 500;

fn scale(a: V3, s: f64) -> V3 {
    [a[0] * s, a[1] * s, a[2] * s]
}

fn unit(a: V3) -> V3 {
    let n = norm3(a);
    if n > 0.0 { scale(a, 1.0 / n) } else { a }
}

/// Angle a-b-c at b, degrees.
fn angle_deg(a: V3, b: V3, c: V3) -> f64 {
    let (u, v) = (sub3(a, b), sub3(c, b));
    let cosv = (dot3(u, v) / (norm3(u) * norm3(v))).clamp(-1.0, 1.0);
    cosv.acos().to_degrees()
}

/// Places D bonded to C: |CD| = len, angle B-C-D = ang, dihedral A-B-C-D = tor (IUPAC sign).
fn place(a: V3, b: V3, c: V3, len: f64, ang_deg: f64, tor_deg: f64) -> V3 {
    let bc = unit(sub3(c, b));
    let n = unit(cross3(sub3(b, a), bc));
    let m = cross3(n, bc);
    let (th, t) = (ang_deg.to_radians(), tor_deg.to_radians());
    let d = add3(add3(scale(bc, -len * th.cos()), scale(m, len * th.sin() * t.cos())), scale(n, len * th.sin() * t.sin()));
    add3(c, d)
}

/// Wraps an angle to (-180, 180].
fn wrap180(x: f64) -> f64 {
    let y = x.rem_euclid(360.0);
    if y > 180.0 { y - 360.0 } else { y }
}

/// Smallest signed difference a - b between two angles, degrees.
fn ang_diff(a: f64, b: f64) -> f64 {
    wrap180(a - b)
}

/// One dihedral measured back from the atoms: the angle in (-180, 180], or None with the reason
/// pushed to `refusals` when its atoms are within the `min_sin` of collinear. A measured angle
/// raises `max_err` to its distance from the requested angle `want`.
fn measured(what: &str, residue: usize, p: [V3; 4], want: f64, min_sin: f64, max_err: &mut f64, refusals: &mut Vec<Value>) -> Option<f64> {
    match dihedral_checked(p[0], p[1], p[2], p[3], min_sin) {
        Ok(v) => {
            *max_err = max_err.max(ang_diff(v, want).abs());
            Some(v)
        }
        Err(reason) => {
            refusals.push(json!({"angle": what, "residue": residue, "reason": reason}));
            None
        }
    }
}

/// Orthonormal frame on (N, CA, C): rows are the three axes.
fn frame(n: V3, ca: V3, c: V3) -> [V3; 3] {
    let e1 = unit(sub3(c, ca));
    let v = sub3(n, ca);
    let e2 = unit(sub3(v, scale(e1, dot3(v, e1))));
    [e1, e2, cross3(e1, e2)]
}

struct Screw {
    /// Signed rotation, radians: positive is right-handed about the direction of advance.
    theta: f64,
    /// Shift along the axis, >= 0.
    rise: f64,
    /// Distance of CA from the axis.
    radius: f64,
}

/// The screw carrying residue frame 0 onto residue frame 1.
fn screw(f0: &[V3; 3], ca0: V3, f1: &[V3; 3], ca1: V3) -> Screw {
    // R = sum_k e_k(1) e_k(0)^T
    let mut r = [[0.0_f64; 3]; 3];
    for a in 0..3 {
        for b in 0..3 {
            for k in 0..3 {
                r[a][b] += f1[k][a] * f0[k][b];
            }
        }
    }
    let rca0 = [dot3(r[0], ca0), dot3(r[1], ca0), dot3(r[2], ca0)];
    let t = sub3(ca1, rca0);
    let cos_t = ((r[0][0] + r[1][1] + r[2][2] - 1.0) / 2.0).clamp(-1.0, 1.0);
    let v = [r[2][1] - r[1][2], r[0][2] - r[2][0], r[1][0] - r[0][1]]; // 2 sin(theta) u
    let sin_t = norm3(v) / 2.0;
    let mut theta = sin_t.atan2(cos_t); // 0..pi
    let mut u = if cos_t < 0.0 {
        // near a half turn the antisymmetric part vanishes: take u from (R + R^T)/2
        let mut best = 0;
        let mut diag = [0.0; 3];
        for i in 0..3 {
            diag[i] = (r[i][i] - cos_t) / (1.0 - cos_t);
            if diag[i] > diag[best] {
                best = i;
            }
        }
        let mut col = [0.0; 3];
        for i in 0..3 {
            col[i] = ((r[i][best] + r[best][i]) / 2.0 - if i == best { cos_t } else { 0.0 }) / (1.0 - cos_t);
        }
        let mut u = unit(col);
        if dot3(u, v) < 0.0 {
            u = scale(u, -1.0);
        }
        u
    } else if sin_t > 1e-12 {
        unit(v)
    } else {
        unit(t)
    };
    let mut rise = dot3(t, u);
    if rise < 0.0 {
        u = scale(u, -1.0);
        rise = -rise;
        theta = -theta;
    }
    let step = sub3(ca1, ca0);
    let perp = norm3(sub3(step, scale(u, dot3(step, u))));
    let s = (theta.abs() / 2.0).sin();
    let radius = if s > 1e-12 { perp / (2.0 * s) } else { f64::NAN };
    Screw { theta, rise, radius }
}

fn preset_angles(name: &str) -> Option<(f64, f64)> {
    // The usual textbook (phi, psi) of each regular conformation, degrees.
    match name {
        "alpha_helix" => Some((-57.0, -47.0)),
        "helix_3_10" => Some((-49.0, -26.0)),
        "beta_strand" => Some((-139.0, 135.0)),
        "beta_parallel" => Some((-119.0, 113.0)),
        "polyproline_ii" => Some((-75.0, 145.0)),
        "extended" => Some((180.0, 180.0)),
        _ => None,
    }
}

fn angle_list(req: &Request, key: &str, n: usize) -> Option<Vec<f64>> {
    let v = req.inputs.get(key)?;
    let arr = v.as_array().unwrap_or_else(|| fail(&format!("'{key}' must be a list of angles in degrees"), Some(&format!("{key}=[-57, -57, ...] with one number per residue ({n} here)"))));
    if arr.is_empty() {
        return None;
    }
    if arr.len() != n {
        fail(
            &format!("'{key}' has {} angles but the sequence has {n} residues", arr.len()),
            Some(&format!("give exactly {n} angles in '{key}', one per residue, or leave it out to use the preset")),
        );
    }
    let mut outv = Vec::with_capacity(n);
    for (i, x) in arr.iter().enumerate() {
        match x.as_f64() {
            Some(a) if a.is_finite() && (-360.0..=360.0).contains(&a) => outv.push(a),
            _ => fail(&format!("'{key}' entry {} is {x}: not an angle between -360 and 360 deg", i + 1), Some("write every entry as a number in degrees, for example -57")),
        }
    }
    Some(outv)
}

fn geom(req: &Request, key: &str, lo: f64, hi: f64, unit_name: &str) -> f64 {
    match req.f64(key) {
        Some(x) if x.is_finite() && x >= lo && x <= hi => x,
        Some(x) => fail(&format!("'{key}' = {x} {unit_name} is outside {lo} to {hi} {unit_name}"), Some(&format!("give '{key}' between {lo} and {hi} {unit_name}, or leave it out for the default"))),
        None => fail(&format!("missing '{key}'"), Some(&format!("give '{key}' in {unit_name}, or leave it out for the default"))),
    }
}

fn min_max(xs: &[f64]) -> Value {
    if xs.is_empty() {
        return json!({"min": null, "max": null});
    }
    let lo = xs.iter().cloned().fold(f64::INFINITY, f64::min);
    let hi = xs.iter().cloned().fold(f64::NEG_INFINITY, f64::max);
    json!({"min": finite_json(lo), "max": finite_json(hi)})
}

fn rg(points: &[V3]) -> f64 {
    let n = points.len() as f64;
    let mut c = [0.0; 3];
    for p in points {
        c = add3(c, *p);
    }
    c = scale(c, 1.0 / n);
    (points.iter().map(|p| dist3(*p, c).powi(2)).sum::<f64>() / n).sqrt()
}

fn opt(x: Option<f64>) -> Value {
    x.map(finite_json).unwrap_or(Value::Null)
}

fn csv_num(x: Option<f64>, digits: usize) -> String {
    match x {
        Some(v) if v.is_finite() => format!("{v:.digits$}"),
        _ => String::new(),
    }
}

fn main() {
    let req = Request::read();

    // ---- sequence
    let raw = req.str("sequence").unwrap_or("");
    let seq: Vec<char> = raw.chars().filter(|c| !c.is_whitespace()).map(|c| c.to_ascii_uppercase()).collect();
    if let Some(bad) = seq.iter().find(|c| !"ACDEFGHIKLMNPQRSTVWY".contains(**c)) {
        fail(&format!("'sequence' holds '{bad}', which is not one of the 20 standard one-letter amino acid codes"), Some("write the sequence in one-letter codes, for example \"AEAAAKEAAAKA\""));
    }
    let n = seq.len();
    if !(2..=MAX_RESIDUES).contains(&n) {
        fail(&format!("'sequence' has {n} residues; this instrument builds 2 to {MAX_RESIDUES}"), Some(&format!("give a sequence of 2 to {MAX_RESIDUES} one-letter codes (the PDB coordinate columns hold no longer chain when it is fully extended)")));
    }

    // ---- ideal geometry (inputs with defaults)
    let l_nca = geom(&req, "bond_n_ca_A", 1.0, 2.0, "A");
    let l_cac = geom(&req, "bond_ca_c_A", 1.0, 2.0, "A");
    let l_cn = geom(&req, "bond_c_n_A", 1.0, 2.0, "A");
    let l_co = geom(&req, "bond_c_o_A", 1.0, 2.0, "A");
    let a_ncac = geom(&req, "angle_n_ca_c_deg", 90.0, 150.0, "deg");
    let a_cacn = geom(&req, "angle_ca_c_n_deg", 90.0, 150.0, "deg");
    let a_cnca = geom(&req, "angle_c_n_ca_deg", 90.0, 150.0, "deg");
    let a_caco = geom(&req, "angle_ca_c_o_deg", 90.0, 150.0, "deg");

    // ---- dihedrals
    let preset = req.str("preset").unwrap_or("alpha_helix");
    let phi_scalar = req.f64("phi_deg");
    let psi_scalar = req.f64("psi_deg");
    let phi_list = angle_list(&req, "phi_list_deg", n);
    let psi_list = angle_list(&req, "psi_list_deg", n);
    let omega_list = angle_list(&req, "omega_list_deg", n);
    let (phi0, psi0) = if preset == "custom" {
        let need = |x: Option<f64>, have_list: bool, key: &str| -> f64 {
            match x {
                Some(v) if v.is_finite() && (-360.0..=360.0).contains(&v) => v,
                Some(v) => fail(&format!("'{key}' = {v} deg is not between -360 and 360 deg"), Some("give the angle in degrees, for example -57")),
                None if have_list => 0.0,
                None => fail(&format!("preset is \"custom\" but '{key}' is missing"), Some(&format!("give '{key}' in degrees (or '{}' with one angle per residue), or pick a preset such as \"alpha_helix\"", key.replace("_deg", "_list_deg")))),
            }
        };
        (need(phi_scalar, phi_list.is_some(), "phi_deg"), need(psi_scalar, psi_list.is_some(), "psi_deg"))
    } else {
        if phi_scalar.is_some() || psi_scalar.is_some() {
            fail(
                &format!("'phi_deg' / 'psi_deg' were given together with preset \"{preset}\", which sets them itself"),
                Some("set preset=\"custom\" to use phi_deg and psi_deg, or leave them out to use the preset"),
            );
        }
        preset_angles(preset).unwrap_or_else(|| fail(&format!("unknown preset \"{preset}\""), Some("use alpha_helix, helix_3_10, beta_strand, beta_parallel, polyproline_ii, extended or custom")))
    };
    let omega0 = match req.f64("omega_deg") {
        Some(v) if v.is_finite() && (-360.0..=360.0).contains(&v) => v,
        Some(v) => fail(&format!("'omega_deg' = {v} deg is not between -360 and 360 deg"), Some("use 180 for a trans peptide bond, 0 for cis")),
        None => 180.0,
    };
    let phi: Vec<f64> = phi_list.unwrap_or_else(|| vec![phi0; n]).into_iter().map(wrap180).collect();
    let psi: Vec<f64> = psi_list.unwrap_or_else(|| vec![psi0; n]).into_iter().map(wrap180).collect();
    let omega: Vec<f64> = omega_list.unwrap_or_else(|| vec![omega0; n]).into_iter().map(wrap180).collect();

    // ---- build
    let mut at_n: Vec<V3> = Vec::with_capacity(n);
    let mut at_ca: Vec<V3> = Vec::with_capacity(n);
    let mut at_c: Vec<V3> = Vec::with_capacity(n);
    let mut at_o: Vec<V3> = Vec::with_capacity(n);
    let tau = a_ncac.to_radians();
    at_n.push([0.0, 0.0, 0.0]);
    at_ca.push([l_nca, 0.0, 0.0]);
    at_c.push([l_nca - l_cac * tau.cos(), l_cac * tau.sin(), 0.0]);
    for i in 0..n {
        if i > 0 {
            let nn = place(at_n[i - 1], at_ca[i - 1], at_c[i - 1], l_cn, a_cacn, psi[i - 1]);
            let ca = place(at_ca[i - 1], at_c[i - 1], nn, l_nca, a_cnca, omega[i - 1]);
            let c = place(at_c[i - 1], nn, ca, l_cac, a_ncac, phi[i]);
            at_n.push(nn);
            at_ca.push(ca);
            at_c.push(c);
        }
        at_o.push(place(at_n[i], at_ca[i], at_c[i], l_co, a_caco, psi[i] + 180.0));
    }
    let all_finite = at_n.iter().chain(&at_ca).chain(&at_c).chain(&at_o).all(|p| p.iter().all(|x| x.is_finite()));
    if !all_finite {
        fail("the build produced a coordinate that is not a number", Some("check the bond lengths and bond angles: every angle must be well away from 0 and 180 deg"));
    }

    // ---- measure back from the coordinates
    let mut phi_m: Vec<Option<f64>> = vec![None; n];
    let mut psi_m: Vec<Option<f64>> = vec![None; n];
    let mut omega_m: Vec<Option<f64>> = vec![None; n];
    let mut ca_ca: Vec<f64> = Vec::with_capacity(n - 1);
    let (mut b_nca, mut b_cac, mut b_cn, mut b_co) = (vec![], vec![], vec![], vec![]);
    let (mut g_ncac, mut g_cacn, mut g_cnca, mut g_caco, mut g_ocn) = (vec![], vec![], vec![], vec![], vec![]);
    let mut max_dih_err = 0.0_f64;
    // A dihedral is measured only where its two bond angles are at least 1 degree from straight
    // (dihedral_checked's rule); a refusal leaves null in `built` and its reason here.
    let min_sin = 1f64.to_radians().sin();
    let mut refusals: Vec<Value> = vec![];
    let mut measure = |what: &str, residue: usize, p: [V3; 4], want: f64, max_err: &mut f64| measured(what, residue, p, want, min_sin, max_err, &mut refusals);
    for i in 0..n {
        b_nca.push(dist3(at_n[i], at_ca[i]));
        b_cac.push(dist3(at_ca[i], at_c[i]));
        b_co.push(dist3(at_c[i], at_o[i]));
        g_ncac.push(angle_deg(at_n[i], at_ca[i], at_c[i]));
        g_caco.push(angle_deg(at_ca[i], at_c[i], at_o[i]));
        if i > 0 {
            phi_m[i] = measure("phi", i + 1, [at_c[i - 1], at_n[i], at_ca[i], at_c[i]], phi[i], &mut max_dih_err);
        }
        if i + 1 < n {
            b_cn.push(dist3(at_c[i], at_n[i + 1]));
            g_cacn.push(angle_deg(at_ca[i], at_c[i], at_n[i + 1]));
            g_cnca.push(angle_deg(at_c[i], at_n[i + 1], at_ca[i + 1]));
            g_ocn.push(angle_deg(at_o[i], at_c[i], at_n[i + 1]));
            ca_ca.push(dist3(at_ca[i], at_ca[i + 1]));
            psi_m[i] = measure("psi", i + 1, [at_n[i], at_ca[i], at_c[i], at_n[i + 1]], psi[i], &mut max_dih_err);
            omega_m[i] = measure("omega", i + 1, [at_ca[i], at_c[i], at_n[i + 1], at_ca[i + 1]], omega[i], &mut max_dih_err);
        }
    }
    let dev = |xs: &[f64], want: f64| xs.iter().map(|x| (x - want).abs()).fold(0.0_f64, f64::max);
    let max_bond_err = dev(&b_nca, l_nca).max(dev(&b_cac, l_cac)).max(dev(&b_cn, l_cn)).max(dev(&b_co, l_co));
    let max_angle_err = dev(&g_ncac, a_ncac).max(dev(&g_cacn, a_cacn)).max(dev(&g_cnca, a_cnca)).max(dev(&g_caco, a_caco));
    let geometry_ok = max_bond_err < 1e-6 && max_angle_err < 1e-6 && max_dih_err < 1e-6 && refusals.is_empty();

    // ---- screw per step, and the chain's helix parameters when it is regular
    let frames: Vec<[V3; 3]> = (0..n).map(|i| frame(at_n[i], at_ca[i], at_c[i])).collect();
    let steps: Vec<Screw> = (0..n - 1).map(|i| screw(&frames[i], at_ca[i], &frames[i + 1], at_ca[i + 1])).collect();
    let same = |xs: &[f64]| xs.windows(2).all(|w| ang_diff(w[0], w[1]).abs() < 1e-9);
    let regular = same(&psi[..n - 1]) && same(&omega[..n - 1]) && same(&phi[1..]);
    let half_turn = |s: &Screw| (s.theta.abs() - std::f64::consts::PI).abs() < 1e-7;
    let (rise, per_turn, rot_deg, radius, pitch, handedness): (Option<f64>, Option<f64>, Option<f64>, Option<f64>, Option<f64>, Value) = if regular {
        let s = &steps[0];
        if s.theta.abs() < 1e-9 {
            (Some(s.rise), None, Some(0.0), None, None, json!("none"))
        } else {
            let per = 2.0 * std::f64::consts::PI / s.theta.abs();
            let hand = if half_turn(s) {
                "none"
            } else if s.theta > 0.0 {
                "right"
            } else {
                "left"
            };
            let rot = if half_turn(s) { 180.0 } else { s.theta.to_degrees() };
            (Some(s.rise), Some(per), Some(rot), Some(s.radius), Some(s.rise * per), json!(hand))
        }
    } else {
        (None, None, None, None, None, Value::Null)
    };

    // ---- size
    let end_to_end = dist3(at_ca[0], at_ca[n - 1]);
    let end_n_c = dist3(at_n[0], at_c[n - 1]);
    let rg_ca = rg(&at_ca);
    let all_atoms: Vec<V3> = (0..n).flat_map(|i| [at_n[i], at_ca[i], at_c[i], at_o[i]]).collect();
    let rg_bb = rg(&all_atoms);
    let contour: f64 = ca_ca.iter().sum();

    // ---- hydrogen-bond geometry of the helices: O(i) to N(i+3) and N(i+4)
    let mean_on = |k: usize| -> Option<f64> {
        if n <= k {
            return None;
        }
        Some((0..n - k).map(|i| dist3(at_o[i], at_n[i + k])).sum::<f64>() / (n - k) as f64)
    };

    // ---- closest approach of atoms in residues two or more apart
    let mut min_nb = f64::INFINITY;
    let mut min_pair = (0usize, 0usize);
    for i in 0..n {
        for j in i + 2..n {
            for a in 0..4 {
                for b in 0..4 {
                    let d = dist3(all_atoms[4 * i + a], all_atoms[4 * j + b]);
                    if d < min_nb {
                        min_nb = d;
                        min_pair = (i + 1, j + 1);
                    }
                }
            }
        }
    }
    let mut warnings: Vec<String> = vec![];
    if min_nb < 2.2 {
        warnings.push(format!("atoms of residues {} and {} come within {:.2} A: these angles fold the chain into itself", min_pair.0, min_pair.1, min_nb));
    }
    if omega[..n - 1].iter().any(|w| w.abs() < 150.0 && w.abs() > 30.0) {
        warnings.push("an omega is far from both trans (180) and cis (0): the peptide bond is twisted out of plane".into());
    }
    if !regular {
        warnings.push("phi, psi or omega change along the chain: there is no single helix, so rise and residues per turn are not reported".into());
    }
    if !refusals.is_empty() {
        warnings.push(format!("{} dihedral(s) could not be measured back (collinear atoms); see dihedral_refusals", refusals.len()));
    }
    if !geometry_ok {
        warnings.push("the built atoms do not reproduce the requested geometry to 1e-6".into());
    }

    // ---- files: PDB centred on the centroid, residue table, atom table, scene
    let mut cen = [0.0; 3];
    for p in &all_atoms {
        cen = add3(cen, *p);
    }
    cen = scale(cen, 1.0 / all_atoms.len() as f64);
    let names = [" N  ", " CA ", " C  ", " O  "];
    let els = ["N", "C", "C", "O"];
    let mut pdb = String::new();
    let _ = writeln!(pdb, "REMARK   1 bench backbone_build: {n} residues, preset {preset}, N CA C O only, ideal geometry");
    let mut atoms_csv = String::from("serial,atom,residue,resseq,x_A,y_A,z_A\n");
    let mut serial = 0;
    for i in 0..n {
        let res = aa1_to_3(seq[i]).to_ascii_uppercase();
        for a in 0..4 {
            serial += 1;
            let p = sub3(all_atoms[4 * i + a], cen);
            let _ = writeln!(pdb, "ATOM  {:>5} {} {:>3} A{:>4}    {:8.3}{:8.3}{:8.3}{:6.2}{:6.2}          {:>2}", serial, names[a], res, i + 1, p[0], p[1], p[2], 1.0, 0.0, els[a]);
            let _ = writeln!(atoms_csv, "{},{},{},{},{:.6},{:.6},{:.6}", serial, names[a].trim(), res, i + 1, p[0], p[1], p[2]);
        }
    }
    let last = aa1_to_3(seq[n - 1]).to_ascii_uppercase();
    let _ = writeln!(pdb, "TER   {:>5}      {:>3} A{:>4}", serial + 1, last, n);
    pdb.push_str("END\n");
    let mut res_csv = String::from("resseq,residue,phi_in_deg,psi_in_deg,omega_in_deg,phi_built_deg,psi_built_deg,omega_built_deg,ca_ca_next_A,step_rotation_deg,step_rise_A\n");
    for i in 0..n {
        let st = steps.get(i);
        let _ = writeln!(
            res_csv,
            "{},{},{},{},{},{},{},{},{},{},{}",
            i + 1,
            aa1_to_3(seq[i]).to_ascii_uppercase(),
            if i > 0 { format!("{:.4}", phi[i]) } else { String::new() },
            format!("{:.4}", psi[i]),
            if i + 1 < n { format!("{:.4}", omega[i]) } else { String::new() },
            csv_num(phi_m[i], 6),
            csv_num(psi_m[i], 6),
            csv_num(omega_m[i], 6),
            csv_num(ca_ca.get(i).copied(), 6),
            csv_num(st.map(|s| s.theta.to_degrees()), 6),
            csv_num(st.map(|s| s.rise), 6),
        );
    }
    let write = |name: &str, text: &str| {
        if let Err(e) = std::fs::write(out(name), text) {
            fail(&format!("cannot write out/{name}: {e}"), None);
        }
    };
    write("backbone.pdb", &pdb);
    write("residues.csv", &res_csv);
    write("atoms.csv", &atoms_csv);

    // 3D scene: atoms as balls, bonds as sticks, a grey CA trace.
    let f32p = |p: V3| -> [f32; 3] {
        let q = sub3(p, cen);
        [q[0] as f32, q[1] as f32, q[2] as f32]
    };
    let colors: [[u8; 3]; 4] = [[48, 80, 248], [90, 90, 90], [90, 90, 90], [240, 40, 40]];
    let mut balls = Mesh::new("atoms");
    let mut sticks = Mesh::new("bonds");
    for i in 0..n {
        for a in 0..4 {
            sphere(&mut balls, f32p(all_atoms[4 * i + a]), 0.32, colors[a], 6, 10);
        }
        cylinder(&mut sticks, f32p(at_n[i]), f32p(at_ca[i]), 0.1, [170, 170, 170], 8);
        cylinder(&mut sticks, f32p(at_ca[i]), f32p(at_c[i]), 0.1, [170, 170, 170], 8);
        cylinder(&mut sticks, f32p(at_c[i]), f32p(at_o[i]), 0.1, [170, 170, 170], 8);
        if i + 1 < n {
            cylinder(&mut sticks, f32p(at_c[i]), f32p(at_n[i + 1]), 0.1, [170, 170, 170], 8);
        }
    }
    let mut sc = Scene::new(&format!("backbone, {n} residues ({preset})"), "Å");
    sc.meshes.push(balls);
    sc.meshes.push(sticks);
    if let Ok(bytes) = sc.to_glb() {
        let _ = std::fs::write(out("scene.glb"), bytes);
    }

    let list = |xs: &[Option<f64>]| -> Value { Value::Array(xs.iter().map(|x| opt(*x)).collect()) };
    done(json!({
        "n_residues": n,
        "n_atoms": 4 * n,
        "sequence": seq.iter().collect::<String>(),
        "preset": preset,
        "regular": regular,
        "geometry_ok": geometry_ok,
        "clash_free": !(min_nb < 2.2),
        "ok": geometry_ok && !(min_nb < 2.2),
        "warnings": warnings,
        "handedness": handedness,
        "rise_A": opt(rise),
        "residues_per_turn": opt(per_turn),
        "rotation_per_residue_deg": opt(rot_deg),
        "pitch_A": opt(pitch),
        "radius_ca_A": opt(radius),
        "end_to_end_A": finite_json(end_to_end),
        "end_to_end_n_c_A": finite_json(end_n_c),
        "contour_ca_A": finite_json(contour),
        "rg_ca_A": finite_json(rg_ca),
        "rg_backbone_A": finite_json(rg_bb),
        "ca_ca_A": min_max(&ca_ca),
        "o_n_i3_A": opt(mean_on(3)),
        "o_n_i4_A": opt(mean_on(4)),
        "min_nonbonded_A": if min_nb.is_finite() { finite_json(min_nb) } else { Value::Null },
        "built": {
            "phi_deg": list(&phi_m),
            "psi_deg": list(&psi_m),
            "omega_deg": list(&omega_m),
        },
        "bond_lengths_A": {
            "n_ca": min_max(&b_nca),
            "ca_c": min_max(&b_cac),
            "c_n": min_max(&b_cn),
            "c_o": min_max(&b_co),
        },
        "bond_angles_deg": {
            "n_ca_c": min_max(&g_ncac),
            "ca_c_n": min_max(&g_cacn),
            "c_n_ca": min_max(&g_cnca),
            "ca_c_o": min_max(&g_caco),
            "o_c_n": min_max(&g_ocn),
        },
        "max_dihedral_error_deg": finite_json(max_dih_err),
        "dihedral_refusals": refusals,
        "max_bond_error_A": finite_json(max_bond_err),
        "max_angle_error_deg": finite_json(max_angle_err),
        "files": ["backbone.pdb", "residues.csv", "atoms.csv", "scene.glb"],
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    // The schema keeps every bond angle between 90 and 150 degrees, so a built chain never has
    // collinear atoms; these tests reach the refusal directly.
    #[test]
    fn collinear_atoms_are_refused_not_read_from_noise() {
        let (mut err, mut refusals) = (0.0, vec![]);
        let straight = [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [2.0, 0.0, 0.0], [2.0, 1.0, 0.0]];
        assert_eq!(measured("psi", 3, straight, 180.0, 1f64.to_radians().sin(), &mut err, &mut refusals), None);
        assert_eq!(refusals.len(), 1);
        assert_eq!(refusals[0]["angle"], "psi");
        assert_eq!(refusals[0]["residue"], 3);
        assert!(refusals[0]["reason"].as_str().unwrap().contains("collinear"), "{}", refusals[0]);
        assert_eq!(err, 0.0, "a refused angle adds no error");
    }

    #[test]
    fn planar_trans_is_plus_180() {
        let (mut err, mut refusals) = (0.0, vec![]);
        // a planar zigzag in z = 0, trans: the sine term is an exact zero
        let trans = [[0.0, 1.0, 0.0], [0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [1.0, -1.0, 0.0]];
        let v = measured("omega", 1, trans, 180.0, 1f64.to_radians().sin(), &mut err, &mut refusals).unwrap();
        assert_eq!(v.to_bits(), 180f64.to_bits());
        assert!(refusals.is_empty());
        assert_eq!(err, 0.0);
    }
}
