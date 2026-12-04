# /// script
# requires-python = ">=3.11"
# dependencies = ["numpy==2.3.2"]
# ///
"""Bench instrument: Euler-Bernoulli beam by finite elements (cubic Hermite)."""
import json
import os

import numpy as np


def fail(error, hint=None):
    json.dump({"error": error, "hint": hint}, open("result.json", "w"))
    raise SystemExit(0)


req = json.load(open("request.json"))["inputs"]
support, load = req["support"], req["load"]
L, E, I, P, w, n = req["length"], req["E"], req["I"], req["P"], req["w"], req["elements"]
if load == "point_end" and support == "simply_supported":
    fail("a point load at the end of a simply supported beam sits on a support and bends nothing",
         "use load \"point_mid\" or \"udl\", or support \"cantilever\"")
if load == "point_mid" and n % 2:
    fail(f"point_mid needs an even number of elements so a node sits at mid-span, got {n}",
         f"use elements={n + 1}")

EI, h = E * I, L / n
ndof = 2 * (n + 1)
K = np.zeros((ndof, ndof))
F = np.zeros(ndof)
ke = EI / h**3 * np.array([[12, 6 * h, -12, 6 * h], [6 * h, 4 * h * h, -6 * h, 2 * h * h],
                           [-12, -6 * h, 12, -6 * h], [6 * h, 2 * h * h, -6 * h, 4 * h * h]])
fe = w * np.array([h / 2, h * h / 12, h / 2, -h * h / 12]) if load == "udl" else np.zeros(4)
for e in range(n):
    d = slice(2 * e, 2 * e + 4)
    K[d, d] += ke
    F[d] += fe
if load == "point_end":
    F[2 * n] += P
elif load == "point_mid":
    F[2 * (n // 2)] += P

fixed = [0, 1] if support == "cantilever" else [0, 2 * n]
free = [i for i in range(ndof) if i not in fixed]
u = np.zeros(ndof)
u[free] = np.linalg.solve(K[np.ix_(free, free)], F[free])

# Nodal bending moments from element end forces (exact at nodes for these load cases).
M = np.zeros(n + 1)
for e in range(n):
    f = ke @ u[2 * e:2 * e + 4] - fe
    if e == 0:
        M[0] = -f[1]
    M[e + 1] = f[3]

x = np.linspace(0, L, n + 1)
defl = u[0::2]
os.makedirs("out", exist_ok=True)
with open("out/deflection.csv", "w") as fh:
    fh.write("x_m,deflection_m\n")
    for xi, di in zip(x, defl):
        fh.write(f"{xi:.6g},{di:.9e}\n")
json.dump({"values": {"max_deflection": float(np.abs(defl).max()), "max_moment": float(np.abs(M).max())}},
          open("result.json", "w"))
