#![forbid(unsafe_code)]
//! Hueckel molecular-orbital theory for a conjugated pi system given as atoms and bonds.
//!
//! Every pi centre i has a Coulomb integral alpha_i = alpha + h_i beta and every bond a resonance
//! integral beta_ij = k_ij beta (carbon: h = 0, k = 1; heteroatom h and k are inputs, never a
//! built-in table). Orbital energies are E = alpha + x beta, x being the eigenvalues of the
//! matrix with h on the diagonal and k on the bonds. beta is negative, so the largest x is the
//! most bonding level and levels are filled from the largest x down. A partly filled degenerate
//! level shares its electrons equally, which keeps densities and bond orders independent of the
//! arbitrary choice of orbitals inside the level.
//!
//! Delocalisation energy is measured against a localised structure: isolated two-centre double
//! bonds (each 2 alpha + [(h_i + h_j) + sqrt((h_i - h_j)^2 + 4 k^2)] beta) plus the remaining
//! electrons sitting on the atoms left over. The double bonds are an input, or a maximum
//! matching of the bond graph (Edmonds' blossom algorithm) when none is given.

use bench_protocol::{Request, done, fail, out};
use bench_science::finite_json;
use serde_json::{Value, json};
use std::collections::VecDeque;
use std::fmt::Write as _;

const MAX_ATOMS: usize = 80;
/// Exact SI values (CODATA 2018 / SI 2019 definition).
const PLANCK_J_S: f64 = 6.626_070_15e-34;
const LIGHT_M_PER_S: f64 = 299_792_458.0;
const CHARGE_C: f64 = 1.602_176_634e-19;
const NONE: usize = usize::MAX;
const ATOMS_HINT: &str = "write atoms=6 for six carbons, or a list such as atoms='[\"C\",\"C\",{\"label\":\"N\",\"h\":0.5,\"electrons\":1}]'";
const BONDS_HINT: &str = "write bonds='[[1,2],[2,3]]' with atoms numbered from 1; a third number sets k, as in [1,2,0.8]";

struct Atom {
    label: String,
    h: f64,
    electrons: i64,
}

struct Bond {
    i: usize,
    j: usize,
    k: f64,
}

fn parse_atoms(v: Option<&Value>) -> Vec<Atom> {
    let carbon = |i: usize| Atom { label: format!("C{}", i + 1), h: 0.0, electrons: 1 };
    match v {
        Some(Value::Number(x)) => {
            let x = x.as_f64().unwrap_or(f64::NAN);
            if !(x.is_finite() && x.fract() == 0.0 && x >= 1.0 && x <= MAX_ATOMS as f64) {
                fail(&format!("atoms must be a whole number from 1 to {MAX_ATOMS}, got {x}"), Some(ATOMS_HINT));
            }
            (0..x as usize).map(carbon).collect()
        }
        Some(Value::Array(a)) => {
            if a.is_empty() || a.len() > MAX_ATOMS {
                fail(&format!("atoms lists {} centres; 1 to {MAX_ATOMS} are allowed", a.len()), Some(ATOMS_HINT));
            }
            a.iter()
                .enumerate()
                .map(|(i, item)| {
                    // A bare symbol ("C") gets its atom number; a label with a number ("C4a") is kept.
                    let name = |s: &str| if s.chars().any(|c| c.is_ascii_digit()) { s.to_string() } else { format!("{s}{}", i + 1) };
                    match item {
                        Value::String(s) if !s.trim().is_empty() => Atom { label: name(s.trim()), h: 0.0, electrons: 1 },
                        Value::Object(o) => {
                            for key in o.keys() {
                                if !["label", "h", "electrons"].contains(&key.as_str()) {
                                    fail(&format!("atom {} has an unknown field '{key}'", i + 1), Some("an atom takes label, h (alpha = alpha_C + h beta) and electrons (0, 1 or 2)"));
                                }
                            }
                            let label = match o.get("label") {
                                None => format!("X{}", i + 1),
                                Some(Value::String(s)) if !s.trim().is_empty() => name(s.trim()),
                                Some(other) => fail(&format!("atom {}: label must be text, got {other}", i + 1), Some(ATOMS_HINT)),
                            };
                            let h = match o.get("h") {
                                None => 0.0,
                                Some(x) => match x.as_f64() {
                                    Some(h) if h.is_finite() && h.abs() <= 10.0 => h,
                                    _ => fail(&format!("atom {}: h must be a number between -10 and 10 (in units of beta), got {x}", i + 1), Some("carbon is h = 0; a more electronegative atom has h above 0")),
                                },
                            };
                            let electrons = match o.get("electrons") {
                                None => 1,
                                Some(x) => match x.as_f64() {
                                    Some(e) if e == 0.0 || e == 1.0 || e == 2.0 => e as i64,
                                    _ => fail(&format!("atom {}: electrons must be 0, 1 or 2, got {x}", i + 1), Some("1 for a carbon or a pyridine-type nitrogen, 2 for a lone pair in the pi system (pyrrole N, furan O), 0 for an empty p orbital")),
                                },
                            };
                            Atom { label, h, electrons }
                        }
                        other => fail(&format!("atom {} must be a label or an object, got {other}", i + 1), Some(ATOMS_HINT)),
                    }
                })
                .collect()
        }
        Some(other) => fail(&format!("atoms must be a count or a list, got {other}"), Some(ATOMS_HINT)),
        None => fail("missing input 'atoms'", Some(ATOMS_HINT)),
    }
}

/// A 1-based atom number from JSON, returned 0-based.
fn atom_index(v: &Value, n: usize, what: &str, hint: &str) -> usize {
    match v.as_f64() {
        Some(x) if x.fract() == 0.0 && x >= 1.0 && x <= n as f64 => x as usize - 1,
        _ => fail(&format!("{what}: {v} is not an atom number; atoms run from 1 to {n}"), Some(hint)),
    }
}

fn parse_bonds(v: Option<&Value>, n: usize) -> Vec<Bond> {
    let Some(list) = v.and_then(Value::as_array) else {
        fail("missing list 'bonds'", Some(BONDS_HINT));
    };
    let mut bonds: Vec<Bond> = Vec::with_capacity(list.len());
    for (b, item) in list.iter().enumerate() {
        let what = format!("bond {}", b + 1);
        let Some(parts) = item.as_array().filter(|p| p.len() == 2 || p.len() == 3) else {
            fail(&format!("{what} must be [i, j] or [i, j, k], got {item}"), Some(BONDS_HINT));
        };
        let i = atom_index(&parts[0], n, &what, BONDS_HINT);
        let j = atom_index(&parts[1], n, &what, BONDS_HINT);
        if i == j {
            fail(&format!("{what} joins atom {} to itself", i + 1), Some(BONDS_HINT));
        }
        let k = match parts.get(2) {
            None => 1.0,
            Some(x) => match x.as_f64() {
                Some(k) if k.is_finite() && k != 0.0 && k.abs() <= 10.0 => k,
                _ => fail(&format!("{what}: k must be a non-zero number between -10 and 10 (in units of beta), got {x}"), Some("a carbon-carbon aromatic bond is k = 1; leave a bond out of the list instead of giving it k = 0")),
            },
        };
        let (i, j) = (i.min(j), i.max(j));
        if bonds.iter().any(|o| o.i == i && o.j == j) {
            fail(&format!("{what} repeats the bond {}-{}", i + 1, j + 1), Some("list every bond once"));
        }
        bonds.push(Bond { i, j, k });
    }
    bonds
}

/// Eigenvalues and eigenvectors (columns of the second matrix) of a real symmetric matrix by
/// cyclic Jacobi rotations.
fn jacobi_eigen(mut a: Vec<Vec<f64>>) -> (Vec<f64>, Vec<Vec<f64>>) {
    let n = a.len();
    let mut v = vec![vec![0.0; n]; n];
    for i in 0..n {
        v[i][i] = 1.0;
    }
    let total: f64 = a.iter().flatten().map(|x| x * x).sum();
    for _sweep in 0..80 {
        let mut off = 0.0;
        for p in 0..n {
            for q in p + 1..n {
                off += a[p][q] * a[p][q];
            }
        }
        if off <= 1e-32 * total || off == 0.0 {
            break;
        }
        for p in 0..n {
            for q in p + 1..n {
                let apq = a[p][q];
                if apq == 0.0 {
                    continue;
                }
                let theta = (a[q][q] - a[p][p]) / (2.0 * apq);
                let t = if theta >= 0.0 { 1.0 } else { -1.0 } / (theta.abs() + (theta * theta + 1.0).sqrt());
                let c = 1.0 / (t * t + 1.0).sqrt();
                let s = t * c;
                for k in 0..n {
                    let (akp, akq) = (a[k][p], a[k][q]);
                    a[k][p] = c * akp - s * akq;
                    a[k][q] = s * akp + c * akq;
                }
                for k in 0..n {
                    let (apk, aqk) = (a[p][k], a[q][k]);
                    a[p][k] = c * apk - s * aqk;
                    a[q][k] = s * apk + c * aqk;
                }
                a[p][q] = 0.0;
                a[q][p] = 0.0;
                for k in 0..n {
                    let (vkp, vkq) = (v[k][p], v[k][q]);
                    v[k][p] = c * vkp - s * vkq;
                    v[k][q] = s * vkp + c * vkq;
                }
            }
        }
    }
    ((0..n).map(|i| a[i][i]).collect(), v)
}

/// Maximum matching in a general graph (Edmonds' blossom algorithm, breadth-first, O(V^3)).
fn max_matching(n: usize, adj: &[Vec<usize>]) -> Vec<usize> {
    let mut mate = vec![NONE; n];
    for root in 0..n {
        if mate[root] != NONE {
            continue;
        }
        let mut parent = vec![NONE; n];
        let mut v = find_path(root, n, adj, &mate, &mut parent);
        while v != NONE {
            let pv = parent[v];
            let next = mate[pv];
            mate[v] = pv;
            mate[pv] = v;
            v = next;
        }
    }
    mate
}

fn find_path(root: usize, n: usize, adj: &[Vec<usize>], mate: &[usize], parent: &mut [usize]) -> usize {
    let mut used = vec![false; n];
    let mut base: Vec<usize> = (0..n).collect();
    let mut queue = VecDeque::new();
    used[root] = true;
    queue.push_back(root);
    while let Some(v) = queue.pop_front() {
        for &to in &adj[v] {
            if base[v] == base[to] || mate[v] == to {
                continue;
            }
            if to == root || (mate[to] != NONE && parent[mate[to]] != NONE) {
                let cur = common_base(v, to, n, &base, mate, parent);
                let mut blossom = vec![false; n];
                mark_path(v, cur, to, &base, mate, parent, &mut blossom);
                mark_path(to, cur, v, &base, mate, parent, &mut blossom);
                for i in 0..n {
                    if blossom[base[i]] {
                        base[i] = cur;
                        if !used[i] {
                            used[i] = true;
                            queue.push_back(i);
                        }
                    }
                }
            } else if parent[to] == NONE {
                parent[to] = v;
                if mate[to] == NONE {
                    return to;
                }
                used[mate[to]] = true;
                queue.push_back(mate[to]);
            }
        }
    }
    NONE
}

fn common_base(mut a: usize, mut b: usize, n: usize, base: &[usize], mate: &[usize], parent: &[usize]) -> usize {
    let mut seen = vec![false; n];
    loop {
        a = base[a];
        seen[a] = true;
        if mate[a] == NONE {
            break;
        }
        a = parent[mate[a]];
    }
    loop {
        b = base[b];
        if seen[b] {
            return b;
        }
        b = parent[mate[b]];
    }
}

fn mark_path(mut v: usize, stop: usize, mut child: usize, base: &[usize], mate: &[usize], parent: &mut [usize], blossom: &mut [bool]) {
    while base[v] != stop {
        blossom[base[v]] = true;
        blossom[base[mate[v]]] = true;
        parent[v] = child;
        child = mate[v];
        v = parent[mate[v]];
    }
}

/// Rounding noise from the diagonalisation shown as an exact zero.
fn tidy(x: f64) -> f64 {
    if x.abs() < 1e-12 { 0.0 } else { x }
}

fn main() {
    let req = Request::read();
    let atoms = parse_atoms(req.inputs.get("atoms"));
    let n = atoms.len();
    let bonds = parse_bonds(req.inputs.get("bonds"), n);
    let charge = match req.inputs.get("charge") {
        None | Some(Value::Null) => 0,
        Some(v) => match v.as_f64() {
            Some(c) if c.fract() == 0.0 && c.abs() <= 2.0 * MAX_ATOMS as f64 => c as i64,
            _ => fail(&format!("charge must be a whole number, got {v}"), Some("charge=1 for a cation, charge=-1 for an anion")),
        },
    };
    let beta_ev = match req.inputs.get("beta_eV") {
        None | Some(Value::Null) => None,
        Some(v) => match v.as_f64() {
            Some(b) if b.is_finite() && b != 0.0 && b.abs() <= 20.0 => Some(b),
            _ => fail(&format!("beta_eV must be a non-zero number of magnitude up to 20 eV, got {v}"), Some("beta is negative; leave beta_eV out to work in units of beta only")),
        },
    };
    let neutral: i64 = atoms.iter().map(|a| a.electrons).sum();
    let ne = neutral - charge;
    if ne < 1 || ne > 2 * n as i64 {
        fail(
            &format!("{ne} pi electrons ({neutral} from the atoms, charge {charge}) do not fit {n} orbitals"),
            Some(&format!("choose a charge between {} and {} for these atoms", neutral - 2 * n as i64, neutral - 1)),
        );
    }

    let mut warnings: Vec<String> = vec![];

    // Fragments (union-find), for a warning only.
    let mut root: Vec<usize> = (0..n).collect();
    fn find(root: &mut [usize], mut i: usize) -> usize {
        while root[i] != i {
            root[i] = root[root[i]];
            i = root[i];
        }
        i
    }
    for b in &bonds {
        let (a, c) = (find(&mut root, b.i), find(&mut root, b.j));
        root[a] = c;
    }
    let fragments = (0..n).filter(|&i| find(&mut root, i) == i).count();
    if fragments > 1 {
        warnings.push(format!("the bonds leave {fragments} separate fragments; they are solved together and share one electron count"));
    }

    // The Hueckel matrix in units of beta, relative to alpha.
    let mut hm = vec![vec![0.0; n]; n];
    for (i, a) in atoms.iter().enumerate() {
        hm[i][i] = a.h;
    }
    for b in &bonds {
        hm[b.i][b.j] = b.k;
        hm[b.j][b.i] = b.k;
    }
    let (vals, vecs) = jacobi_eigen(hm);
    let mut order: Vec<usize> = (0..n).collect();
    order.sort_by(|&a, &b| vals[b].partial_cmp(&vals[a]).unwrap_or(std::cmp::Ordering::Equal).then(a.cmp(&b)));
    let x: Vec<f64> = order.iter().map(|&m| tidy(vals[m])).collect();
    if x.iter().any(|v| !v.is_finite()) {
        fail("the diagonalisation did not give finite orbital energies", Some("check h and k for very large values"));
    }
    // coef[m][i]: coefficient of atom i in orbital m, first sizeable coefficient positive.
    let coef: Vec<Vec<f64>> = order
        .iter()
        .map(|&m| {
            let mut c: Vec<f64> = (0..n).map(|i| tidy(vecs[i][m])).collect();
            if c.iter().find(|v| v.abs() > 1e-9).is_some_and(|v| *v < 0.0) {
                c.iter_mut().for_each(|v| *v = -*v);
            }
            c.iter_mut().for_each(|v| *v = tidy(*v));
            c
        })
        .collect();

    // Levels: orbitals of equal energy. Fill from the most bonding one; a partly filled level
    // shares its electrons equally.
    let mut levels: Vec<(usize, usize)> = vec![]; // (first orbital, count)
    for m in 0..n {
        match levels.last_mut() {
            Some((first, count)) if (x[*first] - x[m]).abs() <= 1e-8 * x[m].abs().max(1.0) => *count += 1,
            _ => levels.push((m, 1)),
        }
    }
    let mut occ = vec![0.0; n];
    let mut level_of = vec![0usize; n];
    let mut left = ne;
    let mut frontier: Option<usize> = None; // the partly filled level
    let mut last_filled: Option<usize> = None;
    let mut unpaired = 0i64;
    for (li, &(first, count)) in levels.iter().enumerate() {
        for m in first..first + count {
            level_of[m] = li;
        }
        let take = left.min(2 * count as i64);
        if take > 0 {
            for m in first..first + count {
                occ[m] = take as f64 / count as f64;
            }
            last_filled = Some(li);
            if take < 2 * count as i64 {
                frontier = Some(li);
                unpaired = if take <= count as i64 { take } else { 2 * count as i64 - take };
            }
        }
        left -= take;
    }
    let closed_shell = frontier.is_none();
    let degenerate_frontier = frontier.is_some_and(|li| levels[li].1 > 1);
    if degenerate_frontier {
        warnings.push("the frontier level is degenerate and partly filled: its electrons are shared equally over it. Hueckel theory ignores the distortion (Jahn-Teller) that lifts such a degeneracy in a real molecule".into());
    }
    let homo_level = last_filled.unwrap_or(0);
    let homo_x = x[levels[homo_level].0];
    let lumo_x = if closed_shell { levels.get(homo_level + 1).map(|l| x[l.0]) } else { Some(homo_x) };
    let gap = lumo_x.map(|l| tidy(homo_x - l));

    let e_beta: f64 = (0..n).map(|m| occ[m] * x[m]).sum();
    let density: Vec<f64> = (0..n).map(|i| tidy((0..n).map(|m| occ[m] * coef[m][i] * coef[m][i]).sum())).collect();
    let charges: Vec<f64> = (0..n).map(|i| tidy(atoms[i].electrons as f64 - density[i])).collect();
    let bond_orders: Vec<f64> = bonds.iter().map(|b| tidy((0..n).map(|m| occ[m] * coef[m][b.i] * coef[m][b.j]).sum())).collect();
    // Free valence against sqrt(3), the largest total pi bond order a carbon can reach (the
    // centre of trimethylenemethane).
    let mut bonded = vec![0.0; n];
    for (b, p) in bonds.iter().zip(&bond_orders) {
        bonded[b.i] += p;
        bonded[b.j] += p;
    }
    let free_valence: Vec<f64> = bonded.iter().map(|s| tidy(3f64.sqrt() - s)).collect();

    // The localised reference structure.
    let bond_at = |i: usize, j: usize| bonds.iter().position(|b| b.i == i.min(j) && b.j == i.max(j));
    let pair_energy = |b: &Bond| atoms[b.i].h + atoms[b.j].h + ((atoms[b.i].h - atoms[b.j].h).powi(2) + 4.0 * b.k * b.k).sqrt();
    let fits = |d: usize| 2 * d as i64 <= ne && ne - 2 * d as i64 <= 2 * (n as i64 - 2 * d as i64);
    let mut doubles: Vec<usize> = vec![]; // indices into bonds
    let reference_source;
    match req.inputs.get("double_bonds") {
        Some(Value::Array(list)) => {
            let hint = "write double_bonds='[[1,2],[3,4]]': bonds from the bond list, no atom used twice";
            let mut taken = vec![false; n];
            for (d, item) in list.iter().enumerate() {
                let what = format!("double bond {}", d + 1);
                let Some(parts) = item.as_array().filter(|p| p.len() == 2) else {
                    fail(&format!("{what} must be [i, j], got {item}"), Some(hint));
                };
                let i = atom_index(&parts[0], n, &what, hint);
                let j = atom_index(&parts[1], n, &what, hint);
                let Some(b) = bond_at(i, j) else {
                    fail(&format!("{what}: {}-{} is not in the bond list", i + 1, j + 1), Some(hint));
                };
                if taken[i] || taken[j] {
                    fail(&format!("{what}: an atom of {}-{} already carries a double bond", i + 1, j + 1), Some(hint));
                }
                taken[i] = true;
                taken[j] = true;
                doubles.push(b);
            }
            if !fits(doubles.len()) {
                fail(
                    &format!("{} double bonds cannot hold {ne} pi electrons on {n} atoms (two per bond, at most two on each atom left over)", doubles.len()),
                    Some("change the number of double bonds, or leave double_bonds out to let the instrument choose"),
                );
            }
            reference_source = "given";
        }
        None | Some(Value::Null) => {
            // Only atoms that bring one electron take part; lone pairs and empty orbitals stay put.
            let mut adj = vec![vec![]; n];
            for b in &bonds {
                if atoms[b.i].electrons == 1 && atoms[b.j].electrons == 1 {
                    adj[b.i].push(b.j);
                    adj[b.j].push(b.i);
                }
            }
            let mate = max_matching(n, &adj);
            let sound = (0..n).all(|i| mate[i] == NONE || (mate[i] < n && mate[mate[i]] == i && adj[i].contains(&mate[i])));
            if sound {
                doubles = (0..n).filter(|&i| mate[i] != NONE && i < mate[i]).filter_map(|i| bond_at(i, mate[i])).collect();
            } else {
                // Never expected; a greedy pairing keeps the reading defined and says so.
                let mut taken = vec![false; n];
                for (bi, b) in bonds.iter().enumerate() {
                    if atoms[b.i].electrons == 1 && atoms[b.j].electrons == 1 && !taken[b.i] && !taken[b.j] {
                        taken[b.i] = true;
                        taken[b.j] = true;
                        doubles.push(bi);
                    }
                }
                warnings.push("the automatic reference fell back to a greedy pairing of bonds; give double_bonds to fix the localised structure".into());
            }
            // Fewer or more electrons than the pairing needs: give up the weakest double bonds.
            doubles.sort_by(|&a, &b| pair_energy(&bonds[b]).partial_cmp(&pair_energy(&bonds[a])).unwrap_or(std::cmp::Ordering::Equal).then(a.cmp(&b)));
            while !doubles.is_empty() && !fits(doubles.len()) {
                doubles.pop();
            }
            doubles.sort();
            reference_source = "automatic (maximum matching of the bonds)";
            let hetero = atoms.iter().any(|a| a.h != 0.0 || a.electrons != 1) || bonds.iter().any(|b| b.k != 1.0);
            if hetero {
                warnings.push("the localised reference was chosen automatically; with heteroatoms several pairings can differ in energy, so give double_bonds to fix the one you mean".into());
            }
        }
        Some(other) => fail(&format!("double_bonds must be a list of [i, j] pairs, got {other}"), Some("write double_bonds='[[1,2],[3,4]]'")),
    }
    let mut in_double = vec![false; n];
    let mut ref_beta = 0.0;
    for &bi in &doubles {
        in_double[bonds[bi].i] = true;
        in_double[bonds[bi].j] = true;
        ref_beta += pair_energy(&bonds[bi]);
    }
    let mut rest: Vec<usize> = (0..n).filter(|&i| !in_double[i]).collect();
    rest.sort_by(|&a, &b| atoms[b].h.partial_cmp(&atoms[a].h).unwrap_or(std::cmp::Ordering::Equal).then(a.cmp(&b)));
    let mut loose = ne - 2 * doubles.len() as i64;
    let mut reference_electrons = vec![0i64; n];
    for &i in &rest {
        let take = loose.min(2);
        reference_electrons[i] = take;
        ref_beta += take as f64 * atoms[i].h;
        loose -= take;
    }
    let deloc = tidy(e_beta - ref_beta);

    // Tables.
    let role = |m: usize| -> &'static str {
        let li = level_of[m];
        if Some(li) == frontier {
            "SOMO"
        } else if li == homo_level && occ[m] > 0.0 {
            "HOMO"
        } else if closed_shell && li == homo_level + 1 {
            "LUMO"
        } else {
            ""
        }
    };
    let orbitals: Vec<Value> = (0..n)
        .map(|m| {
            let r = role(m);
            let name = if r.is_empty() { format!("MO {}", m + 1) } else { format!("MO {} ({r})", m + 1) };
            json!({"name": name, "x": x[m], "occupancy": occ[m], "degeneracy": levels[level_of[m]].1, "role": r, "coefficients": coef[m]})
        })
        .collect();
    let atom_table: Vec<Value> = (0..n)
        .map(|i| json!({"name": atoms[i].label, "h": atoms[i].h, "electrons": atoms[i].electrons, "density": density[i], "charge": charges[i], "free_valence": free_valence[i], "reference_electrons": if in_double[i] { Value::Null } else { json!(reference_electrons[i]) }}))
        .collect();
    let bond_table: Vec<Value> = bonds
        .iter()
        .enumerate()
        .map(|(bi, b)| json!({"name": format!("{}-{}", atoms[b.i].label, atoms[b.j].label), "i": b.i + 1, "j": b.j + 1, "k": b.k, "bond_order": bond_orders[bi], "double_in_reference": doubles.contains(&bi)}))
        .collect();

    // Files.
    let mut csv = String::from("orbital,x,occupancy,degeneracy,role");
    for i in 0..n {
        let _ = write!(csv, ",c{}", i + 1);
    }
    csv.push('\n');
    for m in 0..n {
        let _ = write!(csv, "{},{},{},{},{}", m + 1, x[m], occ[m], levels[level_of[m]].1, role(m));
        for c in &coef[m] {
            let _ = write!(csv, ",{c}");
        }
        csv.push('\n');
    }
    let mut atoms_csv = String::from("atom,label,h,electrons,density,charge,free_valence\n");
    for i in 0..n {
        let _ = writeln!(atoms_csv, "{},{},{},{},{},{},{}", i + 1, atoms[i].label.replace(',', " "), atoms[i].h, atoms[i].electrons, density[i], charges[i], free_valence[i]);
    }
    let mut bonds_csv = String::from("i,j,k,bond_order,double_in_reference\n");
    for (bi, b) in bonds.iter().enumerate() {
        let _ = writeln!(bonds_csv, "{},{},{},{},{}", b.i + 1, b.j + 1, b.k, bond_orders[bi], doubles.contains(&bi));
    }
    for (name, text) in [("orbitals.csv", &csv), ("atoms.csv", &atoms_csv), ("bonds.csv", &bonds_csv)] {
        if let Err(e) = std::fs::write(out(name), text) {
            fail(&format!("cannot write out/{name}: {e}"), None);
        }
    }

    let fold = |v: &[f64], f: fn(f64, f64) -> f64| v.iter().copied().reduce(f).map(finite_json).unwrap_or(Value::Null);
    let largest_charge = charges.iter().fold(0.0f64, |m, c| m.max(c.abs()));
    let mut values = json!({
        "atoms": n,
        "bonds": bonds.len(),
        "pi_electrons": ne,
        "orbital_x": x,
        "occupancy": occ,
        "pi_energy_alpha": ne,
        "pi_energy_beta": finite_json(tidy(e_beta)),
        "reference_energy_beta": finite_json(tidy(ref_beta)),
        "delocalisation_energy_beta": finite_json(deloc),
        "delocalisation_energy_per_electron_beta": finite_json(deloc / ne as f64),
        "reference_double_bonds": doubles.iter().map(|&bi| json!([bonds[bi].i + 1, bonds[bi].j + 1])).collect::<Vec<_>>(),
        "reference_source": reference_source,
        "homo_x": finite_json(homo_x),
        "lumo_x": lumo_x.map(finite_json).unwrap_or(Value::Null),
        "homo_lumo_gap_beta": gap.map(finite_json).unwrap_or(Value::Null),
        "closed_shell": closed_shell,
        "degenerate_frontier": degenerate_frontier,
        "unpaired_electrons": unpaired,
        "densities": density,
        "charges": charges,
        "largest_charge": finite_json(largest_charge),
        "bond_orders": bond_orders,
        "max_bond_order": fold(&bond_orders, f64::max),
        "min_bond_order": fold(&bond_orders, f64::min),
        "free_valences": free_valence,
        "orbitals": orbitals,
        "atom_table": atom_table,
        "bond_table": bond_table,
        "fragments": fragments,
        "warnings": warnings,
        "files": ["orbitals.csv", "atoms.csv", "bonds.csv"],
    });
    if let Some(b) = beta_ev {
        let size = b.abs();
        values["beta_eV"] = json!(b);
        values["delocalisation_energy_eV"] = finite_json(deloc * size);
        values["pi_energy_beta_part_eV"] = finite_json(e_beta * b);
        match gap {
            Some(g) => {
                let gap_ev = g * size;
                values["homo_lumo_gap_eV"] = finite_json(gap_ev);
                // lambda = h c / E, in nm.
                values["gap_wavelength_nm"] = if gap_ev > 0.0 { finite_json(PLANCK_J_S * LIGHT_M_PER_S / (gap_ev * CHARGE_C) * 1e9) } else { Value::Null };
            }
            None => {
                values["homo_lumo_gap_eV"] = Value::Null;
                values["gap_wavelength_nm"] = Value::Null;
            }
        }
    }
    done(values)
}
