#![forbid(unsafe_code)]
//! Solvent-accessible surface area by Shrake-Rupley point counting.
//!
//! Every atom is a sphere of radius (atom radius + probe radius). A fixed set of points is laid on
//! each sphere; a point counts as exposed when it lies inside no other sphere. The exposed area of
//! the atom is 4 pi R^2 times the exposed share of its points.
//!
//! The points are the golden-spiral (Fibonacci) lattice: z evenly spaced, longitude turned by the
//! golden angle. Along the lattice axis a cap is counted to within one point, in a general
//! direction the error falls roughly as n^(-3/4).
//!
//! Atom radii are an input (the manifest default cites its source); nothing is tabulated here.
//! Relative accessibility is the residue's area divided by the area of the same residue with every
//! other residue removed (computed here, same points), or by a per-residue maximum the caller
//! supplies in `max_asa_A2`.

use bench_protocol::{Request, done, fail, out};
use bench_science::pdb::{Atom, parse_structure};
use bench_science::{finite_json, read_text_or_file};
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, HashMap};
use std::f64::consts::PI;
use std::fmt::Write as _;

const MAX_ATOMS: usize = 200_000;

/// Unit vectors of the golden-spiral lattice.
fn sphere_points(n: usize) -> Vec<[f64; 3]> {
    let golden = PI * (3.0 - 5f64.sqrt());
    (0..n)
        .map(|k| {
            let z = 1.0 - (2.0 * k as f64 + 1.0) / n as f64;
            let r = (1.0 - z * z).max(0.0).sqrt();
            let phi = golden * k as f64;
            [r * phi.cos(), r * phi.sin(), z]
        })
        .collect()
}

fn dot(a: &[f64; 3], b: &[f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// Exposed area of every sphere (centres `c`, expanded radii `rad`), in the square of the length
/// unit. Also returns how many spheres sat exactly on an earlier twin (same centre, same radius):
/// the later twin is counted as buried so the pair is not counted twice.
fn shrake_rupley(c: &[[f64; 3]], rad: &[f64], pts: &[[f64; 3]]) -> (Vec<f64>, usize) {
    let n = c.len();
    let mut area = vec![0.0; n];
    if n == 0 || pts.is_empty() {
        return (area, 0);
    }
    let rmax = rad.iter().cloned().fold(0.0, f64::max);
    let cell = (2.0 * rmax).max(1e-6);
    let key = |p: &[f64; 3]| -> (i64, i64, i64) {
        ((p[0] / cell).floor() as i64, (p[1] / cell).floor() as i64, (p[2] / cell).floor() as i64)
    };
    let mut grid: HashMap<(i64, i64, i64), Vec<usize>> = HashMap::new();
    for i in 0..n {
        grid.entry(key(&c[i])).or_default().push(i);
    }
    let mut twins = 0usize;
    let mut nb: Vec<([f64; 3], f64)> = Vec::new();
    for i in 0..n {
        nb.clear();
        let (kx, ky, kz) = key(&c[i]);
        let ri = rad[i];
        let mut buried = false;
        'cells: for dx in -1..=1i64 {
            for dy in -1..=1i64 {
                for dz in -1..=1i64 {
                    let Some(list) = grid.get(&(kx + dx, ky + dy, kz + dz)) else { continue };
                    for &j in list {
                        if j == i {
                            continue;
                        }
                        let d = [c[j][0] - c[i][0], c[j][1] - c[i][1], c[j][2] - c[i][2]];
                        let d2 = dot(&d, &d);
                        let rj = rad[j];
                        if d2 >= (ri + rj) * (ri + rj) {
                            continue;
                        }
                        if d2 < 1e-12 && (ri - rj).abs() < 1e-12 {
                            if j < i {
                                twins += 1;
                                buried = true;
                                break 'cells;
                            }
                            continue;
                        }
                        // A point R_i u of sphere i lies inside sphere j when u.d > t.
                        let t = (ri * ri + d2 - rj * rj) / (2.0 * ri);
                        let dn = d2.sqrt();
                        if t >= dn {
                            continue; // j lies wholly inside i: it hides nothing of i
                        }
                        if t < -dn {
                            buried = true; // i lies wholly inside j
                            break 'cells;
                        }
                        nb.push((d, t));
                    }
                }
            }
        }
        if buried {
            continue;
        }
        let mut exposed = 0usize;
        let mut last = 0usize;
        for u in pts {
            let mut hit = false;
            if last < nb.len() && dot(u, &nb[last].0) > nb[last].1 {
                hit = true;
            } else {
                for (k, (d, t)) in nb.iter().enumerate() {
                    if dot(u, d) > *t {
                        hit = true;
                        last = k;
                        break;
                    }
                }
            }
            if !hit {
                exposed += 1;
            }
        }
        area[i] = 4.0 * PI * ri * ri * exposed as f64 / pts.len() as f64;
    }
    (area, twins)
}

fn is_water(res: &str) -> bool {
    matches!(res, "HOH" | "WAT" | "DOD" | "H2O" | "TIP" | "TIP3" | "SOL")
}

fn element_of(a: &Atom) -> String {
    a.element.trim().chars().filter(|c| c.is_ascii_alphabetic()).collect::<String>().to_ascii_uppercase()
}

/// An object input of numbers, keys in upper case.
fn number_map(req: &Request, key: &str, what: &str, example: &str) -> BTreeMap<String, f64> {
    let mut m = BTreeMap::new();
    match req.inputs.get(key) {
        None | Some(Value::Null) => {}
        Some(Value::Object(o)) => {
            for (k, v) in o {
                let Some(x) = v.as_f64().filter(|x| x.is_finite() && *x > 0.0) else {
                    fail(&format!("{key}.{k} must be a positive number ({what}), got {v}"), Some(example));
                };
                m.insert(k.trim().to_ascii_uppercase(), x);
            }
        }
        Some(v) => fail(&format!("{key} must be an object ({what}), got {v}"), Some(example)),
    }
    m
}

struct Residue {
    chain: String,
    res_seq: i32,
    res_name: String,
    atoms: Vec<usize>,
}

fn csv_cell(s: &str) -> String {
    if s.contains(',') || s.contains('"') { format!("\"{}\"", s.replace('"', "\"\"")) } else { s.to_string() }
}

fn main() {
    let req = Request::read();

    let text = read_text_or_file(&req, "structure_text", "structure_file").unwrap_or_else(|e| {
        fail(&e, Some("pass PDB or mmCIF text in structure_text, or a file in structure_file (structure_file=@r0001/model.pdb or a path imported into the lab)"))
    });

    let probe = req.f64("probe_radius_A").unwrap_or(1.4);
    if !probe.is_finite() || !(0.0..=10.0).contains(&probe) {
        fail("probe_radius_A must be between 0 and 10 Å", Some("write probe_radius_A=1.4 for water"));
    }
    let n_points = req.f64("n_points").unwrap_or(1000.0);
    if !n_points.is_finite() || n_points.fract() != 0.0 || !(20.0..=50_000.0).contains(&n_points) {
        fail("n_points must be a whole number between 20 and 50000", Some("write n_points=1000; 100 is quick and good to about 1 %"));
    }
    let n_points = n_points as usize;
    let buried_below = req.f64("buried_below").unwrap_or(0.2);
    if !buried_below.is_finite() || !(0.0..=1.0).contains(&buried_below) {
        fail("buried_below must be between 0 and 1 (a share of the reference area)", Some("write buried_below=0.2"));
    }
    let include_h = req.bool("include_hydrogens").unwrap_or(false);
    let include_het = req.bool("include_hetatm").unwrap_or(false);

    let radii = number_map(&req, "radii_A", "element -> atom radius in Å", "write radii_A='{\"C\":1.7,\"N\":1.55,\"O\":1.52,\"S\":1.8}'");
    if radii.is_empty() {
        fail("radii_A is empty: no atom radius is known", Some("leave radii_A out to use the default set, or write radii_A='{\"C\":1.7,\"N\":1.55,\"O\":1.52,\"S\":1.8}'"));
    }
    if let Some((el, r)) = radii.iter().find(|(_, r)| **r > 10.0) {
        fail(&format!("radii_A.{el} is {r} Å; an atom radius above 10 Å is not an atom"), Some("radii are in ångström, for example C 1.7"));
    }
    let max_asa = number_map(&req, "max_asa_A2", "residue name -> reference area in Å^2", "write max_asa_A2='{\"ALA\":129,\"GLY\":104}' or leave it out");

    let polar: Vec<String> = match req.inputs.get("polar_elements") {
        None | Some(Value::Null) => vec!["N".into(), "O".into()],
        Some(Value::Array(a)) => a
            .iter()
            .map(|v| match v.as_str() {
                Some(s) if !s.trim().is_empty() => s.trim().to_ascii_uppercase(),
                _ => fail(&format!("polar_elements must be a list of element symbols, got {v}"), Some("write polar_elements='[\"N\",\"O\"]'")),
            })
            .collect(),
        Some(v) => fail(&format!("polar_elements must be a list of element symbols, got {v}"), Some("write polar_elements='[\"N\",\"O\"]'")),
    };
    let chain_filter: Vec<String> = req
        .str("chains")
        .unwrap_or("")
        .split(|c: char| c == ',' || c.is_whitespace())
        .filter(|s| !s.is_empty())
        .map(String::from)
        .collect();

    let mut warnings: Vec<String> = Vec::new();

    // Several models (NMR): keep the first, or the copies would bury one another.
    let is_cif = text.contains("_atom_site.");
    let mut used = text.as_str();
    if !is_cif {
        let models = text.lines().filter(|l| l.starts_with("MODEL ")).count();
        if let Some(pos) = text.find("\nENDMDL") {
            used = &text[..pos + 1];
        }
        if models > 1 {
            warnings.push(format!("the file holds {models} models; only the first is used"));
        }
    }
    let all = parse_structure(used).unwrap_or_else(|e| {
        fail(&format!("cannot read the structure: {e}"), Some("pass PDB text with ATOM records in fixed columns, or mmCIF with an _atom_site loop"))
    });

    // Select the atoms that take part.
    let (mut skipped_h, mut skipped_het, mut skipped_water, mut skipped_chain) = (0usize, 0usize, 0usize, 0usize);
    let mut atoms: Vec<&Atom> = Vec::new();
    let mut elements: Vec<String> = Vec::new();
    for a in &all {
        if is_water(a.res_name.trim()) {
            skipped_water += 1;
            continue;
        }
        if a.is_hetatm && !include_het {
            skipped_het += 1;
            continue;
        }
        if !chain_filter.is_empty() && !chain_filter.iter().any(|c| *c == a.chain) {
            skipped_chain += 1;
            continue;
        }
        let el = element_of(a);
        if (el == "H" || el == "D") && !include_h {
            skipped_h += 1;
            continue;
        }
        atoms.push(a);
        elements.push(el);
    }
    if atoms.is_empty() {
        let hint = if !chain_filter.is_empty() {
            "no atom is left in the chains asked for; leave chains empty to take every chain"
        } else if skipped_het > 0 {
            "only HETATM records were found; write include_hetatm=true to count them"
        } else if skipped_h > 0 {
            "only hydrogens were found; write include_hydrogens=true"
        } else {
            "the structure holds only water"
        };
        fail("no atom is left to measure after the filters", Some(hint));
    }
    if atoms.len() > MAX_ATOMS {
        fail(&format!("{} atoms is above the limit of {MAX_ATOMS}", atoms.len()), Some("measure one chain at a time with chains=\"A\""));
    }

    let mut centres: Vec<[f64; 3]> = Vec::with_capacity(atoms.len());
    let mut rads: Vec<f64> = Vec::with_capacity(atoms.len());
    for (a, el) in atoms.iter().zip(&elements) {
        if a.coord.iter().any(|x| !x.is_finite() || x.abs() > 1e7) {
            fail(&format!("atom {} ({} {}{}) has a coordinate that is not a usable number", a.serial, a.name, a.res_name, a.res_seq), Some("coordinates are in ångström, in columns 31-54 of a PDB ATOM record"));
        }
        let Some(r) = radii.get(el) else {
            fail(
                &format!("no radius for element '{el}' (atom {} {} in {} {}{})", a.serial, a.name, a.res_name, a.chain, a.res_seq),
                Some(&format!("add it to radii_A (the whole set must be given), for example radii_A='{{\"{el}\":1.8,\"C\":1.7,\"N\":1.55,\"O\":1.52,\"S\":1.8}}'; or leave HETATM records out with include_hetatm=false")),
            );
        };
        if r + probe <= 0.0 {
            fail("atom radius plus probe radius must be above zero", Some("write probe_radius_A=1.4"));
        }
        centres.push(a.coord);
        rads.push(r + probe);
    }

    let pts = sphere_points(n_points);
    let (area, twins) = shrake_rupley(&centres, &rads, &pts);
    if twins > 0 {
        warnings.push(format!("{twins} atoms sit exactly on an earlier atom of the same radius (duplicates or alternate copies); each is counted as buried"));
    }
    let total: f64 = area.iter().sum();
    let free: f64 = rads.iter().map(|r| 4.0 * PI * r * r).sum();

    // The same structure with half the points: how far the answer still moves.
    let half_pts = sphere_points((n_points / 2).max(10));
    let (half_area, _) = shrake_rupley(&centres, &rads, &half_pts);
    let half_total: f64 = half_area.iter().sum();
    let convergence_rel = if total > 0.0 { (total - half_total).abs() / total } else { 0.0 };
    let converged = convergence_rel <= 0.01;
    if !converged {
        warnings.push(format!(
            "halving the sphere points moves the total by {:.2} %: raise n_points",
            100.0 * convergence_rel
        ));
    }

    let is_polar: Vec<bool> = elements.iter().map(|e| polar.iter().any(|p| p == e)).collect();
    // `+ 0.0` turns the empty sum's -0.0 into 0.0.
    let polar_total: f64 = area.iter().zip(&is_polar).filter(|(_, p)| **p).map(|(a, _)| *a).sum::<f64>() + 0.0;
    let apolar_total = total - polar_total;

    // Residues: atoms sharing chain, number and name, in file order.
    let mut residues: Vec<Residue> = Vec::new();
    let mut index: HashMap<(String, i32, String), usize> = HashMap::new();
    for (i, a) in atoms.iter().enumerate() {
        let k = (a.chain.clone(), a.res_seq, a.res_name.trim().to_string());
        let idx = *index.entry(k.clone()).or_insert_with(|| {
            residues.push(Residue { chain: k.0.clone(), res_seq: k.1, res_name: k.2.clone(), atoms: vec![] });
            residues.len() - 1
        });
        residues[idx].atoms.push(i);
    }

    let use_supplied = !max_asa.is_empty();
    let mut res_rows: Vec<Value> = Vec::with_capacity(residues.len());
    let mut buried_names: Vec<String> = Vec::new();
    let mut rel_sum = 0.0;
    let mut rel_count = 0usize;
    let mut res_csv = String::from("residue,chain,res_seq,res_name,atoms,sasa_A2,polar_A2,apolar_A2,reference_A2,relative,buried\n");
    let mut chain_stats: BTreeMap<String, (f64, f64, usize, usize, usize)> = BTreeMap::new(); // sasa, polar, residues, atoms, buried
    let mut chain_order: Vec<String> = Vec::new();
    for r in &residues {
        let sasa: f64 = r.atoms.iter().map(|&i| area[i]).sum();
        let pol: f64 = r.atoms.iter().filter(|&&i| is_polar[i]).map(|&i| area[i]).sum::<f64>() + 0.0;
        let reference: Option<f64> = if use_supplied {
            max_asa.get(&r.res_name.to_ascii_uppercase()).copied()
        } else {
            let c: Vec<[f64; 3]> = r.atoms.iter().map(|&i| centres[i]).collect();
            let rr: Vec<f64> = r.atoms.iter().map(|&i| rads[i]).collect();
            Some(shrake_rupley(&c, &rr, &pts).0.iter().sum())
        };
        let relative = reference.filter(|x| *x > 0.0).map(|x| sasa / x);
        let buried = relative.map(|x| x < buried_below);
        let label = format!("{}:{}{}", r.chain, r.res_name, r.res_seq);
        if let Some(x) = relative {
            rel_sum += x;
            rel_count += 1;
        }
        if buried == Some(true) {
            buried_names.push(label.clone());
        }
        if !chain_stats.contains_key(&r.chain) {
            chain_order.push(r.chain.clone());
        }
        let cs = chain_stats.entry(r.chain.clone()).or_insert((0.0, 0.0, 0, 0, 0));
        cs.0 += sasa;
        cs.1 += pol;
        cs.2 += 1;
        cs.3 += r.atoms.len();
        if buried == Some(true) {
            cs.4 += 1;
        }
        let num = |x: Option<f64>| x.map(|v| format!("{v:.4}")).unwrap_or_default();
        let _ = writeln!(
            res_csv,
            "{},{},{},{},{},{:.4},{:.4},{:.4},{},{},{}",
            csv_cell(&label),
            csv_cell(&r.chain),
            r.res_seq,
            csv_cell(&r.res_name),
            r.atoms.len(),
            sasa,
            pol,
            sasa - pol,
            num(reference),
            relative.map(|v| format!("{v:.5}")).unwrap_or_default(),
            buried.map(|b| if b { "yes" } else { "no" }).unwrap_or("")
        );
        res_rows.push(json!({
            "name": label,
            "chain": r.chain,
            "res_seq": r.res_seq,
            "res_name": r.res_name,
            "atoms": r.atoms.len(),
            "sasa_A2": finite_json(sasa),
            "polar_A2": finite_json(pol),
            "apolar_A2": finite_json(sasa - pol),
            "reference_A2": reference.map(finite_json).unwrap_or(Value::Null),
            "relative": relative.map(finite_json).unwrap_or(Value::Null),
            "buried": buried.map(Value::Bool).unwrap_or(Value::Null),
            "exposed": buried.map(|b| Value::Bool(!b)).unwrap_or(Value::Null),
        }));
    }

    // Chains: area in the assembly, and alone (every other chain removed) when there are several.
    let several = chain_order.len() > 1;
    let mut chains = Map::new();
    let mut chain_csv = String::from("chain,residues,atoms,sasa_A2,polar_A2,apolar_A2,buried_residues,alone_sasa_A2,lost_on_assembly_A2\n");
    let mut alone_sum = 0.0;
    for ch in &chain_order {
        let (sasa, pol, nres, nat, nbur) = chain_stats[ch];
        let alone = if several {
            let idx: Vec<usize> = (0..atoms.len()).filter(|&i| atoms[i].chain == *ch).collect();
            let c: Vec<[f64; 3]> = idx.iter().map(|&i| centres[i]).collect();
            let rr: Vec<f64> = idx.iter().map(|&i| rads[i]).collect();
            shrake_rupley(&c, &rr, &pts).0.iter().sum::<f64>()
        } else {
            sasa
        };
        alone_sum += alone;
        let _ = writeln!(chain_csv, "{},{nres},{nat},{sasa:.4},{pol:.4},{:.4},{nbur},{alone:.4},{:.4}", csv_cell(ch), sasa - pol, alone - sasa);
        chains.insert(
            ch.clone(),
            json!({
                "residues": nres,
                "atoms": nat,
                "sasa_A2": finite_json(sasa),
                "polar_A2": finite_json(pol),
                "apolar_A2": finite_json(sasa - pol),
                "buried_residues": nbur,
                "alone_sasa_A2": finite_json(alone),
                "lost_on_assembly_A2": finite_json(alone - sasa),
            }),
        );
    }
    // One chain: nothing lies between chains (the two sums differ only by rounding).
    let buried_between = if several { alone_sum - total } else { 0.0 };

    let mut atom_csv = String::from("serial,atom,element,residue,chain,res_seq,radius_A,sasa_A2,polar\n");
    for (i, a) in atoms.iter().enumerate() {
        let _ = writeln!(
            atom_csv,
            "{},{},{},{},{},{},{:.3},{:.4},{}",
            a.serial,
            csv_cell(&a.name),
            csv_cell(&elements[i]),
            csv_cell(a.res_name.trim()),
            csv_cell(&a.chain),
            a.res_seq,
            rads[i] - probe,
            area[i],
            if is_polar[i] { "yes" } else { "no" }
        );
    }
    for (name, body) in [("residues.csv", &res_csv), ("chains.csv", &chain_csv), ("atoms.csv", &atom_csv)] {
        if let Err(e) = std::fs::write(out(name), body) {
            fail(&format!("cannot write out/{name}: {e}"), None);
        }
    }

    let min_atom = area.iter().cloned().fold(f64::INFINITY, f64::min);
    let max_atom = area.iter().cloned().fold(0.0, f64::max);
    let rmax = rads.iter().cloned().fold(0.0, f64::max);
    if !use_supplied {
        // Nothing to add: the reference is computed.
    } else {
        let missing = residues.iter().filter(|r| !max_asa.contains_key(&r.res_name.to_ascii_uppercase())).count();
        if missing > 0 {
            warnings.push(format!("{missing} residues have no entry in max_asa_A2: their relative accessibility is left empty"));
        }
    }

    done(json!({
        "total_sasa_A2": finite_json(total),
        "polar_sasa_A2": finite_json(polar_total),
        "apolar_sasa_A2": finite_json(apolar_total),
        "polar_fraction": if total > 0.0 { finite_json(polar_total / total) } else { Value::Null },
        "exposed_fraction": if free > 0.0 { finite_json(total / free) } else { Value::Null },
        "free_atoms_sasa_A2": finite_json(free),
        "min_atom_sasa_A2": finite_json(min_atom),
        "max_atom_sasa_A2": finite_json(max_atom),
        "n_atoms": atoms.len(),
        "n_residues": residues.len(),
        "n_chains": chain_order.len(),
        "n_buried_residues": buried_names.len(),
        "buried_fraction": if rel_count > 0 { finite_json(buried_names.len() as f64 / rel_count as f64) } else { Value::Null },
        "mean_relative_accessibility": if rel_count > 0 { finite_json(rel_sum / rel_count as f64) } else { Value::Null },
        "buried_between_chains_A2": finite_json(buried_between),
        "half_points_total_sasa_A2": finite_json(half_total),
        "convergence_rel": finite_json(convergence_rel),
        "converged": converged,
        "point_area_A2": finite_json(4.0 * PI * rmax * rmax / n_points as f64),
        "reference": if use_supplied { "max_asa_A2 as supplied" } else { "the same residue alone (every other residue removed)" },
        "chains": Value::Object(chains),
        "residues": res_rows,
        "buried_residues": buried_names,
        "skipped": {"hydrogens": skipped_h, "hetatm": skipped_het, "water": skipped_water, "other_chains": skipped_chain},
        "warnings": warnings,
    }));
}
