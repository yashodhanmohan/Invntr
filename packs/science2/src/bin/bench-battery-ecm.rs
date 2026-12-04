#![forbid(unsafe_code)]
#![recursion_limit = "256"]
//! Battery cell equivalent-circuit model (Thevenin): an open-circuit voltage source that follows
//! the state of charge (points, joined by straight lines), a series resistance R0 and up to two
//! parallel RC pairs. The current profile is piecewise constant (constant, pulses, csv rows held
//! until the next row, or a discharge-rest-charge-rest round trip).
//!
//! Sign: current is positive on discharge. Cell terminal voltage V = OCV(soc) - I R0 - v1 - v2,
//! d(soc)/dt = -I / Q, dv_k/dt = (I R_k - v_k) / (R_k C_k).
//!
//! Nothing is integrated numerically: within a step the current is constant and the state of
//! charge stays between two OCV points, so soc and OCV are linear in time and each RC voltage is
//! A + B exp(-t/tau) with A = I R_k. The energies are the exact integrals of those expressions.
//! Steps end at the output grid, at an OCV point, at soc 0 or 1, and at a voltage cut-off (found
//! by bisection on the exact V(t) inside the step where it is first seen crossed).
//!
//! Pack: n_series x n_parallel identical cells, no balancing, no wiring resistance. The pack
//! current divides by n_parallel, voltages multiply by n_series, energies by the cell count.

use bench_protocol::{Request, done, fail, out};
use bench_science::{finite_json, read_text_or_file};
use serde_json::{Value, json};

const MAX_STEPS: usize = 200_000;
const MAX_PROFILE_ROWS: usize = 20_000;

struct Cell {
    soc_pts: Vec<f64>,
    ocv_pts: Vec<f64>,
    /// Capacity in A s.
    q: f64,
    r0: f64,
    /// (R in ohm, tau in s) of each active RC pair.
    rc: Vec<(f64, f64)>,
}

impl Cell {
    fn ocv(&self, soc: f64) -> f64 {
        let s = soc.clamp(0.0, 1.0);
        let n = self.soc_pts.len();
        let mut j = 0;
        while j + 2 < n && s > self.soc_pts[j + 1] {
            j += 1;
        }
        let f = (s - self.soc_pts[j]) / (self.soc_pts[j + 1] - self.soc_pts[j]);
        self.ocv_pts[j] + f * (self.ocv_pts[j + 1] - self.ocv_pts[j])
    }
    fn vterm(&self, soc: f64, i: f64, v: &[f64]) -> f64 {
        self.ocv(soc) - i * self.r0 - v.iter().sum::<f64>()
    }
    /// Terminal voltage a time `s` into a step that starts at (`soc`, `v`) with current `i`.
    fn v_at(&self, soc: f64, i: f64, v: &[f64], s: f64) -> f64 {
        let mut u = self.ocv(soc - i * s / self.q) - i * self.r0;
        for (k, &(r, tau)) in self.rc.iter().enumerate() {
            let a = i * r;
            u -= a + (v[k] - a) * (-s / tau).exp();
        }
        u
    }
    fn heat_power(&self, i: f64, v: &[f64]) -> f64 {
        i * i * self.r0 + self.rc.iter().zip(v).map(|(&(r, _), &vk)| vk * vk / r).sum::<f64>()
    }
    fn stored(&self, v: &[f64]) -> f64 {
        // 1/2 C v^2 with C = tau / R
        self.rc.iter().zip(v).map(|(&(r, tau), &vk)| 0.5 * tau / r * vk * vk).sum()
    }
}

#[derive(Clone, Copy, PartialEq)]
enum OnLimit {
    Stop,
    Next,
}

struct Seg {
    /// Cell current, A, positive on discharge.
    i: f64,
    /// Seconds; infinite = until a limit.
    dur: f64,
    /// Charge or discharge ends (normally) when the state of charge reaches this.
    soc_target: Option<f64>,
    on_limit: OnLimit,
}

/// All per cell, energies in J, charge in A s.
struct State {
    t: f64,
    soc: f64,
    v: Vec<f64>,
    e_term: f64,
    e_dis: f64,
    e_chg: f64,
    e_chem: f64,
    heat_r0: f64,
    heat_rc: f64,
    q_out: f64,
    q_in: f64,
    v_lo: f64,
    v_hi: f64,
    soc_lo: f64,
    peak_heat: f64,
    peak_i: f64,
    /// t, i, soc, ocv, v1, v2, v_cell, heat power, energy delivered, heat (cumulative)
    rows: Vec<[f64; 10]>,
}

impl State {
    fn record(&mut self, cell: &Cell, i: f64) {
        let u = cell.vterm(self.soc, i, &self.v);
        let p = cell.heat_power(i, &self.v);
        self.v_lo = self.v_lo.min(u);
        self.v_hi = self.v_hi.max(u);
        self.soc_lo = self.soc_lo.min(self.soc);
        self.peak_heat = self.peak_heat.max(p);
        self.peak_i = self.peak_i.max(i.abs());
        let v1 = self.v.first().copied().unwrap_or(0.0);
        let v2 = self.v.get(1).copied().unwrap_or(0.0);
        self.rows.push([self.t, i, self.soc, cell.ocv(self.soc), v1, v2, u, p, self.e_term, self.heat_r0 + self.heat_rc]);
    }

    /// Exact integrals over a step of length `h` at constant current `i`, the state of charge
    /// going from `self.soc` to `soc1` inside one OCV segment (OCV linear in time).
    fn advance(&mut self, cell: &Cell, i: f64, h: f64, soc1: f64) {
        let int_ocv = 0.5 * (cell.ocv(self.soc) + cell.ocv(soc1)) * h;
        let mut int_v = 0.0;
        for (k, &(r, tau)) in cell.rc.iter().enumerate() {
            let a = i * r;
            let b = self.v[k] - a;
            let x = h / tau;
            let em1 = -(-x).exp_m1(); // 1 - exp(-x)
            let em2 = -(-2.0 * x).exp_m1(); // 1 - exp(-2x)
            int_v += a * h + b * tau * em1;
            self.heat_rc += (a * a * h + 2.0 * a * b * tau * em1 + 0.5 * b * b * tau * em2) / r;
            self.v[k] = a + b * (-x).exp();
        }
        let e = i * (int_ocv - i * cell.r0 * h - int_v);
        self.e_term += e;
        if i > 0.0 {
            self.e_dis += e;
            self.q_out += i * h;
        } else if i < 0.0 {
            self.e_chg -= e;
            self.q_in -= i * h;
        }
        self.e_chem += i * int_ocv;
        self.heat_r0 += i * i * cell.r0 * h;
        self.soc = soc1;
    }
}

fn num_arr(req: &Request, key: &str, default: &[f64]) -> Vec<f64> {
    if matches!(req.inputs.get(key), None | Some(Value::Null)) {
        return default.to_vec();
    }
    let Some(a) = req.inputs.get(key).and_then(Value::as_array) else {
        fail(&format!("input '{key}' must be a list of numbers"), Some(&format!("{key}=[...] with one number per open-circuit-voltage point")));
    };
    a.iter()
        .enumerate()
        .map(|(i, x)| match x.as_f64() {
            Some(f) if f.is_finite() => f,
            _ => fail(&format!("input '{key}' item {i} is not a finite number: {x}"), Some("give plain numbers only")),
        })
        .collect()
}

fn opt(req: &Request, key: &str) -> Option<f64> {
    match req.inputs.get(key) {
        None | Some(Value::Null) => None,
        Some(v) => match v.as_f64() {
            Some(f) if f.is_finite() => Some(f),
            _ => fail(&format!("input '{key}' must be a finite number, got {v}"), Some("leave it out to switch it off")),
        },
    }
}

/// Rows "time_s, current_A"; a first line that is not numbers is taken as the header.
fn parse_profile(text: &str) -> Vec<(f64, f64)> {
    let mut rows = vec![];
    let mut seen_data = false;
    for (ln, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let f: Vec<&str> = line.split([',', ';', '\t', ' ']).filter(|s| !s.is_empty()).collect();
        let parsed = if f.len() >= 2 { f[0].parse::<f64>().ok().zip(f[1].parse::<f64>().ok()) } else { None };
        match parsed {
            Some((t, i)) if t.is_finite() && i.is_finite() => {
                seen_data = true;
                rows.push((t, i));
            }
            _ if !seen_data && rows.is_empty() && ln < 5 => continue, // header
            _ => fail(
                &format!("profile line {} is not 'time_s,current_A': \"{line}\"", ln + 1),
                Some("two numbers per line, time in s then current in A (positive = discharge), e.g. \"0,2\\n600,0\\n1000,0\""),
            ),
        }
        if rows.len() > MAX_PROFILE_ROWS {
            fail(&format!("the current profile has more than {MAX_PROFILE_ROWS} rows"), Some("thin the profile (average it over longer steps)"));
        }
    }
    rows
}

fn num(x: f64) -> Value {
    finite_json(x)
}

fn main() {
    let req = Request::read();

    // ---- the cell ----
    let soc_pts = num_arr(&req, "ocv_soc", &[0.0, 1.0]);
    let ocv_pts = num_arr(&req, "ocv_V", &[3.0, 4.2]);
    if soc_pts.len() != ocv_pts.len() {
        fail(
            &format!("ocv_soc has {} points and ocv_V has {}", soc_pts.len(), ocv_pts.len()),
            Some("give one open-circuit voltage per state-of-charge point"),
        );
    }
    if soc_pts.len() < 2 {
        fail("the open-circuit curve needs at least 2 points", Some("ocv_soc=[0,1] ocv_V=[3.0,4.2] is the shortest curve"));
    }
    if soc_pts.iter().any(|&s| s > 1.0 + 1e-12) {
        fail("ocv_soc goes above 1", Some("state of charge is a fraction from 0 to 1: divide percent by 100"));
    }
    if soc_pts.windows(2).any(|w| w[1] <= w[0]) {
        fail("ocv_soc must rise strictly from point to point", Some("sort the points by state of charge and drop duplicates"));
    }
    if soc_pts[0].abs() > 1e-12 || (soc_pts[soc_pts.len() - 1] - 1.0).abs() > 1e-12 {
        fail(
            "the open-circuit curve must start at state of charge 0 and end at 1",
            Some("add the end points: the voltage of the empty cell at ocv_soc 0 and of the full cell at ocv_soc 1"),
        );
    }
    if ocv_pts.iter().any(|&u| u <= 0.0) {
        fail("every ocv_V must be above 0 V", Some("give the cell's open-circuit voltage in volts, e.g. 3.0 to 4.2"));
    }
    let mut warnings: Vec<String> = vec![];
    if ocv_pts.windows(2).any(|w| w[1] < w[0]) {
        warnings.push("the open-circuit voltage falls somewhere as the state of charge rises: check the order of ocv_V".into());
    }

    let capacity_ah = req.f64("capacity_Ah").unwrap_or(3.0);
    if !(capacity_ah > 0.0 && capacity_ah.is_finite()) {
        fail(&format!("capacity_Ah must be above 0, got {capacity_ah}"), Some("the cell's capacity in ampere-hours, e.g. capacity_Ah=3"));
    }
    let r0 = req.f64("r0_ohm").unwrap_or(0.0);
    if !(r0 >= 0.0 && r0.is_finite()) {
        fail(&format!("r0_ohm must be 0 or more, got {r0}"), Some("the series resistance of one cell in ohm, e.g. r0_ohm=0.03"));
    }
    let mut rc: Vec<(f64, f64)> = vec![];
    let mut rc_in: Vec<(f64, f64)> = vec![];
    for (rk, ck) in [("r1_ohm", "c1_F"), ("r2_ohm", "c2_F")] {
        let r = req.f64(rk).unwrap_or(0.0);
        let c = req.f64(ck).unwrap_or(0.0);
        if !(r >= 0.0 && c >= 0.0 && r.is_finite() && c.is_finite()) {
            fail(&format!("{rk} and {ck} must be 0 or more, got {r} and {c}"), Some("set both to 0 to leave the RC pair out"));
        }
        if (r > 0.0) != (c > 0.0) {
            fail(
                &format!("{rk} = {r} with {ck} = {c}: an RC pair needs both"),
                Some(&format!("set both above 0, or both to 0 (a resistance without a capacitor belongs in r0_ohm; {ck} alone carries no current at rest and is left out)")),
            );
        }
        if r > 0.0 {
            if rk == "r2_ohm" && rc.is_empty() {
                fail("the second RC pair is set but the first is not", Some("put a single RC pair in r1_ohm and c1_F"));
            }
            rc.push((r, r * c));
            rc_in.push((r, c));
        }
    }
    let soc0 = req.f64("soc0").unwrap_or(1.0);
    if !(0.0..=1.0).contains(&soc0) {
        fail(&format!("soc0 must be between 0 and 1, got {soc0}"), Some("the starting state of charge as a fraction, e.g. soc0=0.8"));
    }
    let ns = req.f64("n_series").unwrap_or(1.0);
    let np = req.f64("n_parallel").unwrap_or(1.0);
    if !(ns >= 1.0 && np >= 1.0 && ns.fract() == 0.0 && np.fract() == 0.0) {
        fail(&format!("n_series and n_parallel must be whole numbers of at least 1, got {ns} and {np}"), Some("n_series=1 n_parallel=1 is a single cell"));
    }
    let v_min = opt(&req, "v_min_V");
    let v_max = opt(&req, "v_max_V");
    if let (Some(a), Some(b)) = (v_min, v_max) {
        if a >= b {
            fail(&format!("v_min_V ({a}) must be below v_max_V ({b})"), Some("both are per cell, e.g. v_min_V=3.0 v_max_V=4.2"));
        }
    }
    let cell = Cell { soc_pts, ocv_pts, q: capacity_ah * 3600.0, r0, rc };

    // ---- the current profile, as segments of constant cell current ----
    let profile = req.str("profile").unwrap_or("constant").to_string();
    let current = req.f64("current_A").unwrap_or(0.0);
    if !current.is_finite() {
        fail("current_A must be a finite number", Some("pack current in A, positive on discharge"));
    }
    let duration = opt(&req, "duration_s").filter(|&d| d != 0.0);
    if duration.is_some_and(|d| d < 0.0) {
        fail("duration_s must be 0 or more", Some("leave duration_s out to run until the cell is empty, full or at a cut-off"));
    }
    let rest_s = req.f64("rest_s").unwrap_or(0.0);
    if !(rest_s >= 0.0 && rest_s.is_finite()) {
        fail("rest_s must be 0 or more", Some("rest_s=600 rests ten minutes"));
    }
    let mut segs: Vec<Seg> = vec![];
    let mut open_ended = false;
    match profile.as_str() {
        "constant" => {
            if current == 0.0 && duration.is_none() {
                fail("a zero current needs a duration: nothing would ever end the run", Some("set duration_s, e.g. duration_s=3600"));
            }
            open_ended = duration.is_none();
            segs.push(Seg { i: current / np, dur: duration.unwrap_or(f64::INFINITY), soc_target: None, on_limit: OnLimit::Stop });
        }
        "pulse" => {
            let on = req.f64("pulse_on_s").unwrap_or(0.0);
            let n = req.f64("pulse_count").unwrap_or(1.0);
            if !(on > 0.0 && on.is_finite()) {
                fail("pulse_on_s must be above 0", Some("the length of each current pulse in s, e.g. pulse_on_s=10"));
            }
            if !(n >= 1.0 && n <= 5000.0 && n.fract() == 0.0) {
                fail(&format!("pulse_count must be a whole number from 1 to 5000, got {n}"), Some("pulse_count=1"));
            }
            if current == 0.0 {
                fail("a pulse needs a current", Some("set current_A (pack current, positive on discharge)"));
            }
            for _ in 0..n as usize {
                segs.push(Seg { i: current / np, dur: on, soc_target: None, on_limit: OnLimit::Stop });
                if rest_s > 0.0 {
                    segs.push(Seg { i: 0.0, dur: rest_s, soc_target: None, on_limit: OnLimit::Stop });
                }
            }
        }
        "csv" => {
            let text = read_text_or_file(&req, "profile_csv", "profile_file").unwrap_or_else(|e| {
                fail(&format!("profile \"csv\" has no rows: {e}"), Some("profile_csv=\"0,2\\n600,0\\n1000,0\" (time_s,current_A; each current holds until the next row; the last row is the end)"))
            });
            let rows = parse_profile(&text);
            if rows.len() < 2 {
                fail("the current profile needs at least 2 rows", Some("each row's current holds until the next row's time; the last row only marks the end"));
            }
            for w in rows.windows(2) {
                if w[1].0 <= w[0].0 {
                    fail(&format!("profile times must rise: {} s is followed by {} s", w[0].0, w[1].0), Some("sort the rows by time and drop repeated times"));
                }
                segs.push(Seg { i: w[0].1 / np, dur: w[1].0 - w[0].0, soc_target: None, on_limit: OnLimit::Stop });
            }
            if rows[rows.len() - 1].1 != 0.0 {
                warnings.push("the last profile row only marks the end: its current is not applied".into());
            }
        }
        "round_trip" => {
            let i_dis = current.abs();
            let i_chg = opt(&req, "charge_current_A").map(f64::abs).unwrap_or(i_dis);
            if i_dis == 0.0 || i_chg == 0.0 {
                fail("a round trip needs a discharge and a charge current above 0", Some("set current_A (and charge_current_A if the charge current differs)"));
            }
            segs.push(Seg { i: i_dis / np, dur: duration.unwrap_or(f64::INFINITY), soc_target: None, on_limit: OnLimit::Next });
            if rest_s > 0.0 {
                segs.push(Seg { i: 0.0, dur: rest_s, soc_target: None, on_limit: OnLimit::Stop });
            }
            segs.push(Seg { i: -i_chg / np, dur: f64::INFINITY, soc_target: Some(soc0), on_limit: OnLimit::Stop });
            if rest_s > 0.0 {
                segs.push(Seg { i: 0.0, dur: rest_s, soc_target: None, on_limit: OnLimit::Stop });
            }
        }
        other => fail(&format!("unknown profile \"{other}\""), Some("profile is one of \"constant\", \"pulse\", \"csv\", \"round_trip\"")),
    }

    // ---- the output grid ----
    let est_total: f64 = segs.iter().map(|s| if s.dur.is_finite() { s.dur } else { cell.q / s.i.abs() }).sum();
    let dt = match opt(&req, "dt_s") {
        Some(d) if d > 0.0 => d,
        Some(d) => fail(&format!("dt_s must be above 0, got {d}"), Some("leave dt_s out for about 2000 points over the run")),
        None => est_total / 2000.0,
    };
    if !(dt > 0.0 && dt.is_finite()) {
        fail("the profile has no length", Some("give a duration above 0 s"));
    }
    if est_total / dt > 50_000.0 {
        fail(
            &format!("dt_s = {dt:.3e} s over about {est_total:.0} s is more than 50000 points"),
            Some(&format!("raise dt_s to at least {:.3} s or leave it out (the model is exact at any step; dt_s only sets the trace)", est_total / 50_000.0)),
        );
    }

    // ---- run ----
    let nrc = cell.rc.len();
    let mut st = State {
        t: 0.0,
        soc: soc0,
        v: vec![0.0; nrc],
        e_term: 0.0,
        e_dis: 0.0,
        e_chg: 0.0,
        e_chem: 0.0,
        heat_r0: 0.0,
        heat_rc: 0.0,
        q_out: 0.0,
        q_in: 0.0,
        v_lo: f64::INFINITY,
        v_hi: f64::NEG_INFINITY,
        soc_lo: soc0,
        peak_heat: 0.0,
        peak_i: 0.0,
        rows: vec![],
    };
    let ocv_start = cell.ocv(soc0);
    st.record(&cell, 0.0);
    let mut stop = "profile_end";
    let mut t_cut: Option<f64> = None;
    let mut first_drop: Option<f64> = None;
    let mut prev_i = 0.0;
    let mut steps = 0usize;
    let mut rest_start: Option<Vec<f64>> = None;
    let mut rest_len = 0.0;
    let nseg = segs.len();
    'run: for (k, seg) in segs.iter().enumerate() {
        let i = seg.i;
        if i != prev_i {
            if first_drop.is_none() && prev_i == 0.0 {
                first_drop = Some(cell.vterm(st.soc, 0.0, &st.v) - cell.vterm(st.soc, i, &st.v));
            }
            st.record(&cell, i);
        }
        prev_i = i;
        let final_rest = k + 1 == nseg && i == 0.0;
        if final_rest {
            rest_start = Some(st.v.clone());
        }
        let t0 = st.t;
        let mut ts = 0.0_f64;
        let mut n = 0u64;
        let mut anchor = (st.soc, 0.0_f64);
        loop {
            if ts >= seg.dur {
                break;
            }
            // Where this segment must end: a voltage cut-off already crossed, a state-of-charge bound.
            let (bound, is_target) = if i > 0.0 {
                match seg.soc_target {
                    Some(s) => (s.max(0.0), true),
                    None => (0.0, false),
                }
            } else {
                match seg.soc_target {
                    Some(s) => (s.min(1.0), true),
                    None => (1.0, false),
                }
            };
            if i != 0.0 {
                let u = cell.vterm(st.soc, i, &st.v);
                let cut = if i > 0.0 { v_min.is_some_and(|m| u <= m) } else { v_max.is_some_and(|m| u >= m) };
                let at_bound = if i > 0.0 { st.soc <= bound } else { st.soc >= bound };
                if at_bound && is_target {
                    break;
                }
                if cut || at_bound {
                    if cut {
                        t_cut.get_or_insert(st.t);
                    }
                    if seg.on_limit == OnLimit::Next {
                        break;
                    }
                    stop = match (cut, i > 0.0) {
                        (true, true) => "cutoff_low",
                        (true, false) => "cutoff_high",
                        (false, true) => "empty",
                        (false, false) => "full",
                    };
                    break 'run;
                }
            }
            steps += 1;
            if steps > MAX_STEPS {
                fail(&format!("the run needs more than {MAX_STEPS} steps"), Some("raise dt_s, shorten the profile or use fewer open-circuit points"));
            }
            let target = ((n + 1) as f64 * dt).min(seg.dur);
            let mut h = target - ts;
            let mut snap: Option<f64> = None;
            if i > 0.0 {
                let tb = (st.soc - bound) * cell.q / i;
                if tb <= h {
                    h = tb;
                    snap = Some(bound);
                }
                if let Some(&kn) = cell.soc_pts.iter().rev().find(|&&p| p < st.soc) {
                    let tk = (st.soc - kn) * cell.q / i;
                    if kn > bound && tk < h {
                        h = tk;
                        snap = Some(kn);
                    }
                }
            } else if i < 0.0 {
                let tb = (bound - st.soc) * cell.q / -i;
                if tb <= h {
                    h = tb;
                    snap = Some(bound);
                }
                if let Some(&kn) = cell.soc_pts.iter().find(|&&p| p > st.soc) {
                    let tk = (kn - st.soc) * cell.q / -i;
                    if kn < bound && tk < h {
                        h = tk;
                        snap = Some(kn);
                    }
                }
            }
            // A cut-off crossed inside the step: the exact V(t) of the step, bisected.
            let mut cut = false;
            let limit = if i > 0.0 { v_min } else if i < 0.0 { v_max } else { None };
            if let Some(m) = limit {
                let sign = if i > 0.0 { 1.0 } else { -1.0 };
                // g > 0 inside the limits
                let g = |s: f64| sign * (cell.v_at(st.soc, i, &st.v, s) - m);
                if g(h) < 0.0 {
                    let (mut lo, mut hi) = (0.0_f64, h);
                    for _ in 0..200 {
                        let mid = 0.5 * (lo + hi);
                        if mid <= lo || mid >= hi {
                            break;
                        }
                        if g(mid) > 0.0 { lo = mid } else { hi = mid }
                    }
                    h = hi;
                    snap = None;
                    cut = true;
                }
            }
            let on_grid = snap.is_none() && !cut;
            let ts1 = if on_grid { target } else { ts + h };
            let soc1 = match snap {
                Some(s) => s,
                None => anchor.0 - i * (ts1 - anchor.1) / cell.q,
            };
            st.advance(&cell, i, h, soc1);
            ts = ts1;
            st.t = t0 + ts;
            if on_grid {
                n += 1;
            } else if snap.is_some() {
                anchor = (soc1, ts);
            }
            st.record(&cell, i);
            if cut {
                t_cut.get_or_insert(st.t);
                if seg.on_limit == OnLimit::Next {
                    break;
                }
                stop = if i > 0.0 { "cutoff_low" } else { "cutoff_high" };
                break 'run;
            }
        }
        if final_rest {
            rest_len = ts;
        }
    }

    // ---- readings ----
    let cells = ns * np;
    let wh = 1.0 / 3600.0;
    let completed = stop == "profile_end" || open_ended;
    let stored_end = cell.stored(&st.v);
    let heat = st.heat_r0 + st.heat_rc;
    let residual = st.e_chem - st.e_term - heat - stored_end;
    let soc_back = (st.soc - soc0).abs() < 1e-9;
    let round_trip = if st.e_dis > 0.0 && st.e_chg > 0.0 && soc_back && stop == "profile_end" { Some(st.e_dis / st.e_chg) } else { None };
    if profile == "round_trip" && round_trip.is_none() {
        warnings.push(if st.q_out == 0.0 {
            "no charge was removed: the discharge was already at its limit when it started".to_string()
        } else {
            "the charge stopped before the state of charge was back at its start: no round-trip efficiency".to_string()
        });
    }
    if st.v_lo < 0.0 {
        warnings.push("the cell voltage goes below 0 V: the current is beyond what this cell can give (above OCV / R0); the figures are outside the model".into());
    }
    if st.t == 0.0 && stop != "profile_end" {
        warnings.push(format!("nothing ran: the cell was already at its limit ({stop}) when the current started"));
    }
    if !completed {
        warnings.push(format!("the profile was cut short at {:.6} s ({stop})", st.t));
    }
    let full_energy: f64 = cell.soc_pts.windows(2).zip(cell.ocv_pts.windows(2)).map(|(s, u)| 0.5 * (u[0] + u[1]) * (s[1] - s[0])).sum::<f64>() * cell.q;
    let ocv_end = cell.ocv(st.soc);
    // Terminal voltage at the end, under the last current applied.
    let v_end = cell.vterm(st.soc, prev_i, &st.v);
    let rc_end = |k: usize| st.v.get(k).copied().map(num).unwrap_or(Value::Null);
    let tau = |k: usize| cell.rc.get(k).map(|x| num(x.1)).unwrap_or(Value::Null);
    let rest_frac = |k: usize| match (&rest_start, st.v.get(k)) {
        (Some(v0), Some(&v1)) if v0[k] != 0.0 && rest_len > 0.0 => num(v1 / v0[k]),
        _ => Value::Null,
    };
    let rest_v0 = |k: usize| rest_start.as_ref().and_then(|v| v.get(k).copied()).map(num).unwrap_or(Value::Null);
    let r_dc = cell.r0 + rc_in.iter().map(|x| x.0).sum::<f64>();

    // ---- the trace ----
    let mut csv = String::from("time_s,pack_current_A,soc,ocv_V,rc1_V,rc2_V,cell_voltage_V,pack_voltage_V,pack_heat_W,energy_delivered_Wh,heat_Wh\n");
    for r in &st.rows {
        csv.push_str(&format!(
            "{},{},{},{},{},{},{},{},{},{},{}\n",
            r[0],
            r[1] * np,
            r[2],
            r[3],
            r[4],
            r[5],
            r[6],
            r[6] * ns,
            r[7] * cells,
            r[8] * cells * wh,
            r[9] * cells * wh
        ));
    }
    if let Err(e) = std::fs::write(out("trace.csv"), csv) {
        fail(&format!("cannot write out/trace.csv: {e}"), None);
    }

    done(json!({
        "profile": profile,
        "completed": completed,
        "stop_reason": stop,
        "runtime_s": num(st.t),
        "runtime_h": num(st.t / 3600.0),
        "time_to_cutoff_s": t_cut.map(num).unwrap_or(Value::Null),
        "soc_start": num(soc0),
        "soc_end": num(st.soc),
        "soc_min": num(st.soc_lo),
        "ocv_start_V": num(ocv_start),
        "ocv_end_V": num(ocv_end),
        "instant_drop_V": first_drop.map(num).unwrap_or(Value::Null),
        "cell_voltage_end_V": num(v_end),
        "cell_voltage_min_V": num(st.v_lo),
        "cell_voltage_max_V": num(st.v_hi),
        "pack_voltage_start_V": num(ocv_start * ns),
        "pack_voltage_end_V": num(v_end * ns),
        "pack_voltage_min_V": num(st.v_lo * ns),
        "pack_voltage_max_V": num(st.v_hi * ns),
        "cell_current_peak_A": num(st.peak_i),
        "tau1_s": tau(0),
        "tau2_s": tau(1),
        "rc1_voltage_end_V": rc_end(0),
        "rc2_voltage_end_V": rc_end(1),
        "final_rest_s": if rest_start.is_some() { num(rest_len) } else { Value::Null },
        "rc1_voltage_rest_start_V": rest_v0(0),
        "rc1_rest_fraction": rest_frac(0),
        "rc2_rest_fraction": rest_frac(1),
        "charge_out_Ah": num(st.q_out * np * wh),
        "charge_in_Ah": num(st.q_in * np * wh),
        "energy_discharged_Wh": num(st.e_dis * cells * wh),
        "energy_charged_Wh": num(st.e_chg * cells * wh),
        "energy_delivered_Wh": num(st.e_term * cells * wh),
        "energy_chemical_Wh": num(st.e_chem * cells * wh),
        "heat_Wh": num(heat * cells * wh),
        "heat_J": num(heat * cells),
        "heat_r0_J": num(st.heat_r0 * cells),
        "heat_rc_J": num(st.heat_rc * cells),
        "rc_stored_J": num(stored_end * cells),
        "energy_balance_residual_J": num(residual * cells),
        "heat_mean_W": if st.t > 0.0 { num(heat * cells / st.t) } else { Value::Null },
        "heat_peak_W": num(st.peak_heat * cells),
        "round_trip_efficiency": round_trip.map(num).unwrap_or(Value::Null),
        "n_cells": cells,
        "pack_capacity_Ah": num(capacity_ah * np),
        "pack_energy_full_Wh": num(full_energy * cells * wh),
        "pack_r0_ohm": num(cell.r0 * ns / np),
        "pack_dc_resistance_ohm": num(r_dc * ns / np),
        "trace_rows": st.rows.len(),
        "steps": steps,
        "warnings": warnings,
        "files": ["trace.csv"],
    }));
}
