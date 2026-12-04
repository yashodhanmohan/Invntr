#![forbid(unsafe_code)]
//! Preloaded bolted joint: a through-bolt and nut clamping a stack of plates, loaded in tension.
//!
//! Bolt: shank and threaded length in series, 1/kb = ld/(Ad E) + lt/(At E).
//! Members: the pressure-cone (frustum) method. A cone of half-angle alpha spreads from each
//! bearing face and the two meet at the mid-plane of the grip; every member is cut there, each
//! piece is a hollow frustum
//!   k = pi E dh tan(a) / ln[ ((2 t tan a + D - dh)(D + dh)) / ((2 t tan a + D + dh)(D - dh)) ]
//! (D its small diameter, dh the hole) and the pieces act in series. alpha = 0 is the limit of
//! that expression: a straight sleeve, k = E pi (D^2 - dh^2) / (4 t).
//! Joint: C = kb/(kb + km); bolt load Fi + C P, clamp load Fi - (1 - C) P, until the joint opens
//! at P0 = Fi/(1 - C); past that the bolt carries all of P.
//! Units inside: N, mm, MPa.

use bench_protocol::{Request, done, fail, out};
use bench_science::finite_json;
use serde_json::{Value, json};
use std::f64::consts::PI;
use std::fmt::Write as _;

struct Piece {
    name: String,
    e_gpa: f64,
    t: f64,
    d_small: f64,
    d_large: f64,
    k: f64,
}

/// Stiffness (N/mm) of one hollow frustum: modulus in MPa, lengths in mm.
fn frustum_k(e_mpa: f64, hole: f64, d_small: f64, t: f64, tan_a: f64) -> f64 {
    let x = 2.0 * t * tan_a;
    if x / (d_small - hole) < 1e-12 {
        return PI * e_mpa * (d_small * d_small - hole * hole) / (4.0 * t);
    }
    // ln[(x + D - dh)(D + dh) / ((x + D + dh)(D - dh))], written so that it stays exact for small cones.
    let den = (x / (d_small - hole)).ln_1p() - (x / (d_small + hole)).ln_1p();
    PI * e_mpa * hole * tan_a / den
}

fn opt(req: &Request, k: &str) -> Option<f64> {
    match req.inputs.get(k) {
        None | Some(Value::Null) => None,
        Some(v) => match v.as_f64() {
            Some(x) if x.is_finite() => Some(x),
            _ => fail(&format!("input '{k}' must be a number, got {v}"), Some(&format!("write {k}=<number>"))),
        },
    }
}

fn need(req: &Request, k: &str) -> f64 {
    opt(req, k).unwrap_or_else(|| fail(&format!("missing input '{k}'"), Some(&format!("write {k}=<number>"))))
}

fn positive(k: &str, x: f64, unit: &str) -> f64 {
    if x > 0.0 {
        x
    } else {
        fail(&format!("input '{k}' must be greater than 0 {unit}, got {x}"), Some(&format!("write {k}=<a positive number in {unit}>")))
    }
}

fn not_negative(k: &str, x: f64, unit: &str) -> f64 {
    if x >= 0.0 {
        x
    } else {
        fail(&format!("input '{k}' must be 0 {unit} or more, got {x}"), Some(&format!("write {k}=<0 or a positive number in {unit}>")))
    }
}

fn list(req: &Request, k: &str, unit: &str) -> Vec<f64> {
    let hint = format!("write {k}='[20, 20]' (one positive number in {unit} per member, head side first)");
    let Some(a) = req.inputs.get(k).and_then(Value::as_array) else {
        fail(&format!("input '{k}' must be a list of numbers"), Some(&hint));
    };
    if a.is_empty() || a.len() > 50 {
        fail(&format!("input '{k}' must hold 1 to 50 numbers, got {}", a.len()), Some(&hint));
    }
    a.iter()
        .map(|v| match v.as_f64() {
            Some(x) if x.is_finite() && x > 0.0 => x,
            _ => fail(&format!("input '{k}' must hold positive numbers in {unit}, got {v}"), Some(&hint)),
        })
        .collect()
}

fn main() {
    let req = Request::read();

    // ---- bolt
    let d = positive("d_mm", need(&req, "d_mm"), "mm");
    let e_bolt = positive("bolt_modulus_GPa", need(&req, "bolt_modulus_GPa"), "GPa") * 1000.0;
    let shank_area = PI * d * d / 4.0;
    let (at, at_source) = match opt(&req, "tensile_area_mm2") {
        Some(a) => (positive("tensile_area_mm2", a, "mm^2"), "given"),
        None => {
            let p = positive("pitch_mm", need(&req, "pitch_mm"), "mm");
            // Mean of the pitch and minor diameters of the ISO 60-degree thread: d - (13 sqrt(3)/24) p.
            let dm = d - 13.0 * 3f64.sqrt() / 24.0 * p;
            if dm <= 0.0 {
                fail(
                    &format!("pitch_mm = {p} leaves no thread core on a {d} mm bolt"),
                    Some("write a pitch below d_mm / 0.94, or give tensile_area_mm2"),
                );
            }
            (PI / 4.0 * dm * dm, "ISO thread: pi/4 (d - 0.9382 p)^2")
        }
    };
    if at > shank_area * (1.0 + 1e-9) {
        fail(
            &format!("tensile_area_mm2 = {at} is larger than the shank area {shank_area:.4} mm^2 of a {d} mm bolt"),
            Some("write the stress area of the threaded part, or leave it out to use the ISO thread formula"),
        );
    }

    // ---- members
    let ts = list(&req, "member_thickness_mm", "mm");
    let es = list(&req, "member_modulus_GPa", "GPa");
    if ts.len() != es.len() {
        fail(
            &format!("member_thickness_mm has {} entries and member_modulus_GPa has {}", ts.len(), es.len()),
            Some("write one thickness and one modulus per member, in the same order"),
        );
    }
    let grip: f64 = ts.iter().sum();
    let hole = positive("hole_diameter_mm", opt(&req, "hole_diameter_mm").unwrap_or(d), "mm");
    if hole < d * (1.0 - 1e-12) {
        fail(&format!("hole_diameter_mm = {hole} is smaller than the bolt, d_mm = {d}"), Some("write a hole diameter of d_mm or more"));
    }
    let dw = positive("bearing_diameter_mm", opt(&req, "bearing_diameter_mm").unwrap_or(1.5 * d), "mm");
    if dw <= hole {
        fail(
            &format!("bearing_diameter_mm = {dw} must be larger than the hole, {hole} mm"),
            Some("write the outer diameter of the washer face under the head and nut (about 1.5 d_mm)"),
        );
    }
    let alpha = need(&req, "cone_half_angle_deg");
    if !(0.0..=60.0).contains(&alpha) {
        fail(&format!("cone_half_angle_deg must be between 0 and 60 deg, got {alpha}"), Some("write 30 (the usual value), or 0 for a straight sleeve"));
    }
    let tan_a = alpha.to_radians().tan();

    // Cut every member at the mid-plane; measure each piece from the bearing face it belongs to.
    let half = grip / 2.0;
    let tiny = grip * 1e-12;
    let mut pieces: Vec<Piece> = vec![];
    let mut nut_side: Vec<Piece> = vec![];
    let mut z = 0.0;
    for (i, (&t, &e)) in ts.iter().zip(&es).enumerate() {
        let (za, zb) = (z, z + t);
        z = zb;
        if za < half - tiny {
            let tt = zb.min(half) - za;
            let ds = dw + 2.0 * za * tan_a;
            pieces.push(Piece { name: format!("member {} from the head", i + 1), e_gpa: e, t: tt, d_small: ds, d_large: ds + 2.0 * tt * tan_a, k: frustum_k(e * 1000.0, hole, ds, tt, tan_a) });
        }
        if zb > half + tiny {
            let tt = zb - za.max(half);
            let ds = dw + 2.0 * (grip - zb) * tan_a;
            nut_side.push(Piece { name: format!("member {} from the nut", i + 1), e_gpa: e, t: tt, d_small: ds, d_large: ds + 2.0 * tt * tan_a, k: frustum_k(e * 1000.0, hole, ds, tt, tan_a) });
        }
    }
    pieces.extend(nut_side);
    let km_geom = 1.0 / pieces.iter().map(|p| 1.0 / p.k).sum::<f64>();
    let cone_max = dw + grip * tan_a;

    let ld = not_negative("shank_length_mm", need(&req, "shank_length_mm"), "mm");
    if ld > grip * (1.0 + 1e-12) {
        fail(
            &format!("shank_length_mm = {ld} is longer than the grip, {grip} mm (the sum of member_thickness_mm)"),
            Some("write the unthreaded length that lies inside the grip"),
        );
    }
    let lt = (grip - ld).max(0.0);
    let kb_geom = 1.0 / (ld / (shank_area * e_bolt) + lt / (at * e_bolt));

    let kb_given = opt(&req, "bolt_stiffness_kN_per_mm").map(|k| positive("bolt_stiffness_kN_per_mm", k, "kN/mm") * 1000.0);
    let km_given = opt(&req, "member_stiffness_kN_per_mm").map(|k| positive("member_stiffness_kN_per_mm", k, "kN/mm") * 1000.0);
    let kb = kb_given.unwrap_or(kb_geom);
    let km = km_given.unwrap_or(km_geom);
    if !(kb.is_finite() && km.is_finite() && kb > 0.0 && km > 0.0) {
        fail("the stiffnesses could not be computed from these dimensions", Some("check d_mm, member_thickness_mm, bearing_diameter_mm and hole_diameter_mm"));
    }
    let c = kb / (kb + km);

    // ---- strength and preload
    let sp = positive("proof_strength_MPa", need(&req, "proof_strength_MPa"), "MPa");
    let sut = positive("ultimate_MPa", need(&req, "ultimate_MPa"), "MPa");
    if sut < sp {
        fail(&format!("ultimate_MPa = {sut} is below proof_strength_MPa = {sp}"), Some("write the tensile strength, which is above the proof strength"));
    }
    let se = opt(&req, "endurance_MPa").map(|s| positive("endurance_MPa", s, "MPa"));
    let fp = sp * at;
    let k_nut = positive("nut_factor", need(&req, "nut_factor"), "1");
    let (fi, preload_source) = match (opt(&req, "preload_kN"), opt(&req, "torque_Nm")) {
        (Some(_), Some(_)) => fail("both preload_kN and torque_Nm are given", Some("give one of them: the other follows from T = K F d")),
        (Some(f), None) => (not_negative("preload_kN", f, "kN") * 1000.0, "preload_kN"),
        (None, Some(t)) => (not_negative("torque_Nm", t, "N m") * 1000.0 / (k_nut * d), "torque_Nm with T = K F d"),
        (None, None) => {
            let f = need(&req, "preload_fraction_of_proof");
            if !(0.0..=1.0).contains(&f) {
                fail(&format!("preload_fraction_of_proof must be between 0 and 1, got {f}"), Some("write 0.75 for a reusable joint, 0.9 for a permanent one"));
            }
            (f * fp, "preload_fraction_of_proof")
        }
    };
    let torque = k_nut * fi * d / 1000.0;

    // ---- loads
    let p_max = not_negative("external_load_kN", need(&req, "external_load_kN"), "kN") * 1000.0;
    let p_min = not_negative("external_load_min_kN", need(&req, "external_load_min_kN"), "kN") * 1000.0;
    if p_min > p_max {
        fail(
            &format!("external_load_min_kN = {} is above external_load_kN = {}", p_min / 1000.0, p_max / 1000.0),
            Some("external_load_kN is the largest tension per bolt, external_load_min_kN the smallest"),
        );
    }
    let required = positive("required_factor", need(&req, "required_factor"), "1");

    let p0 = fi / (1.0 - c);
    let closed = |p: f64| fi - (1.0 - c) * p >= -1e-12 * fi.max(p);
    let bolt_force = |p: f64| if closed(p) { fi + c * p } else { p };
    let clamp_force = |p: f64| if closed(p) { (fi - (1.0 - c) * p).max(0.0) } else { 0.0 };
    let fb = bolt_force(p_max);
    let fm = clamp_force(p_max);
    let separated = !closed(p_max);

    let yield_factor = if fb > 0.0 { Some(fp / fb) } else { None };
    let separation_factor = if p_max > 0.0 { Some(p0 / p_max) } else { None };
    // The multiple of P at which the bolt reaches its proof load.
    let (load_factor, load_rule) = if p_max <= 0.0 {
        (None, "no external load")
    } else if fp <= fi {
        (Some(0.0), "the preload alone is at or above the proof load: no external load can be added")
    } else {
        let n1 = (fp - fi) / (c * p_max);
        if n1 * p_max <= p0 {
            (Some(n1), "joint closed up to proof: (Sp At - Fi) / (C P)")
        } else {
            (Some(fp / p_max), "joint opens before proof, the bolt then carries all of P: Sp At / P")
        }
    };

    let fb_min = bolt_force(p_min);
    let sig_a = (fb - fb_min) / (2.0 * at);
    let sig_m = (fb + fb_min) / (2.0 * at);
    let sig_i = fi / at;
    let mut fatigue = None;
    let mut goodman_prop = None;
    if let Some(se) = se {
        if sig_a > 0.0 {
            // Goodman with the preload held and the external load scaled (load line from the preload point).
            let den = sut * sig_a + se * (sig_m - sig_i);
            if den > 0.0 {
                fatigue = Some(se * (sut - sig_i) / den);
            }
            // Goodman with mean and alternating stress scaled together.
            goodman_prop = Some(1.0 / (sig_a / se + sig_m / sut));
        }
    }

    // ---- verdict
    let mut warnings: Vec<String> = vec![];
    let mut notes: Vec<String> = vec![];
    let mut governing: Option<(&str, f64)> = None;
    let mut check = |name: &'static str, x: Option<f64>, what: &str| {
        let Some(x) = x else { return };
        if governing.is_none_or(|(_, g)| x < g) {
            governing = Some((name, x));
        }
        if x < required {
            warnings.push(format!("{name} factor {x:.3} is below the required {required:.3}: {what}"));
        }
    };
    check("yield", yield_factor, "lower the preload or the load, or use a larger or stronger bolt");
    check(
        "separation",
        separation_factor,
        if separated { "the joint is open at this load and the bolt carries all of it; raise the preload" } else { "raise the preload or stiffen the members" },
    );
    check("fatigue", fatigue, "raise the preload towards proof, soften the bolt or stiffen the members to lower C");
    match se {
        None => notes.push("endurance_MPa not given: fatigue was not checked".into()),
        Some(_) if sig_a <= 0.0 => notes.push("no alternating bolt stress: nothing to check in fatigue".into()),
        Some(_) if separated => notes.push("the joint opens during the cycle: the fatigue factor is only a rough figure".into()),
        _ => {}
    }
    if kb_given.is_some() || km_given.is_some() {
        notes.push("a stiffness was given directly and replaces the one computed from the dimensions".into());
    }
    notes.push(format!("the pressure cone is {cone_max:.2} mm wide at the mid-plane: the members must be at least that wide around each bolt"));
    notes.push(format!("preload from {preload_source}; thread stress area: {at_source}"));
    let all_ok = warnings.is_empty();

    // ---- files
    let mut csv = String::from("piece,modulus_GPa,thickness_mm,small_diameter_mm,large_diameter_mm,stiffness_kN_per_mm\n");
    for p in &pieces {
        let _ = writeln!(csv, "{},{},{},{},{},{}", p.name, p.e_gpa, p.t, p.d_small, p.d_large, p.k / 1000.0);
    }
    if let Err(e) = std::fs::write(out("frusta.csv"), csv) {
        fail(&format!("cannot write out/frusta.csv: {e}"), None);
    }
    let p_end = 1.5 * p0.max(p_max).max(1.0);
    let mut csv = String::from("external_load_kN,bolt_load_kN,clamp_load_kN\n");
    let n = 60;
    for i in 0..=n {
        let p = p_end * i as f64 / n as f64;
        let _ = writeln!(csv, "{},{},{}", p / 1000.0, bolt_force(p) / 1000.0, clamp_force(p) / 1000.0);
    }
    if let Err(e) = std::fs::write(out("load_diagram.csv"), csv) {
        fail(&format!("cannot write out/load_diagram.csv: {e}"), None);
    }

    let f = finite_json;
    let o = |x: Option<f64>| x.map(finite_json).unwrap_or(Value::Null);
    let frusta: Vec<Value> = pieces
        .iter()
        .map(|p| {
            json!({
                "name": p.name,
                "modulus_GPa": f(p.e_gpa),
                "thickness_mm": f(p.t),
                "small_diameter_mm": f(p.d_small),
                "large_diameter_mm": f(p.d_large),
                "stiffness_kN_per_mm": f(p.k / 1000.0),
            })
        })
        .collect();
    done(json!({
        "tensile_area_mm2": f(at),
        "shank_area_mm2": f(shank_area),
        "grip_mm": f(grip),
        "threaded_length_mm": f(lt),
        "cone_max_diameter_mm": f(cone_max),
        "bolt_stiffness_kN_per_mm": f(kb / 1000.0),
        "member_stiffness_kN_per_mm": f(km / 1000.0),
        "joint_constant": f(c),
        "proof_load_kN": f(fp / 1000.0),
        "preload_kN": f(fi / 1000.0),
        "preload_of_proof": f(fi / fp),
        "torque_Nm": f(torque),
        "external_load_kN": f(p_max / 1000.0),
        "bolt_load_kN": f(fb / 1000.0),
        "clamp_load_kN": f(fm / 1000.0),
        "separation_load_kN": f(p0 / 1000.0),
        "separated": separated,
        "preload_stress_MPa": f(sig_i),
        "bolt_stress_MPa": f(fb / at),
        "alternating_stress_MPa": f(sig_a),
        "mean_stress_MPa": f(sig_m),
        "yield_factor": o(yield_factor),
        "load_factor": o(load_factor),
        "load_factor_rule": load_rule,
        "separation_factor": o(separation_factor),
        "fatigue_factor": o(fatigue),
        "goodman_factor_proportional": o(goodman_prop),
        "governing_factor": o(governing.map(|g| g.1)),
        "governing": governing.map(|g| g.0),
        "required_factor": f(required),
        "all_ok": all_ok,
        "warnings": warnings,
        "notes": notes,
        "frusta": frusta,
    }))
}
