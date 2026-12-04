# /// script
# requires-python = ">=3.11"
# dependencies = ["matplotlib==3.10.0"]
# ///
"""Bench instrument: line plot of CSV columns."""
import csv
import io
import json
import os

import matplotlib

matplotlib.use("Agg")
import matplotlib.pyplot as plt


def fail(error, hint=None):
    json.dump({"error": error, "hint": hint}, open("result.json", "w"))
    raise SystemExit(0)


req = json.load(open("request.json"))["inputs"]
if "csv" in req:
    text = open(req["csv"]).read()
elif "data" in req:
    text = req["data"]
else:
    fail("no data: pass csv (a file from an earlier run) or data (inline CSV text)",
         "for example csv=\"@r0003/deflection.csv\"")
def table(text):
    rows = list(csv.reader(io.StringIO(text)))
    return rows[0], [r for r in rows[1:] if r]


header, rows = table(text)
x = req.get("x", header[0])
group = req.get("group")
ys = [c.strip() for c in req["y"].split(",")] if "y" in req else [c for c in header if c not in (x, group)]
missing = [c for c in [x, *ys, *([group] if group else [])] if c not in header]
if missing:
    fail(f"no column {', '.join(missing)}; the CSV has: {', '.join(header)}", "pick x and y from those columns")
col = {c: [float(r[header.index(c)]) for r in rows] for c in [x, *ys]}
over = None
if "overlay_csv" in req:
    oh, orows = table(open(req["overlay_csv"]).read())
    om = [c for c in [x, *ys, *([group] if group else [])] if c not in oh]
    if om:
        fail(f"the overlay has no column {', '.join(om)}; it has: {', '.join(oh)}")
    over = (oh, orows)


def series(h, rs):
    """(name, xs, {y: values}) per group value, in order of first appearance."""
    if not group:
        return [("", [float(r[h.index(x)]) for r in rs], {c: [float(r[h.index(c)]) for r in rs] for c in ys})]
    out = {}
    for r in rs:
        g = r[h.index(group)]
        xs, yv = out.setdefault(g, ([], {c: [] for c in ys}))
        xs.append(float(r[h.index(x)]))
        for c in ys:
            yv[c].append(float(r[h.index(c)]))
    return [(g, xs, yv) for g, (xs, yv) in out.items()]


fig, ax = plt.subplots(figsize=(7, 4), dpi=100)
colors = plt.rcParams["axes.prop_cycle"].by_key()["color"]
lab = req.get("label", "")
olab = req.get("overlay_label", "overlay")
main = series(header, rows)
n_series = 0
for i, (g, xs, yv) in enumerate(main):
    for j, c in enumerate(ys):
        k = (i * len(ys) + j) % len(colors)
        name = " ".join(t for t in [lab, f"{group} {g}" if group else "", c if len(ys) > 1 else ""] if t) or c
        ax.plot(xs, yv[c], label=name, linewidth=1.6, color=colors[k])
        n_series += 1
if over:
    for i, (g, xs, yv) in enumerate(series(*over)):
        for j, c in enumerate(ys):
            k = (i * len(ys) + j) % len(colors)
            name = " ".join(t for t in [olab, c if len(ys) > 1 else ""] if t)
            # Thin black dashes on top: visible even where the two agree to the line width.
            ax.plot(xs, yv[c], label=name if i == 0 else None, linewidth=1.0, linestyle=(0, (4, 3)), color="black", alpha=0.85, zorder=3)
            n_series += 1
if req["logy"]:
    ax.set_yscale("log")
ax.set_xlabel(req.get("xlabel", x))
ax.set_ylabel(req.get("ylabel", ys[0] if len(ys) == 1 else ""))
if req["title"]:
    ax.set_title(req["title"])
if n_series > 1:
    ax.legend(fontsize=8)
ax.grid(alpha=0.3)
fig.tight_layout()
os.makedirs("out", exist_ok=True)
fig.savefig("out/plot.png", metadata={"Software": None})
values = {"points": len(rows), "series": n_series}
for c in ys:
    values[f"{c}_min"], values[f"{c}_max"] = min(col[c]), max(col[c])
json.dump({"values": values}, open("result.json", "w"))
