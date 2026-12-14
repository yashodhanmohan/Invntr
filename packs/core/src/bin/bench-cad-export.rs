#![forbid(unsafe_code)]

use bench_protocol::{Request, done, fail, out};
use bench_scene::{Finish, Lines, Mesh as SceneMesh, Rgb, Scene};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::f64::consts::PI;
use std::fmt::Write as _;

const STEP_SCALE_UNIT: &str = "SI_UNIT(.MILLI.,.METRE.)";
const STEEL_COLOR: Rgb = [152, 166, 182];
const LINE_COLOR: Rgb = [28, 32, 38];

fn f32_pt(p: [f64; 3]) -> [f32; 3] {
    [p[0] as f32, p[1] as f32, p[2] as f32]
}

fn sub3(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn cross3(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn dot3(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn norm3(v: [f64; 3]) -> [f64; 3] {
    let l = dot3(v, v).sqrt();
    if l > 0.0 {
        [v[0] / l, v[1] / l, v[2] / l]
    } else {
        [0.0, 0.0, 1.0]
    }
}

fn hex_det(v: &[[f64; 3]; 8]) -> f64 {
    dot3(cross3(sub3(v[1], v[0]), sub3(v[3], v[0])), sub3(v[4], v[0]))
}

fn wedge_det(v: &[[f64; 3]; 6]) -> f64 {
    dot3(cross3(sub3(v[1], v[0]), sub3(v[2], v[0])), sub3(v[3], v[0]))
}

// ---------------------------------------------------------------------------
// STEP AP214 Writer
// ---------------------------------------------------------------------------

struct StepBuilder {
    lines: Vec<String>,
    next_id: usize,
    edge_uses: BTreeMap<usize, (usize, usize)>,
}

impl StepBuilder {
    fn new() -> Self {
        Self {
            lines: Vec::new(),
            next_id: 1,
            edge_uses: BTreeMap::new(),
        }
    }

    fn emit(&mut self, body: String) -> usize {
        let id = self.next_id;
        self.next_id += 1;
        self.lines.push(format!("#{id}={body};"));
        id
    }

    fn point(&mut self, name: &str, p: [f64; 3]) -> usize {
        self.emit(format!(
            "CARTESIAN_POINT('{name}',({:.12e},{:.12e},{:.12e}))",
            p[0], p[1], p[2]
        ))
    }

    fn dir(&mut self, name: &str, d: [f64; 3]) -> usize {
        let u = norm3(d);
        self.emit(format!(
            "DIRECTION('{name}',({:.12e},{:.12e},{:.12e}))",
            u[0], u[1], u[2]
        ))
    }

    fn axis2(&mut self, name: &str, o: [f64; 3], z_dir: [f64; 3], x_dir: [f64; 3]) -> usize {
        let po = self.point("", o);
        let dz = self.dir("", z_dir);
        let dx = self.dir("", x_dir);
        self.emit(format!("AXIS2_PLACEMENT_3D('{name}',#{po},#{dz},#{dx})"))
    }

    fn vertex(&mut self, p: [f64; 3]) -> usize {
        let pt = self.point("", p);
        self.emit(format!("VERTEX_POINT('',#{pt})"))
    }

    fn edge_line(&mut self, v0: usize, v1: usize, p0: [f64; 3], p1: [f64; 3]) -> usize {
        let po = self.point("", p0);
        let vec_dir = self.dir("", sub3(p1, p0));
        let vec_id = self.emit(format!("VECTOR('',#{vec_dir},1.0)"));
        let line_id = self.emit(format!("LINE('',#{po},#{vec_id})"));
        self.emit(format!("EDGE_CURVE('',#{v0},#{v1},#{line_id},.T.)"))
    }

    fn edge_circle(&mut self, v0: usize, v1: usize, center: [f64; 3], radius: f64) -> usize {
        let ax = self.axis2("", center, [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
        let circ = self.emit(format!("CIRCLE('',#{ax},{radius:.12e})"));
        self.emit(format!("EDGE_CURVE('',#{v0},#{v1},#{circ},.T.)"))
    }

    fn make_loop(&mut self, edges: &[(usize, bool)]) -> usize {
        let mut oe_ids = Vec::with_capacity(edges.len());
        for &(eid, sense) in edges {
            let entry = self.edge_uses.entry(eid).or_insert((0, 0));
            if sense {
                entry.0 += 1;
            } else {
                entry.1 += 1;
            }
            let flag = if sense { ".T." } else { ".F." };
            oe_ids.push(self.emit(format!("ORIENTED_EDGE('',*,*,#{eid},{flag})")));
        }
        let refs: Vec<String> = oe_ids.iter().map(|id| format!("#{id}")).collect();
        self.emit(format!("EDGE_LOOP('',({}))", refs.join(",")))
    }

    fn plane_face(
        &mut self,
        outer: &[(usize, bool)],
        holes: &[Vec<(usize, bool)>],
        origin: [f64; 3],
        normal: [f64; 3],
        ref_x: [f64; 3],
    ) -> usize {
        let mut bounds = Vec::with_capacity(1 + holes.len());
        let l0 = self.make_loop(outer);
        bounds.push(self.emit(format!("FACE_OUTER_BOUND('',#{l0},.T.)")));
        for h in holes {
            let lh = self.make_loop(h);
            bounds.push(self.emit(format!("FACE_BOUND('',#{lh},.T.)")));
        }
        let ax = self.axis2("", origin, normal, ref_x);
        let surf = self.emit(format!("PLANE('',#{ax})"));
        let brefs: Vec<String> = bounds.iter().map(|b| format!("#{b}")).collect();
        self.emit(format!(
            "ADVANCED_FACE('',({}),#{surf},.T.)",
            brefs.join(",")
        ))
    }

    fn cyl_face(
        &mut self,
        outer: &[(usize, bool)],
        origin: [f64; 3],
        radius: f64,
        outward_sense: bool,
    ) -> usize {
        let l0 = self.make_loop(outer);
        let b0 = self.emit(format!("FACE_OUTER_BOUND('',#{l0},.T.)"));
        let ax = self.axis2("", origin, [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
        let surf = self.emit(format!("CYLINDRICAL_SURFACE('',#{ax},{radius:.12e})"));
        let sense = if outward_sense { ".T." } else { ".F." };
        self.emit(format!("ADVANCED_FACE('',(#{b0}),#{surf},{sense})"))
    }

    fn all_edges_balanced(&self) -> bool {
        !self.edge_uses.is_empty() && self.edge_uses.values().all(|&(t, f)| t == 1 && f == 1)
    }

    fn finish_document(mut self, part_name: &str, faces: &[usize]) -> String {
        let frefs: Vec<String> = faces.iter().map(|f| format!("#{f}")).collect();
        let shell = self.emit(format!("CLOSED_SHELL('',({}))", frefs.join(",")));
        let brep = self.emit(format!("MANIFOLD_SOLID_BREP('{part_name}',#{shell})"));
        let world_ax = self.axis2("world", [0.0, 0.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);

        let len_unit = self.emit(format!(
            "(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.))"
        ));
        let ang_unit = self.emit(
            "(NAMED_UNIT(*)PLANE_ANGLE_UNIT()SI_UNIT($,.RADIAN.))".to_string(),
        );
        let sa_unit = self.emit(
            "(NAMED_UNIT(*)SI_UNIT($,.STERADIAN.)SOLID_ANGLE_UNIT())".to_string(),
        );
        let unc = self.emit(format!(
            "UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE(1.0E-06),#{len_unit},'distance_accuracy_value','maximum model space distance between geometric entities at asserted connectivities')"
        ));
        let ctx = self.emit(format!(
            "(GEOMETRIC_REPRESENTATION_CONTEXT(3)GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT((#{unc}))GLOBAL_UNIT_ASSIGNED_CONTEXT((#{len_unit},#{ang_unit},#{sa_unit}))REPRESENTATION_CONTEXT('NONE','WORKASPACE'))"
        ));
        let shape_rep = self.emit(format!(
            "ADVANCED_BREP_SHAPE_REPRESENTATION('{part_name}',(#{brep},#{world_ax}),#{ctx})"
        ));
        let app_ctx = self.emit("APPLICATION_CONTEXT('automotive_design')".to_string());
        let _proto = self.emit(format!(
            "APPLICATION_PROTOCOL_DEFINITION('international standard','automotive_design',2000,#{app_ctx})"
        ));
        let prod_ctx = self.emit(format!("PRODUCT_CONTEXT('',#{} ,'mechanical')", app_ctx));
        let prod = self.emit(format!(
            "PRODUCT('{part_name}','{part_name}','',(#{prod_ctx}))"
        ));
        let pdf = self.emit(format!(
            "PRODUCT_DEFINITION_FORMATION('','',#{prod})"
        ));
        let pdc = self.emit(format!(
            "PRODUCT_DEFINITION_CONTEXT('part definition',#{app_ctx},'design')"
        ));
        let pd = self.emit(format!("PRODUCT_DEFINITION('design','',#{pdf},#{pdc})"));
        let pds = self.emit(format!("PRODUCT_DEFINITION_SHAPE('','',#{pd})"));
        let _sdr = self.emit(format!(
            "SHAPE_DEFINITION_REPRESENTATION(#{pds},#{shape_rep})"
        ));
        let _ = STEP_SCALE_UNIT;

        let mut out = String::new();
        let _ = writeln!(out, "ISO-10303-21;");
        let _ = writeln!(out, "HEADER;");
        let _ = writeln!(
            out,
            "FILE_DESCRIPTION(('Invntr pure-Rust AP214 solid B-rep'), '2;1');"
        );
        let _ = writeln!(
            out,
            "FILE_NAME('{part_name}.step','2026-01-01T00:00:00',('Invntr'),('Invntr'),'{part_name}','invntr cad_export','');"
        );
        let _ = writeln!(out, "FILE_SCHEMA(('AUTOMOTIVE_DESIGN {{ 1 0 10303 214 1 1 1 1 }}'));");
        let _ = writeln!(out, "ENDSEC;");
        let _ = writeln!(out, "DATA;");
        for line in self.lines {
            let _ = writeln!(out, "{line}");
        }
        let _ = writeln!(out, "ENDSEC;");
        let _ = writeln!(out, "END-ISO-10303-21;");
        out
    }
}

fn add_planar_extrusion_brep(
    sb: &mut StepBuilder,
    poly_ccw: &[[f64; 2]],
    z0: f64,
    z1: f64,
) -> Vec<usize> {
    let n = poly_ccw.len();
    let v_bot: Vec<usize> = poly_ccw.iter().map(|p| sb.vertex([p[0], p[1], z0])).collect();
    let v_top: Vec<usize> = poly_ccw.iter().map(|p| sb.vertex([p[0], p[1], z1])).collect();

    let e_bot: Vec<usize> = (0..n)
        .map(|i| {
            let j = (i + 1) % n;
            sb.edge_line(
                v_bot[i],
                v_bot[j],
                [poly_ccw[i][0], poly_ccw[i][1], z0],
                [poly_ccw[j][0], poly_ccw[j][1], z0],
            )
        })
        .collect();
    let e_top: Vec<usize> = (0..n)
        .map(|i| {
            let j = (i + 1) % n;
            sb.edge_line(
                v_top[i],
                v_top[j],
                [poly_ccw[i][0], poly_ccw[i][1], z1],
                [poly_ccw[j][0], poly_ccw[j][1], z1],
            )
        })
        .collect();
    let e_vert: Vec<usize> = (0..n)
        .map(|i| {
            sb.edge_line(
                v_bot[i],
                v_top[i],
                [poly_ccw[i][0], poly_ccw[i][1], z0],
                [poly_ccw[i][0], poly_ccw[i][1], z1],
            )
        })
        .collect();

    let mut faces = Vec::with_capacity(n + 2);
    // Bottom face (outward normal -Z, CW seen from +Z)
    let bot_loop: Vec<(usize, bool)> = (0..n).rev().map(|i| (e_bot[i], false)).collect();
    let x_dir = sub3([poly_ccw[1][0], poly_ccw[1][1], 0.0], [poly_ccw[0][0], poly_ccw[0][1], 0.0]);
    faces.push(sb.plane_face(&bot_loop, &[], [poly_ccw[0][0], poly_ccw[0][1], z0], [0.0, 0.0, -1.0], x_dir));

    // Top face (outward normal +Z, CCW seen from +Z)
    let top_loop: Vec<(usize, bool)> = (0..n).map(|i| (e_top[i], true)).collect();
    faces.push(sb.plane_face(&top_loop, &[], [poly_ccw[0][0], poly_ccw[0][1], z1], [0.0, 0.0, 1.0], x_dir));

    // Side faces (outward normal right of CCW edge)
    for i in 0..n {
        let j = (i + 1) % n;
        let dx = poly_ccw[j][0] - poly_ccw[i][0];
        let dy = poly_ccw[j][1] - poly_ccw[i][1];
        let side_loop = [
            (e_bot[i], true),
            (e_vert[j], true),
            (e_top[i], false),
            (e_vert[i], false),
        ];
        faces.push(sb.plane_face(
            &side_loop,
            &[],
            [poly_ccw[i][0], poly_ccw[i][1], z0],
            [dy, -dx, 0.0],
            [dx, dy, 0.0],
        ));
    }
    faces
}

fn add_cylinder_brep(sb: &mut StepBuilder, ri: f64, ro: f64, z0: f64, z1: f64) -> Vec<usize> {
    let vo_b0 = sb.vertex([ro, 0.0, z0]);
    let vo_b1 = sb.vertex([-ro, 0.0, z0]);
    let vo_t0 = sb.vertex([ro, 0.0, z1]);
    let vo_t1 = sb.vertex([-ro, 0.0, z1]);

    let eo_b0 = sb.edge_circle(vo_b0, vo_b1, [0.0, 0.0, z0], ro);
    let eo_b1 = sb.edge_circle(vo_b1, vo_b0, [0.0, 0.0, z0], ro);
    let eo_t0 = sb.edge_circle(vo_t0, vo_t1, [0.0, 0.0, z1], ro);
    let eo_t1 = sb.edge_circle(vo_t1, vo_t0, [0.0, 0.0, z1], ro);
    let eo_v0 = sb.edge_line(vo_b0, vo_t0, [ro, 0.0, z0], [ro, 0.0, z1]);
    let eo_v1 = sb.edge_line(vo_b1, vo_t1, [-ro, 0.0, z0], [-ro, 0.0, z1]);

    let mut faces = Vec::new();
    let bot_outer = [(eo_b1, false), (eo_b0, false)];
    let top_outer = [(eo_t0, true), (eo_t1, true)];

    if ri > 0.0 {
        let vi_b0 = sb.vertex([ri, 0.0, z0]);
        let vi_b1 = sb.vertex([-ri, 0.0, z0]);
        let vi_t0 = sb.vertex([ri, 0.0, z1]);
        let vi_t1 = sb.vertex([-ri, 0.0, z1]);

        let ei_b0 = sb.edge_circle(vi_b0, vi_b1, [0.0, 0.0, z0], ri);
        let ei_b1 = sb.edge_circle(vi_b1, vi_b0, [0.0, 0.0, z0], ri);
        let ei_t0 = sb.edge_circle(vi_t0, vi_t1, [0.0, 0.0, z1], ri);
        let ei_t1 = sb.edge_circle(vi_t1, vi_t0, [0.0, 0.0, z1], ri);
        let ei_v0 = sb.edge_line(vi_b0, vi_t0, [ri, 0.0, z0], [ri, 0.0, z1]);
        let ei_v1 = sb.edge_line(vi_b1, vi_t1, [-ri, 0.0, z0], [-ri, 0.0, z1]);

        faces.push(sb.plane_face(
            &bot_outer,
            &[vec![(ei_b0, true), (ei_b1, true)]],
            [0.0, 0.0, z0],
            [0.0, 0.0, -1.0],
            [1.0, 0.0, 0.0],
        ));
        faces.push(sb.plane_face(
            &top_outer,
            &[vec![(ei_t1, false), (ei_t0, false)]],
            [0.0, 0.0, z1],
            [0.0, 0.0, 1.0],
            [1.0, 0.0, 0.0],
        ));
        faces.push(sb.cyl_face(
            &[(ei_b0, false), (ei_v0, true), (ei_t0, true), (ei_v1, false)],
            [0.0, 0.0, z0],
            ri,
            false,
        ));
        faces.push(sb.cyl_face(
            &[(ei_b1, false), (ei_v1, true), (ei_t1, true), (ei_v0, false)],
            [0.0, 0.0, z0],
            ri,
            false,
        ));
    } else {
        faces.push(sb.plane_face(
            &bot_outer,
            &[],
            [0.0, 0.0, z0],
            [0.0, 0.0, -1.0],
            [1.0, 0.0, 0.0],
        ));
        faces.push(sb.plane_face(
            &top_outer,
            &[],
            [0.0, 0.0, z1],
            [0.0, 0.0, 1.0],
            [1.0, 0.0, 0.0],
        ));
    }

    faces.push(sb.cyl_face(
        &[(eo_b0, true), (eo_v1, true), (eo_t0, false), (eo_v0, false)],
        [0.0, 0.0, z0],
        ro,
        true,
    ));
    faces.push(sb.cyl_face(
        &[(eo_b1, true), (eo_v0, true), (eo_t1, false), (eo_v1, false)],
        [0.0, 0.0, z0],
        ro,
        true,
    ));
    faces
}

// ---------------------------------------------------------------------------
// Polygon geometry & ear clipping
// ---------------------------------------------------------------------------

fn signed_area(pts: &[[f64; 2]]) -> f64 {
    let n = pts.len();
    let mut a = 0.0;
    for i in 0..n {
        let j = (i + 1) % n;
        a += pts[i][0] * pts[j][1] - pts[j][0] * pts[i][1];
    }
    0.5 * a
}

fn perimeter(pts: &[[f64; 2]]) -> f64 {
    let n = pts.len();
    (0..n)
        .map(|i| {
            let j = (i + 1) % n;
            (pts[j][0] - pts[i][0]).hypot(pts[j][1] - pts[i][1])
        })
        .sum()
}

fn point_in_tri(p: [f64; 2], a: [f64; 2], b: [f64; 2], c: [f64; 2]) -> bool {
    let c1 = (b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0]);
    let c2 = (c[0] - b[0]) * (p[1] - b[1]) - (c[1] - b[1]) * (p[0] - b[0]);
    let c3 = (a[0] - c[0]) * (p[1] - c[1]) - (a[1] - c[1]) * (p[0] - c[0]);
    c1 >= -1e-12 && c2 >= -1e-12 && c3 >= -1e-12
}

fn ear_clip(poly: &[[f64; 2]]) -> Result<Vec<[usize; 3]>, String> {
    let n = poly.len();
    if n < 3 {
        return Err("polygon needs at least 3 vertices".into());
    }
    let mut rem: Vec<usize> = (0..n).collect();
    let mut tris = Vec::with_capacity(n - 2);
    let mut guard = 0usize;
    while rem.len() > 3 {
        let m = rem.len();
        let mut clipped = false;
        for k in 0..m {
            let i0 = rem[(k + m - 1) % m];
            let i1 = rem[k];
            let i2 = rem[(k + 1) % m];
            let (a, b, c) = (poly[i0], poly[i1], poly[i2]);
            let cross = (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]);
            if cross <= 1e-12 {
                continue;
            }
            let any_inside = rem.iter().any(|&idx| {
                idx != i0 && idx != i1 && idx != i2 && point_in_tri(poly[idx], a, b, c)
            });
            if !any_inside {
                tris.push([i0, i1, i2]);
                rem.remove(k);
                clipped = true;
                break;
            }
        }
        if !clipped {
            return Err("polygon could not be triangulated cleanly; check for self-intersections or duplicate vertices".into());
        }
        guard += 1;
        if guard > n * n {
            return Err("triangulation exceeded iteration limit".into());
        }
    }
    tris.push([rem[0], rem[1], rem[2]]);
    Ok(tris)
}

// ---------------------------------------------------------------------------
// 3D Solid Mesh + STL / GLB / CalculiX .inp Writers
// ---------------------------------------------------------------------------

struct Mesh3D {
    nodes: Vec<[f64; 3]>,
    hexes: Vec<[usize; 8]>,
    wedges: Vec<[usize; 6]>,
    boundary_nodes: Vec<usize>,
    load_nodes: Vec<usize>,
    load_total_vec: [f64; 3],
}

fn structured_hex_mesh(
    bounds_min: [f64; 3],
    bounds_max: [f64; 3],
    nx: usize,
    ny: usize,
    nz: usize,
    clamp_mode: &str,
    tip_force: [f64; 3],
) -> Mesh3D {
    let mut nodes = Vec::with_capacity((nx + 1) * (ny + 1) * (nz + 1));
    let mut boundary_nodes = Vec::new();
    let mut load_nodes = Vec::new();
    let id = |ix: usize, iy: usize, iz: usize| (iz * (ny + 1) + iy) * (nx + 1) + ix;

    for iz in 0..=nz {
        let z = bounds_min[2] + (bounds_max[2] - bounds_min[2]) * (iz as f64 / nz as f64);
        for iy in 0..=ny {
            let y = bounds_min[1] + (bounds_max[1] - bounds_min[1]) * (iy as f64 / ny as f64);
            for ix in 0..=nx {
                let x = bounds_min[0] + (bounds_max[0] - bounds_min[0]) * (ix as f64 / nx as f64);
                let idx = nodes.len();
                nodes.push([x, y, z]);
                match clamp_mode {
                    "x0" if ix == 0 => boundary_nodes.push(idx),
                    "z0" if iz == 0 => boundary_nodes.push(idx),
                    _ => {}
                }
                match clamp_mode {
                    "x0" if ix == nx => load_nodes.push(idx),
                    "z0" if iz == nz => load_nodes.push(idx),
                    _ => {}
                }
            }
        }
    }

    let mut hexes = Vec::with_capacity(nx * ny * nz);
    for iz in 0..nz {
        for iy in 0..ny {
            for ix in 0..nx {
                let c = [
                    id(ix, iy, iz),
                    id(ix + 1, iy, iz),
                    id(ix + 1, iy + 1, iz),
                    id(ix, iy + 1, iz),
                    id(ix, iy, iz + 1),
                    id(ix + 1, iy, iz + 1),
                    id(ix + 1, iy + 1, iz + 1),
                    id(ix, iy + 1, iz + 1),
                ];
                let pts = c.map(|i| nodes[i]);
                if hex_det(&pts) <= 0.0 {
                    fail("internal error: degenerate hex jacobian", None);
                }
                hexes.push(c);
            }
        }
    }
    Mesh3D {
        nodes,
        hexes,
        wedges: Vec::new(),
        boundary_nodes,
        load_nodes,
        load_total_vec: tip_force,
    }
}

fn build_stl_and_scene(part_name: &str, surface_tris: &[[[f64; 3]; 3]]) -> (String, Vec<u8>, usize, f64) {
    let mut stl = String::with_capacity(surface_tris.len() * 190 + 64);
    let _ = writeln!(stl, "solid {part_name}");
    let mut smesh = SceneMesh::new(part_name);
    smesh.finish = Some(Finish {
        metallic: 0.45,
        roughness: 0.35,
    });
    let mut min_pt = [f64::INFINITY; 3];
    let mut max_pt = [f64::NEG_INFINITY; 3];
    let mut vol6 = 0.0_f64;

    for t in surface_tris {
        let [a, b, c] = *t;
        let n = norm3(cross3(sub3(b, a), sub3(c, a)));
        vol6 += dot3(a, cross3(b, c));
        for p in [a, b, c] {
            for k in 0..3 {
                min_pt[k] = min_pt[k].min(p[k]);
                max_pt[k] = max_pt[k].max(p[k]);
            }
        }
        let _ = writeln!(stl, "  facet normal {:.9e} {:.9e} {:.9e}", n[0], n[1], n[2]);
        let _ = writeln!(stl, "    outer loop");
        for p in [a, b, c] {
            let _ = writeln!(stl, "      vertex {:.9e} {:.9e} {:.9e}", p[0], p[1], p[2]);
        }
        let _ = writeln!(stl, "    endloop");
        let _ = writeln!(stl, "  endfacet");
        smesh.tri([f32_pt(a), f32_pt(b), f32_pt(c)], [STEEL_COLOR; 3]);
    }
    let _ = writeln!(stl, "endsolid {part_name}");

    let mut scene = Scene::new(part_name, "mm");
    scene.meshes.push(smesh);
    scene.lines.push(Lines {
        name: format!("{part_name} axes"),
        positions: vec![],
        color: LINE_COLOR,
    });
    let glb = scene
        .to_glb()
        .unwrap_or_else(|e| fail(&format!("glb serialization failed: {e}"), None));
    (stl, glb, surface_tris.len(), vol6 / 6.0)
}

fn push_quad(tris: &mut Vec<[[f64; 3]; 3]>, p0: [f64; 3], p1: [f64; 3], p2: [f64; 3], p3: [f64; 3]) {
    tris.push([p0, p1, p2]);
    tris.push([p0, p2, p3]);
}

fn box_surface_tris(bounds_min: [f64; 3], bounds_max: [f64; 3]) -> Vec<[[f64; 3]; 3]> {
    let [x0, y0, z0] = bounds_min;
    let [x1, y1, z1] = bounds_max;
    let p000 = [x0, y0, z0];
    let p100 = [x1, y0, z0];
    let p110 = [x1, y1, z0];
    let p010 = [x0, y1, z0];
    let p001 = [x0, y0, z1];
    let p101 = [x1, y0, z1];
    let p111 = [x1, y1, z1];
    let p011 = [x0, y1, z1];
    let mut tris = Vec::with_capacity(12);
    push_quad(&mut tris, p000, p010, p110, p100); // -Z
    push_quad(&mut tris, p001, p101, p111, p011); // +Z
    push_quad(&mut tris, p000, p100, p101, p001); // -Y
    push_quad(&mut tris, p110, p010, p011, p111); // +Y
    push_quad(&mut tris, p010, p000, p001, p011); // -X
    push_quad(&mut tris, p100, p110, p111, p101); // +X
    tris
}

fn render_calculix_3d_inp(name: &str, m: &Mesh3D, e_mpa: f64, nu: f64) -> String {
    let mut s = String::new();
    let _ = writeln!(s, "*HEADING");
    let _ = writeln!(s, "{name} (3D solid deck, exported by Invntr cad_export)");
    let _ = writeln!(s, "*NODE, NSET=NALL");
    for (i, p) in m.nodes.iter().enumerate() {
        let _ = writeln!(s, "{}, {:.12e}, {:.12e}, {:.12e}", i + 1, p[0], p[1], p[2]);
    }
    let mut next_eid = 1usize;
    if !m.hexes.is_empty() {
        let _ = writeln!(s, "*ELEMENT, TYPE=C3D8, ELSET=EALL");
        for h in &m.hexes {
            let _ = writeln!(
                s,
                "{next_eid}, {}, {}, {}, {}, {}, {}, {}, {}",
                h[0] + 1,
                h[1] + 1,
                h[2] + 1,
                h[3] + 1,
                h[4] + 1,
                h[5] + 1,
                h[6] + 1,
                h[7] + 1
            );
            next_eid += 1;
        }
    }
    if !m.wedges.is_empty() {
        let _ = writeln!(s, "*ELEMENT, TYPE=C3D6, ELSET=EALL");
        for w in &m.wedges {
            let _ = writeln!(
                s,
                "{next_eid}, {}, {}, {}, {}, {}, {}",
                w[0] + 1,
                w[1] + 1,
                w[2] + 1,
                w[3] + 1,
                w[4] + 1,
                w[5] + 1
            );
            next_eid += 1;
        }
    }
    let _ = writeln!(s, "*MATERIAL, NAME=STEEL");
    let _ = writeln!(s, "*ELASTIC");
    let _ = writeln!(s, "{e_mpa:.12e}, {nu:.12e}");
    let _ = writeln!(s, "*SOLID SECTION, ELSET=EALL, MATERIAL=STEEL");
    let _ = writeln!(s, "*STEP");
    let _ = writeln!(s, "*STATIC");
    if !m.boundary_nodes.is_empty() {
        let _ = writeln!(s, "*BOUNDARY");
        for &nid in &m.boundary_nodes {
            let _ = writeln!(s, "{}, 1, 3, 0.0", nid + 1);
        }
    }
    let total_mag = m.load_total_vec[0].abs() + m.load_total_vec[1].abs() + m.load_total_vec[2].abs();
    if !m.load_nodes.is_empty() && total_mag > 0.0 {
        let _ = writeln!(s, "*CLOAD");
        let inv = 1.0 / m.load_nodes.len() as f64;
        for &nid in &m.load_nodes {
            for (comp, &fv) in m.load_total_vec.iter().enumerate() {
                if fv.abs() > 0.0 {
                    let _ = writeln!(s, "{}, {}, {:.12e}", nid + 1, comp + 1, fv * inv);
                }
            }
        }
    }
    let _ = writeln!(s, "*NODE FILE");
    let _ = writeln!(s, "U, RF");
    let _ = writeln!(s, "*EL FILE");
    let _ = writeln!(s, "S, E");
    let _ = writeln!(s, "*END STEP");
    s
}

fn require_pos(req: &Request, key: &str, name: &str) -> f64 {
    let v = req
        .f64(key)
        .unwrap_or_else(|| fail(&format!("{key} is required for shape '{name}'"), None));
    if !v.is_finite() || v <= 0.0 {
        fail(&format!("{key} must be finite and > 0, got {v}"), None);
    }
    v
}

fn main() {
    let req = Request::read();
    let shape = req.str("shape").unwrap_or("box");
    let div = req
        .inputs
        .get("mesh_divisions")
        .and_then(Value::as_u64)
        .unwrap_or(16);
    if !(2..=64).contains(&div) {
        fail("mesh_divisions must be between 2 and 64", None);
    }
    let div = div as usize;
    let e_mpa = req.f64("material_E_MPa").unwrap_or(200_000.0);
    let nu = req.f64("material_nu").unwrap_or(0.30);
    if !e_mpa.is_finite() || e_mpa <= 0.0 || !nu.is_finite() || nu <= -1.0 || nu >= 0.5 {
        fail("invalid elastic material constants (require E > 0, -1 < nu < 0.5)", None);
    }

    let mut sb = StepBuilder::new();
    let faces: Vec<usize>;
    let surface_tris: Vec<[[f64; 3]; 3]>;
    let mesh3d: Mesh3D;
    let volume_mm3: f64;
    let surface_area_mm2: f64;
    let bounds_min: [f64; 3];
    let bounds_max: [f64; 3];
    let mut extra = serde_json::Map::new();
    let elem_type: &str;

    match shape {
        "box" => {
            let lx = require_pos(&req, "lx_mm", "box");
            let ly = require_pos(&req, "ly_mm", "box");
            let lz = require_pos(&req, "lz_mm", "box");
            let top_p = req.f64("top_pressure_MPa").unwrap_or(0.0);
            volume_mm3 = lx * ly * lz;
            surface_area_mm2 = 2.0 * (lx * ly + ly * lz + lz * lx);
            bounds_min = [0.0, 0.0, 0.0];
            bounds_max = [lx, ly, lz];
            let poly = [[0.0, 0.0], [lx, 0.0], [lx, ly], [0.0, ly]];
            faces = add_planar_extrusion_brep(&mut sb, &poly, 0.0, lz);
            surface_tris = box_surface_tris(bounds_min, bounds_max);
            let clamp = if req.bool("clamp_z0").unwrap_or(true) { "z0" } else { "none" };
            mesh3d = structured_hex_mesh(
                bounds_min,
                bounds_max,
                div.clamp(2, 24),
                (div / 2).max(2),
                (div / 2).max(2),
                clamp,
                [0.0, 0.0, -top_p * lx * ly],
            );
            elem_type = "C3D8";
        }
        "beam" => {
            let length = require_pos(&req, "length_mm", "beam");
            let width = require_pos(&req, "width_mm", "beam");
            let height = require_pos(&req, "height_mm", "beam");
            let tip_fz = req.f64("tip_force_z_N").unwrap_or(0.0);
            let iy = width * height.powi(3) / 12.0;
            extra.insert("second_moment_Iy_mm4".into(), json!(iy));
            volume_mm3 = length * width * height;
            surface_area_mm2 = 2.0 * (length * width + width * height + height * length);
            bounds_min = [0.0, -0.5 * width, -0.5 * height];
            bounds_max = [length, 0.5 * width, 0.5 * height];
            let poly = [
                [0.0, -0.5 * width],
                [length, -0.5 * width],
                [length, 0.5 * width],
                [0.0, 0.5 * width],
            ];
            faces = add_planar_extrusion_brep(&mut sb, &poly, -0.5 * height, 0.5 * height);
            surface_tris = box_surface_tris(bounds_min, bounds_max);
            let clamp = if req.bool("clamp_x0").unwrap_or(true) { "x0" } else { "none" };
            mesh3d = structured_hex_mesh(
                bounds_min,
                bounds_max,
                div.max(4),
                (div / 4).max(2),
                (div / 4).max(2),
                clamp,
                [0.0, 0.0, tip_fz],
            );
            elem_type = "C3D8";
        }
        "cylinder" => {
            let ro = require_pos(&req, "outer_radius_mm", "cylinder");
            let ri = req.f64("inner_radius_mm").unwrap_or(0.0);
            if !ri.is_finite() || ri < 0.0 || ri >= ro {
                fail(
                    &format!("cylinder requires 0 <= inner_radius_mm < outer_radius_mm (got ri={ri}, ro={ro})"),
                    None,
                );
            }
            let h = require_pos(&req, "height_mm", "cylinder");
            let top_p = req.f64("top_pressure_MPa").unwrap_or(0.0);
            let area_end = PI * (ro * ro - ri * ri);
            volume_mm3 = area_end * h;
            surface_area_mm2 = 2.0 * area_end + 2.0 * PI * (ro + ri) * h;
            bounds_min = [-ro, -ro, 0.0];
            bounds_max = [ro, ro, h];
            faces = add_cylinder_brep(&mut sb, ri, ro, 0.0, h);

            let n_circ = (div * 4).clamp(16, 128);
            let nr = (div / 4).max(2);
            let nz = (div / 2).max(2);
            let ring_pts = |r: f64, z: f64| -> Vec<[f64; 3]> {
                (0..n_circ)
                    .map(|k| {
                        let th = 2.0 * PI * (k as f64) / (n_circ as f64);
                        [r * th.cos(), r * th.sin(), z]
                    })
                    .collect()
            };

            let mut tris = Vec::new();
            let ob = ring_pts(ro, 0.0);
            let ot = ring_pts(ro, h);
            if ri > 0.0 {
                let ib = ring_pts(ri, 0.0);
                let it = ring_pts(ri, h);
                for k in 0..n_circ {
                    let kn = (k + 1) % n_circ;
                    push_quad(&mut tris, ob[k], ib[k], ib[kn], ob[kn]); // -Z
                    push_quad(&mut tris, it[k], ot[k], ot[kn], it[kn]); // +Z
                    push_quad(&mut tris, ob[k], ob[kn], ot[kn], ot[k]); // outer
                    push_quad(&mut tris, ib[kn], ib[k], it[k], it[kn]); // inner
                }
            } else {
                let c0 = [0.0, 0.0, 0.0];
                let c1 = [0.0, 0.0, h];
                for k in 0..n_circ {
                    let kn = (k + 1) % n_circ;
                    tris.push([c0, ob[kn], ob[k]]);
                    tris.push([c1, ot[k], ot[kn]]);
                    push_quad(&mut tris, ob[k], ob[kn], ot[kn], ot[k]);
                }
            }
            surface_tris = tris;

            // Build solid FEA mesh (hollow = C3D8 rings; solid = C3D6 core wedges + C3D8 rings)
            let mut nodes = Vec::new();
            let mut hexes = Vec::new();
            let mut wedges = Vec::new();
            let mut boundary_nodes = Vec::new();
            let mut load_nodes = Vec::new();
            let clamp = req.bool("clamp_z0").unwrap_or(true);

            if ri > 0.0 {
                let ring_node = |iz: usize, ir: usize, ic: usize| iz * (nr + 1) * n_circ + ir * n_circ + (ic % n_circ);
                for iz in 0..=nz {
                    let z = h * (iz as f64 / nz as f64);
                    for ir in 0..=nr {
                        let r = ri + (ro - ri) * (ir as f64 / nr as f64);
                        for ic in 0..n_circ {
                            let th = 2.0 * PI * (ic as f64) / (n_circ as f64);
                            let idx = nodes.len();
                            nodes.push([r * th.cos(), r * th.sin(), z]);
                            if clamp && iz == 0 {
                                boundary_nodes.push(idx);
                            }
                            if iz == nz {
                                load_nodes.push(idx);
                            }
                        }
                    }
                }
                for iz in 0..nz {
                    for ir in 0..nr {
                        for ic in 0..n_circ {
                            let c = [
                                ring_node(iz, ir, ic),
                                ring_node(iz, ir + 1, ic),
                                ring_node(iz, ir + 1, ic + 1),
                                ring_node(iz, ir, ic + 1),
                                ring_node(iz + 1, ir, ic),
                                ring_node(iz + 1, ir + 1, ic),
                                ring_node(iz + 1, ir + 1, ic + 1),
                                ring_node(iz + 1, ir, ic + 1),
                            ];
                            if hex_det(&c.map(|i| nodes[i])) <= 0.0 {
                                fail("internal error: degenerate tube hex", None);
                            }
                            hexes.push(c);
                        }
                    }
                }
                elem_type = "C3D8";
            } else {
                let stride = 1 + nr * n_circ;
                let center_node = |iz: usize| iz * stride;
                let ring_node = |iz: usize, ir_1based: usize, ic: usize| {
                    iz * stride + 1 + (ir_1based - 1) * n_circ + (ic % n_circ)
                };
                for iz in 0..=nz {
                    let z = h * (iz as f64 / nz as f64);
                    let c_idx = nodes.len();
                    nodes.push([0.0, 0.0, z]);
                    if clamp && iz == 0 {
                        boundary_nodes.push(c_idx);
                    }
                    if iz == nz {
                        load_nodes.push(c_idx);
                    }
                    for ir in 1..=nr {
                        let r = ro * (ir as f64 / nr as f64);
                        for ic in 0..n_circ {
                            let th = 2.0 * PI * (ic as f64) / (n_circ as f64);
                            let idx = nodes.len();
                            nodes.push([r * th.cos(), r * th.sin(), z]);
                            if clamp && iz == 0 {
                                boundary_nodes.push(idx);
                            }
                            if iz == nz {
                                load_nodes.push(idx);
                            }
                        }
                    }
                }
                for iz in 0..nz {
                    for ic in 0..n_circ {
                        let w = [
                            center_node(iz),
                            ring_node(iz, 1, ic),
                            ring_node(iz, 1, ic + 1),
                            center_node(iz + 1),
                            ring_node(iz + 1, 1, ic),
                            ring_node(iz + 1, 1, ic + 1),
                        ];
                        if wedge_det(&w.map(|i| nodes[i])) <= 0.0 {
                            fail("internal error: degenerate cylinder core wedge", None);
                        }
                        wedges.push(w);
                    }
                    for ir in 1..nr {
                        for ic in 0..n_circ {
                            let c = [
                                ring_node(iz, ir, ic),
                                ring_node(iz, ir + 1, ic),
                                ring_node(iz, ir + 1, ic + 1),
                                ring_node(iz, ir, ic + 1),
                                ring_node(iz + 1, ir, ic),
                                ring_node(iz + 1, ir + 1, ic),
                                ring_node(iz + 1, ir + 1, ic + 1),
                                ring_node(iz + 1, ir, ic + 1),
                            ];
                            if hex_det(&c.map(|i| nodes[i])) <= 0.0 {
                                fail("internal error: degenerate cylinder hex", None);
                            }
                            hexes.push(c);
                        }
                    }
                }
                elem_type = "C3D8+C3D6";
            }

            mesh3d = Mesh3D {
                nodes,
                hexes,
                wedges,
                boundary_nodes,
                load_nodes,
                load_total_vec: [0.0, 0.0, -top_p * area_end],
            };
        }
        "extrude" => {
            let thickness = require_pos(&req, "thickness_mm", "extrude");
            let raw_loop = req
                .inputs
                .get("loop")
                .and_then(Value::as_array)
                .unwrap_or_else(|| fail("extrude requires a 'loop' array of [x, y] points", None));
            let mut poly: Vec<[f64; 2]> = raw_loop
                .iter()
                .map(|pt| {
                    let a = pt
                        .as_array()
                        .unwrap_or_else(|| fail("each point in 'loop' must be [x, y]", None));
                    let x = a.first().and_then(Value::as_f64).unwrap_or(f64::NAN);
                    let y = a.get(1).and_then(Value::as_f64).unwrap_or(f64::NAN);
                    if !x.is_finite() || !y.is_finite() {
                        fail("non-finite coordinate in 'loop'", None);
                    }
                    [x, y]
                })
                .collect();
            if poly.len() < 3 {
                fail("'loop' needs at least 3 vertices", None);
            }
            let sa = signed_area(&poly);
            if sa.abs() <= 1e-12 {
                fail("'loop' encloses zero area", None);
            }
            if sa < 0.0 {
                poly.reverse();
            }
            let area_2d = sa.abs();
            let perim = perimeter(&poly);
            let tris_2d = ear_clip(&poly).unwrap_or_else(|e| fail(&e, None));

            extra.insert("area_2d_mm2".into(), json!(area_2d));
            volume_mm3 = area_2d * thickness;
            surface_area_mm2 = 2.0 * area_2d + perim * thickness;

            let (mut x0, mut y0, mut x1, mut y1) = (f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY);
            for p in &poly {
                x0 = x0.min(p[0]);
                y0 = y0.min(p[1]);
                x1 = x1.max(p[0]);
                y1 = y1.max(p[1]);
            }
            bounds_min = [x0, y0, 0.0];
            bounds_max = [x1, y1, thickness];
            faces = add_planar_extrusion_brep(&mut sb, &poly, 0.0, thickness);

            let n_poly = poly.len();
            let mut tris = Vec::new();
            for &[a, b, c] in &tris_2d {
                let (pa, pb, pc) = (poly[a], poly[b], poly[c]);
                tris.push([[pa[0], pa[1], 0.0], [pc[0], pc[1], 0.0], [pb[0], pb[1], 0.0]]);
                tris.push([[pa[0], pa[1], thickness], [pb[0], pb[1], thickness], [pc[0], pc[1], thickness]]);
            }
            for i in 0..n_poly {
                let j = (i + 1) % n_poly;
                push_quad(
                    &mut tris,
                    [poly[i][0], poly[i][1], 0.0],
                    [poly[j][0], poly[j][1], 0.0],
                    [poly[j][0], poly[j][1], thickness],
                    [poly[i][0], poly[i][1], thickness],
                );
            }
            surface_tris = tris;

            let nz = (div / 2).max(2);
            let clamp = req.bool("clamp_z0").unwrap_or(true);
            let top_p = req.f64("top_pressure_MPa").unwrap_or(0.0);
            let mut nodes = Vec::with_capacity((nz + 1) * n_poly);
            let mut boundary_nodes = Vec::new();
            let mut load_nodes = Vec::new();
            for iz in 0..=nz {
                let z = thickness * (iz as f64 / nz as f64);
                for p in &poly {
                    let idx = nodes.len();
                    nodes.push([p[0], p[1], z]);
                    if clamp && iz == 0 {
                        boundary_nodes.push(idx);
                    }
                    if iz == nz {
                        load_nodes.push(idx);
                    }
                }
            }
            let mut wedges = Vec::with_capacity(nz * tris_2d.len());
            for iz in 0..nz {
                for &[a, b, c] in &tris_2d {
                    let w = [
                        iz * n_poly + a,
                        iz * n_poly + b,
                        iz * n_poly + c,
                        (iz + 1) * n_poly + a,
                        (iz + 1) * n_poly + b,
                        (iz + 1) * n_poly + c,
                    ];
                    if wedge_det(&w.map(|i| nodes[i])) <= 0.0 {
                        fail("internal error: degenerate extrusion wedge", None);
                    }
                    wedges.push(w);
                }
            }
            mesh3d = Mesh3D {
                nodes,
                hexes: Vec::new(),
                wedges,
                boundary_nodes,
                load_nodes,
                load_total_vec: [0.0, 0.0, -top_p * area_2d],
            };
            elem_type = "C3D6";
        }
        other => fail(
            &format!("unsupported shape '{other}'"),
            Some("use box, beam, cylinder, or extrude"),
        ),
    }

    let step_faces = faces.len();
    let step_edges = sb.edge_uses.len();
    let step_edge_uses_balanced = sb.all_edges_balanced();
    if !step_edge_uses_balanced {
        fail("internal B-rep invariant failed: unbalanced STEP edge uses", None);
    }

    let raw_name = req.str("name").unwrap_or("invntr_part");
    let part_name: String = raw_name
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '_' || c == '-' { c } else { '_' })
        .collect();
    let part_name = if part_name.is_empty() { "invntr_part" } else { part_name.as_str() };
    let step_text = sb.finish_document(part_name, &faces);
    let inp_text = render_calculix_3d_inp(part_name, &mesh3d, e_mpa, nu);
    let (stl_text, glb_bytes, stl_triangles, mesh_volume_mm3) = build_stl_and_scene(part_name, &surface_tris);

    std::fs::write(out("model.step"), &step_text).unwrap();
    std::fs::write(out("model.inp"), &inp_text).unwrap();
    std::fs::write(out("model.stl"), &stl_text).unwrap();
    std::fs::write(out("scene.glb"), &glb_bytes).unwrap();

    let mut out_val = json!({
        "shape": shape,
        "volume_mm3": volume_mm3,
        "mesh_volume_mm3": mesh_volume_mm3,
        "surface_area_mm2": surface_area_mm2,
        "bounds_min_mm": bounds_min,
        "bounds_max_mm": bounds_max,
        "watertight": step_edge_uses_balanced && mesh_volume_mm3 > 0.0,
        "step": {
            "file": "model.step",
            "schema": "AP214",
            "faces": step_faces,
            "edges": step_edges,
            "edges_balanced": step_edge_uses_balanced
        },
        "inp": {
            "file": "model.inp",
            "element_type": elem_type,
            "nodes": mesh3d.nodes.len(),
            "elements": mesh3d.hexes.len() + mesh3d.wedges.len()
        },
        "stl": {
            "file": "model.stl",
            "triangles": stl_triangles
        },
        "scene": {
            "file": "scene.glb",
            "triangles": stl_triangles
        }
    });
    if let Some(obj) = out_val.as_object_mut() {
        for (k, v) in extra {
            obj.insert(k, v);
        }
    }
    done(out_val);
}
