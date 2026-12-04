#![forbid(unsafe_code)]
//! bench-modal-chain: undamped modes of a spring-mass chain (n masses in a line, fixed-fixed,
//! fixed-free or free-free; uniform or per-element masses and stiffnesses).
//!
//! Method. K = C^T diag(k) C with C the spring incidence matrix, so the mass-weighted matrix
//! M^-1/2 K M^-1/2 equals G^T G with G = diag(sqrt k) C M^-1/2. The natural frequencies are the
//! singular values of G and the mass-weighted mode shapes its right singular vectors. They are
//! found with one-sided (Hestenes) Jacobi rotations on the columns of G: no squaring of the
//! frequencies, so the rigid-body mode of a free-free chain comes out at rounding level, not at
//! its square root. The result is then checked against K and M built from the inputs alone
//! (residual, M-orthogonality, trace, effective masses summing to the total mass).
//!
//! Base excitation: both supports of a fixed-fixed chain move together, so the influence vector
//! is all ones. Effective modal mass of mode j = (phi_j^T M 1)^2 / (phi_j^T M phi_j).

use bench_protocol::{Request, done, fail, out};
use bench_science::finite_json;
use serde_json::{Value, json};
use std::f64::consts::PI;

const N_MAX: usize = 200;
const M_MIN: f64 = 1e-30;
const M_MAX: f64 = 1e12;
const K_MIN: f64 = 1e-12;
const K_MAX: f64 = 1e15;
const MAX_SWEEPS: usize = 100;
const CHECK_TOL: f64 = 1e-9;

#[derive(Clone, Copy, PartialEq)]
enum Boundary {
    FixedFixed,
    FixedFree,
    FreeFree,
}

impl Boundary {
    fn name(self) -> &'static str {
        match self {
            Boundary::FixedFixed => "fixed_fixed",
            Boundary::FixedFree => "fixed_free",
            Boundary::FreeFree => "free_free",
        }
    }
    fn springs(self, n: usize) -> usize {
        match self {
            Boundary::FixedFixed => n + 1,
            Boundary::FixedFree => n,
            Boundary::FreeFree => n.saturating_sub(1),
        }
    }
    /// The masses at the two ends of spring `e`, counted from the left; `None` is a wall.
    fn ends(self, e: usize, n: usize) -> (Option<usize>, Option<usize>) {
        let (l, r) = match self {
            Boundary::FreeFree => (e as i64, e as i64 + 1),
            _ => (e as i64 - 1, e as i64),
        };
        let pick = |i: i64| if i >= 0 && (i as usize) < n { Some(i as usize) } else { None };
        (pick(l), pick(r))
    }
    /// The springs from the left end, as "wall-m1, m1-m2, ...": all of them up to four, else the
    /// first two, an ellipsis and the last.
    fn layout(self, n: usize) -> String {
        let name = |i: Option<usize>| i.map_or("wall".to_string(), |i| format!("m{}", i + 1));
        let s: Vec<String> = (0..self.springs(n))
            .map(|e| {
                let (a, b) = self.ends(e, n);
                format!("{}-{}", name(a), name(b))
            })
            .collect();
        if s.len() <= 4 { s.join(", ") } else { format!("{}, {}, ..., {}", s[0], s[1], s[s.len() - 1]) }
    }
}

fn dot(a: &[f64], b: &[f64]) -> f64 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

/// A positive number input with limits, or the default when it is absent.
fn positive(req: &Request, key: &str, default: f64, lo: f64, hi: f64, unit: &str) -> f64 {
    match req.inputs.get(key) {
        None | Some(Value::Null) => default,
        Some(v) => match v.as_f64() {
            Some(x) if x.is_finite() && x >= lo && x <= hi => x,
            _ => fail(
                &format!("'{key}' is {v}; it must be a number from {lo:e} to {hi:e} {unit}"),
                Some(&format!("write {key}={default}")),
            ),
        },
    }
}

/// A list of positive numbers; an absent or empty list is `None`.
fn positive_list(req: &Request, key: &str, lo: f64, hi: f64, unit: &str) -> Option<Vec<f64>> {
    let v = req.inputs.get(key)?;
    if v.is_null() {
        return None;
    }
    let Some(a) = v.as_array() else {
        fail(&format!("'{key}' must be a list of numbers in {unit}, got {v}"), Some(&format!("write {key}='[1.0, 2.0, 1.5]'")))
    };
    if a.is_empty() {
        return None;
    }
    let mut xs = Vec::with_capacity(a.len());
    for (i, x) in a.iter().enumerate() {
        match x.as_f64() {
            Some(f) if f.is_finite() && f >= lo && f <= hi => xs.push(f),
            _ => fail(
                &format!("'{key}' entry {} is {x}; every entry must be a number from {lo:e} to {hi:e} {unit}", i + 1),
                Some("a mass or a spring that is not there is not a zero: leave it out and shorten the chain"),
            ),
        }
    }
    Some(xs)
}

/// One-sided Jacobi: rotates pairs of columns of `g` (and of `v`, which starts as the identity)
/// until all columns are orthogonal. The column norms are then the singular values and the
/// columns of `v` the right singular vectors. Returns (sweeps used, settled).
fn jacobi_columns(g: &mut [Vec<f64>], v: &mut [Vec<f64>]) -> (usize, bool) {
    let n = g.len();
    let rows = g.first().map_or(0, Vec::len);
    let tol = f64::EPSILON * (rows.max(n) as f64).sqrt().max(1.0);
    // A column this short (against a largest column of 1) is a zero singular value already.
    let floor2 = f64::EPSILON * f64::EPSILON;
    for sweep in 1..=MAX_SWEEPS {
        let mut rotated = false;
        for p in 0..n.saturating_sub(1) {
            for q in (p + 1)..n {
                let alpha = dot(&g[p], &g[p]);
                let beta = dot(&g[q], &g[q]);
                if alpha <= floor2 || beta <= floor2 {
                    continue;
                }
                let gamma = dot(&g[p], &g[q]);
                if gamma.abs() <= tol * (alpha * beta).sqrt() {
                    continue;
                }
                rotated = true;
                let zeta = (beta - alpha) / (2.0 * gamma);
                let t = zeta.signum() / (zeta.abs() + (1.0 + zeta * zeta).sqrt());
                let c = 1.0 / (1.0 + t * t).sqrt();
                let s = c * t;
                let (head, tail) = g.split_at_mut(q);
                for (x, y) in head[p].iter_mut().zip(tail[0].iter_mut()) {
                    let (a, b) = (*x, *y);
                    *x = c * a - s * b;
                    *y = s * a + c * b;
                }
                let (head, tail) = v.split_at_mut(q);
                for (x, y) in head[p].iter_mut().zip(tail[0].iter_mut()) {
                    let (a, b) = (*x, *y);
                    *x = c * a - s * b;
                    *y = s * a + c * b;
                }
            }
        }
        if !rotated {
            return (sweep, true);
        }
    }
    (MAX_SWEEPS, false)
}

/// K x for the chain, straight from the spring list.
fn apply_k(boundary: Boundary, k: &[f64], x: &[f64]) -> Vec<f64> {
    let n = x.len();
    let mut f = vec![0.0; n];
    for (e, &ke) in k.iter().enumerate() {
        let (a, b) = boundary.ends(e, n);
        let stretch = b.map_or(0.0, |i| x[i]) - a.map_or(0.0, |i| x[i]);
        if let Some(i) = b {
            f[i] += ke * stretch;
        }
        if let Some(i) = a {
            f[i] -= ke * stretch;
        }
    }
    f
}

fn list(xs: &[f64]) -> Value {
    Value::Array(xs.iter().map(|&x| finite_json(x)).collect())
}

fn cell(x: f64) -> String {
    if x.is_finite() { format!("{x}") } else { String::new() }
}

fn main() {
    let req = Request::read();

    let boundary = match req.str("boundary").unwrap_or("fixed_free") {
        "fixed_fixed" => Boundary::FixedFixed,
        "fixed_free" => Boundary::FixedFree,
        "free_free" => Boundary::FreeFree,
        other => fail(
            &format!("'boundary' is \"{other}\"; the chain's ends are fixed_fixed, fixed_free or free_free"),
            Some("write boundary='\"fixed_free\"'"),
        ),
    };

    let masses_in = positive_list(&req, "masses_kg", M_MIN, M_MAX, "kg");
    let springs_in = positive_list(&req, "stiffnesses_N_per_m", K_MIN, K_MAX, "N/m");
    let n_in: Option<usize> = match req.inputs.get("n") {
        None | Some(Value::Null) => None,
        Some(v) => match v.as_f64() {
            Some(x) if x.fract() == 0.0 && x >= 1.0 && x <= N_MAX as f64 => Some(x as usize),
            _ => fail(&format!("'n' is {v}; the number of masses is a whole number from 1 to {N_MAX}"), Some("write n=5")),
        },
    };

    let n = match (&masses_in, n_in, &springs_in) {
        (Some(ms), Some(n), _) if ms.len() != n => fail(
            &format!("'n' is {n} but 'masses_kg' lists {} masses", ms.len()),
            Some(&format!("leave 'n' out (the list sets it) or list {n} masses")),
        ),
        (Some(ms), _, _) => ms.len(),
        (None, Some(n), _) => n,
        (None, None, Some(ks)) => match boundary {
            Boundary::FixedFixed if ks.len() < 2 => fail(
                "a fixed_fixed chain has one more spring than masses, so 'stiffnesses_N_per_m' needs at least 2 entries",
                Some("write stiffnesses_N_per_m='[1000, 1000]' for one mass between two walls"),
            ),
            Boundary::FixedFixed => ks.len() - 1,
            Boundary::FixedFree => ks.len(),
            Boundary::FreeFree => ks.len() + 1,
        },
        (None, None, None) => 3,
    };
    if n > N_MAX {
        fail(&format!("the chain has {n} masses; this instrument takes at most {N_MAX}"), Some("lump neighbouring masses, or use a finite-element instrument for a continuous bar"));
    }
    if boundary == Boundary::FreeFree && n < 2 {
        fail("a free_free chain needs at least 2 masses: one free mass has no spring and no frequency", Some("write n=2, or boundary='\"fixed_free\"' for one mass on a spring"));
    }
    let n_springs = boundary.springs(n);
    if let Some(ks) = &springs_in {
        if ks.len() != n_springs {
            fail(
                &format!(
                    "'stiffnesses_N_per_m' lists {} springs; a {} chain of {n} masses has {n_springs} ({})",
                    ks.len(),
                    boundary.name(),
                    boundary.layout(n)
                ),
                Some(&format!("list {n_springs} stiffnesses from the left end, or change 'boundary' or 'n'")),
            );
        }
    }
    let mass_default = positive(&req, "mass_kg", 1.0, M_MIN, M_MAX, "kg");
    let stiff_default = positive(&req, "stiffness_N_per_m", 1000.0, K_MIN, K_MAX, "N/m");
    let m: Vec<f64> = masses_in.unwrap_or_else(|| vec![mass_default; n]);
    let k: Vec<f64> = springs_in.unwrap_or_else(|| vec![stiff_default; n_springs]);
    let listed = match req.inputs.get("modes_listed") {
        None | Some(Value::Null) => 10,
        Some(v) => match v.as_f64() {
            Some(x) if x.fract() == 0.0 && x >= 1.0 && x <= N_MAX as f64 => x as usize,
            _ => fail(&format!("'modes_listed' is {v}; it is a whole number from 1 to {N_MAX}"), Some("write modes_listed=10")),
        },
    }
    .min(n);

    // G = diag(sqrt k) C M^-1/2, stored by columns (one column per mass).
    let rows = n_springs;
    let mut g = vec![vec![0.0_f64; rows]; n];
    for (e, &ke) in k.iter().enumerate() {
        let (a, b) = boundary.ends(e, n);
        if let Some(i) = a {
            g[i][e] = -(ke / m[i]).sqrt();
        }
        if let Some(i) = b {
            g[i][e] = (ke / m[i]).sqrt();
        }
    }
    let s0 = g.iter().map(|c| dot(c, c)).fold(0.0_f64, f64::max).sqrt();
    if !(s0.is_finite() && s0 > 0.0) {
        fail("the stiffness-to-mass ratios are out of range for double precision", Some("check the units: masses in kg, stiffnesses in N/m"));
    }
    for col in g.iter_mut() {
        for x in col.iter_mut() {
            *x /= s0;
        }
    }
    let mut v: Vec<Vec<f64>> = (0..n).map(|j| (0..n).map(|i| if i == j { 1.0 } else { 0.0 }).collect()).collect();
    let (sweeps, settled) = jacobi_columns(&mut g, &mut v);

    let sigma: Vec<f64> = g.iter().map(|c| s0 * dot(c, c).sqrt()).collect();
    let mut order: Vec<usize> = (0..n).collect();
    order.sort_by(|&a, &b| sigma[a].total_cmp(&sigma[b]));
    let sigma_max = sigma.iter().cloned().fold(0.0_f64, f64::max);
    // Numerical rank, as LAPACK and NumPy count it: below max(rows, n) eps sigma_max is zero.
    let zero_tol = 8.0 * (rows.max(n) as f64) * f64::EPSILON * sigma_max;

    let total_mass: f64 = m.iter().sum();
    let mut omega = Vec::with_capacity(n);
    let mut shapes: Vec<Vec<f64>> = Vec::with_capacity(n); // mass-normalised, physical coordinates
    let mut shown: Vec<Vec<f64>> = Vec::with_capacity(n); // largest component 1, first component positive
    let mut eff = Vec::with_capacity(n);
    let mut gamma_shown = Vec::with_capacity(n);
    let mut sign_changes: Vec<usize> = Vec::with_capacity(n);
    let mut rigid = 0usize;
    for &j in &order {
        let w = if sigma[j] <= zero_tol {
            rigid += 1;
            0.0
        } else {
            sigma[j]
        };
        omega.push(w);
        let phi: Vec<f64> = (0..n).map(|i| v[j][i] / m[i].sqrt()).collect();
        let l: f64 = (0..n).map(|i| m[i] * phi[i]).sum();
        let mm: f64 = (0..n).map(|i| m[i] * phi[i] * phi[i]).sum();
        eff.push(l * l / mm);
        let amax = phi.iter().fold(0.0_f64, |a, x| a.max(x.abs()));
        let mut hat: Vec<f64> = phi.iter().map(|x| x / amax).collect();
        if hat.iter().find(|x| x.abs() > 1e-9).is_some_and(|x| *x < 0.0) {
            for x in hat.iter_mut() {
                *x = -*x;
            }
        }
        for x in hat.iter_mut() {
            if x.abs() < 1e-12 {
                *x = 0.0;
            }
        }
        let lh: f64 = (0..n).map(|i| m[i] * hat[i]).sum();
        let mh: f64 = (0..n).map(|i| m[i] * hat[i] * hat[i]).sum();
        gamma_shown.push(lh / mh);
        let signs: Vec<bool> = hat.iter().filter(|x| x.abs() > 1e-9).map(|x| *x > 0.0).collect();
        sign_changes.push(signs.windows(2).filter(|p| p[0] != p[1]).count());
        shapes.push(phi);
        shown.push(hat);
    }
    let omega_max = omega.iter().cloned().fold(0.0_f64, f64::max);

    // Checks against K and M built from the inputs alone.
    let mut max_residual = 0.0_f64;
    for (j, phi) in shapes.iter().enumerate() {
        let kx = apply_k(boundary, &k, phi);
        let mx: Vec<f64> = (0..n).map(|i| m[i] * phi[i]).collect();
        let r: f64 = (0..n).map(|i| (kx[i] - omega[j] * omega[j] * mx[i]).powi(2)).sum::<f64>().sqrt();
        max_residual = max_residual.max(r / (omega_max * omega_max * dot(&mx, &mx).sqrt()));
    }
    let mut orth = 0.0_f64;
    for a in 0..n {
        for b in a..n {
            let s: f64 = (0..n).map(|i| m[i] * shapes[a][i] * shapes[b][i]).sum();
            orth = orth.max((s - if a == b { 1.0 } else { 0.0 }).abs());
        }
    }
    let mut diag = vec![0.0_f64; n];
    for (e, &ke) in k.iter().enumerate() {
        let (a, b) = boundary.ends(e, n);
        for i in [a, b].into_iter().flatten() {
            diag[i] += ke;
        }
    }
    let trace: f64 = (0..n).map(|i| diag[i] / m[i]).sum();
    let sum_w2: f64 = omega.iter().map(|w| w * w).sum();
    let trace_error = (sum_w2 - trace).abs() / trace;
    let eff_sum: f64 = eff.iter().sum();
    let mass_sum_error = (eff_sum - total_mass).abs() / total_mass;
    let oscillation_ok = sign_changes.iter().enumerate().all(|(j, &c)| c == j);

    let mut warnings: Vec<String> = vec![];
    let mut failed = 0usize;
    for (what, x) in [
        ("residual of K phi = w^2 M phi", max_residual),
        ("M-orthogonality of the modes", orth),
        ("sum of w^2 against the trace of M^-1 K", trace_error),
        ("effective masses against the total mass", mass_sum_error),
    ] {
        if !(x <= CHECK_TOL) {
            failed += 1;
            warnings.push(format!("check failed: {what} is off by {x:.2e} (limit {CHECK_TOL:.0e})"));
        }
    }
    let expected_rigid = usize::from(boundary == Boundary::FreeFree);
    if rigid != expected_rigid {
        failed += 1;
        warnings.push(format!(
            "{rigid} modes are numerically at zero frequency where a {} chain has {expected_rigid}: the stiffness or mass spread is beyond double precision",
            boundary.name()
        ));
    }
    let checks_ok = failed == 0;
    if !settled {
        warnings.push(format!("the Jacobi rotations had not settled after {MAX_SWEEPS} sweeps; the checks above decide whether the modes can be used"));
    }
    if !oscillation_ok {
        warnings.push("a chain's mode j has j-1 sign changes; some shapes here do not: near-equal frequencies (weakly coupled parts) leave those shapes poorly determined".to_string());
    }
    if boundary == Boundary::FreeFree {
        warnings.push("free-free chain: there is no base to shake, and the rigid-body mode carries all the effective mass".to_string());
    }

    let freq: Vec<f64> = omega.iter().map(|w| w / (2.0 * PI)).collect();
    let period: Vec<f64> = omega.iter().map(|&w| if w > 0.0 { 2.0 * PI / w } else { f64::NAN }).collect();
    let frac: Vec<f64> = eff.iter().map(|x| x / total_mass).collect();
    let mut cum = Vec::with_capacity(n);
    let mut run = 0.0;
    for x in &frac {
        run += x;
        cum.push(run);
    }
    let modes_for_90 = cum.iter().position(|&c| c >= 0.9 - 1e-12).map(|i| i + 1);
    let first_elastic = omega.iter().position(|&w| w > 0.0);
    let fundamental = first_elastic.map_or(f64::NAN, |i| omega[i]);
    let fundamental_fraction = first_elastic.map_or(f64::NAN, |i| frac[i]);
    let rms_omega = (sum_w2 / n as f64).sqrt();
    let geo_omega = if rigid == 0 { (omega.iter().map(|w| w.ln()).sum::<f64>() / n as f64).exp() } else { f64::NAN };

    // Files: every mode, and every shape.
    let mut csv = String::from("mode,omega_rad_per_s,frequency_Hz,period_s,effective_mass_kg,effective_mass_fraction,cumulative_mass_fraction,participation_factor,sign_changes\n");
    for j in 0..n {
        csv.push_str(&format!(
            "{},{},{},{},{},{},{},{},{}\n",
            j + 1,
            cell(omega[j]),
            cell(freq[j]),
            cell(period[j]),
            cell(eff[j]),
            cell(frac[j]),
            cell(cum[j]),
            cell(gamma_shown[j]),
            sign_changes[j]
        ));
    }
    if let Err(e) = std::fs::write(out("modes.csv"), csv) {
        fail(&format!("cannot write out/modes.csv: {e}"), None);
    }
    let mut csv = String::from("mass,mass_kg");
    for j in 0..n {
        csv.push_str(&format!(",mode_{}", j + 1));
    }
    csv.push('\n');
    for i in 0..n {
        csv.push_str(&format!("{},{}", i + 1, cell(m[i])));
        for hat in &shown {
            csv.push_str(&format!(",{}", cell(hat[i])));
        }
        csv.push('\n');
    }
    if let Err(e) = std::fs::write(out("mode_shapes.csv"), csv) {
        fail(&format!("cannot write out/mode_shapes.csv: {e}"), None);
    }

    let table: Vec<Value> = (0..listed)
        .map(|j| {
            json!({
                "name": format!("mode {}", j + 1),
                "omega_rad_per_s": finite_json(omega[j]),
                "frequency_Hz": finite_json(freq[j]),
                "period_s": finite_json(period[j]),
                "effective_mass_kg": finite_json(eff[j]),
                "effective_mass_fraction": finite_json(frac[j]),
                "cumulative_mass_fraction": finite_json(cum[j]),
                "participation_factor": finite_json(gamma_shown[j]),
                "sign_changes": sign_changes[j],
            })
        })
        .collect();

    done(json!({
        "boundary": boundary.name(),
        "n_dof": n,
        "n_springs": n_springs,
        "total_mass_kg": finite_json(total_mass),
        "omega_rad_per_s": list(&omega),
        "frequency_Hz": list(&freq),
        "period_s": list(&period),
        "fundamental_omega_rad_per_s": finite_json(fundamental),
        "fundamental_frequency_Hz": finite_json(fundamental / (2.0 * PI)),
        "fundamental_period_s": finite_json(2.0 * PI / fundamental),
        "fundamental_mass_fraction": finite_json(fundamental_fraction),
        "highest_frequency_Hz": finite_json(omega_max / (2.0 * PI)),
        "rigid_body_modes": rigid,
        "effective_mass_kg": list(&eff),
        "effective_mass_fraction": list(&frac),
        "cumulative_mass_fraction": list(&cum),
        "effective_mass_sum_kg": finite_json(eff_sum),
        "participation_factor": list(&gamma_shown),
        "modes_for_90_pct_mass": modes_for_90,
        "rms_omega_rad_per_s": finite_json(rms_omega),
        "geometric_mean_omega_rad_per_s": finite_json(geo_omega),
        "mode_shapes": shown.iter().take(listed).map(|s| list(s)).collect::<Vec<Value>>(),
        "sign_changes": sign_changes,
        "oscillation_ok": oscillation_ok,
        "max_residual": finite_json(max_residual),
        "orthogonality_error": finite_json(orth),
        "trace_error": finite_json(trace_error),
        "mass_sum_error": finite_json(mass_sum_error),
        "jacobi_sweeps": sweeps,
        "checks_ok": checks_ok,
        "warnings": warnings,
        "modes": table,
    }))
}
