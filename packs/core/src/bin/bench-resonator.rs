#![forbid(unsafe_code)]

use bench_protocol::{Request, done, fail, out};
use serde_json::{Value, json};
use std::f64::consts::{PI, SQRT_2};

fn main() {
    let req = Request::read();
    let m = req.f64("mass_kg").unwrap_or(0.01);
    let fn_hz = req.f64("natural_frequency_Hz").unwrap_or(25.0);
    let zm = req.f64("zeta_mech").unwrap_or(0.01);
    let ze = match req.inputs.get("zeta_elec") {
        Some(Value::String(s)) if s == "matched" => zm,
        Some(Value::String(s)) => fail(&format!("zeta_elec must be a number or \"matched\", not \"{s}\""), None),
        Some(v) => v.as_f64().unwrap_or_else(|| fail("zeta_elec must be a number or \"matched\"", None)),
        None => zm,
    };
    let f0 = req.f64("frequency_Hz").unwrap_or(fn_hz);

    let a_peak = match (req.f64("accel_rms_mps2"), req.f64("velocity_rms_mmps")) {
        (Some(_), Some(_)) => fail("give the vibration one way: accel_rms_mps2 or velocity_rms_mmps, not both", None),
        (Some(arms), None) => SQRT_2 * arms,
        (None, Some(vrms)) => SQRT_2 * vrms / 1000.0 * 2.0 * PI * f0,
        (None, None) => fail("give the vibration: accel_rms_mps2 or velocity_rms_mmps", None),
    };

    if m.min(fn_hz).min(f0) <= 0.0 || zm <= 0.0 || ze < 0.0 {
        fail("mass, frequencies and damping must be positive", None);
    }
    if a_peak < 0.0 {
        fail("the vibration level must not be negative", None);
    }

    let wn = 2.0 * PI * fn_hz;
    let k = m * wn * wn;
    let zt = zm + ze;

    let response = |f: f64| -> (f64, f64) {
        let w = 2.0 * PI * f;
        let re = k - m * w * w;
        let im = 2.0 * zt * m * wn * w;
        let z_abs = (m * a_peak) / (re * re + im * im).sqrt();
        let p = 0.5 * (2.0 * ze * m * wn) * w * w * z_abs * z_abs;
        (z_abs, p)
    };

    let (z0, p0) = response(f0);
    let n_pts = 801usize;
    let fs: Vec<f64> = (0..n_pts).map(|i| (0.8 + 0.4 * i as f64 / (n_pts - 1) as f64) * fn_hz).collect();
    // With the base acceleration held fixed, P(w) = c_e m^2 A^2 / 2 / ((k/w - m w)^2 + c^2): the
    // peak is at w_n exactly, P_max = zeta_e m A^2 / (4 zeta^2 w_n), and the half-power points solve
    // m w^2 -+ c w - k = 0, so they are c/m = 2 zeta w_n apart for any damping. No grid needed.
    let bw = 2.0 * zt * fn_hz;
    let pmax = ze * m * a_peak * a_peak / (4.0 * zt * zt * wn);
    let off = req.f64("detune_pct").unwrap_or(2.0);
    if off <= -100.0 {
        fail("detune_pct must be above -100 (the source frequency must stay positive)", None);
    }
    let (_, p_off) = response(f0 * (1.0 + off / 100.0));

    let mut csv = String::from("frequency_Hz,power_uW,swing_mm\n");
    for i in (0..n_pts).step_by(4) {
        let (z_, p_) = response(fs[i]);
        csv.push_str(&format!("{:.5},{:.6},{:.6}\n", fs[i], p_ * 1e6, z_ * 1000.0));
    }
    let _ = std::fs::write(out("power.csv"), csv);

    let mut vals = serde_json::Map::new();
    vals.insert("power_uW".into(), json!(p0 * 1e6));
    vals.insert("swing_mm".into(), json!(z0 * 1000.0));
    vals.insert("peak_power_uW".into(), json!(pmax * 1e6));
    vals.insert("bandwidth_Hz".into(), json!(bw));
    vals.insert("detune_pct".into(), json!(off));
    vals.insert("power_detuned_uW".into(), json!(p_off * 1e6));
    vals.insert("stiffness_N_per_m".into(), json!(k));
    vals.insert("base_accel_peak_mps2".into(), json!(a_peak));
    vals.insert("coupling_k2_needed".into(), json!(4.0 * ze));
    vals.insert("zeta_total".into(), json!(zt));

    if let Some(budget) = req.f64("power_budget_uW") {
        if budget <= 0.0 {
            fail("power_budget_uW must be positive", None);
        }
        let meets = p0 * 1e6 >= budget;
        let meets_det = p_off * 1e6 >= budget;
        vals.insert("power_budget_uW".into(), json!(budget));
        vals.insert("margin".into(), json!(p0 * 1e6 / budget));
        vals.insert("meets_budget".into(), json!(meets));
        vals.insert("meets_budget_detuned".into(), json!(meets_det));
        let warns = if meets_det {
            Vec::<String>::new()
        } else {
            vec![format!(
                "{off} % off tune the power falls to {:.3} µW, below the {budget} µW budget: tune the resonator in assembly",
                p_off * 1e6
            )]
        };
        vals.insert("warnings".into(), json!(warns));
    }

    done(Value::Object(vals));
}
