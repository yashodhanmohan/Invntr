"""glTF binary (.glb) scenes for Python instruments: the same format as the Rust `bench-scene`
crate (Y up, COLOR_0 linear as 16-bit normalised channels, the unit, name and legend in
asset.extras), so the Bench window and `bench-view render` show them the same way.

Instruments that use this file list it in their manifest's `hash_files`, so changing it revokes
their admission.
"""
import json
import math
import struct

import numpy as np


def _lin(c):
    s = np.asarray(c, dtype=float) / 255.0
    return np.where(s <= 0.04045, s / 12.92, ((s + 0.055) / 1.055) ** 2.4)


def band_color(t, bands=12):
    """The banded blue-cyan-green-yellow-red scale of the FEA plots (as bench-scene's)."""
    stops = [(0.0, (0.10, 0.15, 0.75)), (0.25, (0.05, 0.65, 0.95)), (0.5, (0.20, 0.80, 0.30)), (0.75, (0.95, 0.85, 0.10)), (1.0, (0.85, 0.12, 0.10))]
    t = 0.0 if not math.isfinite(t) else min(max(t, 0.0), 1.0)
    b = max(bands, 2)
    k = min(math.floor(t * b), b - 1) / (b - 1)
    for (a, ca), (bb, cb) in zip(stops, stops[1:]):
        if k <= bb:
            f = (k - a) / (bb - a)
            return tuple(round(255 * (ca[i] + f * (cb[i] - ca[i]))) for i in range(3))
    return tuple(round(255 * x) for x in stops[-1][1])


class Scene:
    def __init__(self, name, unit):
        self.name, self.unit = name, unit
        self.meshes = []  # (name, positions Nx3, normals Nx3, colors Nx3 sRGB uint8, indices M, finish)
        self.lines = []  # (name, positions 2Kx3, color)
        self.legend = None

    def mesh(self, name, positions, normals, colors, indices, finish=None):
        """`finish`: None (matte, the default for result colours) or (metallic, roughness), each 0-1,
        written as a glTF metallic-roughness material as bench-scene does."""
        f = None if finish is None else (float(np.float32(finish[0])), float(np.float32(finish[1])))
        self.meshes.append((name, np.asarray(positions, np.float32), np.asarray(normals, np.float32), np.asarray(colors, np.uint8), np.asarray(indices, np.uint32), f))

    def line_set(self, name, positions, color=(30, 34, 40)):
        self.lines.append((name, np.asarray(positions, np.float32), tuple(color)))

    def bounds(self):
        pts = [m[1] for m in self.meshes] + [l[1] for l in self.lines]
        if not pts:
            return None
        allp = np.concatenate(pts)
        return allp.min(0).tolist(), allp.max(0).tolist()

    def triangles(self):
        return int(sum(len(m[4]) // 3 for m in self.meshes))

    def to_glb(self):
        bin_, views, accessors, meshes, nodes = bytearray(), [], [], [], []
        # Materials 0 and 1 are matte and line; each distinct finish adds one (none when no mesh
        # has a finish, so older scenes keep their bytes).
        finishes = []

        def view(data, target):
            while len(bin_) % 4:
                bin_.append(0)
            off = len(bin_)
            bin_.extend(data)
            views.append({"buffer": 0, "byteOffset": off, "byteLength": len(data), "target": target})
            return len(views) - 1

        for name, p, n, c, idx, fin in self.meshes:
            if len(p) == 0:
                continue
            vp = view(p.astype("<f4").tobytes(), 34962)
            accessors.append({"bufferView": vp, "componentType": 5126, "count": len(p), "type": "VEC3", "min": p.min(0).astype(float).tolist(), "max": p.max(0).astype(float).tolist()})
            ap = len(accessors) - 1
            vn = view(n.astype("<f4").tobytes(), 34962)
            accessors.append({"bufferView": vn, "componentType": 5126, "count": len(n), "type": "VEC3"})
            an = len(accessors) - 1
            lin = np.round(_lin(c) * 65535).astype("<u2")
            rgba = np.concatenate([lin, np.full((len(c), 1), 65535, "<u2")], axis=1)
            vc = view(rgba.tobytes(), 34962)
            accessors.append({"bufferView": vc, "componentType": 5123, "normalized": True, "count": len(c), "type": "VEC4"})
            ac = len(accessors) - 1
            vi = view(idx.astype("<u4").tobytes(), 34963)
            accessors.append({"bufferView": vi, "componentType": 5125, "count": len(idx), "type": "SCALAR"})
            ai = len(accessors) - 1
            material = 0
            if fin is not None:
                if fin not in finishes:
                    finishes.append(fin)
                material = 2 + finishes.index(fin)
            meshes.append({"name": name, "primitives": [{"attributes": {"POSITION": ap, "NORMAL": an, "COLOR_0": ac}, "indices": ai, "mode": 4, "material": material}]})
            nodes.append({"name": name, "mesh": len(meshes) - 1})
        for name, p, col in self.lines:
            if len(p) < 2:
                continue
            vp = view(p.astype("<f4").tobytes(), 34962)
            accessors.append({"bufferView": vp, "componentType": 5126, "count": len(p), "type": "VEC3", "min": p.min(0).astype(float).tolist(), "max": p.max(0).astype(float).tolist()})
            meshes.append({"name": name, "extras": {"color": list(col)}, "primitives": [{"attributes": {"POSITION": len(accessors) - 1}, "mode": 1, "material": 1}]})
            nodes.append({"name": name, "mesh": len(meshes) - 1})
        while len(bin_) % 4:
            bin_.append(0)
        extras = {"unit": self.unit, "name": self.name}
        if self.legend:
            extras["legend"] = self.legend
        doc = {
            "asset": {"version": "2.0", "generator": "bench-scene (python)", "extras": extras},
            "scene": 0, "scenes": [{"name": self.name, "nodes": list(range(len(nodes)))}],
            "nodes": nodes, "meshes": meshes,
            "materials": [{"name": "vertex colour", "pbrMetallicRoughness": {"baseColorFactor": [1, 1, 1, 1], "metallicFactor": 0.0, "roughnessFactor": 0.9}, "doubleSided": True},
                          {"name": "line", "pbrMetallicRoughness": {"baseColorFactor": [0.05, 0.05, 0.06, 1], "metallicFactor": 0.0, "roughnessFactor": 1.0}}]
            + [{"name": f"finish m{m:.2f} r{r:.2f}", "pbrMetallicRoughness": {"baseColorFactor": [1, 1, 1, 1], "metallicFactor": m, "roughnessFactor": r}, "doubleSided": True} for m, r in finishes],
            "accessors": accessors, "bufferViews": views, "buffers": [{"byteLength": len(bin_)}],
        }
        js = json.dumps(doc, sort_keys=True, separators=(",", ":")).encode()
        js += b" " * (-len(js) % 4)
        total = 12 + 8 + len(js) + 8 + len(bin_)
        return b"glTF" + struct.pack("<II", 2, total) + struct.pack("<I", len(js)) + b"JSON" + js + struct.pack("<I", len(bin_)) + b"BIN\0" + bytes(bin_)


def sphere(center, r, color, rings=12, segments=20):
    """Vertices, normals, colours and indices of a UV sphere."""
    th = np.linspace(0, math.pi, rings + 1)
    ph = np.linspace(0, 2 * math.pi, segments + 1)
    T, P = np.meshgrid(th, ph, indexing="ij")
    n = np.stack([np.sin(T) * np.cos(P), np.cos(T), np.sin(T) * np.sin(P)], -1).reshape(-1, 3)
    p = np.asarray(center) + r * n
    idx = []
    w = segments + 1
    for i in range(rings):
        for j in range(segments):
            a, b, c, d = i * w + j, (i + 1) * w + j, (i + 1) * w + j + 1, i * w + j + 1
            idx += [a, c, b, a, d, c]
    return p, n, np.tile(color, (len(p), 1)), np.array(idx)


def cylinder(a, b, r, color, segments=16, caps=False):
    a, b = np.asarray(a, float), np.asarray(b, float)
    axis = b - a
    L = np.linalg.norm(axis)
    axis = axis / L if L > 0 else np.array([0, 0, 1.0])
    helper = np.array([1.0, 0, 0]) if abs(axis[0]) < 0.9 else np.array([0, 1.0, 0])
    u = np.cross(axis, helper)
    u /= np.linalg.norm(u)
    v = np.cross(axis, u)
    t = np.linspace(0, 2 * math.pi, segments + 1)
    ring = np.outer(np.cos(t), u) + np.outer(np.sin(t), v)
    p = np.concatenate([a + r * ring, b + r * ring])
    n = np.concatenate([ring, ring])
    m = segments + 1
    idx = []
    for j in range(segments):
        idx += [j, m + j, m + j + 1, j, m + j + 1, j + 1]
    if caps:
        # Flat ends with their own normals (a hard edge where they meet the side).
        for end, sign in ((a, -1.0), (b, 1.0)):
            k = len(p)
            p = np.concatenate([p, [end], end + r * ring])
            n = np.concatenate([n, np.tile(sign * axis, (m + 1, 1))])
            for j in range(segments):
                idx += [k, k + 1 + j + 1, k + 1 + j] if sign < 0 else [k, k + 1 + j, k + 1 + j + 1]
    return p, n, np.tile(color, (len(p), 1)), np.array(idx)


def box(center, axes, half, color):
    """A flat-shaded box: `axes` its three unit axes (rows), `half` its half sizes along them.
    Returns the primitive and its 12 edges as line segments (24 points)."""
    c, A, h = np.asarray(center, float), np.asarray(axes, float), np.asarray(half, float)
    corner = lambda sx, sy, sz: c + sx * h[0] * A[0] + sy * h[1] * A[1] + sz * h[2] * A[2]
    p, n, idx = [], [], []
    for ax in range(3):
        for sign in (-1.0, 1.0):
            o1, o2 = [(1, 2), (2, 0), (0, 1)][ax]
            quad = []
            for s1, s2 in ((-1, -1), (1, -1), (1, 1), (-1, 1)):
                sv = [0.0, 0.0, 0.0]
                sv[ax], sv[o1], sv[o2] = sign, s1, s2
                quad.append(corner(*sv))
            if sign < 0:
                quad = quad[::-1]
            k = len(p)
            p += quad
            n += [sign * A[ax]] * 4
            idx += [k, k + 1, k + 2, k, k + 2, k + 3]
    edges = []
    for ax in range(3):
        o1, o2 = [(1, 2), (2, 0), (0, 1)][ax]
        for s1 in (-1, 1):
            for s2 in (-1, 1):
                a, b = [0.0] * 3, [0.0] * 3
                a[ax], b[ax] = -1, 1
                a[o1] = b[o1] = s1
                a[o2] = b[o2] = s2
                edges += [corner(*a), corner(*b)]
    return (np.array(p), np.array(n), np.tile(color, (len(p), 1)), np.array(idx)), np.array(edges)


class Builder:
    """Collects primitives into one mesh."""

    def __init__(self):
        self.p, self.n, self.c, self.i, self.k = [], [], [], [], 0

    def add(self, prim):
        p, n, c, i = prim
        self.p.append(p)
        self.n.append(n)
        self.c.append(c)
        self.i.append(i + self.k)
        self.k += len(p)

    def into(self, scene, name, finish=None):
        if self.p:
            scene.mesh(name, np.concatenate(self.p), np.concatenate(self.n), np.concatenate(self.c), np.concatenate(self.i), finish)
