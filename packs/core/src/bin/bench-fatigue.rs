#![forbid(unsafe_code)]

use bench_core_instruments::finite_json;
use bench_protocol::{Request, done, fail};
use serde_json::json;

fn main() {
    let req = Request::read();
    let sa = if let Some(v) = req.f64("alternating_MPa") {
        v
    } else if let (Some(per_mm), Some(sw)) = (req.f64("alternating_per_mm_MPa"), req.f64("swing_mm")) {
        per_mm * sw
    } else {
        fail(
            "missing 'alternating_MPa'",
            Some("give mean_MPa, alternating_MPa, ultimate_MPa, endurance_MPa (and yield_MPa)"),
        )
    };
    let sm = req.f64("mean_MPa").unwrap_or_else(|| fail("missing 'mean_MPa'", None));
    let su = req.f64("ultimate_MPa").unwrap_or_else(|| fail("missing 'ultimate_MPa'", None));
    let se = req.f64("endurance_MPa").unwrap_or_else(|| fail("missing 'endurance_MPa'", None));
    let sy = req.f64("yield_MPa").unwrap_or(0.9 * su);
    let need = req.f64("required_factor").unwrap_or(1.5);
    let rule = req.str("rule").unwrap_or("goodman");

    if su.min(se).min(sy) <= 0.0 || sa < 0.0 {
        fail("strengths must be positive and the alternating stress not negative", None);
    }
    let sm_ = sm.abs();
    let goodman = if sa > 0.0 || sm_ > 0.0 { 1.0 / (sa / se + sm_ / su) } else { f64::INFINITY };
    let soderberg = if sa > 0.0 || sm_ > 0.0 { 1.0 / (sa / se + sm_ / sy) } else { f64::INFINITY };
    let gerber = if sm_ == 0.0 {
        if sa > 0.0 { se / sa } else { f64::INFINITY }
    } else {
        let a = (sm_ / su).powi(2);
        let b = sa / se;
        (-b + (b * b + 4.0 * a).sqrt()) / (2.0 * a)
    };
    let first_yield = if sa + sm_ > 0.0 { sy / (sa + sm_) } else { f64::INFINITY };
    let gov = match rule {
        "goodman" => goodman,
        "soderberg" => soderberg,
        "gerber" => gerber,
        other => fail(&format!("unknown rule '{other}'"), Some("use goodman, soderberg, or gerber")),
    };
    let ok = gov >= need && first_yield >= need;
    let mut warn = Vec::new();
    if gov < need {
        let mut cap = rule.to_string();
        if let Some(first) = cap.get_mut(0..1) {
            first.make_ascii_uppercase();
        }
        warn.push(format!(
            "{cap} safety factor {gov:.2} is below the required {need}: lower the stresses or use a stronger material"
        ));
    }
    if first_yield < need {
        warn.push(format!(
            "peak stress {:.0} MPa leaves a yield factor of {first_yield:.2}, below {need}",
            sa + sm_
        ));
    }

    done(json!({
        "goodman_factor": finite_json(goodman),
        "soderberg_factor": finite_json(soderberg),
        "gerber_factor": finite_json(gerber),
        "yield_factor": finite_json(first_yield),
        "alternating_MPa": sa,
        "mean_MPa": sm,
        "governing_rule": rule,
        "governing_factor": finite_json(gov),
        "required_factor": need,
        "infinite_life": ok,
        "peak_stress_MPa": sa + sm_,
        "warnings": warn,
    }));
}
