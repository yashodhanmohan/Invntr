# /// script
# requires-python = ">=3.11"
# dependencies = ["numpy==2.3.2"]
# ///
"""Bench instrument: a precompressed (buckled) beam actuated in rotation at its right end, by the
closed-form small-deflection model of Tissot-Daguette, Schneegans, Thalmann and Henein, Mechanism
and Machine Theory 174 (2022) 104874 (CC BY 4.0), Section 3: the beam's projected length is
linearised (x = s l/L), which gives the deflection y(s) = A sin(ks) + B(cos(ks) - 1) + Cs with
kL as the free parameter; boundary conditions fix B and C, the precompression fixes A.

Ends: "pinned_pinned" (output = the left pivot's angle) or "fixed_pinned" (output = the reaction
moment at the clamp). For each precompression Δl the instrument sweeps kL from 0 to the second
mode on one branch and reports the critical points under angle control: the stable state, the
moment limit (largest input moment), the angle limit (largest input angle, where the beam snaps),
and the output's extreme. Optional: a gripper's jaw radius gives its stroke and grip force.

Files: curves.csv (input angle, input moment, output, strain energy, kL; per precompression),
scene.glb (the beam's shapes at the stable state, the moment limit and the angle limit, mm)."""
import csv
import json
import math
import os
import sys

import numpy as np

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
r_out = req.get("jaw_radius_m")
n = int(req.get("points", 20000))
EI = E * b * h ** 3 / 12.0
if not all(0 < d < L for d in dls):
    fail("each precompression must be between 0 and the length")


# --- The model (equation numbers of the paper) ---------------------------------------------------
def pp(kL, dl):
    """Pinned-pinned: A (18), M_in (19), theta_in (20), theta_out (21), energy (22)."""
    A = 2 * L * math.sqrt(dl / L) / math.sqrt(kL ** 2 + kL * math.sin(2 * kL) / 2 + math.cos(2 * kL) - 1)
    M_in = -EI / L * (A / L) * kL ** 2 * math.sin(kL)
    th_in = A / L * (kL * math.cos(kL) - math.sin(kL))
    th_out = A / L * (kL - math.sin(kL))
    U = 0.25 * EI / L * (A / L) ** 2 * kL ** 3 * (kL - math.sin(2 * kL) / 2)
    return A, M_in, th_in, th_out, U


def fp(kL, dl):
    """Fixed-pinned: A (32), M_in (33), M_out (34), theta_in (35), energy (36)."""
    c, s = math.cos(kL), math.sin(kL)
    den = kL ** 4 - kL ** 3 * (2 * s + math.sin(2 * kL) / 2) + 2 * kL ** 2 * (c - math.cos(2 * kL)) - kL * (2 * s - math.sin(2 * kL))
    A = 2 * L * math.sqrt(dl / L) * (1 - c) / math.sqrt(den)
    M_in = EI / L * (A / L) * kL ** 2 * (kL * c - s) / (1 - c)
    M_out = EI / L * (A / L) * kL ** 2 * (kL - s) / (1 - c)
    th_in = A / L * kL * (kL * s - 2 * (1 - c)) / (1 - c)
    U = 0.25 * EI / L * (A / L) ** 2 * (kL / (1 - c)) ** 2 * (
        kL ** 4 - kL ** 3 * (2 * s - math.sin(2 * kL) / 2) - kL ** 2 * (2 * c - 1 - math.cos(2 * kL)) + kL * (2 * s - math.sin(2 * kL)))
    return A, M_in, th_in, M_out, U


def shape(kL, A, dl, m=200):
    """Deflection y(x) on the projected length l = L - dl (Eqs. 17 and 31 with x = s l/L)."""
    s = np.linspace(0, L, m)
    if ends == "pinned_pinned":
        y = A * (np.sin(kL * s / L) - math.sin(kL) * s / L)
    else:
        y = A * (np.sin(kL * s / L) - (kL - math.sin(kL)) / (1 - math.cos(kL)) * (np.cos(kL * s / L) - 1) - kL * s / L)
    return s * (L - dl) / L, y


# kL ranges: the first mode to the second (pinned-pinned pi..2pi, fixed-pinned 4.4934..7.7253).
FIRST = math.pi if ends == "pinned_pinned" else 4.493409457909064
SECOND = 2 * math.pi if ends == "pinned_pinned" else 7.725251836937707
model = pp if ends == "pinned_pinned" else fp

rows, critical, curves = [], {}, []
for dl in dls:
    ks = np.linspace(FIRST, SECOND, n)[:-1]
    vals = np.array([model(k, dl) for k in ks])  # A, M_in, th_in, out, U
    # Orient the branch as the paper's Branch 1: the stable input angle negative. Angle control
    # then raises the input angle until it can rise no more on this branch (the angle limit, where
    # the beam snaps; pinned-pinned passes through zero on the way, fixed-pinned does not); the
    # moment limit is the largest input moment on the way.
    sgn = -1.0 if vals[0, 2] >= 0 else 1.0
    A, M_in, th_in, out, U = vals[:, 0] * sgn, vals[:, 1] * sgn, vals[:, 2] * sgn, vals[:, 3] * sgn, vals[:, 4]
    i_al = int(np.argmax(th_in))
    seg = slice(0, i_al + 1)
    i_ml = int(np.argmax(np.abs(M_in[seg])))
    key = f"dl_{dl * 1000:g}mm".replace(".", "p")
    c = {
        "precompression_mm": dl * 1000,
        "theta_stable_deg": math.degrees(abs(th_in[0])),
        "M_in_lim_Nmm": abs(M_in[i_ml]) * 1000,
        "kL_moment_limit_over_pi": ks[i_ml] / math.pi,
        "theta_in_lim_deg": math.degrees(abs(th_in[i_al])),
        "kL_angle_limit_over_pi": ks[i_al] / math.pi,
        "energy_to_switch_mJ": (U[i_al] - U[0]) * 1000,
        "energy_stable_mJ": U[0] * 1000,
    }
    if ends == "pinned_pinned":
        i_oa = int(np.argmax(np.abs(out[seg])))
        c["theta_out_max_deg"] = math.degrees(abs(out[i_oa]))
        c["kL_output_max_over_pi"] = ks[i_oa] / math.pi
    else:
        c["M_stable_Nmm"] = abs(out[0]) * 1000
        c["M_out_max_Nmm"] = float(np.max(np.abs(out[seg]))) * 1000
    critical[key] = c
    curves.append((dl, ks, th_in, M_in, out, U))
    rows.append((dl, ks[0], A[0], ks[i_ml], A[i_ml], ks[i_al], A[i_al]))

# Normalised coefficients (independent of the beam): value / sqrt(dl/L), moments / (EI/L sqrt(dl/L)).
d0 = dls[0]
r0 = math.sqrt(d0 / L)
c0 = critical[next(iter(critical))]
coeffs = {
    "theta_stable": math.radians(c0["theta_stable_deg"]) / r0,
    "M_in_lim": c0["M_in_lim_Nmm"] / 1000 / (EI / L * r0),
    "theta_in_lim": math.radians(c0["theta_in_lim_deg"]) / r0,
}
if ends == "pinned_pinned":
    coeffs["theta_out_max"] = math.radians(c0["theta_out_max_deg"]) / r0
else:
    coeffs["M_stable"] = c0["M_stable_Nmm"] / 1000 / (EI / L * r0)
    coeffs["M_out_max"] = c0["M_out_max_Nmm"] / 1000 / (EI / L * r0)

os.makedirs("out", exist_ok=True)
with open("out/curves.csv", "w", newline="") as fh:
    w = csv.writer(fh)
    w.writerow(["precompression_mm", "kL", "theta_in_deg", "M_in_Nmm", "output", "energy_mJ"])
    for dl, ks, th_in, M_in, out, U in curves:
        step = max(1, len(ks) // 400)
        for i in range(0, len(ks), step):
            o = math.degrees(out[i]) if ends == "pinned_pinned" else out[i] * 1000
            w.writerow([f"{dl * 1000:g}", f"{ks[i]:.6f}", f"{math.degrees(th_in[i]):.6f}", f"{M_in[i] * 1000:.6f}", f"{o:.6f}", f"{U[i] * 1000:.6f}"])

# The scene: the beam at the stable state, the moment limit and the angle limit, for the largest
# precompression, as strips of the real width; thickness drawn 6x so it can be seen.
dl, k1, A1, kml, Aml, kal, Aal = rows[-1]
scene = Scene(f"buckled beam ({ends.replace('_', '-')})", "mm")
edges = []
colors = {"stable state": (70, 140, 230), "moment limit": (240, 170, 40), "angle limit (snap)": (220, 60, 50)}
for (label, k, A_), z in zip([("stable state", k1, A1), ("moment limit", kml, Aml), ("angle limit (snap)", kal, Aal)], (0.0, 40.0, 80.0)):
    x, y = shape(k, A_, dl)
    bd = Builder()
    for i in range(len(x) - 1):
        p0 = np.array([x[i], y[i], 0.0]) * 1000
        p1 = np.array([x[i + 1], y[i + 1], 0.0]) * 1000
        d = p1 - p0
        ln = np.linalg.norm(d)
        if ln == 0:
            continue
        t = d / ln
        nrm = np.array([-t[1], t[0], 0.0])
        prim, e = box((p0 + p1) / 2 + np.array([0, 0, z]), np.array([t, nrm, [0, 0, 1.0]]), [ln / 2, h * 1000 * 3, b * 1000 / 2], colors[label])
        bd.add(prim)
    bd.into(scene, label, (0.6, 0.35))
    # Pivots at both ends.
    pv = Builder()
    for px in (0.0, (L - dl) * 1000):
        prim, e = box([px, 0.0, z], np.eye(3), [2.0, 2.0, b * 1000 / 2 + 3], (60, 64, 72))
        pv.add(prim)
        edges.append(e)
    pv.into(scene, f"{label} pivots", (0.8, 0.4))
scene.line_set("edges", np.concatenate(edges), (28, 30, 34))
open("out/scene.glb", "wb").write(scene.to_glb())

values = {
    "ends": ends,
    "EI_Nm2": EI,
    "critical": critical,
    "coefficients": coeffs,
    "scene": {"meshes": len(scene.meshes), "triangles": scene.triangles()},
}
if r_out is not None:
    r = float(r_out)
    grip = {}
    for key, c in critical.items():
        if ends == "pinned_pinned":
            grip[key] = {"jaw_stroke_mm": r * 1000 * math.radians(c["theta_stable_deg"]), "actuator_torque_Nmm": c["M_in_lim_Nmm"], "actuator_stroke_deg": c["theta_in_lim_deg"]}
        else:
            grip[key] = {"grip_force_N": c["M_stable_Nmm"] / 1000 / r, "max_grip_force_N": c["M_out_max_Nmm"] / 1000 / r, "actuator_torque_Nmm": c["M_in_lim_Nmm"], "actuator_stroke_deg": c["theta_in_lim_deg"]}
    values["gripper"] = grip
json.dump({"values": values}, open("result.json", "w"))
