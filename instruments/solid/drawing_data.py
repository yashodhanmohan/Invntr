"""Drawing data for the `drawing` instrument: each part in its own frame, measured exactly on the B-rep
(faces with their planes and cylinders, edges, bounding box, mass), and its projected views.

The views are SolidCraft's `file.export_view_dxf` (hidden-line removal on the tessellated bodies,
orthographic, visible edges on layer VISIBLE, hidden ones on HIDDEN, circles and arcs as such). They are
the picture only: their coordinates come from a mesh (errors about 1e-7 mm). Every dimension the
drawing prints is taken from the exact facts, never from the picture.

A view is a camera (yaw, pitch in degrees, SolidCraft's convention) and the matching projection:
a model point p lands on the drawing at (right . p, up . p) (`zero: origin`), with
  d     = (sin yaw cos pitch, cos yaw cos pitch, -sin pitch)   (the direction the eye looks)
  right = (cos yaw, -sin yaw, 0)
  up    = right x d
front (0, 0): x right, z up, seen from -y; top (0, 90): x right, y up, seen from +z;
right (-90, 0): y right, z up, seen from +x; third-angle arrangement. An auxiliary view looks along
each hole axis that no principal view sees end on, so the hole shows round.
"""
import math

import numpy as np

PRINCIPAL = {"front": (0.0, 0.0), "top": (0.0, 90.0), "right": (-90.0, 0.0), "iso": (-45.0, math.degrees(math.atan(1 / math.sqrt(2))))}
TOL_OVERLAP_MM = 1e-3  # a hidden piece within this of a visible edge lies under it (mesh error is ~1e-7)


def camera_vectors(yaw, pitch):
    y, p = math.radians(yaw), math.radians(pitch)
    d = np.array([math.sin(y) * math.cos(p), math.cos(y) * math.cos(p), -math.sin(p)])
    right = np.array([math.cos(y), -math.sin(y), 0.0])
    up = np.cross(right, d)
    return d, right, up


def clean_zero(v):
    return [0.0 if abs(x) < 1e-15 else float(x) for x in v]


def view_command(path, yaw, pitch):
    return {"command": "file.export_view_dxf", "params": {
        "camera": {"target": [0, 0, 0], "yaw": math.radians(yaw), "pitch": math.radians(pitch), "distance": 10000, "fov": 0},
        "hidden": "dashed", "curves": "arcs", "zero": "origin", "tolerance": 0.001, "path": path}}


def view_spec(name, yaw, pitch, kind, about=None):
    d, r, u = camera_vectors(yaw, pitch)
    s = {"name": name, "kind": kind, "yaw_deg": yaw, "pitch_deg": pitch, "dir": clean_zero(d), "right": clean_zero(r), "up": clean_zero(u)}
    if about:
        s["about"] = about
    return s


def aux_views(faces):
    """One auxiliary view per distinct cylinder axis that is not along x, y or z."""
    out, seen = [], []
    for f in faces:
        c = f.get("cylinder")
        if not c:
            continue
        a = np.array(c["axis"], float)
        a /= np.linalg.norm(a)
        if np.max(np.abs(a)) > 1 - 1e-9:
            continue
        if a[1] < 0 or (abs(a[1]) < 1e-12 and a[0] < 0):
            a = -a
        if any(abs(abs(float(a @ b)) - 1) < 1e-9 for b in seen):
            continue
        seen.append(a)
        pitch = -math.degrees(math.asin(max(-1.0, min(1.0, a[2]))))
        yaw = math.degrees(math.atan2(a[0], a[1]))
        out.append((f"aux{len(seen)}", yaw, pitch, f"looking along the axis of face {f['name']} ({', '.join(f'{x:.6g}' for x in a)})"))
    return out


# ---------------------------------------------------------------- DXF of a view -> entities

def parse_dxf(path):
    L = [ln.strip() for ln in open(path, encoding="utf-8", errors="replace")]
    pairs = list(zip(L[0::2], L[1::2]))
    ents, cur, insec = [], None, False
    for c, v in pairs:
        if c == "2" and v == "ENTITIES":
            insec = True
            continue
        if insec and c == "0" and v == "ENDSEC":
            break
        if not insec:
            continue
        if c == "0":
            cur = {"type": v, "g": []}
            ents.append(cur)
        elif cur is not None:
            cur["g"].append((c, v))
    vis, hid = [], []
    for e in ents:
        g = e["g"]
        layer = next((v for c, v in g if c == "8"), "")
        f = lambda code: [float(v) for c, v in g if c == code]  # noqa: E731
        t = e["type"]
        if t == "LINE":
            ent = {"t": "line", "p": [[f("10")[0], f("20")[0]], [f("11")[0], f("21")[0]]]}
        elif t == "LWPOLYLINE":
            xs, ys = f("10"), f("20")
            closed = any(c == "70" and (int(v) & 1) for c, v in g)
            ent = {"t": "poly", "p": [[x, y] for x, y in zip(xs, ys)], "closed": closed}
        elif t == "CIRCLE":
            ent = {"t": "circle", "c": [f("10")[0], f("20")[0]], "r": f("40")[0]}
        elif t == "ARC":
            ent = {"t": "arc", "c": [f("10")[0], f("20")[0]], "r": f("40")[0], "a0": f("50")[0], "a1": f("51")[0]}
        else:
            continue
        (hid if layer.upper().startswith("HIDDEN") else vis).append(ent)
    return vis, hid


def _segments(ents):
    """Every straight piece of the entities as an (n, 2, 2) array, and the circles/arcs."""
    segs, arcs = [], []
    for e in ents:
        if e["t"] == "line":
            segs.append(e["p"])
        elif e["t"] == "poly":
            segs += [[e["p"][i], e["p"][i + 1]] for i in range(len(e["p"]) - 1)]
        else:
            arcs.append(e)
    return np.array(segs, float).reshape(-1, 2, 2), arcs


def _near(P, segs, arcs, tol):
    """For points P (m, 2): is each within tol of any segment or circle/arc?"""
    P = np.asarray(P, float).reshape(-1, 2)
    ok = np.zeros(len(P), bool)
    if len(segs):
        A, B = segs[:, 0], segs[:, 1]
        AB = B - A
        L2 = np.maximum((AB * AB).sum(1), 1e-300)
        for k, p in enumerate(P):
            t = np.clip(((p - A) * AB).sum(1) / L2, 0, 1)
            d = np.linalg.norm(p - (A + t[:, None] * AB), axis=1)
            ok[k] = bool((d < tol).any())
    for e in arcs:
        c = np.asarray(e["c"])
        dr = np.abs(np.linalg.norm(P - c, axis=1) - e["r"])
        if e["t"] == "arc":
            ang = np.degrees(np.arctan2(P[:, 1] - c[1], P[:, 0] - c[0])) % 360
            a0, a1 = e["a0"] % 360, e["a1"] % 360
            inside = ((ang >= a0) & (ang <= a1)) if a0 <= a1 else ((ang >= a0) | (ang <= a1))
            dr = np.where(inside, dr, 1e9)
        ok |= dr < tol
    return ok


def filter_hidden(vis, hid, tol=TOL_OVERLAP_MM):
    """Hidden pieces that lie on a visible edge (a back edge right under a front one) are dropped."""
    segs, arcs = _segments(vis)
    out = []
    for e in hid:
        if e["t"] in ("circle", "arc"):
            a1 = e.get("a1", 360.0)
            a0 = e.get("a0", 0.0)
            if a1 <= a0:
                a1 += 360
            angs = np.radians(np.linspace(a0, a1, 9))
            pts = np.c_[e["c"][0] + e["r"] * np.cos(angs), e["c"][1] + e["r"] * np.sin(angs)]
            if not _near(pts, segs, arcs, tol).all():
                out.append(e)
            continue
        P = np.asarray(e["p"], float)
        if len(P) < 2:
            continue
        M = (P[:-1] + P[1:]) / 2
        nearP, nearM = _near(P, segs, arcs, tol), _near(M, segs, arcs, tol)
        covered = nearP[:-1] & nearM & nearP[1:]
        keep = []
        for i in range(len(P) - 1):
            if covered[i]:
                if len(keep) > 1:
                    out.append({"t": "poly", "p": keep, "closed": False})
                keep = []
            else:
                if not keep:
                    keep = [P[i].tolist()]
                keep.append(P[i + 1].tolist())
        if len(keep) > 1:
            out.append({"t": "poly", "p": keep, "closed": False})
    return out


def count_edges(ents, tol=TOL_OVERLAP_MM, corner_deg=20.0):
    """Edges as a person counts them. Every piece is cut into straight segments (the kernel writes a
    projected curve as short lines; arcs are sampled); collinear segments that touch or overlap
    merge; then segments meeting end to end at a node of exactly two, turning by less than
    `corner_deg` there, are one edge (a curve), a sharper turn is a corner. A circle is one edge.
    Not told apart: a straight edge running tangentially into an arc counts as one."""
    segs, n = [], 0
    for e in ents:
        if e["t"] == "circle":
            n += 1
        elif e["t"] == "arc":
            a0, a1 = e["a0"], e["a1"] if e["a1"] > e["a0"] else e["a1"] + 360
            k = max(2, int((a1 - a0) / 5) + 1)
            P = [[e["c"][0] + e["r"] * math.cos(math.radians(a)), e["c"][1] + e["r"] * math.sin(math.radians(a))] for a in np.linspace(a0, a1, k)]
            segs += [[P[i], P[i + 1]] for i in range(len(P) - 1)]
        elif e["t"] == "line":
            segs.append(e["p"])
        else:
            P = e["p"] + ([e["p"][0]] if e.get("closed") else [])
            segs += [[P[i], P[i + 1]] for i in range(len(P) - 1)]
    # collinear pieces: group by (direction, offset), merge overlapping intervals
    groups = []
    for a, b in segs:
        a, b = np.asarray(a, float), np.asarray(b, float)
        u = b - a
        L = float(np.linalg.norm(u))
        if L < tol:
            continue
        u /= L
        if u[0] < -1e-12 or (abs(u[0]) <= 1e-12 and u[1] < 0):
            u = -u
        off = float(a @ np.array([-u[1], u[0]]))
        for g in groups:
            if abs(g[0][0] - u[0]) < 1e-6 and abs(g[0][1] - u[1]) < 1e-6 and abs(g[1] - off) < tol:
                break
        else:
            g = [u, off, []]
            groups.append(g)
        t0, t1 = float(a @ g[0]), float(b @ g[0])
        g[2].append((min(t0, t1), max(t0, t1)))
    merged = []
    for u, off, iv in groups:
        base = off * np.array([-u[1], u[0]])
        iv.sort()
        cur = None
        for lo, hi in iv:
            if cur is None or lo > cur[1] + tol:
                if cur is not None:
                    merged.append((base + cur[0] * u, base + cur[1] * u))
                cur = [lo, hi]
            else:
                cur[1] = max(cur[1], hi)
        if cur is not None:
            merged.append((base + cur[0] * u, base + cur[1] * u))
    # smooth chains
    par = list(range(len(merged)))

    def fnd(i):
        while par[i] != i:
            par[i] = par[par[i]]
            i = par[i]
        return i
    cells = {}
    for i, (a, b) in enumerate(merged):
        for end, p in ((0, a), (1, b)):
            cells.setdefault((round(p[0] / tol), round(p[1] / tol)), []).append((i, end))
    for (kx, ky) in list(cells):
        inc = []
        for dx in (-1, 0, 1):
            for dy in (-1, 0, 1):
                inc += cells.get((kx + dx, ky + dy), [])
        inc = list(dict.fromkeys(inc))
        if len(inc) != 2 or inc[0][0] == inc[1][0]:
            continue
        (i, ei), (j, ej) = inc
        di = (merged[i][1] - merged[i][0]) if ei == 1 else (merged[i][0] - merged[i][1])
        dj = (merged[j][1] - merged[j][0]) if ej == 0 else (merged[j][0] - merged[j][1])
        c = float(di @ dj) / (np.linalg.norm(di) * np.linalg.norm(dj) + 1e-300)
        if c > math.cos(math.radians(corner_deg)):
            par[fnd(i)] = fnd(j)
    return n + len({fnd(i) for i in range(len(merged))})


def round_ents(ents, nd=9):
    def r(x):
        return round(float(x), nd)
    out = []
    for e in ents:
        e = dict(e)
        if "p" in e:
            e["p"] = [[r(x), r(y)] for x, y in e["p"]]
        if "c" in e:
            e["c"] = [r(e["c"][0]), r(e["c"][1])]
        for k in ("r", "a0", "a1"):
            if k in e:
                e[k] = r(e[k])
        out.append(e)
    return out


def view_from_dxf(spec, path):
    vis, hid = parse_dxf(path)
    hid = filter_hidden(vis, hid)
    spec = dict(spec)
    spec["visible"] = round_ents(vis)
    spec["hidden"] = round_ents(hid)
    spec["n_visible"] = count_edges(vis)
    spec["n_hidden"] = count_edges(hid)
    spec["n_entities"] = len(vis) + len(hid)
    return spec
