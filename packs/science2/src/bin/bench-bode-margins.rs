#![forbid(unsafe_code)]
//! Frequency response of L(s) = gain * N(s) / D(s) * exp(-s T) on a log sweep of w:
//! gain and phase margins with their crossover frequencies, delay margin, bandwidth and resonant
//! peak of L itself, and the peaks of the unity-feedback closed loop T = L/(1+L), S = 1/(1+L).
//!
//! Method. N and D are evaluated at s = jw by Horner's rule. The phase of the rational part is
//! unwrapped along the sweep (the sweep is refined wherever it turns by more than 20 deg between
//! neighbours), anchored at w_min to the low-frequency asymptote; the dead time adds -w T exactly.
//! Crossovers are bracketed on the sweep and bisected to machine precision; peaks are refined by
//! golden section. Closed-loop stability is decided by Routh's array on D + gain N (no dead time),
//! and with dead time by the delay margin of the delay-free loop when that is decisive.

use bench_protocol::{Request, done, fail, out};
use serde_json::{Map, Value, json};
use std::f64::consts::PI;
use std::fmt::Write as _;

#[derive(Clone, Copy)]
struct C {
    re: f64,
    im: f64,
}

impl C {
    fn abs(self) -> f64 {
        self.re.hypot(self.im)
    }
    fn finite(self) -> bool {
        self.re.is_finite() && self.im.is_finite()
    }
    fn mul(self, o: C) -> C {
        C { re: self.re * o.re - self.im * o.im, im: self.re * o.im + self.im * o.re }
    }
    /// Smith's division: no overflow from squaring the denominator.
    fn div(self, d: C) -> C {
        if d.re.abs() >= d.im.abs() {
            let r = d.im / d.re;
            let q = d.re + d.im * r;
            C { re: (self.re + self.im * r) / q, im: (self.im - self.re * r) / q }
        } else {
            let r = d.re / d.im;
            let q = d.im + d.re * r;
            C { re: (self.re * r + self.im) / q, im: (self.im * r - self.re) / q }
        }
    }
    /// arg(self / o), in (-pi, pi].
    fn arg_from(self, o: C) -> f64 {
        let p = self.mul(C { re: o.re, im: -o.im });
        p.im.atan2(p.re)
    }
}

/// Polynomial (highest power first) at s = jw, by Horner's rule.
fn poly(c: &[f64], w: f64) -> C {
    let mut a = C { re: 0.0, im: 0.0 };
    for &k in c {
        a = C { re: -a.im * w + k, im: a.re * w };
    }
    a
}

struct Sys {
    num: Vec<f64>,
    den: Vec<f64>,
    gain: f64,
    dead: f64,
}

impl Sys {
    /// The rational part gain * N(jw) / D(jw).
    fn rat(&self, w: f64) -> C {
        let n = poly(&self.num, w);
        let d = poly(&self.den, w);
        let q = n.div(d);
        C { re: q.re * self.gain, im: q.im * self.gain }
    }
    /// The whole loop, dead time included.
    fn full(&self, w: f64) -> C {
        let (s, c) = (-w * self.dead).sin_cos();
        self.rat(w).mul(C { re: c, im: s })
    }
}

/// The sweep after refinement: frequencies, rational part, unwrapped phase of the rational part.
struct Sweep {
    w: Vec<f64>,
    r: Vec<C>,
    ph: Vec<f64>,
}

impl Sweep {
    /// Total phase (rad, unwrapped, dead time included) at w inside interval i.
    fn phase_in(&self, sys: &Sys, i: usize, w: f64) -> f64 {
        self.ph[i] + sys.rat(w).arg_from(self.r[i]) - w * sys.dead
    }
    fn interval(&self, w: f64) -> usize {
        let i = self.w.partition_point(|&x| x <= w);
        i.saturating_sub(1).min(self.w.len() - 2)
    }
}

fn eval_checked(sys: &Sys, w: f64) -> (f64, C) {
    let r = sys.rat(w);
    if r.finite() {
        return (w, r);
    }
    // A pole exactly on the sweep point: step a hair aside.
    let w2 = w * (1.0 + 1e-7);
    let r2 = sys.rat(w2);
    if r2.finite() {
        return (w2, r2);
    }
    fail(
        &format!("the transfer function is not finite at w = {w:e} rad/s (overflow, or a pole on the imaginary axis)"),
        Some("rescale the coefficients (time-scale s) or narrow w_min_rad_s..w_max_rad_s"),
    )
}

fn refine(sys: &Sys, a: (f64, C), b: (f64, C), depth: u32, sw: &mut Sweep) {
    let turn = b.1.arg_from(a.1).abs();
    if turn > 0.35 && depth < 26 && sw.w.len() < 400_000 {
        let m = eval_checked(sys, (a.0 * b.0).sqrt());
        if m.0 > a.0 && m.0 < b.0 {
            refine(sys, a, m, depth + 1, sw);
            refine(sys, m, b, depth + 1, sw);
            return;
        }
    }
    sw.w.push(b.0);
    sw.r.push(b.1);
}

/// Root of f in [lo, hi] (f changes sign), bisected on a log scale to machine precision.
fn bisect(f: &dyn Fn(f64) -> f64, mut lo: f64, mut hi: f64) -> f64 {
    let flo = f(lo);
    if flo == 0.0 {
        return lo;
    }
    if f(hi) == 0.0 {
        return hi;
    }
    let up = flo < 0.0;
    for _ in 0..200 {
        let m = (lo * hi).sqrt();
        if m <= lo || m >= hi {
            break;
        }
        let fm = f(m);
        if fm == 0.0 {
            return m;
        }
        if (fm < 0.0) == up {
            lo = m;
        } else {
            hi = m;
        }
    }
    (lo * hi).sqrt()
}

/// Maximum of f on [a, b] by golden section on a log scale: (w, f(w)).
fn golden(f: &dyn Fn(f64) -> f64, a: f64, b: f64) -> (f64, f64) {
    let g = (5f64.sqrt() - 1.0) / 2.0;
    let (mut lo, mut hi) = (a.ln(), b.ln());
    let mut x1 = hi - g * (hi - lo);
    let mut x2 = lo + g * (hi - lo);
    let (mut f1, mut f2) = (f(x1.exp()), f(x2.exp()));
    for _ in 0..120 {
        if f1 < f2 {
            lo = x1;
            x1 = x2;
            f1 = f2;
            x2 = lo + g * (hi - lo);
            f2 = f(x2.exp());
        } else {
            hi = x2;
            x2 = x1;
            f2 = f1;
            x1 = hi - g * (hi - lo);
            f1 = f(x1.exp());
        }
        if hi - lo < 1e-13 {
            break;
        }
    }
    let x = (0.5 * (lo + hi)).exp();
    (x, f(x))
}

/// Largest value of ln f over the sweep: (w, ln f, true when the maximum is inside the sweep).
fn peak(w: &[f64], y: &[f64], f: &dyn Fn(f64) -> f64) -> Option<(f64, f64, bool)> {
    let mut best: Option<usize> = None;
    for i in 0..y.len() {
        if y[i].is_finite() && best.is_none_or(|b| y[i] > y[b]) {
            best = Some(i);
        }
    }
    let i = best?;
    if i == 0 || i + 1 == y.len() {
        return Some((w[i], y[i], false));
    }
    let (x, v) = golden(f, w[i - 1], w[i + 1]);
    if v.is_finite() && v >= y[i] { Some((x, v, true)) } else { Some((w[i], y[i], true)) }
}

/// First frequency at which y falls through `level` (y is ln of a magnitude along the sweep).
fn first_fall(w: &[f64], y: &[f64], level: f64, f: &dyn Fn(f64) -> f64) -> Option<f64> {
    if !level.is_finite() {
        return None;
    }
    (0..y.len() - 1).find(|&i| y[i] >= level && y[i + 1] < level).map(|i| bisect(&|x| f(x) - level, w[i], w[i + 1]))
}

/// Roots in the open right half-plane by Routh's array. None when a pivot vanishes (roots on the
/// imaginary axis or mirrored about the origin): the array cannot decide.
fn routh_rhp(p: &[f64]) -> Option<usize> {
    let p: Vec<f64> = p.iter().copied().skip_while(|&x| x == 0.0).collect();
    if p.is_empty() || *p.last()? == 0.0 {
        return None;
    }
    let n = p.len() - 1;
    let cols = n / 2 + 1;
    let mut r0: Vec<f64> = (0..cols).map(|i| p.get(2 * i).copied().unwrap_or(0.0)).collect();
    let mut r1: Vec<f64> = (0..cols).map(|i| p.get(2 * i + 1).copied().unwrap_or(0.0)).collect();
    let mut first = vec![r0[0]];
    for _ in 0..n {
        let scale = r0.iter().chain(r1.iter()).fold(0.0f64, |m, x| m.max(x.abs()));
        if !(r1[0].abs() > 1e-10 * scale) {
            return None;
        }
        first.push(r1[0]);
        let mut r2 = vec![0.0; cols];
        for j in 0..cols - 1 {
            r2[j] = (r1[0] * r0[j + 1] - r0[0] * r1[j + 1]) / r1[0];
        }
        r0 = r1;
        r1 = r2;
    }
    Some(first.windows(2).filter(|p| (p[0] < 0.0) != (p[1] < 0.0)).count())
}

fn coeffs(req: &Request, key: &str) -> Vec<f64> {
    let hint = format!("write {key} as a list of numbers, highest power of s first, e.g. [1, 3, 2, 0] for s^3 + 3 s^2 + 2 s");
    let Some(a) = req.inputs.get(key).and_then(Value::as_array) else {
        fail(&format!("input '{key}' must be a list of polynomial coefficients"), Some(&hint))
    };
    let v: Vec<f64> = a
        .iter()
        .map(|x| x.as_f64().filter(|f| f.is_finite()).unwrap_or_else(|| fail(&format!("input '{key}' holds something that is not a finite number: {x}"), Some(&hint))))
        .skip_while(|&x| x == 0.0)
        .collect();
    if v.is_empty() {
        fail(&format!("input '{key}' has no non-zero coefficient"), Some(&hint));
    }
    // Beyond this range the polynomial over- or underflows inside the sweep and every margin is noise.
    if let Some(bad) = v.iter().find(|x| **x != 0.0 && !(1e-30..=1e30).contains(&x.abs())) {
        fail(
            &format!("input '{key}' holds {bad:e}: non-zero coefficients must lie between 1e-30 and 1e30 in size"),
            Some("rescale the transfer function (divide num and den by a common factor, or change the time unit) and put the overall factor in gain"),
        );
    }
    if v.len() > 31 {
        fail(&format!("input '{key}' has degree {}: at most 30 is supported", v.len() - 1), Some("reduce the model order"));
    }
    v
}

fn num(x: f64) -> Value {
    if x.is_finite() { json!(x) } else { Value::Null }
}
fn opt(x: Option<f64>) -> Value {
    x.map_or(Value::Null, num)
}
fn db(ln_mag: f64) -> f64 {
    ln_mag * 20.0 / std::f64::consts::LN_10
}
/// Degrees, wrapped into (-180, 180].
fn wrap180(d: f64) -> f64 {
    d - 360.0 * ((d - 180.0) / 360.0).ceil()
}

fn main() {
    let req = Request::read();
    let numc = coeffs(&req, "num");
    let denc = coeffs(&req, "den");
    let gain = req.f64("gain").unwrap_or(1.0);
    let dead = req.f64("dead_time_s").unwrap_or(0.0);
    let w_min = req.f64("w_min_rad_s").unwrap_or(1e-3);
    let w_max = req.f64("w_max_rad_s").unwrap_or(1e3);
    let ppd = req.f64("points_per_decade").unwrap_or(100.0);
    let eval_w = req.f64("eval_w_rad_s");
    if !gain.is_finite() || gain == 0.0 {
        fail("gain must be a finite number other than 0", Some("write gain=1 for the transfer function as given"));
    }
    if !dead.is_finite() || dead < 0.0 {
        fail("dead_time_s must be 0 or more seconds", Some("write dead_time_s=0 for no dead time"));
    }
    if !(w_min.is_finite() && w_max.is_finite() && w_min >= 1e-9 && w_max <= 1e9 && w_max >= 1.001 * w_min) {
        fail(
            &format!("the sweep w_min_rad_s={w_min} .. w_max_rad_s={w_max} is not a rising range inside 1e-9 .. 1e9 rad/s"),
            Some("write, for example, w_min_rad_s=0.001 w_max_rad_s=1000"),
        );
    }
    if !(ppd.is_finite() && (10.0..=2000.0).contains(&ppd)) {
        fail("points_per_decade must be between 10 and 2000", Some("write points_per_decade=100"));
    }
    if let Some(we) = eval_w {
        if !(we.is_finite() && we >= w_min && we <= w_max) {
            fail(
                &format!("eval_w_rad_s={we} lies outside the sweep {w_min} .. {w_max} rad/s"),
                Some("move eval_w_rad_s inside the sweep, or widen w_min_rad_s / w_max_rad_s"),
            );
        }
    }
    let sys = Sys { num: numc, den: denc, gain, dead };
    let mut warnings: Vec<String> = vec![];

    // Low- and high-frequency asymptotes, from the coefficients alone.
    let m0 = sys.num.iter().rev().take_while(|&&x| x == 0.0).count() as i64;
    let n0 = sys.den.iter().rev().take_while(|&&x| x == 0.0).count() as i64;
    let c_low = gain * sys.num[sys.num.len() - 1 - m0 as usize] / sys.den[sys.den.len() - 1 - n0 as usize];
    let c_high = gain * sys.num[0] / sys.den[0];
    let rel_deg = sys.den.len() as i64 - sys.num.len() as i64;
    let low_mag = if n0 > m0 { f64::INFINITY } else if n0 < m0 { 0.0 } else { c_low.abs() };
    let high_mag = if rel_deg > 0 { 0.0 } else if rel_deg < 0 { f64::INFINITY } else { c_high.abs() };
    if rel_deg < 0 {
        warnings.push("improper transfer function (numerator degree above denominator): its gain grows without bound at high frequency".into());
    }

    // The sweep.
    let decades = (w_max / w_min).log10();
    let n_base = ((decades * ppd).ceil() as usize).max(2);
    let mut sw = Sweep { w: vec![], r: vec![], ph: vec![] };
    let mut prev = eval_checked(&sys, w_min);
    sw.w.push(prev.0);
    sw.r.push(prev.1);
    for i in 1..=n_base {
        let w = if i == n_base { w_max } else { w_min * (w_max / w_min).powf(i as f64 / n_base as f64) };
        let cur = eval_checked(&sys, w);
        if cur.0 <= prev.0 {
            continue;
        }
        refine(&sys, prev, cur, 0, &mut sw);
        prev = cur;
    }
    let n = sw.w.len();
    if n < 3 {
        fail("the sweep has fewer than 3 points", Some("widen w_min_rad_s .. w_max_rad_s"));
    }
    // Unwrapped phase of the rational part, anchored to the low-frequency asymptote
    // (a negative low-frequency coefficient counts as -180 deg, each net integrator as -90 deg).
    let asym = if c_low < 0.0 { -PI } else { 0.0 } + (m0 - n0) as f64 * PI / 2.0;
    let wrapped = sw.r[0].im.atan2(sw.r[0].re);
    sw.ph.push(wrapped + 2.0 * PI * ((asym - wrapped) / (2.0 * PI)).round());
    let mut jump_at: Option<f64> = None;
    for i in 1..n {
        let d = sw.r[i].arg_from(sw.r[i - 1]);
        if d.abs() > 2.5 && jump_at.is_none() {
            jump_at = Some(sw.w[i]);
        }
        sw.ph.push(sw.ph[i - 1] + d);
    }
    if let Some(w) = jump_at {
        warnings.push(format!("the phase jumps by about 180 deg near w = {w:.6} rad/s: a pole or zero pair on (or extremely close to) the imaginary axis; the phase beyond it, and margins read there, are not trusted"));
    }
    let lnmag: Vec<f64> = sw.r.iter().map(|r| r.abs().ln()).collect();
    let phi: Vec<f64> = (0..n).map(|i| sw.ph[i] - sw.w[i] * dead).collect();
    let lnmag_at = |w: f64| sys.rat(w).abs().ln();

    // Gain crossovers (|L| = 1) and the phase margin at each.
    let mut gcs: Vec<(f64, f64, bool)> = vec![]; // w, PM deg, falling
    for i in 0..n - 1 {
        if (lnmag[i] > 0.0) != (lnmag[i + 1] > 0.0) && (lnmag[i] - lnmag[i + 1]).abs() > 1e-12 {
            let w = bisect(&lnmag_at, sw.w[i], sw.w[i + 1]);
            gcs.push((w, wrap180(180.0 + sw.phase_in(&sys, i, w).to_degrees()), lnmag[i + 1] < lnmag[i]));
        }
    }
    // Phase crossovers (L real and negative: phase = -180 deg - k 360 deg) and the gain margin at each.
    let mut pcs: Vec<(f64, f64, f64)> = vec![]; // w, GM (ratio), phase deg
    'outer: for i in 0..n - 1 {
        if (phi[i] - phi[i + 1]).abs() <= 1e-9 {
            continue;
        }
        let (qa, qb) = (((phi[i] + PI) / (2.0 * PI)).floor() as i64, ((phi[i + 1] + PI) / (2.0 * PI)).floor() as i64);
        for m in qa.min(qb) + 1..=qa.max(qb) {
            let target = 2.0 * PI * m as f64 - PI;
            let w = bisect(&|x| sw.phase_in(&sys, i, x) - target, sw.w[i], sw.w[i + 1]);
            let mag = sys.rat(w).abs();
            if mag > 0.0 && mag.is_finite() {
                pcs.push((w, 1.0 / mag, target.to_degrees()));
            }
            if pcs.len() >= 5000 {
                warnings.push("more than 5000 phase crossovers in the sweep (dead time times w_max is very large): the rest are not listed".into());
                break 'outer;
            }
        }
    }
    let pm = gcs.iter().copied().min_by(|a, b| a.1.total_cmp(&b.1));
    let gm = pcs.iter().copied().min_by(|a, b| a.1.ln().abs().total_cmp(&b.1.ln().abs()));

    // Crossovers the sweep cannot see.
    let mut blind = false;
    if (low_mag > 1.0) != (lnmag[0] > 0.0) && low_mag != 1.0 {
        blind = true;
        warnings.push(format!("the gain crosses 1 below w_min_rad_s = {w_min}: lower w_min_rad_s to see that crossover"));
    }
    if (high_mag > 1.0) != (lnmag[n - 1] > 0.0) && high_mag != 1.0 {
        blind = true;
        warnings.push(format!("the gain crosses 1 above w_max_rad_s = {w_max}: raise w_max_rad_s to see that crossover"));
    }
    if dead > 0.0 && high_mag >= 1.0 {
        blind = true;
        warnings.push("with dead time and a gain that does not fall below 1 at high frequency there are crossovers at every frequency above the sweep".into());
    }

    // Closed loop under unity negative feedback: stability.
    let width = sys.num.len().max(sys.den.len());
    let mut charp = vec![0.0; width];
    for (i, &d) in sys.den.iter().enumerate() {
        charp[width - sys.den.len() + i] += d;
    }
    for (i, &b) in sys.num.iter().enumerate() {
        charp[width - sys.num.len() + i] += gain * b;
    }
    let rhp = routh_rhp(&charp);
    let open_rhp = routh_rhp(&sys.den[..sys.den.len() - n0 as usize]);
    // Delay that puts a closed-loop root on the imaginary axis, counted from the delay-free loop.
    let crit_delay_free = gcs
        .iter()
        .map(|g| {
            let i = sw.interval(g.0);
            let theta = (PI + sw.ph[i] + sys.rat(g.0).arg_from(sw.r[i])).rem_euclid(2.0 * PI);
            theta / g.0
        })
        .fold(f64::INFINITY, f64::min);
    let (stable, basis): (Option<bool>, &str) = if dead == 0.0 {
        match rhp {
            Some(k) => (Some(k == 0), "Routh array of den + gain*num"),
            None => (None, "Routh array has a zero pivot: roots on the imaginary axis or mirrored about the origin"),
        }
    } else if rhp == Some(0) && !blind {
        if dead < crit_delay_free * (1.0 - 1e-9) {
            (Some(true), "delay-free loop stable by Routh, dead time below its delay margin")
        } else if gcs.len() == 1 && gcs[0].2 {
            (Some(false), "delay-free loop stable by Routh, dead time above its delay margin (single falling gain crossover)")
        } else {
            (None, "dead time above the first critical delay with several gain crossovers: not decided here")
        }
    } else {
        (None, "dead time on a delay-free loop that is unstable, marginal or crosses gain 1 outside the sweep: not decided here")
    };
    if stable.is_none() {
        warnings.push(format!("closed-loop stability not decided ({basis})"));
    }
    if stable == Some(false) {
        warnings.push("the closed loop is unstable: the margins say how far the loop is past the limit, not how much room is left".into());
    }
    if open_rhp.is_some_and(|k| k > 0) {
        warnings.push("the open loop has poles in the right half-plane: read the margins with the Nyquist count, not as plain distances".into());
    }
    let delay_margin = if stable == Some(false) {
        None
    } else {
        gcs.iter().map(|g| g.1.rem_euclid(360.0).to_radians() / g.0).min_by(f64::total_cmp).filter(|x| x.is_finite())
    };

    // Shape of L itself: DC gain, -3 dB bandwidth, resonant peak.
    let dc = if n0 > m0 { None } else if n0 < m0 { Some(0.0) } else { Some(c_low) };
    let dc_ref = dc.filter(|c| *c != 0.0).map(|c| c.abs().ln());
    let bandwidth = dc_ref.and_then(|r| first_fall(&sw.w, &lnmag, r - 0.5 * 2f64.ln(), &lnmag_at));
    let pk = peak(&sw.w, &lnmag, &lnmag_at).filter(|p| p.2);
    let resonant = pk.zip(dc_ref).map(|(p, r)| (p.1 - r).exp()).filter(|x| *x > 1.0 + 1e-12);

    // Closed-loop shapes: T = L/(1+L), S = 1/(1+L).
    let one = C { re: 1.0, im: 0.0 };
    let ln_t = |w: f64| {
        let l = sys.full(w);
        l.div(C { re: 1.0 + l.re, im: l.im }).abs().ln()
    };
    let ln_s = |w: f64| {
        let l = sys.full(w);
        one.div(C { re: 1.0 + l.re, im: l.im }).abs().ln()
    };
    let t_curve: Vec<f64> = sw.w.iter().map(|&w| ln_t(w)).collect();
    let s_curve: Vec<f64> = sw.w.iter().map(|&w| ln_s(w)).collect();
    let t_pk = peak(&sw.w, &t_curve, &ln_t);
    let s_pk = peak(&sw.w, &s_curve, &ln_s);
    let t_dc = match dc {
        None => Some(1.0),
        Some(c) if c != 0.0 && c != -1.0 => Some((c / (1.0 + c)).abs()),
        _ => None,
    };
    let cl_bandwidth = t_dc.and_then(|t0| first_fall(&sw.w, &t_curve, t0.ln() - 0.5 * 2f64.ln(), &ln_t));

    // Reading at one chosen frequency.
    let at = eval_w.map(|w| {
        let i = sw.interval(w);
        (sys.rat(w).abs(), sw.phase_in(&sys, i, w).to_degrees())
    });

    // Files.
    let mut csv = String::from("w_rad_s,gain,gain_dB,phase_deg,real,imag,closed_loop_gain_dB,sensitivity_dB\n");
    let cell = |x: f64| if x.is_finite() { format!("{x:.9e}") } else { String::new() };
    for i in 0..n {
        let l = sys.full(sw.w[i]);
        let _ = writeln!(csv, "{},{},{},{},{},{},{},{}", cell(sw.w[i]), cell(lnmag[i].exp()), cell(db(lnmag[i])), cell(phi[i].to_degrees()), cell(l.re), cell(l.im), cell(db(t_curve[i])), cell(db(s_curve[i])));
    }
    if let Err(e) = std::fs::write(out("bode.csv"), csv) {
        fail(&format!("cannot write out/bode.csv: {e}"), None);
    }
    let mut xcsv = String::from("kind,w_rad_s,phase_deg,gain_dB,margin,margin_unit\n");
    let mut table = Map::new();
    for (k, g) in gcs.iter().enumerate() {
        let _ = writeln!(xcsv, "gain_crossover,{},{},0,{},deg", cell(g.0), cell(g.1 - 180.0), cell(g.1));
        if k < 20 {
            table.insert(format!("gain crossover {}", k + 1), json!({"w_rad_s": num(g.0), "phase_margin_deg": num(g.1), "gain_falling": g.2, "ok": g.1 > 0.0}));
        }
    }
    for (k, p) in pcs.iter().enumerate() {
        let _ = writeln!(xcsv, "phase_crossover,{},{},{},{},dB", cell(p.0), cell(p.2), cell(-db(p.1.ln())), cell(db(p.1.ln())));
        if k < 20 {
            table.insert(format!("phase crossover {}", k + 1), json!({"w_rad_s": num(p.0), "gain_margin_dB": num(db(p.1.ln())), "gain_margin": num(p.1), "phase_deg": num(p.2)}));
        }
    }
    if let Err(e) = std::fs::write(out("crossovers.csv"), xcsv) {
        fail(&format!("cannot write out/crossovers.csv: {e}"), None);
    }

    done(json!({
        "gain_margin": opt(gm.map(|g| g.1)),
        "gain_margin_dB": opt(gm.map(|g| db(g.1.ln()))),
        "phase_crossover_rad_s": opt(gm.map(|g| g.0)),
        "phase_margin_deg": opt(pm.map(|g| g.1)),
        "gain_crossover_rad_s": opt(pm.map(|g| g.0)),
        "delay_margin_s": opt(delay_margin),
        "closed_loop_stable": stable,
        "stability_basis": basis,
        "closed_loop_rhp_poles_no_dead_time": rhp,
        "open_loop_rhp_poles": open_rhp,
        "dc_gain": opt(dc),
        "dc_gain_dB": opt(dc_ref.map(db)),
        "bandwidth_rad_s": opt(bandwidth),
        "peak_gain": opt(pk.map(|p| p.1.exp())),
        "peak_gain_dB": opt(pk.map(|p| db(p.1))),
        "resonant_peak": opt(resonant),
        "resonant_peak_dB": opt(resonant.map(|x| db(x.ln()))),
        "resonant_rad_s": opt(resonant.and(pk).map(|p| p.0)),
        "closed_loop_peak": opt(t_pk.map(|p| p.1.exp())),
        "closed_loop_peak_rad_s": opt(t_pk.map(|p| p.0)),
        "closed_loop_bandwidth_rad_s": opt(cl_bandwidth),
        "sensitivity_peak": opt(s_pk.map(|p| p.1.exp())),
        "sensitivity_peak_rad_s": opt(s_pk.map(|p| p.0)),
        "gain_at_w": opt(at.map(|a| a.0)),
        "gain_at_w_dB": opt(at.map(|a| db(a.0.ln()))),
        "phase_at_w_deg": opt(at.map(|a| a.1)),
        "gain_crossover_count": gcs.len(),
        "phase_crossover_count": pcs.len(),
        "crossovers": table,
        "sweep_points": n,
        "warnings": warnings,
    }));
}
