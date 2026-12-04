//! Bench instrument `molecule`: reads SMILES (one per line, optional name after whitespace),
//! returns formula, average and monoisotopic mass and descriptors for each, and writes
//! molecules.csv and library.sdf.

use bench_chem::descriptors::describe;
use bench_chem::{Composition, Record, read_smiles, write_molfile, write_sdf};
use bench_protocol::{Request, done, fail, out};
use serde_json::{Value, json};
use std::fmt::Write;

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
        let comp = Composition::whole(&m);
        let d = describe(&m);
        let exact = comp.exact_mass();
        let _ = writeln!(
            csv,
            "{name},{smi},{},{:.4},{},{:.3},{:.2},{},{},{},{},{}",
            comp.formula(),
            comp.weight(),
            exact.map(|x| format!("{x:.6}")).unwrap_or_default(),
            d.logp, d.tpsa, d.hbd, d.hba, d.rotatable_bonds, d.heavy_atoms, d.lipinski_violations
        );
        let block = write_molfile(&m, &name).unwrap_or_else(|e| fail(&format!("{name}: {e}"), None));
        records.push(Record { name: name.clone(), block, fields: vec![("SMILES".into(), smi.into()), ("FORMULA".into(), comp.formula()), ("MW".into(), format!("{:.4}", comp.weight()))] });
        rows.push(json!({"name": name, "formula": comp.formula(), "mw": comp.weight(), "exact_mass": exact, "logp": d.logp, "tpsa": d.tpsa, "lipinski_violations": d.lipinski_violations}));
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
