#![forbid(unsafe_code)]

use bench_core_instruments::finite_json;
use bench_protocol::{Request, done, fail, out};
use bench_scene::{Legend, Lines, Mesh, Rgb, Scene, band_color};
use serde_json::{Map, Value, json};
use std::f64::consts::PI;
use std::fmt::Write as FmtWrite;

const EPS0: f64 = 8.854_187_812_8e-12;
const SNAP: f64 = 2e-4;

#[derive(Clone)]
struct Patch {
    name: String,
    material: String,
    hp: f64,
    bp: f64,
    lp: f64,
    x0: f64,
    x1: f64,
    n: usize,
    faces: Vec<&'static str>,
    e_pa: f64,
    e31: f64,
    eps_s: f64,
    rho: f64,
    k31_sq: f64,
}

#[derive(Clone)]
struct Config {
    e_pa: f64,
    h: f64,
    b: f64,
    rho: f64,
    length: f64,
    mt: f64,
    e_off: f64,
    jt: f64,
    hb: f64,
    eb: f64,
    rhob: f64,
    wiring: String,
    shape: String,
    nel: usize,
    patches: Vec<Patch>,
    snapped: Vec<String>,
}

#[derive(Clone)]
enum LayerTag {
    Beam,
    Bond,
    Patch(String, &'static str),
}

#[derive(Clone)]
struct Layer {
    e_pa: f64,
    b: f64,
    z0: f64,
    z1: f64,
    rho: f64,
    tag: LayerTag,
}

#[derive(Clone)]
struct Section {
    layers: Vec<Layer>,
    zn: f64,
    ei: f64,
    m: f64,
    zmin: f64,
    zmax: f64,
}

/// Symmetric banded matrix with half-bandwidth 3 (stores lower triangle: diag k=0, subdiags k=1..=3).
/// Entry (i, i - k) for k in 0..=3 is at data[i * 4 + k].
#[derive(Clone)]
struct SymBand4 {
    n: usize,
    data: Vec<f64>,
}

impl SymBand4 {
    fn zeros(n: usize) -> Self {
        Self { n, data: vec![0.0; n * 4] }
    }

    #[inline]
    fn add(&mut self, i: usize, j: usize, v: f64) {
        if i >= j {
            let k = i - j;
            if k < 4 {
                self.data[i * 4 + k] += v;
            }
        }
    }

    fn matvec(&self, x: &[f64], y: &mut [f64]) {
        let n = self.n;
        y.fill(0.0);
        for i in 0..n {
            let mut s = self.data[i * 4] * x[i];
            let kmax = 3.min(i);
            for k in 1..=kmax {
                let a = self.data[i * 4 + k];
                s += a * x[i - k];
                y[i - k] += a * x[i];
            }
            y[i] += s;
        }
    }

    fn quad(&self, x: &[f64]) -> f64 {
        let mut tmp = vec![0.0; self.n];
        self.matvec(x, &mut tmp);
        dot(x, &tmp)
    }
}

#[inline]
fn dot(a: &[f64], b: &[f64]) -> f64 {
    a.iter().zip(b.iter()).map(|(x, y)| x * y).sum()
}

/// Jacobi eigensolver for a small symmetric p x p matrix.
/// Returns (eigenvalues_descending, eigenvectors_as_columns[col][row]).
fn jacobi_sym(mut a: Vec<Vec<f64>>) -> (Vec<f64>, Vec<Vec<f64>>) {
    let p = a.len();
    let mut v = vec![vec![0.0; p]; p];
    for i in 0..p {
        v[i][i] = 1.0;
    }
    for _ in 0..100 {
        let mut max_off = 0.0;
        let (mut ip, mut iq) = (0, 1);
        for i in 0..p {
            for j in (i + 1)..p {
                let val = a[i][j].abs();
                if val > max_off {
                    max_off = val;
                    ip = i;
                    iq = j;
                }
            }
        }
        if max_off < 1e-15 {
            break;
        }
        let app = a[ip][ip];
        let aqq = a[iq][iq];
        let apq = a[ip][iq];
        let tau = (aqq - app) / (2.0 * apq);
        let t = if tau >= 0.0 {
            1.0 / (tau + (1.0 + tau * tau).sqrt())
        } else {
            -1.0 / (-tau + (1.0 + tau * tau).sqrt())
        };
        let c = 1.0 / (1.0 + t * t).sqrt();
        let s = t * c;
        a[ip][ip] = app - t * apq;
        a[iq][iq] = aqq + t * apq;
        a[ip][iq] = 0.0;
        a[iq][ip] = 0.0;
        for r in 0..p {
            if r != ip && r != iq {
                let arp = a[r][ip];
                let arq = a[r][iq];
                a[r][ip] = c * arp - s * arq;
                a[ip][r] = a[r][ip];
                a[r][iq] = s * arp + c * arq;
                a[iq][r] = a[r][iq];
            }
        }
        for r in 0..p {
            let vrp = v[r][ip];
            let vrq = v[r][iq];
            v[r][ip] = c * vrp - s * vrq;
            v[r][iq] = s * vrp + c * vrq;
        }
    }
    let mut order: Vec<usize> = (0..p).collect();
    order.sort_by(|&i, &j| a[j][j].total_cmp(&a[i][i]));
    let evals: Vec<f64> = order.iter().map(|&i| a[i][i]).collect();
    let evecs: Vec<Vec<f64>> = order.iter().map(|&col| (0..p).map(|r| v[r][col]).collect()).collect();
    (evals, evecs)
}

/// Orthonormalize columns of Z (each column length n) via two-pass Modified Gram-Schmidt.
fn orthonormalize(cols: &mut Vec<Vec<f64>>) {
    let mut out: Vec<Vec<f64>> = Vec::with_capacity(cols.len());
    for mut v in cols.drain(..) {
        for _ in 0..2 {
            for q in &out {
                let d = dot(q, &v);
                for (vi, &qi) in v.iter_mut().zip(q.iter()) {
                    *vi -= d * qi;
                }
            }
        }
        let nrm = dot(&v, &v).sqrt();
        if nrm > 1e-14 {
            for vi in &mut v {
                *vi /= nrm;
            }
            out.push(v);
        }
    }
    *cols = out;
}

/// Exact O(N) cantilever solver for K u = b via backward equilibrium sweep + forward integration.
/// Eliminates the O(nel^4) conditioning loss of assembled Hermite beam matrices.
fn solve_cantilever_k(fe: &FeModel, b: &[f64]) -> Vec<f64> {
    let ne = fe.nodes.len() - 1;
    let mut f_right = vec![0.0; ne];
    let mut m_right = vec![0.0; ne];
    let mut shear = 0.0;
    let mut moment = 0.0;
    for e in (0..ne).rev() {
        shear += b[2 * e];
        moment += b[2 * e + 1];
        f_right[e] = shear;
        m_right[e] = moment;
        let le = fe.nodes[e + 1] - fe.nodes[e];
        moment += shear * le;
    }
    let mut u = vec![0.0; 2 * ne];
    let mut w = 0.0;
    let mut th = 0.0;
    for e in 0..ne {
        let le = fe.nodes[e + 1] - fe.nodes[e];
        let ei = fe.sec[e].ei;
        let fr = f_right[e];
        let mr = m_right[e];
        let dw = (le * le * le / (3.0 * ei)) * fr + (le * le / (2.0 * ei)) * mr;
        let dt = (le * le / (2.0 * ei)) * fr + (le / ei) * mr;
        w = w + le * th + dw;
        th += dt;
        u[2 * e] = w;
        u[2 * e + 1] = th;
    }
    u
}

/// Element-by-element stiffness inner product u^T K v = sum_e int EI u'' v'' dx (zero cancellation).
fn k_inner(fe: &FeModel, u: &[f64], v: &[f64]) -> f64 {
    let ku = curvature(fe, u);
    let kv = curvature(fe, v);
    let mut s = 0.0;
    for e in 0..(fe.nodes.len() - 1) {
        let le = fe.nodes[e + 1] - fe.nodes[e];
        let [a0, a1] = ku[e];
        let [b0, b1] = kv[e];
        s += fe.sec[e].ei * (le / 3.0) * (a0 * b0 + 0.5 * (a0 * b1 + a1 * b0) + a1 * b1);
    }
    s
}

/// Small dense Cholesky factorization of symmetric positive definite p x p matrix B = L L^T.
fn dense_cholesky(b: &[Vec<f64>]) -> Result<Vec<Vec<f64>>, String> {
    let p = b.len();
    let mut l = vec![vec![0.0; p]; p];
    for i in 0..p {
        for j in 0..=i {
            let mut s = b[i][j];
            for k in 0..j {
                s -= l[i][k] * l[j][k];
            }
            if i == j {
                if !s.is_finite() || s <= 0.0 {
                    return Err("non-positive pivot in subspace Cholesky".into());
                }
                l[i][j] = s.sqrt();
            } else {
                l[i][j] = s / l[j][j];
            }
        }
    }
    Ok(l)
}

/// Find the two smallest eigenvalues (w2[0], w2[1]) and the first eigenvector of K v = w^2 M v
/// using inverse subspace iteration with exact O(N) K^{-1} and element-level Rayleigh-Ritz.
fn lowest_two_modes(fe: &FeModel, us: &[f64]) -> Result<([f64; 2], Vec<f64>), String> {
    let n = fe.m_mat.n;
    let p = 8usize.min(n);

    let mut q_cols: Vec<Vec<f64>> = Vec::with_capacity(p);
    q_cols.push(us.to_vec());
    for j in 1..p {
        let col: Vec<f64> = (0..n)
            .map(|i| {
                let x = (i as f64 + 0.5) / n as f64;
                ((j as f64) * PI * x).sin() + 0.1 * (((i * 13 + j * 37) % 97) as f64 / 97.0 - 0.5)
            })
            .collect();
        q_cols.push(col);
    }
    orthonormalize(&mut q_cols);

    let mut prev_w2 = [0.0f64; 2];
    let mut w2 = [0.0f64; 2];
    let mut best_v0 = vec![0.0; n];

    for iter in 0..60 {
        // Y = K^{-1} (M Q)
        let mut y_cols: Vec<Vec<f64>> = Vec::with_capacity(q_cols.len());
        let mut mq = vec![0.0; n];
        for q in &q_cols {
            fe.m_mat.matvec(q, &mut mq);
            y_cols.push(solve_cantilever_k(fe, &mq));
        }
        orthonormalize(&mut y_cols);
        let m_dim = y_cols.len();
        if m_dim < 2 {
            return Err("subspace rank below 2".into());
        }

        // Rayleigh-Ritz: A = Y^T K Y (element-level), B = Y^T M Y
        let mut a_rr = vec![vec![0.0; m_dim]; m_dim];
        let mut b_rr = vec![vec![0.0; m_dim]; m_dim];
        let mut my_cols: Vec<Vec<f64>> = Vec::with_capacity(m_dim);
        for y in &y_cols {
            let mut my = vec![0.0; n];
            fe.m_mat.matvec(y, &mut my);
            my_cols.push(my);
        }
        for i in 0..m_dim {
            for j in i..m_dim {
                let aij = k_inner(fe, &y_cols[i], &y_cols[j]);
                let bij = dot(&y_cols[i], &my_cols[j]);
                a_rr[i][j] = aij;
                a_rr[j][i] = aij;
                b_rr[i][j] = bij;
                b_rr[j][i] = bij;
            }
        }

        // Solve A_rr c = w^2 B_rr c via B_rr = L L^T -> C = L^{-1} A_rr L^{-T}
        let l = dense_cholesky(&b_rr)?;
        // Compute W = L^{-1} A_rr (solve L w_col = a_col)
        let mut w_mat = vec![vec![0.0; m_dim]; m_dim];
        for col in 0..m_dim {
            for i in 0..m_dim {
                let mut s = a_rr[i][col];
                for k in 0..i {
                    s -= l[i][k] * w_mat[k][col];
                }
                w_mat[i][col] = s / l[i][i];
            }
        }
        // C = W L^{-T} (solve L c_row = w_row)
        let mut c_mat = vec![vec![0.0; m_dim]; m_dim];
        for row in 0..m_dim {
            for j in 0..m_dim {
                let mut s = w_mat[row][j];
                for k in 0..j {
                    s -= l[j][k] * c_mat[row][k];
                }
                c_mat[row][j] = s / l[j][j];
            }
        }
        // Symmetrize C
        for i in 0..m_dim {
            for j in (i + 1)..m_dim {
                let avg = 0.5 * (c_mat[i][j] + c_mat[j][i]);
                c_mat[i][j] = avg;
                c_mat[j][i] = avg;
            }
        }
        // jacobi_sym returns eigenvalues descending, so smallest are at the end!
        let (evals_desc, evecs_desc) = jacobi_sym(c_mat);
        let idx0 = m_dim - 1;
        let idx1 = m_dim - 2;
        w2[0] = evals_desc[idx0];
        w2[1] = evals_desc[idx1];

        // Recover Ritz vectors in ascending order of eigenvalue
        let mut next_q = Vec::with_capacity(m_dim);
        for &eidx in (0..m_dim).rev().collect::<Vec<_>>().iter() {
            let u_vec = &evecs_desc[eidx];
            // Solve L^T c = u_vec
            let mut c_vec = vec![0.0; m_dim];
            for i in (0..m_dim).rev() {
                let mut s = u_vec[i];
                for k in (i + 1)..m_dim {
                    s -= l[k][i] * c_vec[k];
                }
                c_vec[i] = s / l[i][i];
            }
            let mut v = vec![0.0; n];
            for r in 0..m_dim {
                let coeff = c_vec[r];
                for i in 0..n {
                    v[i] += coeff * y_cols[r][i];
                }
            }
            next_q.push(v);
        }
        best_v0 = next_q[0].clone();
        q_cols = next_q;

        if iter >= 3
            && w2[0] > 0.0
            && w2[1] > 0.0
            && (w2[0] - prev_w2[0]).abs() <= 1e-14 * w2[0]
            && (w2[1] - prev_w2[1]).abs() <= 1e-14 * w2[1]
        {
            break;
        }
        prev_w2 = w2;
    }

    if !w2[0].is_finite() || !w2[1].is_finite() || w2[0] <= 0.0 || w2[1] <= 0.0 {
        return Err("non-positive eigenvalue".into());
    }
    Ok((w2, best_v0))
}

fn brentq<F: FnMut(f64) -> Result<f64, String>>(
    mut f: F,
    mut a: f64,
    mut b: f64,
    xtol: f64,
    rtol: f64,
) -> Result<f64, String> {
    let mut fa = f(a)?;
    let mut fb = f(b)?;
    if fa == 0.0 {
        return Ok(a);
    }
    if fb == 0.0 {
        return Ok(b);
    }
    if fa * fb > 0.0 {
        return Err("brentq: root not bracketed".into());
    }
    let mut c = a;
    let mut fc = fa;
    let mut d = b - a;
    let mut e = d;
    for _ in 0..200 {
        if fb * fc > 0.0 {
            c = a;
            fc = fa;
            d = b - a;
            e = d;
        }
        if fc.abs() < fb.abs() {
            a = b;
            b = c;
            c = a;
            fa = fb;
            fb = fc;
            fc = fa;
        }
        let tol = 2.0 * rtol * b.abs() + 0.5 * xtol;
        let xm = 0.5 * (c - b);
        if xm.abs() <= tol || fb == 0.0 {
            return Ok(b);
        }
        if e.abs() >= tol && fa.abs() > fb.abs() {
            let s = fb / fa;
            let (p, q) = if (a - c).abs() < 1e-30 {
                (2.0 * xm * s, 1.0 - s)
            } else {
                let q0 = fa / fc;
                let r = fb / fc;
                (
                    s * (2.0 * xm * q0 * (q0 - r) - (b - a) * (r - 1.0)),
                    (q0 - 1.0) * (r - 1.0) * (s - 1.0),
                )
            };
            let (p, q) = if p > 0.0 { (p, -q) } else { (-p, q) };
            if 2.0 * p < (3.0 * xm * q - (tol * q).abs()).min((e * q).abs()) {
                e = d;
                d = p / q;
            } else {
                d = xm;
                e = d;
            }
        } else {
            d = xm;
            e = d;
        }
        a = b;
        fa = fb;
        if d.abs() > tol {
            b += d;
        } else {
            b += if xm > 0.0 { tol } else { -tol };
        }
        fb = f(b)?;
    }
    Ok(b)
}

fn fnum_map(m: &Map<String, Value>, key: &str, default: Option<f64>, positive: bool, minimum: Option<f64>) -> Result<f64, (String, Option<String>)> {
    let v = match m.get(key) {
        Some(Value::Null) | None => match default {
            Some(d) => d,
            None => return Err((format!("{key} is missing"), Some(format!("give {key}")))),
        },
        Some(val) => match val.as_f64() {
            Some(x) => x,
            None => return Err((format!("{key} must be a number, got {val}"), None)),
        },
    };
    if !v.is_finite() {
        return Err((format!("{key} must be finite"), None));
    }
    if positive && v <= 0.0 {
        return Err((format!("{key} must be above zero, got {v:e}"), None));
    }
    if let Some(mn) = minimum
        && v < mn
    {
        return Err((format!("{key} must be at least {mn}, got {v}"), None));
    }
    Ok(v)
}

fn read_patch(i: usize, p: &Map<String, Value>, beam_b: f64) -> Result<Patch, (String, Option<String>)> {
    let mat_name = p.get("material").and_then(Value::as_str).unwrap_or("custom");
    let (mut d31, mut e_pa, mut s11e, mut eps_t, mut eps_s, mut rho) = match mat_name {
        "PZT-5A" => (Some(-171e-12), None, Some(16.4e-12), Some(1.50e-8), None, Some(7750.0)),
        "PVDF" => (Some(23e-12), Some(3e9), None, Some(12.0 * EPS0), None, Some(1780.0)),
        "custom" => (None, None, None, None, None, None),
        other => {
            return Err((
                format!("patches[{i}].material '{other}' is not known"),
                Some("use PZT-5A, PVDF, or custom with d31_C_per_N, E_Pa (or s11E_m2_per_N), eps33T_F_per_m (or eps33S_F_per_m) and density_kg_per_m3".into()),
            ));
        }
    };
    if let Some(v) = p.get("d31_C_per_N").and_then(Value::as_f64) {
        d31 = Some(v);
    }
    if let Some(v) = p.get("E_Pa").and_then(Value::as_f64) {
        e_pa = Some(v);
        s11e = None;
    }
    if let Some(v) = p.get("s11E_m2_per_N").and_then(Value::as_f64) {
        s11e = Some(v);
        e_pa = None;
    }
    if let Some(v) = p.get("eps33S_F_per_m").and_then(Value::as_f64) {
        eps_s = Some(v);
        eps_t = None;
    }
    if let Some(v) = p.get("eps33T_F_per_m").and_then(Value::as_f64) {
        eps_t = Some(v);
        eps_s = None;
    }
    if let Some(v) = p.get("density_kg_per_m3").and_then(Value::as_f64) {
        rho = Some(v);
    }
    let e = match (e_pa, s11e) {
        (Some(ev), _) => ev,
        (None, Some(sv)) => 1.0 / sv,
        (None, None) => {
            return Err((
                format!("patches[{i}]: the patch's stiffness is missing"),
                Some("give E_Pa or s11E_m2_per_N".into()),
            ));
        }
    };
    let d31 = d31.ok_or_else(|| {
        (
            format!("patches[{i}].d31_C_per_N is missing"),
            Some("give d31_C_per_N or a built-in material".into()),
        )
    })?;
    let rho = rho.ok_or_else(|| {
        (
            format!("patches[{i}].density_kg_per_m3 is missing"),
            Some("give density_kg_per_m3 or a built-in material".into()),
        )
    })?;
    let (eps_s_val, eps_t_val) = match (eps_s, eps_t) {
        (Some(es), _) => (es, es + d31 * d31 * e),
        (None, Some(et)) => (et - d31 * d31 * e, et),
        (None, None) => {
            return Err((
                format!("patches[{i}]: the permittivity is missing"),
                Some("give eps33T_F_per_m (free) or eps33S_F_per_m (clamped)".into()),
            ));
        }
    };
    if e <= 0.0 || eps_s_val <= 0.0 || rho < 0.0 {
        return Err((
            format!("patches[{i}]: E {e:e} Pa, clamped permittivity {eps_s_val:e} F/m: both must be above zero"),
            Some("check d31, E and eps33T: eps33T - d31^2 E must stay positive".into()),
        ));
    }
    let hp = fnum_map(p, "thickness_m", None, true, None).map_err(|_| (format!("patches[{i}].thickness_m is missing"), None))?;
    let bp = fnum_map(p, "width_m", None, true, None)?;
    let lp = fnum_map(p, "length_m", None, true, None)?;
    let x0 = fnum_map(p, "start_m", Some(0.0), false, Some(0.0))?;
    let n = p.get("count").and_then(Value::as_i64).unwrap_or(1);
    if n < 1 {
        return Err((format!("patches[{i}].count must be at least 1"), None));
    }
    let n = n as usize;
    let face = p.get("face").and_then(Value::as_str).unwrap_or("top");
    let faces = match face {
        "top" => vec!["top"],
        "bottom" => vec!["bottom"],
        "both" => vec!["top", "bottom"],
        other => return Err((format!("patches[{i}].face '{other}' is not known"), Some("top, bottom or both".into()))),
    };
    if (n as f64) * bp > beam_b * (1.0 + 1e-9) {
        return Err((
            format!("patches[{i}]: {n} x {} mm of patch does not fit across the {} mm beam", bp * 1000.0, beam_b * 1000.0),
            Some("narrow the patches or use fewer side by side".into()),
        ));
    }
    let name = p
        .get("name")
        .and_then(Value::as_str)
        .map(String::from)
        .unwrap_or_else(|| format!("P{}", i + 1));
    Ok(Patch {
        name,
        material: mat_name.to_string(),
        hp,
        bp,
        lp,
        x0,
        x1: x0 + lp,
        n,
        faces,
        e_pa: e,
        e31: d31 * e,
        eps_s: eps_s_val,
        rho,
        k31_sq: d31 * d31 * e / eps_t_val,
    })
}

fn read_inputs(req: &Map<String, Value>) -> Result<Config, (String, Option<String>)> {
    let e_pa = fnum_map(req, "beam_E_Pa", None, true, None)?;
    let h = fnum_map(req, "beam_thickness_m", None, true, None)?;
    let b = fnum_map(req, "beam_width_m", None, true, None)?;
    let rho = fnum_map(req, "beam_density_kg_per_m3", None, false, Some(0.0))?;
    let length = fnum_map(req, "length_m", None, true, None)?;
    let mt = fnum_map(req, "tip_mass_kg", Some(0.0), false, Some(0.0))?;
    let e_off = fnum_map(req, "tip_offset_m", Some(0.0), false, Some(0.0))?;
    let jt = fnum_map(req, "tip_inertia_kg_m2", Some(0.0), false, Some(0.0))?;
    let hb = fnum_map(req, "bond_thickness_m", Some(0.0), false, Some(0.0))?;
    let eb = fnum_map(req, "bond_E_Pa", Some(3e9), false, Some(0.0))?;
    let rhob = fnum_map(req, "bond_density_kg_per_m3", Some(1200.0), false, Some(0.0))?;
    let wiring = req.get("wiring").and_then(Value::as_str).unwrap_or("parallel").to_string();
    if wiring != "parallel" && wiring != "series" {
        return Err((format!("wiring '{wiring}' is not known"), Some("parallel or series".into())));
    }
    let shape = req.get("shape").and_then(Value::as_str).unwrap_or("mode").to_string();
    if shape != "mode" && shape != "static" {
        return Err((
            format!("shape '{shape}' is not known"),
            Some("mode (first mode with the tip mass) or static (tip-load shape)".into()),
        ));
    }
    let nel = req.get("elements").and_then(Value::as_i64).unwrap_or(240);
    if nel < 20 {
        return Err(("elements must be at least 20".into(), None));
    }
    let mut patches = Vec::new();
    if let Some(arr) = req.get("patches") {
        let list = arr.as_array().ok_or_else(|| ("patches must be a list of patches".into(), None))?;
        for (i, item) in list.iter().enumerate() {
            let obj = item.as_object().ok_or_else(|| (format!("patches[{i}] must be an object"), None))?;
            patches.push(read_patch(i, obj, b)?);
        }
    }
    Ok(Config {
        e_pa,
        h,
        b,
        rho,
        length,
        mt,
        e_off,
        jt,
        hb,
        eb,
        rhob,
        wiring,
        shape,
        nel: nel as usize,
        patches,
        snapped: Vec::new(),
    })
}

fn check_geometry(g: &mut Config) -> Result<(), (String, Option<String>)> {
    let l = g.length;
    let snap = SNAP * l;
    let np = g.patches.len();
    for i in 0..np {
        for is_start in [true, false] {
            let mut targets = vec![0.0, l];
            for j in 0..np {
                if j != i {
                    targets.push(g.patches[j].x0);
                    targets.push(g.patches[j].x1);
                }
            }
            let cur = if is_start { g.patches[i].x0 } else { g.patches[i].x1 };
            for t in targets {
                let d = (cur - t).abs();
                if d > 0.0 && d < snap {
                    g.snapped.push(format!(
                        "{} {} moved {:.3} µm onto {:.6} mm",
                        g.patches[i].name,
                        if is_start { "start" } else { "end" },
                        d * 1e6,
                        t * 1000.0
                    ));
                    if is_start {
                        g.patches[i].x0 = t;
                    } else {
                        g.patches[i].x1 = t;
                    }
                    break;
                }
            }
        }
        g.patches[i].lp = g.patches[i].x1 - g.patches[i].x0;
    }
    for p in &g.patches {
        if p.x1 > l * (1.0 + 1e-9) {
            return Err((
                format!(
                    "patch {} runs from {:.4} to {:.4} mm, past the beam's free length {:.4} mm",
                    p.name,
                    p.x0 * 1000.0,
                    p.x1 * 1000.0,
                    l * 1000.0
                ),
                Some("move it towards the root, shorten it, or lengthen the beam".into()),
            ));
        }
    }
    for f in ["top", "bottom"] {
        let mut on: Vec<(f64, f64, &str)> = g
            .patches
            .iter()
            .filter(|p| p.faces.contains(&f))
            .map(|p| (p.x0, p.x1, p.name.as_str()))
            .collect();
        on.sort_by(|a, b| a.0.total_cmp(&b.0));
        for w in on.windows(2) {
            if w[1].0 < w[0].1 - 1e-12 {
                return Err((
                    format!("patches {} and {} overlap on the {f} face", w[0].2, w[1].2),
                    Some("a stack of patches is not modelled: put them side by side along the beam or on the other face".into()),
                ));
            }
        }
    }
    Ok(())
}

fn section(g: &Config, x: f64) -> Section {
    let (hs, hb) = (g.h, g.hb);
    let mut layers = vec![Layer {
        e_pa: g.e_pa,
        b: g.b,
        z0: 0.0,
        z1: hs,
        rho: g.rho,
        tag: LayerTag::Beam,
    }];
    for p in &g.patches {
        if p.x0 - 1e-15 <= x && x <= p.x1 + 1e-15 {
            let w = (p.n as f64) * p.bp;
            for &f in &p.faces {
                if f == "top" {
                    if hb > 0.0 {
                        layers.push(Layer { e_pa: g.eb, b: w, z0: hs, z1: hs + hb, rho: g.rhob, tag: LayerTag::Bond });
                    }
                    layers.push(Layer {
                        e_pa: p.e_pa,
                        b: w,
                        z0: hs + hb,
                        z1: hs + hb + p.hp,
                        rho: p.rho,
                        tag: LayerTag::Patch(p.name.clone(), "top"),
                    });
                } else {
                    if hb > 0.0 {
                        layers.push(Layer { e_pa: g.eb, b: w, z0: -hb, z1: 0.0, rho: g.rhob, tag: LayerTag::Bond });
                    }
                    layers.push(Layer {
                        e_pa: p.e_pa,
                        b: w,
                        z0: -hb - p.hp,
                        z1: -hb,
                        rho: p.rho,
                        tag: LayerTag::Patch(p.name.clone(), "bottom"),
                    });
                }
            }
        }
    }
    let ea: f64 = layers.iter().map(|l| l.e_pa * l.b * (l.z1 - l.z0)).sum();
    let zn: f64 = layers.iter().map(|l| l.e_pa * l.b * (l.z1 - l.z0) * 0.5 * (l.z0 + l.z1)).sum::<f64>() / ea;
    let ei: f64 = layers
        .iter()
        .map(|l| {
            let t = l.z1 - l.z0;
            let zc = 0.5 * (l.z0 + l.z1) - zn;
            l.e_pa * l.b * (t * t * t / 12.0 + t * zc * zc)
        })
        .sum();
    let mpl: f64 = layers.iter().map(|l| l.rho * l.b * (l.z1 - l.z0)).sum();
    let zmin = layers.iter().map(|l| l.z0).fold(f64::INFINITY, f64::min);
    let zmax = layers.iter().map(|l| l.z1).fold(f64::NEG_INFINITY, f64::max);
    Section { layers, zn, ei, m: mpl, zmin, zmax }
}

fn pieces(g: &Config) -> Vec<(f64, f64, Section)> {
    let l = g.length;
    let mut xs = vec![0.0, l];
    for p in &g.patches {
        xs.push(p.x0.min(l));
        xs.push(p.x1.min(l));
    }
    xs.retain(|&x| x >= 0.0 && x <= l);
    xs.sort_by(f64::total_cmp);
    let mut uniq: Vec<f64> = Vec::new();
    for x in xs {
        if uniq.last().is_none_or(|&prev| (x - prev).abs() > 1e-12 * l) {
            uniq.push(x);
        }
    }
    let mut out = Vec::new();
    for w in uniq.windows(2) {
        if w[1] - w[0] > 1e-12 * l {
            out.push((w[0], w[1], section(g, 0.5 * (w[0] + w[1]))));
        }
    }
    out
}

struct FeModel {
    nodes: Vec<f64>,
    sec: Vec<Section>,
    m_mat: SymBand4,
    mb_mat: SymBand4,
    pieces: Vec<(f64, f64, Section)>,
}

fn build(g: &Config) -> FeModel {
    let l = g.length;
    let nel = g.nel;
    let pcs = pieces(g);
    let mut nodes = vec![0.0];
    let mut sec = Vec::new();
    for (a, b, s) in &pcs {
        let k = ((nel as f64) * (b - a) / l).ceil().max(1.0) as usize;
        for j in 1..=k {
            nodes.push(a + (b - a) * (j as f64) / (k as f64));
            sec.push(s.clone());
        }
    }
    let ne = nodes.len() - 1;
    let n = 2 * ne; // free DOFs after clamping w0, w0'
    let mut m_mat = SymBand4::zeros(n);

    for e in 0..ne {
        let le = nodes[e + 1] - nodes[e];
        let m = sec[e].m;
        let mfac = m * le / 420.0;
        let me = [
            [156.0, 22.0 * le, 54.0, -13.0 * le],
            [22.0 * le, 4.0 * le * le, 13.0 * le, -3.0 * le * le],
            [54.0, 13.0 * le, 156.0, -22.0 * le],
            [-13.0 * le, -3.0 * le * le, -22.0 * le, 4.0 * le * le],
        ];
        let base = 2 * e; // in full DOFs; free DOFs are shifted by -2
        for r in 0..4 {
            let gr = base + r;
            if gr < 2 {
                continue;
            }
            for c in 0..=r {
                let gc = base + c;
                if gc < 2 {
                    continue;
                }
                m_mat.add(gr - 2, gc - 2, mfac * me[r][c]);
            }
        }
    }
    let mb_mat = m_mat.clone();
    let t = n - 2;
    let (eoff, mt, jt) = (g.e_off, g.mt, g.jt);
    m_mat.add(t, t, mt);
    m_mat.add(t + 1, t, mt * eoff);
    m_mat.add(t + 1, t + 1, mt * eoff * eoff + jt);

    FeModel { nodes, sec, m_mat, mb_mat, pieces: pcs }
}

struct Shapes {
    phi_static: Vec<f64>,
    phi_mode: Vec<f64>,
    w2: [f64; 2],
    static_stiffness: f64,
}

fn solve_shapes(fe: &FeModel, g: &Config) -> Result<Shapes, (String, Option<String>)> {
    let n = fe.m_mat.n;
    let mut c = vec![0.0; n];
    c[n - 2] = 1.0;
    c[n - 1] = g.e_off;
    let us = solve_cantilever_k(fe, &c);
    let comp = dot(&c, &us);
    if !comp.is_finite() || comp <= 0.0 {
        return Err((
            "the beam's stiffness matrix is singular in practice (a piece of beam far shorter than the rest?)".into(),
            Some("move patch edges apart from each other and from the clamp by more than a few micrometres, or change elements".into()),
        ));
    }
    let phi_static: Vec<f64> = us.iter().map(|&v| v / comp).collect();
    let (w2, v0) = lowest_two_modes(fe, &us).map_err(|_| {
        (
            "the beam's stiffness matrix is singular in practice (a piece of beam far shorter than the rest?)".into(),
            Some("move patch edges apart from each other and from the clamp by more than a few micrometres, or change elements".into()),
        )
    })?;
    let cv = dot(&c, &v0);
    let phi_mode: Vec<f64> = v0.iter().map(|&v| v / cv).collect();
    Ok(Shapes { phi_static, phi_mode, w2, static_stiffness: 1.0 / comp })
}

fn full_phi(phi: &[f64]) -> Vec<f64> {
    let mut q = Vec::with_capacity(phi.len() + 2);
    q.push(0.0);
    q.push(0.0);
    q.extend_from_slice(phi);
    q
}

fn curvature(fe: &FeModel, phi: &[f64]) -> Vec<[f64; 2]> {
    let q = full_phi(phi);
    let ne = fe.nodes.len() - 1;
    let mut out = Vec::with_capacity(ne);
    for e in 0..ne {
        let le = fe.nodes[e + 1] - fe.nodes[e];
        let (w1, t1, w2, t2) = (q[2 * e], q[2 * e + 1], q[2 * e + 2], q[2 * e + 3]);
        let k0 = (-6.0 * w1 - 4.0 * le * t1 + 6.0 * w2 - 2.0 * le * t2) / (le * le);
        let k1 = (6.0 * w1 + 2.0 * le * t1 - 6.0 * w2 + 4.0 * le * t2) / (le * le);
        out.push([k0, k1]);
    }
    out
}

fn slope_at(fe: &FeModel, q: &[f64], x: f64) -> f64 {
    let mut best_j = 0;
    let mut best_d = f64::INFINITY;
    for (j, &xj) in fe.nodes.iter().enumerate() {
        let d = (xj - x).abs();
        if d < best_d {
            best_d = d;
            best_j = j;
        }
    }
    q[2 * best_j + 1]
}

struct PatchElem {
    patch: String,
    face: &'static str,
    theta: f64,
    cap: f64,
}

struct Lumped {
    stiffness: f64,
    effective_mass: f64,
    beam_share: f64,
    forcing_mass: f64,
    theta: f64,
    capacitance: Option<f64>,
    coupling_k2: f64,
    sc_freq: f64,
    oc_freq: f64,
    elements: Vec<PatchElem>,
}

fn lump(fe: &FeModel, g: &Config, phi: &[f64]) -> Lumped {
    // Compute K = phi^T K phi element-by-element via int EI (w'')^2 dx to avoid cancellation.
    let kap = curvature(fe, phi);
    let mut k = 0.0;
    for e in 0..(fe.nodes.len() - 1) {
        let le = fe.nodes[e + 1] - fe.nodes[e];
        let [k0, k1] = kap[e];
        k += fe.sec[e].ei * (le / 3.0) * (k0 * k0 + k0 * k1 + k1 * k1);
    }
    let meff = fe.m_mat.quad(phi);
    let mshare = fe.mb_mat.quad(phi);
    let q = full_phi(phi);
    let mut force = 0.0;
    for e in 0..(fe.nodes.len() - 1) {
        let le = fe.nodes[e + 1] - fe.nodes[e];
        let m = fe.sec[e].m;
        force += m * (0.5 * le * (q[2 * e] + q[2 * e + 2]) + le * le / 12.0 * (q[2 * e + 1] - q[2 * e + 3]));
    }
    force += g.mt;
    let mut elems = Vec::new();
    for p in &g.patches {
        for &f in &p.faces {
            let mut th = 0.0;
            for (a, b, s) in &fe.pieces {
                let lo = a.max(p.x0);
                let hi = b.min(p.x1);
                if hi - lo <= 1e-12 * g.length {
                    continue;
                }
                if let Some(lay) = s.layers.iter().find(|l| matches!(&l.tag, LayerTag::Patch(nm, fc) if nm == &p.name && *fc == f)) {
                    let zc = 0.5 * (lay.z0 + lay.z1);
                    th += p.e31 * lay.b * (zc - s.zn) * (slope_at(fe, &q, hi) - slope_at(fe, &q, lo));
                }
            }
            let ci = p.eps_s * (p.n as f64) * p.bp * p.lp / p.hp;
            elems.push(PatchElem { patch: p.name.clone(), face: f, theta: th.abs(), cap: ci });
        }
    }
    let (cap, th) = if !elems.is_empty() {
        if g.wiring == "parallel" {
            let c: f64 = elems.iter().map(|e| e.cap).sum();
            let t: f64 = elems.iter().map(|e| e.theta).sum();
            (Some(c), t)
        } else {
            let c = 1.0 / elems.iter().map(|e| 1.0 / e.cap).sum::<f64>();
            let t = c * elems.iter().map(|e| e.theta / e.cap).sum::<f64>();
            (Some(c), t)
        }
    } else {
        (None, 0.0)
    };
    let k2 = match cap {
        Some(c) if c > 0.0 => th * th / (k * c),
        _ => 0.0,
    };
    let fsc = (k / meff).sqrt() / (2.0 * PI);
    let foc = fsc * (1.0 + k2).sqrt();
    Lumped {
        stiffness: k,
        effective_mass: meff,
        beam_share: mshare,
        forcing_mass: force,
        theta: th,
        capacitance: cap,
        coupling_k2: k2,
        sc_freq: fsc,
        oc_freq: foc,
        elements: elems,
    }
}

struct StrainInfo {
    stress_pa_per_m: f64,
    stress_at_m: f64,
    bare_pa_per_m: f64,
    bare_at_m: f64,
    patch: std::collections::BTreeMap<(String, &'static str), (f64, f64)>,
    profile: Vec<(f64, f64, f64, f64, f64)>,
    cancel: Vec<String>,
}

fn compute_strains(fe: &FeModel, g: &Config, phi: &[f64]) -> StrainInfo {
    let kap = curvature(fe, phi);
    let ne = fe.nodes.len() - 1;
    let mut best = (0.0f64, 0.0f64);
    let mut bare = (0.0f64, 0.0f64);
    let mut prof = Vec::with_capacity(ne);
    let mut pstrain: std::collections::BTreeMap<(String, &'static str), (f64, f64)> = Default::default();
    let i_bare = g.b * g.h.powi(3) / 12.0;

    for e in 0..ne {
        let s = &fe.sec[e];
        let arm = s.zn.max(g.h - s.zn);
        let kmax = kap[e][0].abs().max(kap[e][1].abs());
        let sig = g.e_pa * kmax * arm;
        let xm = if kap[e][0].abs() >= kap[e][1].abs() { fe.nodes[e] } else { fe.nodes[e + 1] };
        if sig > best.0 {
            best = (sig, xm);
        }
        let sig_bare = s.ei * kmax * (0.5 * g.h) / i_bare;
        if sig_bare > bare.0 {
            bare = (sig_bare, xm);
        }
        prof.push((fe.nodes[e], fe.nodes[e + 1], kap[e][0], kap[e][1], sig));
        for lay in &s.layers {
            if let LayerTag::Patch(nm, fc) = &lay.tag {
                let zo = if *fc == "top" { lay.z1 } else { lay.z0 };
                let eps = kmax * (zo - s.zn).abs();
                let key = (nm.clone(), *fc);
                if eps > pstrain.get(&key).map(|v| v.0).unwrap_or(0.0) {
                    pstrain.insert(key, (eps, xm));
                }
            }
        }
    }
    let mut cancel = Vec::new();
    for p in &g.patches {
        let mut kmin = f64::INFINITY;
        let mut kmax = f64::NEG_INFINITY;
        let mut any = false;
        for e in 0..ne {
            if fe.nodes[e] >= p.x0 - 1e-12 && fe.nodes[e + 1] <= p.x1 + 1e-12 {
                any = true;
                for &kv in &kap[e] {
                    kmin = kmin.min(kv);
                    kmax = kmax.max(kv);
                }
            }
        }
        if any {
            let amax = kmax.abs().max(kmin.abs());
            if kmax > 1e-3 * amax && kmin < -1e-3 * amax {
                cancel.push(p.name.clone());
            }
        }
    }
    StrainInfo {
        stress_pa_per_m: best.0,
        stress_at_m: best.1,
        bare_pa_per_m: bare.0,
        bare_at_m: bare.1,
        patch: pstrain,
        profile: prof,
        cancel,
    }
}

fn add_oriented_box(
    sc: &mut Scene,
    name: &str,
    center: [f64; 3],
    axes: [[f64; 3]; 3],
    half: [f64; 3],
    color: Rgb,
) {
    let corner = |sx: f64, sy: f64, sz: f64| -> [f32; 3] {
        let mut p = [0.0f32; 3];
        for k in 0..3 {
            p[k] = (center[k] + sx * half[0] * axes[0][k] + sy * half[1] * axes[1][k] + sz * half[2] * axes[2][k]) as f32;
        }
        p
    };
    let v = [
        corner(-1.0, -1.0, -1.0),
        corner(1.0, -1.0, -1.0),
        corner(1.0, 1.0, -1.0),
        corner(-1.0, 1.0, -1.0),
        corner(-1.0, -1.0, 1.0),
        corner(1.0, -1.0, 1.0),
        corner(1.0, 1.0, 1.0),
        corner(-1.0, 1.0, 1.0),
    ];
    let mut m = Mesh::new(name);
    let c = [color; 4];
    m.quad([v[4], v[5], v[6], v[7]], c);
    m.quad([v[0], v[3], v[2], v[1]], c);
    m.quad([v[0], v[1], v[5], v[4]], c);
    m.quad([v[2], v[3], v[7], v[6]], c);
    m.quad([v[1], v[2], v[6], v[5]], c);
    m.quad([v[3], v[0], v[4], v[7]], c);
    sc.meshes.push(m);
    let edge_idx = [
        (0, 1), (1, 2), (2, 3), (3, 0),
        (4, 5), (5, 6), (6, 7), (7, 4),
        (0, 4), (1, 5), (2, 6), (3, 7),
    ];
    let mut lpos = Vec::with_capacity(24);
    for (a, b) in edge_idx {
        lpos.push(v[a]);
        lpos.push(v[b]);
    }
    sc.lines.push(Lines { name: format!("{name}_edges"), positions: lpos, color: [30, 34, 40] });
}

fn build_scene(fe: &FeModel, g: &Config, phi: &[f64], swing_m: f64) -> Value {
    let mut sc = Scene::new("Piezo cantilever", "mm");
    let x = &fe.nodes;
    let q = full_phi(phi);
    let w: Vec<f64> = (0..x.len()).map(|j| q[2 * j] * swing_m).collect();
    let th: Vec<f64> = (0..x.len()).map(|j| q[2 * j + 1] * swing_m).collect();
    let kap = curvature(fe, phi);
    let mut eps_n = vec![0.0f64; x.len()];
    for e in 0..(x.len() - 1) {
        let s = &fe.sec[e];
        let arm = (s.zmax - s.zn).max(s.zn - s.zmin);
        eps_n[e] = eps_n[e].max((kap[e][0] * swing_m).abs() * arm);
        eps_n[e + 1] = eps_n[e + 1].max((kap[e][1] * swing_m).abs() * arm);
    }
    let top = eps_n.iter().copied().fold(0.0f64, f64::max);
    let top = if top > 0.0 { top } else { 1.0 };
    sc.legend = Some(Legend {
        title: "surface strain at the drawn swing".into(),
        unit: "µε".into(),
        min: 0.0,
        max: top * 1e6,
        bands: 12,
    });
    let mm = 1000.0;

    let add_slab = |sc: &mut Scene, name: &str, z0: f64, z1: f64, ylo: f64, yhi: f64, xa: f64, xb: f64| {
        let idx: Vec<usize> = (0..x.len()).filter(|&j| x[j] >= xa - 1e-12 && x[j] <= xb + 1e-12).collect();
        if idx.len() < 2 {
            return;
        }
        let pt = |j: usize, z: f64, y: f64| -> [f32; 3] {
            let (c, s) = (th[j].cos(), th[j].sin());
            [((x[j] - z * s) * mm) as f32, ((w[j] + z * c) * mm) as f32, (y * mm) as f32]
        };
        let ring = [(z0, ylo), (z1, ylo), (z1, yhi), (z0, yhi)];
        let mut p_pts: Vec<[f32; 3]> = Vec::with_capacity(idx.len() * 4);
        let mut c_cols: Vec<Rgb> = Vec::with_capacity(idx.len() * 4);
        for &j in &idx {
            let col = band_color(eps_n[j] / top, 12);
            for &(z, y) in &ring {
                p_pts.push(pt(j, z, y));
                c_cols.push(col);
            }
        }
        let n = idx.len();
        let mut m = Mesh::new(name);
        for a in 0..(n - 1) {
            for f in 0..4 {
                let i0 = a * 4 + f;
                let i1 = a * 4 + (f + 1) % 4;
                let j0 = (a + 1) * 4 + f;
                let j1 = (a + 1) * 4 + (f + 1) % 4;
                m.quad([p_pts[i0], p_pts[j0], p_pts[j1], p_pts[i1]], [c_cols[i0], c_cols[j0], c_cols[j1], c_cols[i1]]);
            }
        }
        for (a, sgn) in [(0usize, -1), (n - 1, 1)] {
            let k0 = a * 4;
            if sgn > 0 {
                m.quad([p_pts[k0], p_pts[k0 + 1], p_pts[k0 + 2], p_pts[k0 + 3]], [c_cols[k0], c_cols[k0 + 1], c_cols[k0 + 2], c_cols[k0 + 3]]);
            } else {
                m.quad([p_pts[k0], p_pts[k0 + 3], p_pts[k0 + 2], p_pts[k0 + 1]], [c_cols[k0], c_cols[k0 + 3], c_cols[k0 + 2], c_cols[k0 + 1]]);
            }
        }
        sc.meshes.push(m);
        if name != "beam" {
            let mut seg = Vec::new();
            for f in 0..4 {
                for a in 0..(n - 1) {
                    seg.push(p_pts[a * 4 + f]);
                    seg.push(p_pts[(a + 1) * 4 + f]);
                }
            }
            for a in [0, n - 1] {
                for f in 0..4 {
                    seg.push(p_pts[a * 4 + f]);
                    seg.push(p_pts[a * 4 + (f + 1) % 4]);
                }
            }
            sc.lines.push(Lines { name: format!("{name}_edges"), positions: seg, color: [30, 34, 40] });
        }
    };

    let b = g.b;
    add_slab(&mut sc, "beam", 0.0, g.h, -0.5 * b, 0.5 * b, 0.0, g.length);
    for p in &g.patches {
        for &f in &p.faces {
            for k in 0..p.n {
                let y0 = -0.5 * (p.n as f64) * p.bp + (k as f64) * p.bp;
                let (z0, z1) = if f == "top" {
                    (g.h + g.hb, g.h + g.hb + p.hp)
                } else {
                    (-g.hb - p.hp, -g.hb)
                };
                let nm = if p.n > 1 {
                    format!("{}_{}_{}", p.name, f, k + 1)
                } else {
                    format!("{}_{}", p.name, f)
                };
                add_slab(&mut sc, &nm, z0, z1, y0, y0 + p.bp, p.x0, p.x1);
            }
        }
    }
    if g.mt > 0.0 {
        let side = (g.mt / 7900.0).cbrt();
        let wl = *w.last().unwrap_or(&0.0);
        let tl = *th.last().unwrap_or(&0.0);
        let cx = (g.length + g.e_off * tl.cos()) * mm;
        let cy = (wl + g.e_off * tl.sin() + 0.5 * g.h) * mm;
        add_oriented_box(
            &mut sc,
            "tip_mass",
            [cx, cy, 0.0],
            [[tl.cos(), tl.sin(), 0.0], [-tl.sin(), tl.cos(), 0.0], [0.0, 0.0, 1.0]],
            [0.5 * side * mm; 3],
            [150, 152, 158],
        );
    }
    add_oriented_box(
        &mut sc,
        "clamp",
        [-2.5, 0.5 * g.h * mm, 0.0],
        [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
        [2.5, (4.0 * g.h * mm).max(3.0), 0.5 * b * mm * 1.3],
        [90, 94, 100],
    );
    sc.lines.push(Lines {
        name: "rest_line".into(),
        positions: vec![
            [0.0, (0.5 * g.h * mm) as f32, (0.5 * b * mm) as f32],
            [(g.length * mm) as f32, (0.5 * g.h * mm) as f32, (0.5 * b * mm) as f32],
        ],
        color: [120, 120, 130],
    });
    let glb = sc.to_glb().unwrap_or_else(|e| fail(&format!("failed to build scene.glb: {e}"), None));
    std::fs::write(out("scene.glb"), glb).unwrap_or_else(|e| fail(&format!("cannot write scene.glb: {e}"), None));
    json!({
        "file": "scene.glb",
        "triangles": sc.triangle_count(),
        "drawn_swing_mm": swing_m * 1000.0,
        "legend_max_ue": top * 1e6
    })
}

fn main() {
    let req = Request::read();
    let mut g = match read_inputs(&req.inputs) {
        Ok(cfg) => cfg,
        Err((e, h)) => fail(&e, h.as_deref()),
    };
    let mut warnings: Vec<String> = Vec::new();
    let mut tuned: Option<f64> = None;

    if let Some(v) = req.inputs.get("tune_length_to_Hz")
        && !v.is_null()
    {
        let ft = match fnum_map(&req.inputs, "tune_length_to_Hz", None, true, None) {
            Ok(x) => x,
            Err((e, h)) => fail(&e, h.as_deref()),
        };
        let (mut lo, hi) = if let Some(arr) = req.inputs.get("tune_length_range_m") {
            let a = arr.as_array().unwrap_or_else(|| fail("tune_length_range_m must be [shortest, longest] in metres", None));
            if a.len() != 2 {
                fail("tune_length_range_m must be [shortest, longest] in metres", None);
            }
            (
                a[0].as_f64().unwrap_or_else(|| fail("tune_length_range_m must hold numbers", None)),
                a[1].as_f64().unwrap_or_else(|| fail("tune_length_range_m must hold numbers", None)),
            )
        } else {
            (0.5 * g.length, 2.0 * g.length)
        };
        let max_p = g.patches.iter().map(|p| p.x1).fold(1e-6f64, f64::max);
        lo = lo.max(max_p);

        let eval_err = |len: f64| -> Result<f64, String> {
            let mut gg = g.clone();
            gg.length = len;
            gg.snapped.clear();
            check_geometry(&mut gg).map_err(|(e, _)| e)?;
            let fe = build(&gg);
            let sh = solve_shapes(&fe, &gg).map_err(|(e, _)| e)?;
            let phi = if gg.shape == "mode" { &sh.phi_mode } else { &sh.phi_static };
            Ok(lump(&fe, &gg, phi).sc_freq - ft)
        };
        let flo = eval_err(lo).unwrap_or_else(|e| fail(&e, None));
        let fhi = eval_err(hi).unwrap_or_else(|e| fail(&e, None));
        if flo * fhi > 0.0 {
            fail(
                &format!(
                    "no free length between {:.4} and {:.4} mm gives {ft} Hz (from {:.4} to {:.4} Hz)",
                    lo * 1000.0,
                    hi * 1000.0,
                    flo + ft,
                    fhi + ft
                ),
                Some("widen tune_length_range_m, or change the tip mass or thickness"),
            );
        }
        g.length = brentq(eval_err, lo, hi, 1e-12, 1e-13).unwrap_or_else(|e| fail(&e, None));
        tuned = Some(ft);
    }

    if let Err((e, h)) = check_geometry(&mut g) {
        fail(&e, h.as_deref());
    }
    let fe = build(&g);
    let sh = match solve_shapes(&fe, &g) {
        Ok(s) => s,
        Err((e, h)) => fail(&e, h.as_deref()),
    };
    let res_mode = lump(&fe, &g, &sh.phi_mode);
    let res_static = lump(&fe, &g, &sh.phi_static);
    let (main_res, other_res, phi_main) = if g.shape == "mode" {
        (&res_mode, &res_static, &sh.phi_mode)
    } else {
        (&res_static, &res_mode, &sh.phi_static)
    };
    let st = compute_strains(&fe, &g, phi_main);
    let beam_mass: f64 = fe.pieces.iter().map(|(a, b, s)| s.m * (b - a)).sum();
    let stress_per_mm = st.stress_pa_per_m / 1e9;

    let limit = if req.inputs.get("strain_limit").is_some_and(|v| !v.is_null()) {
        match fnum_map(&req.inputs, "strain_limit", None, true, None) {
            Ok(x) => Some(x),
            Err((e, h)) => fail(&e, h.as_deref()),
        }
    } else {
        None
    };
    let swing = if req.inputs.get("swing_mm").is_some_and(|v| !v.is_null()) {
        match fnum_map(&req.inputs, "swing_mm", None, false, Some(0.0)) {
            Ok(x) => Some(x),
            Err((e, h)) => fail(&e, h.as_deref()),
        }
    } else {
        None
    };

    let mut ptab = Map::new();
    let mut worst_strain = 0.0f64;
    for p in &g.patches {
        for &f in &p.faces {
            let el = main_res.elements.iter().find(|e| e.patch == p.name && e.face == f).unwrap();
            let (eps, xm) = st.patch.get(&(p.name.clone(), f)).copied().unwrap_or((0.0, 0.0));
            let mut row = Map::new();
            row.insert("material".into(), json!(p.material));
            row.insert("face".into(), json!(f));
            row.insert("count".into(), json!(p.n));
            row.insert("start_mm".into(), finite_json(p.x0 * 1000.0));
            row.insert("end_mm".into(), finite_json(p.x1 * 1000.0));
            row.insert("thickness_mm".into(), finite_json(p.hp * 1000.0));
            row.insert("theta_N_per_V".into(), finite_json(el.theta));
            row.insert("capacitance_F".into(), finite_json(el.cap));
            row.insert("k31_sq".into(), finite_json(p.k31_sq));
            row.insert("eps33S_F_per_m".into(), finite_json(p.eps_s));
            row.insert("e31_C_per_m2".into(), finite_json(p.e31));
            row.insert("strain_per_mm".into(), finite_json(eps / 1000.0));
            row.insert("strain_peak_at_mm".into(), finite_json(xm * 1000.0));
            worst_strain = worst_strain.max(eps / 1000.0);
            if let Some(sw) = swing {
                let s_sw = eps / 1000.0 * sw;
                row.insert("strain_at_swing".into(), finite_json(s_sw));
                if let Some(lim) = limit {
                    row.insert("ok".into(), json!(s_sw <= lim));
                }
            }
            ptab.insert(format!("{}_{}", p.name, f), Value::Object(row));
        }
    }

    let mut secs = Map::new();
    for (k, (a, b, s)) in fe.pieces.iter().enumerate() {
        let lay_str: Vec<String> = s
            .layers
            .iter()
            .map(|l| match &l.tag {
                LayerTag::Beam => "beam".to_string(),
                LayerTag::Bond => "bond".to_string(),
                LayerTag::Patch(nm, fc) => format!("{nm} {fc}"),
            })
            .collect();
        secs.insert(
            format!("S{}", k + 1),
            json!({
                "from_mm": a * 1000.0,
                "to_mm": b * 1000.0,
                "neutral_axis_mm": s.zn * 1000.0,
                "EI_Nm2": s.ei,
                "mass_per_m_kg": s.m,
                "layers": lay_str.join(" + ")
            }),
        );
    }

    warnings.extend(g.snapped.iter().cloned());
    for nm in &st.cancel {
        warnings.push(format!("the curvature changes sign under patch {nm}: its charge partly cancels (theta counts the net)"));
    }
    let ratio = main_res.forcing_mass / main_res.effective_mass;
    if (ratio - 1.0).abs() > 0.02 {
        warnings.push(format!(
            "the forcing mass is {ratio:.4} x the effective mass: dynamics uses one mass for both, so scale its base vibration by forcing_ratio (dynamics.velocity_rms_mmps does it when base_velocity_rms_mmps is given)"
        ));
    }
    let split = (main_res.sc_freq / other_res.sc_freq - 1.0).abs() * 100.0;
    if g.shape == "static" && split > 1.0 {
        warnings.push(format!("the static shape's frequency is {split:.3} % from the first mode's: use shape=mode"));
    }
    if g.e_off > 0.0 && g.jt == 0.0 {
        warnings.push("the tip mass sits beyond the end but has no rotary inertia (tip_inertia_kg_m2): it is a point at its centre".into());
    }
    for p in &g.patches {
        if p.hp > 0.5 * g.h && p.e_pa > 0.2 * g.e_pa {
            warnings.push(format!(
                "patch {} is thick and stiff against the beam: the result leans on a perfect bond; shear lag in a real bond line and peel at the patch's ends are not modelled",
                p.name
            ));
            break;
        }
    }
    for p in &g.patches {
        if p.x0 <= 1e-12 {
            warnings.push(format!(
                "patch {} starts at the clamp: the clamp's own compliance and the stress at the clamp edge are not modelled",
                p.name
            ));
            break;
        }
    }
    if swing.is_some() && limit.is_none() && !g.patches.is_empty() {
        warnings.push("no strain_limit given: the patch's strain is not judged".into());
    }

    let mut dyn_map = Map::new();
    if let Some(c) = main_res.capacitance {
        dyn_map.insert("theta_N_per_V".into(), finite_json(main_res.theta));
        dyn_map.insert("capacitance_F".into(), finite_json(c));
    }
    dyn_map.insert("stiffness_N_per_m".into(), finite_json(main_res.stiffness));
    dyn_map.insert("mass_kg".into(), finite_json(main_res.effective_mass));
    if req.inputs.get("base_velocity_rms_mmps").is_some_and(|v| !v.is_null()) {
        let v = match fnum_map(&req.inputs, "base_velocity_rms_mmps", None, false, Some(0.0)) {
            Ok(x) => x,
            Err((e, h)) => fail(&e, h.as_deref()),
        };
        dyn_map.insert("velocity_rms_mmps".into(), finite_json(v * ratio));
    }

    let mut values = Map::new();
    values.insert("length_m".into(), finite_json(g.length));
    values.insert("shape".into(), json!(g.shape));
    values.insert("theta_N_per_V".into(), finite_json(main_res.theta));
    values.insert("capacitance_F".into(), main_res.capacitance.map(finite_json).unwrap_or(Value::Null));
    values.insert("stiffness_N_per_m".into(), finite_json(main_res.stiffness));
    values.insert("effective_mass_kg".into(), finite_json(main_res.effective_mass));
    values.insert("beam_share_kg".into(), finite_json(main_res.beam_share));
    values.insert("forcing_mass_kg".into(), finite_json(main_res.forcing_mass));
    values.insert("forcing_ratio".into(), finite_json(ratio));
    values.insert("coupling_k2".into(), finite_json(main_res.coupling_k2));
    values.insert("sc_frequency_Hz".into(), finite_json(main_res.sc_freq));
    values.insert("oc_frequency_Hz".into(), finite_json(main_res.oc_freq));
    values.insert("frequency_split_pct".into(), finite_json((main_res.oc_freq / main_res.sc_freq - 1.0) * 100.0));
    values.insert("static_stiffness_N_per_m".into(), finite_json(sh.static_stiffness));
    values.insert("second_mode_Hz".into(), finite_json(sh.w2[1].sqrt() / (2.0 * PI)));
    values.insert("stress_per_mm_MPa".into(), finite_json(stress_per_mm));
    values.insert("stress_peak_at_mm".into(), finite_json(st.stress_at_m * 1000.0));
    values.insert("stress_per_mm_bare_MPa".into(), finite_json(st.bare_pa_per_m / 1e9));
    values.insert("stress_bare_peak_at_mm".into(), finite_json(st.bare_at_m * 1000.0));
    values.insert("patch_strain_per_mm".into(), finite_json(worst_strain));
    values.insert("beam_mass_kg".into(), finite_json(beam_mass));
    values.insert("tip_mass_kg".into(), finite_json(g.mt));
    values.insert("wiring".into(), json!(g.wiring));
    values.insert("patches".into(), Value::Object(ptab));
    values.insert("sections".into(), Value::Object(secs));
    values.insert(
        "other_shape".into(),
        json!({
            "shape": if g.shape == "mode" { "static" } else { "mode" },
            "sc_frequency_Hz": other_res.sc_freq,
            "oc_frequency_Hz": other_res.oc_freq,
            "effective_mass_kg": other_res.effective_mass,
            "stiffness_N_per_m": other_res.stiffness,
            "theta_N_per_V": other_res.theta,
            "coupling_k2": other_res.coupling_k2,
            "frequency_difference_pct": (other_res.sc_freq / main_res.sc_freq - 1.0) * 100.0
        }),
    );
    values.insert("dynamics".into(), Value::Object(dyn_map));
    values.insert(
        "fatigue".into(),
        json!({
            "alternating_per_mm_MPa": st.bare_pa_per_m / 1e9,
            "alternating_per_mm_bonded_MPa": stress_per_mm
        }),
    );
    if let Some(ft) = tuned {
        values.insert("tuned_to_Hz".into(), finite_json(ft));
    }
    let mut strain_ok = true;
    if let Some(sw) = swing {
        values.insert("swing_mm".into(), finite_json(sw));
        values.insert("stress_at_swing_MPa".into(), finite_json(stress_per_mm * sw));
        values.insert("stress_at_swing_bare_MPa".into(), finite_json(st.bare_pa_per_m / 1e9 * sw));
        values.insert("patch_strain_at_swing".into(), finite_json(worst_strain * sw));
        if let Some(lim) = limit {
            strain_ok = worst_strain * sw <= lim;
            values.insert("strain_limit".into(), finite_json(lim));
            values.insert("strain_ok".into(), json!(strain_ok));
            if !strain_ok {
                warnings.push(format!(
                    "the patch strain at {sw} mm is {:.4} µε, over the {:.4} µε limit",
                    worst_strain * sw * 1e6,
                    lim * 1e6
                ));
            }
        }
    }
    values.insert("warnings".into(), json!(warnings));
    values.insert("ok".into(), json!(strain_ok));

    // Write out/shape.csv
    let mut csv_buf = String::from("x_mm,w_per_unit,slope_per_m,curvature_per_m2_start,curvature_per_m2_end,beam_stress_MPa_per_mm\n");
    let q = full_phi(phi_main);
    for (j, &(xa, _xb, k0, k1, sig)) in st.profile.iter().enumerate() {
        let _ = writeln!(
            csv_buf,
            "{:.6},{:.9e},{:.9e},{:.9e},{:.9e},{:.9e}",
            xa * 1000.0,
            q[2 * j],
            q[2 * j + 1],
            k0,
            k1,
            sig / 1e9
        );
    }
    std::fs::write(out("shape.csv"), csv_buf).unwrap_or_else(|e| fail(&format!("cannot write shape.csv: {e}"), None));

    let draw = swing.unwrap_or(0.1 * g.length * 1000.0) / 1000.0;
    values.insert("scene".into(), build_scene(&fe, &g, phi_main, draw));
    done(Value::Object(values));
}
