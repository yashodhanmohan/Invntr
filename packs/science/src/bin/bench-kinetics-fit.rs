#![forbid(unsafe_code)]

use bench_protocol::{Request, done, fail};
use bench_science::linalg::solve_linear;
use serde_json::{Value, json};

fn lm_fit<F>(x: &[f64], y: &[f64], mut p: Vec<f64>, eval: F) -> (Vec<f64>, f64, f64)
where
    F: Fn(&[f64], f64) -> f64,
{
    let n = x.len();
    let m = p.len();
    let mut lambda = 1e-3_f64;

    let cost = |params: &[f64]| -> f64 {
        x.iter().zip(y.iter()).map(|(&xi, &yi)| {
            let r = eval(params, xi) - yi;
            r * r
        }).sum()
    };

    let mut cur_cost = cost(&p);
    for _ in 0..200 {
        let mut jtj = vec![vec![0.0; m]; m];
        let mut jtr = vec![0.0; m];
        for i in 0..n {
            let f0 = eval(&p, x[i]);
            let r = f0 - y[i];
            let mut grad = vec![0.0; m];
            for k in 0..m {
                let h = (p[k].abs() * 1e-6).max(1e-7);
                let mut p_hi = p.clone();
                p_hi[k] += h;
                grad[k] = (eval(&p_hi, x[i]) - f0) / h;
            }
            for a in 0..m {
                jtr[a] -= grad[a] * r;
                for b in 0..m {
                    jtj[a][b] += grad[a] * grad[b];
                }
            }
        }
        for a in 0..m {
            jtj[a][a] += lambda * jtj[a][a].max(1e-6);
        }
        let Ok(step) = solve_linear(jtj, jtr) else {
            lambda *= 10.0;
            continue;
        };
        let mut cand = p.clone();
        for k in 0..m {
            cand[k] += step[k];
        }
        let cand_cost = cost(&cand);
        if cand_cost.is_finite() && cand_cost < cur_cost {
            let improvement = cur_cost - cand_cost;
            p = cand;
            cur_cost = cand_cost;
            lambda = (lambda * 0.3).max(1e-12);
            if improvement < 1e-14 * cur_cost.max(1.0) {
                break;
            }
        } else {
            lambda = (lambda * 5.0).min(1e12);
        }
    }

    let y_mean = y.iter().sum::<f64>() / n as f64;
    let ss_tot: f64 = y.iter().map(|&yi| (yi - y_mean).powi(2)).sum();
    let r2 = if ss_tot > 0.0 { 1.0 - cur_cost / ss_tot } else { 1.0 };
    let rmse = (cur_cost / n as f64).sqrt();
    (p, r2, rmse)
}

fn parse_vec(v: Option<&Value>, name: &str) -> Vec<f64> {
    v.and_then(Value::as_array)
        .unwrap_or_else(|| fail(&format!("missing array '{name}'"), None))
        .iter()
        .map(|x| x.as_f64().unwrap_or_else(|| fail(&format!("non-number in '{name}'"), None)))
        .collect()
}

fn main() {
    let req = Request::read();
    let model = req.str("model").unwrap_or("michaelis_menten");
    let x = parse_vec(req.inputs.get("x"), "x");
    let y = parse_vec(req.inputs.get("y"), "y");
    if x.len() != y.len() || x.len() < 3 {
        fail("x and y must have equal length >= 3", None);
    }

    let y_max = y.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let y_min = y.iter().copied().fold(f64::INFINITY, f64::min);
    let mut xs_sorted = x.clone();
    xs_sorted.sort_by(|a, b| a.total_cmp(b));
    let x_med = xs_sorted[xs_sorted.len() / 2].max(1e-6);

    match model {
        "michaelis_menten" => {
            let p0 = vec![y_max.max(1e-3), x_med];
            let (p, r2, rmse) = lm_fit(&x, &y, p0, |pr, s| {
                let vmax = pr[0];
                let km = pr[1].abs().max(1e-12);
                vmax * s / (km + s)
            });
            done(json!({
                "model": "michaelis_menten",
                "vmax": p[0],
                "km": p[1].abs(),
                "r2": r2,
                "rmse": rmse,
                "point_count": x.len(),
            }));
        }
        "hill_ic50" => {
            // Parameterize log10(IC50) for positivity and stability
            let p0 = vec![y_max, y_min.min(y_max - 1e-3), x_med.log10(), 1.0];
            let (p, r2, rmse) = lm_fit(&x, &y, p0, |pr, conc| {
                let top = pr[0];
                let bot = pr[1];
                let ic50 = 10_f64.powf(pr[2].clamp(-15.0, 15.0));
                let hill = pr[3].clamp(0.1, 10.0);
                bot + (top - bot) / (1.0 + (conc.max(1e-30) / ic50).powf(hill))
            });
            let ic50 = 10_f64.powf(p[2]);
            let ki = match (req.f64("substrate_conc"), req.f64("km_substrate")) {
                (Some(s), Some(km)) if km > 0.0 => Some(ic50 / (1.0 + s / km)),
                _ => None,
            };
            done(json!({
                "model": "hill_ic50",
                "top": p[0],
                "bottom": p[1],
                "ic50": ic50,
                "hill_slope": p[3],
                "ki": ki,
                "r2": r2,
                "rmse": rmse,
                "point_count": x.len(),
            }));
        }
        other => fail(
            &format!("unknown model '{other}'"),
            Some("use 'michaelis_menten' or 'hill_ic50'"),
        ),
    }
}
