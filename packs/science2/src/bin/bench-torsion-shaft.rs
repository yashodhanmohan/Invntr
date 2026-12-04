#![forbid(unsafe_code)]
//! Round shaft in torsion: solid or hollow, stepped in segments that carry the same torque in
//! series. From torque, or from power and speed (P = T omega): peak surface shear stress per
//! segment (tau = T c / J, c = D/2), twist per segment (T L / (G J)), total twist (segments in
//! series add), torsional stiffness (series: 1/k = sum 1/k_i) and the safety factor against
//! shear yield (Tresca Sy/2 or von Mises Sy/sqrt 3). Stress concentration at the steps is not
//! modelled: a per-segment `kt` multiplies the nominal stress when the user supplies one.

use bench_protocol::{Request, done, fail, out};
use serde_json::{Map, Value, json};
use std::f64::consts::PI;

struct Seg {
    name: String,
    l: f64,  // m
    od: f64, // m
    id: f64, // m
    kt: f64,
}

fn num(o: &Map<String, Value>, k: &str, i: usize) -> Option<f64> {
    match o.get(k) {
        None | Some(Value::Null) => None,
        Some(v) => match v.as_f64() {
            Some(x) if x.is_finite() => Some(x),
            _ => fail(
                &format!("segment {} field '{k}' is not a number (got {v})", i + 1),
                Some("write a plain number, e.g. \"length_mm\": 500"),
            ),
        },
    }
}

fn segments(req: &Request) -> Vec<Seg> {
    let hint_shape = "write segments as [{\"name\": \"A\", \"length_mm\": 500, \"outer_diameter_mm\": 50, \"inner_diameter_mm\": 0}]";
    let Some(arr) = req.inputs.get("segments").and_then(Value::as_array) else {
        fail("input 'segments' is missing or not a list", Some(hint_shape));
    };
    if arr.is_empty() {
        fail("input 'segments' is empty", Some(hint_shape));
    }
    if arr.len() > 200 {
        fail(&format!("too many segments ({}); at most 200", arr.len()), Some("merge segments of equal diameter"));
    }
    let mut v = Vec::with_capacity(arr.len());
    for (i, s) in arr.iter().enumerate() {
        let Some(o) = s.as_object() else {
            fail(&format!("segment {} is not an object (got {s})", i + 1), Some(hint_shape));
        };
        let name = o.get("name").and_then(Value::as_str).map(String::from).unwrap_or_else(|| format!("S{}", i + 1));
        let Some(l) = num(o, "length_mm", i) else {
            fail(&format!("segment {} has no 'length_mm'", i + 1), Some(hint_shape));
        };
        let Some(od) = num(o, "outer_diameter_mm", i) else {
            fail(&format!("segment {} has no 'outer_diameter_mm'", i + 1), Some(hint_shape));
        };
        let id = num(o, "inner_diameter_mm", i).unwrap_or(0.0);
        let kt = num(o, "kt", i).unwrap_or(1.0);
        if !(1.0e-3..=1.0e6).contains(&l) {
            fail(&format!("segment {} length_mm must be between 0.001 and 1e6 mm, got {l}", i + 1), Some("give the segment length in millimetres, e.g. 500"));
        }
        if !(1.0e-3..=1.0e5).contains(&od) {
            fail(&format!("segment {} outer_diameter_mm must be between 0.001 and 1e5 mm, got {od}", i + 1), Some("give the outer diameter in millimetres, e.g. 50"));
        }
        if id < 0.0 || id >= od {
            fail(
                &format!("segment {} inner_diameter_mm must be 0 (solid) or between 0 and the outer diameter {od} mm, got {id}", i + 1),
                Some("use 0 for a solid shaft, or a bore smaller than the outer diameter"),
            );
        }
        if !(1.0..=20.0).contains(&kt) {
            fail(&format!("segment {} kt must be between 1 and 20, got {kt}", i + 1), Some("use 1 for no stress concentration, or a fillet factor such as 1.5"));
        }
        v.push(Seg { name, l: l * 1e-3, od: od * 1e-3, id: id * 1e-3, kt });
    }
    v
}

fn fin(x: f64) -> Value {
    if x.is_finite() { json!(x) } else { Value::Null }
}

fn main() {
    let req = Request::read();
    let segs = segments(&req);

    let load = req.str("load").unwrap_or("torque");
    let speed_rpm = req.f64("speed_rpm").unwrap_or(0.0);
    if !speed_rpm.is_finite() || speed_rpm < 0.0 {
        fail(&format!("speed_rpm must be 0 or more, got {speed_rpm}"), Some("give the shaft speed in rpm, e.g. 1500"));
    }
    let omega = speed_rpm * 2.0 * PI / 60.0; // rad/s
    let torque = match load {
        "torque" => {
            let t = req.f64("torque_Nm").unwrap_or(f64::NAN);
            if !(t.is_finite() && t > 0.0) {
                fail(&format!("torque_Nm must be more than 0 N m, got {t}"), Some("give the transmitted torque in N m, e.g. 1000"));
            }
            t
        }
        "power" => {
            let p = req.f64("power_kW").unwrap_or(f64::NAN);
            if !(p.is_finite() && p > 0.0) {
                fail(&format!("power_kW must be more than 0 kW, got {p}"), Some("give the transmitted power in kW, e.g. 100"));
            }
            if omega <= 0.0 {
                fail("load 'power' needs speed_rpm above 0", Some("give the shaft speed in rpm, e.g. 1500, or use load '\"torque\"'"));
            }
            p * 1e3 / omega
        }
        other => fail(&format!("unknown load '{other}'"), Some("use 'torque' or 'power'")),
    };
    let g_gpa = req.f64("shear_modulus_GPa").unwrap_or(80.0);
    if !(g_gpa.is_finite() && g_gpa > 0.0) {
        fail(&format!("shear_modulus_GPa must be more than 0, got {g_gpa}"), Some("steel is about 80 GPa, aluminium about 26 GPa"));
    }
    let g = g_gpa * 1e9;
    let sy_mpa = req.f64("yield_strength_MPa").unwrap_or(250.0);
    if !(sy_mpa.is_finite() && sy_mpa > 0.0) {
        fail(&format!("yield_strength_MPa must be more than 0, got {sy_mpa}"), Some("give the tensile yield strength in MPa, e.g. 250"));
    }
    let criterion = req.str("criterion").unwrap_or("tresca");
    let tau_y_mpa = match criterion {
        "tresca" => sy_mpa / 2.0,
        "von_mises" => sy_mpa / 3f64.sqrt(),
        other => fail(&format!("unknown criterion '{other}'"), Some("use 'tresca' (Sy/2) or 'von_mises' (Sy/sqrt 3)")),
    };
    let required_sf = req.f64("required_safety_factor").unwrap_or(2.0);
    if !(required_sf.is_finite() && required_sf > 0.0) {
        fail(&format!("required_safety_factor must be more than 0, got {required_sf}"), Some("a usual value is 1.5 to 3"));
    }

    let mut rows = Vec::with_capacity(segs.len());
    let mut x = 0.0_f64; // m
    let mut total_twist = 0.0_f64; // rad
    let mut compliance = 0.0_f64; // rad/(N m)
    let mut peak_tau = 0.0_f64; // Pa
    let mut peak_name = String::new();
    let mut curve = String::from("x_mm,twist_deg,surface_shear_MPa\n");
    let mut table = String::from("segment,x_start_mm,x_end_mm,length_mm,outer_diameter_mm,inner_diameter_mm,J_mm4,kt,shear_stress_MPa,twist_deg,twist_per_length_deg_per_m,stiffness_Nm_per_rad,safety_factor\n");
    for s in &segs {
        let j = PI * (s.od.powi(4) - s.id.powi(4)) / 32.0; // m^4
        let tau = s.kt * torque * (s.od / 2.0) / j; // Pa, outer surface
        let phi = torque * s.l / (g * j); // rad
        let k = g * j / s.l; // N m/rad
        let sf = tau_y_mpa * 1e6 / tau;
        let x0 = x;
        let phi0 = total_twist;
        x += s.l;
        total_twist += phi;
        compliance += 1.0 / k;
        if tau > peak_tau {
            peak_tau = tau;
            peak_name = s.name.clone();
        }
        curve.push_str(&format!("{},{},{}\n", x0 * 1e3, phi0.to_degrees(), tau * 1e-6));
        curve.push_str(&format!("{},{},{}\n", x * 1e3, total_twist.to_degrees(), tau * 1e-6));
        table.push_str(&format!(
            "{},{},{},{},{},{},{},{},{},{},{},{},{}\n",
            s.name.replace(',', ";"),
            x0 * 1e3,
            x * 1e3,
            s.l * 1e3,
            s.od * 1e3,
            s.id * 1e3,
            j * 1e12,
            s.kt,
            tau * 1e-6,
            phi.to_degrees(),
            phi.to_degrees() / s.l,
            k,
            sf
        ));
        rows.push(json!({
            "name": s.name,
            "length_mm": s.l * 1e3,
            "outer_diameter_mm": s.od * 1e3,
            "inner_diameter_mm": s.id * 1e3,
            "J_mm4": fin(j * 1e12),
            "kt": s.kt,
            "shear_stress_MPa": fin(tau * 1e-6),
            "twist_rad": fin(phi),
            "twist_deg": fin(phi.to_degrees()),
            "twist_per_length_deg_per_m": fin(phi.to_degrees() / s.l),
            "stiffness_Nm_per_rad": fin(k),
            "safety_factor": fin(sf),
        }));
    }
    let stiffness = 1.0 / compliance;
    let min_sf = tau_y_mpa * 1e6 / peak_tau;
    let all_ok = min_sf.is_finite() && min_sf >= required_sf;
    let mut warnings: Vec<String> = vec![];
    if !all_ok {
        warnings.push(format!(
            "segment {peak_name}: safety factor {:.3} is below the required {required_sf}",
            min_sf
        ));
    }
    if let Err(e) = std::fs::write(out("twist_along_shaft.csv"), &curve) {
        fail(&format!("cannot write twist_along_shaft.csv: {e}"), None);
    }
    if let Err(e) = std::fs::write(out("segments.csv"), &table) {
        fail(&format!("cannot write segments.csv: {e}"), None);
    }

    done(json!({
        "load": load,
        "torque_Nm": fin(torque),
        "power_kW": fin(torque * omega * 1e-3),
        "speed_rpm": speed_rpm,
        "shear_modulus_GPa": g_gpa,
        "criterion": criterion,
        "shear_yield_MPa": fin(tau_y_mpa),
        "peak_shear_stress_MPa": fin(peak_tau * 1e-6),
        "critical_segment": peak_name,
        "total_twist_rad": fin(total_twist),
        "total_twist_deg": fin(total_twist.to_degrees()),
        "total_length_mm": fin(x * 1e3),
        "torsional_stiffness_Nm_per_rad": fin(stiffness),
        "min_safety_factor": fin(min_sf),
        "required_safety_factor": required_sf,
        "all_ok": all_ok,
        "warnings": warnings,
        "segment_count": segs.len(),
        "segments": rows,
    }));
}
