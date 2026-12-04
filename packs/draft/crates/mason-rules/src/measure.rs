//! Plan measurements between footprints: the nearest gap, overlap and containment.
//!
//! Footprints are closed polygons in drawing units. Everything here is exact for straight edges;
//! a round footprint is measured as the polygon the site model reads it as.

use bench_draft_geom::{Vec2, point_in_polygon, polygon_centroid, shoelace};

/// The nearest approach of two shapes: how far apart, and the point on each.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Gap {
    pub distance: f64,
    pub a: Vec2,
    pub b: Vec2,
}

impl Gap {
    fn touching(p: Vec2) -> Gap {
        Gap { distance: 0.0, a: p, b: p }
    }

    fn nearer(self, o: Gap) -> Gap {
        if o.distance < self.distance { o } else { self }
    }
}

/// The edges of a closed polygon, each as its two ends.
fn edges(poly: &[Vec2]) -> impl Iterator<Item = (Vec2, Vec2)> + '_ {
    poly.iter().copied().zip(poly.iter().copied().cycle().skip(1))
}

/// The point of segment `a`–`b` nearest to `p`.
fn nearest_on_segment(p: Vec2, a: Vec2, b: Vec2) -> Vec2 {
    let ab = b - a;
    let len2 = ab.len2();
    if len2.is_nan() || len2 <= 0.0 {
        return a;
    }
    a + ab * ((p - a).dot(ab) / len2).clamp(0.0, 1.0)
}

/// Where two segments cross at one inner point of each, if they do.
fn crossing(a1: Vec2, a2: Vec2, b1: Vec2, b2: Vec2) -> Option<Vec2> {
    let (da, db) = (a2 - a1, b2 - b1);
    let den = da.cross(db);
    if den == 0.0 || !den.is_finite() {
        return None;
    }
    let t = (b1 - a1).cross(db) / den;
    let u = (b1 - a1).cross(da) / den;
    (t > 0.0 && t < 1.0 && u > 0.0 && u < 1.0).then(|| a1 + da * t)
}

fn segment_gap(a1: Vec2, a2: Vec2, b1: Vec2, b2: Vec2) -> Gap {
    if let Some(p) = crossing(a1, a2, b1, b2) {
        return Gap::touching(p);
    }
    let to_b = |p: Vec2| {
        let q = nearest_on_segment(p, b1, b2);
        Gap { distance: p.dist(q), a: p, b: q }
    };
    let to_a = |p: Vec2| {
        let q = nearest_on_segment(p, a1, a2);
        Gap { distance: p.dist(q), a: q, b: p }
    };
    to_b(a1).nearer(to_b(a2)).nearer(to_a(b1)).nearer(to_a(b2))
}

/// The gap between the outlines of two polygons, whatever lies inside them. `None` when either
/// has no edge.
pub fn outline_gap(a: &[Vec2], b: &[Vec2]) -> Option<Gap> {
    let mut best: Option<Gap> = None;
    for (a1, a2) in edges(a) {
        for (b1, b2) in edges(b) {
            let g = segment_gap(a1, a2, b1, b2);
            if g.distance <= 0.0 {
                return Some(g);
            }
            best = Some(best.map_or(g, |x| x.nearer(g)));
        }
    }
    best
}

/// The gap between two filled polygons: zero when they overlap or one holds the other.
pub fn polygon_gap(a: &[Vec2], b: &[Vec2]) -> Option<Gap> {
    if let Some(p) = a.iter().copied().find(|p| point_in_polygon(b, *p)) {
        return Some(Gap::touching(p));
    }
    if let Some(p) = b.iter().copied().find(|p| point_in_polygon(a, *p)) {
        return Some(Gap::touching(p));
    }
    outline_gap(a, b)
}

/// The gap from a point to a filled polygon: zero when the point is inside it.
pub fn point_gap(p: Vec2, poly: &[Vec2]) -> Option<Gap> {
    if point_in_polygon(poly, p) {
        return Some(Gap::touching(p));
    }
    point_outline_gap(p, poly)
}

/// The gap from a point to a polygon's outline.
pub fn point_outline_gap(p: Vec2, poly: &[Vec2]) -> Option<Gap> {
    edges(poly)
        .map(|(b1, b2)| {
            let q = nearest_on_segment(p, b1, b2);
            Gap { distance: p.dist(q), a: p, b: q }
        })
        .reduce(Gap::nearer)
}

/// A polygon's corners pulled a hair towards its centre, so that a corner on another shape's edge
/// tests as outside it.
fn shrunk(poly: &[Vec2]) -> Vec<Vec2> {
    let Some(c) = polygon_centroid(poly).or_else(|| poly.first().copied()) else { return Vec::new() };
    poly.iter().map(|p| c + (*p - c) * (1.0 - 1e-9)).collect()
}

/// Whether `inner` lies wholly inside `outer`; touching the outline from inside counts.
pub fn contains(outer: &[Vec2], inner: &[Vec2]) -> bool {
    let pulled = shrunk(inner);
    !pulled.is_empty()
        && pulled.iter().all(|p| point_in_polygon(outer, *p))
        && !edges(&pulled).any(|(a1, a2)| edges(outer).any(|(b1, b2)| crossing(a1, a2, b1, b2).is_some()))
}

fn is_convex(poly: &[Vec2]) -> bool {
    let n = poly.len();
    let mut sign = 0.0;
    for (i, (a, b)) in edges(poly).enumerate() {
        let Some(c) = poly.get((i + 2) % n) else { return false };
        let turn = (b - a).cross(*c - b);
        if turn != 0.0 {
            if sign != 0.0 && (turn > 0.0) != (sign > 0.0) {
                return false;
            }
            sign = turn;
        }
    }
    n >= 3
}

/// `subject` cut down to the inside of the convex, counter-clockwise polygon `clip`.
fn clip_convex(subject: &[Vec2], clip: &[Vec2]) -> Vec<Vec2> {
    let mut out = subject.to_vec();
    for (c1, c2) in edges(clip) {
        let side = |p: Vec2| (c2 - c1).cross(p - c1);
        let input = std::mem::take(&mut out);
        for (p, q) in edges(&input) {
            let (sp, sq) = (side(p), side(q));
            if sp >= 0.0 {
                out.push(p);
            }
            if (sp > 0.0 && sq < 0.0) || (sp < 0.0 && sq > 0.0) {
                out.push(p + (q - p) * (sp / (sp - sq)));
            }
        }
        if out.len() < 3 {
            return Vec::new();
        }
    }
    out
}

/// How two footprints overlap in plan.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Overlap {
    /// Whether they share any area. Shapes that only touch, along an edge or at a corner, don't.
    pub overlaps: bool,
    /// The shared area, in drawing units squared; `None` when neither shape is convex.
    pub area: Option<f64>,
}

/// The overlap of two footprints.
pub fn overlap(a: &[Vec2], b: &[Vec2]) -> Overlap {
    let (area_a, area_b) = (shoelace(a).abs(), shoelace(b).abs());
    // Shared area below this is rounding, not an overlap.
    let floor = 1e-9 * area_a.min(area_b);
    let (clip, subject) = if is_convex(b) { (b, a) } else { (a, b) };
    if is_convex(clip) {
        let ccw: Vec<Vec2> = if shoelace(clip) < 0.0 { clip.iter().rev().copied().collect() } else { clip.to_vec() };
        let area = shoelace(&clip_convex(subject, &ccw)).abs();
        let area = if area.is_finite() && area > floor { area } else { 0.0 };
        return Overlap { overlaps: area > 0.0, area: Some(area) };
    }
    let (sa, sb) = (shrunk(a), shrunk(b));
    let crosses = edges(&sa).any(|(a1, a2)| edges(&sb).any(|(b1, b2)| crossing(a1, a2, b1, b2).is_some()));
    let overlaps = crosses || sa.iter().any(|p| point_in_polygon(b, *p)) || sb.iter().any(|p| point_in_polygon(a, *p));
    Overlap { overlaps, area: None }
}

/// A footprint as it is measured: a polygon, or a true circle.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Shape<'a> {
    Polygon(&'a [Vec2]),
    Circle { centre: Vec2, radius: f64 },
}

/// A gap shortened by a circle's radius at its `a` end, whose centre the gap was measured from.
fn less_radius(g: Gap, radius: f64) -> Gap {
    if g.distance <= radius {
        return Gap::touching(if g.distance > 0.0 { g.b } else { g.a });
    }
    Gap { distance: g.distance - radius, a: g.a + (g.b - g.a) * (radius / g.distance), b: g.b }
}

fn swapped(g: Gap) -> Gap {
    Gap { distance: g.distance, a: g.b, b: g.a }
}

/// The gap between two filled shapes: zero when they overlap or one holds the other. Exact for
/// circles.
pub fn shape_gap(a: Shape, b: Shape) -> Option<Gap> {
    match (a, b) {
        (Shape::Polygon(p), Shape::Polygon(q)) => polygon_gap(p, q),
        (Shape::Circle { centre, radius }, Shape::Polygon(q)) => point_gap(centre, q).map(|g| less_radius(g, radius)),
        (Shape::Polygon(_), Shape::Circle { .. }) => shape_gap(b, a).map(swapped),
        (Shape::Circle { centre: c1, radius: r1 }, Shape::Circle { centre: c2, radius: r2 }) => {
            let between = Gap { distance: c1.dist(c2), a: c1, b: c2 };
            Some(swapped(less_radius(swapped(less_radius(between, r1)), r2)))
        }
    }
}

/// The gap from a point to a filled shape: zero when the point is inside it.
pub fn point_shape_gap(p: Vec2, b: Shape) -> Option<Gap> {
    match b {
        Shape::Polygon(q) => point_gap(p, q),
        Shape::Circle { centre, radius } => Some(swapped(less_radius(Gap { distance: centre.dist(p), a: centre, b: p }, radius))),
    }
}

/// The gap from a shape to the line of a closed polygon (a plot boundary), whatever side of it
/// the shape is on.
pub fn shape_outline_gap(a: Shape, line: &[Vec2]) -> Option<Gap> {
    match a {
        Shape::Polygon(p) => outline_gap(p, line),
        Shape::Circle { centre, radius } => point_outline_gap(centre, line).map(|g| less_radius(g, radius)),
    }
}

/// Whether a shape lies wholly inside the polygon `outer`; touching its line from inside counts.
pub fn shape_inside(outer: &[Vec2], a: Shape) -> bool {
    match a {
        Shape::Polygon(p) => contains(outer, p),
        Shape::Circle { centre, radius } => {
            point_in_polygon(outer, centre) && point_outline_gap(centre, outer).is_some_and(|g| g.distance >= radius * (1.0 - 1e-9))
        }
    }
}

/// The area two circles share.
pub fn circle_overlap(c1: Vec2, r1: f64, c2: Vec2, r2: f64) -> f64 {
    let d = c1.dist(c2);
    if !(d.is_finite() && r1 > 0.0 && r2 > 0.0) || d >= r1 + r2 {
        return 0.0;
    }
    if d <= (r1 - r2).abs() {
        return std::f64::consts::PI * r1.min(r2).powi(2);
    }
    let part = |r: f64, o: f64| r * r * ((d * d + r * r - o * o) / (2.0 * d * r)).clamp(-1.0, 1.0).acos();
    let kite = ((r1 + r2 - d) * (d + r1 - r2) * (d - r1 + r2) * (d + r1 + r2)).max(0.0).sqrt() / 2.0;
    (part(r1, r2) + part(r2, r1) - kite).max(0.0)
}
