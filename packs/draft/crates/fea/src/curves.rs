//! Circle arcs in a study's loops. A study's profile is loops of points, so a fillet or a hole
//! reaches the solver as straight facets. Meshed as drawn, each facet joint is a small corner:
//! refined past the facets, the stress there grows without bound, and above them the peak
//! depends on how finely the curve was drawn (the wall bracket's R25 fillet as 6° facets read
//! 78.8 MPa "converged"; drawn at 0.5° it reads 76.3).
//!
//! So runs of points that lie on one circle are taken as that circle:
//!
//! - **found** ([`find_arcs`]): at least three facets in a row whose joints each turn by more
//!   than [`STRAIGHT_TURN`] and less than [`FACET_TURN`] degrees, the same way, with every point
//!   within [`ON_CIRCLE`] × the radius of one circle, going round it in order. The run's first
//!   and last points (where the arc meets the rest of the outline) are kept exactly as drawn.
//! - **re-drawn** ([`resample`]): the points between are replaced by points on the true circle
//!   spaced at the element size wanted there (the refinement windows included), and at most
//!   [`MAX_STEP_DEG`] apart. The mesh no longer depends on the drawn facets, and the convergence
//!   check's refinement windows re-draw the arc finer with every level.
//! - **curved elements** ([`snap`]): boundary nodes of an edge on an arc, corners and midsides,
//!   are put on the circle, so the quadratic elements follow it (isoparametric T6).
//!
//! A curve that is not a circle (an ellipse, a spline drawn as points) stays as drawn, and the
//! convergence check says when a peak sits on its facets. `curves: "asDrawn"` in the study turns
//! all of this off.

use serde::{Deserialize, Serialize};

use crate::{FeaError, MAX_NODES, Result, Study};

/// How curves drawn as points are meshed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Curves {
    /// Runs of points on one circle are meshed as the true circle (curved elements).
    #[default]
    Arcs,
    /// Every loop is meshed as the straight facets it was drawn with.
    AsDrawn,
}

impl Curves {
    pub fn is_default(&self) -> bool {
        *self == Curves::Arcs
    }
}

/// A joint turning by more than this many degrees is a corner of the part, not a facet joint.
pub const FACET_TURN: f64 = 20.0;
/// A joint turning by less than this many degrees is a point on a straight side.
pub const STRAIGHT_TURN: f64 = 0.01;
/// Points within this fraction of the radius of a circle are on it (drawings round their
/// coordinates; 0.1 % of the radius moves the outline far less than a facet's own sag).
pub const ON_CIRCLE: f64 = 1e-3;
/// The longest step along a re-drawn arc, in degrees.
pub const MAX_STEP_DEG: f64 = 15.0;
/// Points along a re-drawn arc are this fraction of the element size apart: boundary edges
/// shorter than the elements behind them are not split again by the mesher's refinement (which
/// would place its points on the chords, unevenly), and the peak, which is on the curve, gets
/// the finer elements.
pub const ARC_SPACING: f64 = 0.5;
/// The fewest facets a run needs to be taken as an arc.
const MIN_FACETS: usize = 3;
/// A facet this many times longer than both its neighbours splits a run of joints into pieces
/// (a straight side between two arcs). Anything else that is not one circle as a whole (an
/// ellipse, a spline) stays as drawn: fitting it with pieces of circles would put kinks where
/// the pieces meet, and move them each time it is drawn differently.
const LONG_FACET: f64 = 3.0;

/// A circle arc found in a loop.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Arc {
    /// Which loop of the study.
    #[serde(rename = "loop")]
    pub loop_index: usize,
    /// Index of the first drawn point of the arc in its loop (for a full circle, 0).
    pub start: usize,
    /// Drawn points on the arc, ends included (a full circle: every point of the loop).
    pub points: usize,
    pub center: [f64; 2],
    pub radius: f64,
    /// Angle of the first point, radians.
    pub start_angle: f64,
    /// Signed angle swept from the first point to the last (2π for a full circle), radians.
    pub sweep: f64,
    /// A whole loop that is one circle.
    pub full: bool,
    /// The largest distance of a drawn point from the circle.
    pub max_off: f64,
}

impl Arc {
    /// The drawn facets' longest chord.
    pub fn facet(&self) -> f64 {
        let n = if self.full { self.points } else { self.points.saturating_sub(1) }.max(1);
        2.0 * self.radius * (0.5 * self.sweep.abs() / n as f64).sin()
    }
    fn point(&self, phi: f64) -> [f64; 2] {
        let a = self.start_angle + phi;
        [self.center[0] + self.radius * a.cos(), self.center[1] + self.radius * a.sin()]
    }
    /// Where `p` lies along the arc, as a signed angle from its start in the sense of the sweep,
    /// if it falls within the arc (`slack` radians beyond either end allowed).
    fn along(&self, p: [f64; 2], slack: f64) -> Option<f64> {
        let a = (p[1] - self.center[1]).atan2(p[0] - self.center[0]);
        let mut d = (a - self.start_angle) * self.sweep.signum();
        d = d.rem_euclid(std::f64::consts::TAU);
        if self.full {
            return Some(d * self.sweep.signum());
        }
        let span = self.sweep.abs();
        if d <= span + slack {
            Some(d * self.sweep.signum())
        } else if d >= std::f64::consts::TAU - slack {
            Some((d - std::f64::consts::TAU) * self.sweep.signum())
        } else {
            None
        }
    }
    /// Is `p` on the arc, within `tol` of the circle?
    fn holds(&self, p: [f64; 2], tol: f64) -> bool {
        ((p[0] - self.center[0]).hypot(p[1] - self.center[1]) - self.radius).abs() <= tol && self.along(p, 1e-9).is_some()
    }
}

/// The circle arcs of every loop of the study (none with `curves: "asDrawn"`).
pub fn study_arcs(study: &Study) -> Vec<Arc> {
    if study.curves == Curves::AsDrawn {
        return Vec::new();
    }
    study.loops.iter().enumerate().flat_map(|(i, lp)| find_arcs(i, lp)).collect()
}

/// Signed turn at vertex `i`, degrees (positive = left).
fn turn(lp: &[[f64; 2]], i: usize) -> f64 {
    let n = lp.len();
    let (a, v, b) = (lp[(i + n - 1) % n], lp[i], lp[(i + 1) % n]);
    let (u, w) = ([v[0] - a[0], v[1] - a[1]], [b[0] - v[0], b[1] - v[1]]);
    (u[0] * w[1] - u[1] * w[0]).atan2(u[0] * w[0] + u[1] * w[1]).to_degrees()
}

fn joint(t: f64) -> bool {
    t.abs() > STRAIGHT_TURN && t.abs() < FACET_TURN
}

/// The circle through three points (`None` when they are in line).
fn circle3(a: [f64; 2], b: [f64; 2], c: [f64; 2]) -> Option<([f64; 2], f64)> {
    let d = 2.0 * (a[0] * (b[1] - c[1]) + b[0] * (c[1] - a[1]) + c[0] * (a[1] - b[1]));
    let (sa, sb, sc) = (a[0] * a[0] + a[1] * a[1], b[0] * b[0] + b[1] * b[1], c[0] * c[0] + c[1] * c[1]);
    let scale = (a[0] - c[0]).abs() + (a[1] - c[1]).abs() + (b[0] - c[0]).abs() + (b[1] - c[1]).abs();
    if d.abs().partial_cmp(&(1e-12 * scale * scale)) != Some(std::cmp::Ordering::Greater) {
        return None;
    }
    let x = (sa * (b[1] - c[1]) + sb * (c[1] - a[1]) + sc * (a[1] - b[1])) / d;
    let y = (sa * (c[0] - b[0]) + sb * (a[0] - c[0]) + sc * (b[0] - a[0])) / d;
    let r = (a[0] - x).hypot(a[1] - y);
    (r.is_finite() && r > 0.0).then_some(([x, y], r))
}

/// The arc through the points `pts` in order, if they all lie on one circle and go round it in
/// one sense without doubling back, and each inside point turns by the angle a polygon inscribed
/// in that circle turns there (half the arc on either side of it). `turns` are the drawn turns
/// at `pts`, degrees. The last test keeps a long straight side out: its far end may lie near some
/// large circle through a few arc points, but the joint at its end turns by far less than half
/// that side's arc.
fn fit(pts: &[[f64; 2]], turns: &[f64], full: bool) -> Option<([f64; 2], f64, f64, f64, f64)> {
    let n = pts.len();
    if n < MIN_FACETS + 1 {
        return None;
    }
    let (c, r) = if full { circle3(pts[0], pts[n / 3], pts[2 * n / 3])? } else { circle3(pts[0], pts[n / 2], pts[n - 1])? };
    let mut off: f64 = 0.0;
    for p in pts {
        off = off.max(((p[0] - c[0]).hypot(p[1] - c[1]) - r).abs());
    }
    if off > ON_CIRCLE * r {
        return None;
    }
    let ang = |p: [f64; 2]| (p[1] - c[1]).atan2(p[0] - c[0]);
    let a0 = ang(pts[0]);
    let mut sweep = 0.0;
    let mut sign = 0.0f64;
    let steps = if full { n } else { n - 1 };
    let mut central = Vec::with_capacity(steps);
    for k in 0..steps {
        let d = (ang(pts[(k + 1) % n]) - ang(pts[k]) + std::f64::consts::PI).rem_euclid(std::f64::consts::TAU) - std::f64::consts::PI;
        if d == 0.0 || d.abs() > FACET_TURN.to_radians() * 1.5 || (sign != 0.0 && d.signum() != sign) {
            return None;
        }
        sign = d.signum();
        sweep += d;
        central.push(d.to_degrees());
    }
    let inside: Vec<usize> = if full { (0..n).collect() } else { (1..n - 1).collect() };
    for i in inside {
        let (before, after) = (central[(i + steps - 1) % steps], central[i % steps]);
        let want = 0.5 * (before + after);
        if (turns[i] - want).abs() > 0.1 * want.abs() + 0.005 {
            return None;
        }
    }
    if full {
        if (sweep.abs() - std::f64::consts::TAU).abs() > 1e-6 {
            return None;
        }
    } else if sweep.abs() >= std::f64::consts::TAU - 1e-9 {
        return None;
    }
    Some((c, r, a0, sweep, off))
}

/// The circle arcs drawn in one loop.
pub fn find_arcs(loop_index: usize, lp: &[[f64; 2]]) -> Vec<Arc> {
    let n = lp.len();
    if n < MIN_FACETS + 1 || lp.iter().any(|p| !(p[0].is_finite() && p[1].is_finite())) {
        return Vec::new();
    }
    let turns: Vec<f64> = (0..n).map(|i| turn(lp, i)).collect();
    let mk = |start: usize, points: usize, f: ([f64; 2], f64, f64, f64, f64), full: bool| Arc {
        loop_index,
        start,
        points,
        center: f.0,
        radius: f.1,
        start_angle: f.2,
        sweep: f.3,
        full,
        max_off: f.4,
    };
    // A loop that is all joints turning one way may be a whole circle.
    let first_corner = (0..n).find(|i| !joint(turns[*i]));
    if first_corner.is_none()
        && turns.iter().all(|t| t.signum() == turns[0].signum())
        && let Some(f) = fit(lp, &turns, true)
    {
        return vec![mk(0, n, f, true)];
    }
    // Otherwise walk the loop from a corner (or from 0), taking maximal arcs.
    let s0 = first_corner.unwrap_or(0);
    let at = |k: usize| lp[(s0 + k) % n];
    let tn = |k: usize| turns[(s0 + k) % n];
    let mut out = Vec::new();
    let last = if first_corner.is_some() { n } else { n - 1 };
    let mut k = 0usize;
    while k + MIN_FACETS <= last {
        // The run of joints turning one way after k.
        let mut e = k + 1;
        while e < last && joint(tn(e)) && (e == k + 1 || tn(e).signum() == tn(k + 1).signum()) {
            e += 1;
        }
        // Vertices k..=e: interior ones are the joints. A facet much longer than the facets on
        // both sides of it is a straight piece between two arcs (a slot drawn by tessellating
        // its arcs and lines): the run is split there, and each piece must be one circle.
        let len = |j: usize| {
            let (p, q) = (at(j), at(j + 1));
            (q[0] - p[0]).hypot(q[1] - p[1])
        };
        // Facet j runs from vertex j to j + 1; its neighbours are the run's facets either side
        // (a run's first facet may be a straight side ending in the arc's first joint).
        let mut cuts = vec![k];
        for j in k..e {
            let before = (j > k).then(|| len(j - 1));
            let after = (j + 1 < e).then(|| len(j + 1));
            let Some(nb) = before.into_iter().chain(after).reduce(f64::max) else { continue };
            if len(j) > LONG_FACET * nb {
                cuts.push(j);
                cuts.push(j + 1);
            }
        }
        cuts.push(e);
        cuts.dedup();
        for w in cuts.windows(2) {
            let (a, b) = (w[0], w[1]);
            if b < a + MIN_FACETS {
                continue;
            }
            let pts: Vec<[f64; 2]> = (a..=b).map(at).collect();
            let tps: Vec<f64> = (a..=b).map(tn).collect();
            if let Some(f) = fit(&pts, &tps, false) {
                out.push(mk((s0 + a) % n, pts.len(), f, false));
            }
        }
        k = e;
    }
    out
}

/// The loop with each of its arcs re-drawn on the true circle, at about `size(p)` apart (the
/// element size wanted at p) and never more than [`MAX_STEP_DEG`]. The arcs' end points stay.
pub(crate) fn resample(lp: &[[f64; 2]], arcs: &[&Arc], size: &dyn Fn([f64; 2]) -> f64) -> Result<Vec<[f64; 2]>> {
    if arcs.is_empty() {
        return Ok(lp.to_vec());
    }
    let n = lp.len();
    let mut out = Vec::new();
    // Each drawn point is covered by at most one arc's inside; mark the arcs' starts.
    let mut starts: Vec<Option<&Arc>> = vec![None; n];
    let mut inside = vec![false; n];
    for a in arcs {
        if a.full {
            return Ok(arc_points(a, size, true));
        }
        starts[a.start] = Some(a);
        for k in 1..a.points.saturating_sub(1) {
            inside[(a.start + k) % n] = true;
        }
    }
    for i in 0..n {
        if inside[i] {
            continue;
        }
        out.push(lp[i]);
        if let Some(a) = starts[i] {
            let pts = arc_points(a, size, false);
            // arc_points gives start .. end inclusive; the ends are the drawn points.
            out.extend_from_slice(&pts[1..pts.len() - 1]);
        }
        if out.len() > MAX_NODES {
            return Err(FeaError::Input(format!("re-drawing the profile's arcs needs more than {MAX_NODES} points; use a larger mesh size")));
        }
    }
    Ok(out)
}

/// Points along the arc, spaced by the element size wanted along it: start and end included
/// (a full circle: start only).
fn arc_points(a: &Arc, size: &dyn Fn([f64; 2]) -> f64, full: bool) -> Vec<[f64; 2]> {
    let span = a.sweep.abs();
    let max_step = MAX_STEP_DEG.to_radians();
    // Elements wanted per radian along the arc, sampled finely, then points placed at equal
    // shares of their running total.
    let m = 720usize;
    let dens = |phi: f64| -> f64 {
        let s = ARC_SPACING * size(a.point(phi * a.sweep.signum()));
        let step = if s.is_finite() && s > 0.0 { (s / a.radius).min(max_step) } else { max_step };
        1.0 / step.max(1e-9)
    };
    let mut cum = vec![0.0f64; m + 1];
    for j in 0..m {
        let (p0, p1) = (span * j as f64 / m as f64, span * (j + 1) as f64 / m as f64);
        cum[j + 1] = cum[j] + (p1 - p0) * dens(p0).max(dens(p1)).max(dens(0.5 * (p0 + p1)));
    }
    let total = cum[m];
    let mut count = (total.ceil() as usize).clamp(if full { 8 } else { 1 }, MAX_NODES);
    // A whole circle gets a multiple of four points, so it keeps the drawing's symmetry about the
    // axes through its first point (a pin's cosine bearing ends at nodes on both sides).
    if full {
        count = count.div_ceil(4) * 4;
    }
    let mut out = Vec::with_capacity(count + 1);
    let mut j = 0usize;
    for q in 0..=count {
        if full && q == count {
            break;
        }
        let target = total * q as f64 / count as f64;
        while j < m && cum[j + 1] < target {
            j += 1;
        }
        let phi = if j >= m {
            span
        } else {
            let (c0, c1) = (cum[j], cum[j + 1]);
            let f = if c1 > c0 { (target - c0) / (c1 - c0) } else { 0.0 };
            span * (j as f64 + f.clamp(0.0, 1.0)) / m as f64
        };
        out.push(a.point(phi * a.sweep.signum()));
    }
    out
}

/// Puts the boundary of a mesh on its arcs: each boundary edge whose two ends lie on one arc
/// gets its ends projected onto the circle and its midside node placed on the circle halfway
/// between them; every other midside node is put back halfway along its straight edge. An
/// edge whose element would turn inside out stays straight. Returns how many edges were curved.
pub(crate) fn snap(mesh: &mut crate::Mesh, arcs: &[&Arc]) -> usize {
    if arcs.is_empty() {
        return 0;
    }
    use std::collections::HashMap;
    // Points the mesher put on an arc's chords sit inside it by up to the chord's sag.
    let tol = |a: &Arc| {
        let chord = 2.0 * a.radius * (0.5 * MAX_STEP_DEG.to_radians()).sin();
        1.01 * chord * chord / (8.0 * a.radius) + 1e-9 * a.radius
    };
    let mut curved: HashMap<usize, [f64; 2]> = HashMap::new(); // midside node -> its place on the arc
    let mut moved: HashMap<usize, [f64; 2]> = HashMap::new();
    for e in &mesh.boundary {
        let (pa, pb) = (mesh.nodes[e[0]], mesh.nodes[e[2]]);
        for a in arcs {
            let t = tol(a);
            if !(a.holds(pa, t) && a.holds(pb, t)) {
                continue;
            }
            let (Some(fa), Some(fb)) = (a.along(pa, 1e-9), a.along(pb, 1e-9)) else { continue };
            let mut d = fb - fa;
            if a.full {
                d = (d + std::f64::consts::PI).rem_euclid(std::f64::consts::TAU) - std::f64::consts::PI;
            }
            // An edge spans a short piece of the arc, never most of it.
            if d.abs() > 0.5 * MAX_STEP_DEG.to_radians() * 4.0 {
                continue;
            }
            moved.insert(e[0], a.point(fa));
            moved.insert(e[2], a.point(fa + d));
            curved.insert(e[1], a.point(fa + 0.5 * d));
            break;
        }
    }
    let before = mesh.nodes.clone();
    for (k, p) in &moved {
        mesh.nodes[*k] = *p;
    }
    let mid = |n: &[[f64; 2]], a: usize, b: usize| [(n[a][0] + n[b][0]) * 0.5, (n[a][1] + n[b][1]) * 0.5];
    for e in mesh.elements.clone() {
        for k in 0..3 {
            let m = e[3 + k];
            mesh.nodes[m] = curved.get(&m).copied().unwrap_or_else(|| mid(&mesh.nodes, e[k], e[(k + 1) % 3]));
        }
    }
    // Keep every element the right way out: an element that turned inside out goes back to the
    // straight-sided one.
    let mut bad = false;
    for e in &mesh.elements {
        if !e.iter().any(|k| moved.contains_key(k) || curved.contains_key(k)) {
            continue;
        }
        let xy: [[f64; 2]; 6] = std::array::from_fn(|k| mesh.nodes[e[k]]);
        let ok = crate::element::NODE_XI
            .iter()
            .copied()
            .chain(crate::element::GAUSS6.iter().map(|g| (g.0, g.1)))
            .all(|(xi, eta)| crate::element::bmat(&xy, xi, eta, false).is_some_and(|b| b.det > 0.0));
        if !ok {
            bad = true;
            break;
        }
    }
    if bad {
        mesh.nodes = before;
        mesh.warnings.push("an element would turn inside out on a curved edge; the arcs were meshed with straight-sided elements".into());
        return 0;
    }
    curved.len()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Analysis, Material};

    fn ring(c: [f64; 2], r: f64, n: usize) -> Vec<[f64; 2]> {
        (0..n).map(|k| {
            let t = std::f64::consts::TAU * k as f64 / n as f64;
            [c[0] + r * t.cos(), c[1] + r * t.sin()]
        }).collect()
    }

    /// A fillet drawn as facets between two straight sides is found as exactly its drawn points,
    /// with its radius and centre; the straight sides and the corners are not taken into it.
    #[test]
    fn a_faceted_fillet_is_found_and_nothing_else() {
        for step in [6.0f64, 2.0, 0.5] {
            let n = (90.0 / step).round() as usize;
            let arc: Vec<[f64; 2]> = (0..=n)
                .map(|k| {
                    let a = (180.0 - 90.0 * k as f64 / n as f64).to_radians();
                    [((95.0 + 25.0 * a.cos()) * 1e4f64).round() / 1e4, ((115.0 + 25.0 * a.sin()) * 1e4f64).round() / 1e4]
                })
                .collect();
            let mut lp = vec![[0.0, 0.0], [70.0, 0.0]];
            lp.extend(arc);
            lp.extend([[200.0, 140.0], [200.0, 200.0], [0.0, 200.0]]);
            let arcs = find_arcs(0, &lp);
            assert_eq!(arcs.len(), 1, "{step}: {arcs:?}");
            let a = &arcs[0];
            assert_eq!((a.start, a.points), (2, n + 1), "{step}");
            assert!((a.radius - 25.0).abs() < 1e-3 && (a.center[0] - 95.0).abs() < 1e-3 && (a.center[1] - 115.0).abs() < 1e-3, "{a:?}");
            assert!((a.sweep + std::f64::consts::FRAC_PI_2).abs() < 1e-4, "{a:?}");
        }
        // A polygon whose joints turn less than an inscribed one would is not an arc: a long side
        // ending in a gentle joint.
        let lp = vec![[0.0, 0.0], [10.0, 0.0], [20.0, 0.5], [21.0, 0.7], [22.0, 1.0], [22.0, 10.0]];
        assert!(find_arcs(0, &lp).is_empty(), "{:?}", find_arcs(0, &lp));
    }

    /// A hole drawn as any polygon is meshed as the same true circle: every boundary node of the
    /// hole, corners and midsides, lies on it.
    #[test]
    fn a_polygon_hole_is_meshed_on_the_true_circle() {
        for n in [24usize, 64, 720] {
            let outer = vec![[0.0, 0.0], [120.0, 0.0], [120.0, 160.0], [0.0, 160.0]];
            let mut s = Study::new("lug", vec![outer, ring([60.0, 100.0], 20.0, n)], Analysis::PlaneStress, Material::steel_mpa());
            s.mesh_size = Some(4.0);
            let m = crate::mesh_profile(&s).unwrap();
            assert_eq!(m.arcs.len(), 1, "{n}: {:?}", m.arcs);
            assert!(m.arcs[0].full);
            let mut on = 0;
            for e in &m.boundary {
                let r = |k: usize| (m.nodes[e[k]][0] - 60.0).hypot(m.nodes[e[k]][1] - 100.0);
                if (r(0) - 20.0).abs() < 1.0 {
                    for k in 0..3 {
                        assert!((r(k) - 20.0).abs() < 1e-9, "{n}: node {k} of {e:?} at r {}", r(k));
                    }
                    on += 1;
                }
            }
            assert!(on >= 50, "{n}: {on} edges on the hole");
            assert!(m.warnings.is_empty(), "{:?}", m.warnings);
        }
    }
}
