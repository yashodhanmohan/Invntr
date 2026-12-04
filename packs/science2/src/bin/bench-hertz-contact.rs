#![forbid(unsafe_code)]
//! Hertz contact of two elastic bodies: sphere on flat, sphere on sphere, cylinder on flat and
//! parallel cylinders (frictionless, smooth, small strains, contact much smaller than the radii).
//!
//! Closed forms (Hertz 1882; K. L. Johnson, Contact Mechanics, 1985, chapters 3 and 4):
//!   1/E* = (1-nu1^2)/E1 + (1-nu2^2)/E2,   1/R = 1/R1 + 1/R2 (a flat has 1/R2 = 0, a cup R2 < 0)
//!   point:  a = (3 F R / (4 E*))^(1/3),  p0 = 3 F / (2 pi a^2),  approach = a^2 / R,  dF/d(approach) = 2 E* a
//!   line:   b = sqrt(4 F R / (pi L E*)), p0 = 2 F / (pi b L)
//! Stress on the load axis at depth z (zeta = z/a or z/b), compression negative:
//!   point:  s_r = s_t = -p0 { (1+nu) [1 - zeta atan(1/zeta)] - 1 / (2 (1+zeta^2)) },  s_z = -p0 / (1+zeta^2)
//!   line:   s_x = -p0 { (1+2 zeta^2)/sqrt(1+zeta^2) - 2 zeta },  s_z = -p0 / sqrt(1+zeta^2),
//!           s_y = nu (s_x + s_z)   (plane strain)
//! The largest shear (half the largest difference of principal stresses) and the largest von Mises
//! stress are found on that axis by a scan and a golden-section refinement, per body, since each
//! body's Poisson ratio enters its own stresses. No table is used.

use bench_protocol::{Request, done, fail, out};
use bench_science::finite_json;
use serde_json::{Map, Value, json};
use std::f64::consts::PI;

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Point,
    Line,
}

/// Principal stresses on the load axis over the peak pressure, at depth `zeta` (in contact radii or
/// half-widths): [lateral in the plane, lateral out of the plane, axial].
fn axis_stress(kind: Kind, zeta: f64, nu: f64) -> [f64; 3] {
    let q = 1.0 + zeta * zeta;
    match kind {
        Kind::Point => {
            // atan2(1, zeta) is atan(1/zeta) and stays pi/2 at the surface.
            let lateral = -((1.0 + nu) * (1.0 - zeta * 1f64.atan2(zeta)) - 0.5 / q);
            [lateral, lateral, -1.0 / q]
        }
        Kind::Line => {
            let s = q.sqrt();
            // (1+2 zeta^2)/s - 2 zeta = (s - zeta)^2 / s = 1 / (s (s + zeta)^2): no cancellation.
            let sx = -1.0 / (s * (s + zeta) * (s + zeta));
            let sz = -1.0 / s;
            [sx, nu * (sx + sz), sz]
        }
    }
}

/// (largest shear, von Mises) of three principal stresses.
fn shear_vm(s: [f64; 3]) -> (f64, f64) {
    let hi = s[0].max(s[1]).max(s[2]);
    let lo = s[0].min(s[1]).min(s[2]);
    let vm = (0.5 * ((s[0] - s[1]).powi(2) + (s[1] - s[2]).powi(2) + (s[2] - s[0]).powi(2))).sqrt();
    ((hi - lo) / 2.0, vm)
}

/// Largest value of `f` on [0, hi]: a scan of `n` cells, then golden section around the best point.
/// Returns (where, value). A maximum at the surface is returned as exactly 0.
fn maximise(f: &dyn Fn(f64) -> f64, hi: f64, n: usize) -> (f64, f64) {
    let h = hi / n as f64;
    let (mut bi, mut bv) = (0usize, f(0.0));
    for i in 1..=n {
        let v = f(i as f64 * h);
        if v > bv {
            bv = v;
            bi = i;
        }
    }
    let mut lo = if bi == 0 { 0.0 } else { (bi - 1) as f64 * h };
    let mut up = if bi == n { hi } else { (bi + 1) as f64 * h };
    let g = (5f64.sqrt() - 1.0) / 2.0;
    let mut x1 = up - g * (up - lo);
    let mut x2 = lo + g * (up - lo);
    let (mut f1, mut f2) = (f(x1), f(x2));
    for _ in 0..200 {
        if f1 < f2 {
            lo = x1;
            x1 = x2;
            f1 = f2;
            x2 = lo + g * (up - lo);
            f2 = f(x2);
        } else {
            up = x2;
            x2 = x1;
            f2 = f1;
            x1 = up - g * (up - lo);
            f1 = f(x1);
        }
        if up - lo < 1e-13 {
            break;
        }
    }
    let xm = 0.5 * (lo + up);
    let mut best = (bi as f64 * h, bv);
    for (x, v) in [(xm, f(xm)), (x1, f1), (x2, f2)] {
        if v > best.1 {
            best = (x, v);
        }
    }
    best
}

fn num(req: &Request, key: &str, default: f64) -> f64 {
    match req.inputs.get(key) {
        None | Some(Value::Null) => default,
        Some(v) => match v.as_f64() {
            Some(x) if x.is_finite() => x,
            _ => fail(&format!("input '{key}' must be a finite number, got {v}"), Some(&format!("write for example {key}={default}"))),
        },
    }
}

/// Nine significant figures, readable by any csv reader.
fn g9(x: f64) -> String {
    if x == 0.0 { "0".into() } else { format!("{x:.8e}") }
}

struct Body {
    nu: f64,
    yield_mpa: f64,
}

fn main() {
    let req = Request::read();

    let geometry = match req.inputs.get("geometry") {
        None | Some(Value::Null) => "sphere_on_flat".to_string(),
        Some(Value::String(s)) => s.clone(),
        Some(v) => fail(&format!("input 'geometry' must be a string, got {v}"), Some("write for example geometry='\"sphere_on_flat\"'")),
    };
    let (kind, two_radii) = match geometry.as_str() {
        "sphere_on_flat" => (Kind::Point, false),
        "sphere_on_sphere" => (Kind::Point, true),
        "cylinder_on_flat" => (Kind::Line, false),
        "parallel_cylinders" => (Kind::Line, true),
        other => fail(
            &format!("unknown geometry '{other}'"),
            Some("write geometry as one of \"sphere_on_flat\", \"sphere_on_sphere\", \"cylinder_on_flat\", \"parallel_cylinders\""),
        ),
    };

    let force = num(&req, "force_N", 100.0);
    let r1 = num(&req, "radius1_mm", 10.0);
    let r2 = num(&req, "radius2_mm", 10.0);
    let length = num(&req, "length_mm", 10.0);
    let e1_gpa = num(&req, "modulus1_GPa", 210.0);
    let e2_gpa = num(&req, "modulus2_GPa", 210.0);
    let nu1 = num(&req, "poisson1", 0.3);
    let nu2 = num(&req, "poisson2", 0.3);
    let y1 = num(&req, "yield1_MPa", 0.0);
    let y2 = num(&req, "yield2_MPa", 0.0);
    let probe = num(&req, "probe_depth_mm", 0.0);
    let limit = num(&req, "small_contact_limit", 0.1);

    if force <= 0.0 {
        fail(&format!("force_N must be above 0 N (the bodies are pressed together), got {force}"), Some("write the normal load as a positive number, for example force_N=100"));
    }
    if r1 <= 0.0 {
        fail(&format!("radius1_mm must be above 0 mm (body 1 is the convex one), got {r1}"), Some("write the radius of the ball or roller, for example radius1_mm=10"));
    }
    if two_radii {
        if r2 == 0.0 {
            fail("radius2_mm is 0 mm: a body cannot have zero radius", Some("give body 2 a radius (negative for a cup or groove), or use geometry=\"sphere_on_flat\" / \"cylinder_on_flat\" for a flat"));
        }
        if r2 < 0.0 && -r2 <= r1 {
            fail(
                &format!("a concave body 2 (radius2_mm = {r2}) must be wider than body 1 (radius1_mm = {r1}): the ball does not fit in the cup"),
                Some(&format!("write radius2_mm below {}", -r1)),
            );
        }
    }
    if kind == Kind::Line && length <= 0.0 {
        fail(&format!("length_mm must be above 0 mm, got {length}"), Some("write the length of the line of contact, for example length_mm=10"));
    }
    for (key, e) in [("modulus1_GPa", e1_gpa), ("modulus2_GPa", e2_gpa)] {
        if e <= 0.0 {
            fail(&format!("{key} must be above 0 GPa, got {e}"), Some("write Young's modulus in GPa, for example 210 for steel; 1e6 stands for a rigid body"));
        }
    }
    for (key, nu) in [("poisson1", nu1), ("poisson2", nu2)] {
        if !(0.0..=0.5).contains(&nu) {
            fail(&format!("{key} must lie between 0 and 0.5, got {nu}"), Some("write Poisson's ratio, for example 0.3 for steel"));
        }
    }
    for (key, y) in [("yield1_MPa", y1), ("yield2_MPa", y2)] {
        if y < 0.0 {
            fail(&format!("{key} must be 0 MPa (not checked) or above, got {y}"), Some("write the yield strength in MPa, or 0 to skip the yield check"));
        }
    }
    if probe < 0.0 {
        fail(&format!("probe_depth_mm must be 0 mm or deeper, got {probe}"), Some("write the depth below the surface as a positive number of millimetres"));
    }
    if limit <= 0.0 {
        fail(&format!("small_contact_limit must be above 0, got {limit}"), Some("write the largest contact size over radius you accept, for example 0.1"));
    }

    // Everything below is in N, mm and MPa.
    let (e1, e2) = (e1_gpa * 1000.0, e2_gpa * 1000.0);
    let e_star = 1.0 / ((1.0 - nu1 * nu1) / e1 + (1.0 - nu2 * nu2) / e2);
    let r_eff = if two_radii { 1.0 / (1.0 / r1 + 1.0 / r2) } else { r1 };

    // `size` is the contact radius a (point) or the half-width b (line).
    let (size, p0, pm, area) = match kind {
        Kind::Point => {
            let a = (3.0 * force * r_eff / (4.0 * e_star)).cbrt();
            (a, 3.0 * force / (2.0 * PI * a * a), force / (PI * a * a), PI * a * a)
        }
        Kind::Line => {
            let b = (4.0 * force * r_eff / (PI * length * e_star)).sqrt();
            (b, 2.0 * force / (PI * b * length), force / (2.0 * b * length), 2.0 * b * length)
        }
    };
    if !(size.is_finite() && size > 0.0 && p0.is_finite() && p0 > 0.0 && r_eff.is_finite() && e_star.is_finite()) {
        fail("the inputs give a contact that cannot be computed (a number overflowed or vanished)", Some("check the magnitudes: force in N, radii and length in mm, moduli in GPa"));
    }
    let (approach, stiffness) = match kind {
        Kind::Point => (Some(size * size / r_eff), Some(2.0 * e_star * size)),
        Kind::Line => (None, None),
    };
    // Load exponent of the stresses: p0 grows as F^(1/3) (point) or F^(1/2) (line).
    let load_power = if kind == Kind::Point { 3.0 } else { 2.0 };

    let bodies = [Body { nu: nu1, yield_mpa: y1 }, Body { nu: nu2, yield_mpa: y2 }];
    let zeta_probe = probe / size;
    let mut rows = Map::new();
    let mut warnings: Vec<String> = vec![];
    let mut worst_shear: Option<(usize, f64, f64)> = None; // (body, zeta, shear / p0)
    let mut worst_vm: Option<(usize, f64, f64)> = None;
    let mut yield_load: Option<f64> = None;
    let mut min_margin: Option<f64> = None;
    let mut edge_tension: Option<f64> = None;
    for (i, body) in bodies.iter().enumerate() {
        let nu = body.nu;
        let shear = |z: f64| shear_vm(axis_stress(kind, z, nu)).0;
        let mises = |z: f64| shear_vm(axis_stress(kind, z, nu)).1;
        // Both fall off beyond a few contact sizes; 6 is far past either maximum for 0 <= nu <= 0.5.
        let (zs, ts) = maximise(&shear, 6.0, 3000);
        let (zv, tv) = maximise(&mises, 6.0, 3000);
        if worst_shear.is_none_or(|w| ts > w.2) {
            worst_shear = Some((i, zs, ts));
        }
        if worst_vm.is_none_or(|w| tv > w.2) {
            worst_vm = Some((i, zv, tv));
        }
        let sp = axis_stress(kind, zeta_probe, nu);
        let (tp, vp) = shear_vm(sp);
        let mut row = Map::new();
        row.insert("poisson".into(), json!(nu));
        row.insert("max_shear_MPa".into(), finite_json(ts * p0));
        row.insert("max_shear_depth_mm".into(), finite_json(zs * size));
        row.insert("max_shear_over_p0".into(), finite_json(ts));
        row.insert("max_shear_depth_ratio".into(), finite_json(zs));
        row.insert("max_von_mises_MPa".into(), finite_json(tv * p0));
        row.insert("max_von_mises_depth_mm".into(), finite_json(zv * size));
        row.insert("max_von_mises_over_p0".into(), finite_json(tv));
        row.insert("max_von_mises_depth_ratio".into(), finite_json(zv));
        // The yield onset in peak pressure over yield strength (1.60 for a ball, 1.79 for a roller at nu = 0.3).
        row.insert("yield_onset_p0_over_yield".into(), finite_json(1.0 / tv));
        if kind == Kind::Point {
            // Radial tension at the edge of the contact circle, the largest tensile stress: (1-2 nu) p0 / 3.
            let t = (1.0 - 2.0 * nu) * p0 / 3.0;
            row.insert("edge_tension_MPa".into(), finite_json(t));
            edge_tension = Some(edge_tension.map_or(t, |x: f64| x.max(t)));
        }
        row.insert("probe_lateral_stress_MPa".into(), finite_json(sp[0] * p0));
        row.insert("probe_out_of_plane_stress_MPa".into(), finite_json(sp[1] * p0));
        row.insert("probe_shear_MPa".into(), finite_json(tp * p0));
        row.insert("probe_shear_over_p0".into(), finite_json(tp));
        row.insert("probe_von_mises_MPa".into(), finite_json(vp * p0));
        if body.yield_mpa > 0.0 {
            let margin = body.yield_mpa / (tv * p0);
            let fy = force * margin.powf(load_power);
            let ok = margin >= 1.0;
            row.insert("yield_MPa".into(), json!(body.yield_mpa));
            row.insert("yield_margin".into(), finite_json(margin));
            row.insert("yield_load_N".into(), finite_json(fy));
            row.insert("yield_check".into(), json!(if ok { "elastic" } else { "yields" }));
            row.insert("ok".into(), json!(ok));
            if !ok {
                warnings.push(format!(
                    "body {} yields below the surface: von Mises {:.4} MPa at depth {:.4} mm against a yield strength of {} MPa (first yield at {:.4} N)",
                    i + 1,
                    tv * p0,
                    zv * size,
                    body.yield_mpa,
                    fy
                ));
            }
            yield_load = Some(yield_load.map_or(fy, |x: f64| x.min(fy)));
            min_margin = Some(min_margin.map_or(margin, |x: f64| x.min(margin)));
        } else {
            row.insert("yield_MPa".into(), Value::Null);
            row.insert("yield_margin".into(), Value::Null);
            row.insert("yield_load_N".into(), Value::Null);
            row.insert("yield_check".into(), json!("not checked"));
            row.insert("ok".into(), json!(true));
        }
        rows.insert(format!("body_{}", i + 1), Value::Object(row));
    }

    // Hertz treats each body as a half-space: the contact must stay small against every radius.
    let smallest_radius = if two_radii { r1.min(r2.abs()) } else { r1 };
    let size_ratio = size / smallest_radius;
    let small_ok = size_ratio <= limit;
    if !small_ok {
        warnings.push(format!(
            "the contact is not small: {} {:.4} mm is {:.3} of the smallest radius {} mm (limit {}); Hertz's half-space assumption is strained",
            if kind == Kind::Point { "radius" } else { "half-width" },
            size,
            size_ratio,
            smallest_radius,
            limit
        ));
    }
    let all_ok = warnings.is_empty();
    let yield_check = match (y1 > 0.0 || y2 > 0.0, min_margin) {
        (true, Some(m)) if m >= 1.0 => "elastic",
        (true, _) => "yields",
        _ => "not checked (no yield strength given)",
    };

    let (wb, wz, wt) = worst_shear.unwrap_or((0, 0.0, 0.0));
    let (vb, vz, vt) = worst_vm.unwrap_or((0, 0.0, 0.0));
    let axial_probe = axis_stress(kind, zeta_probe, 0.0)[2] * p0;

    // Curves: stress down the load axis, and the pressure across the contact.
    let mut csv = String::from(
        "depth_mm,depth_ratio,axial_stress_MPa,body1_lateral_stress_MPa,body1_out_of_plane_stress_MPa,body1_shear_MPa,body1_von_mises_MPa,body2_lateral_stress_MPa,body2_out_of_plane_stress_MPa,body2_shear_MPa,body2_von_mises_MPa\n",
    );
    for i in 0..=200 {
        let z = i as f64 * 0.02;
        let s1 = axis_stress(kind, z, nu1);
        let s2 = axis_stress(kind, z, nu2);
        let (t1, v1) = shear_vm(s1);
        let (t2, v2) = shear_vm(s2);
        let cells = [z * size, z, s1[2] * p0, s1[0] * p0, s1[1] * p0, t1 * p0, v1 * p0, s2[0] * p0, s2[1] * p0, t2 * p0, v2 * p0];
        csv.push_str(&cells.iter().map(|x| g9(*x)).collect::<Vec<_>>().join(","));
        csv.push('\n');
    }
    if let Err(e) = std::fs::write(out("subsurface.csv"), csv) {
        fail(&format!("cannot write out/subsurface.csv: {e}"), None);
    }
    let mut csv = String::from("position_mm,position_ratio,pressure_MPa\n");
    for i in -50..=50 {
        let x = i as f64 / 50.0;
        let p = p0 * (1.0 - x * x).max(0.0).sqrt();
        csv.push_str(&format!("{},{},{}\n", g9(x * size), g9(x), g9(p)));
    }
    if let Err(e) = std::fs::write(out("pressure.csv"), csv) {
        fail(&format!("cannot write out/pressure.csv: {e}"), None);
    }

    let opt = |x: Option<f64>| x.map_or(Value::Null, finite_json);
    let mut v = Map::new();
    v.insert("geometry".into(), json!(geometry));
    v.insert("contact_type".into(), json!(if kind == Kind::Point { "point (circle)" } else { "line (strip)" }));
    v.insert("effective_modulus_GPa".into(), finite_json(e_star / 1000.0));
    v.insert("effective_radius_mm".into(), finite_json(r_eff));
    match kind {
        Kind::Point => v.insert("contact_radius_mm".into(), finite_json(size)),
        Kind::Line => v.insert("contact_half_width_mm".into(), finite_json(size)),
    };
    v.insert("contact_size_mm".into(), finite_json(size));
    v.insert("contact_area_mm2".into(), finite_json(area));
    v.insert("peak_pressure_MPa".into(), finite_json(p0));
    v.insert("mean_pressure_MPa".into(), finite_json(pm));
    v.insert("approach_mm".into(), opt(approach));
    v.insert("stiffness_N_per_mm".into(), opt(stiffness));
    v.insert("max_shear_MPa".into(), finite_json(wt * p0));
    v.insert("max_shear_depth_mm".into(), finite_json(wz * size));
    v.insert("max_shear_over_p0".into(), finite_json(wt));
    v.insert("max_shear_depth_ratio".into(), finite_json(wz));
    v.insert("max_shear_body".into(), json!(format!("body_{}", wb + 1)));
    v.insert("max_von_mises_MPa".into(), finite_json(vt * p0));
    v.insert("max_von_mises_depth_mm".into(), finite_json(vz * size));
    v.insert("max_von_mises_over_p0".into(), finite_json(vt));
    v.insert("max_von_mises_body".into(), json!(format!("body_{}", vb + 1)));
    v.insert("edge_tension_MPa".into(), opt(edge_tension));
    v.insert("probe_depth_mm".into(), json!(probe));
    v.insert("probe_depth_ratio".into(), finite_json(zeta_probe));
    v.insert("probe_axial_stress_MPa".into(), finite_json(axial_probe));
    v.insert("size_ratio".into(), finite_json(size_ratio));
    v.insert("small_contact_ok".into(), json!(small_ok));
    v.insert("yield_check".into(), json!(yield_check));
    v.insert("min_yield_margin".into(), opt(min_margin));
    v.insert("yield_load_N".into(), opt(yield_load));
    v.insert("bodies".into(), Value::Object(rows));
    v.insert("all_ok".into(), json!(all_ok));
    v.insert("warnings".into(), json!(warnings));
    let mut notes = vec![
        "Frictionless, smooth, elastic bodies; stresses are those on the load axis, compression negative.".to_string(),
        "The largest shear is half the largest difference of principal stresses (Tresca).".to_string(),
    ];
    if kind == Kind::Line {
        notes.push("Line contact is plane strain; the stress rise at the ends of a finite roller is not modelled.".to_string());
        notes.push("approach_mm is null: in two-dimensional Hertz contact the approach depends on the bulk shape of the bodies, not on the contact alone.".to_string());
    }
    if two_radii && r2 < 0.0 {
        notes.push("Body 2 is concave (negative radius): a conforming contact, where Hertz holds only while the contact stays small.".to_string());
    }
    v.insert("notes".into(), json!(notes));
    done(Value::Object(v));
}
