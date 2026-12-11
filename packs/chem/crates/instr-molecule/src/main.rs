//! Bench instrument `molecule`: reads SMILES (one per line, optional name after whitespace),
//! returns formula, average and monoisotopic mass and descriptors for each, and writes
//! molecules.csv and library.sdf.
//!
//! Refused, with the line and the reason: a SMILES that does not parse, a B, C, N, O or F atom
//! with more bonds than its normal valences allow (for example a neutral carbon with five), and an
//! isotope label (`[13CH4]`): the crate has no table of isotope masses, so the masses would be
//! those of the unlabelled molecule. A reading that cannot be given
//! honestly is null with a warning: TPSA when an N or O atom is of a type outside the
//! contribution table, the exact mass when an element has no natural isotopic composition.

use bench_chem::descriptors::{describe, tpsa_detail};
use bench_chem::{Composition, Record, atom_valence, read_smiles, write_sdf, write_molfile};
use bench_protocol::{Request, done, fail, out};
use serde_json::{Value, json};
use std::fmt::Write;

/// One CSV field, quoted when it holds a comma, a quote or a line break (RFC 4180).
fn csv_field(s: &str) -> String {
    if s.contains([',', '"', '\n', '\r']) { format!("\"{}\"", s.replace('"', "\"\"")) } else { s.to_string() }
}

fn main() {
    let req = Request::read();
    let text = req.str("smiles").unwrap_or("");
    let lines: Vec<&str> = text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')).collect();
    if lines.is_empty() {
        fail("no SMILES given", Some("pass smiles: one per line, optionally followed by a name"));
    }
    let mut rows = vec![];
    let mut records = vec![];
    let mut csv = String::from("name,smiles,formula,mw,exact_mass,logp,tpsa,hbd,hba,rotatable_bonds,heavy_atoms,lipinski_violations\n");
    for (i, line) in lines.iter().enumerate() {
        let (smi, name) = match line.split_once(char::is_whitespace) {
            Some((s, n)) => (s, n.trim().to_string()),
            None => (*line, format!("mol{}", i + 1)),
        };
        let m = match read_smiles(smi) {
            Ok(m) => m,
            Err(e) => fail(&format!("line {} ({smi}): {e}", i + 1), Some("fix or remove that SMILES; the others are fine")),
        };
        // Only B, C, N, O and F: a second-period atom cannot hold more bonds than its octet allows.
        // Heavier atoms can (ClO4-, ClF3, SF6), so for them the normal valences are not a limit.
        if let Some((id, a)) = m.atoms().find(|(id, a)| (5..=9).contains(&a.element.number()) && atom_valence(&m, *id).over_valent) {
            fail(
                &format!("line {} ({smi}): atom {} ({}) has more bonds than {} can hold with this charge", i + 1, id.0 + 1, a.element.symbol(), a.element.symbol()),
                Some("check the SMILES; a charged atom needs its charge written, e.g. [N+]"),
            );
        }
        let comp = Composition::whole(&m);
        if !comp.labels.is_empty() {
            fail(
                &format!("line {} ({smi}): isotope labels ({}) are not supported: this instrument has no table of isotope masses, so its masses would be those of the unlabelled molecule", i + 1, comp.label_text()),
                Some("remove the mass numbers (e.g. [13CH4] -> C) to get the natural-abundance formula and masses"),
            );
        }
        let d = describe(&m);
        let (tpsa_value, tpsa_estimated) = tpsa_detail(&m);
        let mut warnings: Vec<String> = vec![];
        let tpsa = if tpsa_estimated == 0 {
            Some(tpsa_value)
        } else {
            warnings.push(format!("TPSA not given: {tpsa_estimated} N or O atom(s) of a type outside the Ertl contribution table"));
            None
        };
        let exact = comp.exact_mass();
        if exact.is_none() {
            warnings.push("exact mass not given: no isotope mass is tabulated for an element in this molecule".into());
        }
        let no_weight = comp.without_standard_weight();
        if !no_weight.is_empty() {
            warnings.push(format!("{} has no standard atomic weight; mw uses its mass number", no_weight.join(", ")));
        }
        let opt = |x: Option<f64>, digits: usize| x.map(|v| format!("{v:.digits$}")).unwrap_or_default();
        let _ = writeln!(
            csv,
            "{},{},{},{:.4},{},{:.3},{},{},{},{},{},{}",
            csv_field(&name),
            csv_field(smi),
            comp.formula(),
            comp.weight(),
            opt(exact, 6),
            d.logp,
            opt(tpsa, 2),
            d.hbd,
            d.hba,
            d.rotatable_bonds,
            d.heavy_atoms,
            d.lipinski_violations
        );
        let block = write_molfile(&m, &name).unwrap_or_else(|e| fail(&format!("{name}: {e}"), None));
        records.push(Record { name: name.clone(), block, fields: vec![("SMILES".into(), smi.into()), ("FORMULA".into(), comp.formula()), ("MW".into(), format!("{:.4}", comp.weight()))] });
        rows.push(json!({
            "name": name,
            "formula": comp.formula(),
            "mw": comp.weight(),
            "exact_mass": exact,
            "logp": d.logp,
            "tpsa": tpsa,
            "hbd": d.hbd,
            "hba": d.hba,
            "rotatable_bonds": d.rotatable_bonds,
            "heavy_atoms": d.heavy_atoms,
            "lipinski_violations": d.lipinski_violations,
            "warnings": warnings,
        }));
    }
    std::fs::write(out("molecules.csv"), csv).unwrap();
    std::fs::write(out("library.sdf"), write_sdf(&records)).unwrap();
    let mut values = json!({"count": rows.len()});
    if rows.len() == 1 {
        for (k, v) in rows[0].as_object().unwrap() {
            values[k] = v.clone();
        }
    } else {
        values["molecules"] = Value::Array(rows);
    }
    done(values)
}
