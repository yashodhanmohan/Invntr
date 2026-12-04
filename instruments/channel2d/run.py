# /// script
# requires-python = ">=3.11"
# dependencies = ["numpy==2.3.2", "matplotlib==3.10.0"]
# ///
"""Bench instrument: 2D incompressible flow by the lattice Boltzmann method (D2Q9, BGK).

Modes:
  cylinder    uniform inflow past a cylinder, periodic sides. Vortex street; Strouhal number
              from the cross-flow velocity at a probe downstream.
  poiseuille  body-force-driven flow between two walls, checked against u_max = g H^2 / (8 nu).

The inlet and outlet treatment follows the well-known Palabos teaching example (see
PROVENANCE.md); the code is written fresh.
"""
import json
import os

import numpy as np

C = np.array([[0, 0], [1, 0], [0, 1], [-1, 0], [0, -1], [1, 1], [-1, 1], [-1, -1], [1, -1]])
W = np.array([4 / 9] + [1 / 9] * 4 + [1 / 36] * 4)
OPP = [0, 3, 4, 1, 2, 7, 8, 5, 6]
RIGHT, LEFT, MID = [1, 5, 8], [3, 6, 7], [0, 2, 4]


def fail(error, hint=None):
    json.dump({"error": error, "hint": hint}, open("result.json", "w"))
    raise SystemExit(0)


def equilibrium(rho, u):
    cu = 3 * np.einsum("qd,dxy->qxy", C, u)
    usq = 1.5 * (u[0] ** 2 + u[1] ** 2)
    return rho * W[:, None, None] * (1 + cu + 0.5 * cu**2 - usq)


def macroscopic(f):
    rho = f.sum(0)
    u = np.einsum("qd,qxy->dxy", C, f) / rho
    return rho, u


def stream(f):
    for q in range(9):
        f[q] = np.roll(f[q], shift=(C[q, 0], C[q, 1]), axis=(0, 1))


def poiseuille(req):
    nx, ny, tau, steps = 4, req["ny"], req["tau"], req["steps"]
    nu = (tau - 0.5) / 3
    H = ny - 2  # bounce-back walls sit halfway between the wall rows and the first fluid rows
    u_target = req["u_lattice"]
    g = 8 * nu * u_target / H**2
    solid = np.zeros((nx, ny), bool)
    solid[:, 0] = solid[:, -1] = True
    f = equilibrium(np.ones((nx, ny)), np.zeros((2, nx, ny)))
    force = 3 * W[:, None, None] * C[:, 0, None, None] * g
    for _ in range(steps):
        rho, u = macroscopic(f)
        fout = f - (f - equilibrium(rho, u)) / tau + force * rho
        fout[:, solid] = f[OPP][:, solid]
        f = fout
        stream(f)
    rho, u = macroscopic(f)
    ux = u[0, 0, 1:-1] + g / 2  # half-step force correction
    y = np.arange(1, ny - 1) - 0.5
    exact = g / (2 * nu) * y * (H - y)
    os.makedirs("out", exist_ok=True)
    with open("out/profile.csv", "w") as fh:
        fh.write("y_cells,u_sim,u_exact\n")
        for yi, a, b in zip(y, ux, exact):
            fh.write(f"{yi:.6g},{a:.9e},{b:.9e}\n")
    u_max, u_ex = float(ux.max()), float(exact.max())
    return {"u_max": u_max, "u_max_exact": u_ex, "rel_error": abs(u_max - u_ex) / u_ex,
            "profile_rms_error": float(np.sqrt(np.mean((ux - exact) ** 2)) / u_ex)}


def cylinder(req):
    import matplotlib
    matplotlib.use("Agg")
    import matplotlib.pyplot as plt

    nx, ny, D, Re, U, steps = req["nx"], req["ny"], req["diameter_cells"], req["Re"], req["u_lattice"], req["steps"]
    nu = U * D / Re
    tau = 3 * nu + 0.5
    if tau < 0.51:
        fail(f"relaxation time tau={tau:.4f} is too close to 0.5; BGK goes unstable",
             f"raise diameter_cells or u_lattice, or lower Re (tau = 3*u*D/Re + 0.5 must exceed 0.51)")
    if nx < 6 * D or ny < 3 * D:
        fail(f"domain {nx}x{ny} is too small for a cylinder of {D} cells",
             f"use nx >= {6 * D} and ny >= {3 * D}")
    cx, cy = nx // 5, ny // 2
    X, Y = np.meshgrid(np.arange(nx), np.arange(ny), indexing="ij")
    solid = (X - cx) ** 2 + (Y - cy) ** 2 < (D / 2) ** 2
    u_in = np.zeros((2, ny))
    u_in[0] = U * (1 + 1e-4 * np.sin(2 * np.pi * np.arange(ny) / (ny - 1)))
    u0 = np.broadcast_to(u_in[:, None, :], (2, nx, ny)).copy()
    f = equilibrium(np.ones((nx, ny)), u0)
    px, py = cx + 3 * D, cy
    probe = np.zeros(steps)
    for t in range(steps):
        f[LEFT, -1, :] = f[LEFT, -2, :]  # outflow: copy left-moving populations
        rho, u = macroscopic(f)
        u[:, 0, :] = u_in  # velocity inlet
        rho[0, :] = (f[MID, 0, :].sum(0) + 2 * f[LEFT, 0, :].sum(0)) / (1 - u[0, 0, :])
        feq = equilibrium(rho, u)
        f[RIGHT, 0, :] = feq[RIGHT, 0, :] + f[[3, 7, 6], 0, :] - feq[[3, 7, 6], 0, :]
        fout = f - (f - feq) / tau
        fout[:, solid] = f[OPP][:, solid]
        f = fout
        stream(f)
        probe[t] = u[1, px, py]
        if t % 1000 == 0 and not np.isfinite(probe[t]):
            fail(f"the flow blew up at step {t}", "lower u_lattice (keep it under 0.1) or Re")

    # Shedding frequency from upward zero crossings over the last third of the run, after the
    # wake has settled (at Re 100 the amplitude saturates around step 12 000 of 20 000).
    tail = probe[2 * steps // 3:]
    s = tail - tail.mean()
    up = np.where((s[:-1] < 0) & (s[1:] >= 0))[0]
    crossings = up + s[up] / (s[up] - s[up + 1])  # linear interpolation inside the step
    amp = float(np.abs(s).max())
    if len(crossings) < 3 or amp < 1e-3 * U:
        strouhal, periods = None, 0
    else:
        period = float(np.mean(np.diff(crossings)))
        strouhal, periods = D / (period * U), len(crossings) - 1

    rho, u = macroscopic(f)
    vort = np.gradient(u[1], axis=0) - np.gradient(u[0], axis=1)
    vort[solid] = np.nan
    os.makedirs("out", exist_ok=True)
    fig, ax = plt.subplots(figsize=(10, 10 * ny / nx + 0.6), dpi=100)
    lim = 0.6 * U / D * 4
    ax.imshow(vort.T, origin="lower", cmap="RdBu_r", vmin=-lim, vmax=lim, interpolation="nearest")
    ax.set_title(f"Vorticity, Re={Re:g}, step {steps}" + (f", St={strouhal:.3f}" if strouhal else ""))
    ax.set_axis_off()
    fig.tight_layout()
    fig.savefig("out/vorticity.png", metadata={"Software": None})
    scene3d(vort, solid, cx, cy, D, Re, U)
    with open("out/probe.csv", "w") as fh:
        fh.write("step,uy_over_U\n")
        for t in range(0, steps, 10):
            fh.write(f"{t},{probe[t] / U:.6e}\n")
    return {"strouhal": strouhal, "shedding_periods": periods, "probe_amplitude_over_U": amp / U,
            "tau": tau, "nu_lattice": nu, "mass_ratio": float(rho[~solid].mean())}


def scene3d(vort, solid, cx, cy, D, Re, U):
    """The flow as a 3D surface (scene.glb): vorticity is the height and the colour, so each vortex
    stands up as a hill or a pit; the cylinder is a post. Units: lattice cells."""
    import os
    import sys
    sys.path.insert(0, os.path.join(os.environ.get("BENCH_INSTRUMENT_DIR", os.path.dirname(__file__)), "..", "_lib"))
    from bench_scene import Builder, Scene, band_color, cylinder

    w = np.nan_to_num(vort, nan=0.0)
    step = 2
    w = w[::step, ::step]
    nx, ny = w.shape
    lim = float(np.percentile(np.abs(w), 99.5)) or 1.0
    height = 0.12 * vort.shape[0]  # hills up to 12 % of the channel length
    X, Y = np.meshgrid(np.arange(nx) * step, np.arange(ny) * step, indexing="ij")
    Z = np.clip(w / lim, -1, 1) * height * 0.5
    pos = np.stack([X, Z, -Y], -1).reshape(-1, 3).astype(np.float32)  # y up = vorticity, the channel on the ground
    t = (np.clip(w / lim, -1, 1) + 1) / 2
    col = np.array([band_color(v, 16) for v in t.reshape(-1)], dtype=np.uint8)
    # Normals from the height field's gradient.
    gx, gy = np.gradient(Z, step, step)
    nrm = np.stack([-gx, np.ones_like(Z), gy], -1).reshape(-1, 3)
    nrm /= np.linalg.norm(nrm, axis=1, keepdims=True)
    idx = []
    for i in range(nx - 1):
        a = i * ny + np.arange(ny - 1)
        b = a + ny
        idx.append(np.stack([a, a + 1, b, b, a + 1, b + 1], 1).reshape(-1))
    sc = Scene(f"vortex street, Re {Re:g}", "lattice cells")
    sc.mesh("vorticity", pos, nrm, col, np.concatenate(idx))
    post = Builder()
    post.add(cylinder([cx, -height * 0.6, -cy], [cx, height * 0.6, -cy], D / 2, (90, 92, 98), 32))
    post.into(sc, "cylinder")
    sc.legend = {"title": "vorticity", "unit": "1/step", "min": -lim, "max": lim, "bands": 16}
    open("out/scene.glb", "wb").write(sc.to_glb())


req = json.load(open("request.json"))["inputs"]
values = poiseuille(req) if req["mode"] == "poiseuille" else cylinder(req)
json.dump({"values": values}, open("result.json", "w"))
