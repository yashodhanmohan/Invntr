//! The reaction table: amounts, equivalents, theoretical mass and yield for the reaction on the
//! page. What the user types is kept in the document, keyed by each compound's role, canonical
//! SMILES and its place among identical compounds, so it survives moving and redrawing.

use std::collections::BTreeMap;

use serde_json::{Value as J, json};

use bench_chem::stoich::{Given, Role, RowInput, RowSpec, Table, compute};
use bench_chem::{AtomId, Composition, interpret_reaction, write_smiles};

use crate::commands::{CommandSpec, bad, strp};
use crate::{Document, Result, Session, cmd};

/// Largest number a user may type in any table cell.
const MAX_VALUE: f64 = 1e9;

fn has_reaction(s: &Session) -> std::result::Result<(), String> {
    if s.doc.scheme.arrows().next().is_some() { Ok(()) } else { Err("the drawing has no reaction arrow".into()) }
}

pub(crate) fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(
            "reaction.table",
            "Reaction Table",
            [],
            None,
            "{}: the reaction table: per compound its role, formula, MW, what was typed, and the worked-out mmol, mg, mL, equivalents, theoretical mg and % yield; plus the reference and limiting rows",
            has_reaction,
            table_cmd
        ),
        cmd!(
            "reaction.setAmount",
            "Set Amount",
            [],
            None,
            "{row: key or index, massMg? | mmol? | volumeMl? | equiv? (one amount; null clears it), density? (g/mL), molarity? (M), coefficient?, reference?: bool, obtainedMg?}: fill in a table row; null clears a field",
            has_reaction,
            set_amount
        ),
        cmd!("reaction.clearAmounts", "Clear Reaction Table", [], None, "{}: forget every amount typed into the reaction table", has_reaction, clear_amounts),
        cmd!("file.exportTable", "Export Reaction Table…", ["File"], None, "{path}: write the reaction table as CSV", has_reaction, export_table),
    ]
}

/// One compound in the table.
pub struct Row {
    pub key: String,
    pub role: Role,
    pub atoms: Vec<AtomId>,
    pub smiles: String,
    pub formula: String,
    pub weight: f64,
}

/// The compounds of the reaction on the page, reactants then reagents then products.
pub fn rows(doc: &Document) -> Option<Vec<Row>> {
    let m = &doc.molecule;
    let r = interpret_reaction(m, &doc.scheme)?;
    let mut seen: BTreeMap<(Role, String), usize> = BTreeMap::new();
    let mut out = Vec::new();
    for (role, parts) in [(Role::Reactant, &r.reactants), (Role::Reagent, &r.agents), (Role::Product, &r.products)] {
        for part in parts {
            let smiles = write_smiles(&m.subset(part));
            let n = seen.entry((role, smiles.clone())).or_insert(0);
            *n += 1;
            let c = Composition::of(m, part);
            out.push(Row { key: format!("{}:{}:{}", role.name(), smiles, n), role, atoms: part.clone(), smiles, formula: c.formula(), weight: c.weight() });
        }
    }
    Some(out)
}

/// The rows with what was typed, and the worked-out table.
pub fn work_out(doc: &Document) -> Option<(Vec<Row>, Vec<RowInput>, Table)> {
    let rows = rows(doc)?;
    let inputs: Vec<RowInput> = rows.iter().map(|r| doc.stoich.get(&r.key).cloned().unwrap_or_default()).collect();
    let specs: Vec<RowSpec> = rows.iter().zip(&inputs).map(|(r, i)| RowSpec { role: r.role, weight: r.weight, input: i.clone() }).collect();
    let table = compute(&specs);
    Some((rows, inputs, table))
}

fn milli(v: Option<f64>) -> J {
    v.map_or(J::Null, |v| json!(round(v * 1000.0)))
}

fn round(v: f64) -> f64 {
    // Four significant figures, enough for any balance.
    if v == 0.0 || !v.is_finite() {
        return v;
    }
    let scale = 10f64.powi(3 - v.abs().log10().floor() as i32);
    (v * scale).round() / scale
}

/// The table as JSON, in mg, mmol and mL.
pub fn table_json(doc: &Document) -> Option<J> {
    let (rows, inputs, t) = work_out(doc)?;
    let out: Vec<J> = rows
        .iter()
        .zip(&inputs)
        .zip(&t.rows)
        .enumerate()
        .map(|(i, ((row, input), res))| {
            let given = match input.given {
                Some(Given::Grams(g)) => json!({"massMg": round(g * 1000.0)}),
                Some(Given::Moles(n)) => json!({"mmol": round(n * 1000.0)}),
                Some(Given::Litres(l)) => json!({"volumeMl": round(l * 1000.0)}),
                Some(Given::Equiv(e)) => json!({"equiv": e}),
                None => J::Null,
            };
            json!({
                "index": i,
                "key": row.key,
                "role": row.role.name(),
                "smiles": row.smiles,
                "formula": row.formula,
                "mw": (row.weight * 1000.0).round() / 1000.0,
                "given": given,
                "density": input.density,
                "molarity": input.molarity,
                "coefficient": input.coefficient.unwrap_or(1.0),
                "obtainedMg": input.obtained.map(|g| round(g * 1000.0)),
                "mmol": milli(res.moles),
                "mg": milli(res.grams),
                "ml": milli(res.litres),
                "equiv": res.equiv.map(round),
                "theoreticalMg": milli(res.theoretical),
                "yield": res.yield_pct.map(|y| (y * 10.0).round() / 10.0),
                "reference": t.reference == Some(i),
                "limiting": res.limiting,
            })
        })
        .collect();
    Some(json!({"rows": out, "reference": t.reference, "limiting": t.limiting, "notes": t.notes}))
}

fn table_cmd(s: &mut Session, _: &J) -> Result<J> {
    table_json(&s.doc).ok_or_else(|| bad("reaction.table", "the drawing has no reaction arrow"))
}

/// A table cell value: `Ok(None)` for null (clear), an error for anything but a positive number
/// in range.
fn cell(cmd: &str, p: &J, key: &str) -> Result<Option<Option<f64>>> {
    match p.get(key) {
        None => Ok(None),
        Some(J::Null) => Ok(Some(None)),
        Some(v) => {
            let x = v.as_f64().filter(|x| x.is_finite() && *x > 0.0 && *x <= MAX_VALUE);
            x.map(|x| Some(Some(x))).ok_or_else(|| bad(cmd, format!("`{key}` must be a positive number up to {MAX_VALUE:e}, or null")))
        }
    }
}

fn set_amount(s: &mut Session, p: &J) -> Result<J> {
    const CMD: &str = "reaction.setAmount";
    let rows = rows(&s.doc).ok_or_else(|| bad(CMD, "the drawing has no reaction arrow"))?;
    let row = match p.get("row") {
        Some(J::String(k)) => rows.iter().find(|r| &r.key == k),
        Some(v) => v.as_u64().and_then(|i| usize::try_from(i).ok()).and_then(|i| rows.get(i)),
        None => None,
    }
    .ok_or_else(|| bad(CMD, "`row` must be a row key or index from reaction.table"))?;

    let mut input = s.doc.stoich.get(&row.key).cloned().unwrap_or_default();
    let amounts = [("massMg", 1e-3), ("mmol", 1e-3), ("volumeMl", 1e-3), ("equiv", 1.0)];
    let mut chosen = None;
    for (key, scale) in amounts {
        if let Some(v) = cell(CMD, p, key)? {
            if chosen.is_some() {
                return Err(bad(CMD, "give one amount: massMg, mmol, volumeMl or equiv"));
            }
            chosen = Some((key, v.map(|v| v * scale)));
        }
    }
    if let Some((key, v)) = chosen {
        if row.role == Role::Product && v.is_some() {
            return Err(bad(CMD, "a product's amount follows from the reactants; set obtainedMg instead"));
        }
        input.given = v.map(|v| match key {
            "massMg" => Given::Grams(v),
            "mmol" => Given::Moles(v),
            "volumeMl" => Given::Litres(v),
            _ => Given::Equiv(v),
        });
    }
    if let Some(v) = cell(CMD, p, "density")? {
        input.density = v;
    }
    if let Some(v) = cell(CMD, p, "molarity")? {
        input.molarity = v;
    }
    if let Some(v) = cell(CMD, p, "coefficient")? {
        input.coefficient = v;
    }
    if let Some(v) = cell(CMD, p, "obtainedMg")? {
        if row.role != Role::Product && v.is_some() {
            return Err(bad(CMD, "only a product has an obtained mass"));
        }
        input.obtained = v.map(|v| v * 1e-3);
    }
    let reference = match p.get("reference") {
        None | Some(J::Null) => None,
        Some(v) => Some(v.as_bool().ok_or_else(|| bad(CMD, "`reference` must be true or false"))?),
    };
    if reference == Some(true) && row.role != Role::Reactant {
        return Err(bad(CMD, "only a reactant can be the reference"));
    }
    let key = row.key.clone();
    s.edit("Set Amount", |s| {
        if reference == Some(true) {
            for v in s.doc.stoich.values_mut() {
                v.reference = false;
            }
        }
        if let Some(r) = reference {
            input.reference = r;
        }
        if input.is_empty() {
            s.doc.stoich.remove(&key);
        } else {
            s.doc.stoich.insert(key, input);
        }
        Ok(())
    })?;
    table_json(&s.doc).ok_or_else(|| bad(CMD, "the drawing has no reaction arrow"))
}

fn clear_amounts(s: &mut Session, _: &J) -> Result<J> {
    s.edit("Clear Reaction Table", |s| {
        s.doc.stoich.clear();
        Ok(json!({}))
    })
}

/// The table as CSV: one row per compound, in mg, mmol and mL.
pub fn table_csv(doc: &Document) -> Option<String> {
    let t = table_json(doc)?;
    let mut out = String::from("role,formula,smiles,mw,equiv,mmol,mg,ml,density_g_per_ml,molarity_m,theoretical_mg,obtained_mg,yield_pct,limiting\n");
    let num = |v: &J| v.as_f64().map(|x| x.to_string()).unwrap_or_default();
    for r in t["rows"].as_array().map(Vec::as_slice).unwrap_or_default() {
        let fields = [
            r["role"].as_str().unwrap_or_default().to_string(),
            r["formula"].as_str().unwrap_or_default().to_string(),
            format!("\"{}\"", r["smiles"].as_str().unwrap_or_default().replace('"', "\"\"")),
            num(&r["mw"]),
            num(&r["equiv"]),
            num(&r["mmol"]),
            num(&r["mg"]),
            num(&r["ml"]),
            num(&r["density"]),
            num(&r["molarity"]),
            num(&r["theoreticalMg"]),
            num(&r["obtainedMg"]),
            num(&r["yield"]),
            if r["limiting"] == true { "yes".into() } else { String::new() },
        ];
        out.push_str(&fields.join(","));
        out.push('\n');
    }
    Some(out)
}

fn export_table(s: &mut Session, p: &J) -> Result<J> {
    const CMD: &str = "file.exportTable";
    let path = strp(p, "path").filter(|x| !x.trim().is_empty()).ok_or_else(|| bad(CMD, "`path` is required"))?;
    let csv = table_csv(&s.doc).ok_or_else(|| bad(CMD, "the drawing has no reaction arrow"))?;
    crate::file_cmds::write_file(path, csv.as_bytes())?;
    Ok(json!({"path": path}))
}
