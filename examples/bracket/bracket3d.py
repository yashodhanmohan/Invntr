"""The bracket study's chosen design, solved with fea2d so the result is a 3D scene.

    python3 examples/bracket/bracket3d.py [leg width] [fillet] [thickness]
"""
import json
import math
import os
import subprocess
import sys

BENCH = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
B = os.path.join(os.path.dirname(BENCH), "target", "release", "bench")
w, R, t = (float(a) for a in (sys.argv[1:4] if len(sys.argv) >= 4 else (70, 25, 6)))
h = 60.0


def circle(cx, cy, r, n=48):
    return [[round(cx + r * math.cos(2 * math.pi * k / n), 4), round(cy + r * math.sin(2 * math.pi * k / n), 4)] for k in range(n)]


y0 = 200 - h
arc = [[round(w + R + R * math.cos(math.radians(a)), 4), round(y0 - R + R * math.sin(math.radians(a)), 4)] for a in range(180, 89, -6)]
outline = [[0, 0], [w, 0]] + arc + [[200, y0], [200, 200], [0, 200]]
bolts = [(w / 2, 20), (w / 2, 60)]
load_at = (185, 200 - h / 2)
study = {
    "name": f"Wall bracket w{w:g} R{R:g} t{t:g}",
    "loops": [outline] + [circle(x, y, 4.5) for x, y in bolts + [load_at]],
    "analysis": "planeStress", "thickness": t, "meshSize": 3,
    "material": {"name": "S235", "e": 210000, "nu": 0.3, "yieldStrength": 235},
    "supports": [{"at": {"kind": "circle", "center": [x, y], "radius": 4.5}, "x": True, "y": True, "label": "M8 bolt"} for x, y in bolts],
    "loads": [{"kind": "bearing", "center": list(load_at), "radius": 4.5, "f": [0, -1500], "label": "1.5 kN"}],
}
out = subprocess.run([B, "run", "fea2d", "study=" + json.dumps(study), f"probes=[[{w + 2},{y0 - 8}]]"], capture_output=True, text=True, cwd=BENCH).stdout
r = json.loads(out)
print(r["run"], r["status"], r.get("error", ""), r.get("values", {}).get("scene"))
