//! Calculation sheets built over MCP (use-case replay UC-FORGE-01, 2026-11-12): two table commands
//! accepted their input and did nothing with it.

use bench_draft_engine::Session;
use bench_draft_engine::doc::{EntityKind, Handle, Table};
use serde_json::json;

fn table(s: &Session, h: &str) -> Table {
    match &s.doc().unwrap().entity(Handle::parse_hex(h).unwrap()).unwrap().kind {
        EntityKind::Table(t) => t.clone(),
        k => panic!("not a table: {k:?}"),
    }
}

#[test]
fn formulas_given_when_the_table_is_made_are_evaluated() {
    let mut s = Session::new();
    let r = s.execute("table", &json!({ "at": [0, 0], "cells": [["2", "=A1*3"], ["5", "=Sum(A1:A2)"]] })).unwrap();
    let t = table(&s, r["handle"].as_str().unwrap());
    assert_eq!(t.cells[0][1].formula.as_deref(), Some("=A1*3"));
    assert_eq!((t.cells[0][1].text.as_str(), t.cells[1][1].text.as_str()), ("6", "7"));
    // A formula CADCraft can't evaluate is an error, as in TABLE.SET, not text that looks like one.
    assert!(s.execute("table", &json!({ "at": [0, 0], "cells": [["=A1*("]] })).is_err());
    // Titles and headers stay text.
    let r = s.execute("table", &json!({ "at": [0, 0], "title": "=x", "header": ["=y"], "cells": [["1"]] })).unwrap();
    let t = table(&s, r["handle"].as_str().unwrap());
    assert!(t.cells[0][0].formula.is_none() && t.cells[1][0].formula.is_none());
}

#[test]
fn a_cell_style_for_a_column_alone_styles_its_data_rows() {
    let mut s = Session::new();
    s.execute("tablestyle.cellstyle", &json!({ "name": "Area", "format": "decimal", "precision": 4 })).unwrap();
    let r = s
        .execute("table", &json!({ "at": [0, 0], "title": "t", "header": ["D", "At"], "cells": [["0.25", "=0.7854*A3^2"], ["0.6", "=0.7854*A4^2"]] }))
        .unwrap();
    let h = r["handle"].as_str().unwrap().to_string();
    s.execute("table.cellstyle", &json!({ "handle": h, "style": "Area", "col": 1 })).unwrap();
    let t = table(&s, &h);
    let styles: Vec<&str> = t.cells.iter().map(|row| row[1].style.as_str()).collect();
    assert_eq!(styles, ["", "", "Area", "Area"], "title and header keep their styles");
    assert_eq!((t.cells[2][1].text.as_str(), t.cells[3][1].text.as_str()), ("0.0491", "0.2827"));
}
