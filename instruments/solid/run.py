# /// script
# requires-python = ">=3.11"
# dependencies = ["numpy==2.3.2"]
# ///
"""Bench instrument: one parametric solid model of a part or an assembly, from a model script.

The model script (input `model`, or a JSON file `model_file`) names parameters, parts made of
solid features (box, cylinder, extruded profile, hole, fillet, chamfer; each adds, cuts or
intersects), a density per part, and the assembly: instances of the parts, each placed by
rotations then a translation. `parameters` overrides the script's parameters by name.

The geometry is built by SolidCraft's headless CLI (pinned release in bin/, see install.sh), whose
B-rep kernel (solidcore, a port of SMLib) measures each body exactly: volume, area, centre of mass,
bounding box. Mass is volume x the part's density. Assembly mass and centre of mass are summed here
from the bodies (sum m c / sum m); the bounding box is the union of the bodies' boxes.

Files: model.step (every instance as a named body, AP242), scene.glb (one mesh per instance, named
as it, mm, metal finishes), parts.csv. The STEP is read back by the same CLI and its volumes
compared with the model's (readings step_bodies, step_max_rel_diff).
"""
import ast
import csv
import json
import math
import os
import re
import subprocess
import sys

import numpy as np

HERE = os.environ.get("BENCH_INSTRUMENT_DIR", os.path.dirname(os.path.abspath(__file__)))
sys.path.insert(0, os.path.join(HERE, "..", "_lib"))
from bench_scene import Scene  # noqa: E402

sys.path.insert(0, HERE)
import drawing_data as dd  # noqa: E402

CLI = os.path.join(HERE, "bin", "solidcraft-cli")
NAME_RE = re.compile(r"^[a-z][a-z0-9_]{0,39}$")


def fail(error, hint=None):
    json.dump({"error": error, "hint": hint}, open("result.json", "w"))
    raise SystemExit(0)


def clean(x):
    """No NaN or infinity in result.json: null instead."""
    if isinstance(x, float):
        return x if math.isfinite(x) else None
    if isinstance(x, dict):
        return {k: clean(v) for k, v in x.items()}
    if isinstance(x, (list, tuple)):
        return [clean(v) for v in x]
    if isinstance(x, np.generic):
        return clean(x.item())
    return x


# ---------------------------------------------------------------- expressions

FUNCS = {
    "sqrt": math.sqrt, "sin": lambda d: math.sin(math.radians(d)), "cos": lambda d: math.cos(math.radians(d)),
    "tan": lambda d: math.tan(math.radians(d)), "atan": lambda x: math.degrees(math.atan(x)),
    "abs": abs, "min": min, "max": max,
}
CONSTS = {"pi": math.pi}


class Expr:
    def __init__(self, params):
        self.params = params

    def __call__(self, v, where):
        if isinstance(v, bool):
            fail(f"{where}: {v!r} is not a number", "give a number or an expression over the parameters")
        if isinstance(v, (int, float)):
            return float(v)
        if not isinstance(v, str):
            fail(f"{where}: {v!r} is not a number", "give a number or an expression over the parameters, such as \"L / 2\"")
        try:
            tree = ast.parse(v, mode="eval")
            return float(self._ev(tree.body, where))
        except SystemExit:
            raise
        except Exception as e:  # noqa: BLE001
            fail(f"{where}: cannot evaluate {v!r} ({e})", "expressions use numbers, parameter names, + - * / ** ( ), pi, sqrt, sin/cos/tan (degrees), atan, abs, min, max")

    def _ev(self, n, where):
        if isinstance(n, ast.Constant) and isinstance(n.value, (int, float)) and not isinstance(n.value, bool):
            return n.value
        if isinstance(n, ast.Name):
            if n.id in self.params:
                return self.params[n.id]
            if n.id in CONSTS:
                return CONSTS[n.id]
            raise ValueError(f"unknown name {n.id!r}; parameters are {sorted(self.params)}")
        if isinstance(n, ast.BinOp):
            a, b = self._ev(n.left, where), self._ev(n.right, where)
            ops = {ast.Add: lambda: a + b, ast.Sub: lambda: a - b, ast.Mult: lambda: a * b, ast.Div: lambda: a / b, ast.Pow: lambda: a ** b}
            if type(n.op) in ops:
                return ops[type(n.op)]()
        if isinstance(n, ast.UnaryOp) and isinstance(n.op, (ast.USub, ast.UAdd)):
            x = self._ev(n.operand, where)
            return -x if isinstance(n.op, ast.USub) else x
        if isinstance(n, ast.Call) and isinstance(n.func, ast.Name) and n.func.id in FUNCS and not n.keywords:
            return FUNCS[n.func.id](*[self._ev(a, where) for a in n.args])
        raise ValueError(f"{ast.dump(n)[:60]} is not allowed")

    def vec(self, v, where, n=3):
        if not isinstance(v, list) or len(v) != n:
            fail(f"{where}: needs a list of {n} numbers, got {v!r}", f"for example {[0] * n}")
        return [self(x, f"{where}[{i}]") for i, x in enumerate(v)]


def resolve_parameters(declared, overrides):
    if not isinstance(declared, dict):
        fail("model.parameters must be an object {name: number or expression}")
    unknown = [k for k in overrides if k not in declared]
    if unknown:
        fail(f"parameters {unknown} are not in the model", f"the model's parameters are {sorted(declared)}")
    src = {**declared, **overrides}
    vals, left = {}, dict(src)
    for _ in range(len(src) + 1):  # parameters may use parameters declared later
        progress = False
        for k, v in list(left.items()):
            try:
                e = Expr(vals)
                if isinstance(v, (int, float)) and not isinstance(v, bool):
                    vals[k] = float(v)
                else:
                    vals[k] = float(e._ev(ast.parse(str(v), mode="eval").body, k))
                del left[k]
                progress = True
            except Exception:  # noqa: BLE001
                pass
        if not left or not progress:
            break
    if left:
        fail(f"parameters {sorted(left)} cannot be evaluated", "check for unknown names or a cycle among parameter expressions")
    return vals


# ---------------------------------------------------------------- the model to SolidCraft commands

MODES = {"add": "join", "cut": "cut", "intersect": "intersect"}
AXES = {"X": [1, 0, 0], "Y": [0, 1, 0], "Z": [0, 0, 1]}


def unit(v, where):
    a = np.asarray(v, float)
    n = np.linalg.norm(a)
    if n == 0:
        fail(f"{where}: zero vector", "give a direction such as [0, 0, 1]")
    return (a / n).tolist()


def rot(axis, deg):
    x, y, z = axis
    c, s = math.cos(math.radians(deg)), math.sin(math.radians(deg))
    C = 1 - c
    return np.array([[c + x * x * C, x * y * C - z * s, x * z * C + y * s],
                     [y * x * C + z * s, c + y * y * C, y * z * C - x * s],
                     [z * x * C - y * s, z * y * C + x * s, c + z * z * C]])


class Build:
    def __init__(self, ev):
        self.ev = ev
        self.cmds = []  # (command, params)
        self.where = []  # what each command is for, to name the feature when the CLI refuses one
        self.tools = 0

    def add(self, cmd, params, where):
        self.cmds.append({"command": cmd, "params": params})
        self.where.append(where)

    def tool(self):
        self.tools += 1
        return f"tool_{self.tools}"

    def feature(self, inst, f, i, first):
        ev = self.ev
        where = f"part {inst['part']!r} feature {i + 1}"
        if not isinstance(f, dict) or "op" not in f:
            fail(f"{where}: a feature is an object with \"op\"", "op: box, cylinder, extrude, hole, fillet or chamfer")
        op = f["op"]
        where = f"{where} ({op})"
        body = inst["name"]
        mode = f.get("mode", "add")
        if mode not in MODES:
            fail(f"{where}: mode {mode!r}", "mode is add, cut or intersect")
        if op in ("box", "cylinder", "extrude"):
            if first and mode != "add":
                fail(f"{where}: the first feature must add material", "start the part with a box, cylinder or extrude in mode add")
            name = body if first else self.tool()
            if op == "box":
                size = ev.vec(f.get("size"), f"{where} size")
                if min(size) <= 0:
                    fail(f"{where}: size {size} must be positive", "size: [length x, width y, height z] in mm")
                p = {"length": size[0], "width": size[1], "height": size[2], "operation": "new", "body_name": name}
                if "center" in f:
                    p["center"] = ev.vec(f["center"], f"{where} center")
                else:
                    p["corner"] = ev.vec(f.get("corner", [0, 0, 0]), f"{where} corner")
                self.add("solid.box", p, where)
            elif op == "cylinder":
                r = ev(f["radius"], f"{where} radius") if "radius" in f else ev(f.get("diameter"), f"{where} diameter") / 2
                h = ev(f.get("height"), f"{where} height")
                if r <= 0 or h <= 0:
                    fail(f"{where}: radius {r} and height {h} must be positive")
                ax = f.get("axis", "Z")
                ax = AXES[ax] if isinstance(ax, str) and ax in AXES else unit(ev.vec(ax, f"{where} axis"), where)
                self.add("solid.cylinder", {"radius": r, "height": h, "base": ev.vec(f.get("base", [0, 0, 0]), f"{where} base"), "axis": ax, "operation": "new", "body_name": name}, where)
            else:
                prof = f.get("profile")
                if not isinstance(prof, list) or len(prof) < 3:
                    fail(f"{where}: profile needs 3 or more [x, y] points", "a closed polygon in the sketch plane, without repeating the first point")
                pts = [ev.vec(p, f"{where} profile[{j}]", 2) for j, p in enumerate(prof)]
                origin = ev.vec(f.get("origin", [0, 0, 0]), f"{where} origin")
                xd = unit(ev.vec(f.get("x_dir", [1, 0, 0]), f"{where} x_dir"), where)
                yd = unit(ev.vec(f.get("y_dir", [0, 1, 0]), f"{where} y_dir"), where)
                if abs(np.dot(xd, yd)) > 1e-9:
                    fail(f"{where}: x_dir and y_dir must be perpendicular")
                d = ev(f.get("distance"), f"{where} distance")
                if d <= 0:
                    fail(f"{where}: distance {d} must be positive", "extrusion goes along x_dir x y_dir; use direction negative or symmetric to change that")
                sk = f"sk_{body}_{i + 1}"
                self.add("sketch.create", {"plane": {"origin": origin, "x_dir": xd, "y_dir": yd}, "name": sk}, where)
                self.add("sketch.line", {"points": pts + [pts[0]]}, where)
                self.add("sketch.finish", {}, where)
                self.add("solid.extrude", {"sketch": sk, "distance": d, "direction": f.get("direction", "positive"), "operation": "new", "body_name": name}, where)
            if not first:
                self.add("solid.combine", {"target": body, "tools": [name], "operation": MODES[mode]}, where)
        elif op == "hole":
            if first:
                fail(f"{where}: a part cannot start with a hole")
            d = ev(f.get("diameter"), f"{where} diameter")
            p = {"position": ev.vec(f.get("at"), f"{where} at"), "diameter": d, "targets": [body]}
            if "direction" in f:
                p["direction"] = unit(ev.vec(f["direction"], f"{where} direction"), where)
            if "depth" in f:
                p["depth"] = ev(f["depth"], f"{where} depth")
            self.add("solid.hole", p, where)
        elif op in ("fillet", "chamfer"):
            if first:
                fail(f"{where}: a part cannot start with a {op}")
            edges = f.get("edges")
            if not isinstance(edges, list) or not edges:
                fail(f"{where}: edges: a list of [x, y, z] points, each on an edge to round or cut")
            p = {"edges": [ev.vec(e, f"{where} edges[{j}]") for j, e in enumerate(edges)], "body": body}
            if op == "fillet":
                p["radius"] = ev(f.get("radius"), f"{where} radius")
            else:
                p["distance"] = ev(f.get("distance"), f"{where} distance")
            self.add(f"solid.{op}", p, where)
        else:
            fail(f"{where}: unknown op {op!r}", "op: box, cylinder, extrude, hole, fillet or chamfer")


def placement(ev, inst, where):
    R = np.eye(3)
    for j, r in enumerate(inst.get("rotate", [])):
        if not isinstance(r, dict) or "axis" not in r or "deg" not in r:
            fail(f"{where} rotate[{j}]: {{\"axis\": \"X\"|\"Y\"|\"Z\"|[x,y,z], \"deg\": angle}}")
        ax = r["axis"]
        ax = AXES[ax] if isinstance(ax, str) and ax in AXES else unit(ev.vec(ax, f"{where} rotate[{j}] axis"), where)
        R = rot(ax, ev(r["deg"], f"{where} rotate[{j}] deg")) @ R  # each turn about the world axes through the origin, in order
    t = np.array(ev.vec(inst.get("position", [0, 0, 0]), f"{where} position"))
    return R, t


# ---------------------------------------------------------------- run SolidCraft

def run_cli(cmds, where, tag):
    script = f"work/{tag}.json"
    json.dump({"commands": cmds}, open(script, "w"), indent=1)
    out = f"work/{tag}_results.json"
    p = subprocess.run([CLI, "run", script, "--results", "--json-out", out, "--quiet"], capture_output=True, text=True, timeout=600)
    sys.stdout.write(p.stdout[-4000:])
    sys.stderr.write(p.stderr[-4000:])
    if p.returncode != 0:
        msg = (p.stderr.strip().splitlines() or ["(no message)"])[-1]
        m = re.search(r"step (\d+)", msg)
        what = where[int(m.group(1)) - 1] if m and 0 < int(m.group(1)) <= len(where) else "the model"
        fail(f"SolidCraft refused {what}: {msg}", "check that feature's positions (a hole's point must lie on a face of its part, a fillet's point on an edge) and sizes")
    return json.load(open(out))


def read_obj(path):
    """Positions and normals of an OBJ (v, vn, f a//n), de-indexed into (v, vn) pairs."""
    V, N, key, P, Q, I = [], [], {}, [], [], []
    for line in open(path):
        if line.startswith("v "):
            V.append([float(x) for x in line.split()[1:4]])
        elif line.startswith("vn "):
            N.append([float(x) for x in line.split()[1:4]])
        elif line.startswith("f "):
            corners = []
            for c in line.split()[1:]:
                parts = c.split("/")
                vi = int(parts[0]) - 1
                ni = int(parts[2]) - 1 if len(parts) > 2 and parts[2] else -1
                k = (vi, ni)
                if k not in key:
                    key[k] = len(P)
                    P.append(V[vi])
                    Q.append(N[ni] if ni >= 0 else [0.0, 0.0, 1.0])
                corners.append(key[k])
            for j in range(1, len(corners) - 1):
                I += [corners[0], corners[j], corners[j + 1]]
    return np.array(P), np.array(Q), np.array(I, np.uint32)


PALETTE = {"steel": (196, 200, 206), "aluminium": (214, 218, 224), "tungsten": (120, 124, 132), "brass": (200, 168, 90), "copper": (190, 120, 80)}


def part_color(part):
    if "color" in part:
        return tuple(int(c) for c in part["color"])
    m = str(part.get("material", "")).lower()
    for k, c in PALETTE.items():
        if k in m:
            return c
    return (180, 184, 190)


def main():
    req = json.load(open("request.json"))["inputs"]
    model = req.get("model")
    if req.get("model_file"):
        try:
            model = json.load(open(req["model_file"]))
        except Exception as e:  # noqa: BLE001
            fail(f"model_file is not a JSON model ({e})", "pass a JSON file made by an earlier run or `bench import`")
    if not isinstance(model, dict):
        fail("no model", "pass model: {parameters, parts, assembly} (see the manifest's description), or model_file")
    if not os.path.exists(CLI):
        fail("the SolidCraft CLI is not installed", "run sh instruments/solid/install.sh")
    os.makedirs("out", exist_ok=True)
    os.makedirs("work", exist_ok=True)

    params = resolve_parameters(model.get("parameters", {}), req.get("parameters") or {})
    ev = Expr(params)
    parts = model.get("parts")
    if not isinstance(parts, dict) or not parts:
        fail("model.parts must be an object {name: {density_g_cm3, features: [...]}}")
    for pn, p in parts.items():
        if not NAME_RE.match(pn):
            fail(f"part name {pn!r}", "names are 1-40 characters of a-z, 0-9 and _, starting with a letter")
        if not isinstance(p, dict) or not isinstance(p.get("features"), list) or not p["features"]:
            fail(f"part {pn!r} needs features: a list starting with a box, cylinder or extrude")
        rho = ev(p.get("density_g_cm3"), f"part {pn!r} density_g_cm3")
        if not rho > 0:
            fail(f"part {pn!r}: density_g_cm3 {rho} must be positive", "g/cm3: steel 7.85, aluminium 2.70")
        p["_rho"] = rho
    assembly = model.get("assembly") or [{"name": pn, "part": pn} for pn in parts]
    names = []
    for k, inst in enumerate(assembly):
        if not isinstance(inst, dict) or inst.get("part") not in parts:
            fail(f"assembly[{k}]: part {inst.get('part') if isinstance(inst, dict) else inst!r} is not in model.parts", f"parts are {sorted(parts)}")
        inst.setdefault("name", inst["part"])
        n = inst["name"]
        if not NAME_RE.match(n) or n.startswith("tool_"):
            fail(f"assembly[{k}] name {n!r}", "names are 1-40 characters of a-z, 0-9 and _, starting with a letter, not tool_")
        if n in names:
            fail(f"two instances are named {n!r}", "give each placement its own name")
        clash = [m for m in names if m.startswith(n) or n.startswith(m)]
        if clash:
            fail(f"instance names {n!r} and {clash[0]!r}: one starts with the other", "the window picks meshes by name prefix; choose names that do not")
        names.append(n)

    b = Build(ev)
    for inst in assembly:
        part = parts[inst["part"]]
        where = f"instance {inst['name']!r}"
        for i, f in enumerate(part["features"]):
            b.feature(inst, f, i, i == 0)
        R, t = placement(ev, inst, where)
        if not (np.allclose(R, np.eye(3), atol=0) and np.allclose(t, 0, atol=0)):
            b.add("solid.move", {"bodies": [inst["name"]], "matrix": np.hstack([R, t[:, None]]).tolist()}, f"{where} placement")
        mat = f"mat_{inst['part']}"
        if not any(c["command"] == "material.create" and c["params"]["name"] == mat for c in b.cmds):
            b.add("material.create", {"name": mat, "density_g_cm3": part["_rho"]}, f"part {inst['part']!r} material")
        b.add("material.assign", {"bodies": [inst["name"]], "material": mat}, f"{where} material")
    b.add("inspect.measure", {}, "measuring")
    step = os.path.abspath("out/model.step")
    b.add("file.export_step", {"path": step}, "STEP export")
    for n in names:
        b.add("file.export", {"path": os.path.abspath(f"work/{n}.obj"), "bodies": [n], "quality": req.get("quality", "standard")}, f"mesh of {n!r}")
    want_drawing = bool(req.get("drawing_data"))
    if want_drawing:
        for vn, (yaw, pitch) in dd.PRINCIPAL.items():
            b.cmds.append(dd.view_command(os.path.abspath(f"work/asm_{vn}.dxf"), yaw, pitch))
            b.where.append(f"assembly {vn} view")
    results = run_cli(b.cmds, b.where, "model")

    warnings = []
    for c, w, r in zip(b.cmds, b.where, results):
        if isinstance(r, dict) and r.get("warning"):
            warnings.append(f"{w}: {r['warning']}")
    meas = results[[c["command"] for c in b.cmds].index("inspect.measure")]
    bodies = {x["name"]: x for x in meas["bodies"]}
    extra = sorted(set(bodies) - set(names))
    if extra:
        fail(f"the model has bodies no instance owns: {extra}", "a cut split a part in two, or a tool body was left over: check the cuts of the part named in the body's name")
    out_parts, rows = {}, []
    for inst in assembly:
        n = inst["name"]
        x = bodies.get(n)
        if x is None:
            fail(f"instance {n!r} has no body after building", "a cut or intersect removed all of it")
        if not x.get("closed") or x.get("volume_mm3") is None:
            fail(f"instance {n!r} is not a closed solid", "a feature left it open; simplify its fillets or cuts")
        part = parts[inst["part"]]
        V = float(x["volume_mm3"])
        mass_g = V * part["_rho"] / 1000.0
        com = [float(c) for c in x["center_of_mass"]]
        lo, hi = [float(c) for c in x["bbox"]["min"]], [float(c) for c in x["bbox"]["max"]]
        out_parts[n] = {
            "name": n, "part": inst["part"], "material": part.get("material", ""), "density_g_cm3": part["_rho"],
            "volume_mm3": V, "mass_g": mass_g, "mass_kg": mass_g / 1000.0, "kernel_mass_g": x.get("mass_g"),
            "com_mm": com, "com_x_mm": com[0], "com_y_mm": com[1], "com_z_mm": com[2],
            "bbox_min_mm": lo, "bbox_max_mm": hi, "size_mm": [h - l for l, h in zip(lo, hi)],
            "area_mm2": float(x["area_mm2"]), "faces": x.get("faces"),
        }
    M = sum(p["mass_g"] for p in out_parts.values())
    com = (np.sum([np.array(p["com_mm"]) * p["mass_g"] for p in out_parts.values()], axis=0) / M).tolist()
    lo = np.min([p["bbox_min_mm"] for p in out_parts.values()], axis=0).tolist()
    hi = np.max([p["bbox_max_mm"] for p in out_parts.values()], axis=0).tolist()
    by_part = {}
    for p in out_parts.values():
        q = by_part.setdefault(p["part"], {"name": p["part"], "count": 0, "volume_mm3": 0.0, "mass_g": 0.0, "mass_kg": 0.0, "area_mm2": 0.0})
        q["count"] += 1
        q["volume_mm3"] += p["volume_mm3"]
        q["mass_g"] += p["mass_g"]
        q["mass_kg"] += p["mass_kg"]
        q["area_mm2"] += p["area_mm2"]

    # The STEP, read back by the same CLI: every body, same volume.
    pr = subprocess.run([CLI, "eval", "--in", step, "--json-out", "work/step_eval.json"], capture_output=True, text=True, timeout=300)
    step_bodies, step_diff = None, None
    if pr.returncode == 0:
        sb = {x["name"]: x for x in json.load(open("work/step_eval.json"))["bodies"]}
        step_bodies = len(sb)
        diffs = [abs(sb[n]["volume_mm3"] - out_parts[n]["volume_mm3"]) / out_parts[n]["volume_mm3"] for n in names if n in sb and sb[n].get("volume_mm3") is not None]
        step_diff = max(diffs) if len(diffs) == len(names) else None
    step_ok = step_bodies == len(names) and step_diff is not None and step_diff < 1e-6
    if not step_ok:
        warnings.append(f"model.step read back with {step_bodies} bodies (expected {len(names)}), largest volume difference {step_diff}")

    # The scene: one mesh per instance, named as it, millimetres, Y up (model Z up).
    scene = Scene(str(model.get("name", "solid model")), "mm")
    tris = meshes = 0
    for inst in assembly:
        n = inst["name"]
        P, Nn, I = read_obj(f"work/{n}.obj")
        P = np.stack([P[:, 0], P[:, 2], -P[:, 1]], 1)
        Nn = np.stack([Nn[:, 0], Nn[:, 2], -Nn[:, 1]], 1)
        part = parts[inst["part"]]
        fin = part.get("finish", [0.85, 0.35])
        scene.mesh(n, P, Nn, np.tile(part_color(part), (len(P), 1)), I, (float(fin[0]), float(fin[1])))
        tris += len(I) // 3
        meshes += 1 if len(I) else 0
    open("out/scene.glb", "wb").write(scene.to_glb())

    with open("out/parts.csv", "w", newline="") as fh:
        w = csv.writer(fh)
        w.writerow(["instance", "part", "material", "density_g_cm3", "volume_mm3", "mass_g", "com_x_mm", "com_y_mm", "com_z_mm", "size_x_mm", "size_y_mm", "size_z_mm", "area_mm2"])
        for p in out_parts.values():
            w.writerow([p["name"], p["part"], p["material"], p["density_g_cm3"], f"{p['volume_mm3']:.9g}", f"{p['mass_g']:.9g}", *[f"{c:.9g}" for c in p["com_mm"]], *[f"{c:.9g}" for c in p["size_mm"]], f"{p['area_mm2']:.9g}"])
        w.writerow(["assembly", "", "", "", f"{sum(p['volume_mm3'] for p in out_parts.values()):.9g}", f"{M:.9g}", *[f"{c:.9g}" for c in com], *[f"{h - l:.9g}" for l, h in zip(lo, hi)], ""])

    values = {
        "parts": out_parts,
        "by_part": by_part,
        "assembly": {"count": len(names), "mass_g": M, "mass_kg": M / 1000.0, "volume_mm3": sum(p["volume_mm3"] for p in out_parts.values()),
                     "area_mm2": sum(p["area_mm2"] for p in out_parts.values()), "com_mm": com, "bbox_min_mm": lo, "bbox_max_mm": hi,
                     "size_mm": [h - l for l, h in zip(lo, hi)]},
        "total_mass_g": M, "total_mass_kg": M / 1000.0, "com_mm": com, "size_mm": [h - l for l, h in zip(lo, hi)],
        "n_instances": len(names), "parameters": params, "step_bodies": step_bodies, "step_max_rel_diff": step_diff, "step_ok": step_ok,
        "scene_meshes": meshes, "scene_triangles": tris, "kernel": "SolidCraft 0.45.0 (solidcore B-rep)", "warnings": warnings,
        "all_ok": step_ok and not warnings,
    }
    if want_drawing:
        summary = drawing_file(model, params, parts, assembly, out_parts, ev, warnings)
        values["drawing"] = summary
        values["drawing_ok"] = summary["ok"]
        values["all_ok"] = values["all_ok"] and summary["ok"] and not warnings
    json.dump({"values": clean(values)}, open("result.json", "w"), indent=1)


def drawing_file(model, params, parts, assembly, out_parts, ev, warnings):
    """out/drawing.json: each part built again in its own frame (where its features put it, before any
    placement), measured on the B-rep (faces, edges, mass) and projected (front, top, right, iso, and
    one auxiliary view per slanted hole axis); the assembly's views; the parts list. The part rebuilt
    here must have the volume of its placed instances (rel 1e-9), or the drawing would show another
    body than the one weighed."""
    # 1. facts and principal views, every part in one CLI run, the other parts hidden per view
    pnames = list(parts)
    b = Build(ev)
    for pn in pnames:
        inst = {"name": pn, "part": pn}
        for i, f in enumerate(parts[pn]["features"]):
            b.feature(inst, f, i, i == 0)
        b.add("material.create", {"name": f"mat_{pn}", "density_g_cm3": parts[pn]["_rho"]}, f"part {pn!r} material")
        b.add("material.assign", {"bodies": [pn], "material": f"mat_{pn}"}, f"part {pn!r} material")
    b.add("inspect.measure", {}, "measuring the parts")
    idx = {}
    for pn in pnames:
        others = [q for q in pnames if q != pn]
        if others:
            b.add("browser.visibility", {"visible": False, "items": others}, "views")
        b.add("browser.visibility", {"visible": True, "items": [pn]}, "views")
        idx[(pn, "faces")] = len(b.cmds)
        b.add("model.faces", {"body": pn}, f"faces of {pn!r}")
        idx[(pn, "edges")] = len(b.cmds)
        b.add("model.edges", {"body": pn}, f"edges of {pn!r}")
        for vn, (yaw, pitch) in dd.PRINCIPAL.items():
            b.cmds.append(dd.view_command(os.path.abspath(f"work/p_{pn}_{vn}.dxf"), yaw, pitch))
            b.where.append(f"{vn} view of part {pn!r}")
    res = run_cli(b.cmds, b.where, "drawing_parts")
    meas = {x["name"]: x for x in res[[c["command"] for c in b.cmds].index("inspect.measure")]["bodies"]}

    # 2. auxiliary views where a hole's axis is slanted
    aux = {}
    for pn in pnames:
        faces = res[idx[(pn, "faces")]]["faces"]
        aux[pn] = dd.aux_views(faces)
    if any(aux.values()):
        b2 = Build(ev)
        for pn in pnames:
            inst = {"name": pn, "part": pn}
            for i, f in enumerate(parts[pn]["features"]):
                b2.feature(inst, f, i, i == 0)
        for pn in pnames:
            if not aux[pn]:
                continue
            others = [q for q in pnames if q != pn]
            if others:
                b2.add("browser.visibility", {"visible": False, "items": others}, "views")
            b2.add("browser.visibility", {"visible": True, "items": [pn]}, "views")
            for vn, yaw, pitch, _ in aux[pn]:
                b2.cmds.append(dd.view_command(os.path.abspath(f"work/p_{pn}_{vn}.dxf"), yaw, pitch))
                b2.where.append(f"{vn} view of part {pn!r}")
        run_cli(b2.cmds, b2.where, "drawing_aux")

    out = {"model": str(model.get("name", "solid model")), "parameters": params, "units": "mm", "projection": "third angle",
           "kernel": "SolidCraft 0.45.0 (solidcore B-rep); views by file.export_view_dxf (hidden lines removed on the tessellation)",
           "parts": {}, "assembly": {}}
    worst_vol, summary_parts, ok = 0.0, {}, True
    for pn in pnames:
        x = meas.get(pn)
        if x is None or not x.get("closed"):
            warnings.append(f"drawing: part {pn!r} did not build as one closed body in its own frame")
            ok = False
            continue
        inst_vols = [p["volume_mm3"] for p in out_parts.values() if p["part"] == pn]
        V = float(x["volume_mm3"])
        rel = max((abs(V - v) / v for v in inst_vols), default=0.0)
        worst_vol = max(worst_vol, rel)
        if rel > 1e-9:
            warnings.append(f"drawing: part {pn!r} rebuilt in its own frame has volume {V}, its instances {inst_vols}")
            ok = False
        rho = parts[pn]["_rho"]
        views = {}
        for vn, (yaw, pitch) in dd.PRINCIPAL.items():
            views[vn] = dd.view_from_dxf(dd.view_spec(vn, yaw, pitch, "principal"), f"work/p_{pn}_{vn}.dxf")
        for vn, yaw, pitch, about in aux[pn]:
            views[vn] = dd.view_from_dxf(dd.view_spec(vn, yaw, pitch, "auxiliary", about), f"work/p_{pn}_{vn}.dxf")
        out["parts"][pn] = {
            "name": pn, "material": parts[pn].get("material", ""), "density_g_cm3": rho,
            "count": sum(1 for i in assembly if i["part"] == pn), "volume_mm3": V, "mass_g": V * rho / 1000.0,
            "area_mm2": float(x["area_mm2"]), "com_mm": [float(c) for c in x["center_of_mass"]],
            "bbox_min_mm": [float(c) for c in x["bbox"]["min"]], "bbox_max_mm": [float(c) for c in x["bbox"]["max"]],
            "faces": res[idx[(pn, "faces")]]["faces"], "edges": res[idx[(pn, "edges")]]["edges"], "views": views,
        }
        summary_parts[pn] = {"mass_g": V * rho / 1000.0, "volume_rel_diff": rel,
                             "views": {vn: {"n_visible": v["n_visible"], "n_hidden": v["n_hidden"]} for vn, v in views.items()}}
    av = {}
    for vn, (yaw, pitch) in dd.PRINCIPAL.items():
        av[vn] = dd.view_from_dxf(dd.view_spec(vn, yaw, pitch, "principal"), f"work/asm_{vn}.dxf")
    out["assembly"] = {
        "views": av,
        "instances": [{"name": p["name"], "part": p["part"], "mass_g": p["mass_g"], "com_mm": p["com_mm"],
                       "bbox_min_mm": p["bbox_min_mm"], "bbox_max_mm": p["bbox_max_mm"]} for p in out_parts.values()],
        "bbox_min_mm": np.min([p["bbox_min_mm"] for p in out_parts.values()], axis=0).tolist(),
        "bbox_max_mm": np.max([p["bbox_max_mm"] for p in out_parts.values()], axis=0).tolist(),
        "mass_g": sum(p["mass_g"] for p in out_parts.values()),
    }
    json.dump(clean(out), open("out/drawing.json", "w"))
    return {"ok": ok, "parts": summary_parts, "volume_max_rel_diff": worst_vol,
            "assembly_views": {vn: {"n_visible": v["n_visible"], "n_hidden": v["n_hidden"]} for vn, v in av.items()}}


if __name__ == "__main__":
    main()
