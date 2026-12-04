#![forbid(unsafe_code)]
//! Helical compression spring of round wire: rate, deflection, shear stress, solid length and
//! clash allowance, buckling, surge frequency, safety factor.
//!
//! Closed forms (Wahl, "Mechanical Springs"; Shigley, "Mechanical Engineering Design", ch. 10):
//!   rate            k   = G d^4 / (8 D^3 Na)
//!   shear stress    tau = K 8 F D / (pi d^3), with C = D/d and
//!                   Wahl          Kw = (4C - 1)/(4C - 4) + 0.615/C   (curvature + direct shear)
//!                   Bergstrasser  KB = (4C + 2)/(4C - 3)
//!                   direct shear  Ks = (2C + 1)/(2C)                 (static loading only)
//!   end coils       plain: Nt = Na, Ls = d (Nt + 1), p = (L0 - d)/Na
//!                   plain and ground: Nt = Na + 1, Ls = d Nt, p = L0/(Na + 1)
//!                   squared: Nt = Na + 2, Ls = d (Nt + 1), p = (L0 - 3d)/Na
//!                   squared and ground: Nt = Na + 2, Ls = d Nt, p = (L0 - 2d)/Na
//!   buckling        y_cr = L0 C1 [1 - sqrt(1 - C2/lambda^2)], lambda = alpha L0/D,
//!                   C1 = E/(2(E - G)), C2 = 2 pi^2 (E - G)/(2G + E);
//!                   never buckles when L0 < (pi D/alpha) sqrt(2(E - G)/(2G + E))
//!   surge           f = (1/2) sqrt(k/m) between two plates, (1/4) sqrt(k/m) with one end free,
//!                   m = rho (pi d^2/4)(pi D Na), the mass of the active coils
//! Material figures (G, E, density, allowable shear stress) are inputs: no strength table is
//! built in.

use bench_protocol::{Request, done, fail, out};
use bench_scene::{Finish, Mesh, Scene, cylinder};
use bench_science::finite_json;
use serde_json::{Value, json};
use std::f64::consts::PI;
use std::fmt::Write as _;

fn need(req: &Request, key: &str) -> f64 {
    let Some(x) = req.f64(key) else {
        fail(&format!("input '{key}' is missing or not a number"), Some(&format!("give '{key}' as a plain number")));
    };
    if !x.is_finite() {
        fail(&format!("input '{key}' is not a finite number"), Some(&format!("give '{key}' as a plain finite number")));
    }
    x
}

fn positive(req: &Request, key: &str, unit: &str) -> f64 {
    let x = need(req, key);
    if x <= 0.0 {
        fail(&format!("input '{key}' must be greater than 0 {unit}, got {x}"), Some(&format!("give '{key}' as a positive number in {unit}")));
    }
    x
}

fn optional(req: &Request, key: &str, unit: &str) -> Option<f64> {
    match req.inputs.get(key) {
        None | Some(Value::Null) => None,
        Some(v) => {
            let Some(x) = v.as_f64().filter(|x| x.is_finite()) else {
                fail(&format!("input '{key}' must be a number in {unit}"), Some(&format!("give '{key}' as a positive number in {unit}, or leave it out")));
            };
            if x <= 0.0 {
                fail(&format!("input '{key}' must be greater than 0 {unit}, got {x}"), Some(&format!("give '{key}' as a positive number in {unit}, or leave it out")));
            }
            Some(x)
        }
    }
}

fn main() {
    let req = Request::read();

    let d = positive(&req, "wire_diameter_mm", "mm");
    let dm = positive(&req, "mean_coil_diameter_mm", "mm");
    let na = positive(&req, "active_coils", "coils");
    let g_gpa = positive(&req, "shear_modulus_GPa", "GPa");
    let e_gpa = positive(&req, "elastic_modulus_GPa", "GPa");
    let l0 = positive(&req, "free_length_mm", "mm");
    let load = need(&req, "load_N");
    let rho = positive(&req, "density_kg_per_m3", "kg/m^3");
    let min_sf = positive(&req, "min_safety_factor", "(a ratio)");
    let min_clash = need(&req, "min_clash_allowance");
    let allowable = optional(&req, "allowable_shear_MPa", "MPa");
    let f_op = optional(&req, "operating_frequency_Hz", "Hz");
    let min_surge = positive(&req, "min_surge_ratio", "(a ratio)");
    let end_type = req.str("end_type").unwrap_or("squared_ground").to_string();
    let end_fixity = req.str("end_fixity").unwrap_or("fixed_fixed").to_string();

    if load < 0.0 {
        fail(&format!("input 'load_N' must be 0 N or more (a compressive load), got {load}"), Some("give the compressive load as a positive number of newtons"));
    }
    if min_clash < 0.0 {
        fail(&format!("input 'min_clash_allowance' must be 0 or more, got {min_clash}"), Some("give the fraction of the working deflection kept in reserve before the coils touch, for example 0.15"));
    }
    if dm <= d {
        fail(
            &format!("the mean coil diameter ({dm} mm) must be larger than the wire diameter ({d} mm): the spring index C = D/d must exceed 1"),
            Some(&format!("give 'mean_coil_diameter_mm' as the outside diameter minus the wire diameter; springs are usually wound at C = 4 to 12, so {:.4} to {:.4} mm for this wire", 4.0 * d, 12.0 * d)),
        );
    }
    if e_gpa <= g_gpa {
        fail(
            &format!("the elastic modulus ({e_gpa} GPa) must be larger than the shear modulus ({g_gpa} GPa)"),
            Some("for an isotropic metal E = 2 G (1 + nu), so E lies between 2 G and 3 G; steel is about E = 207 GPa, G = 79.3 GPa"),
        );
    }

    // End coils: total coils, solid length, pitch (geometry of how the last coil is closed/ground).
    let (nt, ls, pitch) = match end_type.as_str() {
        "plain" => (na, d * (na + 1.0), (l0 - d) / na),
        "plain_ground" => (na + 1.0, d * (na + 1.0), l0 / (na + 1.0)),
        "squared" => (na + 2.0, d * (na + 3.0), (l0 - 3.0 * d) / na),
        "squared_ground" => (na + 2.0, d * (na + 2.0), (l0 - 2.0 * d) / na),
        other => fail(&format!("unknown end_type '{other}'"), Some("use one of: plain, plain_ground, squared, squared_ground")),
    };
    // Effective-length factor of the buckling check and the surge end factor.
    let (alpha, surge_factor) = match end_fixity.as_str() {
        "fixed_fixed" => (0.5, 0.5),
        // Wahl and Shigley list 0.707 = 1/sqrt(2) (the exact Euler column value is 0.699).
        "fixed_pinned" => (std::f64::consts::FRAC_1_SQRT_2, 0.5),
        "pinned_pinned" => (1.0, 0.5),
        "fixed_free" => (2.0, 0.25),
        other => fail(&format!("unknown end_fixity '{other}'"), Some("use one of: fixed_fixed, fixed_pinned, pinned_pinned, fixed_free")),
    };
    if l0 <= ls {
        fail(
            &format!("the free length ({l0} mm) is not longer than the solid length ({ls:.6} mm = wire diameter times the coil count for end_type '{end_type}'): the coils would already touch"),
            Some(&format!("give 'free_length_mm' above {ls:.4} mm, or reduce 'active_coils' or 'wire_diameter_mm'")),
        );
    }

    let c = dm / d;
    let g_mpa = g_gpa * 1e3;
    let k = g_mpa * d.powi(4) / (8.0 * dm.powi(3) * na); // N/mm
    let kw = (4.0 * c - 1.0) / (4.0 * c - 4.0) + 0.615 / c;
    let kb = (4.0 * c + 2.0) / (4.0 * c - 3.0);
    let ks = (2.0 * c + 1.0) / (2.0 * c);
    let tau_per_n = 8.0 * dm / (PI * d.powi(3)); // MPa per newton, uncorrected

    let travel = l0 - ls;
    let f_solid = k * travel;
    let solid_at_load = load >= f_solid;
    // Past solid the coils carry the extra load in contact: deflection and torsion stop rising.
    let f_eff = load.min(f_solid);
    let y = f_eff / k;
    let length_at_load = l0 - y;
    let tau0 = tau_per_n * f_eff;
    let tau = kw * tau0;
    let tau_solid = kw * tau_per_n * f_solid;
    let clash_margin = length_at_load - ls;
    let clash_allowance = if load > 0.0 { Some((f_solid - load) / load) } else { None };

    // Buckling (Shigley eqs. 10-10 to 10-13).
    let lambda = alpha * l0 / dm;
    let c1 = e_gpa / (2.0 * (e_gpa - g_gpa));
    let c2 = 2.0 * PI * PI * (e_gpa - g_gpa) / (2.0 * g_gpa + e_gpa);
    let l0_stable = PI * dm / alpha * (2.0 * (e_gpa - g_gpa) / (2.0 * g_gpa + e_gpa)).sqrt();
    let ratio = c2 / (lambda * lambda);
    let y_cr = if ratio >= 1.0 { None } else { Some(l0 * c1 * (1.0 - (1.0 - ratio).sqrt())) };
    let buckles = y_cr.is_some_and(|ycr| y > ycr);
    let buckling_margin = match y_cr {
        Some(ycr) if y > 0.0 => Some(ycr / y),
        _ => None,
    };

    // Surge: mass of the active coils, first axial natural frequency.
    let mass_kg = rho * (PI * (d * 1e-3).powi(2) / 4.0) * (PI * dm * 1e-3 * na);
    let surge_hz = surge_factor * (k * 1e3 / mass_kg).sqrt();
    let surge_ratio = f_op.map(|f| surge_hz / f);

    let sf_load = allowable.and_then(|a| if tau > 0.0 { Some(a / tau) } else { None });
    let sf_solid = allowable.map(|a| a / tau_solid);
    let energy_j = 0.5 * k * y * y * 1e-3;
    let wire_length = (PI * dm) * nt;

    // Checks.
    let mut problems: Vec<String> = vec![];
    let mut advisories: Vec<String> = vec![];
    if solid_at_load {
        problems.push(format!("The load ({load} N) closes the spring solid: the coils touch at {f_solid:.4} N."));
    } else if let Some(xi) = clash_allowance {
        if xi < min_clash {
            problems.push(format!("Clash allowance {xi:.3} is below the required {min_clash}: only {clash_margin:.3} mm of travel is left before the coils touch."));
        }
    }
    if buckles {
        problems.push(format!("Buckles: the deflection at load ({y:.3} mm) exceeds the critical deflection ({:.3} mm) for end_fixity '{end_fixity}'.", y_cr.unwrap_or(0.0)));
    }
    match (allowable, sf_load) {
        (Some(a), Some(n)) if n < min_sf => problems.push(format!("Shear stress {tau:.1} MPa against the allowable {a} MPa gives a safety factor of {n:.3}, below the required {min_sf}.")),
        (None, _) => advisories.push("No allowable shear stress given: strength is not judged. Give 'allowable_shear_MPa' (the torsional yield strength of the wire, from its datasheet).".into()),
        _ => {}
    }
    if let (Some(a), Some(n)) = (allowable, sf_solid) {
        if n < 1.0 && !solid_at_load {
            advisories.push(format!("If closed solid the stress reaches {tau_solid:.1} MPa, above the allowable {a} MPa: the spring would take a set."));
        }
    }
    if !(4.0..=12.0).contains(&c) {
        advisories.push(format!("Spring index C = {c:.3} is outside the usual 4 to 12: below 4 is hard to coil and cracks the wire surface, above 12 tangles."));
    }
    if e_gpa < 2.0 * g_gpa || e_gpa > 3.0 * g_gpa {
        advisories.push(format!("E = {e_gpa} GPa and G = {g_gpa} GPa imply a Poisson ratio of {:.3}, outside 0 to 0.5: check the moduli.", e_gpa / (2.0 * g_gpa) - 1.0));
    }
    if let Some(r) = surge_ratio {
        if r < min_surge {
            problems.push(format!("Surge frequency {surge_hz:.1} Hz is only {r:.2} times the operating frequency, below the required {min_surge} (15 to 20 is the usual rule): the coils can resonate."));
        }
    }
    if y_cr.is_some() && !buckles {
        advisories.push(format!("Not absolutely stable: a free length under {l0_stable:.3} mm would never buckle with these ends."));
    }
    let all_ok = problems.is_empty();

    // Load curve from free to solid.
    let steps = 40usize;
    let mut csv = String::from("deflection_mm,length_mm,force_N,shear_stress_wahl_MPa\n");
    for i in 0..=steps {
        let yi = travel * i as f64 / steps as f64;
        let fi = k * yi;
        let _ = writeln!(csv, "{:.6},{:.6},{:.6},{:.6}", yi, l0 - yi, fi, kw * tau_per_n * fi);
    }
    let _ = std::fs::write(out("load_curve.csv"), csv);

    write_scene(d, dm, nt, length_at_load);

    done(json!({
        "spring_index": finite_json(c),
        "rate_N_per_mm": finite_json(k),
        "deflection_mm": finite_json(y),
        "length_at_load_mm": finite_json(length_at_load),
        "wahl_factor": finite_json(kw),
        "bergstrasser_factor": finite_json(kb),
        "direct_shear_factor": finite_json(ks),
        "shear_stress_MPa": finite_json(tau),
        "shear_stress_uncorrected_MPa": finite_json(tau0),
        "shear_stress_bergstrasser_MPa": finite_json(kb * tau0),
        "shear_stress_static_MPa": finite_json(ks * tau0),
        "total_coils": finite_json(nt),
        "solid_length_mm": finite_json(ls),
        "pitch_mm": finite_json(pitch),
        "travel_to_solid_mm": finite_json(travel),
        "force_at_solid_N": finite_json(f_solid),
        "shear_stress_at_solid_MPa": finite_json(tau_solid),
        "clash_margin_mm": finite_json(clash_margin),
        "clash_allowance": clash_allowance.map_or(Value::Null, finite_json),
        "solid_at_load": solid_at_load,
        "buckling_slenderness": finite_json(lambda),
        "stable_free_length_mm": finite_json(l0_stable),
        "absolutely_stable": y_cr.is_none(),
        "buckling_deflection_mm": y_cr.map_or(Value::Null, finite_json),
        "buckling_margin": buckling_margin.map_or(Value::Null, finite_json),
        "buckles": buckles,
        "active_mass_g": finite_json(mass_kg * 1e3),
        "surge_frequency_Hz": finite_json(surge_hz),
        "surge_ratio": surge_ratio.map_or(Value::Null, finite_json),
        "safety_factor": sf_load.map_or(Value::Null, finite_json),
        "safety_factor_at_solid": sf_solid.map_or(Value::Null, finite_json),
        "energy_stored_J": finite_json(energy_j),
        "outer_diameter_mm": finite_json(dm + d),
        "inner_diameter_mm": finite_json(dm - d),
        "wire_length_mm": finite_json(wire_length),
        "all_ok": all_ok,
        "problems": problems,
        "advisories": advisories,
        "files": ["load_curve.csv", "scene.glb"]
    }));
}

/// The spring at its loaded length as a tube swept along a helix (millimetres, axis along z).
fn write_scene(d: f64, dm: f64, nt: f64, length: f64) {
    let per_turn = 28.0;
    let n = ((nt * per_turn).ceil() as usize).clamp(8, 4000);
    let rise = (length - d).max(0.0);
    let r = dm / 2.0;
    let at = |i: usize| {
        let t = i as f64 / n as f64;
        let ang = 2.0 * PI * nt * t;
        [(r * ang.cos()) as f32, (r * ang.sin()) as f32, (d / 2.0 + rise * t) as f32]
    };
    let mut wire = Mesh::new("Spring at load");
    wire.finish = Some(Finish { metallic: 0.8, roughness: 0.35 });
    for i in 0..n {
        cylinder(&mut wire, at(i), at(i + 1), (d / 2.0) as f32, [150, 160, 172], 10);
    }
    let mut scene = Scene::new("Helical compression spring", "mm");
    scene.meshes.push(wire);
    if let Ok(glb) = scene.to_glb() {
        let _ = std::fs::write(out("scene.glb"), glb);
    }
}
