# /// script
# requires-python = ">=3.11"
# dependencies = ["numpy==2.3.2", "scipy==1.16.1"]
# ///
"""Bench instrument: the planar elastica, exact (no small-angle approximation): an inextensible,
initially straight beam whose ends sit a distance l = L - dl apart on the x axis, its right end
pinned and turned to an angle theta_in, its left end pinned (free to turn) or clamped (angle 0).

Unknowns: the beam angle theta(s) at N+1 nodes, the axial force P and the transverse force V.
Equations: EI theta'' = V cos(theta) - P sin(theta) (central differences), the end conditions,
and the end positions (trapezoidal integrals of cos and sin). Newton with a sparse Jacobian;
pseudo-arclength continuation in theta_in follows a branch from the stable state through the
moment limit to the angle limit (the fold where the beam snaps under angle control).

Readings per precompression, named as the buckled_beam instrument names them: the stable angle,
the moment limit, the angle limit, the output's extreme (the left pivot's angle, or the clamp's
moment), strain energies, the axial force at rest. Files: curves.csv, scene.glb (the exact
shapes at the critical states, mm)."""
import csv
import json
import math
import os
import sys

import numpy as np
import scipy.sparse as sp
import scipy.sparse.linalg as spla

sys.path.insert(0, os.path.join(os.environ.get("BENCH_INSTRUMENT_DIR", os.path.dirname(__file__)), "..", "_lib"))
from bench_scene import Builder, Scene, box  # noqa: E402


def fail(error, hint=None):
    json.dump({"error": error, "hint": hint}, open("result.json", "w"))
    raise SystemExit(0)


req = json.load(open("request.json"))["inputs"]
ends = req.get("ends", "pinned_pinned")
if ends not in ("pinned_pinned", "fixed_pinned"):
    fail(f"ends must be pinned_pinned or fixed_pinned, not {ends!r}")
E = float(req.get("E_Pa", 210e9))
b = float(req.get("width_m", 0.025))
h = float(req.get("thickness_m", 0.25e-3))
L = float(req.get("length_m", 0.2))
dls = [float(x) for x in req.get("precompressions_m", [0.003, 0.005, 0.0075])]
N = int(req.get("nodes", 800))
EI = E * b * h ** 3 / 12.0
pinned = ends == "pinned_pinned"
H = 1.0 / N  # step in s/L
w = np.full(N + 1, H)
w[0] = w[-1] = H / 2  # trapezoid weights


def residual(z, theta_in, lam, stable=False):
    """z = [theta_0..theta_N, p, v] (p = -P L^2/EI: negative in compression; v = V L^2/EI); lam = l/L.
    stable: the right end carries no moment (theta'(L) = 0) instead of a prescribed angle."""
    th, p, v = z[:N + 1], z[N + 1], z[N + 2]
    r = np.empty(N + 3)
    s, c = np.sin(th), np.cos(th)
    r[1:N] = (th[2:] - 2 * th[1:-1] + th[:-2]) / H ** 2 - p * s[1:-1] + v * c[1:-1]
    r[0] = (2 * th[1] - 2 * th[0]) / H ** 2 - p * s[0] + v * c[0] if pinned else th[0]
    r[N] = (3 * th[N] - 4 * th[N - 1] + th[N - 2]) / (2 * H) if stable else th[N] - theta_in
    r[N + 1] = w @ c - lam
    r[N + 2] = w @ s
    return r


def jacobian(z, stable=False):
    th, p, v = z[:N + 1], z[N + 1], z[N + 2]
    s, c = np.sin(th), np.cos(th)
    rows, cols, vals = [], [], []
    def put(r, cc, x):
        rows.append(np.atleast_1d(r))
        cols.append(np.atleast_1d(cc))
        vals.append(np.atleast_1d(x).astype(float))
    j = np.arange(1, N)
    put(j, j - 1, np.full(N - 1, 1 / H ** 2))
    put(j, j, -2 / H ** 2 - p * c[1:N] - v * s[1:N])
    put(j, j + 1, np.full(N - 1, 1 / H ** 2))
    put(j, np.full(N - 1, N + 1), -s[1:N])
    put(j, np.full(N - 1, N + 2), c[1:N])
    if pinned:
        put([0, 0, 0, 0], [0, 1, N + 1, N + 2], [-2 / H ** 2 - p * c[0] - v * s[0], 2 / H ** 2, -s[0], c[0]])
    else:
        put(0, 0, 1.0)
    if stable:
        put([N, N, N], [N, N - 1, N - 2], [3 / (2 * H), -4 / (2 * H), 1 / (2 * H)])
    else:
        put(N, N, 1.0)
    k = np.arange(N + 1)
    put(np.full(N + 1, N + 1), k, -w * s)
    put(np.full(N + 1, N + 2), k, w * c)
    return sp.csc_matrix((np.concatenate(vals), (np.concatenate(rows), np.concatenate(cols))), shape=(N + 3, N + 3))


def theta_col(stable):
    """d residual / d theta_in."""
    d = np.zeros(N + 3)
    if not stable:
        d[N] = -1.0
    return d


def newton(z, theta_in, lam, stable=False, maxit=50):
    """Converged when the update is below 1e-13 (relative); the residual's own scale is 1/H^2."""
    for _ in range(maxit):
        dz = spla.spsolve(jacobian(z, stable), residual(z, theta_in, lam, stable))
        z = z - dz
        if np.max(np.abs(dz)) < 1e-13 * max(1.0, np.max(np.abs(z))):
            return z, True
    return z, False


def readings(z):
    """Input moment, output (left angle or clamp moment), strain energy, in SI."""
    th = z[:N + 1]
    d_right = (3 * th[N] - 4 * th[N - 1] + th[N - 2]) / (2 * H)
    d_left = (-3 * th[0] + 4 * th[1] - th[2]) / (2 * H)
    M_in = EI / L * d_right
    out = th[0] if pinned else EI / L * d_left
    dth = np.diff(th) / H
    U = EI / (2 * L) * np.sum(dth ** 2) * H
    return M_in, out, U


def shape(z):
    th = z[:N + 1]
    x = np.concatenate([[0], np.cumsum((np.cos(th[1:]) + np.cos(th[:-1])) / 2 * H)]) * L
    y = np.concatenate([[0], np.cumsum((np.sin(th[1:]) + np.sin(th[:-1])) / 2 * H)]) * L
    return x, y


def trace(dl):
    lam = 1 - dl / L
    sq = math.sqrt(dl / L)
    xi = np.linspace(0, 1, N + 1)
    # A first-mode guess: the small-deflection slope shape, scaled so that dl/L = 1/2 int theta^2.
    if pinned:
        k = math.pi
        g = np.cos(k * xi)
    else:
        k = 4.493409457909064
        g = np.cos(k * xi) + (k - math.sin(k)) / (1 - math.cos(k)) * np.sin(k * xi) - 1
    g = g * math.sqrt(2 * (dl / L) / (0.5 * (w @ (g ** 2)) * 2))
    th0 = g
    p0 = -(k ** 2)
    z = np.concatenate([th0, [p0, 0.0]])
    z, ok = newton(z, 0.0, lam, stable=True)
    if not ok:
        fail(f"no stable state found for dl = {dl}")
    if z[N] > 0:  # orient: stable input angle negative
        z[:N + 1] = -z[:N + 1]
        z[N + 2] = -z[N + 2]
    stable_z = z.copy()
    # Continuation in (z, theta_in).
    u = np.concatenate([z, [z[N]]])
    def F(u):
        return residual(u[:-1], u[-1], lam)
    def JF(u):
        return sp.hstack([jacobian(u[:-1]), sp.csc_matrix(theta_col(False)).T]).tocsc()
    # Pseudo-arclength in a weighted norm: the N+1 node angles count as one quantity (their RMS),
    # the forces in units of their buckling value, theta_in as itself.
    W = np.concatenate([np.full(N + 1, 1.0 / (N + 1)), [1.0 / u[N + 1] ** 2, 1.0 / u[N + 1] ** 2], [1.0]])
    def tangent(u, t_prev):
        A = sp.vstack([JF(u), sp.csr_matrix(W * t_prev)]).tocsc()
        rhs = np.zeros(N + 4)
        rhs[-1] = 1.0
        tt = spla.spsolve(A, rhs)
        return tt / math.sqrt(tt @ (W * tt))
    t = np.zeros(N + 4)
    t[-1] = 1.0
    t = tangent(u, t)
    if t[-1] < 0:
        t = -t
    step, step_max = 0.01 * sq, 0.03 * sq
    path = []
    turned = 0
    for _ in range(5000):
        M_in, out, U = readings(u[:-1])
        path.append((u[-1], M_in, out, U, u[N + 1], u.copy()))
        if len(path) > 3 and path[-1][0] < path[-2][0]:
            turned += 1
            if turned > 6:
                break
        if u[N + 1] > 0:  # the beam goes into tension (p > 0 here): past the compressed branch
            break
        pred = u + step * t
        v_ = pred.copy()
        ok, its = False, 0
        for its in range(1, 25):
            r = np.concatenate([F(v_), [(W * t) @ (v_ - pred)]])
            A = sp.vstack([JF(v_), sp.csr_matrix(W * t)]).tocsc()
            dv = spla.spsolve(A, r)
            v_ = v_ - dv
            if np.max(np.abs(dv)) < 1e-12 * max(1.0, np.max(np.abs(v_))):
                ok = True
                break
        if not ok:
            step /= 2
            if step < 1e-6 * sq:
                break
            continue
        t_new = tangent(v_, t)
        if (W * t_new) @ t < 0:
            t_new = -t_new
        u, t = v_, t_new
        step = min(step * (1.4 if its <= 4 else 0.8), step_max)
    return stable_z, path


critical, curves, shapes = {}, [], []
for dl in dls:
    stable_z, path = trace(dl)
    ths = np.array([p[0] for p in path])
    Ms = np.array([p[1] for p in path])
    outs = np.array([p[2] for p in path])
    Us = np.array([p[3] for p in path])
    i_al = int(np.argmax(ths))
    # Refine the fold: a parabola through the three points around the maximum.
    def peak(x, i):
        if 0 < i < len(x) - 1:
            a, b_, c = x[i - 1], x[i], x[i + 1]
            den = a - 2 * b_ + c
            return b_ - (a - c) ** 2 / (8 * den) if den != 0 else b_
        return x[i]
    # The fold's position between path points: the vertex of the parabola through theta_in at
    # i_al-1, i_al, i_al+1 (offset f in -1..1); any reading at the fold is interpolated there.
    f = 0.0
    if 0 < i_al < len(ths) - 1:
        a_, b_, c_ = ths[i_al - 1], ths[i_al], ths[i_al + 1]
        den = a_ - 2 * b_ + c_
        f = 0.5 * (a_ - c_) / den if den != 0 else 0.0
    def at_fold(q):
        if not 0 < i_al < len(q) - 1:
            return q[i_al]
        a_, b_, c_ = q[i_al - 1], q[i_al], q[i_al + 1]
        return b_ + f * (c_ - a_) / 2 + f * f * (a_ - 2 * b_ + c_) / 2
    def extreme(q):
        """The largest |q| from the stable state to the fold: an interior peak refined by its own
        parabola, or the value at the fold."""
        aq = np.abs(q[:i_al + 1])
        i = int(np.argmax(aq))
        if i >= i_al - 1:
            return max(abs(at_fold(q)), float(aq.max()))
        return abs(peak(np.abs(q), i))
    M0, out0, U0 = readings(stable_z)
    key = f"dl_{dl * 1000:g}mm".replace(".", "p")
    c = {
        "precompression_mm": dl * 1000,
        "theta_stable_deg": math.degrees(abs(stable_z[N])),
        "M_in_lim_Nmm": extreme(Ms) * 1000,
        "theta_in_lim_deg": math.degrees(abs(at_fold(ths))),
        "energy_to_switch_mJ": (at_fold(Us) - U0) * 1000,
        "energy_stable_mJ": U0 * 1000,
        "axial_force_stable_N": -stable_z[N + 1] * EI / L ** 2,
        "p_stable": -stable_z[N + 1],
        "path_points": len(path),
    }
    if pinned:
        c["theta_out_max_deg"] = math.degrees(extreme(outs))
    else:
        c["M_stable_Nmm"] = abs(out0) * 1000
        c["M_out_max_Nmm"] = extreme(outs) * 1000
    i_ml = int(np.argmax(np.abs(Ms[:i_al + 1])))
    critical[key] = c
    curves.append((dl, path))
    shapes.append((dl, stable_z, path[i_ml][5][:-1], path[i_al][5][:-1]))

os.makedirs("out", exist_ok=True)
with open("out/curves.csv", "w", newline="") as fh:
    wr = csv.writer(fh)
    wr.writerow(["precompression_mm", "theta_in_deg", "M_in_Nmm", "output", "energy_mJ", "p"])
    for dl, path in curves:
        for th, M, out, U, p, _ in path:
            o = math.degrees(out) if pinned else out * 1000
            wr.writerow([f"{dl * 1000:g}", f"{math.degrees(th):.6f}", f"{M * 1000:.6f}", f"{o:.6f}", f"{U * 1000:.6f}", f"{-p:.6f}"])

dl, zs, zm, za = shapes[-1]
scene = Scene(f"elastica ({ends.replace('_', '-')})", "mm")
edges = []
colors = {"stable state": (70, 140, 230), "moment limit": (240, 170, 40), "angle limit (snap)": (220, 60, 50)}
for (label, z), zoff in zip([("stable state", zs), ("moment limit", zm), ("angle limit (snap)", za)], (0.0, 40.0, 80.0)):
    x, y = shape(z)
    step = max(1, N // 200)
    bd = Builder()
    for i in range(0, N, step):
        j = min(i + step, N)
        p0 = np.array([x[i], y[i], 0.0]) * 1000
        p1 = np.array([x[j], y[j], 0.0]) * 1000
        d = p1 - p0
        ln = np.linalg.norm(d)
        t_ = d / ln
        nrm = np.array([-t_[1], t_[0], 0.0])
        prim, _ = box((p0 + p1) / 2 + np.array([0, 0, zoff]), np.array([t_, nrm, [0, 0, 1.0]]), [ln / 2, h * 1000 * 3, b * 1000 / 2], colors[label])
        bd.add(prim)
    bd.into(scene, label, (0.6, 0.35))
    pv = Builder()
    for px in (0.0, (L - dl) * 1000):
        prim, e = box([px, 0.0, zoff], np.eye(3), [2.0, 2.0, b * 1000 / 2 + 3], (60, 64, 72))
        pv.add(prim)
        edges.append(e)
    pv.into(scene, f"{label} pivots", (0.8, 0.4))
scene.line_set("edges", np.concatenate(edges), (28, 30, 34))
open("out/scene.glb", "wb").write(scene.to_glb())

json.dump({"values": {"ends": ends, "EI_Nm2": EI, "nodes": N, "critical": critical, "scene": {"meshes": len(scene.meshes), "triangles": scene.triangles()}}}, open("result.json", "w"))
