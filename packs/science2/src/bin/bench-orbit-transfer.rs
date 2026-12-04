#![forbid(unsafe_code)]
//! Impulsive manoeuvres between coplanar, coaxial orbits around one body (two-body motion):
//! Hohmann and bi-elliptic transfers between circular or elliptic orbits, a plane change (pure, or
//! combined with the highest burn), phasing in a circular orbit; delta-v per burn, coast time and
//! propellant by the rocket equation.
//!
//! Everything comes from the vis-viva equation v^2 = GM (2/r - 1/a). No tables: the only constants
//! are the default body (Earth's GM and equatorial radius, single values) and standard gravity.

use bench_protocol::{Request, done, fail, out};
use bench_science::finite_json;
use serde_json::{Map, Value, json};
use std::f64::consts::PI;
use std::fmt::Write as _;

/// Standard gravity, exact by definition (3rd CGPM, 1901), m/s^2.
const G0: f64 = 9.806_65;

/// Speed at radius `r` on the orbit whose two apses are `r` and `other` (vis-viva, a = (r + other)/2).
fn v_at(mu: f64, r: f64, other: f64) -> f64 {
    (2.0 * mu * other / (r * (r + other))).sqrt()
}

/// Time from one apsis to the other on the orbit with apses `ra`, `rb`: pi sqrt(a^3 / GM).
fn half_period(mu: f64, ra: f64, rb: f64) -> f64 {
    let a = 0.5 * (ra + rb);
    PI * (a * a * a / mu).sqrt()
}

#[derive(Clone, Copy)]
struct Orbit {
    rp: f64,
    ra: f64,
}

impl Orbit {
    fn sma(&self) -> f64 {
        0.5 * (self.rp + self.ra)
    }
    fn period(&self, mu: f64) -> f64 {
        2.0 * half_period(mu, self.rp, self.ra)
    }
    fn v_apo(&self, mu: f64) -> f64 {
        v_at(mu, self.ra, self.rp)
    }
    fn same(&self, o: &Orbit) -> bool {
        (self.rp - o.rp).abs() <= 1e-12 * self.rp && (self.ra - o.ra).abs() <= 1e-12 * self.ra
    }
}

#[derive(Clone)]
struct Burn {
    name: String,
    r: f64,
    v_before: f64,
    v_after: f64,
    turn: f64,
}

impl Burn {
    /// Law of cosines in the form that stays exact for a zero burn:
    /// dv^2 = (v_after - v_before)^2 + 4 v_before v_after sin^2(turn/2).
    fn dv(&self) -> f64 {
        let d = self.v_after - self.v_before;
        let s = (0.5 * self.turn).sin();
        (d * d + 4.0 * self.v_before * self.v_after * s * s).sqrt()
    }
}

/// A coast from radius `r0` at angle `th0` to radius `r1` half a revolution later.
#[derive(Clone, Copy)]
struct Leg {
    r0: f64,
    r1: f64,
    th0: f64,
}

/// Two tangential burns: from one apsis of orbit 1 to the opposite apsis of orbit 2.
fn hohmann(mu: f64, o1: Orbit, o2: Orbit, depart_peri: bool) -> (Vec<Burn>, Vec<Leg>) {
    let (ra, other1) = if depart_peri { (o1.rp, o1.ra) } else { (o1.ra, o1.rp) };
    let (rb, other2) = if depart_peri { (o2.ra, o2.rp) } else { (o2.rp, o2.ra) };
    let th0 = if depart_peri { 0.0 } else { PI };
    (
        vec![
            Burn { name: "departure".into(), r: ra, v_before: v_at(mu, ra, other1), v_after: v_at(mu, ra, rb), turn: 0.0 },
            Burn { name: "arrival".into(), r: rb, v_before: v_at(mu, rb, ra), v_after: v_at(mu, rb, other2), turn: 0.0 },
        ],
        vec![Leg { r0: ra, r1: rb, th0 }],
    )
}

/// Three tangential burns through an intermediate apsis `ri`: out, turn round, back to the same
/// side of orbit 2.
fn bielliptic(mu: f64, o1: Orbit, o2: Orbit, ri: f64, depart_peri: bool) -> (Vec<Burn>, Vec<Leg>) {
    let (ra, other1) = if depart_peri { (o1.rp, o1.ra) } else { (o1.ra, o1.rp) };
    let (rc, other2) = if depart_peri { (o2.rp, o2.ra) } else { (o2.ra, o2.rp) };
    let th0 = if depart_peri { 0.0 } else { PI };
    (
        vec![
            Burn { name: "departure".into(), r: ra, v_before: v_at(mu, ra, other1), v_after: v_at(mu, ra, ri), turn: 0.0 },
            Burn { name: "intermediate".into(), r: ri, v_before: v_at(mu, ri, ra), v_after: v_at(mu, ri, rc), turn: 0.0 },
            Burn { name: "arrival".into(), r: rc, v_before: v_at(mu, rc, ri), v_after: v_at(mu, rc, other2), turn: 0.0 },
        ],
        vec![Leg { r0: ra, r1: ri, th0 }, Leg { r0: ri, r1: rc, th0: th0 + PI }],
    )
}

fn total(burns: &[Burn]) -> f64 {
    burns.iter().map(Burn::dv).sum()
}

/// The cheaper of the two departure points, unless one is asked for.
fn pick<F: Fn(bool) -> (Vec<Burn>, Vec<Leg>)>(depart: &str, plan: F) -> (Vec<Burn>, Vec<Leg>, bool) {
    match depart {
        "periapsis" => {
            let (b, l) = plan(true);
            (b, l, true)
        }
        "apoapsis" => {
            let (b, l) = plan(false);
            (b, l, false)
        }
        _ => {
            let (bp, lp) = plan(true);
            let (ba, la) = plan(false);
            if total(&ba) < total(&bp) * (1.0 - 1e-12) { (ba, la, false) } else { (bp, lp, true) }
        }
    }
}

/// The radius ratio above which a bi-elliptic transfer through infinity beats Hohmann (below it
/// Hohmann always wins), found with the same burn routines the transfers use.
fn ratio_never_below() -> f64 {
    let c = Orbit { rp: 1.0, ra: 1.0 };
    let f = |ratio: f64| {
        let o2 = Orbit { rp: ratio, ra: ratio };
        total(&hohmann(1.0, c, o2, true).0) - total(&bielliptic(1.0, c, o2, 1e18 * ratio, true).0)
    };
    bisect(f, 2.0, 20.0)
}

/// The radius ratio above which every bi-elliptic transfer (any intermediate radius beyond the
/// target) beats Hohmann: where going an inch past the target starts to pay.
fn ratio_always_above() -> f64 {
    let c = Orbit { rp: 1.0, ra: 1.0 };
    let f = |ratio: f64| {
        let o2 = Orbit { rp: ratio, ra: ratio };
        total(&bielliptic(1.0, c, o2, ratio * (1.0 + 1e-6), true).0) - total(&hohmann(1.0, c, o2, true).0)
    };
    // f > 0 (bi-elliptic dearer) below the threshold, < 0 above: bisect on -f rising.
    bisect(|x| -f(x), 12.0, 20.0)
}

/// Root of a function that is negative at `lo` and positive at `hi`.
fn bisect<F: Fn(f64) -> f64>(f: F, mut lo: f64, mut hi: f64) -> f64 {
    for _ in 0..200 {
        let mid = 0.5 * (lo + hi);
        if f(mid) < 0.0 { lo = mid } else { hi = mid }
    }
    0.5 * (lo + hi)
}

fn km(x: f64) -> f64 {
    x / 1000.0
}

/// Points along the orbit that has radius `r0` at angle `th0` and `r1` opposite, over `span` radians.
fn sample(rows: &mut String, curve: &str, r0: f64, r1: f64, th0: f64, span: f64, n: usize) {
    let p = 2.0 * r0 * r1 / (r0 + r1);
    let e = (r1 - r0) / (r1 + r0);
    for i in 0..=n {
        let d = span * i as f64 / n as f64;
        let r = p / (1.0 + e * d.cos());
        let th = th0 + d;
        let _ = writeln!(rows, "{curve},{:.6},{:.6}", km(r * th.cos()), km(r * th.sin()));
    }
}

fn main() {
    let req = Request::read();
    let positive = |key: &str, default: f64, unit: &str| -> f64 {
        let x = req.f64(key).unwrap_or(default);
        if !(x.is_finite() && x > 0.0) {
            fail(&format!("{key} must be a number above 0 {unit}, got {x}"), Some(&format!("write a positive value, for example {key}={default}")));
        }
        x
    };

    let mu = positive("mu_m3_s2", 3.986_004_418e14, "m^3/s^2");
    let isp = positive("isp_s", 320.0, "s");
    let m0 = positive("initial_mass_kg", 1000.0, "kg");
    let body_km = req.f64("body_radius_km").unwrap_or(6378.137);
    if !(body_km.is_finite() && body_km >= 0.0) {
        fail(&format!("body_radius_km must be 0 or more, got {body_km}"), Some("write the body's radius in km, or 0 to switch the surface check off"));
    }
    let given = req.str("given").unwrap_or("altitude");
    let offset_km = match given {
        "altitude" => body_km,
        "radius" => 0.0,
        other => fail(&format!("given is '{other}'"), Some("write given='\"altitude\"' (above body_radius_km) or given='\"radius\"' (from the centre)")),
    };
    let radius = |key: &str| -> Option<f64> {
        let x = req.f64(key)?;
        let r = (x + offset_km) * 1000.0;
        if !(r.is_finite() && r > 0.0) {
            fail(
                &format!("{key} = {x} km gives a radius of {} km from the centre: it must be above 0", km(r)),
                Some(if given == "altitude" { "altitudes are measured above body_radius_km; write a larger value" } else { "write a radius above 0 km, or use given='\"altitude\"'" }),
            );
        }
        Some(r)
    };
    let orbit = |n: u8, default_peri_km: f64| -> Orbit {
        let (kp, ka) = (format!("orbit{n}_peri_km"), format!("orbit{n}_apo_km"));
        let rp = radius(&kp).unwrap_or((default_peri_km + offset_km) * 1000.0);
        let ra = radius(&ka).unwrap_or(rp);
        if ra < rp {
            fail(&format!("{ka} ({} km radius) is below {kp} ({} km radius)", km(ra), km(rp)), Some(&format!("swap the two, or leave {ka} out for a circular orbit")));
        }
        Orbit { rp, ra }
    };
    let o1 = orbit(1, 300.0);
    let o2 = orbit(2, 35_786.0);

    let manoeuvre = req.str("manoeuvre").unwrap_or("hohmann");
    let depart = req.str("depart_at").unwrap_or("auto");
    if !matches!(depart, "auto" | "periapsis" | "apoapsis") {
        fail(&format!("depart_at is '{depart}'"), Some("write depart_at='\"auto\"', '\"periapsis\"' or '\"apoapsis\"'"));
    }
    let turn_deg = req.f64("plane_change_deg").unwrap_or(0.0);
    if !(turn_deg.is_finite() && (0.0..=180.0).contains(&turn_deg)) {
        fail(&format!("plane_change_deg must be between 0 and 180 deg, got {turn_deg}"), Some("write the angle between the two orbit planes, 0 to 180"));
    }
    let turn = turn_deg.to_radians();
    let plane_at = req.str("plane_change_at").unwrap_or("combined");
    if !matches!(plane_at, "combined" | "separate") {
        fail(&format!("plane_change_at is '{plane_at}'"), Some("write plane_change_at='\"combined\"' (with the highest burn) or '\"separate\"' (a burn of its own)"));
    }

    let mut warnings: Vec<String> = Vec::new();
    let mut notes: Vec<String> = Vec::new();
    let mut burns: Vec<Burn>;
    let mut legs: Vec<Leg> = Vec::new();
    let mut time_s: f64;
    let mut depart_peri = true;
    let mut plane_burn: Option<usize> = None;
    let mut phasing_orbit: Option<(f64, f64)> = None;
    let mut compare = Map::new();
    let final_orbit: Orbit;

    match manoeuvre {
        "hohmann" | "bielliptic" => {
            final_orbit = o2;
            let ri = radius("intermediate_km");
            let (hb, hl, hp) = pick(depart, |p| hohmann(mu, o1, o2, p));
            let h_total = total(&hb);
            let r_top = o1.ra.max(o2.ra);
            let be = match ri {
                Some(ri) if ri >= r_top * (1.0 - 1e-12) => Some(pick(depart, |p| bielliptic(mu, o1, o2, ri, p))),
                Some(ri) if manoeuvre == "bielliptic" => fail(
                    &format!("intermediate_km gives a radius of {} km, below the larger orbit's apoapsis at {} km", km(ri), km(r_top)),
                    Some(&format!("write intermediate_km of at least {} ({given})", km(r_top) - offset_km)),
                ),
                Some(_) => {
                    notes.push("intermediate_km is below the larger orbit: no bi-elliptic comparison made".into());
                    None
                }
                None if manoeuvre == "bielliptic" => fail("a bi-elliptic transfer needs intermediate_km", Some("write intermediate_km, the far turning point, beyond both orbits (for example 4 times the larger radius)")),
                None => None,
            };
            compare.insert("hohmann_dv_m_s".into(), finite_json(h_total));
            if let Some((bb, _, _)) = &be {
                let b_total = total(bb);
                compare.insert("bielliptic_dv_m_s".into(), finite_json(b_total));
                compare.insert("bielliptic_saving_m_s".into(), finite_json(h_total - b_total));
                compare.insert("bielliptic_cheaper".into(), json!(b_total < h_total));
            }
            // Out to infinity and back: the limit of the bi-elliptic transfer, in closed form.
            let escape = |p: bool| {
                let (ra, oa) = if p { (o1.rp, o1.ra) } else { (o1.ra, o1.rp) };
                let (rc, oc) = if p { (o2.rp, o2.ra) } else { (o2.ra, o2.rp) };
                ((2.0 * mu / ra).sqrt() - v_at(mu, ra, oa)) + ((2.0 * mu / rc).sqrt() - v_at(mu, rc, oc))
            };
            compare.insert("biparabolic_dv_m_s".into(), finite_json(escape(true).min(escape(false))));

            if manoeuvre == "bielliptic" {
                let (bb, bl, bp) = be.unwrap_or_else(|| fail("a bi-elliptic transfer needs intermediate_km", Some("write intermediate_km beyond both orbits")));
                burns = bb;
                legs = bl;
                depart_peri = bp;
                if total(&burns) > h_total {
                    notes.push(format!("this bi-elliptic transfer costs {:.3} m/s more than the Hohmann transfer", total(&burns) - h_total));
                }
            } else {
                burns = hb;
                legs = hl;
                depart_peri = hp;
            }
            time_s = legs.iter().map(|l| half_period(mu, l.r0, l.r1)).sum();
            if manoeuvre == "hohmann" && o1.same(&o2) {
                legs.clear();
                time_s = 0.0;
                notes.push("the two orbits are the same: no transfer is needed".into());
            }
            if turn > 0.0 {
                if plane_at == "combined" {
                    // The burn at the largest radius is the slowest point: turning costs least there.
                    let mut k = 0;
                    for (i, b) in burns.iter().enumerate() {
                        if b.r >= burns[k].r {
                            k = i;
                        }
                    }
                    burns[k].turn = turn;
                    burns[k].name = format!("{} + plane change", burns[k].name);
                    plane_burn = Some(k);
                } else {
                    let (v1, v2) = (o1.v_apo(mu), o2.v_apo(mu));
                    if v2 <= v1 {
                        burns.push(Burn { name: "plane change in orbit 2".into(), r: o2.ra, v_before: v2, v_after: v2, turn });
                        plane_burn = Some(burns.len() - 1);
                    } else {
                        burns.insert(0, Burn { name: "plane change in orbit 1".into(), r: o1.ra, v_before: v1, v_after: v1, turn });
                        plane_burn = Some(0);
                    }
                    notes.push("the separate plane change is made at apoapsis of the slower orbit; the coast to that point is not in the transfer time".into());
                }
            }
        }
        "plane_change" => {
            final_orbit = o1;
            let v = o1.v_apo(mu);
            burns = vec![Burn { name: "plane change".into(), r: o1.ra, v_before: v, v_after: v, turn }];
            plane_burn = Some(0);
            time_s = 0.0;
            if turn == 0.0 {
                notes.push("plane_change_deg is 0: nothing to do".into());
            }
        }
        "phasing" => {
            final_orbit = o1;
            if o1.ra > o1.rp * (1.0 + 1e-9) {
                fail("phasing is only worked out for a circular orbit 1", Some("leave orbit1_apo_km out, or set it equal to orbit1_peri_km"));
            }
            let phase = req.f64("phase_angle_deg").unwrap_or(0.0);
            if !(phase.is_finite() && phase.abs() <= 360.0) {
                fail(&format!("phase_angle_deg must be between -360 and 360 deg, got {phase}"), Some("write how far the target is ahead of you (positive) or behind (negative), in degrees"));
            }
            let revs = req.f64("phasing_revs").unwrap_or(1.0);
            if !(revs.is_finite() && revs >= 1.0 && revs.fract() == 0.0) {
                fail(&format!("phasing_revs must be a whole number of 1 or more, got {revs}"), Some("write phasing_revs=1 (or more revolutions for a gentler manoeuvre)"));
            }
            let r = o1.rp;
            let period = o1.period(mu);
            // A target ahead is caught by a shorter orbit: one phasing revolution gains phase/revs.
            let ratio = 1.0 - phase / (360.0 * revs);
            let a = r * ratio.max(0.0).powf(2.0 / 3.0);
            let other = 2.0 * a - r;
            if !(other > 0.0) {
                fail(
                    &format!("catching up {phase} deg in {revs} revolution(s) needs a phasing orbit with period {:.4} of the circular one: it would pass through the centre", ratio),
                    Some("raise phasing_revs, or approach from the other side with a negative phase_angle_deg"),
                );
            }
            let v = v_at(mu, r, r);
            let vp = v_at(mu, r, other);
            burns = vec![
                Burn { name: "enter phasing orbit".into(), r, v_before: v, v_after: vp, turn: 0.0 },
                Burn { name: "return to orbit".into(), r, v_before: vp, v_after: v, turn: 0.0 },
            ];
            time_s = revs * ratio * period;
            phasing_orbit = Some((r, other));
            compare.insert("phasing_other_apsis_km".into(), finite_json(km(other)));
            compare.insert("phasing_period_s".into(), finite_json(ratio * period));
            if phase == 0.0 {
                time_s = 0.0;
                phasing_orbit = None;
                notes.push("phase_angle_deg is 0: nothing to do".into());
            } else if other < body_km * 1000.0 {
                warnings.push(format!("the phasing orbit dips to {:.1} km from the centre, below the body's radius of {body_km} km: raise phasing_revs", km(other)));
            }
        }
        other => fail(&format!("manoeuvre is '{other}'"), Some("write manoeuvre='\"hohmann\"', '\"bielliptic\"', '\"plane_change\"' or '\"phasing\"'")),
    }

    // Surface check on the orbits themselves and on every coast arc.
    let surface = body_km * 1000.0;
    if o1.rp < surface {
        warnings.push(format!("orbit 1 reaches {:.1} km from the centre, below the body's radius of {body_km} km", km(o1.rp)));
    }
    if matches!(manoeuvre, "hohmann" | "bielliptic") && o2.rp < surface {
        warnings.push(format!("orbit 2 reaches {:.1} km from the centre, below the body's radius of {body_km} km", km(o2.rp)));
    }

    // Rocket equation, burn by burn: m_after = m_before exp(-dv / (Isp g0)).
    let ve = isp * G0;
    let mut mass = m0;
    let mut table = Map::new();
    let mut csv = String::from("burn,where,radius_km,speed_before_m_s,speed_after_m_s,turn_deg,dv_m_s,propellant_kg,mass_after_kg\n");
    for (i, b) in burns.iter().enumerate() {
        let dv = b.dv();
        let after = mass * (-dv / ve).exp();
        let _ = writeln!(csv, "{},{},{:.6},{:.6},{:.6},{:.6},{:.6},{:.6},{:.6}", i + 1, b.name, km(b.r), b.v_before, b.v_after, b.turn.to_degrees(), dv, mass - after, after);
        table.insert(
            format!("{} {}", i + 1, b.name),
            json!({
                "radius_km": finite_json(km(b.r)),
                "speed_before_m_s": finite_json(b.v_before),
                "speed_after_m_s": finite_json(b.v_after),
                "turn_deg": finite_json(b.turn.to_degrees()),
                "dv_m_s": finite_json(dv),
                "propellant_kg": finite_json(mass - after),
                "mass_after_kg": finite_json(after),
            }),
        );
        mass = after;
    }
    let dv_total = total(&burns);
    let final_mass = m0 * (-dv_total / ve).exp();
    if !(dv_total.is_finite() && time_s.is_finite() && final_orbit.period(mu).is_finite() && o1.period(mu).is_finite()) {
        fail(
            "these orbits are outside what double precision can hold (a speed, period or delta-v under- or overflows)",
            Some("check the units: orbit sizes in km, GM in m^3/s^2"),
        );
    }
    if !(final_mass > 0.0 && (m0 / final_mass).is_finite()) {
        fail(
            &format!("a delta-v of {dv_total:.3} m/s at an exhaust speed of {ve:e} m/s leaves no spacecraft: the mass ratio overflows"),
            Some("raise isp_s (chemical engines: 200 to 460 s; electric: 1000 to 5000 s)"),
        );
    }
    if let Err(e) = std::fs::write(out("burns.csv"), csv) {
        fail(&format!("cannot write burns.csv: {e}"), None);
    }

    // The picture in the orbit plane (the plane change is not drawn).
    let mut path = String::from("curve,x_km,y_km\n");
    sample(&mut path, "orbit_1", o1.rp, o1.ra, 0.0, 2.0 * PI, 180);
    if matches!(manoeuvre, "hohmann" | "bielliptic") {
        sample(&mut path, "orbit_2", o2.rp, o2.ra, 0.0, 2.0 * PI, 180);
    }
    for (i, l) in legs.iter().enumerate() {
        sample(&mut path, &format!("transfer_{}", i + 1), l.r0, l.r1, l.th0, PI, 120);
    }
    if let Some((r, other)) = phasing_orbit {
        sample(&mut path, "phasing_orbit", r, other, 0.0, 2.0 * PI, 180);
    }
    if let Err(e) = std::fs::write(out("trajectory.csv"), path) {
        fail(&format!("cannot write trajectory.csv: {e}"), None);
    }

    // What going further out would cost: total delta-v against the intermediate radius.
    if matches!(manoeuvre, "hohmann" | "bielliptic") {
        let r_top = o1.ra.max(o2.ra);
        let h_total = total(&pick(depart, |p| hohmann(mu, o1, o2, p)).0);
        let mut sweep = String::from("intermediate_radius_km,bielliptic_dv_m_s,saving_vs_hohmann_m_s,coast_time_h\n");
        for i in 0..=60 {
            let ri = r_top * 10f64.powf(3.0 * i as f64 / 60.0);
            let (b, l, _) = pick(depart, |p| bielliptic(mu, o1, o2, ri, p));
            let t: f64 = l.iter().map(|l| half_period(mu, l.r0, l.r1)).sum();
            let _ = writeln!(sweep, "{:.6},{:.6},{:.6},{:.6}", km(ri), total(&b), h_total - total(&b), t / 3600.0);
        }
        if let Err(e) = std::fs::write(out("bielliptic_sweep.csv"), sweep) {
            fail(&format!("cannot write bielliptic_sweep.csv: {e}"), None);
        }
    }

    let in_plane: Vec<&Burn> = burns.iter().enumerate().filter(|(i, b)| !(plane_burn == Some(*i) && b.v_before == b.v_after && manoeuvre != "phasing" && b.name.starts_with("plane change"))).map(|(_, b)| b).collect();
    let nth = |k: usize| in_plane.get(k).map(|b| finite_json(b.dv())).unwrap_or(Value::Null);
    let (a1, a2) = (o1.sma(), final_orbit.sma());

    let mut values = json!({
        "manoeuvre": manoeuvre,
        "feasible": warnings.is_empty(),
        "warnings": warnings,
        "notes": notes,
        "dv_total_m_s": finite_json(dv_total),
        "dv_total_km_s": finite_json(dv_total / 1000.0),
        "dv1_m_s": nth(0),
        "dv2_m_s": nth(1),
        "dv3_m_s": nth(2),
        "dv_plane_m_s": plane_burn.map(|k| finite_json(burns[k].dv())).unwrap_or(Value::Null),
        "burn_count": burns.len(),
        "transfer_time_s": finite_json(time_s),
        "transfer_time_h": finite_json(time_s / 3600.0),
        "depart_at": if depart_peri { "periapsis" } else { "apoapsis" },
        "propellant_kg": finite_json(m0 - final_mass),
        "final_mass_kg": finite_json(final_mass),
        "mass_ratio": finite_json(m0 / final_mass),
        "exhaust_speed_m_s": finite_json(ve),
        "radius_ratio": finite_json(a1.max(a2) / a1.min(a2)),
        "speed_initial_m_s": finite_json(burns.first().map(|b| b.v_before).unwrap_or(f64::NAN)),
        "period_initial_h": finite_json(o1.period(mu) / 3600.0),
        "period_final_h": finite_json(final_orbit.period(mu) / 3600.0),
        "ratio_bielliptic_never_below": finite_json(ratio_never_below()),
        "ratio_bielliptic_always_above": finite_json(ratio_always_above()),
        "burns": table,
    });
    if let Some(l) = legs.first() {
        values["transfer_sma_km"] = finite_json(km(0.5 * (l.r0 + l.r1)));
        values["transfer_eccentricity"] = finite_json((l.r1 - l.r0).abs() / (l.r1 + l.r0));
    }
    if let Some(m) = values.as_object_mut() {
        // Readings the present block names exist in every mode (null where they have no meaning).
        for k in ["hohmann_dv_m_s", "bielliptic_dv_m_s", "bielliptic_saving_m_s"] {
            m.insert(k.into(), Value::Null);
        }
        m.extend(compare);
    }
    done(values);
}
