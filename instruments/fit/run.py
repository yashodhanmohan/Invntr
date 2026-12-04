# /// script
# requires-python = ">=3.11"
# dependencies = ["numpy==2.3.2", "scipy==1.16.1", "matplotlib==3.10.0"]
# ///
"""Bench instrument: nonlinear least-squares fit of a model to measured data.

Levenberg-Marquardt (MINPACK) and a trust-region method (SciPy), from the stated starting values,
tolerances at machine precision; "auto" runs both and keeps the better fit. Derivatives are exact,
by complex step, when the model accepts complex numbers (everything built from the allowed
functions does), else central differences. Standard errors from s^2 (J^T J)^-1.

A fit is reported `converged` only when the optimiser stopped normally AND the gradient at the
solution is negligible AND J^T J is well conditioned AND the standard errors are finite. Otherwise
`converged` is false and `warnings` says why and what to try: an optimiser's own success flag
is not trusted (UC-BENCH-01, 2026-11-18: two false "converged" results). The model is an expression in x and the parameter names (numpy functions: exp, log,
sqrt, sin, cos, tanh, arctan, pi; ^ means power).
"""
import csv
import io
import json
import math
import os
import re

import numpy as np
from scipy.optimize import least_squares

ALLOWED = {"exp": np.exp, "log": np.log, "log10": np.log10, "sqrt": np.sqrt, "sin": np.sin, "cos": np.cos,
           "tan": np.tan, "tanh": np.tanh, "arctan": np.arctan, "abs": np.abs, "pi": np.pi, "e": np.e}


def fail(error, hint=None):
    json.dump({"error": error, "hint": hint}, open("result.json", "w"))
    raise SystemExit(0)


req = json.load(open("request.json"))["inputs"]
text = open(req["csv"]).read() if "csv" in req else req.get("data")
if not text:
    fail("no data", "pass csv (a file from an earlier run or an import) or data (inline CSV)")
rows = list(csv.reader(io.StringIO(text)))
header, rows = [h.strip() for h in rows[0]], [r for r in rows[1:] if r and any(c.strip() for c in r)]
xc, yc = req.get("x", header[0]), req.get("y", header[1] if len(header) > 1 else "")
for c in (xc, yc):
    if c not in header:
        fail(f"no column {c!r}; the CSV has: {', '.join(header)}", "name x and y from those columns")
x = np.array([float(r[header.index(xc)]) for r in rows])
y = np.array([float(r[header.index(yc)]) for r in rows])

params = req["params"]
names = list(params)
if not names:
    fail("no parameters", 'pass params: {"b1": start, ...}')
expr = req["model"].replace("^", "**")
for word in re.findall(r"[A-Za-z_][A-Za-z_0-9]*", expr):
    if word not in ALLOWED and word not in names and word != "x":
        fail(f"the model uses {word!r}, which is neither x, a parameter nor an allowed function",
             f"parameters: {', '.join(names)}; functions: {', '.join(sorted(ALLOWED))}")
code = compile(expr, "model", "eval")


def model(b, xs):
    env = dict(ALLOWED, x=xs, **{n: v for n, v in zip(names, b)})
    with np.errstate(all="ignore"):
        return np.asarray(eval(code, {"__builtins__": {}}, env), dtype=float) * np.ones_like(xs)


def resid(b):
    return model(b, x) - y


def complex_ok(b):
    try:
        bc = np.asarray(b, float).astype(complex)
        bc[0] += 1e-30j
        env = dict(ALLOWED, x=x.astype(complex), **{n: v for n, v in zip(names, bc)})
        with np.errstate(all="ignore"):
            v = np.asarray(eval(code, {"__builtins__": {}}, env))
        return np.iscomplexobj(v)
    except Exception:
        return False


def jac_complex(b):
    b = np.asarray(b, float)
    J = np.empty((len(x), len(b)))
    for j in range(len(b)):
        h = 1e-30 * max(abs(b[j]), 1.0)  # any tiny step is exact; avoid underflow at 0
        bc = b.astype(complex)
        bc[j] += 1j * h
        env = dict(ALLOWED, x=x.astype(complex), **{n: v for n, v in zip(names, bc)})
        with np.errstate(all="ignore"):
            J[:, j] = (np.asarray(eval(code, {"__builtins__": {}}, env)) * np.ones_like(x)).imag / h
    return J


def jac_central(b):
    J = np.empty((len(x), len(b)))
    for j in range(len(b)):
        h = 1e-6 * max(abs(b[j]), 1e-12)
        bp, bm = b.copy(), b.copy()
        bp[j] += h
        bm[j] -= h
        J[:, j] = (model(bp, x) - model(bm, x)) / (2 * h)
    return J


b0 = np.array([float(params[n]) for n in names])
if not np.all(np.isfinite(resid(b0))):
    fail("the model is not finite at the starting values", "check the starting values and the model")
exact = complex_ok(b0)
jac = jac_complex if exact else "3-point"
jac_at = jac_complex if exact else jac_central
n, p = len(x), len(b0)
dof = n - p


def assess(r):
    """The fit's numbers and the reasons not to trust it, if any."""
    b = r.x
    res = resid(b)
    rss = float(res @ res)
    J = jac_at(b)
    warn = []
    if not r.success:
        warn.append(f"the optimiser stopped without converging: {r.message}")
    if not (np.all(np.isfinite(J)) and np.isfinite(rss)):
        return b, rss, np.full(p, np.nan), float("inf"), ["the model is not finite at the solution"]
    # Scale the columns of J to unit length: what is left is the problem's own conditioning.
    norms = np.linalg.norm(J, axis=0)
    if np.any(norms == 0):
        warn.append("the fit does not depend on " + ", ".join(nm for nm, v in zip(names, norms) if v == 0)
                    + " at the solution (a saturated or flat model): try another starting point or method")
        return b, rss, np.full(p, np.nan), float("inf"), warn
    Js = J / norms
    cond = float(np.linalg.cond(Js))
    grad = float(np.linalg.norm(Js.T @ res) / max(np.linalg.norm(res), 1e-300))
    s2 = rss / dof if dof > 0 else float("nan")
    try:
        se = np.sqrt(np.diag(s2 * np.linalg.inv(J.T @ J)))
    except np.linalg.LinAlgError:
        se = np.full(p, np.nan)
    if cond > 1e12:
        warn.append(f"J^T J is ill-conditioned (condition {cond:.1e}): the parameters are nearly dependent; standard errors are unreliable")
    if rss > 1e-24 * max(float(y @ y), 1e-300) and grad > 1e-6:
        warn.append(f"the gradient at the solution is not negligible (relative {grad:.1e}): not a minimum; try another starting point or method")
    if not np.all(np.isfinite(se)):
        warn.append("standard errors are not finite: the fit is degenerate at this solution")
    return b, rss, se, cond, warn


methods = ["lm", "trf"] if req["method"] == "auto" else [req["method"]]
tried = []
for m in methods:
    try:
        r = least_squares(resid, b0, method=m, jac=jac, xtol=1e-15, ftol=1e-15, gtol=1e-15,
                          max_nfev=req["max_evaluations"], x_scale="jac")
    except Exception as e:  # an optimiser that raises is one tried method, not a crash
        tried.append({"method": m, "error": str(e)})
        continue
    b, rss, se, cond, warn = assess(r)
    tried.append({"method": m, "rss": rss, "evaluations": int(r.nfev), "status": r.message, "warnings": warn, "_": (b, se, cond, r)})
ok = [t for t in tried if "_" in t and not t["warnings"]]
pool = ok or [t for t in tried if "_" in t]
if not pool:
    fail("every method failed: " + "; ".join(f"{t['method']}: {t.get('error')}" for t in tried), "check the model and the starting values")
best = min(pool, key=lambda t: t["rss"])
b, se, cond, r = best["_"]
rss, warnings = best["rss"], best["warnings"]
res = resid(b)
s2 = rss / dof if dof > 0 else float("nan")

os.makedirs("out", exist_ok=True)
with open("out/fit.csv", "w") as fh:
    fh.write(f"{xc},{yc},fitted,residual\n")
    for xi, yi, fi in zip(x, y, model(b, x)):
        fh.write(f"{xi!r},{yi!r},{fi!r},{yi - fi!r}\n")
def num(v):
    return float(v) if np.isfinite(v) else None  # JSON has no NaN


predictions = {}
for xv in req.get("predict", []):
    predictions[f"{float(xv):g}"] = num(model(b, np.array([float(xv)]))[0])

import matplotlib

matplotlib.use("Agg")
import matplotlib.pyplot as plt

fig, (a1, a2) = plt.subplots(2, 1, figsize=(7, 5.5), dpi=100, sharex=True, gridspec_kw={"height_ratios": [3, 1]})
xs = np.linspace(x.min(), x.max(), 400)
a1.plot(x, y, "o", ms=4, label="measured")
a1.plot(xs, model(b, xs), "-", lw=1.6, label="fit")
a1.set_ylabel(yc)
a1.legend()
a1.grid(alpha=0.3)
a1.set_title(req.get("title") or f"{yc} = {req['model']}")
a2.axhline(0, color="0.5", lw=0.8)
a2.plot(x, res * -1, "o", ms=3)
a2.set_ylabel("residual")
a2.set_xlabel(xc)
a2.grid(alpha=0.3)
fig.tight_layout()
fig.savefig("out/fit.png", metadata={"Software": None})

values = {"converged": not warnings, "method": best["method"], "status": r.message, "evaluations": int(r.nfev), "n": n,
          "dof": dof, "rss": num(rss), "residual_sd": num(math.sqrt(s2)) if dof > 0 else None,
          "params": {k: num(v) for k, v in zip(names, b)}, "std_errors": {k: num(v) for k, v in zip(names, se)},
          "condition": num(cond), "derivatives": "exact (complex step)" if exact else "central differences",
          "warnings": warnings,
          "methods_tried": [{k: v for k, v in t.items() if k != "_"} for t in tried]}
if predictions:
    values["predictions"] = predictions
json.dump({"values": values}, open("result.json", "w"))
