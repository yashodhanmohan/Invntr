//! Crystallographic space-group symmetry operations and Wyckoff orbit expansion.
//!
//! Built-in space groups are generated deterministically from exact International Tables for
//! Crystallography Vol. A generators using integer arithmetic modulo 12 for fractional
//! translations (exact for 1/2, 1/3, 2/3, 1/4, 3/4, 1/6, 5/6), eliminating hand-typed
//! 192-element tables and floating-point closure drift.

use std::collections::BTreeSet;

/// General fractional affine symmetry operation x' = R x + t (mod 1).
#[derive(Clone, Copy, Debug)]
pub struct SymOp {
    pub r: [[i32; 3]; 3],
    pub t: [f64; 3],
}

/// Crystal system metric constraints associated with a built-in space-group preset.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CrystalSystem {
    Triclinic,
    MonoclinicB,
    Orthorhombic,
    Tetragonal,
    TrigonalHex,
    Hexagonal,
    Cubic,
}

/// Exact rational affine operation with translations in units of 1/12 (mod 12).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct RatOp {
    r: [[i32; 3]; 3],
    t12: [i32; 3],
}

impl RatOp {
    const fn identity() -> Self {
        RatOp {
            r: [[1, 0, 0], [0, 1, 0], [0, 0, 1]],
            t12: [0, 0, 0],
        }
    }

    fn compose(self, other: Self) -> Self {
        let mut r = [[0i32; 3]; 3];
        let mut t12 = [0i32; 3];
        for i in 0..3 {
            for j in 0..3 {
                r[i][j] = self.r[i][0] * other.r[0][j]
                    + self.r[i][1] * other.r[1][j]
                    + self.r[i][2] * other.r[2][j];
            }
            let sum = self.r[i][0] * other.t12[0]
                + self.r[i][1] * other.t12[1]
                + self.r[i][2] * other.t12[2]
                + self.t12[i];
            t12[i] = sum.rem_euclid(12);
        }
        RatOp { r, t12 }
    }

    fn to_sym_op(self) -> SymOp {
        SymOp {
            r: self.r,
            t: [
                self.t12[0] as f64 / 12.0,
                self.t12[1] as f64 / 12.0,
                self.t12[2] as f64 / 12.0,
            ],
        }
    }
}

/// Generate the finite space-group closure from exact rational generators.
fn generate_closure(generators: &[RatOp]) -> Vec<SymOp> {
    let mut set = BTreeSet::new();
    let mut queue = vec![RatOp::identity()];
    set.insert(RatOp::identity());
    let mut idx = 0;
    while idx < queue.len() {
        let cur = queue[idx];
        idx += 1;
        for &g in generators {
            let next = cur.compose(g);
            if set.insert(next) {
                queue.push(next);
            }
            let next_l = g.compose(cur);
            if set.insert(next_l) {
                queue.push(next_l);
            }
        }
    }
    set.into_iter().map(RatOp::to_sym_op).collect()
}

/// Built-in space-group preset definition (operations + crystal system).
pub fn space_group_preset(name: &str) -> Result<(Vec<SymOp>, CrystalSystem), String> {
    // Common centering translations (units of 1/12)
    let c_center = RatOp { r: [[1, 0, 0], [0, 1, 0], [0, 0, 1]], t12: [6, 6, 0] };
    let i_center = RatOp { r: [[1, 0, 0], [0, 1, 0], [0, 0, 1]], t12: [6, 6, 6] };
    let f_center_1 = RatOp { r: [[1, 0, 0], [0, 1, 0], [0, 0, 1]], t12: [0, 6, 6] };
    let f_center_2 = RatOp { r: [[1, 0, 0], [0, 1, 0], [0, 0, 1]], t12: [6, 0, 6] };
    let r_obverse = RatOp { r: [[1, 0, 0], [0, 1, 0], [0, 0, 1]], t12: [8, 4, 4] };

    // Common point-group generators
    let inv = RatOp { r: [[-1, 0, 0], [0, -1, 0], [0, 0, -1]], t12: [0, 0, 0] };
    let rot3_cub = RatOp { r: [[0, 0, 1], [1, 0, 0], [0, 1, 0]], t12: [0, 0, 0] }; // (z, x, y)
    let rot4_z = RatOp { r: [[0, -1, 0], [1, 0, 0], [0, 0, 1]], t12: [0, 0, 0] }; // (-y, x, z)
    let rot2_x = RatOp { r: [[1, 0, 0], [0, -1, 0], [0, 0, -1]], t12: [0, 0, 0] }; // (x, -y, -z)
    let rot2_y = RatOp { r: [[-1, 0, 0], [0, 1, 0], [0, 0, -1]], t12: [0, 0, 0] }; // (-x, y, -z)
    let rot2_z = RatOp { r: [[-1, 0, 0], [0, -1, 0], [0, 0, 1]], t12: [0, 0, 0] }; // (-x, -y, z)
    let rot3_hex = RatOp { r: [[0, -1, 0], [1, -1, 0], [0, 0, 1]], t12: [0, 0, 0] }; // (-y, x-y, z)
    let rot6_hex = RatOp { r: [[1, -1, 0], [1, 0, 0], [0, 0, 1]], t12: [0, 0, 0] }; // (x-y, x, z)
    let rot6_3_hex = RatOp { r: [[1, -1, 0], [1, 0, 0], [0, 0, 1]], t12: [0, 0, 6] }; // (x-y, x, z+1/2)
    let rot2_hex_diag = RatOp { r: [[0, 1, 0], [1, 0, 0], [0, 0, -1]], t12: [0, 0, 0] }; // (y, x, -z)
    let mirror_hex_c = RatOp { r: [[0, -1, 0], [-1, 0, 0], [0, 0, 1]], t12: [0, 0, 6] }; // (-y, -x, z+1/2)

    let (gens, sys): (Vec<RatOp>, CrystalSystem) = match name {
        // No. 1: P1 (order 1)
        "P1" => (vec![], CrystalSystem::Triclinic),
        // No. 2: P-1 (order 2)
        "P-1" => (vec![inv], CrystalSystem::Triclinic),
        // No. 14: P2_1/c, unique axis b (order 4)
        "P2_1/c" => (
            vec![
                RatOp { r: [[-1, 0, 0], [0, 1, 0], [0, 0, -1]], t12: [0, 6, 6] }, // (-x, y+1/2, -z+1/2)
                inv,
            ],
            CrystalSystem::MonoclinicB,
        ),
        // No. 12: C2/m, unique axis b (order 8)
        "C2/m" => (vec![rot2_y, inv, c_center], CrystalSystem::MonoclinicB),
        // No. 62: Pnma (order 8)
        "Pnma" => (
            vec![
                RatOp { r: [[1, 0, 0], [0, -1, 0], [0, 0, -1]], t12: [6, 6, 6] }, // (x+1/2, -y+1/2, -z+1/2)
                RatOp { r: [[-1, 0, 0], [0, 1, 0], [0, 0, -1]], t12: [0, 6, 0] }, // (-x, y+1/2, -z)
                inv,
            ],
            CrystalSystem::Orthorhombic,
        ),
        // No. 63: Cmcm (order 16)
        "Cmcm" => (
            vec![
                RatOp { r: [[-1, 0, 0], [0, -1, 0], [0, 0, 1]], t12: [0, 0, 6] }, // (-x, -y, z+1/2)
                rot2_x,
                inv,
                c_center,
            ],
            CrystalSystem::Orthorhombic,
        ),
        // No. 123: P4/mmm (order 16)
        "P4/mmm" => (vec![rot4_z, rot2_x, inv], CrystalSystem::Tetragonal),
        // No. 139: I4/mmm (order 32)
        "I4/mmm" => (vec![rot4_z, rot2_x, inv, i_center], CrystalSystem::Tetragonal),
        // No. 141: I4_1/amd origin choice 2 (inversion at origin, order 32)
        "I4_1/amd:2" => (
            vec![
                RatOp { r: [[0, -1, 0], [1, 0, 0], [0, 0, 1]], t12: [3, 9, 3] }, // (-y+1/4, x+3/4, z+1/4)
                RatOp { r: [[-1, 0, 0], [0, 1, 0], [0, 0, -1]], t12: [0, 6, 0] }, // (-x, y+1/2, -z)
                inv,
                i_center,
            ],
            CrystalSystem::Tetragonal,
        ),
        // No. 164: P-3m1 (order 12)
        "P-3m1" => (vec![rot3_hex, rot2_hex_diag, inv], CrystalSystem::TrigonalHex),
        // No. 167: R-3c hexagonal obverse axes (order 36)
        "R-3c" => (vec![rot3_hex, inv, mirror_hex_c, r_obverse], CrystalSystem::TrigonalHex),
        // No. 191: P6/mmm (order 24)
        "P6/mmm" => (vec![rot6_hex, rot2_hex_diag, inv], CrystalSystem::Hexagonal),
        // No. 194: P6_3/mmc (order 24)
        "P6_3/mmc" => (vec![rot6_3_hex, rot2_hex_diag, inv], CrystalSystem::Hexagonal),
        // No. 221: Pm-3m (order 48)
        "Pm-3m" => (vec![rot3_cub, rot4_z, inv], CrystalSystem::Cubic),
        // No. 229: Im-3m (order 96)
        "Im-3m" => (vec![rot3_cub, rot4_z, inv, i_center], CrystalSystem::Cubic),
        // No. 225: Fm-3m (order 192)
        "Fm-3m" => (vec![rot3_cub, rot4_z, inv, f_center_1, f_center_2], CrystalSystem::Cubic),
        // No. 216: F-43m (non-centrosymmetric zincblende, order 96)
        "F-43m" => (
            vec![
                rot3_cub,
                rot2_z,
                RatOp { r: [[0, 1, 0], [1, 0, 0], [0, 0, 1]], t12: [0, 0, 0] }, // (y, x, z)
                f_center_1,
                f_center_2,
            ],
            CrystalSystem::Cubic,
        ),
        // No. 227: Fd-3m origin choice 1 (at -43m, Si at (0,0,0) -> 8a, order 192)
        "Fd-3m:1" => (
            vec![
                rot3_cub,
                RatOp { r: [[0, -1, 0], [1, 0, 0], [0, 0, 1]], t12: [3, 3, 3] }, // (-y+1/4, x+1/4, z+1/4)
                RatOp { r: [[-1, 0, 0], [0, -1, 0], [0, 0, -1]], t12: [3, 3, 3] }, // (-x+1/4, -y+1/4, -z+1/4)
                f_center_1,
                f_center_2,
            ],
            CrystalSystem::Cubic,
        ),
        // No. 227: Fd-3m origin choice 2 (at -3m inversion center, Si at (1/8,1/8,1/8) -> 8a, order 192)
        // Conjugate of Fd-3m:1 by origin shift s = (1/8, 1/8, 1/8):
        //   4_1 screw: (-y, x + 1/4, z + 1/4), inversion at origin: (-x, -y, -z).
        "Fd-3m:2" => (
            vec![
                rot3_cub,
                RatOp { r: [[0, -1, 0], [1, 0, 0], [0, 0, 1]], t12: [0, 3, 3] }, // (-y, x+1/4, z+1/4)
                inv,
                f_center_1,
                f_center_2,
            ],
            CrystalSystem::Cubic,
        ),
        other => {
            return Err(format!(
                "unknown space_group '{other}'; supported presets: P1, P-1, P2_1/c, C2/m, Pnma, Cmcm, P4/mmm, I4/mmm, I4_1/amd:2, P-3m1, R-3c, P6/mmm, P6_3/mmc, Pm-3m, Im-3m, Fm-3m, F-43m, Fd-3m:1, Fd-3m:2"
            ));
        }
    };

    Ok((generate_closure(&gens), sys))
}

/// Validate that unit-cell parameters satisfy the metric constraints of a crystal system.
///
/// Refuses gross violations (`> 1e-4 * scale` on constrained lengths or `> 1e-3 deg` on
/// constrained angles). Returns warnings whenever a parameter lies within the refusal tolerance
/// yet deviates from the exact crystal-system constraint by `> 1e-6`.
pub fn validate_cell_for_system(
    sys: CrystalSystem,
    a: f64,
    b: f64,
    c: f64,
    alpha: f64,
    beta: f64,
    gamma: f64,
) -> Result<Vec<String>, String> {
    let eq_len = |x: f64, y: f64| (x - y).abs() <= 1e-4 * x.max(y).max(1.0);
    let eq_ang = |x: f64, y: f64| (x - y).abs() <= 1e-3;
    let mut devs: Vec<String> = Vec::new();
    let check_len_dev = |devs: &mut Vec<String>, name: &str, x: f64, y: f64| {
        if (x - y).abs() > 1e-6 {
            devs.push(format!("{name} diff = {:.3e} A", (x - y).abs()));
        }
    };
    let check_ang_dev = |devs: &mut Vec<String>, name: &str, x: f64, target: f64| {
        if (x - target).abs() > 1e-6 {
            devs.push(format!("{name} = {x:.6} deg vs {target} deg"));
        }
    };

    let sys_label = match sys {
        CrystalSystem::Triclinic => return Ok(vec![]),
        CrystalSystem::MonoclinicB => {
            if !eq_ang(alpha, 90.0) || !eq_ang(gamma, 90.0) {
                return Err(format!(
                    "monoclinic (unique axis b) space group requires alpha = gamma = 90 deg (got alpha={alpha}, gamma={gamma})"
                ));
            }
            check_ang_dev(&mut devs, "alpha", alpha, 90.0);
            check_ang_dev(&mut devs, "gamma", gamma, 90.0);
            "monoclinic (unique axis b)"
        }
        CrystalSystem::Orthorhombic => {
            if !eq_ang(alpha, 90.0) || !eq_ang(beta, 90.0) || !eq_ang(gamma, 90.0) {
                return Err(format!(
                    "orthorhombic space group requires alpha = beta = gamma = 90 deg (got {alpha}, {beta}, {gamma})"
                ));
            }
            check_ang_dev(&mut devs, "alpha", alpha, 90.0);
            check_ang_dev(&mut devs, "beta", beta, 90.0);
            check_ang_dev(&mut devs, "gamma", gamma, 90.0);
            "orthorhombic"
        }
        CrystalSystem::Tetragonal => {
            if !eq_len(a, b) || !eq_ang(alpha, 90.0) || !eq_ang(beta, 90.0) || !eq_ang(gamma, 90.0) {
                return Err(format!(
                    "tetragonal space group requires a = b and alpha = beta = gamma = 90 deg (got a={a}, b={b}, angles=({alpha},{beta},{gamma}))"
                ));
            }
            check_len_dev(&mut devs, "|a-b|", a, b);
            check_ang_dev(&mut devs, "alpha", alpha, 90.0);
            check_ang_dev(&mut devs, "beta", beta, 90.0);
            check_ang_dev(&mut devs, "gamma", gamma, 90.0);
            "tetragonal"
        }
        CrystalSystem::TrigonalHex | CrystalSystem::Hexagonal => {
            if !eq_len(a, b) || !eq_ang(alpha, 90.0) || !eq_ang(beta, 90.0) || !eq_ang(gamma, 120.0) {
                return Err(format!(
                    "hexagonal/trigonal (hexagonal axes) space group requires a = b, alpha = beta = 90 deg, gamma = 120 deg (got a={a}, b={b}, angles=({alpha},{beta},{gamma}))"
                ));
            }
            check_len_dev(&mut devs, "|a-b|", a, b);
            check_ang_dev(&mut devs, "alpha", alpha, 90.0);
            check_ang_dev(&mut devs, "beta", beta, 90.0);
            check_ang_dev(&mut devs, "gamma", gamma, 120.0);
            "hexagonal/trigonal"
        }
        CrystalSystem::Cubic => {
            if !eq_len(a, b) || !eq_len(a, c) || !eq_ang(alpha, 90.0) || !eq_ang(beta, 90.0) || !eq_ang(gamma, 90.0) {
                return Err(format!(
                    "cubic space group requires a = b = c and alpha = beta = gamma = 90 deg (got a={a}, b={b}, c={c}, angles=({alpha},{beta},{gamma}))"
                ));
            }
            check_len_dev(&mut devs, "|a-b|", a, b);
            check_len_dev(&mut devs, "|a-c|", a, c);
            check_ang_dev(&mut devs, "alpha", alpha, 90.0);
            check_ang_dev(&mut devs, "beta", beta, 90.0);
            check_ang_dev(&mut devs, "gamma", gamma, 90.0);
            "cubic"
        }
    };

    let mut warnings = Vec::new();
    if !devs.is_empty() {
        warnings.push(format!(
            "unit-cell parameters deviate from exact {sys_label} constraints beyond 1e-6 ({}; within refusal tolerance); verify metric symmetry",
            devs.join(", ")
        ));
    }
    Ok(warnings)
}

/// Periodic wrapped fractional Chebyshev separation (mod 1) between two positions.
pub fn periodic_cheb(a: [f64; 3], b: [f64; 3]) -> f64 {
    let mut max_d = 0.0f64;
    for k in 0..3 {
        let d = (a[k] - b[k]).abs();
        let pd = d.min(1.0 - d);
        if pd > max_d {
            max_d = pd;
        }
    }
    max_d
}

/// Exact unwrapped periodic centroid of a small cluster on the 3-torus [0, 1)^3.
fn periodic_centroid(pts: &[[f64; 3]]) -> [f64; 3] {
    let anchor = pts[0];
    let n = pts.len() as f64;
    let mut sum_d = [0.0f64; 3];
    for p in pts {
        for k in 0..3 {
            let diff = p[k] - anchor[k];
            let wrapped = diff - (diff + 0.5).floor();
            sum_d[k] += wrapped;
        }
    }
    let mut c = [0.0f64; 3];
    for k in 0..3 {
        let mut m = (anchor[k] + sum_d[k] / n).rem_euclid(1.0);
        if m >= 1.0 - 1e-12 || m < 1e-12 {
            m = 0.0;
        }
        c[k] = m;
    }
    c
}

/// Connected components of `pts` under periodic Chebyshev separation `< edge_tol`.
fn connected_components(pts: &[[f64; 3]], edge_tol: f64) -> Vec<Vec<usize>> {
    let n = pts.len();
    let mut visited = vec![false; n];
    let mut comps = Vec::new();
    let mut queue = Vec::new();
    for i in 0..n {
        if visited[i] {
            continue;
        }
        visited[i] = true;
        queue.clear();
        queue.push(i);
        let mut head = 0usize;
        while head < queue.len() {
            let u = queue[head];
            head += 1;
            for j in 0..n {
                if !visited[j] && periodic_cheb(pts[u], pts[j]) < edge_tol {
                    visited[j] = true;
                    queue.push(j);
                }
            }
        }
        comps.push(queue.clone());
    }
    comps
}

/// Result of expanding one asymmetric-unit site under space-group symmetry.
pub struct OrbitExpansion {
    pub positions: Vec<[f64; 3]>,
    /// Set when tight CIF-rounded clusters (`tol < max_diam < 0.005`) were snapped to exact
    /// periodic centroids: `(max_cluster_diam, unmerged_count, snapped_representative)`.
    pub snapped_cluster: Option<(f64, usize, [f64; 3])>,
    /// Set when distinct images remained within `[0.005, 0.01)` fractional separation:
    /// `(min_distinct_sep, max_cluster_diam)`.
    pub close_images: Option<(f64, f64)>,
}

/// Expand a single asymmetric-unit fractional position under `ops`.
///
/// Images whose periodic wrapped fractional separation is `< 0.01` are clustered:
/// - clusters with `max_diam <= tol` deduplicate silently to their periodic centroid;
/// - tight clusters with `tol < max_diam < 0.005` (e.g. CIF-rounded `0.333, 0.667` near `1/3, 2/3`)
///   are snapped to their exact periodic Wyckoff centroid and reported via `snapped_cluster`;
/// - wider clusters with `max_diam >= 0.005` keep their `tol`-distinct positions and report
///   `close_images` so the caller can emit a loud close-contact warning.
pub fn expand_orbit(pos: [f64; 3], ops: &[SymOp], tol: f64) -> OrbitExpansion {
    const CLUSTER_TOL: f64 = 0.01;
    const SNAP_DIAM_MAX: f64 = 0.005;

    let mut raw: Vec<[f64; 3]> = Vec::with_capacity(ops.len());
    for op in ops {
        let mut x = [0.0; 3];
        for i in 0..3 {
            let v = (op.r[i][0] as f64) * pos[0]
                + (op.r[i][1] as f64) * pos[1]
                + (op.r[i][2] as f64) * pos[2]
                + op.t[i];
            let mut m = v.rem_euclid(1.0);
            if m >= 1.0 - 1e-12 || m < 1e-12 {
                m = 0.0;
            }
            x[i] = m;
        }
        raw.push(x);
    }

    let edge_tol = CLUSTER_TOL.max(tol);
    let comps = connected_components(&raw, edge_tol);

    let mut positions: Vec<[f64; 3]> = Vec::with_capacity(comps.len());
    let mut snapped_max_diam = 0.0f64;
    let mut snapped_unmerged_total = 0usize;
    let mut snapped_rep: Option<[f64; 3]> = None;
    let mut close_min_sep = f64::INFINITY;
    let mut close_max_diam = 0.0f64;

    for comp in &comps {
        let comp_pts: Vec<[f64; 3]> = comp.iter().map(|&idx| raw[idx]).collect();
        let mut max_diam = 0.0f64;
        for a in 0..comp_pts.len() {
            for b in (a + 1)..comp_pts.len() {
                let d = periodic_cheb(comp_pts[a], comp_pts[b]);
                if d > max_diam {
                    max_diam = d;
                }
            }
        }

        if max_diam <= tol {
            positions.push(periodic_centroid(&comp_pts));
        } else if max_diam < SNAP_DIAM_MAX {
            let sub = connected_components(&comp_pts, tol);
            let centroid = periodic_centroid(&comp_pts);
            positions.push(centroid);
            if max_diam > snapped_max_diam {
                snapped_max_diam = max_diam;
            }
            snapped_unmerged_total += sub.len();
            if snapped_rep.is_none() {
                snapped_rep = Some(centroid);
            }
        } else {
            let sub = connected_components(&comp_pts, tol);
            let mut sub_centroids = Vec::with_capacity(sub.len());
            for sc in &sub {
                let spts: Vec<[f64; 3]> = sc.iter().map(|&idx| comp_pts[idx]).collect();
                sub_centroids.push(periodic_centroid(&spts));
            }
            for a in 0..sub_centroids.len() {
                for b in (a + 1)..sub_centroids.len() {
                    let d = periodic_cheb(sub_centroids[a], sub_centroids[b]);
                    if d < close_min_sep {
                        close_min_sep = d;
                    }
                }
            }
            if max_diam > close_max_diam {
                close_max_diam = max_diam;
            }
            positions.extend(sub_centroids);
        }
    }

    let snapped_cluster = snapped_rep.map(|rep| (snapped_max_diam, snapped_unmerged_total, rep));
    let close_images = if close_min_sep.is_finite() {
        Some((close_min_sep, close_max_diam))
    } else {
        None
    };

    OrbitExpansion {
        positions,
        snapped_cluster,
        close_images,
    }
}

/// Validate user-supplied affine symmetry operations: each R must be unimodular (|det R| = 1).
pub fn validate_sym_ops(ops: &[SymOp]) -> Result<(), String> {
    if ops.is_empty() {
        return Err("symmetry_ops must contain at least one operation (e.g. identity)".into());
    }
    for (idx, op) in ops.iter().enumerate() {
        let r = &op.r;
        let det = r[0][0] * (r[1][1] * r[2][2] - r[1][2] * r[2][1])
            - r[0][1] * (r[1][0] * r[2][2] - r[1][2] * r[2][0])
            + r[0][2] * (r[1][0] * r[2][1] - r[1][1] * r[2][0]);
        if det != 1 && det != -1 {
            return Err(format!(
                "symmetry_ops[{idx}] has non-unimodular rotation matrix (det R = {det}; crystallographic operations require |det R| = 1)"
            ));
        }
        for &tk in &op.t {
            if !tk.is_finite() {
                return Err(format!("symmetry_ops[{idx}] has non-finite translation vector"));
            }
        }
    }
    Ok(())
}
