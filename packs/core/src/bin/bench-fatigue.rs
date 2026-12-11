#![forbid(unsafe_code)]

use bench_core_instruments::finite_json;
use bench_protocol::{Request, done, fail};
use serde_json::json;

fn main() {
    let req = Request::read();
    let per_mm = (req.f64("alternating_per_mm_MPa"), req.f64("swing_mm"));
    let sa = match (req.f64("alternating_MPa"), per_mm) {
        (Some(_), (Some(_), _) | (_, Some(_))) => fail(
            "give the alternating stress one way: alternating_MPa, or alternating_per_mm_MPa with swing_mm, not both",
            None,
        ),
        (Some(v), _) => v,
        (None, (Some(per_mm), Some(sw))) => {
            if per_mm < 0.0 || sw < 0.0 {
                fail("alternating_per_mm_MPa and swing_mm must not be negative", None);
            }
            per_mm * sw
        }
        _ => fail(
            "missing 'alternating_MPa'",
            Some("give mean_MPa, alternating_MPa (or alternating_per_mm_MPa with swing_mm), ultimate_MPa, endurance_MPa and yield_MPa"),
        ),
    };
    let sm = req.f64("mean_MPa").unwrap_or_else(|| fail("missing 'mean_MPa'", None));
    let su = req.f64("ultimate_MPa").unwrap_or_else(|| fail("missing 'ultimate_MPa'", None));
    let se = req.f64("endurance_MPa").unwrap_or_else(|| fail("missing 'endurance_MPa'", None));
    let sy = req.f64("yield_MPa").unwrap_or_else(|| {
        fail(
            "missing 'yield_MPa'",
            Some("give the yield strength; before 0.2.0 it was taken as 0.9 x ultimate without saying so, which overstates it for many steels"),
        )
    });
    let need = req.f64("required_factor").unwrap_or(1.5);
    let rule = req.str("rule").unwrap_or("goodman");

    if su.min(se).min(sy) <= 0.0 || sa < 0.0 {
        fail("strengths must be positive and the alternating stress not negative", None);
    }
    if sy > su || se > su {
        fail(
            &format!("yield ({sy} MPa) and endurance ({se} MPa) cannot exceed the ultimate strength ({su} MPa)"),
            Some("check the units and which number is which"),
        );
    }
    if need <= 0.0 {
        fail("required_factor must be positive", None);
    }
    // A compressive mean stress does not shorten fatigue life on the Goodman (Haigh) diagram: the
    // endurance line is flat on the compressive side, so every rule gives S_e / s_a there. The
    // first-cycle yield check stays symmetric (|s_m| + s_a <= S_y).
    let sm_t = sm.max(0.0);
    let sm_ = sm.abs();
    let goodman = if sa > 0.0 || sm_t > 0.0 { 1.0 / (sa / se + sm_t / su) } else { f64::INFINITY };
    let soderberg = if sa > 0.0 || sm_t > 0.0 { 1.0 / (sa / se + sm_t / sy) } else { f64::INFINITY };
    let gerber = if sm_t == 0.0 {
        if sa > 0.0 { se / sa } else { f64::INFINITY }
    } else {
        // Root of a n^2 + b n - 1 = 0 in the form without cancellation (a tiny mean stress gave 0).
        let a = (sm_t / su).powi(2);
        let b = sa / se;
        2.0 / (b + (b * b + 4.0 * a).sqrt())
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
    if sm < 0.0 {
        warn.push(format!(
            "the mean stress is compressive ({sm} MPa): the fatigue factors use the flat compressive side of the diagram, S_e / s_a; the yield factor uses |s_m| + s_a"
        ));
    }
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
