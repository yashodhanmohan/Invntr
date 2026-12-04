# /// script
# requires-python = ">=3.11"
# dependencies = ["numpy==2.3.2"]
# ///
"""Bench instrument: a dimensioned workshop drawing made from a `solid` model.

Input: the `drawing.json` a `solid` run wrote with `drawing_data: true` (`@rNNNN/drawing.json`), or a
model script, which this instrument hands to the `solid` instrument's own code (`../solid/run.py`,
in a subfolder of this run) to get the same file. Each part is drawn in its own frame, the assembly
as placed.

What comes from where:
- the views' lines are SolidCraft's projections (`file.export_view_dxf`, hidden lines dashed),
  drawn at the sheet's scale;
- every dimension's end points are read from the exact B-rep facts in drawing.json: the bounding
  box for overall sizes, a cylindrical face's axis and radius for a hole, a slanted planar face's
  normal and edges for an angle; none is typed;
- the drawing engine is the Bench's `draft` (bench-draft-cli): it draws the dimensions, measures
  them itself, prints them (DIMLFAC = 1 / scale, so the text reads true size) and writes the DXF,
  the PDF and a PNG. Each dimension's printed value is read back from the DXF the engine wrote
  (its own measurement x DIMLFAC) and returned as a reading beside the model's value.

Readings: `dims.<sheet>.<view>.<what>` (printed values), `dimensions` (every dimension: model value,
drawn length, printed value, difference), `max_dim_error`, `anchor_offset_max_mm` (how far a
dimension's end point lies from the drawn geometry, in model mm), `sheets.<sheet>` (paper, scale,
mass), `views.<sheet>.<view>.{n_visible, n_hidden}` (edge counts of the projection).
"""
import hashlib
import json
import math
import os
import re
import subprocess
import sys

import numpy as np

HERE = os.environ.get("BENCH_INSTRUMENT_DIR", os.path.dirname(os.path.abspath(__file__)))
SOLID_DIR = os.path.normpath(os.path.join(HERE, "..", "solid"))
DRAFT = sys.argv[1] if len(sys.argv) > 1 else ""
VERSION = "0.1.0"

PAPERS = {"A4": (297.0, 210.0), "A3": (420.0, 297.0)}
# ISO 5455 scales, largest first: paper mm per model mm
SCALES = [(50, 1), (20, 1), (10, 1), (5, 1), (2, 1), (1, 1), (1, 2), (1, 5), (1, 10), (1, 20), (1, 50), (1, 100), (1, 200)]
MARGIN = 10.0          # sheet edge to frame
TB_W, TB_ROW = 180.0, 8.0
TXT = 2.5              # dimension and note text height, mm on paper (ISO 3098 / ISO 129: 2.5 min)
GAP_DIM = 9.0          # first dimension line from the view's outline
STEP_DIM = 8.0         # between stacked dimension lines
ANCHOR_TOL_MM = 2e-3  # curved edges are drawn as chords within 0.001 mm (the projection's tolerance)
THIN_MM = 1.0          # a view thinner than this on paper is not drawn (a note gives the size)
VIEW_LABEL = {"front": "FRONT", "top": "TOP", "right": "RIGHT SIDE", "iso": "ISOMETRIC"}


def fail(error, hint=None):
    json.dump({"error": error, "hint": hint}, open("result.json", "w"))
    raise SystemExit(0)


def clean(x):
    if isinstance(x, float):
        return x if math.isfinite(x) else None
    if isinstance(x, dict):
        return {k: clean(v) for k, v in x.items()}
    if isinstance(x, (list, tuple)):
        return [clean(v) for v in x]
    if isinstance(x, np.generic):
        return clean(x.item())
    return x


def scale_text(sc):
    a, b = sc
    return f"{a}:{b}"


def fmt(v, maxdec=4):
    """The decimals that print v exactly (up to maxdec), as DIMDEC with trailing zeros suppressed."""
    for k in range(maxdec + 1):
        if abs(round(v, k) - v) <= 1e-9 * max(1.0, abs(v)):
            return k
    return maxdec


def fmt_text(v, k):
    s = f"{v:.{k}f}"
    return s


def mass_text(g):
    if g >= 1000:
        return f"{g / 1000:.4g} kg"
    return f"{g:.4g} g"


# ---------------------------------------------------------------- the source: drawing.json

def run_solid(model, params):
    """The `solid` instrument's own code, run here in a subfolder, with drawing_data on."""
    if not os.path.exists(os.path.join(SOLID_DIR, "run.py")):
        fail("the solid instrument is not next to this one", f"expected {SOLID_DIR}/run.py")
    wd = os.path.abspath("solid_run")
    os.makedirs(wd, exist_ok=True)
    json.dump({"verb": "run", "inputs": {"model": model, "parameters": params or {}, "drawing_data": True}}, open(os.path.join(wd, "request.json"), "w"))
    env = dict(os.environ, BENCH_INSTRUMENT_DIR=SOLID_DIR)
    p = subprocess.run([sys.executable, os.path.join(SOLID_DIR, "run.py")], cwd=wd, env=env, capture_output=True, text=True, timeout=900)
    sys.stdout.write(p.stdout[-3000:])
    sys.stderr.write(p.stderr[-3000:])
    try:
        res = json.load(open(os.path.join(wd, "result.json")))
    except Exception:  # noqa: BLE001
        fail("the solid model did not build (no result)", "run the model through the solid instrument to see its error")
    if res.get("error"):
        fail(f"solid: {res['error']}", res.get("hint"))
    return json.load(open(os.path.join(wd, "out", "drawing.json"))), res["values"]


def lab_record(run_id):
    """The journal record of a run, when this run sits in a lab's scratch folder (lab/scratch/<id>)."""
    j = os.path.normpath(os.path.join(os.getcwd(), "..", "..", "journal.jsonl"))
    try:
        fh = open(j)
    except OSError:
        return None
    with fh:
        for line in fh:
            if f'"{run_id}"' in line:
                try:
                    r = json.loads(line)
                except Exception:  # noqa: BLE001
                    continue
                if r.get("id") == run_id:
                    return r
    return None


# ---------------------------------------------------------------- geometry helpers

def proj(view, p):
    p = np.asarray(p, float)
    return np.array([float(np.asarray(view["right"]) @ p), float(np.asarray(view["up"]) @ p)])


def ent_points(ents):
    pts = []
    for e in ents:
        if "p" in e:
            pts += e["p"]
        else:
            c, r = e["c"], e["r"]
            pts += [[c[0] - r, c[1]], [c[0] + r, c[1]], [c[0], c[1] - r], [c[0], c[1] + r]]
    return np.array(pts, float).reshape(-1, 2)


def dist_to_picture(q, ents, centre=False):
    """Distance (model mm) from a point to the nearest drawn edge; centre=True: to the nearest circle
    or arc centre."""
    q = np.asarray(q, float)
    best = 1e9
    for e in ents:
        if e["t"] in ("circle", "arc"):
            d = abs(np.linalg.norm(q - np.asarray(e["c"])) - (0 if centre else e["r"]))
            best = min(best, d)
        elif not centre:
            P = np.asarray(e["p"], float)
            for i in range(len(P) - 1):
                a, b = P[i], P[i + 1]
                ab = b - a
                L2 = float(ab @ ab)
                t = 0.0 if L2 == 0 else max(0.0, min(1.0, float((q - a) @ ab) / L2))
                best = min(best, float(np.linalg.norm(q - (a + t * ab))))
    return best


def is_axis(v, tol=1e-9):
    v = np.abs(np.asarray(v, float))
    return v.max() > 1 - tol


def axis_name(v):
    v = np.asarray(v, float)
    i = int(np.argmax(np.abs(v)))
    return "xyz"[i] if abs(v[i]) > 1 - 1e-9 else None


def holes_of(part):
    """Cylindrical faces grouped by axis line and radius: one entry per hole (or boss)."""
    out = []
    for f in part["faces"]:
        c = f.get("cylinder")
        if not c:
            continue
        a = np.asarray(c["axis"], float)
        a /= np.linalg.norm(a)
        o = np.asarray(c["origin"], float)
        r = float(c["radius"])
        for h in out:
            if abs(h["r"] - r) < 1e-9 and abs(abs(float(a @ h["axis"])) - 1) < 1e-12:
                w = o - h["origin"]
                if np.linalg.norm(w - (w @ h["axis"]) * h["axis"]) < 1e-6:
                    h["faces"].append(f["name"])
                    break
        else:
            out.append({"axis": a, "origin": o, "r": r, "faces": [f["name"]]})
    return out


def tilted_faces(part):
    out = []
    for f in part["faces"]:
        n = f.get("plane_normal")
        if n is None:
            continue
        n = np.asarray(n, float)
        if is_axis(n, 1e-9):
            continue
        out.append((f, n / np.linalg.norm(n)))
    return out


def face_edges(part, fname):
    return [e for e in part["edges"] if fname in e["name"].split("|") or e["name"] == fname or e["name"].startswith(fname + "|") or ("|" + fname) in e["name"]]


def thin_gaps(part, s):
    """Pairs of parallel planar faces facing each other closer than THIN_MM on paper."""
    out = []
    planes = [(f, np.asarray(f["plane_normal"], float)) for f in part["faces"] if f.get("plane_normal") is not None]
    bmin, bmax = np.asarray(part["bbox_min_mm"]), np.asarray(part["bbox_max_mm"])
    for i in range(len(planes)):
        for j in range(i + 1, len(planes)):
            (f1, n1), (f2, n2) = planes[i], planes[j]
            if n1 @ n2 > -1 + 1e-9:
                continue
            d = abs(float(n1 @ (np.asarray(f1["centroid"]) - np.asarray(f2["centroid"]))))
            if 0 < d * s < THIN_MM:
                ax = axis_name(n1)
                whole = ax is not None and abs((bmax - bmin)["xyz".index(ax)] - d) < 1e-9
                key = round(d, 9)
                if not any(abs(g["gap"] - d) < 1e-9 and g["thickness"] == whole for g in out):
                    out.append({"gap": d, "faces": [f1["name"], f2["name"]], "thickness": whole, "axis": ax,
                                "angle_deg": None if ax else math.degrees(math.atan2(abs(n1[0]), abs(n1[1]))), "key": key})
    return out


# ---------------------------------------------------------------- one sheet

class Sheet:
    """Commands for the drafting engine, plus the bookkeeping of what each dimension stands for."""

    def __init__(self, name):
        self.name = name
        self.cmds = []
        self.dims = []        # [{key, view, kind, what, model, dec, cmd_index, anchors}]
        self.imports = []

    def cmd(self, cid, params):
        self.cmds.append((cid, params))
        return len(self.cmds) - 1


def write_view_dxf(path, view):
    """The view's lines as a minimal DXF in model mm (VISIBLE and HIDDEN layers), for `import`."""
    L = ["0", "SECTION", "2", "ENTITIES"]

    def line(layer, a, b):
        L.extend(["0", "LINE", "8", layer, "10", repr(a[0]), "20", repr(a[1]), "30", "0", "11", repr(b[0]), "21", repr(b[1]), "31", "0"])
    for layer, ents in (("VISIBLE", view["visible"]), ("HIDDEN", view["hidden"])):
        for e in ents:
            if e["t"] == "line":
                line(layer, *e["p"])
            elif e["t"] == "poly":
                P = e["p"] + ([e["p"][0]] if e.get("closed") else [])
                for i in range(len(P) - 1):
                    line(layer, P[i], P[i + 1])
            elif e["t"] == "circle":
                L.extend(["0", "CIRCLE", "8", layer, "10", repr(e["c"][0]), "20", repr(e["c"][1]), "30", "0", "40", repr(e["r"])])
            elif e["t"] == "arc":
                L.extend(["0", "ARC", "8", layer, "10", repr(e["c"][0]), "20", repr(e["c"][1]), "30", "0", "40", repr(e["r"]), "50", repr(e["a0"]), "51", repr(e["a1"])])
    L.extend(["0", "ENDSEC", "0", "EOF"])
    open(path, "w").write("\n".join(L) + "\n")


def view_extent(view):
    P = ent_points(view["visible"] + view["hidden"])
    if not len(P):
        return np.zeros(2), np.zeros(2)
    return P.min(0), P.max(0)


def plan_part(part, s):
    """Which views to draw and what goes on each, at scale s (paper mm per model mm)."""
    bmin, bmax = np.asarray(part["bbox_min_mm"]), np.asarray(part["bbox_max_mm"])
    holes = holes_of(part)
    tilts = tilted_faces(part)
    plan, skipped = {}, []
    for vn, view in part["views"].items():
        if view["kind"] == "principal" and vn != "iso":
            r, u = np.asarray(view["right"]), np.asarray(view["up"])
            corners = np.array([[x, y, z] for x in (bmin[0], bmax[0]) for y in (bmin[1], bmax[1]) for z in (bmin[2], bmax[2])])
            H, V = corners @ r, corners @ u
            lo, hi = np.array([H.min(), V.min()]), np.array([H.max(), V.max()])
            if min(hi - lo) * s < THIN_MM:
                skipped.append(vn)
                continue
            exact = True
        else:
            lo, hi = view_extent(view)
            exact = False
        d = np.asarray(view["dir"], float)
        vh = []
        for h in holes:
            if abs(abs(float(h["axis"] @ d)) - 1) < 1e-9:
                c = proj(view, h["origin"])
                inside = all(lo[k] + h["r"] + 1e-6 < c[k] < hi[k] - h["r"] - 1e-6 for k in (0, 1))
                vh.append(dict(h, kind="hole" if inside else "round"))
        va = []
        if vn != "iso":
            for f, n in tilts:
                if abs(float(n @ d)) < 1e-9:
                    va.append((f, n))
        plan[vn] = {"view": view, "lo": lo, "hi": hi, "exact": exact, "holes": vh, "tilts": va, "steps": {"h": [], "v": []}}
    # internal planar faces (pocket walls, floors, steps) seen edge on: their positions from the
    # outline, each dimensioned once, in the first of top, front, right that shows it
    seen = set()
    for vn in ("top", "front", "right"):
        if vn not in plan:
            continue
        p = plan[vn]
        r, u = np.asarray(p["view"]["right"]), np.asarray(p["view"]["up"])
        for k, ax in ((0, r), (1, u)):
            name = axis_name(ax)
            for f in part["faces"]:
                n = f.get("plane_normal")
                if n is None or abs(abs(float(np.asarray(n) @ ax)) - 1) > 1e-9:
                    continue
                val = float(np.asarray(f["centroid"]) @ ax)
                if abs(val - p["lo"][k]) < 1e-6 or abs(val - p["hi"][k]) < 1e-6 or (name, round(val, 6)) in seen:
                    continue
                pts = [proj(p["view"], e[w]) for e in face_edges(part, f["name"]) for w in ("start", "end")]
                pts = [q for q in pts if abs(q[k] - val) < 1e-6]
                if not pts:
                    continue
                seen.add((name, round(val, 6)))
                anchor = max(pts, key=lambda q: q[1 - k])  # the end nearest the dimension lines (above / right)
                p["steps"]["hv"[k]].append((val, anchor, f["name"]))
    return plan, skipped


def view_margins(p):
    """left, right, bottom, top margins (paper mm) a view needs for its dimensions and label."""
    if p["view"]["name"] == "iso":
        return 4.0, 4.0, 4.0, 8.0
    holes = [h for h in p["holes"] if h["kind"] == "hole"]
    nh = len({round(float(proj(p["view"], h["origin"])[0]), 6) for h in holes} | {round(v, 6) for v, _, _ in p.get("steps", {}).get("h", [])})
    nv = len({round(float(proj(p["view"], h["origin"])[1]), 6) for h in holes} | {round(v, 6) for v, _, _ in p.get("steps", {}).get("v", [])})
    left = GAP_DIM + 5
    bottom = GAP_DIM + 5
    top = 8.0 + (GAP_DIM + STEP_DIM * (nh - 1) + 5 if nh else 0)
    right = 4.0 + (GAP_DIM + STEP_DIM * (nv - 1) + 5 if nv else 0)
    if p["holes"]:
        right = max(right, 22.0)  # room for a diameter or radius callout
    if p["tilts"]:
        right = max(right, 26.0)
        top = max(top, 16.0)
    if p.get("balloons"):
        top += 14.0
    return left, right, bottom, top


def layout(plan, s, paper, band_h):
    """Third-angle arrangement: front bottom left, top above it, right side to its right, auxiliary
    views further right; the isometric wherever it fits (at the sheet's scale, or half or a quarter
    of it). Returns ({view: paper origin of its outline's lower left}, {view: its scale}), or None."""
    W, H = PAPERS[paper]
    x_min, x_max = MARGIN + 4, W - MARGIN - 4
    y_min, y_max = MARGIN + band_h + 6, H - MARGIN - 4

    def size(vn, f=1.0):
        if vn not in plan:
            return 0.0, 0.0
        p = plan[vn]
        return (p["hi"][0] - p["lo"][0]) * s * f, (p["hi"][1] - p["lo"][1]) * s * f

    def marg(vn):
        return view_margins(plan[vn]) if vn in plan else (0.0, 0.0, 0.0, 0.0)

    org = {}
    fw, fh = size("front")
    tw, th = size("top")
    rw, rh = size("right")
    fl, fr, fb, ft = marg("front")
    tl, tr, tb, tt = marg("top")
    rl, rr, rb, rt = marg("right")
    X0 = x_min + max(fl, tl)
    Y0 = y_min + max(fb, rb)
    if "front" in plan:
        org["front"] = (X0, Y0)
        ytop = Y0 + fh + ft + tb
    else:
        ytop = y_min + tb
    if "top" in plan:
        org["top"] = (X0, ytop)
    if "right" in plan:
        if "front" in plan:
            org["right"] = (X0 + fw + fr + rl, Y0)
        else:
            org["right"] = (X0 + tw + tr + rl, ytop)
        row0_right = org["right"][0] + rw + rr
    elif "front" in plan:
        row0_right = X0 + fw + fr
    else:
        row0_right = X0 + tw + tr
    for vn in [v for v in plan if plan[v]["view"]["kind"] == "auxiliary"]:
        aw, ah = size(vn)
        al, ar, ab, at = marg(vn)
        org[vn] = (row0_right + al, Y0 if "front" in plan else ytop)
        row0_right = org[vn][0] + aw + ar
    scales = {vn: s for vn in org}

    def boxes_of(o, sc):
        out = []
        for vn, (ox, oy) in o.items():
            w, h = size(vn, sc[vn] / s)
            l, r, b, t = marg(vn)
            out.append((vn, ox - l, oy - b, ox + w + r, oy + h + t))
        return out

    def fits(bx):
        if not all(x0 >= x_min - 1e-9 and y0 >= y_min - 1e-9 and x1 <= x_max + 1e-9 and y1 <= y_max + 1e-9 for _, x0, y0, x1, y1 in bx):
            return False
        for i in range(len(bx)):
            for j in range(i + 1, len(bx)):
                a, b = bx[i], bx[j]
                if a[1] < b[3] - 1e-9 and b[1] < a[3] - 1e-9 and a[2] < b[4] - 1e-9 and b[2] < a[4] - 1e-9:
                    return False
        return True

    if not fits(boxes_of(org, scales)):
        return None
    if "iso" in plan:
        for f in (1.0, 0.5, 0.25):
            iw, ih = size("iso", f)
            il, ir, ib, it = marg("iso")
            cands = [(row0_right + 12 + il, Y0), (x_max - ir - iw, y_max - it - ih), (X0 + max(tw, fw) + max(tr, fr) + 12 + il, ytop + ib)]
            placed = False
            for cx, cy in cands:
                o2, s2 = dict(org), dict(scales)
                o2["iso"], s2["iso"] = (cx, cy), s * f
                if fits(boxes_of(o2, s2)):
                    org, scales, placed = o2, s2, True
                    break
            if placed:
                break
    return org, scales


def choose(plan_fn, paper_in, scale_in, band_h):
    """The largest ISO scale whose layout fits; paper auto: A4 when it allows the same scale as A3."""
    papers = [paper_in] if paper_in in PAPERS else ["A4", "A3"]
    best = {}
    tried = []
    for paper in papers:
        cands = SCALES if scale_in in (None, "", "auto") else [parse_scale(scale_in)]
        for sc in cands:
            s = sc[0] / sc[1]
            plan, skipped = plan_fn(s)
            lay = layout(plan, s, paper, band_h(plan, s, paper))
            tried.append({"paper": paper, "scale": scale_text(sc), "fits": lay is not None})
            if lay is not None:
                best[paper] = (sc, s, plan, skipped, lay)
                break
    if not best:
        return None, tried
    if len(best) == 2:
        pick = "A4" if best["A4"][0] == best["A3"][0] else "A3"
    else:
        pick = next(iter(best))
    return (pick,) + best[pick], tried


def parse_scale(t):
    m = re.fullmatch(r"\s*(\d+)\s*:\s*(\d+)\s*", str(t))
    if not m or int(m.group(1)) <= 0 or int(m.group(2)) <= 0:
        fail(f"scale {t!r}", "write a scale as \"2:1\" or \"1:5\", or \"auto\"")
    return int(m.group(1)), int(m.group(2))


# ---------------------------------------------------------------- drawing a sheet

def setup(sh, paper, s):
    W, H = PAPERS[paper]
    sh.cmd("linetype", {"load": "HIDDEN"})
    sh.cmd("linetype", {"load": "CENTER"})
    sh.cmd("layer.new", {"name": "FRAME", "lineweight": 0.5})
    sh.cmd("layer.new", {"name": "VISIBLE", "lineweight": 0.5})
    sh.cmd("layer.new", {"name": "HIDDEN", "linetype": "HIDDEN", "lineweight": 0.25, "color": 8})
    sh.cmd("layer.new", {"name": "CENTRE", "linetype": "CENTER", "lineweight": 0.18, "color": 1})
    sh.cmd("layer.new", {"name": "DIMS", "lineweight": 0.18, "color": 5})
    sh.cmd("layer.new", {"name": "TEXT", "lineweight": 0.25})
    sh.cmd("ltscale", {"scale": 0.4})
    sh.cmd("style", {"name": "BENCH", "height": 0, "current": True})
    sh.cmd("dimstyle", {"name": "BENCH", "current": True, "DIMLFAC": 1.0 / s, "DIMTXT": TXT, "DIMASZ": 2.5, "DIMEXO": 1.0,
                        "DIMEXE": 1.5, "DIMGAP": 0.8, "DIMDEC": 4, "DIMZIN": 8, "DIMADEC": 2, "DIMAZIN": 2, "DIMTAD": 1, "DIMTIH": 0, "DIMTOH": 0,
                        "DIMDSEP": ".", "DIMCLRD": 5, "DIMCLRE": 5, "DIMCLRT": 5, "DIMTXSTY": "BENCH"})
    sh.cmd("layer.current", {"name": "FRAME"})
    sh.cmd("line", {"points": [[MARGIN, MARGIN], [W - MARGIN, MARGIN], [W - MARGIN, H - MARGIN], [MARGIN, H - MARGIN]], "closed": True})


def text(sh, at, t, h=TXT, justify="BL", rotation=0):
    sh.cmd("text", {"at": [float(at[0]), float(at[1])], "text": t, "height": h, "justify": justify, "rotation": rotation})


def draw_view(sh, vn, view, org, lo, s, label):
    path = os.path.abspath(f"work/{sh.name}_{vn}.dxf")
    write_view_dxf(path, view)
    ox, oy = org[0] - lo[0] * s, org[1] - lo[1] * s   # paper = (ox, oy) + s * view coordinates
    sh.cmd("layer.current", {"name": "VISIBLE"})
    sh.cmd("import", {"path": path, "at": [ox, oy], "scale": s})
    return ox, oy


def P(o, s, q):
    return [float(o[0] + s * q[0]), float(o[1] + s * q[1])]


def add_dim(sh, key, view, kind, what, model, params, anchors, dec=None):
    sh.cmd("layer.current", {"name": "DIMS"})
    i = sh.cmd({"linear": "dimlinear", "diameter": "dimdiameter", "radius": "dimradius", "angle": "dimangular"}[kind], params)
    sh.dims.append({"key": key, "view": view, "kind": kind, "what": what, "model": float(model), "cmd": i,
                    "dec": fmt(model) if dec is None else dec, "anchors": anchors})


def dimension_part_view(sh, vn, p, o, s, part):
    view = p["view"]
    lo, hi = p["lo"], p["hi"]
    pic = view["visible"] + view["hidden"]
    r, u = np.asarray(view["right"]), np.asarray(view["up"])
    hn, vname = axis_name(r), axis_name(u)
    aux = view["kind"] == "auxiliary"
    if vn == "iso":
        return
    P2 = ent_points(view["visible"])
    # overall sizes, from the bounding box (principal views); the end points are the extreme
    # points of the drawn outline, so the extension lines start on the part
    if p["exact"] and len(P2):
        left, right = extreme(P2, 0, -1, 1, -1), extreme(P2, 0, 1, 1, -1)   # lowest of the leftmost / rightmost points
        bot, top = extreme(P2, 1, -1, 0, -1), extreme(P2, 1, 1, 0, -1)     # leftmost of the lowest / highest points
        a, b = np.array([lo[0], left[1]]), np.array([hi[0], right[1]])
        add_dim(sh, f"{vn}.size_{hn}", vn, "linear", f"overall {hn} (bounding box)", hi[0] - lo[0],
                {"p1": P(o, s, a), "p2": P(o, s, b), "at": [float((P(o, s, a)[0] + P(o, s, b)[0]) / 2), float(o[1] + s * lo[1] - GAP_DIM)], "rotation": 0}, [a, b])
        a, b = np.array([bot[0], lo[1]]), np.array([top[0], hi[1]])
        add_dim(sh, f"{vn}.size_{vname}", vn, "linear", f"overall {vname} (bounding box)", hi[1] - lo[1],
                {"p1": P(o, s, a), "p2": P(o, s, b), "at": [float(o[0] + s * lo[0] - GAP_DIM), float((P(o, s, a)[1] + P(o, s, b)[1]) / 2)], "rotation": 90}, [a, b])
    # round edges that are part of the outline (a boss, a half cylinder): their radius
    rounds = [h for h in p["holes"] if h["kind"] == "round"]
    for k, h in enumerate(sorted(rounds, key=lambda h: -h["r"])):
        c = proj(view, h["origin"])
        near = [q for q in P2 if abs(np.linalg.norm(q - c) - h["r"]) < 1e-3]
        if not near:
            continue
        dvec = np.mean([(q - c) / np.linalg.norm(q - c) for q in near], axis=0)
        if np.linalg.norm(dvec) < 1e-6:
            dvec = np.array([1.0, 1.0])
        dvec = dvec / np.linalg.norm(dvec)
        dvec = (dvec + np.array([0.0, 0.6])) / np.linalg.norm(dvec + np.array([0.0, 0.6]))
        q = c + h["r"] * dvec
        add_dim(sh, f"{vn}.radius.{k}", vn, "radius", "radius of a round edge (cylinder radius)", h["r"],
                {"center": P(o, s, c), "point": P(o, s, q)}, [q])
    # holes seen end on: diameter per size, centre positions from the outline's left and bottom
    # (principal views) or from the nearest edge across the view (auxiliary views)
    holes = [h for h in p["holes"] if h["kind"] == "hole"]
    if holes:
        cs = [(proj(view, h["origin"]), h["r"]) for h in holes]
        by_d = {}
        for c, rr in cs:
            by_d.setdefault(round(2 * rr, 9), []).append(c)
        for k, (dd_, centres) in enumerate(sorted(by_d.items())):
            c = sorted(centres, key=lambda q: (-q[1], -q[0]))[0]  # the top right one carries the callout
            rr = dd_ / 2
            ang = math.radians(45)
            pc = P(o, s, c)
            pt = [pc[0] + s * rr * math.cos(ang), pc[1] + s * rr * math.sin(ang)]
            n = len(centres)
            params = {"center": pc, "point": pt}
            if n > 1:
                params["text"] = f"{n}× <>"
            add_dim(sh, f"{vn}.hole_d.{k}", vn, "diameter", f"hole diameter ({n} hole{'s' if n > 1 else ''}; cylinder radius x 2)", dd_, params, [c])
            sh.cmd("layer.current", {"name": "CENTRE"})
            for cc in centres:
                pcc = P(o, s, cc)
                ext = s * rr + 1.5
                sh.cmd("line", {"points": [[pcc[0] - ext, pcc[1]], [pcc[0] + ext, pcc[1]]]})
                sh.cmd("line", {"points": [[pcc[0], pcc[1] - ext], [pcc[0], pcc[1] + ext]]})
        hs = sorted({round(float(c[0]), 9) for c, _ in cs})
        vs = sorted({round(float(c[1]), 9) for c, _ in cs})
    else:
        cs, hs, vs = [], [], []
    steps = p.get("steps", {"h": [], "v": []})
    if not (cs or steps["h"] or steps["v"]):
        pass
    else:
        if aux and cs:
            dh, dh_pt, dh_what = edge_datum(part, view, hs, axis=0)
            dv, dv_pt, dv_what = edge_datum(part, view, vs, axis=1)
        else:
            leftpt = extreme(P2, 0, -1, 1, 1)   # highest of the leftmost points (the dimensions run above)
            botpt = extreme(P2, 1, -1, 0, 1)    # rightmost of the lowest points (the dimensions run on the right)
            dh, dh_pt, dh_what = lo[0], leftpt, "the left edge"
            dv, dv_pt, dv_what = lo[1], botpt, "the bottom edge"
        # every position along h: hole centres (the one nearest the dimension line) and faces
        H = {}
        for c, _ in cs:
            k = round(float(c[0]), 9)
            if k not in H or c[1] > H[k][0][1]:
                H[k] = (c, "hole centre", "cylinder axis")
        for val, anc, fname in steps["h"]:
            H.setdefault(round(val, 9), (anc, "face", f"planar face {fname}"))
        V = {}
        for c, _ in cs:
            k = round(float(c[1]), 9)
            if k not in V or c[0] > V[k][0][0]:
                V[k] = (c, "hole centre", "cylinder axis")
        for val, anc, fname in steps["v"]:
            V.setdefault(round(val, 9), (anc, "face", f"planar face {fname}"))
        n = 0
        for hv in sorted(H):
            c, kind, src_ = H[hv]
            if abs(hv - dh) < 1e-6:
                continue
            a, b = np.array([dh, dh_pt[1]]), np.array([hv, c[1]])
            y = o[1] + s * hi[1] + GAP_DIM + STEP_DIM * n
            tag = "hole" if kind == "hole centre" else "face"
            add_dim(sh, f"{vn}.{tag}_{hn or 'h'}.{sum(1 for d in sh.dims if d['key'].startswith(f'{vn}.{tag}_{hn or chr(104)}.'))}", vn, "linear",
                    f"{kind} {hn or 'across'} from {dh_what} ({src_})", abs(hv - dh),
                    {"p1": P(o, s, a), "p2": P(o, s, b), "at": [float(P(o, s, b)[0]), float(y)], "rotation": 0}, [a, b])
            n += 1
        n = 0
        for vv in sorted(V):
            c, kind, src_ = V[vv]
            if abs(vv - dv) < 1e-6:
                continue
            a, b = np.array([dv_pt[0], dv]), np.array([c[0], vv])
            x = o[0] + s * hi[0] + GAP_DIM + STEP_DIM * n
            tag = "hole" if kind == "hole centre" else "face"
            add_dim(sh, f"{vn}.{tag}_{vname or 'v'}.{sum(1 for d in sh.dims if d['key'].startswith(f'{vn}.{tag}_{vname or chr(118)}.'))}", vn, "linear",
                    f"{kind} {vname or 'up'} from {dv_what} ({src_})", abs(vv - dv),
                    {"p1": P(o, s, a), "p2": P(o, s, b), "at": [float(x), float(P(o, s, b)[1])], "rotation": 90}, [a, b])
            n += 1
    # slanted faces seen edge on: the angle to the nearer of the view's horizontal and vertical,
    # drawn where the face meets the outline, outside the part
    done = []
    for f, n in sorted(p["tilts"], key=lambda t: -t[0]["area"]):
        nn = np.array([float(n @ r), float(n @ u)])
        nn /= np.linalg.norm(nn)
        tang = np.array([-nn[1], nn[0]])
        th = math.degrees(math.atan2(abs(tang[1]), abs(tang[0])))
        model_angle = th if th <= 45 else 90 - th
        if model_angle < 1e-9 or any(abs(model_angle - x) < 1e-6 for x in done):
            continue
        best = None
        for e in face_edges(part, f["name"]):
            a, b = proj(view, e["start"]), proj(view, e["end"])
            L = float(np.linalg.norm(b - a))
            if best is None or L > best[2]:
                best = (a, b, L)
        if best is None or best[2] < 1e-6:
            continue
        done.append(model_angle)
        a, b, L = best
        # the end on the outline is the vertex; the line goes on outward
        def outline_dist(q):
            return min(q[0] - lo[0], hi[0] - q[0], q[1] - lo[1], hi[1] - q[1])
        if outline_dist(a) > outline_dist(b):
            a, b = b, a
        dvec = (a - b) / L            # pointing out of the part
        ref = np.array([1.0, 0.0]) if th <= 45 else np.array([0.0, 1.0])
        if ref @ dvec < 0:
            ref = -ref
        Lp = 32.0
        pa = P(o, s, a)
        p1 = [pa[0] + Lp * dvec[0], pa[1] + Lp * dvec[1]]
        p2 = [pa[0] + Lp * ref[0], pa[1] + Lp * ref[1]]
        bis = (dvec + ref) / np.linalg.norm(dvec + ref)
        at = [pa[0] + Lp * bis[0], pa[1] + Lp * bis[1]]
        sh.cmd("layer.current", {"name": "CENTRE"})
        sh.cmd("line", {"points": [pa, [pa[0] + (Lp + 2) * ref[0], pa[1] + (Lp + 2) * ref[1]]]})
        sh.cmd("line", {"points": [pa, [pa[0] + (Lp + 2) * dvec[0], pa[1] + (Lp + 2) * dvec[1]]]})
        add_dim(sh, f"{vn}.angle.{len(done) - 1}", vn, "angle", f"angle of a slanted face to the view's {'horizontal' if th <= 45 else 'vertical'} (from the face normal)",
                model_angle, {"vertex": pa, "p1": p1, "p2": p2, "at": at}, [a], dec=fmt(round(model_angle, 6), 2))
        sh.cmd("dimoverride", {"handles": ["{last}"], "DIMTIH": 1, "DIMTOH": 1, "DIMTAD": 0, "DIMADEC": fmt(round(model_angle, 6), 2)})


def view_arrow(sh, plan, origins, s, aux):
    """An arrow with the auxiliary view's letter, in the principal view that sees its direction
    in its own plane, pointing the way the eye looks, outside the outline."""
    d = np.asarray(plan[aux]["view"]["dir"], float)
    for vn in ("top", "front", "right"):
        if vn not in origins:
            continue
        v = plan[vn]["view"]
        if abs(float(np.asarray(v["dir"]) @ d)) > 1e-9:
            continue
        d2 = np.array([float(np.asarray(v["right"]) @ d), float(np.asarray(v["up"]) @ d)])
        d2 /= np.linalg.norm(d2)
        lo, hi = plan[vn]["lo"], plan[vn]["hi"]
        o = origins[vn]
        # beside the outline, on the side the eye stands, clear of the dimension lines
        corner = np.array(P(o, s, [hi[0], lo[1] if d2[1] > 0 else hi[1]]))
        tip = corner + np.array([10.0, 0.0]) + d2 * 2.0
        tail = tip - d2 * 12.0
        sh.cmd("layer.current", {"name": "DIMS"})
        sh.cmd("pline", {"vertices": [{"p": tail.tolist(), "startWidth": 0.25, "endWidth": 0.25}, {"p": (tip - d2 * 3.0).tolist(), "startWidth": 1.2, "endWidth": 0.0}, {"p": tip.tolist()}]})
        nrm = np.array([-d2[1], d2[0]])
        text(sh, (tail + nrm * 2.5 - d2 * 1.5).tolist(), aux_letter(aux), 3.5, "MC")
        return


def extreme(P2, axis, sign, other, osign):
    """The point furthest along axis (sign), and among those (within 1e-6) the one furthest along
    the other axis (osign)."""
    v = P2[:, axis] * sign
    m = v.max()
    cand = P2[v >= m - 1e-6]
    return cand[np.argmax(cand[:, other] * osign)]


def edge_datum(part, view, vals, axis):
    """In an auxiliary view: the B-rep edge seen as a line across the view (vertical for axis 0,
    horizontal for axis 1) nearest the hole centres; its coordinate, a point on it, and words."""
    best = None
    d = np.asarray(view["dir"], float)
    square = {f["name"] for f in part["faces"] if f.get("plane_normal") is not None and abs(abs(float(np.asarray(f["plane_normal"]) @ d)) - 1) < 1e-9}
    for e in part["edges"]:
        if square and not (set(e["name"].split("|")) & square):
            continue
        a, b = proj(view, e["start"]), proj(view, e["end"])
        if abs(a[axis] - b[axis]) > 1e-9 or np.linalg.norm(b - a) < 1e-6:
            continue
        x = float(a[axis])
        dist = min(abs(x - v) for v in vals)
        if dist < 1e-6:
            continue
        if best is None or dist < best[0] - 1e-9 or (abs(dist - best[0]) <= 1e-9 and x < best[1]):
            best = (dist, x, a if a[1 - axis] > b[1 - axis] else b, e["name"])
    if best is None:
        lo = min(vals)
        return lo, np.array([lo, 0.0]) if axis == 0 else np.array([0.0, lo]), "the view's outline"
    return best[1], best[2], f"edge {best[3]} (of a face the holes pass through square)"


def title_block(sh, paper, rows):
    """rows: [[(label, value, width_fraction), ...], ...] from the top of the block down."""
    W, H = PAPERS[paper]
    x1, y0 = W - MARGIN, MARGIN
    x0 = x1 - TB_W
    n = len(rows)
    sh.cmd("layer.current", {"name": "FRAME"})
    sh.cmd("line", {"points": [[x0, y0], [x1, y0], [x1, y0 + n * TB_ROW], [x0, y0 + n * TB_ROW]], "closed": True})
    sh.cmd("layer.current", {"name": "TEXT"})
    for i, row in enumerate(rows):
        yb = y0 + (n - 1 - i) * TB_ROW
        sh.cmd("layer.current", {"name": "FRAME"})
        if i:
            sh.cmd("line", {"points": [[x0, yb + TB_ROW], [x1, yb + TB_ROW]]})
        x = x0
        for j, (lab, val, frac) in enumerate(row):
            w = TB_W * frac
            if j:
                sh.cmd("line", {"points": [[x, yb], [x, yb + TB_ROW]]})
            sh.cmd("layer.current", {"name": "TEXT"})
            text(sh, [x + 1.0, yb + TB_ROW - 2.4], lab, 1.6)
            big = 3.2 if i == 0 else 2.2
            text(sh, [x + 1.0, yb + 1.2], val, big)
            sh.cmd("layer.current", {"name": "FRAME"})
            x += w
    return n * TB_ROW


def notes_block(sh, paper, lines):
    W, H = PAPERS[paper]
    x0, y = MARGIN + 3, MARGIN + 3
    sh.cmd("layer.current", {"name": "TEXT"})
    for ln in reversed(lines):
        text(sh, [x0, y], ln, TXT)
        y += TXT * 1.7


def wrap_notes(lines, paper):
    W, _ = PAPERS[paper]
    chars = int((W - 2 * MARGIN - TB_W - 8) / (TXT * 0.9))
    return [w for ln in lines for w in wrap(ln, chars)]


def notes_height(lines):
    return len(lines) * TXT * 1.7 + 3


def wrap(t, width_chars):
    out, cur = [], ""
    for w in t.split():
        if len(cur) + len(w) + 1 > width_chars and cur:
            out.append(cur)
            cur = w
        else:
            cur = (cur + " " + w).strip()
    if cur:
        out.append(cur)
    return out


def run_draft(sh, paper, out_base):
    W, H = PAPERS[paper]
    args = [DRAFT, "run", "--metric"]
    for cid, params in sh.cmds:
        args += ["--cmd", f"{cid} {json.dumps(params, ensure_ascii=False)}"]
    args += ["--cmd", json.dumps({"path": os.path.abspath(out_base + ".pdf"), "paper": paper, "landscape": True, "scale": 1, "plotArea": "window",
                                  "window": [[0, 0], [W, H]], "center": False, "offset": [0, 0], "lineweights": True}).join(["exportpdf ", ""])]
    args += ["--cmd", json.dumps({"path": os.path.abspath(out_base + ".png"), "device": "CADCraft PNG", "paper": paper, "landscape": True, "scale": 1,
                                  "plotArea": "window", "window": [[0, 0], [W, H]], "center": False, "offset": [0, 0], "lineweights": True}).join(["plot ", ""])]
    args += ["--save", os.path.abspath(out_base + ".dxf")]
    p = subprocess.run(args, capture_output=True, text=True, timeout=600)
    open(f"work/{sh.name}_draft.log", "w").write(p.stdout + "\n--- stderr ---\n" + p.stderr)
    if p.returncode != 0:
        msg = (p.stderr.strip().splitlines() or p.stdout.strip().splitlines() or ["(no message)"])[-1]
        fail(f"the drafting engine refused sheet {sh.name!r}: {msg}", "see the run's log; this is a fault of the drawing instrument, not of the model")
    results = [json.loads(ln) for ln in p.stdout.splitlines() if ln.startswith("{")]
    return results


def measure_dims(dxf_path):
    """Every DIMENSION in the DXF the engine wrote: its handle, definition points and the
    measurement the engine stored (group 42: drawn length, or the angle in radians)."""
    L = [ln.strip() for ln in open(dxf_path, encoding="utf-8", errors="replace")]
    out = {}
    i = 0
    while i < len(L) - 1:
        if L[i] == "0" and L[i + 1] == "DIMENSION":
            j, g = i + 2, {}
            while j < len(L) - 1 and L[j] != "0":
                g.setdefault(L[j], L[j + 1])
                j += 2
            f = lambda k: float(g.get(k, 0.0))  # noqa: E731
            out[g.get("5")] = {"measurement": f("42"), "defpt": {"x": f("10"), "y": f("20")}, "p13": {"x": f("13"), "y": f("23")},
                               "p14": {"x": f("14"), "y": f("24")}, "p15": {"x": f("15"), "y": f("25")}, "text": g.get("1", ""), "style": g.get("3")}
            i = j
        else:
            i += 2
    return out


def match_dims(sh, meas):
    """Which stored dimension is which: matched by the points it was given (1e-6 mm on paper)."""
    def pt(m, k):
        q = m.get(k) or {}
        return np.array([q.get("x", 0.0), q.get("y", 0.0)])
    out = []
    for d in sh.dims:
        cid, prm = sh.cmds[d["cmd"]]
        want = {"dimlinear": [("p13", "p1"), ("p14", "p2")], "dimangular": [("p15", "vertex"), ("p13", "p1"), ("p14", "p2")],
                "dimdiameter": [("p15", "point")], "dimradius": [("p15", "point")]}[cid]
        hit = None
        for h, m in meas.items():
            if all(np.linalg.norm(pt(m, a) - np.asarray(prm[b], float)) < 1e-6 for a, b in want):
                if cid == "dimradius" and abs(float(m["measurement"]) - np.linalg.norm(np.asarray(prm["point"]) - np.asarray(prm["center"]))) > 1e-6:
                    continue
                if cid == "dimdiameter" and abs(float(m["measurement"]) - 2 * np.linalg.norm(np.asarray(prm["point"]) - np.asarray(prm["center"]))) > 1e-6:
                    continue
                hit = h
                break
        out.append(hit)
    return out


def dimstyle_lfac(dxf_path):
    """DIMLFAC of the style BENCH as saved in the DXF (group 144 in its DIMSTYLE record)."""
    L = [ln.strip() for ln in open(dxf_path, encoding="utf-8", errors="replace")]
    for i in range(0, len(L) - 1, 2):
        if L[i] == "0" and L[i + 1] == "DIMSTYLE":
            j, name, lfac = i + 2, None, 1.0
            while j < len(L) - 1 and L[j] != "0":
                if L[j] == "2":
                    name = L[j + 1]
                if L[j] == "144":
                    lfac = float(L[j + 1])
                j += 2
            if name == "BENCH":
                return lfac
    return None


# ---------------------------------------------------------------- main

def main():
    full = json.load(open("request.json"))
    req = full["inputs"]
    if not DRAFT or not os.path.exists(DRAFT):
        fail(f"the drafting engine is not found ({DRAFT!r})", "build and install packs/draft (sh packs/draft/install.sh)")
    os.makedirs("out", exist_ok=True)
    os.makedirs("work", exist_ok=True)

    source = {}
    if req.get("drawing_file"):
        try:
            D = json.load(open(req["drawing_file"]))
        except Exception as e:  # noqa: BLE001
            fail(f"drawing_file is not a drawing.json ({e})", "pass \"@<solid run>/drawing.json\" from a solid run made with drawing_data: true")
        sha = hashlib.sha256(open(req["drawing_file"], "rb").read()).hexdigest()
        rid = str(req.get("source_run") or "").strip()
        if not rid:
            fail("source_run is missing", "name the solid run the drawing_file came from, e.g. \"r0569\": it goes in the title block and is checked against the journal")
        # The kernel says where the staged file came from (request.json "provenance"); a run inside
        # the sandbox cannot read the journal itself.
        pv = ((full.get("provenance") or {}).get("drawing_file")) or {}
        rec = None
        if pv.get("run"):
            rec = {"id": pv["run"], "instrument": pv.get("instrument"), "version": pv.get("version"),
                   "time": pv.get("time"), "files": {"drawing.json": pv.get("sha256")}}
            if pv["run"] != rid:
                fail(f"source_run {rid} is not the run drawing_file came from ({pv['run']})", f"pass source_run: \"{pv['run']}\"")
        else:
            rec = lab_record(rid)
        if rec is None:
            source = {"run": rid, "verified": False, "why": "this run cannot see the lab's journal"}
        else:
            ok = rec.get("instrument") == "solid" and (rec.get("files") or {}).get("drawing.json") == sha
            if not ok:
                fail(f"source_run {rid} did not write this drawing_file", f"{rid} is a {rec.get('instrument')} run; pass the run whose drawing.json you reference")
            source = {"run": rid, "verified": True, "instrument_version": rec.get("version"), "time": rec.get("time")}
    elif req.get("model"):
        D, _ = run_solid(req["model"], req.get("parameters") or {})
        source = {"run": None, "verified": False, "why": "model built by the solid instrument's code inside this run"}
    else:
        fail("nothing to draw", "pass drawing_file: \"@<solid run>/drawing.json\" (with source_run), or model: a solid model script")
    if "parts" not in D or "assembly" not in D:
        fail("drawing_file has no parts or assembly", "make it with the solid instrument and drawing_data: true")

    parts = D["parts"]
    sheets_in = req.get("sheets") or ([{"part": p} for p in parts] + ([{"assembly": True}] if len(D["assembly"].get("instances", [])) > 1 else []))
    t = source.get("time")
    if isinstance(t, (int, float)):
        import datetime
        t = datetime.datetime.fromtimestamp(t, datetime.timezone.utc).strftime("%Y-%m-%d")
    date = str(req.get("date") or (str(t)[:10] if t else ""))
    model_name = D.get("model", "")
    declared = D.get("parameters", {})
    changed = req.get("show_parameters") or []

    readings_dims, dims_flat, sheets_out, views_out, all_dims, drawn_flat = {}, {}, {}, {}, [], {}
    worst_err, worst_anchor, worst_scale = 0.0, 0.0, 0.0
    pngs = []
    nsheets = len(sheets_in)
    for si, spec in enumerate(sheets_in):
        if not isinstance(spec, dict) or not (spec.get("part") or spec.get("assembly")):
            fail(f"sheets[{si}]: {spec!r}", "each sheet is {\"part\": name} or {\"assembly\": true}")
        is_asm = bool(spec.get("assembly"))
        if not is_asm and spec["part"] not in parts:
            fail(f"sheets[{si}]: part {spec['part']!r} is not in the model", f"parts are {sorted(parts)}")
        sname = "assembly" if is_asm else spec["part"]
        if is_asm:
            obj = {"views": {k: v for k, v in D["assembly"]["views"].items() if k in ("front", "top", "iso")},
                   "faces": [], "edges": [], "bbox_min_mm": D["assembly"]["bbox_min_mm"], "bbox_max_mm": D["assembly"]["bbox_max_mm"]}
        else:
            obj = parts[spec["part"]]

        def plan_fn(s, obj=obj, is_asm=is_asm):
            plan, skipped = plan_part(obj, s)
            if is_asm and "top" in plan:
                plan["top"]["balloons"] = True
            return plan, skipped

        # notes (they set the bottom band's height)
        def notes_for(plan, s, skipped, obj=obj, is_asm=is_asm):
            out = []
            st = scale_text(scale_of(s))
            if not is_asm:
                if skipped:
                    bmin, bmax = np.asarray(obj["bbox_min_mm"]), np.asarray(obj["bbox_max_mm"])
                    v0 = obj["views"][skipped[0]]
                    r, u = np.asarray(v0["right"]), np.asarray(v0["up"])
                    ext = [(bmax - bmin) @ np.abs(r), (bmax - bmin) @ np.abs(u)]
                    k = int(np.argmin(ext))
                    out.append(f"THICKNESS {ext[k]:.{fmt(ext[k])}f} ({axis_name(r if k == 0 else u)}, from the model's bounding box). "
                               f"{' and '.join(VIEW_LABEL.get(v, v) for v in skipped)} VIEW{'S' if len(skipped) > 1 else ''} NOT DRAWN: under {THIN_MM:g} mm thick at {st}.")
                for g in thin_gaps(obj, s):
                    if g["thickness"]:
                        if not skipped:
                            out.append(f"THICKNESS {g['gap']:.{fmt(g['gap'])}f} ({g['axis']}): too thin to show at {st}.")
                    else:
                        n1 = next(np.asarray(f["plane_normal"]) for f in obj["faces"] if f["name"] == g["faces"][0])
                        k = int(np.argmax(np.abs(n1)))
                        tilt = math.degrees(math.acos(min(1.0, abs(float(n1[k])))))
                        where = f"its faces {tilt:.{fmt(round(tilt, 6), 2)}f} deg off the plane square to {'xyz'[k]}" if tilt > 1e-6 else f"its faces square to {'xyz'[k]}"
                        out.append(f"SLOT {g['gap']:.{fmt(g['gap'])}f} WIDE ({where}): drawn as one line at {st}.")
                for vn in [v for v in plan if plan[v]["view"]["kind"] == "auxiliary"]:
                    d = np.asarray(plan[vn]["view"]["dir"])
                    k = int(np.argmax(np.abs(d)))
                    off = math.degrees(math.acos(min(1.0, abs(float(d[k])))))
                    j = [i for i in range(3) if i != k and abs(d[i]) > 1e-9]
                    towards = f", towards {'-' if d[j[0]] * d[k] < 0 else '+'}{'xyz'[j[0]]}" if len(j) == 1 else ""
                    out.append(f"VIEW {aux_letter(vn)} looks along the slanted hole axes, {off:.{fmt(round(off, 6), 2)}f} deg off {'xyz'[k]}{towards}: the holes show round. "
                               f"Hole positions in it are from the nearest edge of the face they pass through square.")
            out.append("DIMENSIONS IN mm, READ FROM THE SOLID MODEL (B-rep), NOT TYPED. TOLERANCES: NONE IN THE MODEL; DESIGNER TO ADD BEFORE MAKING.")
            return out

        def band_h(plan, s, paper, skipped_hint=None):
            nl = wrap_notes(notes_for(plan, s, [vn for vn in obj["views"] if vn not in plan and vn != "iso"]), paper)
            return max(6 * TB_ROW + (len(D["parts"]) + 2) * 5.5 * is_asm, notes_height(nl) + 2)

        ch, tried = choose(plan_fn, req.get("paper", "auto"), spec.get("scale") or req.get("scale"), band_h)
        if ch is None:
            fail(f"sheet {sname!r} does not fit on {req.get('paper', 'A4 or A3')} at any ISO scale", "choose a larger paper or a smaller scale")
        paper, sc, s, plan, skipped, (org, vscale) = ch
        W, H = PAPERS[paper]
        sh = Sheet(sname)
        setup(sh, paper, s)
        origins = {}
        for vn in plan:
            if vn not in org:
                continue
            p = plan[vn]
            o = draw_view(sh, vn, p["view"], org[vn], p["lo"], vscale[vn], vn)
            origins[vn] = o
            sh.cmd("layer.current", {"name": "TEXT"})
            lab = VIEW_LABEL.get(vn) or f"VIEW {aux_letter(vn)}"
            if vn == "iso" and abs(vscale[vn] - s) > 1e-12:
                lab += f" ({scale_text(scale_of(vscale[vn]))})"
            hi_y = org[vn][1] + (p["hi"][1] - p["lo"][1]) * vscale[vn]
            mt = view_margins(p)[3]
            text(sh, [org[vn][0], hi_y + mt - 4.5], lab, 3.0)
        for vn in plan:
            if vn in origins and not is_asm:
                dimension_part_view(sh, vn, plan[vn], origins[vn], s, obj)
        for vn in [v for v in origins if plan[v]["view"]["kind"] == "auxiliary"]:
            view_arrow(sh, plan, origins, s, vn)
        if is_asm:
            dimension_assembly(sh, plan, origins, s)
            balloons_and_list(sh, D, plan, origins, s, paper)
        nl = wrap_notes(notes_for(plan, s, skipped), paper)
        notes_block(sh, paper, nl)
        if is_asm:
            title = f"{model_name} - ASSEMBLY"
            mat = "see parts list"
            mass = mass_text(D["assembly"]["mass_g"])
        else:
            title = f"{sname.upper()}  ({model_name})"
            mat = f"{obj['material'] or 'not given'}  ({obj['density_g_cm3']:g} g/cm3)"
            mass = mass_text(obj["mass_g"]) + (f" each, {obj['count']} off" if obj.get("count", 1) > 1 else "")
        par_txt = ", ".join(f"{k} = {declared[k]:g}" for k in changed if k in declared) or "as declared"
        src = (f"solid run {source['run']}" + (" (checked)" if source.get("verified") else " (not checked)")) if source.get("run") else "solid code run inside this drawing run"
        rows = [
            [("PART" if not is_asm else "ASSEMBLY", title, 1.0)],
            [("MATERIAL", mat, 0.62), ("MASS (MODEL)", mass, 0.38)],
            [("SCALE", scale_text(sc), 0.2), ("UNITS", "mm", 0.15), ("PROJECTION", "third angle", 0.3), ("PAPER", f"{paper} landscape", 0.35)],
            [("PARAMETERS", par_txt, 1.0)],
            [("MADE FROM", src, 0.62), ("DATE", date or "-", 0.38)],
            [("DRAWN BY", f"Bench drawing {VERSION} (draft engine)", 0.62), ("SHEET", f"{si + 1} of {nsheets}", 0.38)],
        ]
        title_block(sh, paper, rows)
        third_angle_symbol(sh, W - MARGIN - TB_W - 22, MARGIN + 6 * TB_ROW - 9)
        base = f"out/{si + 1:02d}_{sname}"
        res = run_draft(sh, paper, base)
        meas = measure_dims(os.path.abspath(base + ".dxf"))
        dim_handles = match_dims(sh, meas)
        lfac = dimstyle_lfac(os.path.abspath(base + ".dxf"))
        if lfac is None:
            lfac = 1.0 / s
        sheet_dims = {}
        for d, h in zip(sh.dims, dim_handles):
            m = meas.get(h)
            if m is None:
                fail(f"sheet {sname}: dimension {d['key']} is missing from the DXF the engine wrote", "a fault of the drawing instrument")
            raw = float(m["measurement"])
            if d["kind"] == "angle":
                drawn = math.degrees(raw)
                printed_v = drawn
            else:
                drawn = raw
                printed_v = raw * lfac
            err = abs(printed_v - d["model"])
            rel = err / max(abs(d["model"]), 1e-12)
            worst_err = max(worst_err, rel if d["kind"] != "angle" else err / max(d["model"], 1e-12))
            if d["kind"] != "angle":
                worst_scale = max(worst_scale, abs(drawn / printed_v - s) / s if printed_v else 0.0)
            view = plan[d["view"]]["view"]
            pic = view["visible"] + view["hidden"]
            offs = []
            for qi, q in enumerate(d["anchors"]):
                centre = d["kind"] == "diameter" or (d["kind"] == "linear" and d["what"].startswith("hole") and qi == 1)
                offs.append(dist_to_picture(q, pic, centre=centre))
            anchor = max(offs) if offs else 0.0
            worst_anchor = max(worst_anchor, anchor)
            k_dec = d["dec"]
            txt = fmt_text(printed_v, k_dec)
            row = {"sheet": sname, "view": d["view"], "key": d["key"], "kind": d["kind"], "what": d["what"], "model": d["model"],
                   "drawn_mm": drawn if d["kind"] != "angle" else None, "printed": printed_v, "text": {"diameter": "Ø", "radius": "R"}.get(d["kind"], "") + txt + ("°" if d["kind"] == "angle" else ""),
                   "error": err, "anchor_offset_mm": anchor, "handle": h}
            all_dims.append(row)
            sheet_dims[d["key"]] = printed_v
            dims_flat[f"{sname} {d['key'].replace('.', ' ')}"] = row
            drawn_flat[f"{sname}.{d['key']}"] = drawn
        readings_dims[sname] = nest(sheet_dims)
        sheets_out[sname] = {"name": sname, "paper": paper, "scale": scale_text(sc), "scale_factor": s, "dimlfac": lfac, "n_dimensions": len(sh.dims),
                             "views": [vn for vn in plan if vn in origins], "skipped_views": skipped,
                             "mass_g": D["assembly"]["mass_g"] if is_asm else obj["mass_g"], "pdf": os.path.basename(base) + ".pdf",
                             "png": os.path.basename(base) + ".png", "dxf": os.path.basename(base) + ".dxf",
                             "fits_tried": tried, "notes": nl}
        views_out[sname] = {vn: {"n_visible": plan[vn]["view"]["n_visible"], "n_hidden": plan[vn]["view"]["n_hidden"]} for vn in plan}
        pngs.append(base + ".png")

    ok = worst_err <= 1e-9 and worst_anchor <= ANCHOR_TOL_MM
    values = {
        "dims": readings_dims, "dimensions": dims_flat, "drawn": nest(drawn_flat), "max_dim_error": worst_err, "anchor_offset_max_mm": worst_anchor,
        "scale_check_max_rel": worst_scale, "sheets": sheets_out, "views": views_out, "n_sheets": len(sheets_out),
        "n_dimensions": len(all_dims), "source": source, "model": model_name, "parameters": declared, "all_ok": ok,
        "warnings": [] if ok else [f"largest dimension error {worst_err:.3g} (relative), largest anchor offset {worst_anchor:.3g} mm"],
    }
    json.dump({"values": clean(values)}, open("result.json", "w"), indent=1)


def nest(flat):
    out = {}
    for k, v in flat.items():
        cur = out
        parts = k.split(".")
        for p in parts[:-1]:
            cur = cur.setdefault(p, {})
        cur[parts[-1]] = v
    return out


def aux_letter(vn):
    return "ABCDEFGH"[int(vn[3:]) - 1] if vn.startswith("aux") and vn[3:].isdigit() else vn.upper()


def scale_of(f):
    for a, b in SCALES:
        if abs(a / b - f) < 1e-12:
            return a, b
    return (1, round(1 / f)) if f < 1 else (round(f), 1)


def third_angle_symbol(sh, x, y):
    """ISO 5456-2 third-angle symbol: a truncated cone's side view (left) and end view (right)."""
    sh.cmd("layer.current", {"name": "FRAME"})
    h, d1, d2 = 5.0, 5.0, 2.5
    sh.cmd("line", {"points": [[x, y - d2 / 2], [x + h, y - d1 / 2], [x + h, y + d1 / 2], [x, y + d2 / 2]], "closed": True})
    sh.cmd("circle", {"center": [x + h + 6, y], "radius": d1 / 2})
    sh.cmd("circle", {"center": [x + h + 6, y], "radius": d2 / 2})


def dimension_assembly(sh, plan, origins, s):
    for vn in ("front", "top"):
        if vn not in origins:
            continue
        p = plan[vn]
        view = p["view"]
        o = origins[vn]
        lo, hi = p["lo"], p["hi"]
        r, u = np.asarray(view["right"]), np.asarray(view["up"])
        hn, vname = axis_name(r), axis_name(u)
        P2 = ent_points(view["visible"])
        left, right = P2[np.argmin(P2[:, 0])], P2[np.argmax(P2[:, 0])]
        bot, top = P2[np.argmin(P2[:, 1])], P2[np.argmax(P2[:, 1])]
        a, b = np.array([lo[0], left[1]]), np.array([hi[0], right[1]])
        add_dim(sh, f"{vn}.size_{hn}", vn, "linear", f"overall {hn} (bounding box of the assembly)", hi[0] - lo[0],
                {"p1": P(o, s, a), "p2": P(o, s, b), "at": [float((P(o, s, a)[0] + P(o, s, b)[0]) / 2), float(o[1] + s * lo[1] - GAP_DIM)], "rotation": 0}, [a, b])
        a, b = np.array([bot[0], lo[1]]), np.array([top[0], hi[1]])
        add_dim(sh, f"{vn}.size_{vname}", vn, "linear", f"overall {vname} (bounding box of the assembly)", hi[1] - lo[1],
                {"p1": P(o, s, a), "p2": P(o, s, b), "at": [float(o[0] + s * lo[0] - GAP_DIM), float((P(o, s, a)[1] + P(o, s, b)[1]) / 2)], "rotation": 90}, [a, b])


def balloons_and_list(sh, D, plan, origins, s, paper):
    """Parts list (item, part, material, quantity, mass each, mass total) above the title block, and a
    numbered balloon per part on the top view, its leader to an instance's centre of mass."""
    W, H = PAPERS[paper]
    parts = D["parts"]
    order = []
    for inst in D["assembly"]["instances"]:
        if inst["part"] not in order:
            order.append(inst["part"])
    rows = []
    for i, pn in enumerate(order):
        p = parts.get(pn, {})
        q = sum(1 for x in D["assembly"]["instances"] if x["part"] == pn)
        rows.append([str(i + 1), pn, p.get("material", ""), str(q), mass_text(p.get("mass_g", 0)), mass_text(q * p.get("mass_g", 0))])
    rows.append(["", "TOTAL", "", str(len(D["assembly"]["instances"])), "", mass_text(D["assembly"]["mass_g"])])
    cols = [("ITEM", 10), ("PART", 26), ("MATERIAL", 72), ("QTY", 10), ("MASS EACH", 31), ("MASS", 31)]
    x0 = W - MARGIN - TB_W
    rh = 5.5
    y_base = MARGIN + 6 * TB_ROW
    n = len(rows) + 1
    sh.cmd("layer.current", {"name": "FRAME"})
    sh.cmd("line", {"points": [[x0, y_base], [x0 + TB_W, y_base], [x0 + TB_W, y_base + n * rh], [x0, y_base + n * rh]], "closed": True})
    for k in range(1, n):
        sh.cmd("line", {"points": [[x0, y_base + k * rh], [x0 + TB_W, y_base + k * rh]]})
    x = x0
    for name, w in cols[:-1]:
        x += w
        sh.cmd("line", {"points": [[x, y_base], [x, y_base + n * rh]]})
    sh.cmd("layer.current", {"name": "TEXT"})
    allrows = [[c[0] for c in cols]] + rows
    for k, row in enumerate(allrows):
        yb = y_base + (n - 1 - k) * rh
        x = x0
        for (name, w), val in zip(cols, row):
            t = val if len(val) * 2.0 * 0.8 < w else val[: int(w / 1.6) - 1] + "."
            text(sh, [x + 1.0, yb + 1.5], t, 2.0)
            x += w
    sh.parts_list_top = y_base + n * rh
    # balloons on the top view: each leader ends on a point of one instance that lies outside
    # every smaller instance's outline (so it points at that part, not at what sits on it);
    # balloons in a row above the view, in the order of their targets, so leaders do not cross
    vn = "top" if "top" in origins else ("front" if "front" in origins else None)
    if vn is None:
        return
    view = plan[vn]["view"]
    o = origins[vn]
    lo, hi = plan[vn]["lo"], plan[vn]["hi"]
    insts = D["assembly"]["instances"]

    def box2(x):
        c = np.array([[a, b, cc] for a in (x["bbox_min_mm"][0], x["bbox_max_mm"][0]) for b in (x["bbox_min_mm"][1], x["bbox_max_mm"][1]) for cc in (x["bbox_min_mm"][2], x["bbox_max_mm"][2])])
        q = np.array([proj(view, p) for p in c])
        return q.min(0), q.max(0)
    boxes = {x["name"]: box2(x) for x in insts}
    area = {k: float(np.prod(b[1] - b[0])) for k, b in boxes.items()}
    fr = [(0.5, 0.5), (0.5, 0.25), (0.5, 0.75), (0.25, 0.5), (0.75, 0.5), (0.3, 0.3), (0.7, 0.7), (0.15, 0.5), (0.85, 0.5), (0.5, 0.1), (0.5, 0.9), (0.08, 0.08)]
    targets = []
    for i, pn in enumerate(order):
        inst = next(x for x in insts if x["part"] == pn)
        b0, b1 = boxes[inst["name"]]
        pick = None
        for fx, fy in fr:
            q = b0 + np.array([fx, fy]) * (b1 - b0)
            clash = any(nm != inst["name"] and not (np.all(bb[0] <= b0 + 1e-9) and np.all(bb[1] >= b1 - 1e-9))
                        and np.all(q >= bb[0] - 0.3) and np.all(q <= bb[1] + 0.3) for nm, bb in boxes.items())
            if not clash:
                pick = q
                break
        if pick is None:
            pick = (b0 + b1) / 2
        targets.append((i, P(o, s, pick)))
    targets.sort(key=lambda t: (round(t[1][0], 1), -t[1][1]))
    n = len(targets)
    by = o[1] + s * hi[1] + 9.0
    x0, x1 = o[0] + s * lo[0], o[0] + s * hi[0]
    for k, (i, pc) in enumerate(targets):
        bx = x0 + (k + 0.5) * (x1 - x0) / n
        R = 3.5
        dx, dy = pc[0] - bx, pc[1] - by
        L = math.hypot(dx, dy)
        start = [bx + R * dx / L, by + R * dy / L] if L > R else [bx, by]
        sh.cmd("layer.current", {"name": "DIMS"})
        sh.cmd("line", {"points": [start, pc]})
        sh.cmd("circle", {"center": pc, "radius": 0.6})
        sh.cmd("circle", {"center": [bx, by], "radius": R})
        text(sh, [bx, by], str(i + 1), 3.0, "MC")

if __name__ == "__main__":
    main()
