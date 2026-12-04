#![forbid(unsafe_code)]
//! lDDT, the local distance difference test (Mariani, Biasini, Barbato, Schwede, Bioinformatics
//! 29:2722, 2013), of a model against a reference, without superposition.
//!
//! Every pair of reference atoms from two different residues that lies closer than the inclusion
//! radius (15 Å) is a "local distance". It is preserved at a threshold t when the same two atoms
//! in the model are |d_model - d_reference| < t apart. The score is the preserved fraction
//! averaged over the thresholds (0.5, 1, 2 and 4 Å): once over all pairs (the global score), and
//! per residue over the pairs that residue takes part in. A reference atom the model does not
//! have keeps its pairs in the count and preserves none of them.
//!
//! Conventions, stated because the boundary cases depend on them: both comparisons are strict
//! (d < radius, |difference| < threshold); atoms are matched by chain, residue number, insertion
//! code and atom name, never by sequence alignment; chemically equivalent atoms (Asp OD1/OD2, a
//! flipped Phe ring) are compared by name as written; no stereochemistry check is applied.

use bench_protocol::{Request, done, fail, out};
use bench_science::finite_json;
use bench_science::pdb::parse_structure;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;

/// Above this the all-pairs loop takes longer than the manifest's timeout allows.
const MAX_ATOMS: usize = 60_000;

#[derive(Clone)]
struct RawAtom {
    chain: String,
    res_seq: i32,
    icode: String,
    res_name: String,
    name: String,
    element: String,
    hetatm: bool,
    coord: [f64; 3],
}

struct Residue {
    name: String,
    chain: String,
    res_seq: i32,
    res_name: String,
    atoms: usize,
    atoms_in_model: usize,
}

struct Site {
    res: usize,
    r: [f64; 3],
    m: Option<[f64; 3]>,
}

fn col(line: &str, a: usize, b: usize) -> &str {
    let e = b.min(line.len());
    if a >= e {
        return "";
    }
    line.get(a..e).unwrap_or("").trim()
}

/// ATOM and HETATM records of the first model of a PDB file, insertion codes kept.
fn parse_pdb(text: &str, which: &str) -> Vec<RawAtom> {
    let mut atoms = Vec::new();
    for (ln, line) in text.lines().enumerate() {
        if line.starts_with("ENDMDL") && !atoms.is_empty() {
            break;
        }
        let het = line.starts_with("HETATM");
        if !het && !line.starts_with("ATOM  ") {
            continue;
        }
        let mut coord = [0.0; 3];
        for (k, (a, b)) in [(30, 38), (38, 46), (46, 54)].into_iter().enumerate() {
            coord[k] = match col(line, a, b).parse::<f64>() {
                Ok(v) if v.is_finite() => v,
                _ => fail(
                    &format!("{which}: line {} has no readable coordinate in columns {}-{}", ln + 1, a + 1, b),
                    Some("PDB ATOM records are fixed-column: x in columns 31-38, y in 39-46, z in 47-54, in Å"),
                ),
            };
        }
        let name = col(line, 12, 16).to_string();
        let el = col(line, 76, 78);
        let element = if el.is_empty() {
            name.chars().find(|c| c.is_ascii_alphabetic()).map(|c| c.to_string()).unwrap_or_default()
        } else {
            el.to_string()
        };
        atoms.push(RawAtom {
            chain: col(line, 21, 22).to_string(),
            res_seq: col(line, 22, 26).parse().unwrap_or(0),
            icode: col(line, 26, 27).to_string(),
            res_name: col(line, 17, 20).to_string(),
            name,
            element: element.to_ascii_uppercase(),
            hetatm: het,
            coord,
        });
    }
    atoms
}

fn read_structure(req: &Request, text_key: &str, file_key: &str, which: &str) -> Vec<RawAtom> {
    let text = match req.str(text_key).filter(|s| !s.trim().is_empty()) {
        Some(s) => s.to_string(),
        None => {
            let path = req.str(file_key).unwrap_or("");
            std::fs::read_to_string(path).unwrap_or_else(|e| {
                fail(&format!("{which}: cannot read the staged file '{path}': {e}"), Some("pass a file of the lab (\"@r0001/model.pdb\") or the text itself"))
            })
        }
    };
    let atoms = if text.contains("_atom_site.") {
        let parsed = parse_structure(&text)
            .unwrap_or_else(|e| fail(&format!("{which}: {e}"), Some("give a PDB file or an mmCIF file with an _atom_site loop")));
        parsed
            .into_iter()
            .map(|a| RawAtom {
                chain: a.chain,
                res_seq: a.res_seq,
                icode: String::new(),
                res_name: a.res_name,
                name: a.name,
                element: a.element.to_ascii_uppercase(),
                hetatm: a.is_hetatm,
                coord: a.coord,
            })
            .collect()
    } else {
        parse_pdb(&text, which)
    };
    if atoms.is_empty() {
        fail(&format!("{which}: no ATOM records found"), Some("give PDB text (fixed-column ATOM lines) or mmCIF text with an _atom_site loop"));
    }
    if atoms.iter().any(|a| a.coord.iter().any(|c| !c.is_finite())) {
        fail(&format!("{which}: a coordinate is not a finite number"), Some("every atom needs finite x, y and z in Å"));
    }
    atoms
}

/// The atoms that are scored: one chain if asked, CA only or every heavy atom.
fn select(atoms: Vec<RawAtom>, chain: Option<&str>, all_atoms: bool, hetatm: bool) -> Vec<RawAtom> {
    atoms
        .into_iter()
        .filter(|a| chain.is_none_or(|c| a.chain == c))
        .filter(|a| !a.hetatm || (hetatm && !matches!(a.res_name.as_str(), "HOH" | "WAT" | "DOD")))
        .filter(|a| {
            if all_atoms {
                a.element != "H" && a.element != "D"
            } else {
                // A calcium ion is also named CA.
                a.name == "CA" && a.element != "CA" && a.res_name != "CA"
            }
        })
        .collect()
}

fn xyz_list(req: &Request, key: &str, nulls: bool) -> Vec<Option<[f64; 3]>> {
    let hint = "write a list of [x, y, z] in Å, one point per residue: [[0,0,0],[3.8,0,0]]";
    let Some(list) = req.inputs.get(key).and_then(Value::as_array) else {
        fail(&format!("{key} must be a list of [x, y, z] points"), Some(hint));
    };
    list.iter()
        .enumerate()
        .map(|(i, p)| {
            if p.is_null() && nulls {
                return None;
            }
            let c: Vec<f64> = p.as_array().map(|a| a.iter().filter_map(Value::as_f64).filter(|v| v.is_finite()).collect()).unwrap_or_default();
            if c.len() != 3 || p.as_array().is_none_or(|a| a.len() != 3) {
                fail(&format!("{key}: point {} is not three finite numbers", i + 1), Some(hint));
            }
            Some([c[0], c[1], c[2]])
        })
        .collect()
}

fn dist(a: &[f64; 3], b: &[f64; 3]) -> f64 {
    let (dx, dy, dz) = (a[0] - b[0], a[1] - b[1], a[2] - b[2]);
    (dx * dx + dy * dy + dz * dz).sqrt()
}

fn has_text(req: &Request, key: &str) -> bool {
    req.str(key).is_some_and(|s| !s.trim().is_empty())
}

fn main() {
    let req = Request::read();

    let mode = req.str("atoms").unwrap_or("ca").to_string();
    if mode != "ca" && mode != "all" {
        fail(&format!("atoms is '{mode}', which is not a selection this instrument knows"), Some("write atoms=\"ca\" (one CA per residue) or atoms=\"all\" (every heavy atom)"));
    }
    let radius = match req.inputs.get("inclusion_radius_A") {
        None | Some(Value::Null) => 15.0,
        Some(v) => v.as_f64().unwrap_or(f64::NAN),
    };
    if !(radius.is_finite() && radius > 0.0 && radius <= 100.0) {
        fail("inclusion_radius_A must be a number above 0 and at most 100 Å", Some("write inclusion_radius_A=15, the radius lDDT is defined with"));
    }
    let thresholds: Vec<f64> = match req.inputs.get("thresholds_A") {
        None | Some(Value::Null) => vec![0.5, 1.0, 2.0, 4.0],
        Some(v) => {
            let hint = "write thresholds_A=[0.5,1,2,4], the four lDDT is defined with";
            let list = v.as_array().unwrap_or_else(|| fail("thresholds_A must be a list of numbers in Å", Some(hint)));
            let t: Vec<f64> = list.iter().map(|x| x.as_f64().unwrap_or(f64::NAN)).collect();
            if t.is_empty() || t.len() > 16 || t.iter().any(|x| !(x.is_finite() && *x > 0.0 && *x <= 100.0)) {
                fail("thresholds_A must hold 1 to 16 numbers, each above 0 and at most 100 Å", Some(hint));
            }
            t
        }
    };

    let by_structure = [("reference_text", "reference_file"), ("model_text", "model_file")].map(|(t, f)| has_text(&req, t) || has_text(&req, f));
    let by_xyz = ["reference_xyz", "model_xyz"].map(|k| req.inputs.get(k).is_some_and(|v| !v.is_null()));
    let both_hint = "give reference_text and model_text (PDB or mmCIF text), or reference_file and model_file, or reference_xyz and model_xyz (lists of [x, y, z] in Å)";

    let mut residues: Vec<Residue> = Vec::new();
    let mut sites: Vec<Site> = Vec::new();
    let mut warnings: Vec<String> = Vec::new();
    let mut model_atoms_not_in_reference = 0usize;
    let mut name_mismatches = 0usize;
    let source;

    if by_xyz == [true, true] && by_structure == [false, false] {
        source = "xyz";
        let r = xyz_list(&req, "reference_xyz", false);
        let m = xyz_list(&req, "model_xyz", true);
        if r.len() != m.len() {
            fail(
                &format!("reference_xyz has {} points and model_xyz has {}", r.len(), m.len()),
                Some("the two lists are matched by position: give the same number of points, with null where the model has no residue"),
            );
        }
        for (i, (p, q)) in r.iter().zip(&m).enumerate() {
            residues.push(Residue { name: format!("{}", i + 1), chain: String::new(), res_seq: i as i32 + 1, res_name: String::new(), atoms: 1, atoms_in_model: usize::from(q.is_some()) });
            sites.push(Site { res: i, r: p.unwrap_or([0.0; 3]), m: *q });
        }
    } else if by_structure == [true, true] && by_xyz == [false, false] {
        source = "structure";
        let all_atoms = mode == "all";
        let hetatm = req.bool("include_hetatm").unwrap_or(false);
        let chain = req.str("chain").filter(|s| !s.trim().is_empty());
        let model_chain = req.str("model_chain").filter(|s| !s.trim().is_empty()).or(chain);
        // With a chain picked on either side the chain letters need not agree.
        let ignore_chain = chain.is_some() || model_chain.is_some();
        let reference = select(read_structure(&req, "reference_text", "reference_file", "reference"), chain, all_atoms, hetatm);
        let model = select(read_structure(&req, "model_text", "model_file", "model"), model_chain, all_atoms, hetatm);
        let what = if all_atoms { "heavy atoms" } else { "CA atoms" };
        if reference.is_empty() {
            fail(&format!("the reference has no {what} in the selection"), Some("check chain (the reference's chain letter) and atoms; include_hetatm=true scores HETATM residues too"));
        }
        if model.is_empty() {
            fail(&format!("the model has no {what} in the selection"), Some("check model_chain (the model's chain letter) and atoms"));
        }
        let key = |a: &RawAtom| (if ignore_chain { String::new() } else { a.chain.clone() }, a.res_seq, a.icode.clone(), a.name.clone());
        let mut model_at: HashMap<(String, i32, String, String), [f64; 3]> = HashMap::new();
        let mut model_res: HashMap<(String, i32, String), String> = HashMap::new();
        for a in &model {
            let k = key(a);
            model_res.entry((k.0.clone(), k.1, k.2.clone())).or_insert_with(|| a.res_name.clone());
            // First wins: the first alternate location, the first model.
            model_at.entry(k).or_insert(a.coord);
        }
        let mut seen: HashSet<(String, i32, String, String)> = HashSet::new();
        let mut res_at: HashMap<(String, i32, String), usize> = HashMap::new();
        for a in &reference {
            let k = key(a);
            if !seen.insert(k.clone()) {
                continue;
            }
            let rk = (k.0.clone(), k.1, k.2.clone());
            let ri = *res_at.entry(rk.clone()).or_insert_with(|| {
                if model_res.get(&rk).is_some_and(|n| *n != a.res_name) {
                    name_mismatches += 1;
                }
                residues.push(Residue {
                    name: format!("{}:{}{} {}", a.chain, a.res_seq, a.icode, a.res_name),
                    chain: a.chain.clone(),
                    res_seq: a.res_seq,
                    res_name: a.res_name.clone(),
                    atoms: 0,
                    atoms_in_model: 0,
                });
                residues.len() - 1
            });
            let m = model_at.get(&k).copied();
            residues[ri].atoms += 1;
            residues[ri].atoms_in_model += usize::from(m.is_some());
            sites.push(Site { res: ri, r: a.coord, m });
        }
        model_atoms_not_in_reference = model_at.keys().filter(|k| !seen.contains(*k)).count();
        if sites.iter().all(|s| s.m.is_none()) {
            fail(
                "no reference atom was found in the model: chain letters, residue numbers or atom names do not agree",
                Some("atoms are matched by chain, residue number, insertion code and atom name; set chain and model_chain to compare two chains with different letters, and renumber the model to the reference first if the numbering differs"),
            );
        }
    } else {
        fail("the reference and the model must be given the same way, once each", Some(both_hint));
    }

    let n = sites.len();
    if n < 2 {
        fail("fewer than two atoms to score", Some("lDDT needs at least two residues in the reference"));
    }
    if n > MAX_ATOMS {
        fail(
            &format!("{n} atoms to score, above the limit of {MAX_ATOMS}"),
            Some("score one chain (chain=\"A\") or use atoms=\"ca\""),
        );
    }

    // Every pair of reference atoms of two different residues closer than the radius.
    let nt = thresholds.len();
    let nres = residues.len();
    let mut total: u64 = 0;
    let mut kept = vec![0u64; nt];
    let mut res_total = vec![0u64; nres];
    let mut res_kept = vec![vec![0u64; nt]; nres];
    let pre = radius * radius * (1.0 + 1e-9);
    for i in 0..n {
        let (a, ri) = (&sites[i], sites[i].res);
        for j in (i + 1)..n {
            let b = &sites[j];
            if b.res == ri {
                continue;
            }
            let (dx, dy, dz) = (a.r[0] - b.r[0], a.r[1] - b.r[1], a.r[2] - b.r[2]);
            let d2 = dx * dx + dy * dy + dz * dz;
            if d2 > pre {
                continue;
            }
            let d_ref = d2.sqrt();
            if d_ref >= radius {
                continue;
            }
            total += 1;
            res_total[ri] += 1;
            res_total[b.res] += 1;
            if let (Some(p), Some(q)) = (&a.m, &b.m) {
                let diff = (dist(p, q) - d_ref).abs();
                for k in 0..nt {
                    if diff < thresholds[k] {
                        kept[k] += 1;
                        res_kept[ri][k] += 1;
                        res_kept[b.res][k] += 1;
                    }
                }
            }
        }
    }
    if total == 0 {
        fail(
            &format!("no two atoms of different residues lie within {radius} Å of each other in the reference: nothing to score"),
            Some("check the coordinates are in Å, or raise inclusion_radius_A"),
        );
    }

    let score = |kept: &[u64], total: u64| kept.iter().sum::<u64>() as f64 / (nt as f64 * total as f64);
    let lddt = score(&kept, total);
    let residue_lddt: Vec<Option<f64>> = (0..nres).map(|r| (res_total[r] > 0).then(|| score(&res_kept[r], res_total[r]))).collect();
    let scored: Vec<(usize, f64)> = residue_lddt.iter().enumerate().filter_map(|(i, v)| v.map(|x| (i, x))).collect();
    let mean_residue = scored.iter().map(|(_, x)| x).sum::<f64>() / scored.len() as f64;
    let (min_i, min_v) = scored.iter().copied().fold((0usize, f64::INFINITY), |m, c| if c.1 < m.1 { c } else { m });
    let missing_res = residues.iter().filter(|r| r.atoms_in_model == 0).count();
    let missing_atoms = sites.iter().filter(|s| s.m.is_none()).count();
    let no_pairs = nres - scored.len();

    if missing_res > 0 {
        warnings.push(format!("{missing_res} of {nres} reference residues have no atom in the model: their pairs count as not preserved"));
    } else if missing_atoms > 0 {
        warnings.push(format!("{missing_atoms} of {n} reference atoms are not in the model: their pairs count as not preserved"));
    }
    if name_mismatches > 0 {
        warnings.push(format!("{name_mismatches} residues carry a different residue name in the model: the numbering may not agree"));
    }
    if no_pairs > 0 {
        warnings.push(format!("{no_pairs} residues have no other residue within {radius} Å and get no score of their own"));
    }

    let frac = |k: u64, t: u64| k as f64 / t as f64;
    let threshold_rows: Vec<Value> = (0..nt)
        .map(|k| json!({"name": format!("{} Å", thresholds[k]), "threshold_A": thresholds[k], "preserved_pairs": kept[k], "preserved_fraction": frac(kept[k], total)}))
        .collect();
    let row = |i: usize| {
        let r = &residues[i];
        json!({
            "name": r.name, "chain": r.chain, "res_seq": r.res_seq, "res_name": r.res_name,
            "atoms": r.atoms, "atoms_in_model": r.atoms_in_model, "pairs": res_total[i],
            "lddt": residue_lddt[i].map(finite_json).unwrap_or(Value::Null),
        })
    };
    let mut order: Vec<(usize, f64)> = scored.clone();
    order.sort_by(|a, b| a.1.total_cmp(&b.1).then(a.0.cmp(&b.0)));
    let lowest: Vec<Value> = order.iter().take(10).map(|(i, _)| row(*i)).collect();

    let mut csv = String::from("residue,chain,res_seq,res_name,atoms,atoms_in_model,pairs,lddt");
    for t in &thresholds {
        let _ = write!(csv, ",preserved_fraction_{t}_A");
    }
    csv.push('\n');
    for (i, r) in residues.iter().enumerate() {
        let _ = write!(csv, "{},{},{},{},{},{},{},", r.name.replace(',', " "), r.chain, r.res_seq, r.res_name, r.atoms, r.atoms_in_model, res_total[i]);
        match residue_lddt[i] {
            Some(v) => {
                let _ = write!(csv, "{v}");
                for k in 0..nt {
                    let _ = write!(csv, ",{}", frac(res_kept[i][k], res_total[i]));
                }
            }
            None => csv.push_str(&",".repeat(nt)),
        }
        csv.push('\n');
    }
    if let Err(e) = std::fs::write(out("residue_lddt.csv"), csv) {
        fail(&format!("cannot write out/residue_lddt.csv: {e}"), None);
    }
    let mut tcsv = String::from("threshold_A,preserved_pairs,pairs_total,preserved_fraction\n");
    for k in 0..nt {
        let _ = writeln!(tcsv, "{},{},{},{}", thresholds[k], kept[k], total, frac(kept[k], total));
    }
    if let Err(e) = std::fs::write(out("thresholds.csv"), tcsv) {
        fail(&format!("cannot write out/thresholds.csv: {e}"), None);
    }

    done(json!({
        "lddt": finite_json(lddt),
        "mean_residue_lddt": finite_json(mean_residue),
        "min_residue_lddt": finite_json(min_v),
        "min_residue": residues[min_i].name,
        "pairs_total": total,
        "preserved_pairs": kept,
        "preserved_fraction": kept.iter().map(|k| frac(*k, total)).collect::<Vec<f64>>(),
        "thresholds_A": thresholds,
        "threshold_table": threshold_rows,
        "inclusion_radius_A": radius,
        "atoms": mode,
        "source": source,
        "reference_residues": nres,
        "residues_scored": scored.len(),
        "residues_missing_in_model": missing_res,
        "reference_atoms": n,
        "atoms_missing_in_model": missing_atoms,
        "model_atoms_not_in_reference": model_atoms_not_in_reference,
        "residue_name_mismatches": name_mismatches,
        "residue_names": residues.iter().map(|r| r.name.clone()).collect::<Vec<String>>(),
        "residue_lddt": residue_lddt.iter().map(|v| v.map(finite_json).unwrap_or(Value::Null)).collect::<Vec<Value>>(),
        "residue_pairs": res_total,
        "lowest_residues": lowest,
        "residues": (0..nres).map(row).collect::<Vec<Value>>(),
        "complete": missing_atoms == 0,
        "warnings": warnings,
    }));
}
