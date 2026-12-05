#![forbid(unsafe_code)]
//! Elastic network models on C-alpha atoms.
//!
//! GNM (Gaussian network model): Kirchhoff matrix K (K_ij = -1 for a pair within the cutoff,
//! K_ii = number of contacts). <dR_i^2> = (3 kB T / gamma) [K^+]_ii.
//! ANM (anisotropic network model): 3N x 3N Hessian of harmonic springs of constant gamma between
//! pairs within the cutoff, H_ij = -gamma n n^T (n the unit vector i -> j), H_ii = -sum_j H_ij.
//! <dR_i^2> = kB T tr([H^+]_ii).
//! B-factor: B_i = (8 pi^2 / 3) <dR_i^2>. Collectivity (Bruschweiler 1995):
//! kappa = exp(-sum_i p_i ln p_i) / N with p_i the share of the squared mode on node i.
//! Eigenvalues by Householder tridiagonalisation and implicit QL (the EISPACK tred2/tql2 pair as
//! written in the public-domain JAMA library).

use bench_protocol::{Request, done, fail, out};
use bench_science::pdb::parse_structure;
use bench_science::{finite_json, read_text_or_file};
use serde_json::{Map, Value, json};
use std::fmt::Write as _;

/// Boltzmann constant, J/K (CODATA 2018, exact).
const K_B: f64 = 1.380649e-23;
const MAX_GNM_NODES: usize = 1500;
const MAX_ANM_NODES: usize = 500;
/// An eigenvalue below this share of the largest one is a zero mode.
const ZERO_REL: f64 = 1e-9;

struct Node {
    chain: String,
    res_seq: i32,
    res_name: String,
    pos: [f64; 3],
    b: f64,
}

impl Node {
    fn label(&self) -> String {
        format!("{}:{}{}", self.chain, self.res_name, self.res_seq)
    }
}

/// Eigenvalues (ascending) and eigenvectors of a symmetric matrix given row-major.
/// Eigenvector `k` is `vecs[k*n..(k+1)*n]`.
fn sym_eig(a: &[f64], n: usize) -> Result<(Vec<f64>, Vec<f64>), String> {
    if n == 0 {
        return Ok((vec![], vec![]));
    }
    if n == 1 {
        return Ok((vec![a[0]], vec![1.0]));
    }
    // v is column-major: V[i][j] lives at v[j*n + i], so that columns are contiguous.
    let ix = move |i: usize, j: usize| j * n + i;
    let mut v = vec![0.0_f64; n * n];
    for i in 0..n {
        for j in 0..n {
            v[ix(i, j)] = 0.5 * (a[i * n + j] + a[j * n + i]);
        }
    }
    let mut d = vec![0.0_f64; n];
    let mut e = vec![0.0_f64; n];

    // Householder reduction to tridiagonal form (tred2).
    for j in 0..n {
        d[j] = v[ix(n - 1, j)];
    }
    for i in (1..n).rev() {
        let mut scale = 0.0;
        let mut h = 0.0;
        for k in 0..i {
            scale += d[k].abs();
        }
        if scale == 0.0 {
            e[i] = d[i - 1];
            for j in 0..i {
                d[j] = v[ix(i - 1, j)];
                v[ix(i, j)] = 0.0;
                v[ix(j, i)] = 0.0;
            }
        } else {
            for k in 0..i {
                d[k] /= scale;
                h += d[k] * d[k];
            }
            let mut f = d[i - 1];
            let mut g = h.sqrt();
            if f > 0.0 {
                g = -g;
            }
            e[i] = scale * g;
            h -= f * g;
            d[i - 1] = f - g;
            for j in 0..i {
                e[j] = 0.0;
            }
            for j in 0..i {
                f = d[j];
                v[ix(j, i)] = f;
                g = e[j] + v[ix(j, j)] * f;
                for k in (j + 1)..i {
                    g += v[ix(k, j)] * d[k];
                    e[k] += v[ix(k, j)] * f;
                }
                e[j] = g;
            }
            f = 0.0;
            for j in 0..i {
                e[j] /= h;
                f += e[j] * d[j];
            }
            let hh = f / (h + h);
            for j in 0..i {
                e[j] -= hh * d[j];
            }
            for j in 0..i {
                f = d[j];
                g = e[j];
                for k in j..i {
                    v[ix(k, j)] -= f * e[k] + g * d[k];
                }
                d[j] = v[ix(i - 1, j)];
                v[ix(i, j)] = 0.0;
            }
        }
        d[i] = h;
    }
    // Accumulate the transformations.
    for i in 0..n - 1 {
        v[ix(n - 1, i)] = v[ix(i, i)];
        v[ix(i, i)] = 1.0;
        let h = d[i + 1];
        if h != 0.0 {
            for k in 0..=i {
                d[k] = v[ix(k, i + 1)] / h;
            }
            for j in 0..=i {
                let mut g = 0.0;
                for k in 0..=i {
                    g += v[ix(k, i + 1)] * v[ix(k, j)];
                }
                for k in 0..=i {
                    v[ix(k, j)] -= g * d[k];
                }
            }
        }
        for k in 0..=i {
            v[ix(k, i + 1)] = 0.0;
        }
    }
    for j in 0..n {
        d[j] = v[ix(n - 1, j)];
        v[ix(n - 1, j)] = 0.0;
    }
    v[ix(n - 1, n - 1)] = 1.0;
    e[0] = 0.0;

    // Implicit QL on the tridiagonal matrix (tql2).
    for i in 1..n {
        e[i - 1] = e[i];
    }
    e[n - 1] = 0.0;
    let mut f = 0.0_f64;
    let mut tst1 = 0.0_f64;
    let eps = f64::EPSILON;
    for l in 0..n {
        tst1 = tst1.max(d[l].abs() + e[l].abs());
        let mut m = l;
        while m < n - 1 {
            if e[m].abs() <= eps * tst1 {
                break;
            }
            m += 1;
        }
        if m > l {
            let mut iter = 0;
            loop {
                iter += 1;
                if iter > 300 {
                    return Err("the eigenvalue iteration did not converge".into());
                }
                let mut g = d[l];
                let mut p = (d[l + 1] - g) / (2.0 * e[l]);
                let mut r = p.hypot(1.0);
                if p < 0.0 {
                    r = -r;
                }
                d[l] = e[l] / (p + r);
                d[l + 1] = e[l] * (p + r);
                let dl1 = d[l + 1];
                let mut h = g - d[l];
                for i in (l + 2)..n {
                    d[i] -= h;
                }
                f += h;
                p = d[m];
                let mut c = 1.0_f64;
                let mut c2 = c;
                let mut c3 = c;
                let el1 = e[l + 1];
                let mut s = 0.0_f64;
                let mut s2 = 0.0_f64;
                for i in (l..m).rev() {
                    c3 = c2;
                    c2 = c;
                    s2 = s;
                    g = c * e[i];
                    h = c * p;
                    r = p.hypot(e[i]);
                    e[i + 1] = s * r;
                    s = e[i] / r;
                    c = p / r;
                    p = c * d[i] - s * g;
                    d[i + 1] = h + s * (c * g + s * d[i]);
                    let (lo, hi) = v.split_at_mut((i + 1) * n);
                    let col_i = &mut lo[i * n..(i + 1) * n];
                    let col_i1 = &mut hi[..n];
                    for k in 0..n {
                        let hk = col_i1[k];
                        col_i1[k] = s * col_i[k] + c * hk;
                        col_i[k] = c * col_i[k] - s * hk;
                    }
                }
                p = -s * s2 * c3 * el1 * e[l] / dl1;
                e[l] = s * p;
                d[l] = c * p;
                if e[l].abs() <= eps * tst1 {
                    break;
                }
            }
        }
        d[l] += f;
        e[l] = 0.0;
    }
    if d.iter().chain(v.iter()).any(|x| !x.is_finite()) {
        return Err("the eigenvalue solver produced a non-finite number".into());
    }
    let mut order: Vec<usize> = (0..n).collect();
    order.sort_by(|&p, &q| d[p].total_cmp(&d[q]));
    let vals: Vec<f64> = order.iter().map(|&k| d[k]).collect();
    let mut vecs = vec![0.0_f64; n * n];
    for (new, &old) in order.iter().enumerate() {
        vecs[new * n..(new + 1) * n].copy_from_slice(&v[old * n..(old + 1) * n]);
    }
    Ok((vals, vecs))
}

/// Number of connected pieces and the size and one member of the smallest.
fn components(n: usize, pairs: &[(usize, usize)]) -> (usize, usize, usize) {
    let mut adj = vec![Vec::new(); n];
    for &(i, j) in pairs {
        adj[i].push(j);
        adj[j].push(i);
    }
    let mut seen = vec![false; n];
    let mut count = 0;
    let mut smallest = (usize::MAX, 0);
    for start in 0..n {
        if seen[start] {
            continue;
        }
        count += 1;
        let mut size = 0;
        let mut stack = vec![start];
        seen[start] = true;
        while let Some(i) = stack.pop() {
            size += 1;
            for &j in &adj[i] {
                if !seen[j] {
                    seen[j] = true;
                    stack.push(j);
                }
            }
        }
        if size < smallest.0 {
            smallest = (size, start);
        }
    }
    (count, smallest.0, smallest.1)
}

fn pairs_within(nodes: &[Node], cutoff: f64) -> Vec<(usize, usize)> {
    let c2 = cutoff * cutoff;
    let mut pairs = Vec::new();
    for i in 0..nodes.len() {
        for j in (i + 1)..nodes.len() {
            let d2: f64 = (0..3).map(|k| (nodes[i].pos[k] - nodes[j].pos[k]).powi(2)).sum();
            if d2 <= c2 {
                pairs.push((i, j));
            }
        }
    }
    pairs
}

fn check_connected(nodes: &[Node], pairs: &[(usize, usize)], which: &str, input: &str, cutoff: f64) {
    let (count, size, member) = components(nodes.len(), pairs);
    if count > 1 {
        fail(
            &format!(
                "the {which} network falls into {count} separate pieces at {input} = {cutoff} Å (the smallest has {size} residue(s), one of them {}); its fluctuations are not defined",
                nodes[member].label()
            ),
            Some(&format!("raise {input} until every residue has a contact, or select one chain with `chain`")),
        );
    }
}

/// The squared amplitude on each node of mode `k`, averaged over every mode that shares its
/// eigenvalue (to 1e-8). Modes of one eigenvalue (a symmetric structure has them) span a space,
/// and which vectors of that space a solver returns hangs on rounding; the sum of their squared
/// amplitudes does not. So a degenerate mode's collectivity is that of its whole group, and it is
/// the same on every machine.
fn group_sq(vals: &[f64], k: usize, sq: &dyn Fn(usize) -> Vec<f64>) -> Vec<f64> {
    let same = |j: usize| (vals[j] - vals[k]).abs() <= 1e-8 * vals[k].abs().max(vals[j].abs());
    let (mut lo, mut hi) = (k, k);
    while lo > 0 && same(lo - 1) {
        lo -= 1;
    }
    while hi + 1 < vals.len() && same(hi + 1) {
        hi += 1;
    }
    let mut out = sq(lo);
    for j in (lo + 1)..=hi {
        for (o, x) in out.iter_mut().zip(sq(j)) {
            *o += x;
        }
    }
    let m = (hi - lo + 1) as f64;
    out.iter_mut().for_each(|o| *o /= m);
    out
}

/// Bruschweiler collectivity of a mode given the squared amplitude on each node.
fn collectivity(sq: &[f64]) -> f64 {
    let total: f64 = sq.iter().sum();
    if total <= 0.0 || sq.is_empty() {
        return f64::NAN;
    }
    let mut entropy = 0.0;
    for &s in sq {
        let p = s / total;
        if p > 0.0 {
            entropy -= p * p.ln();
        }
    }
    entropy.exp() / sq.len() as f64
}

fn pearson(x: &[f64], y: &[f64]) -> Option<f64> {
    let n = x.len() as f64;
    if x.len() < 3 {
        return None;
    }
    let mx = x.iter().sum::<f64>() / n;
    let my = y.iter().sum::<f64>() / n;
    let (mut sxx, mut syy, mut sxy) = (0.0, 0.0, 0.0);
    for (a, b) in x.iter().zip(y) {
        sxx += (a - mx).powi(2);
        syy += (b - my).powi(2);
        sxy += (a - mx) * (b - my);
    }
    if sxx <= 1e-24 * (mx * mx).max(1e-300) * n || syy <= 1e-24 * (my * my).max(1e-300) * n {
        return None;
    }
    Some(sxy / (sxx * syy).sqrt())
}

fn nums(xs: &[f64]) -> Value {
    Value::Array(xs.iter().map(|&x| finite_json(x)).collect())
}

fn opt(x: Option<f64>) -> Value {
    x.map(finite_json).unwrap_or(Value::Null)
}

/// What both models report from a spectrum: `vals` in the model's own unit (already times
/// `unit_scale`), `sq(k)` the squared amplitude per node of mode `k`, `msf` in Å^2.
struct Spectrum {
    zero: usize,
    nonzero: Vec<f64>,
    collectivity: Vec<f64>,
    fastest_collectivity: f64,
    variance_fraction: Vec<f64>,
    inverse_sum: f64,
    sum: f64,
}

fn main() {
    let req = Request::read();
    let model = req.str("model").unwrap_or("both").to_string();
    let (do_gnm, do_anm) = match model.as_str() {
        "both" => (true, true),
        "gnm" => (true, false),
        "anm" => (false, true),
        other => fail(&format!("unknown model '{other}'"), Some("use \"gnm\", \"anm\" or \"both\"")),
    };
    let gnm_cutoff = req.f64("gnm_cutoff_A").unwrap_or(7.0);
    let anm_cutoff = req.f64("anm_cutoff_A").unwrap_or(15.0);
    let gamma = req.f64("gamma_N_per_m").unwrap_or(1.0);
    let temperature = req.f64("temperature_K").unwrap_or(300.0);
    let n_modes = req.f64("n_modes").unwrap_or(10.0);
    for (name, x, hint) in [
        ("gnm_cutoff_A", gnm_cutoff, "a distance in Å above 0, e.g. 7"),
        ("anm_cutoff_A", anm_cutoff, "a distance in Å above 0, e.g. 15"),
        ("gamma_N_per_m", gamma, "a spring constant in N/m above 0, e.g. 1 (1 kcal/(mol Å^2) is 0.695 N/m)"),
        ("temperature_K", temperature, "an absolute temperature above 0 K, e.g. 300"),
    ] {
        if !(x.is_finite() && x > 0.0) {
            fail(&format!("{name} = {x} must be a positive number"), Some(hint));
        }
    }
    if !(n_modes.is_finite() && (1.0..=50.0).contains(&n_modes) && n_modes.fract() == 0.0) {
        fail(&format!("n_modes = {n_modes} must be a whole number from 1 to 50"), Some("e.g. n_modes=10"));
    }
    let n_modes = n_modes as usize;
    let chain = req.str("chain").unwrap_or("").trim().to_string();

    let text = read_text_or_file(&req, "structure_text", "structure_file")
        .unwrap_or_else(|e| fail(&e, Some("give PDB or mmCIF text in structure_text, or a file in structure_file")));
    // Only the first model of a multi-model (NMR) file.
    let first_model: String = {
        let mut keep = String::new();
        for line in text.lines() {
            if line.starts_with("ENDMDL") {
                break;
            }
            keep.push_str(line);
            keep.push('\n');
        }
        keep
    };
    let atoms = parse_structure(&first_model)
        .unwrap_or_else(|e| fail(&format!("cannot read the structure: {e}"), Some("give fixed-column PDB ATOM records or mmCIF _atom_site rows")));
    // C-alpha atoms: named CA, carbon, not the calcium ion (residue name CA). Modified residues
    // written as HETATM (MSE and the like) count.
    let is_ca = |a: &bench_science::pdb::Atom| a.name == "CA" && a.res_name != "CA" && a.element.eq_ignore_ascii_case("C");
    let mut chains_seen: Vec<String> = Vec::new();
    for a in atoms.iter().filter(|a| is_ca(a)) {
        if !chains_seen.contains(&a.chain) {
            chains_seen.push(a.chain.clone());
        }
    }
    let nodes: Vec<Node> = atoms
        .iter()
        .filter(|a| is_ca(a) && (chain.is_empty() || a.chain == chain))
        .map(|a| Node { chain: a.chain.clone(), res_seq: a.res_seq, res_name: a.res_name.clone(), pos: a.coord, b: a.b_factor })
        .collect();
    let n = nodes.len();
    if n < 2 {
        let have = if chains_seen.is_empty() { "the structure has no CA atoms".to_string() } else { format!("chains with CA atoms: {}", chains_seen.join(", ")) };
        fail(
            &format!("found {n} CA atom(s){}; an elastic network needs at least 2", if chain.is_empty() { String::new() } else { format!(" in chain '{chain}'") }),
            Some(&format!("{have}; leave `chain` empty to take every chain")),
        );
    }
    if nodes.iter().any(|a| a.pos.iter().any(|x| !x.is_finite())) {
        fail("a CA atom has a coordinate that is not a number", Some("check the x, y, z columns of the ATOM records"));
    }
    for i in 0..n {
        for j in (i + 1)..n {
            let d2: f64 = (0..3).map(|k| (nodes[i].pos[k] - nodes[j].pos[k]).powi(2)).sum();
            if d2 < 1e-4 {
                fail(
                    &format!("CA atoms {} and {} sit at the same point", nodes[i].label(), nodes[j].label()),
                    Some("remove the duplicate records (alternate locations or a repeated model) so every residue appears once"),
                );
            }
        }
    }
    if do_gnm && n > MAX_GNM_NODES {
        fail(&format!("{n} CA atoms: the GNM is limited to {MAX_GNM_NODES}"), Some("select one chain with `chain`"));
    }
    if do_anm && n > MAX_ANM_NODES {
        fail(
            &format!("{n} CA atoms: the ANM is limited to {MAX_ANM_NODES} (a {0} x {0} dense matrix)", 3 * MAX_ANM_NODES),
            Some("select one chain with `chain`, or run model=\"gnm\" (up to 1500 CA atoms)"),
        );
    }

    let kt_a2 = K_B * temperature * 1e20; // kB T in N/m * Å^2
    let b_of_msf = 8.0 * std::f64::consts::PI.powi(2) / 3.0;
    let b_file: Vec<f64> = nodes.iter().map(|a| a.b).collect();
    let b_file_mean = b_file.iter().sum::<f64>() / n as f64;
    let has_b = b_file.iter().all(|b| b.is_finite()) && b_file_mean > 0.0;

    let mut warnings: Vec<String> = Vec::new();
    let mut values = Map::new();
    values.insert("model".into(), json!(model));
    values.insert("residue_count".into(), json!(n));
    values.insert("chains".into(), json!(if chain.is_empty() { chains_seen.clone() } else { vec![chain.clone()] }));
    values.insert("file_bfactor_mean_A2".into(), if has_b { finite_json(b_file_mean) } else { Value::Null });
    if !has_b {
        warnings.push("the file carries no usable B-factors: correlations and fitted spring constants are null".into());
    }

    // Shared: turn eigenpairs into the summary of a spectrum.
    let summarise = |vals: &[f64], sq: &dyn Fn(usize) -> Vec<f64>| -> Spectrum {
        let top = vals.last().copied().unwrap_or(0.0).abs();
        let zero = vals.iter().filter(|&&x| x.abs() <= ZERO_REL * top).count();
        let nonzero: Vec<f64> = vals[zero..].to_vec();
        let inverse_sum: f64 = nonzero.iter().map(|x| 1.0 / x).sum();
        let shown = nonzero.len().min(n_modes);
        Spectrum {
            zero,
            collectivity: (0..shown).map(|k| collectivity(&group_sq(vals, zero + k, sq))).collect(),
            fastest_collectivity: if nonzero.is_empty() { f64::NAN } else { collectivity(&group_sq(vals, vals.len() - 1, sq)) },
            variance_fraction: nonzero.iter().take(shown).map(|x| (1.0 / x) / inverse_sum).collect(),
            inverse_sum,
            sum: vals.iter().sum(),
            nonzero,
        }
    };

    let mut gnm_msf: Option<Vec<f64>> = None;
    let mut gnm_mode1: Option<Vec<f64>> = None;
    let mut gnm_degree = vec![0usize; n];
    let mut hinge_flag = vec![false; n];
    let mut anm_msf: Option<Vec<f64>> = None;
    let mut anm_degree = vec![0usize; n];
    let mut network_ok = true;

    if do_gnm {
        let pairs = pairs_within(&nodes, gnm_cutoff);
        check_connected(&nodes, &pairs, "GNM", "gnm_cutoff_A", gnm_cutoff);
        let mut k = vec![0.0_f64; n * n];
        for &(i, j) in &pairs {
            k[i * n + j] = -1.0;
            k[j * n + i] = -1.0;
            k[i * n + i] += 1.0;
            k[j * n + j] += 1.0;
            gnm_degree[i] += 1;
            gnm_degree[j] += 1;
        }
        let trace: f64 = (0..n).map(|i| k[i * n + i]).sum();
        let (vals, vecs) = sym_eig(&k, n).unwrap_or_else(|e| fail(&format!("GNM: {e}"), Some("check the coordinates for a broken record")));
        let sq = |m: usize| -> Vec<f64> { vecs[m * n..(m + 1) * n].iter().map(|x| x * x).collect() };
        let sp = summarise(&vals, &sq);
        // <dR_i^2> = (3 kB T / gamma) sum_k u_ki^2 / lambda_k over the nonzero modes.
        let mut msf = vec![0.0_f64; n];
        for m in sp.zero..n {
            let inv = 1.0 / vals[m];
            for i in 0..n {
                msf[i] += vecs[m * n + i].powi(2) * inv;
            }
        }
        for x in msf.iter_mut() {
            *x *= 3.0 * kt_a2 / gamma;
        }
        let b: Vec<f64> = msf.iter().map(|x| x * b_of_msf).collect();

        // Hinges: where the slowest mode changes sign along a chain.
        let mode1: Vec<f64> = vecs[sp.zero * n..(sp.zero + 1) * n].to_vec();
        let biggest = mode1.iter().fold(0.0_f64, |a, x| a.max(x.abs()));
        let sign = |x: f64| if x.abs() <= 1e-9 * biggest { 0 } else if x > 0.0 { 1 } else { -1 };
        let mut last: Option<(usize, i32)> = None; // last node of this chain with a nonzero sign
        for i in 0..n {
            if i > 0 && nodes[i].chain != nodes[i - 1].chain {
                last = None;
            }
            let s = sign(mode1[i]);
            if s == 0 {
                hinge_flag[i] = true;
                continue;
            }
            if let Some((j, sj)) = last {
                if sj != s && j + 1 == i {
                    hinge_flag[j] = true;
                    hinge_flag[i] = true;
                }
            }
            last = Some((i, s));
        }
        let degenerate = sp.nonzero.len() > 1 && (sp.nonzero[1] - sp.nonzero[0]).abs() <= 1e-6 * sp.nonzero[1].abs();
        if degenerate {
            warnings.push("the slowest GNM mode is degenerate (a symmetric structure): its hinges and collectivity are one choice among many".into());
        }
        let hinge_idx: Vec<usize> = (0..n).filter(|&i| hinge_flag[i]).map(|i| i + 1).collect();
        let hinge_lab: Vec<String> = (0..n).filter(|&i| hinge_flag[i]).map(|i| nodes[i].label()).collect();

        let corr = if has_b { pearson(&b, &b_file) } else { None };
        let gamma_fit = if has_b { Some(gamma * (b.iter().sum::<f64>() / n as f64) / b_file_mean) } else { None };
        let shown = sp.nonzero.len().min(n_modes);
        values.insert("gnm_contact_count".into(), json!(pairs.len()));
        values.insert("gnm_zero_modes".into(), json!(sp.zero));
        values.insert("gnm_slow_eigenvalues".into(), nums(&sp.nonzero[..shown]));
        values.insert("gnm_lambda_max".into(), finite_json(*vals.last().unwrap()));
        values.insert("gnm_eigenvalue_sum".into(), finite_json(sp.sum));
        values.insert("gnm_trace".into(), finite_json(trace));
        values.insert("gnm_inverse_trace".into(), finite_json(sp.inverse_sum));
        values.insert("gnm_slow_collectivity".into(), nums(&sp.collectivity));
        values.insert("gnm_mode1_collectivity".into(), opt(sp.collectivity.first().copied()));
        values.insert("gnm_fastest_mode_collectivity".into(), finite_json(sp.fastest_collectivity));
        values.insert("gnm_slow_variance_fraction".into(), nums(&sp.variance_fraction));
        values.insert("gnm_mode1_degenerate".into(), json!(degenerate));
        values.insert("gnm_hinge_indices".into(), json!(hinge_idx));
        values.insert("gnm_hinge_residues".into(), json!(hinge_lab));
        values.insert("gnm_hinge_count".into(), json!(hinge_idx.len()));
        values.insert("gnm_msf_A2".into(), nums(&msf));
        values.insert("gnm_bfactors_A2".into(), nums(&b));
        values.insert("gnm_bfactor_mean_A2".into(), finite_json(b.iter().sum::<f64>() / n as f64));
        values.insert("gnm_bfactor_correlation".into(), opt(corr));
        values.insert("gnm_gamma_fit_N_per_m".into(), opt(gamma_fit));

        let mut csv = String::from("mode,eigenvalue,collectivity,variance_fraction\n");
        for (kk, lam) in sp.nonzero.iter().enumerate() {
            let _ = writeln!(csv, "{},{:.10e},{:.6},{:.6e}", kk + 1, lam, collectivity(&group_sq(&vals, sp.zero + kk, &sq)), (1.0 / lam) / sp.inverse_sum);
        }
        let _ = std::fs::write(out("gnm_modes.csv"), csv);
        let mut csv = String::from("index,residue");
        for kk in 0..shown {
            let _ = write!(csv, ",mode{}", kk + 1);
        }
        csv.push('\n');
        for i in 0..n {
            let _ = write!(csv, "{},{}", i + 1, nodes[i].label());
            for kk in 0..shown {
                let _ = write!(csv, ",{:.8e}", vecs[(sp.zero + kk) * n + i]);
            }
            csv.push('\n');
        }
        let _ = std::fs::write(out("gnm_slow_modes.csv"), csv);
        gnm_msf = Some(msf);
        gnm_mode1 = Some(mode1);
    }

    if do_anm {
        let pairs = pairs_within(&nodes, anm_cutoff);
        check_connected(&nodes, &pairs, "ANM", "anm_cutoff_A", anm_cutoff);
        let m3 = 3 * n;
        // Hessian in units of gamma.
        let mut h = vec![0.0_f64; m3 * m3];
        for &(i, j) in &pairs {
            let r = [nodes[j].pos[0] - nodes[i].pos[0], nodes[j].pos[1] - nodes[i].pos[1], nodes[j].pos[2] - nodes[i].pos[2]];
            let d2 = r[0] * r[0] + r[1] * r[1] + r[2] * r[2];
            for a in 0..3 {
                for b in 0..3 {
                    let g = r[a] * r[b] / d2;
                    h[(3 * i + a) * m3 + 3 * j + b] -= g;
                    h[(3 * j + a) * m3 + 3 * i + b] -= g;
                    h[(3 * i + a) * m3 + 3 * i + b] += g;
                    h[(3 * j + a) * m3 + 3 * j + b] += g;
                }
            }
            anm_degree[i] += 1;
            anm_degree[j] += 1;
        }
        let trace: f64 = (0..m3).map(|i| h[i * m3 + i]).sum();
        let (vals, vecs) = sym_eig(&h, m3).unwrap_or_else(|e| fail(&format!("ANM: {e}"), Some("check the coordinates for a broken record")));
        let sq = |m: usize| -> Vec<f64> {
            let u = &vecs[m * m3..(m + 1) * m3];
            (0..n).map(|i| u[3 * i].powi(2) + u[3 * i + 1].powi(2) + u[3 * i + 2].powi(2)).collect()
        };
        let sp = summarise(&vals, &sq);
        // <dR_i^2> = (kB T / gamma) sum_k |u_ki|^2 / lambda_k over the nonzero modes.
        let mut msf = vec![0.0_f64; n];
        for m in sp.zero..m3 {
            let inv = 1.0 / vals[m];
            let u = &vecs[m * m3..(m + 1) * m3];
            for i in 0..n {
                msf[i] += (u[3 * i].powi(2) + u[3 * i + 1].powi(2) + u[3 * i + 2].powi(2)) * inv;
            }
        }
        for x in msf.iter_mut() {
            *x *= kt_a2 / gamma;
        }
        let b: Vec<f64> = msf.iter().map(|x| x * b_of_msf).collect();
        let rigid = sp.zero == 6;
        if !rigid {
            network_ok = false;
            warnings.push(format!(
                "the ANM has {} zero modes, not the 6 of a rigid body: the network is collinear or under-constrained at anm_cutoff_A = {anm_cutoff} Å, and its fluctuations leave out the floppy motions",
                sp.zero
            ));
        }
        let corr = if has_b { pearson(&b, &b_file) } else { None };
        let gamma_fit = if has_b { Some(gamma * (b.iter().sum::<f64>() / n as f64) / b_file_mean) } else { None };
        let shown = sp.nonzero.len().min(n_modes);
        let scaled: Vec<f64> = sp.nonzero.iter().map(|x| x * gamma).collect();
        values.insert("anm_spring_count".into(), json!(pairs.len()));
        values.insert("anm_zero_modes".into(), json!(sp.zero));
        values.insert("anm_rigid".into(), json!(rigid));
        values.insert("anm_slow_eigenvalues_N_per_m".into(), nums(&scaled[..shown]));
        values.insert("anm_lambda_max_N_per_m".into(), finite_json(vals.last().unwrap() * gamma));
        values.insert("anm_eigenvalue_sum_N_per_m".into(), finite_json(sp.sum * gamma));
        values.insert("anm_trace_N_per_m".into(), finite_json(trace * gamma));
        values.insert("anm_slow_collectivity".into(), nums(&sp.collectivity));
        values.insert("anm_mode1_collectivity".into(), opt(sp.collectivity.first().copied()));
        values.insert("anm_fastest_mode_collectivity".into(), finite_json(sp.fastest_collectivity));
        values.insert("anm_slow_variance_fraction".into(), nums(&sp.variance_fraction));
        values.insert("anm_msf_A2".into(), nums(&msf));
        values.insert("anm_bfactors_A2".into(), nums(&b));
        values.insert("anm_bfactor_mean_A2".into(), finite_json(b.iter().sum::<f64>() / n as f64));
        values.insert("anm_bfactor_correlation".into(), opt(corr));
        values.insert("anm_gamma_fit_N_per_m".into(), opt(gamma_fit));

        let mut csv = String::from("mode,eigenvalue_N_per_m,collectivity,variance_fraction\n");
        for (kk, lam) in sp.nonzero.iter().enumerate() {
            let _ = writeln!(csv, "{},{:.10e},{:.6},{:.6e}", kk + 1, lam * gamma, collectivity(&group_sq(&vals, sp.zero + kk, &sq)), (1.0 / lam) / sp.inverse_sum);
        }
        let _ = std::fs::write(out("anm_modes.csv"), csv);
        let mut csv = String::from("index,residue");
        for kk in 0..shown {
            let _ = write!(csv, ",mode{0}_dx,mode{0}_dy,mode{0}_dz", kk + 1);
        }
        csv.push('\n');
        for i in 0..n {
            let _ = write!(csv, "{},{}", i + 1, nodes[i].label());
            for kk in 0..shown {
                let u = &vecs[(sp.zero + kk) * m3..(sp.zero + kk + 1) * m3];
                let _ = write!(csv, ",{:.8e},{:.8e},{:.8e}", u[3 * i], u[3 * i + 1], u[3 * i + 2]);
            }
            csv.push('\n');
        }
        let _ = std::fs::write(out("anm_slow_modes.csv"), csv);
        anm_msf = Some(msf);
    }

    // One row per residue.
    let cell = |x: Option<f64>| x.filter(|v| v.is_finite()).map(|v| format!("{v:.6}")).unwrap_or_default();
    let mut csv = String::from("index,chain,res_seq,res_name,x_A,y_A,z_A,b_file_A2,gnm_contacts,gnm_msf_A2,gnm_b_A2,gnm_mode1,gnm_hinge,anm_springs,anm_msf_A2,anm_b_A2\n");
    for i in 0..n {
        let a = &nodes[i];
        let _ = writeln!(
            csv,
            "{},{},{},{},{:.3},{:.3},{:.3},{},{},{},{},{},{},{},{},{}",
            i + 1,
            a.chain,
            a.res_seq,
            a.res_name,
            a.pos[0],
            a.pos[1],
            a.pos[2],
            cell(if has_b { Some(a.b) } else { None }),
            if do_gnm { gnm_degree[i].to_string() } else { String::new() },
            cell(gnm_msf.as_ref().map(|m| m[i])),
            cell(gnm_msf.as_ref().map(|m| m[i] * b_of_msf)),
            cell(gnm_mode1.as_ref().map(|m| m[i])),
            if do_gnm { (hinge_flag[i] as u8).to_string() } else { String::new() },
            if do_anm { anm_degree[i].to_string() } else { String::new() },
            cell(anm_msf.as_ref().map(|m| m[i])),
            cell(anm_msf.as_ref().map(|m| m[i] * b_of_msf)),
        );
    }
    let _ = std::fs::write(out("residues.csv"), csv);

    values.insert("network_ok".into(), json!(network_ok));
    values.insert("warnings".into(), json!(warnings));
    done(Value::Object(values));
}
