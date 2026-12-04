# /// script
# requires-python = ">=3.11"
# dependencies = []
# ///
"""Bench instrument: compare two tables of numbers (a reference and a result to check), cell by
cell: relative error (measured - reference) / |reference|, the worst cell, and whether every cell
is within a tolerance. Tables are objects of rows ({"row": {"column": number}}), typically
another run's readings passed as "@r0012:critical". Only rows and columns present in both, and
numeric in both, are compared; columns can be named."""
import json
import math


def fail(error, hint=None):
    json.dump({"error": error, "hint": hint}, open("result.json", "w"))
    raise SystemExit(0)


req = json.load(open("request.json"))["inputs"]
ref, mea = req.get("reference"), req.get("measured")
if not isinstance(ref, dict) or not isinstance(mea, dict):
    fail("reference and measured must be tables: objects of rows", 'pass e.g. reference="@r0012:critical"')
tol = float(req.get("tolerance_rel", 0.025))
only = req.get("columns")
cells, worst = {}, None
for row, r in ref.items():
    m = mea.get(row)
    if not isinstance(r, dict) or not isinstance(m, dict):
        continue
    for col, a in r.items():
        if only and col not in only:
            continue
        b = m.get(col)
        if not isinstance(a, (int, float)) or not isinstance(b, (int, float)) or isinstance(a, bool) or isinstance(b, bool):
            continue
        if a == 0:
            continue
        e = (b - a) / abs(a)
        key = f"{row} {col}"
        cells[key] = {"row": row, "quantity": col, "reference": a, "measured": b, "error_pct": 100 * e, "ok": abs(e) <= tol}
        if worst is None or abs(e) > abs(cells[worst]["error_pct"]) / 100:
            worst = key
if not cells:
    fail("no numeric cell is in both tables", "check the row and column names")
values = {
    "cells": cells,
    "compared": len(cells),
    "tolerance_pct": 100 * tol,
    "max_abs_error_pct": max(abs(c["error_pct"]) for c in cells.values()),
    "worst": worst,
    "all_within": all(c["ok"] for c in cells.values()),
    "warnings": [f"{k}: {c['error_pct']:+.2f} % is outside ±{100 * tol:g} %" for k, c in cells.items() if not c["ok"]],
}
json.dump({"values": values}, open("result.json", "w"))
