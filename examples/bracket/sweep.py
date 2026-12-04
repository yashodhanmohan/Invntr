"""A design study run through the Bench: size a steel wall bracket.

A 200 mm cantilever bracket (wall leg w wide), bolted to a wall with two M8 bolts, carries a 1.5 kN hanging load at a
hole near its tip. Material S235 (yield 235 MPa). Find the lightest plate (leg width w, arm depth h,
inside fillet radius R, thickness t) whose peak von Mises stress away from the bolts is at most yield / 2.

Every number comes from a journalled `draft` run (ForgeCraft's FEA on the shared drafting engine).
The sweep table goes through `plot`, and the chosen design gets a full FEA report.

    python3 examples/bracket/sweep.py
"""
import itertools
import json
import math
import os
import subprocess
import sys

BENCH = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
B = os.path.join(os.path.dirname(BENCH), "target", "release", "bench")
os.chdir(BENCH)
YIELD, LOAD, SF_MIN = 235.0, 1500.0, 2.0


def circle(cx, cy, r, n=48):
    return [[round(cx + r * math.cos(2 * math.pi * k / n), 4), round(cy + r * math.sin(2 * math.pi * k / n), 4)] for k in range(n)]


def geometry(w, h, R):
    """Wall leg w wide and 200 mm tall, arm h deep along the top, inside corner rounded to R."""
    y0 = 200 - h
    arc = [[round(w + R + R * math.cos(math.radians(a)), 4), round(y0 - R + R * math.sin(math.radians(a)), 4)] for a in range(180, 89, -6)]
    outline = [[0, 0], [w, 0]] + arc + [[200, y0], [200, 200], [0, 200]]
    holes = [(w / 2, 20), (w / 2, 60), (185, 200 - h / 2)]
    return outline, holes


def args(w, h, R, t, report=False):
    outline, holes = geometry(w, h, R)
    c = lambda i, p: ["--cmd", f"{i} {json.dumps(p)}"]
    a = ["run", "--metric"] + c("pline", {"points": outline, "closed": True})
    for x, y in holes:
        a += c("pline", {"points": circle(x, y, 4.5), "closed": True})
    a += c("fea.study", {"analysis": "planeStress", "thickness": t, "meshSize": 3, "name": f"w{w} h{h} R{R} t{t}",
                         "material": {"name": "S235", "e": 210000, "nu": 0.3, "yieldStrength": YIELD}})
    for x, y in holes[:2]:
        a += c("fea.support", {"circle": {"center": [x, y], "radius": 4.5}, "type": "fixed", "label": "M8 bolt"})
    x, y = holes[2]
    a += c("fea.load", {"type": "bearing", "circle": {"center": [x, y], "radius": 4.5}, "f": [0, -LOAD], "label": "1.5 kN load"})
    a += c("fea.solve", {"field": "vonMises"})
    if report:
        a += c("fea.report", {"path": "out/report"})
    return a + ["--save", "out/bracket.dxf", "--export", "out/bracket.png"]


def run(w, h, R, t, report=False):
    out = subprocess.run([B, "run", "draft", "args=" + json.dumps(args(w, h, R, t, report))], capture_output=True, text=True).stdout
    r = json.loads(out)
    if r["status"] != "ok":
        sys.exit(f"{w} {h} {R} {t}: {r.get('error')}")
    s = [l for l in r["values"]["lines"] if isinstance(l, dict) and "maxVonMises" in l][-1]
    pts = {p["label"]: p for p in s["convergence"]["points"]}
    free = pts.get("peak away from supports", pts["overall peak"])
    peak = free["values"][-1]
    area = 200 * 200 - (200 - w) * (200 - h)  # plate outline, mm², ignoring the fillet and holes
    return {"run": r["run"], "w": w, "h": h, "R": R, "t": t, "peak": round(peak, 1), "sf": round(YIELD / peak, 2),
            "mesh": free["status"], "tip": round(s["maxDisplacement"], 3), "mass_g": round(area * t * 7.85e-3, 1)}


rows = []
# First sweep (arm depth 40/60/80, leg 30 mm) passed nothing: the 30 mm wall leg carries the whole
# moment to the bolts, so the leg width is the variable that matters.
for w, h, R, t in itertools.product([30, 50, 70], [60], [10, 25], [6, 8, 10]):
    rows.append(run(w, h, R, t))
    print(json.dumps(rows[-1]))
ok = [r for r in rows if r["sf"] >= SF_MIN]
best = min(ok, key=lambda r: r["mass_g"]) if ok else None
print("lightest passing design:", json.dumps(best))

csv = "design,mass_g,safety_factor\n" + "".join(f"{i},{r['mass_g']},{r['sf']}\n" for i, r in enumerate(rows))
open("/tmp/bracket_sweep.csv", "w").write(csv)
imp = json.loads(subprocess.run([B, "import", "/tmp/bracket_sweep.csv", "--note=bracket sweep table"], capture_output=True, text=True).stdout)["run"]
p = json.loads(subprocess.run([B, "run", "plot", f"csv=@{imp}/bracket_sweep.csv", "x=mass_g", "y=safety_factor",
                               "title=Bracket designs: safety factor against mass (target 2)"], capture_output=True, text=True).stdout)
print("sweep plot:", p["run"], p["status"])
if best:
    final = run(best["w"], best["h"], best["R"], best["t"], report=True)
    print("report:", json.dumps(final))
json.dump({"rows": rows, "best": best, "plot": p["run"], "final": final if best else None}, open("/tmp/bracket_result.json", "w"), indent=1)
