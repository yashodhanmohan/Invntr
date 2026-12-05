//! Is the mesh fine enough? Each peak is solved again with the mesh around it refined three
//! times (h/2, h/4, h/8, in a window of local refinement), and its stress followed; the verdict
//! reads the last two changes (a first refinement can dip before a singular peak starts to grow):
//!
//! - **converged**: the last refinement changed it by less than [`TOLERANCE`];
//! - **not converged**: it still changes, by less each time: the extrapolated value
//!   (Richardson, from the last three levels) says where it is heading;
//! - **singular**: it keeps growing as the elements shrink, as stress does at a sharp re-entrant
//!   corner or at the end of a rigid support (σ ∝ h^−m, m = 1 − λ > 0). The trend is read as the
//!   least-squares slope of ln σ against −ln h over every level, with h the element size measured
//!   at the point (not the size asked for): the stress at a corner node depends on how the
//!   elements happen to sit there, so one change alone can mislead. No mesh gives such a peak a
//!   value; the model has to change (the real fillet, the real attachment).
//!
//! Two points are checked: the overall peak and the peak away from supports
//! ([`crate::Summary::max_von_mises_free`]). The one an engineer judges the part by
//! (`governing`) is the overall peak unless it is singular (a symmetry plane is a support whose
//! peak converges), else the peak away from supports. The safety factor is taken from the
//! governing peak's finest value; a singular governing peak gives none.
//!
//! - **limited by the drawing**: the peak sits on a curve drawn as straight facets that is not a
//!   circle arc (circle arcs are meshed as true arcs, [`crate::curves`]). The mesh can't be
//!   refined past the facets (each joint would be a small corner whose stress grows without
//!   bound), and above them the value depends on how finely the curve was drawn: a finer drawing
//!   of the same part can move it, so it is not called converged however little it changed.
//!
//! Only linear 2D studies are checked; others say why not ([`Convergence::not_checked`]).

use serde::{Deserialize, Serialize};

use crate::solve::{Results, solve_mesh};
use crate::{Refine, Study};

/// A relative change at or below this is rounding noise and is reported as no change.
pub const ROUNDING: f64 = 1e-9;
/// The largest relative change of the last refinement that counts as converged.
pub const TOLERANCE: f64 = 0.02;

/// A growth exponent (slope of ln σ against −ln h) at or above this is a singularity. A
/// 90° clamped corner gives about 0.2 to 0.3, a 270° re-entrant corner about 0.46; a peak that
/// converges tends to 0.
const SINGULAR_SLOPE: f64 = 0.1;

/// Richardson extrapolation is offered while the last change is smaller than the one before by
/// at least this factor.
const SHRINKING: f64 = 0.6;

/// Refinement levels after the solved mesh: element sizes h/2, h/4 and h/8 around the point.
const LEVELS: [f64; 3] = [0.5, 0.25, 0.125];

/// Half-width of the refined window, in base element sizes.
const WINDOW: f64 = 4.0;

/// Radius around a point, in base element sizes, in which its peak is read on every mesh.
const READ_RADIUS: f64 = 1.0;

/// More nodes than this in the solved mesh: the check is skipped (each level re-solves it).
pub const MAX_NODES: usize = 400_000;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Status {
    Converged,
    NotConverged,
    Singular,
    #[default]
    NotChecked,
    /// The peak sits on a curve drawn as facets that is not a circle arc: no mesh makes its
    /// value independent of the drawing.
    LimitedByDrawing,
}

impl Status {
    pub fn label(self) -> &'static str {
        match self {
            Status::Converged => "converged",
            Status::NotConverged => "not converged",
            Status::Singular => "singular",
            Status::NotChecked => "not checked",
            Status::LimitedByDrawing => "limited by the drawing",
        }
    }
}

/// One peak followed through the refinements.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Hotspot {
    /// "overall peak" or "peak away from supports".
    pub label: String,
    pub at: [f64; 2],
    /// Element size measured at the point on each mesh (mean edge of the elements around its
    /// nearest node), the solved one first.
    pub sizes: Vec<f64>,
    /// Peak von Mises near the point on each mesh.
    pub values: Vec<f64>,
    /// |last − one before| / |last|.
    pub change: f64,
    /// Last change / change before (`None` when the change before was zero).
    pub ratio: Option<f64>,
    /// Growth exponent: least-squares slope of ln(value) against −ln(size) over every level.
    pub slope: f64,
    /// Richardson extrapolation from the last three levels, when the changes shrink.
    pub extrapolated: Option<f64>,
    /// Refinement stopped at the facets of a curve drawn as straight pieces (their length / 2).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub facet_floor: Option<f64>,
    /// The third coordinate of a 3D study's point (`at` holds x and y).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub z: Option<f64>,
    pub status: Status,
}

impl Hotspot {
    /// The value on the finest mesh.
    pub fn finest(&self) -> f64 {
        self.values.last().copied().unwrap_or(0.0)
    }
    /// The point, as "(x, y)" or "(x, y, z)".
    pub fn place(&self) -> String {
        match self.z {
            Some(z) => format!("({:.4}, {:.4}, {:.4})", self.at[0], self.at[1], z),
            None => format!("({:.4}, {:.4})", self.at[0], self.at[1]),
        }
    }
}

/// The verdict on the mesh.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Convergence {
    /// The governing peak's status ([`Status::NotChecked`] when the check did not run).
    pub status: Status,
    /// One sentence: what the status means for this study.
    pub reason: String,
    pub points: Vec<Hotspot>,
    /// Index into `points` of the peak the part is judged by.
    pub governing: Option<usize>,
}

impl Default for Convergence {
    fn default() -> Self {
        Convergence::not_checked("the mesh convergence check did not run")
    }
}

impl Convergence {
    pub fn not_checked(reason: impl Into<String>) -> Convergence {
        Convergence { status: Status::NotChecked, reason: reason.into(), points: Vec::new(), governing: None }
    }
    /// The peak the part is judged by.
    pub fn governing_point(&self) -> Option<&Hotspot> {
        self.governing.and_then(|i| self.points.get(i))
    }
    /// A few words for a results header: "Mesh converged (0.4%)", "Mesh SINGULAR at (20, 20)"…
    pub fn short(&self) -> String {
        let g = self.governing_point();
        match (self.status, g) {
            (Status::Converged, Some(g)) => format!("Mesh converged ({:.1}%)", g.change * 100.0),
            (Status::NotConverged, Some(g)) => format!("Mesh NOT converged ({:.1}%): refine", g.change * 100.0),
            (Status::Singular, Some(g)) => format!("Mesh: SINGULAR peak at {}", g.place()),
            (Status::LimitedByDrawing, Some(g)) => format!("Mesh LIMITED BY THE DRAWING at {}: draw the curve finer or as arcs", g.place()),
            _ => "Mesh not checked".into(),
        }
    }
}

/// Check a linear 2D solve's mesh: fill in `results.summary.convergence`, and take the safety
/// factor from the governing peak's finest value. A failed re-solve leaves the check
/// "not checked" with the reason; the results are never made worse by the check.
pub fn check(study: &Study, results: &mut Results) {
    let c = run(study, results);
    let sm = &mut results.summary;
    if let Some(g) = c.governing_point()
        && c.status != Status::NotChecked
    {
        // A singular peak has no value to divide yield by: no safety factor rather than one
        // that only says how fine the mesh was.
        let v = g.finest();
        sm.safety_factor = study.material.yield_strength.filter(|_| v > 0.0 && c.status != Status::Singular).map(|y| y / v);
    }
    match c.status {
        Status::Singular | Status::NotConverged | Status::LimitedByDrawing => sm.warnings.push(format!("mesh: {}", c.reason)),
        _ => {}
    }
    // A peak that doesn't govern but sits on a faceted curve is still worth a word: its value is
    // the drawing's, not the part's.
    for (i, p) in c.points.iter().enumerate() {
        if Some(i) != c.governing && p.status == Status::LimitedByDrawing {
            sm.warnings.push(format!("mesh: the {} {}", p.label, limited_reason(p)));
        }
    }
    sm.convergence = c;
}

fn run(study: &Study, base: &Results) -> Convergence {
    if study.is_nonlinear() {
        return Convergence::not_checked("elastic-plastic and contact studies are not checked yet; refine the mesh and compare by hand");
    }
    if base.summary.nodes > MAX_NODES {
        return Convergence::not_checked(format!("the mesh has more than {MAX_NODES} nodes; refine it locally and compare by hand"));
    }
    let sm = &base.summary;
    let mut targets = vec![("overall peak", sm.max_von_mises_at)];
    let h = study.effective_mesh_size();
    if dist(sm.max_von_mises_free_at, sm.max_von_mises_at) > READ_RADIUS * h {
        targets.push(("peak away from supports", sm.max_von_mises_free_at));
    }
    let mut points = Vec::new();
    for (label, at) in targets {
        match follow(study, base, at) {
            Ok((sizes, values, floor)) => {
                let mut p = classify(label, at, sizes, values);
                // On a faceted curve (not a circle arc) the value is the drawing's: whether or not
                // the refinement reached the facets, a finer drawing can move it.
                if let Some(f) = floor {
                    p.facet_floor = Some(f);
                    p.status = Status::LimitedByDrawing;
                    p.extrapolated = None;
                }
                points.push(p);
            }
            Err(e) => return Convergence::not_checked(format!("a refined solve near ({:.4}, {:.4}) failed: {e}", at[0], at[1])),
        }
    }
    verdict(points)
}

/// The study's verdict from its followed peaks (the overall one first): which governs, and why.
fn verdict(points: Vec<Hotspot>) -> Convergence {
    let overall_singular = points.first().is_some_and(|p| p.status == Status::Singular);
    let governing = if overall_singular && points.len() > 1 { 1 } else { 0 };
    let Some(g) = points.get(governing) else { return Convergence::not_checked("no peak to check") };
    let at = g.place();
    if g.status == Status::NotChecked {
        return Convergence::not_checked(format!(
            "the curve at {at} is drawn as facets no longer than its elements, so the mesh there can't be refined further; study it with a finer curve (a smaller meshSize when making the study)"
        ));
    }
    if g.status == Status::LimitedByDrawing {
        let reason = format!("{}{}", if g.label.is_empty() { String::from("peak ") } else { format!("{} ", g.label) }, limited_reason(g));
        return Convergence { status: g.status, reason: format!("the {reason}"), points, governing: Some(governing) };
    }
    let facets = g.facet_floor.map(|f| format!(" (refined down to the curve's facets, {f:.4} long)")).unwrap_or_default();
    // Past a curve's facets more elements can't help: finer facets can.
    let fix = if g.facet_floor.is_some() {
        "make the study again with a smaller meshSize, which draws its curves with finer facets"
    } else {
        "refine the mesh there"
    };
    let pct = g.change * 100.0;
    let reason = match g.status {
        Status::Converged if overall_singular => format!(
            "the peak away from supports at {at} changed {pct:.2}% on the last refinement; the overall peak at a support is singular (a rigid restraint), so it is not judged"
        ),
        Status::Converged => format!("the peak at {at} changed {pct:.2}% on the last refinement (under {:.0}%){facets}", TOLERANCE * 100.0),
        Status::NotConverged => match g.extrapolated {
            Some(x) => {
                format!("the peak at {at} still changed {pct:.1}% on the last refinement{facets}; it is heading for about {x:.4}: {fix}")
            }
            None => format!("the peak at {at} still changed {pct:.1}% on the last refinement{facets}: {fix}"),
        },
        Status::Singular => format!(
            "the peak at {at} grows each time the mesh is refined (a sharp corner or a rigid edge): it has no converged value; model the real fillet or attachment there"
        ),
        Status::NotChecked | Status::LimitedByDrawing => String::new(),
    };
    Convergence { status: g.status, reason, points, governing: Some(governing) }
}

/// Why a peak on a faceted curve has no value of its own, and what to do (after its label).
fn limited_reason(p: &Hotspot) -> String {
    let facet = p.facet_floor.map(|f| 2.0 * f).unwrap_or(0.0);
    format!(
        "at {} sits on a curve drawn as straight facets about {facet:.4} long that is not a circle arc: it reads {:.4} on the finest mesh (last change {:.2}%), but a finer drawing of the same curve can move it, so this is the drawing's value, not a converged one. Draw that curve with facets well under an element (a smaller meshSize when making the study), or as circle arcs, which are meshed as true arcs, and solve again",
        p.place(),
        p.finest(),
        p.change * 100.0
    )
}

/// The peak near `at` on the solved mesh and on each refined one.
fn follow(study: &Study, base: &Results, at: [f64; 2]) -> crate::Result<(Vec<f64>, Vec<f64>, Option<f64>)> {
    // Halve what the mesh has at the point: near a curved or finely drawn edge the mesher already
    // grades below the study's size.
    let h0 = local_size(study, at).min(size_at(&base.mesh, at)).max(f64::MIN_POSITIVE);
    let read = READ_RADIUS * study.effective_mesh_size();
    let floor = drawn_facet_floor(study, at, read);
    let mut sizes = vec![size_at(&base.mesh, at)];
    let mut values = vec![peak_near(base, at, read)];
    let mut last = h0;
    let mut floored = None;
    for f in LEVELS {
        let h = (h0 * f).max(floor);
        if h > h0 * f {
            floored = Some(floor);
        }
        if h >= last * 0.95 {
            break;
        }
        last = h;
        let mut st = study.clone();
        let w = WINDOW * h0;
        st.refine.push(Refine { window: [[at[0] - w, at[1] - w], [at[0] + w, at[1] + w]], size: h });
        let mesh = crate::mesh::mesh_profile(&st)?;
        let r = solve_mesh(&st, mesh)?;
        sizes.push(size_at(&r.mesh, at));
        values.push(peak_near(&r, at, read));
    }
    // A peak on a faceted curve is reported as such even when the levels stayed above its facets.
    Ok((sizes, values, floored.or((floor > 0.0).then_some(floor))))
}

/// [`facet_floor`] for the curves that are meshed as drawn: 0 at a point on a circle arc, which
/// the mesher re-draws as the true arc at every level ([`crate::curves`]).
fn drawn_facet_floor(study: &Study, at: [f64; 2], radius: f64) -> f64 {
    let arcs = crate::curves::study_arcs(study);
    if !arcs.is_empty() {
        // The drawn vertex nearest the point, as facet_floor finds it.
        let mut best: Option<(f64, usize, usize)> = None;
        for (li, lp) in study.loops.iter().enumerate() {
            for (i, v) in lp.iter().enumerate() {
                let d = dist(*v, at);
                if d <= radius && best.is_none_or(|(bd, _, _)| d < bd) {
                    best = Some((d, li, i));
                }
            }
        }
        if let Some((_, li, i)) = best {
            let n = study.loops[li].len();
            let on_arc = arcs.iter().any(|a| a.loop_index == li && (a.full || (i + n - a.start) % n < a.points));
            if on_arc {
                return 0.0;
            }
        }
    }
    facet_floor(study, at, radius)
}

/// How fine the mesh may get at `at`: half the shorter segment at the nearest boundary vertex
/// when it, or a neighbour a facet away, turns by less than [`FACET_TURN`] (a point on a curve
/// drawn as facets; the neighbour catches a curve's end, where it meets a symmetry edge), else 0. Finer
/// than its facets, the mesh sees each facet joint as a corner whose stress grows without
/// bound, though the part's curve has none.
fn facet_floor(study: &Study, at: [f64; 2], radius: f64) -> f64 {
    let mut best: Option<(f64, f64)> = None;
    for lp in &study.loops {
        let n = lp.len();
        for (i, v) in lp.iter().enumerate() {
            let d = dist(*v, at);
            if d > radius || best.is_some_and(|(bd, _)| bd <= d) {
                continue;
            }
            let (a, b) = (lp[(i + n - 1) % n], lp[(i + 1) % n]);
            // A neighbour on a curve counts only across a facet-long segment: a curve's end at a
            // symmetry edge, not a real corner a long straight side away from a tangent joint.
            let (prev, next) = ((i + n - 1) % n, (i + 1) % n);
            let short = |j: usize, other: [f64; 2]| dist(lp[j], *v) <= 2.0 * dist(lp[j], other);
            let faceted = joint(turn(lp, i))
                || (joint(turn(lp, prev)) && short(prev, lp[(prev + n - 1) % n]))
                || (joint(turn(lp, next)) && short(next, lp[(next + 1) % n]));
            let floor = if faceted { 0.5 * dist(a, *v).min(dist(*v, b)) } else { 0.0 };
            best = Some((d, floor));
        }
    }
    best.map_or(0.0, |(_, f)| f)
}

/// How many degrees the loop turns at vertex `i`.
fn turn(lp: &[[f64; 2]], i: usize) -> f64 {
    let n = lp.len();
    let (a, v, b) = (lp[(i + n - 1) % n], lp[i], lp[(i + 1) % n]);
    let (u, w) = ([v[0] - a[0], v[1] - a[1]], [b[0] - v[0], b[1] - v[1]]);
    (u[0] * w[1] - u[1] * w[0]).atan2(u[0] * w[0] + u[1] * w[1]).abs().to_degrees()
}

/// A boundary vertex turning by less than this many degrees is a joint between facets of a
/// curve, not a corner of the part.
const FACET_TURN: f64 = 20.0;

/// Below this many degrees a vertex is a point on a straight side (a drawing's extra in-line
/// point), not a facet joint: it neither has a corner nor marks a curve.
const STRAIGHT_TURN: f64 = 0.01;

/// A joint between facets of a curve: it turns, but by less than [`FACET_TURN`].
fn joint(turn: f64) -> bool {
    turn > STRAIGHT_TURN && turn < FACET_TURN
}

/// The element size the solved mesh has at `p`: the finest refinement window over it, else the
/// study's size.
fn local_size(study: &Study, p: [f64; 2]) -> f64 {
    study
        .refine
        .iter()
        .filter(|r| (0..2).all(|k| p[k] >= r.window[0][k].min(r.window[1][k]) && p[k] <= r.window[0][k].max(r.window[1][k])))
        .map(|r| r.size)
        .fold(study.effective_mesh_size(), f64::min)
}

fn dist(a: [f64; 2], b: [f64; 2]) -> f64 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

/// Mean edge length of the elements around the element corner nearest `at`.
fn size_at(mesh: &crate::Mesh, at: [f64; 2]) -> f64 {
    let Some(n) =
        mesh.elements.iter().flat_map(|e| e[..3].iter().copied()).min_by(|a, b| dist(mesh.nodes[*a], at).total_cmp(&dist(mesh.nodes[*b], at)))
    else {
        return 0.0;
    };
    let (mut sum, mut count) = (0.0, 0u32);
    for e in mesh.elements.iter().filter(|e| e[..3].contains(&n)) {
        for k in 0..3 {
            sum += dist(mesh.nodes[e[k]], mesh.nodes[e[(k + 1) % 3]]);
            count += 1;
        }
    }
    if count > 0 { sum / f64::from(count) } else { 0.0 }
}

/// Least-squares slope of ln(value) against −ln(size): how fast the value grows as the
/// elements shrink. 0 without at least two usable levels.
fn growth_slope(sizes: &[f64], values: &[f64]) -> f64 {
    let pts: Vec<(f64, f64)> = sizes.iter().zip(values).filter(|(h, v)| **h > 0.0 && **v > 0.0).map(|(h, v)| (-h.ln(), v.ln())).collect();
    let n = pts.len() as f64;
    if pts.len() < 2 {
        return 0.0;
    }
    let (mx, my) = (pts.iter().map(|p| p.0).sum::<f64>() / n, pts.iter().map(|p| p.1).sum::<f64>() / n);
    let (sxy, sxx) = pts.iter().fold((0.0, 0.0), |(a, b), p| (a + (p.0 - mx) * (p.1 - my), b + (p.0 - mx).powi(2)));
    if sxx > 0.0 { sxy / sxx } else { 0.0 }
}

fn peak_near(r: &Results, at: [f64; 2], radius: f64) -> f64 {
    r.mesh.nodes.iter().zip(&r.von_mises).filter(|(p, _)| dist(**p, at) <= radius).map(|(_, v)| *v).fold(0.0, f64::max)
}

fn classify(label: &str, at: [f64; 2], sizes: Vec<f64>, values: Vec<f64>) -> Hotspot {
    // Fewer levels when refinement stopped at a curve's facets: one change, or none to judge.
    let (s0, s1, s2) = match values[..] {
        [.., a, b, c] => (a, b, c),
        [b, c] => (b, b, c),
        _ => {
            return Hotspot {
                label: label.to_string(),
                at,
                sizes,
                values,
                change: 0.0,
                ratio: None,
                slope: 0.0,
                extrapolated: None,
                facet_floor: None,
                z: None,
                status: Status::NotChecked,
            };
        }
    };
    // A change below a billionth of the value is rounding, not refinement: two machines solve the
    // same mesh to about thirteen digits and differ after that. Such a change is reported as no
    // change, and no ratio is made from it (noise over noise is any number at all).
    let quiet = |d: f64| if d.abs() <= ROUNDING * s2.abs() { 0.0 } else { d };
    let (d1, d2) = (quiet(s1 - s0), quiet(s2 - s1));
    let change = if s2.abs() > 0.0 { d2.abs() / s2.abs() } else { 0.0 };
    let ratio = (d1 != 0.0).then(|| d2 / d1);
    // A growth exponent this small is the same rounding (see above): no growth.
    let slope = Some(growth_slope(&sizes, &values)).filter(|g| g.abs() > ROUNDING).unwrap_or(0.0);
    let first = values.first().copied().unwrap_or(0.0);
    // A singular peak is still growing at the last refinement; one that fell back is settling.
    // One refinement (stopped at a curve's facets) can't tell growth from settling: singular needs two.
    let status = if values.len() >= 3 && slope >= SINGULAR_SLOPE && s2 > first && d2 > 0.0 && change > TOLERANCE / 2.0 {
        Status::Singular
    } else if change <= TOLERANCE {
        Status::Converged
    } else {
        Status::NotConverged
    };
    let extrapolated = ratio.filter(|q| *q > 0.0 && *q < SHRINKING && status == Status::NotConverged).map(|q| s2 + d2 * q / (1.0 - q));
    Hotspot { label: label.to_string(), at, sizes, values, change, ratio, slope, extrapolated, facet_floor: None, z: None, status }
}

// ---------------------------------------------------------------------------------------------
// 3D: imported parts (quadratic tetrahedra)

/// Refinement levels of a 3D check, after the solved mesh: h/2 and h/4 around the point (a
/// level costs far more nodes in 3D than in 2D).
const LEVELS_3D: [f64; 2] = [0.5, 0.25];

/// Radius of a 3D check's refinement sphere, in base element sizes.
const WINDOW_3D: f64 = 1.5;

/// More nodes than this in a solved 3D mesh: the check is skipped.
pub const MAX_NODES_3D: usize = 120_000;

/// [`check`] for a 3D study: an imported part's peaks re-solved with spheres of finer
/// tetrahedra around them. Swept solids, elastic-plastic and contact studies say why they are
/// not checked.
pub fn check3(study: &crate::solid::Study3, results: &mut crate::solid::Results3) {
    let c = run3(study, results);
    let sm = &mut results.summary;
    if let Some(g) = c.governing_point()
        && c.status != Status::NotChecked
    {
        let v = g.finest();
        sm.safety_factor = study.material.yield_strength.filter(|_| v > 0.0 && c.status != Status::Singular).map(|y| y / v);
    }
    if matches!(c.status, Status::Singular | Status::NotConverged | Status::LimitedByDrawing) {
        sm.warnings.push(format!("mesh: {}", c.reason));
    }
    sm.convergence = c;
}

fn run3(study: &crate::solid::Study3, base: &crate::solid::Results3) -> Convergence {
    if study.is_nonlinear() {
        return Convergence::not_checked("elastic-plastic and contact studies are not checked yet; refine the mesh and compare by hand");
    }
    if study.part.is_none() {
        return Convergence::not_checked(
            "swept solids are not checked yet (imported parts are); refine the profile and the layers and compare by hand",
        );
    }
    if base.summary.nodes > MAX_NODES_3D {
        return Convergence::not_checked(format!("the mesh has more than {MAX_NODES_3D} nodes; refine it locally and compare by hand"));
    }
    let sm = &base.summary;
    let h = study.element_size();
    let mut targets = vec![("overall peak", sm.max_von_mises_at)];
    if dist3(sm.max_von_mises_free_at, sm.max_von_mises_at) > READ_RADIUS * h {
        targets.push(("peak away from supports", sm.max_von_mises_free_at));
    }
    let mut points = Vec::new();
    for (label, at) in targets {
        match follow3(study, base, at) {
            Ok((sizes, values, floor)) => {
                let mut p = classify(label, [at[0], at[1]], sizes, values);
                p.z = Some(at[2]);
                p.facet_floor = floor;
                if floor.is_some() && matches!(p.status, Status::Converged | Status::NotConverged) {
                    p.status = Status::LimitedByDrawing;
                    p.extrapolated = None;
                }
                points.push(p);
            }
            Err(e) => return Convergence::not_checked(format!("a refined solve near ({:.4}, {:.4}, {:.4}) failed: {e}", at[0], at[1], at[2])),
        }
    }
    verdict(points)
}

fn follow3(study: &crate::solid::Study3, base: &crate::solid::Results3, at: [f64; 3]) -> crate::Result<(Vec<f64>, Vec<f64>, Option<f64>)> {
    // Halve what the mesh has at the point: near a curved face the mesher already grades down to
    // its facets, below the study's size.
    let h0 = study
        .refine
        .iter()
        .filter(|z| dist3(z.center, at) <= z.radius)
        .map(|z| z.size)
        .fold(study.element_size(), f64::min)
        .min(size_at3(&base.mesh, at))
        .max(f64::MIN_POSITIVE);
    let read = READ_RADIUS * study.element_size();
    let floor = study.part.as_ref().map_or(0.0, |p| facet_floor3(p, at, read.max(h0)));
    let mut sizes = vec![size_at3(&base.mesh, at)];
    let mut values = vec![peak_near3(base, at, read)];
    let (mut last, mut floored) = (h0, None);
    for f in LEVELS_3D {
        let size = (h0 * f).max(floor);
        if size > h0 * f {
            floored = Some(floor);
        }
        if size >= last * 0.95 {
            break;
        }
        last = size;
        let mut st = study.clone();
        st.refine.push(crate::solid::Refine3 { center: at, radius: WINDOW_3D * h0, size });
        let r = crate::solid::solve3(&st)?;
        sizes.push(size_at3(&r.mesh, at));
        values.push(peak_near3(&r, at, read));
    }
    Ok((sizes, values, floored))
}

/// How fine a 3D mesh may get at `at`: half the narrowest facet of a curved face drawn as flat
/// triangles near it, else 0. Two triangles meeting at a gentle crease ([`joint`]) are facets of
/// one curved face; finer than them, the mesh sees each crease as an edge whose stress grows
/// without bound, though the part's surface has none. A facet's width is measured across the
/// crease (its height over the shared edge).
fn facet_floor3(part: &crate::solid::Part3, at: [f64; 3], radius: f64) -> f64 {
    let p = |v: u32| part.positions.get(v as usize).copied().unwrap_or([f64::NAN; 3]);
    let sub = |a: [f64; 3], b: [f64; 3]| [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
    let cross = |a: [f64; 3], b: [f64; 3]| [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
    let len = |a: [f64; 3]| (a[0] * a[0] + a[1] * a[1] + a[2] * a[2]).sqrt();
    let mut by_edge: std::collections::HashMap<(u32, u32), Vec<usize>> = std::collections::HashMap::new();
    for (i, t) in part.triangles.iter().enumerate() {
        if t.iter().all(|v| dist3(p(*v), at) > radius + part.size() * 0.02) {
            continue;
        }
        for k in 0..3 {
            let (a, b) = (t[k], t[(k + 1) % 3]);
            by_edge.entry((a.min(b), a.max(b))).or_default().push(i);
        }
    }
    let mut floor = f64::INFINITY;
    for ((a, b), ts) in by_edge {
        let [i, j] = ts[..] else { continue };
        let (Some(ti), Some(tj)) = (part.triangles.get(i), part.triangles.get(j)) else { continue };
        let normal = |t: &[u32; 3]| cross(sub(p(t[1]), p(t[0])), sub(p(t[2]), p(t[0])));
        let (ni, nj) = (normal(ti), normal(tj));
        let (li, lj) = (len(ni), len(nj));
        if !(li > 0.0 && lj > 0.0) {
            continue;
        }
        let cos = ((ni[0] * nj[0] + ni[1] * nj[1] + ni[2] * nj[2]) / (li * lj)).clamp(-1.0, 1.0);
        if !joint(cos.acos().to_degrees()) {
            continue;
        }
        let edge = len(sub(p(b), p(a)));
        if edge > 0.0 {
            // A triangle's height over the shared edge: twice its area (|n| = twice it) over the edge.
            floor = floor.min(li.min(lj) / edge);
        }
    }
    if floor.is_finite() { 0.5 * floor } else { 0.0 }
}

fn dist3(a: [f64; 3], b: [f64; 3]) -> f64 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
}

/// Mean edge length of the tetrahedra around the element corner nearest `at`.
fn size_at3(mesh: &crate::solid::Mesh3, at: [f64; 3]) -> f64 {
    let Some(n) =
        mesh.tets.iter().flat_map(|w| w[..4].iter().copied()).min_by(|a, b| dist3(mesh.nodes[*a], at).total_cmp(&dist3(mesh.nodes[*b], at)))
    else {
        return 0.0;
    };
    let (mut sum, mut count) = (0.0, 0u32);
    for w in mesh.tets.iter().filter(|w| w[..4].contains(&n)) {
        for (a, b) in [(0, 1), (0, 2), (0, 3), (1, 2), (1, 3), (2, 3)] {
            sum += dist3(mesh.nodes[w[a]], mesh.nodes[w[b]]);
            count += 1;
        }
    }
    if count > 0 { sum / f64::from(count) } else { 0.0 }
}

fn peak_near3(r: &crate::solid::Results3, at: [f64; 3], radius: f64) -> f64 {
    r.mesh.nodes.iter().zip(&r.von_mises).filter(|(p, _)| dist3(**p, at) <= radius).map(|(_, v)| *v).fold(0.0, f64::max)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Analysis, Load, Material, Selector, Support, solve};

    fn seg(a: [f64; 2], b: [f64; 2]) -> Selector {
        Selector::Segment { a, b, tol: None }
    }

    fn fix(at: Selector, x: bool, y: bool) -> Support {
        Support { at, x, y, label: String::new() }
    }

    fn checked(s: &Study) -> Results {
        let mut r = solve(s).unwrap();
        check(s, &mut r);
        let c = &r.summary.convergence;
        eprintln!("{}: {:?} {}", s.name, c.status, c.reason);
        for p in &c.points {
            eprintln!("  {} at {:?}: {:?} sizes {:?} change {:.4} slope {:.3} → {:?}", p.label, p.at, p.values, p.sizes, p.change, p.slope, p.status);
        }
        r
    }

    /// A plate with a hole (d/W = 0.1) in tension, a quarter by symmetry: the peak hoop stress
    /// converges to Heywood's 3.03 times the far field, and since it sits on a symmetry roller
    /// (a support whose stress converges) it is the peak the safety factor uses.
    #[test]
    fn a_hole_peak_converges_to_heywood() {
        let (w, a) = (100.0, 10.0);
        let mut lp = vec![[a, 0.0], [w, 0.0], [w, w], [0.0, w], [0.0, a]];
        for k in 1..128 {
            let t = std::f64::consts::FRAC_PI_2 * (1.0 - f64::from(k) / 128.0);
            lp.push([a * t.cos(), a * t.sin()]);
        }
        let mut s = Study::new("plate with a hole", vec![lp], Analysis::PlaneStress, Material::steel_mpa());
        s.mesh_size = Some(4.0);
        s.supports.push(fix(seg([0.0, a], [0.0, w]), true, false));
        s.supports.push(fix(seg([a, 0.0], [w, 0.0]), false, true));
        s.loads.push(Load::Traction { at: seg([w, 0.0], [w, w]), t: [1.0, 0.0], label: "far field".into() });
        let r = checked(&s);
        let c = &r.summary.convergence;
        assert_eq!(c.status, Status::Converged, "{}", c.reason);
        assert_eq!(c.governing, Some(0), "the overall peak, on the symmetry roller, governs");
        let g = c.governing_point().unwrap();
        assert!(g.slope.abs() < SINGULAR_SLOPE, "no growth: slope {}", g.slope);
        // Heywood: Kt(net) = 2 + (1 − d/W)³ = 2.729, × W/(W − d) = 3.032 on the gross stress.
        let kt = 3.032;
        assert!((g.finest() - kt).abs() / kt < 0.03, "peak {} vs {kt}", g.finest());
        let y = s.material.yield_strength.unwrap();
        assert!((r.summary.safety_factor.unwrap() - y / g.finest()).abs() < 1e-9);
    }

    /// A cantilever clamped along one edge: the stress at the clamped corners grows with every
    /// refinement (singular), while the bending peak away from the support converges and governs.
    #[test]
    fn a_clamped_corner_is_singular_and_the_bending_peak_governs() {
        let (l, h) = (100.0, 10.0);
        let mut s = Study::new("cantilever", vec![vec![[0.0, 0.0], [l, 0.0], [l, h], [0.0, h]]], Analysis::PlaneStress, Material::steel_mpa());
        s.mesh_size = Some(2.0);
        s.supports.push(fix(seg([0.0, 0.0], [0.0, h]), true, true));
        s.loads.push(Load::Force { at: seg([l, 0.0], [l, h]), f: [0.0, -100.0], label: "tip".into() });
        let r = checked(&s);
        let c = &r.summary.convergence;
        assert_eq!(c.points.first().map(|p| p.status), Some(Status::Singular), "{:?}", c.points);
        assert_eq!(c.governing, Some(1));
        assert_eq!(c.status, Status::Converged, "{}", c.reason);
        assert!(c.reason.contains("singular"), "{}", c.reason);
    }

    /// An L-bracket's sharp re-entrant corner, far from its support: the peak there has no
    /// converged value, and the study says so.
    #[test]
    fn a_sharp_reentrant_corner_is_singular() {
        let lp = vec![[0.0, 0.0], [100.0, 0.0], [100.0, 20.0], [20.0, 20.0], [20.0, 100.0], [0.0, 100.0]];
        let mut s = Study::new("L-bracket", vec![lp], Analysis::PlaneStress, Material::steel_mpa());
        s.mesh_size = Some(4.0);
        s.supports.push(fix(seg([0.0, 100.0], [20.0, 100.0]), true, true));
        s.loads.push(Load::Force { at: seg([100.0, 0.0], [100.0, 20.0]), f: [0.0, -1000.0], label: "end".into() });
        let r = checked(&s);
        let c = &r.summary.convergence;
        assert_eq!(c.status, Status::Singular, "{}", c.reason);
        let g = c.governing_point().unwrap();
        assert!(dist(g.at, [20.0, 20.0]) < 1e-6, "the corner governs: {:?}", g.at);
        assert!(g.extrapolated.is_none());
        assert_eq!(r.summary.safety_factor, None, "a singular peak has no safety factor");
        assert!(r.summary.warnings.iter().any(|w| w.contains("no converged value")), "{:?}", r.summary.warnings);
    }

    /// A hole drawn as a coarse polygon (8 facets on the quarter): refined past its facets, each
    /// joint would be a corner whose stress grows without bound. The check stops at the facets,
    /// says so, and does not call the hole singular.
    #[test]
    fn refinement_stops_at_a_curves_facets() {
        let (w, a) = (100.0, 10.0);
        let mut lp = vec![[a, 0.0], [w, 0.0], [w, w], [0.0, w], [0.0, a]];
        for k in 1..8 {
            let t = std::f64::consts::FRAC_PI_2 * (1.0 - f64::from(k) / 8.0);
            lp.push([a * t.cos(), a * t.sin()]);
        }
        let mut s = Study::new("faceted hole", vec![lp], Analysis::PlaneStress, Material::steel_mpa());
        // Meshed as drawn: by default this hole is a circle arc and is meshed as the true arc.
        s.curves = crate::Curves::AsDrawn;
        s.mesh_size = Some(4.0);
        s.supports.push(fix(seg([0.0, a], [0.0, w]), true, false));
        s.supports.push(fix(seg([a, 0.0], [w, 0.0]), false, true));
        s.loads.push(Load::Traction { at: seg([w, 0.0], [w, w]), t: [1.0, 0.0], label: "far field".into() });
        let r = checked(&s);
        let c = &r.summary.convergence;
        let g = c.governing_point().unwrap();
        assert_ne!(c.status, Status::Singular, "{}", c.reason);
        let facet = 2.0 * a * (std::f64::consts::FRAC_PI_2 / 16.0).sin();
        assert!(g.facet_floor.is_some_and(|f| (f - facet / 2.0).abs() < 1e-9), "{:?}", g.facet_floor);
        assert!(g.sizes.iter().all(|h| *h > 0.3 * facet), "never finer than the facets: {:?}", g.sizes);
    }

    /// A real corner whose neighbour is a tangent joint between an arc and a straight side (a
    /// lug's base corner below its rounded top) is not a facet: refinement isn't stopped there.
    #[test]
    fn a_corner_next_to_a_tangent_arc_is_not_a_facet() {
        let mut lp = vec![[0.0, 0.0], [120.0, 0.0], [120.0, 100.0]];
        for k in 1..64 {
            let t = std::f64::consts::PI * f64::from(k) / 64.0;
            lp.push([60.0 + 60.0 * t.cos(), 100.0 + 60.0 * t.sin()]);
        }
        lp.push([0.0, 100.0]);
        let s = Study::new("lug", vec![lp], Analysis::PlaneStress, Material::steel_mpa());
        assert_eq!(facet_floor(&s, [0.0, 0.0], 5.0), 0.0, "the base corner");
        assert_eq!(facet_floor(&s, [120.0, 0.0], 5.0), 0.0, "the other base corner");
        assert!(facet_floor(&s, [0.0, 100.0], 5.0) > 0.0, "the arc's end is on the curve");
    }

    /// Extra in-line points along straight sides (as drawings often have) are not facets: a sharp
    /// corner between two of them is still refined all the way and found singular.
    #[test]
    fn in_line_points_beside_a_corner_are_not_facets() {
        let lp = vec![[0.0, 0.0], [100.0, 0.0], [100.0, 20.0], [25.0, 20.0], [20.0, 20.0], [20.0, 25.0], [20.0, 100.0], [0.0, 100.0]];
        let mut s = Study::new("L-bracket", vec![lp], Analysis::PlaneStress, Material::steel_mpa());
        assert_eq!(facet_floor(&s, [20.0, 20.0], 5.0), 0.0);
        s.mesh_size = Some(4.0);
        s.supports.push(fix(seg([0.0, 100.0], [20.0, 100.0]), true, true));
        s.loads.push(Load::Force { at: seg([100.0, 0.0], [100.0, 20.0]), f: [0.0, -1000.0], label: "end".into() });
        let r = checked(&s);
        let g = r.summary.convergence.governing_point().unwrap();
        assert_eq!(g.values.len(), 4, "every level ran: {:?}", g.values);
        assert_eq!(g.status, Status::Singular);
    }

    /// Studies the check doesn't cover say so instead of leaving the field out.
    #[test]
    fn unchecked_studies_say_why() {
        let c = Convergence::default();
        assert_eq!(c.status, Status::NotChecked);
        assert!(!c.reason.is_empty());
        let json = serde_json::to_value(&c).unwrap();
        assert_eq!(json["status"], "notChecked");
    }
}
