//! Meshing: a constrained Delaunay triangulation of the profile, refined to the target element
//! size and a minimum angle, then lifted to quadratic six-node triangles (T6).

use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};
use spade::handles::FixedVertexHandle;
use spade::{AngleLimit, ConstrainedDelaunayTriangulation, Point2, RefinementParameters, Triangulation};

use crate::{FeaError, MAX_NODES, Result, Study};

/// A T6 mesh. Element nodes: corners 0, 1, 2 (counter-clockwise), then the midsides of 0–1,
/// 1–2 and 2–0.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Mesh {
    pub nodes: Vec<[f64; 2]>,
    pub elements: Vec<[usize; 6]>,
    /// Boundary edges `[start, mid, end]`, each running counter-clockwise around its element, so
    /// the outward normal is to the right of the direction of travel.
    pub boundary: Vec<[usize; 3]>,
    /// Minimum interior angle over all elements, degrees (mesh quality).
    pub min_angle_deg: f64,
    pub warnings: Vec<String>,
    /// The circle arcs found in the profile's loops and meshed as true arcs (curved elements):
    /// see [`crate::curves`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub arcs: Vec<crate::curves::Arc>,
}

/// Meshes the study's profile with elements of about `study.effective_mesh_size()`.
pub fn mesh_profile(study: &Study) -> Result<Mesh> {
    study.check()?;
    let h = study.effective_mesh_size();
    if !(h.is_finite() && h > 0.0) {
        return Err(FeaError::Input("the profile is empty or has zero size".into()));
    }
    // Each element has about h²·√3/4 area; refuse sizes that would blow the node budget.
    let area: f64 = study.loops.iter().map(|l| shoelace(l).abs()).fold(0.0, f64::max);
    let refined: f64 = study
        .refine
        .iter()
        .map(|r| (r.window[1][0] - r.window[0][0]).abs() * (r.window[1][1] - r.window[0][1]).abs() / (r.size * r.size * 0.433))
        .sum();
    let est = 2.0 * area / (h * h * 0.433) + 2.0 * refined;
    if est > MAX_NODES as f64 {
        return Err(FeaError::Input(format!("mesh size {h} would need about {est:.0} nodes; the limit is {MAX_NODES}. Use a larger mesh size.")));
    }
    // Each body (an outer loop and the holes inside it) is meshed on its own, so separate bodies
    // never share a triangulation: overlapping ones (a shrink fit) and ones a hair apart (a tube
    // in its hole) both mesh cleanly.
    let mut out = Mesh { min_angle_deg: 180.0, ..Mesh::default() };
    // Runs of points on one circle are meshed as that circle, re-drawn at the element size wanted
    // along it (the refinement windows included), then the elements are curved onto it.
    let arcs = crate::curves::study_arcs(study);
    let size = |p: [f64; 2]| local_size(study, p).map_or(h, |s| s.min(h));
    for idx in bodies(&study.loops) {
        let mut drawn: Vec<Vec<[f64; 2]>> = Vec::with_capacity(idx.len());
        let mut body_arcs: Vec<&crate::curves::Arc> = Vec::new();
        for i in &idx {
            let mine: Vec<&crate::curves::Arc> = arcs.iter().filter(|a| a.loop_index == *i).collect();
            drawn.push(crate::curves::resample(&study.loops[*i], &mine, &size)?);
            body_arcs.extend(mine);
        }
        let body: Vec<&[[f64; 2]]> = drawn.iter().map(Vec::as_slice).collect();
        let mut part = mesh_body(study, &body, h)?;
        crate::curves::snap(&mut part, &body_arcs);
        let base = out.nodes.len();
        out.nodes.extend(part.nodes);
        out.elements.extend(part.elements.iter().map(|e| e.map(|k| k + base)));
        out.boundary.extend(part.boundary.iter().map(|e| e.map(|k| k + base)));
        out.min_angle_deg = out.min_angle_deg.min(part.min_angle_deg);
        out.warnings.extend(part.warnings);
        if out.nodes.len() > MAX_NODES {
            return Err(FeaError::Input(format!("the mesh exceeds {MAX_NODES} nodes; use a larger mesh size")));
        }
    }
    if out.elements.is_empty() {
        return Err(FeaError::Mesh("no elements: the profile encloses no area".into()));
    }
    out.warnings.dedup();
    out.arcs = arcs;
    Ok(out)
}

/// Groups loops into bodies: an outer loop (inside an even number of other loops) with the
/// loops directly inside it as holes. Loop A is inside loop B when every vertex of A is.
fn bodies(loops: &[Vec<[f64; 2]>]) -> Vec<Vec<usize>> {
    let n = loops.len();
    let inside = |a: usize, b: usize| {
        a != b
            && loops[a].len() >= 3
            && loops[b].len() >= 3
            && shoelace(&loops[a]).abs() < shoelace(&loops[b]).abs()
            && loops[a].iter().all(|p| point_in(p, &loops[b]))
    };
    let parents: Vec<Vec<usize>> = (0..n).map(|a| (0..n).filter(|b| inside(a, *b)).collect()).collect();
    let mut out = Vec::new();
    for o in 0..n {
        let depth = parents[o].len();
        if !depth.is_multiple_of(2) || loops[o].len() < 3 {
            continue;
        }
        let mut body: Vec<usize> = vec![o];
        body.extend((0..n).filter(|h| parents[*h].len() == depth + 1 && parents[*h].contains(&o)));
        out.push(body);
    }
    out
}

/// Even-odd point in polygon.
fn point_in(p: &[f64; 2], poly: &[[f64; 2]]) -> bool {
    let mut c = false;
    let n = poly.len();
    for i in 0..n {
        let (a, b) = (poly[i], poly[(i + 1) % n]);
        if (a[1] > p[1]) != (b[1] > p[1]) {
            let x = a[0] + (p[1] - a[1]) * (b[0] - a[0]) / (b[1] - a[1]);
            if p[0] < x {
                c = !c;
            }
        }
    }
    c
}

/// The finest refinement size at `p` (`None` outside every window).
fn local_size(study: &Study, p: [f64; 2]) -> Option<f64> {
    study
        .refine
        .iter()
        .filter(|r| (0..2).all(|k| p[k] >= r.window[0][k].min(r.window[1][k]) && p[k] <= r.window[0][k].max(r.window[1][k])))
        .map(|r| r.size)
        .reduce(f64::min)
}

/// The loop with its sides cut to the refinement size where they run through a window.
fn densify(study: &Study, lp: &[[f64; 2]]) -> Vec<[f64; 2]> {
    if study.refine.is_empty() {
        return lp.to_vec();
    }
    let mut out = Vec::with_capacity(lp.len());
    for (i, a) in lp.iter().enumerate() {
        let b = lp[(i + 1) % lp.len()];
        out.push(*a);
        let len = ((b[0] - a[0]).powi(2) + (b[1] - a[1]).powi(2)).sqrt();
        // Sample the side for the finest size along it.
        let finest = (0..=16)
            .filter_map(|k| {
                let t = f64::from(k) / 16.0;
                local_size(study, [a[0] + t * (b[0] - a[0]), a[1] + t * (b[1] - a[1])])
            })
            .reduce(f64::min);
        if let Some(s) = finest {
            let n = ((len / s).ceil() as usize).min(MAX_NODES / 4);
            for k in 1..n {
                let t = k as f64 / n as f64;
                let p = [a[0] + t * (b[0] - a[0]), a[1] + t * (b[1] - a[1])];
                if local_size(study, p).is_some() {
                    out.push(p);
                }
            }
        }
    }
    out
}

/// Seed points on a triangular lattice inside the refinement windows (and the body), so the
/// Delaunay refinement grades from them out to the global size.
fn seed_refinement(study: &Study, cdt: &mut ConstrainedDelaunayTriangulation<Point2<f64>>, body: &[&[[f64; 2]]]) -> Result<()> {
    let inside = |p: &[f64; 2]| body.first().is_some_and(|outer| point_in(p, outer)) && !body.iter().skip(1).any(|hole| point_in(p, hole));
    let near_edge = |p: &[f64; 2], d: f64| {
        body.iter().any(|lp| {
            (0..lp.len()).any(|i| {
                let (a, b) = (lp[i], lp[(i + 1) % lp.len()]);
                let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
                let l2 = dx * dx + dy * dy;
                let t = if l2 > 0.0 { (((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / l2).clamp(0.0, 1.0) } else { 0.0 };
                ((p[0] - a[0] - t * dx).powi(2) + (p[1] - a[1] - t * dy).powi(2)).sqrt() < d
            })
        })
    };
    let mut seeded = 0usize;
    for r in &study.refine {
        let (lo, hi) = (
            [r.window[0][0].min(r.window[1][0]), r.window[0][1].min(r.window[1][1])],
            [r.window[0][0].max(r.window[1][0]), r.window[0][1].max(r.window[1][1])],
        );
        let (dx, dy) = (r.size, r.size * 3f64.sqrt() / 2.0);
        let (nx, ny) = (((hi[0] - lo[0]) / dx).ceil() as usize, ((hi[1] - lo[1]) / dy).ceil() as usize);
        if nx.saturating_mul(ny) > MAX_NODES {
            return Err(FeaError::Input(format!("a refinement window at size {} would need more than {MAX_NODES} nodes", r.size)));
        }
        for j in 0..=ny {
            for i in 0..=nx {
                let off = if j % 2 == 1 { 0.5 * dx } else { 0.0 };
                let p = [lo[0] + i as f64 * dx + off, lo[1] + j as f64 * dy];
                if p[0] > hi[0] || !inside(&p) || near_edge(&p, 0.45 * r.size) || local_size(study, p).is_some_and(|s| s < 0.99 * r.size) {
                    continue;
                }
                cdt.insert(Point2::new(p[0], p[1])).map_err(|e| FeaError::Mesh(format!("cannot insert a refinement point: {e:?}")))?;
                seeded += 1;
                if seeded > MAX_NODES / 2 {
                    return Err(FeaError::Input(format!("the refinement windows need more than {} nodes; use larger sizes", MAX_NODES / 2)));
                }
            }
        }
    }
    Ok(())
}

fn mesh_body(study: &Study, body: &[&[[f64; 2]]], h: f64) -> Result<Mesh> {
    let mut cdt: ConstrainedDelaunayTriangulation<Point2<f64>> = ConstrainedDelaunayTriangulation::new();
    for lp in body {
        add_loop(&mut cdt, &densify(study, lp))?;
    }
    seed_refinement(study, &mut cdt, body)?;
    if cdt.num_constraints() < 3 {
        return Err(FeaError::Input("the profile needs at least one closed loop of three or more points".into()));
    }
    let params = RefinementParameters::<f64>::new()
        .with_max_allowed_area(h * h * 3f64.sqrt() / 4.0)
        .with_angle_limit(AngleLimit::from_deg(25.0))
        .with_max_additional_vertices(MAX_NODES / 4)
        .exclude_outer_faces(true);
    let r = cdt.refine(params);
    let mut warnings = Vec::new();
    if !r.refinement_complete {
        warnings.push("refinement stopped at the vertex limit; some elements are larger or flatter than asked".into());
    }
    let excluded: HashSet<_> = r.excluded_faces.into_iter().collect();
    lift(&cdt, &excluded, warnings)
}

fn add_loop(cdt: &mut ConstrainedDelaunayTriangulation<Point2<f64>>, lp: &[[f64; 2]]) -> Result<()> {
    let mut hs: Vec<FixedVertexHandle> = Vec::with_capacity(lp.len());
    for p in lp {
        let v = cdt.insert(Point2::new(p[0], p[1])).map_err(|e| FeaError::Mesh(format!("cannot insert a profile point: {e:?}")))?;
        if hs.last() != Some(&v) {
            hs.push(v);
        }
    }
    while hs.len() > 1 && hs.first() == hs.last() {
        hs.pop();
    }
    if hs.len() < 3 {
        return Ok(());
    }
    for i in 0..hs.len() {
        let (a, b) = (hs[i], hs[(i + 1) % hs.len()]);
        if a == b {
            continue;
        }
        if !cdt.can_add_constraint(a, b) {
            let p = cdt.vertex(a).position();
            return Err(FeaError::Input(format!("the profile boundary crosses itself near ({:.4}, {:.4}); fix the outline first", p.x, p.y)));
        }
        cdt.add_constraint(a, b);
    }
    Ok(())
}

fn lift(
    cdt: &ConstrainedDelaunayTriangulation<Point2<f64>>,
    excluded: &HashSet<spade::handles::FixedFaceHandle<spade::handles::InnerTag>>,
    warnings: Vec<String>,
) -> Result<Mesh> {
    let mut map: HashMap<usize, usize> = HashMap::new();
    let mut nodes: Vec<[f64; 2]> = Vec::new();
    let mut corners: Vec<[usize; 3]> = Vec::new();
    for f in cdt.inner_faces() {
        if excluded.contains(&f.fix()) {
            continue;
        }
        let vs = f.vertices();
        let mut tri = [0usize; 3];
        for (k, v) in vs.iter().enumerate() {
            let key = v.fix().index();
            let next = nodes.len();
            let id = *map.entry(key).or_insert(next);
            if id == next {
                let p = v.position();
                nodes.push([p.x, p.y]);
            }
            tri[k] = id;
        }
        if signed_area(&nodes, tri) < 0.0 {
            tri.swap(1, 2);
        }
        corners.push(tri);
    }
    if corners.is_empty() {
        return Err(FeaError::Mesh("no elements: the profile encloses no area".into()));
    }
    let mut mids: HashMap<(usize, usize), usize> = HashMap::new();
    let mut edge_use: HashMap<(usize, usize), (usize, usize, u32)> = HashMap::new();
    let mut elements = Vec::with_capacity(corners.len());
    let mut min_angle = 180.0f64;
    for t in &corners {
        let mut e = [t[0], t[1], t[2], 0, 0, 0];
        for k in 0..3 {
            let (a, b) = (t[k], t[(k + 1) % 3]);
            let key = (a.min(b), a.max(b));
            let id = match mids.get(&key) {
                Some(id) => *id,
                None => {
                    let (pa, pb) = (nodes[a], nodes[b]);
                    nodes.push([(pa[0] + pb[0]) * 0.5, (pa[1] + pb[1]) * 0.5]);
                    let id = nodes.len() - 1;
                    mids.insert(key, id);
                    id
                }
            };
            e[3 + k] = id;
            let u = edge_use.entry(key).or_insert((a, b, 0));
            u.2 += 1;
        }
        min_angle = min_angle.min(min_angle_deg(&nodes, *t));
        elements.push(e);
        if nodes.len() > MAX_NODES {
            return Err(FeaError::Input(format!("the mesh exceeds {MAX_NODES} nodes; use a larger mesh size")));
        }
    }
    let mut boundary: Vec<[usize; 3]> =
        edge_use.iter().filter(|(_, u)| u.2 == 1).filter_map(|(key, u)| mids.get(key).map(|m| [u.0, *m, u.1])).collect();
    boundary.sort_unstable();
    Ok(Mesh { nodes, elements, boundary, min_angle_deg: min_angle, warnings, arcs: Vec::new() })
}

fn signed_area(n: &[[f64; 2]], t: [usize; 3]) -> f64 {
    let (a, b, c) = (n[t[0]], n[t[1]], n[t[2]]);
    0.5 * ((b[0] - a[0]) * (c[1] - a[1]) - (c[0] - a[0]) * (b[1] - a[1]))
}

fn min_angle_deg(n: &[[f64; 2]], t: [usize; 3]) -> f64 {
    let mut m = 180.0f64;
    for k in 0..3 {
        let (p, a, b) = (n[t[k]], n[t[(k + 1) % 3]], n[t[(k + 2) % 3]]);
        let (u, v) = ([a[0] - p[0], a[1] - p[1]], [b[0] - p[0], b[1] - p[1]]);
        let c = (u[0] * v[0] + u[1] * v[1]) / (u[0].hypot(u[1]) * v[0].hypot(v[1]));
        if c.is_finite() {
            m = m.min(c.clamp(-1.0, 1.0).acos().to_degrees());
        }
    }
    m
}

pub(crate) fn shoelace(l: &[[f64; 2]]) -> f64 {
    let n = l.len();
    (0..n).map(|i| l[i][0] * l[(i + 1) % n][1] - l[(i + 1) % n][0] * l[i][1]).sum::<f64>() * 0.5
}

/// The centroid of element `e` (its corner nodes).
pub fn element_centroid(mesh: &Mesh, e: &[usize; 6]) -> [f64; 2] {
    let (a, b, c) = (mesh.nodes[e[0]], mesh.nodes[e[1]], mesh.nodes[e[2]]);
    [(a[0] + b[0] + c[0]) / 3.0, (a[1] + b[1] + c[1]) / 3.0]
}
