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
    let only: Option<Vec<String>> = req.inputs.get("columns").and_then(Value::as_array).map(|a| {
        a.iter()
            .filter_map(|v| v.as_str().map(String::from))
            .collect()
    });

    let mut cells = Map::new();
    let mut worst: Option<(String, f64)> = None;
    let mut all_within = true;
    let mut warnings = Vec::new();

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
            if a == 0.0 {
                continue;
            }
            let e = (b - a) / a.abs();
            let ok = e.abs() <= tol;
            if !ok {
                all_within = false;
                warnings.push(format!(
                    "{row} {col}: {:+.2} % is outside ±{} %",
                    100.0 * e,
                    100.0 * tol
                ));
            }
            let key = format!("{row} {col}");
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
    let max_abs_err = worst.as_ref().map(|w| 100.0 * w.1).unwrap_or(0.0);
    let worst_key = worst.map(|w| w.0);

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
