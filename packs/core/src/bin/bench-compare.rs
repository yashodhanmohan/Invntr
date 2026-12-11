#![forbid(unsafe_code)]

use bench_protocol::{Request, done, fail};
use serde_json::{Map, Value, json};

fn main() {
    let req = Request::read();
    let ref_obj = req
        .inputs
        .get("reference")
        .and_then(Value::as_object)
        .unwrap_or_else(|| {
            fail(
                "reference and measured must be tables: objects of rows",
                Some("pass e.g. reference=\"@r0012:critical\""),
            )
        });
    let mea_obj = req
        .inputs
        .get("measured")
        .and_then(Value::as_object)
        .unwrap_or_else(|| {
            fail(
                "reference and measured must be tables: objects of rows",
                Some("pass e.g. reference=\"@r0012:critical\""),
            )
        });
    let tol = req.f64("tolerance_rel").unwrap_or(0.025);
    let only: Option<Vec<String>> = req.inputs.get("columns").map(|v| {
        let a = v.as_array().unwrap_or_else(|| fail("columns must be a list of column names", None));
        a.iter()
            .map(|c| c.as_str().map(String::from).unwrap_or_else(|| fail(&format!("columns has {c}, which is not a column name (text)"), None)))
            .collect()
    });

    let mut cells = Map::new();
    let mut worst: Option<(String, f64)> = None;
    let mut all_within = true;
    let mut warnings = Vec::new();
    let mut used_cols: Vec<String> = Vec::new();

    for (row, r_val) in ref_obj {
        let Some(r) = r_val.as_object() else { continue };
        let Some(m) = mea_obj.get(row).and_then(Value::as_object) else { continue };
        for (col, a_val) in r {
            if let Some(ref cols) = only {
                if !cols.iter().any(|c| c == col) {
                    continue;
                }
            }
            let (Some(a), Some(b)) = (a_val.as_f64(), m.get(col).and_then(Value::as_f64)) else {
                continue;
            };
            if !used_cols.contains(col) {
                used_cols.push(col.clone());
            }
            let key = format!("{row} {col}");
            if cells.contains_key(&key) {
                fail(
                    &format!("two cells have the same name '{key}' (row and column names are joined with a space)"),
                    Some("rename a row or a column so that no row name plus column name repeats another"),
                );
            }
            if a == 0.0 {
                // A reference of exactly 0 has no relative error. 0 against 0 is skipped, as it
                // always was. Anything else against 0 is a disagreement, never a silent pass.
                if b != 0.0 {
                    all_within = false;
                    warnings.push(format!(
                        "{row} {col}: the reference is 0 and the measured value is {b}, so the relative error is unbounded"
                    ));
                    cells.insert(
                        key,
                        json!({
                            "row": row,
                            "quantity": col,
                            "reference": a,
                            "measured": b,
                            "error_pct": Value::Null,
                            "ok": false,
                        }),
                    );
                }
                continue;
            }
            let mut e = (b - a) / a.abs();
            if !e.is_finite() {
                // b - a overflowed (values near the largest double): the same quotient, taken apart.
                e = b / a.abs() - a.signum();
            }
            let ok = e.abs() <= tol;
            if !ok {
                all_within = false;
                warnings.push(format!(
                    "{row} {col}: {:+.2} % is outside ±{} %",
                    100.0 * e,
                    100.0 * tol
                ));
            }
            if worst.as_ref().map(|w| e.abs() > w.1).unwrap_or(true) {
                worst = Some((key.clone(), e.abs()));
            }
            cells.insert(
                key,
                json!({
                    "row": row,
                    "quantity": col,
                    "reference": a,
                    "measured": b,
                    "error_pct": 100.0 * e,
                    "ok": ok,
                }),
            );
        }
    }

    if cells.is_empty() {
        fail("no numeric cell is in both tables", Some("check the row and column names"));
    }
    if let Some(ref cols) = only {
        for c in cols {
            if !used_cols.contains(c) {
                warnings.push(format!("column '{c}' was asked for but no row has a number for it in both tables"));
            }
        }
    }
    let mut max_abs_err = Value::from(worst.as_ref().map(|w| 100.0 * w.1).unwrap_or(0.0));
    let mut worst_key = worst.map(|w| w.0);
    // A non-zero value against a reference of 0 is the worst cell: its relative error has no bound.
    if let Some((k, _)) = cells.iter().find(|(_, c)| c["error_pct"].is_null() && c["reference"] == json!(0.0)) {
        worst_key = Some(k.clone());
        max_abs_err = Value::Null;
    }

    done(json!({
        "cells": cells,
        "compared": cells.len(),
        "tolerance_pct": 100.0 * tol,
        "max_abs_error_pct": max_abs_err,
        "worst": worst_key,
        "all_within": all_within,
        "warnings": warnings,
    }));
}
