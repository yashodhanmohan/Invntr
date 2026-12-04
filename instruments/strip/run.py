# /// script
# requires-python = ">=3.11"
# dependencies = ["numpy==2.3.2", "scipy==1.16.1"]
# ///
"""Bench instrument: a precompressed strip clamped at both ends at given angles, pushed sideways
at a point (the exact planar elastica; no small-angle approximation; inextensible).

The ends sit on the x axis a distance l = L(1 - dl/L) apart; the strip leaves the left clamp at
angle theta_left and enters the right clamp at angle theta_right (degrees, counterclockwise from
the line through the ends). Shortcuts: config "bidirectional" sets theta_left = alpha + beta,
theta_right = alpha - beta (the ends parallel when beta = 0: exterior alternate angles);
"unidirectional" sets theta_left = alpha + beta, theta_right = -(alpha - beta) (both ends tilted
toward the same side, like an arch).

The point at s = load_at * L is moved sideways (displacement control) and the force it takes is
followed by pseudo-arclength continuation in both directions from a starting state. Resting states
are where that force is zero: their deflection, energy and stiffness (stable when the stiffness is
positive). An inextensible strip's shape depends only on dl/L and the angles, so every reading is
dimensionless: deflection d/L, force F L^2/EI, energy U L/EI, stiffness k L^3/EI. Given EI, L and
a mass, stiffnesses become natural frequencies.

Files: curves.csv (d/L, F L^2/EI, U L/EI per case), scene.glb (the resting shapes, in units of L)."""
import csv
import json
import math
import os
import sys

import numpy as np
import scipy.sparse as sp
import scipy.sparse.linalg as spla
from scipy.interpolate import CubicSpline

sys.path.insert(0, os.path.join(os.environ.get("BENCH_INSTRUMENT_DIR", os.path.dirname(__file__)), "..", "_lib"))
from bench_scene import Builder, Scene, box  # noqa: E402


def fail(error, hint=None):
    json.dump({"error": error, "hint": hint}, open("result.json", "w"))
    raise SystemExit(0)


req = json.load(open("request.json"))["inputs"]
config = req.get("config", "bidirectional")
alpha = float(req.get("alpha_deg", 5.0))
beta = float(req.get("beta_deg", 0.0))
if config == "bidirectional":
    tl, tr = alpha + beta, alpha - beta
elif config == "unidirectional":
    tl, tr = alpha + beta, -(alpha - beta)
elif config == "angles":
    tl, tr = float(req.get("theta_left_deg", 0.0)), float(req.get("theta_right_deg", 0.0))
else:
    fail(f"config must be bidirectional, unidirectional or angles, not {config!r}")
# A tiny parallel tilt of both clamps (default 0.01 deg): a perfectly symmetric strip pushed at its
# exact middle cannot leave the symmetric path for the asymmetric one a real strip takes; this lets
# it, and keeps the 180-degree symmetry of parallel ends (so it cannot bias a symmetry test).
eps = float(req.get("imperfection_deg", 0.01))
TL, TR = math.radians(tl + eps), math.radians(tr + eps)
deltas = [float(x) for x in req.get("precompressions", [0.01])]  # dl/L
load_at = float(req.get("load_at", 0.5))
# How far the force-deflection path runs past the outermost resting states: a fraction of the
# rest deflection (default 0.5), or an absolute d/L.
margin_rel = float(req.get("margin", 0.5))
margin_abs = req.get("margin_d_over_L")
margin_abs = float(margin_abs) if margin_abs is not None else None
force_cap = req.get("force_cap")
force_cap = float(force_cap) if force_cap is not None else None
N = int(req.get("nodes", 400))
N -= N % 2
EI = req.get("EI_Nm2")
Lm = req.get("length_m")
mass = req.get("mass_kg")
E_mod = req.get("E_Pa")
thick = req.get("thickness_m")
width = req.get("width_m")
if EI is None and E_mod and thick and width:
    EI = float(E_mod) * float(width) * float(thick) ** 3 / 12.0
if not margin_rel > 0 or (margin_abs is not None and not margin_abs > 0):
    fail("margin (a fraction of the rest deflection) and margin_d_over_L must be positive", "e.g. margin=0.5")
if not all(0 < d < 0.5 for d in deltas):
    fail("each precompression dl/L must be between 0 and 0.5")
H = 1.0 / N
w = np.full(N + 1, H)
w[0] = w[-1] = H / 2
jc = int(round(load_at * N))
if not 0 < jc < N:
    fail("load_at must be inside the strip")
wc = np.zeros(N + 1)  # trapezoid weights for y at the loaded point
wc[:jc + 1] = H
wc[0] = wc[jc] = H / 2
# The shear jumps by f at the loaded node: v on the left, v - f on the right, the mean at the node.
side = np.zeros(N + 1)
side[jc + 1:] = 1.0
side[jc] = 0.5


def residual(z, d, lam):
    """z = [theta_0..theta_N, p, v, f]; p = -P L^2/EI (negative in compression), v and f the
    transverse reaction and the point force in units of EI/L^2."""
    th, p, v, f = z[:N + 1], z[N + 1], z[N + 2], z[N + 3]
    s, c = np.sin(th), np.cos(th)
    vv = v - f * side
    r = np.empty(N + 4)
    r[0] = th[0] - TL
    r[1:N] = (th[2:] - 2 * th[1:-1] + th[:-2]) / H ** 2 - p * s[1:-1] + vv[1:-1] * c[1:-1]
    r[N] = th[N] - TR
    r[N + 1] = w @ c - lam
    r[N + 2] = w @ s
    r[N + 3] = wc @ s - d
    return r


def jac(z):
    th, p, v, f = z[:N + 1], z[N + 1], z[N + 2], z[N + 3]
    s, c = np.sin(th), np.cos(th)
    vv = v - f * side
    j = np.arange(1, N)
    rows = [np.array([0]), j, j, j, j, j, j, np.array([N]), np.full(N + 1, N + 1), np.full(N + 1, N + 2), np.full(N + 1, N + 3)]
    cols = [np.array([0]), j - 1, j, j + 1, np.full(N - 1, N + 1), np.full(N - 1, N + 2), np.full(N - 1, N + 3), np.array([N]), np.arange(N + 1), np.arange(N + 1), np.arange(N + 1)]
    vals = [np.array([1.0]), np.full(N - 1, 1 / H ** 2), -2 / H ** 2 - p * c[1:N] - vv[1:N] * s[1:N], np.full(N - 1, 1 / H ** 2),
            -s[1:N], c[1:N], -side[1:N] * c[1:N], np.array([1.0]), -w * s, w * c, wc * c]
    A = sp.csc_matrix((np.concatenate(vals), (np.concatenate(rows), np.concatenate(cols))), shape=(N + 4, N + 4))
    dd = np.zeros(N + 4)
    dd[N + 3] = -1.0
    return A, dd


def energy(z):
    dth = np.diff(z[:N + 1]) / H
    return 0.5 * np.sum(dth ** 2) * H  # U L / EI


def solve_at(z, d, lam):
    best = math.inf
    for _ in range(60):
        A, _ = jac(z)
        dz = spla.spsolve(A, residual(z, d, lam))
        z = z - dz
        if np.max(np.abs(dz)) < 1e-11 * max(1.0, np.max(np.abs(z))):
            return z, True
        best = float(np.max(np.abs(dz)))
    # Round-off can keep the last Newton steps from shrinking below the tolerance (seen at the
    # lower state of a nearly flat strip): accept when the last step stalled at round-off level.
    print(f"solve_at: stalled at |dz| {best:.3g}", file=sys.stderr)
    return z, bool(best < 1e-9 * max(1.0, np.max(np.abs(z))))


P_CAP = 4 * (8.99 * math.pi) ** 2  # |axial force| L^2/EI past which a branch is stopped


def branch(u0, direction, lam, dmax, stop_at=None, f_cap=None):
    """Continuation in u = [z, d] from u0, d moving in `direction` first, until d passes stop_at
    (or |d| > dmax). Returns (path, end): end says why the branch stopped, and a fold (d turning
    back) ends it, since a spring under displacement control needs one force per deflection."""
    # Step length in a weighted norm, each part in its natural size: the node angles by the end
    # angles and the buckled slope, forces by the third clamped mode's load (~(8.99 pi)^2 ... ~800),
    # the deflection by its range.
    ang = max(math.sqrt(4 * (1 - lam)), abs(TL), abs(TR), 1e-3)
    fsc = 800.0
    W = np.concatenate([np.full(N + 1, 1.0 / ((N + 1) * ang ** 2)), [1 / fsc ** 2] * 3, [1.0 / dmax ** 2]])

    def J(u):
        A, dd = jac(u[:-1])
        return sp.hstack([A, sp.csc_matrix(dd).T]).tocsc()

    def tangent(u, t_prev):
        M = sp.vstack([J(u), sp.csr_matrix(W * t_prev)]).tocsc()
        rhs = np.zeros(N + 5)
        rhs[-1] = 1.0
        t = spla.spsolve(M, rhs)
        return t / math.sqrt(t @ (W * t))

    t = np.zeros(N + 5)
    t[-1] = direction
    t = tangent(u0, t)
    if t[-1] * direction < 0:
        t = -t
    u, step, step_max = u0.copy(), 0.005, 0.01
    path = [u.copy()]
    end = {"reason": "step limit (4000 steps)"}
    for _ in range(4000):
        if abs(u[-1]) > dmax:
            end = {"reason": "deflection limit"}
            break
        if stop_at is not None and len(path) > 2 and (u[-1] - stop_at) * direction >= 0:
            end = {"reason": "margin reached"}
            break
        if f_cap is not None and abs(u[N + 3]) > f_cap:
            end = {"reason": "force cap reached"}
            break
        if abs(u[N + 1]) > P_CAP:
            # Climbing into high modes (compression) or pulled nearly straight (tension): an
            # inextensible strip cannot go much further; a real one starts to stretch.
            end = {"reason": "nearly taut: tension above the cap" if u[N + 1] > 0 else "axial compression above the cap"}
            break
        pred = u + step * t
        v = pred.copy()
        ok, its = False, 0
        for its in range(1, 25):
            r = np.concatenate([residual(v[:-1], v[-1], lam), [(W * t) @ (v - pred)]])
            M = sp.vstack([J(v), sp.csr_matrix(W * t)]).tocsc()
            dv = spla.spsolve(M, r)
            v = v - dv
            if np.max(np.abs(dv)) < 1e-12 * max(1.0, np.max(np.abs(v))):
                ok = True
                break
        if not ok:
            step /= 2
            if step < 1e-7:
                end = {"reason": "continuation failed (step too small)"}
                break
            continue
        if (v[-1] - u[-1]) * direction <= 0:
            # The deflection turned back. Retry with shorter steps first (a corrector can jump
            # to a nearby branch); only a turn that survives short steps is a fold.
            if step > 1e-5:
                step /= 4
                continue
            end = {"reason": "fold: the deflection turns back here"}
            break
        tn = tangent(v, t)
        if (W * tn) @ t < 0:
            tn = -tn
        u, t = v, tn
        path.append(u.copy())
        step = min(step * (1.4 if its <= 4 else 0.8), step_max)
    end["d_over_L"] = float(u[-1])
    end["force"] = float(u[N + 3])
    end["axial_force"] = float(-u[N + 1])
    return path, end


def stability(z):
    """The second variation of the energy at a resting state z (f = 0), ends clamped and the end
    shortening held: the Hessian of the Lagrangian 1/2 int theta'^2 + multipliers x (closure) on
    the angle perturbations eta with eta(0) = eta(1) = 0 that keep both closure conditions
    (int sin(theta) eta = int cos(theta) eta = 0). The discrete energy's gradient is -H times the
    interior residual, so its Hessian is -H times the interior block of jac(); the closure
    gradients are jac()'s rows N+1 and N+2. Eigenvalues are of delta^2 U / int eta^2 ds (L = 1).
    Stable when the smallest is positive (Maddocks 1987: the constrained second variation)."""
    A, _ = jac(z)
    A = A.toarray()
    idx = np.arange(1, N)
    K = -H * A[np.ix_(idx, idx)]
    K = 0.5 * (K + K.T)
    G = A[np.ix_([N + 1, N + 2], idx)]
    Q, _ = np.linalg.qr(G.T, mode="complete")
    Z = Q[:, 2:]
    ev = np.linalg.eigvalsh(Z.T @ K @ Z / H)
    scale = max(1.0, abs(float(z[N + 1])))
    neg = int(np.sum(ev < -1e-8 * scale))
    return float(ev[0]), neg, [float(x) for x in ev[:3]]


def inflections(z):
    """Points where the curvature changes sign (away from tiny values): the shape's wave count."""
    cv = np.diff(z[:N + 1]) / H
    big = np.abs(cv) > 1e-3 * max(np.max(np.abs(cv)), 1e-12)
    sg = np.sign(cv[big])
    return int(np.sum(sg[1:] != sg[:-1]))


def guess(delta, sign, shape):
    """Starting shapes: the end angles (linear, closed), plus a buckling mode sized to the
    precompression: shape 1 = the first clamped mode (up for sign +1, down for -1), shape 2 = the
    first antisymmetric mode (the S-shaped saddle between them)."""
    xi = np.linspace(0, 1, N + 1)
    lin = TL * (1 - xi) + TR * xi
    lin = lin - (TL + TR) / 2 * (math.pi / 2) * np.sin(math.pi * xi)
    if shape == 1:
        m = np.sin(2 * math.pi * xi)
    else:
        k = 8.986818916
        m = np.cos(k * xi) - math.cos(k / 2) + 0 * xi  # slope of the antisymmetric mode, made to close below
        m = np.sin(k * (xi - 0.5)) / k * 0 + (np.cos(k * (xi - 0.5)) - math.cos(k / 2))
    a2, a1, a0 = 0.5 * (w @ m ** 2), w @ (lin * m), 0.5 * (w @ lin ** 2) - delta
    disc = a1 ** 2 - 4 * a2 * a0
    roots = sorted([(-a1 - math.sqrt(disc)) / (2 * a2), (-a1 + math.sqrt(disc)) / (2 * a2)]) if disc > 0 else [0.0, 0.0]
    cm = roots[1] if sign > 0 else roots[0]
    th = lin + cm * m
    p0 = -(4 * math.pi ** 2) if shape == 1 else -(8.986818916 ** 2)
    return np.concatenate([th, [p0, 0.0, 0.0]])


def case(delta):
    lam = 1 - delta
    rise = (2 / math.pi) * math.sqrt(delta) + abs(TL) + abs(TR)
    found = []
    for sign, shape in ((+1, 1), (-1, 1), (+1, 2)):
        z, ok = solve_at_rest(guess(delta, sign, shape), lam)
        if not ok:
            continue
        dd = float(wc @ np.sin(z[:N + 1]))
        if any(abs(dd - f_["d"]) < 1e-6 * max(1.0, rise) and abs(energy(z) - f_["U"]) < 1e-9 for f_ in found):
            continue
        found.append({"d": dd, "U": energy(z), "z": z, "mode": shape})
    states = []
    for f_ in sorted(found, key=lambda f_: f_["d"]):
        z, dd = f_["z"], f_["d"]
        hd = 1e-7
        zp, okp = solve_at(z.copy(), dd + hd, lam)
        zm, okm = solve_at(z.copy(), dd - hd, lam)
        k = (zp[N + 3] - zm[N + 3]) / (2 * hd) if okp and okm else float("nan")
        # Stable: the second variation of the energy is positive (ends clamped, end shortening
        # held, no load). The old test (a first-mode guess that resists the push) is kept beside it.
        ev, neg, ev3 = stability(z)
        stable = bool(ev > 0 and neg == 0)
        old = bool(f_["mode"] == 1 and k > 0)
        # Curvature (theta' in 1/L): its largest value at rest, and how fast the largest change
        # grows as the pushed point moves (for the alternating stress of a vibration).
        curv = np.gradient(z[:N + 1], H)
        dcurv = (np.gradient(zp[:N + 1], H) - np.gradient(zm[:N + 1], H)) / (2 * hd) if okp and okm else np.full(N + 1, np.nan)
        states.append({"d_over_L": dd, "energy": f_["U"], "stiffness": float(k), "stable": stable, "axial_force": float(-z[N + 1]),
                       "max_curvature": float(np.max(np.abs(curv))), "curvature_per_deflection": float(np.max(np.abs(dcurv))),
                       "stability_eigenvalue": ev, "unstable_directions": neg, "lowest_eigenvalues": ev3,
                       "push_stiffness_positive": bool(k > 0), "stable_by_old_test": old, "inflections": inflections(z),
                       "slope_at_load_deg": math.degrees(float(z[jc])),
                       "found_from": "first-mode guess" if f_["mode"] == 1 else "antisymmetric (S) guess", "_z": z})
    stable = [s_ for s_ in states if s_["stable"]]
    c = {
        "precompression": delta,
        "theta_left_deg": tl,
        "theta_right_deg": tr,
        "states": None,
        "stable_count": len(stable),
        "bistable": len(stable) >= 2,
        "push_up_snap_force": None,
        "push_down_snap_force": None,
        "path_points": 0,
    }
    disagree = [i for i, s_ in enumerate(states) if s_["stable"] != s_["stable_by_old_test"]]
    if disagree:
        c["stability_tests_disagree_on_states"] = disagree
    # The force-deflection path: continuous along one branch, from margin below the lowest stable
    # state, through every stable state, to margin above the highest.
    dmax = 1.6 * rise  # also the step weight on d (as before 0.3.0); the taut limit is below it
    ends = {}
    path = []
    if stable:
        lo, hi = stable[0], stable[-1]
        m_lo = margin_abs if margin_abs is not None else margin_rel * max(abs(lo["d_over_L"]), 1e-6)
        m_hi = margin_abs if margin_abs is not None else margin_rel * max(abs(hi["d_over_L"]), 1e-6)
        c["margin_d_over_L"] = [m_lo, m_hi]
        u0 = np.concatenate([lo["_z"], [lo["d_over_L"]]])
        # Pulled toward straight, the force climbs without bound: stop at a cap (by default 5 times
        # the force a linear spring of the rest stiffness gives at the margin).
        cap_lo = force_cap if force_cap is not None else 5 * abs(lo["stiffness"]) * m_lo
        cap_hi = force_cap if force_cap is not None else 5 * abs(hi["stiffness"]) * m_hi
        c["force_cap"] = [cap_lo, cap_hi]
        down, end_dn = branch(u0, -1.0, lam, dmax, stop_at=lo["d_over_L"] - m_lo, f_cap=cap_lo)
        up, end_up = branch(u0, +1.0, lam, dmax, stop_at=hi["d_over_L"] + m_hi, f_cap=cap_hi)
        path = down[::-1] + up[1:]
        ends = {"below": end_dn, "above": end_up}
    ds = fs = us = np.array([])
    if path:
        ds = np.array([p_[-1] for p_ in path])
        fs = np.array([p_[N + 3] for p_ in path])
        us = np.array([energy(p_[:-1]) for p_ in path])
    c["path_points"] = len(path)
    if path:
        # Which stable states the path passes (the force crosses zero at their deflection).
        on = []
        for i, s_ in enumerate(states):
            if s_["stable"] and ds[0] - 1e-12 <= s_["d_over_L"] <= ds[-1] + 1e-12:
                on.append(i)
        cv = {"from_d_over_L": float(ds[0]), "to_d_over_L": float(ds[-1]), "points": len(path),
              "end_below": ends["below"], "end_above": ends["above"], "stable_states_on_path": on}
        lo, hi = stable[0], stable[-1]
        cv["beyond_lower_state_d_over_L"] = float(lo["d_over_L"] - ds[0])
        cv["beyond_upper_state_d_over_L"] = float(ds[-1] - hi["d_over_L"])
        cv["reaches_margin_below"] = ends["below"]["reason"] == "margin reached"
        cv["reaches_margin_above"] = ends["above"]["reason"] == "margin reached"
        reached_hi = ds[-1] >= hi["d_over_L"] - 1e-12
        cv["reaches_upper_state"] = bool(reached_hi)
        # Checks on the curve itself. Energy: U(d) - U(d0) = int F dd (virtual work; the end
        # shortening is held, so the axial force does no work), integrating a cubic spline
        # through the force column (as dynamics does).
        integ = CubicSpline(ds, fs, bc_type="not-a-knot").antiderivative()(ds)
        integ = integ - integ[0]
        spanU = max(float(np.max(us) - np.min(us)), 1e-300)
        cv["energy_vs_force_integral"] = float(np.max(np.abs(us - us[0] - integ)) / spanU)
        # Oddness: F(-d) = -F(d) for a strip symmetric about its plane or about its middle point
        # (parallel ends) pushed at its middle; meaningless otherwise.
        a = min(-ds[0], ds[-1])
        if a > 0:
            g = np.linspace(0, a, 201)
            Fp, Fm = np.interp(g, ds, fs), np.interp(-g, ds, fs)
            cv["oddness_mismatch"] = float(np.max(np.abs(Fp + Fm)) / max(float(np.max(np.abs(fs))), 1e-300))
        else:
            cv["oddness_mismatch"] = None
        c["curve"] = cv
        # Flat copies for the window's tables (they look cells up by plain key).
        c["curve_from_d_over_L"], c["curve_to_d_over_L"] = cv["from_d_over_L"], cv["to_d_over_L"]
        c["curve_end_below"], c["curve_end_above"] = ends["below"]["reason"], ends["above"]["reason"]
    others = [s_ for s_ in states if not s_["stable"]]
    if len(stable) >= 2:
        lo, hi = stable[0], stable[-1]
        c["lower_state_d_over_L"] = lo["d_over_L"]
        c["upper_state_d_over_L"] = hi["d_over_L"]
        c["energy_difference"] = hi["energy"] - lo["energy"]
        c["stiffness_ratio_upper_to_lower"] = hi["stiffness"] / lo["stiffness"]
        inside = (ds > lo["d_over_L"]) & (ds < hi["d_over_L"])
        covers = bool(path) and ds[0] <= lo["d_over_L"] + 1e-12 and ds[-1] >= hi["d_over_L"] - 1e-12
        if not covers:
            c["path_barrier_note"] = ("the pushed path does not reach from the lower to the upper state (see curve.end_below and curve.end_above): "
                                      "no snap forces, path saddle or path barrier")
        if inside.any() and covers:
            c["push_up_snap_force"] = float(fs[inside].max())
            c["push_down_snap_force"] = float(fs[inside].min())
            # The barrier along the pushed path: its energy peaks where the force crosses zero
            # (dU/dd = F), which is itself a resting state of the free strip. Refine it exactly.
            ii = np.where(inside)[0]
            k_top = int(ii[np.argmax(us[ii])])
            c["curve_energy_peak_above_lower"] = float(us[k_top] - lo["energy"])
            c["curve_energy_peak_above_upper"] = float(us[k_top] - hi["energy"])
            zt, okt = solve_at_rest(path[k_top][:-1].copy(), lam)
            top = None
            if okt:
                dt_ = float(wc @ np.sin(zt[:N + 1]))
                ev_, neg_, _ = stability(zt)
                # It must lie strictly between the two states and be unstable, or it is not the top.
                if not (lo["d_over_L"] + 1e-9 < dt_ < hi["d_over_L"] - 1e-9 and neg_ >= 1):
                    okt = False
                    c["path_barrier_note"] = (f"the refined top of the path (d/L {dt_:.4g}, {neg_} unstable directions) is not a saddle between the states: "
                                              "the barrier is the curve's own energy peak, unrefined")
            if okt:
                dt = float(wc @ np.sin(zt[:N + 1]))
                ev, neg, ev3 = stability(zt)
                top = {"d_over_L": dt, "energy": energy(zt), "axial_force": float(-zt[N + 1]), "stability_eigenvalue": ev,
                       "unstable_directions": neg, "lowest_eigenvalues": ev3, "inflections": inflections(zt),
                       "slope_at_load_deg": math.degrees(float(zt[jc])),
                       "refined_from_path_point_at_d_over_L": float(ds[k_top])}
                same = None
                for i, s_ in enumerate(states):
                    if abs(s_["d_over_L"] - dt) < 1e-6 and np.max(np.abs(s_["_z"][:N + 1] - zt[:N + 1])) < 1e-5:
                        same = i
                top["same_as_state"] = same
                c["path_saddle"] = top
                Ut = top["energy"]
            else:
                Ut = float(us[k_top])
                c["path_saddle"] = None
            c["path_barrier_from_lower"] = Ut - lo["energy"]
            c["path_barrier_from_upper"] = Ut - hi["energy"]
            # The old names now mean the path barrier (they meant the S-shaped state's energy
            # before 0.3.0; that is now other_state_energy_above_lower).
            c["energy_barrier_from_lower"] = c["path_barrier_from_lower"]
            c["energy_barrier_from_upper"] = c["path_barrier_from_upper"]
        for i, s_ in enumerate(states):
            s_["energy_above_lower"] = s_["energy"] - lo["energy"]
        off = [s_ for i, s_ in enumerate(states) if not s_["stable"] and (c.get("path_saddle") or {}).get("same_as_state") != i]
        if off:
            c["other_state_energy_above_lower"] = max(s_["energy"] for s_ in off) - lo["energy"]
        c["pushed_path_passes_s_state"] = None
        s_states = [i for i, s_ in enumerate(states) if s_["found_from"].startswith("antisymmetric")]
        if s_states and c.get("path_saddle") is not None:
            c["pushed_path_passes_s_state"] = c["path_saddle"]["same_as_state"] in s_states
        # Symmetry about the plane: the two states mirror each other (d, energy, stiffness).
        c["symmetry_mismatch"] = max(abs(hi["d_over_L"] + lo["d_over_L"]) / max(abs(hi["d_over_L"]), abs(lo["d_over_L"])),
                                     abs(hi["energy"] - lo["energy"]) / max(hi["energy"], lo["energy"]),
                                     abs(hi["stiffness"] - lo["stiffness"]) / max(abs(hi["stiffness"]), abs(lo["stiffness"])))
    elif len(stable) == 1:
        c["only_state_d_over_L"] = stable[0]["d_over_L"]
        c["symmetry_mismatch"] = 1.0
    c["states"] = [{k: v for k, v in s_.items() if k != "_z"} for s_ in states]
    if EI and Lm:
        EIf, Lf = float(EI), float(Lm)
        fN, uJ = EIf / Lf ** 2, EIf / Lf
        for s_ in c["states"] + ([c["path_saddle"]] if c.get("path_saddle") else []):
            s_["deflection_mm"] = s_["d_over_L"] * Lf * 1000
            s_["axial_force_N"] = s_["axial_force"] * fN
        for s_ in c["states"]:
            s_["stiffness_N_per_m"] = s_["stiffness"] * EIf / Lf ** 3
            if mass and s_["stiffness"] > 0:
                s_["natural_frequency_Hz"] = math.sqrt(s_["stiffness_N_per_m"] / float(mass)) / (2 * math.pi)
            if E_mod and thick:
                # Bending stress = E (t/2) curvature; curvature = theta'/L.
                half = float(E_mod) * float(thick) / 2
                s_["max_stress_MPa"] = half * s_["max_curvature"] / Lf / 1e6
                s_["stress_per_mm_MPa"] = half * s_["curvature_per_deflection"] / Lf / (Lf * 1000) / 1e6
        if c.get("push_up_snap_force") is not None:
            c["snap_up_force_N"] = c["push_up_snap_force"] * fN
            c["snap_down_force_N"] = c["push_down_snap_force"] * fN
        for k_ in ("path_barrier_from_lower", "path_barrier_from_upper", "other_state_energy_above_lower", "curve_energy_peak_above_lower"):
            if c.get(k_) is not None:
                c[k_ + "_mJ"] = c[k_] * uJ * 1000
        if c.get("path_barrier_from_lower") is not None:
            c["energy_barrier_mJ"] = c["path_barrier_from_lower_mJ"]
        if "curve" in c:
            cv = c["curve"]
            cv["from_m"], cv["to_m"] = cv["from_d_over_L"] * Lf, cv["to_d_over_L"] * Lf
            cv["beyond_lower_state_mm"] = cv["beyond_lower_state_d_over_L"] * Lf * 1000
            cv["beyond_upper_state_mm"] = cv["beyond_upper_state_d_over_L"] * Lf * 1000
            c["curve_beyond_lower_state_mm"], c["curve_beyond_upper_state_mm"] = cv["beyond_lower_state_mm"], cv["beyond_upper_state_mm"]
            for e_ in (cv["end_below"], cv["end_above"]):
                e_["deflection_mm"] = e_["d_over_L"] * Lf * 1000
                e_["force_N"] = e_["force"] * fN
        st_ = [s_ for s_ in c["states"] if s_["stable"]]
        if st_:
            c["stable_stiffness_N_per_m"] = st_[-1]["stiffness_N_per_m"]
            if "natural_frequency_Hz" in st_[-1]:
                c["natural_frequency_Hz"] = st_[-1]["natural_frequency_Hz"]
            if "max_stress_MPa" in st_[-1]:
                c["rest_stress_MPa"] = max(x["max_stress_MPa"] for x in st_)
                c["stress_per_mm_MPa"] = max(x["stress_per_mm_MPa"] for x in st_)
    c["min_stability_eigenvalue_of_stable_states"] = min((s_["stability_eigenvalue"] for s_ in c["states"] if s_["stable"]), default=None)
    return c, (ds, fs, us), [s_["_z"] for s_ in states if s_["stable"]]


def solve_at_rest(z, lam):
    """Newton with the force fixed at zero (d free): an exact resting state near z."""
    def res(y):
        zz = np.concatenate([y[:N + 3], [0.0]])
        return residual(zz, y[N + 3], lam)[:N + 4]
    y = np.concatenate([z[:N + 3], [wc @ np.sin(z[:N + 1])]])
    for _ in range(60):
        zz = np.concatenate([y[:N + 3], [0.0]])
        A, dd = jac(zz)
        A = A.tolil()
        A[:, N + 3] = dd.reshape(-1, 1)  # the unknown d replaces the unknown f
        dy = spla.spsolve(A.tocsc(), res(y))
        y = y - dy
        if np.max(np.abs(dy)) < 1e-11 * max(1.0, np.max(np.abs(y))):
            return np.concatenate([y[:N + 3], [0.0]]), True
    return z, False


def key(delta):
    return f"dl_{delta * 100:g}pct".replace(".", "p").replace("-", "m")


cases, curves, shapes = {}, [], []
for d_ in deltas:
    c, cur, st = case(d_)
    cases[key(d_)] = c
    curves.append((d_, cur))
    shapes.append((d_, st))

os.makedirs("out", exist_ok=True)
with open("out/curves.csv", "w", newline="") as fh:
    wr = csv.writer(fh)
    # The first four columns are as before 0.3.0; SI columns are empty without EI and length.
    wr.writerow(["precompression_pct", "d_over_L", "force", "energy", "case", "deflection_m", "force_N", "energy_J"])
    si = bool(EI and Lm)
    for d_, (ds, fs, us) in curves:
        for a, b, e in zip(ds, fs, us):
            row = [f"{d_ * 100:g}", f"{a:.8f}", f"{b:.8f}", f"{e:.8f}", key(d_)]
            row += [f"{a * float(Lm):.10e}", f"{b * float(EI) / float(Lm) ** 2:.10e}", f"{e * float(EI) / float(Lm):.10e}"] if si else ["", "", ""]
            wr.writerow(row)

scene = Scene(f"strip ({config}, {tl:g} / {tr:g} deg)", "L")
edges = []
cols = [(70, 140, 230), (230, 120, 50), (90, 180, 110), (180, 90, 200)]
d_, st = shapes[-1]
for n_, z in enumerate(st):
    th = z[:N + 1]
    x = np.concatenate([[0], np.cumsum((np.cos(th[1:]) + np.cos(th[:-1])) / 2 * H)])
    y = np.concatenate([[0], np.cumsum((np.sin(th[1:]) + np.sin(th[:-1])) / 2 * H)])
    bd = Builder()
    zoff = 0.0
    for i in range(0, N, max(1, N // 150)):
        j = min(i + max(1, N // 150), N)
        p0, p1 = np.array([x[i], y[i], zoff]), np.array([x[j], y[j], zoff])
        dv = p1 - p0
        ln = np.linalg.norm(dv)
        t_ = dv / ln
        nrm = np.array([-t_[1], t_[0], 0.0])
        prim, _ = box((p0 + p1) / 2, np.array([t_, nrm, [0, 0, 1.0]]), [ln / 2, 0.004, 0.06], cols[n_ % len(cols)])
        bd.add(prim)
    bd.into(scene, f"resting state {n_ + 1}", (0.6, 0.35))
fr = Builder()
for px, ang in ((0.0, TL), (1 - d_, TR)):
    prim, e = box([px - 0.03 * math.cos(ang) * (1 if px == 0 else -1), -0.03 * math.sin(ang) * (1 if px == 0 else -1), 0.0],
                  np.array([[math.cos(ang), math.sin(ang), 0], [-math.sin(ang), math.cos(ang), 0], [0, 0, 1.0]]), [0.03, 0.012, 0.08], (60, 64, 72))
    fr.add(prim)
    edges.append(e)
fr.into(scene, "clamps", (0.8, 0.4))
scene.line_set("edges", np.concatenate(edges), (28, 30, 34))
if Lm and thick and width and st:
    # The assembled device, in mm: the strip in its working state (and its mirror state as a
    # ghost), clamps tilted at their angles, tip mass halves, piezo patches near the clamps, frame
    # and trim wedge. The strip is drawn 4x thicker than it is, so it can be seen.
    from bench_scene import cylinder
    Lmm, tmm, wmm = float(Lm) * 1000, float(thick) * 1000, float(width) * 1000
    scene = Scene(f"harvester assembly ({config}, {tl:g} / {tr:g} deg, dl/L {d_ * 100:g} %)", "mm")
    edges = []
    STEEL, DARK, PZT, W = (190, 194, 200), (52, 56, 64), (40, 70, 150), (120, 124, 130)

    def strip_mesh(z, name, color, finish):
        th = z[:N + 1]
        x = np.concatenate([[0], np.cumsum((np.cos(th[1:]) + np.cos(th[:-1])) / 2 * H)]) * Lmm
        y = np.concatenate([[0], np.cumsum((np.sin(th[1:]) + np.sin(th[:-1])) / 2 * H)]) * Lmm
        bd = Builder()
        step = max(1, N // 160)
        for i in range(0, N, step):
            j = min(i + step, N)
            p0, p1 = np.array([x[i], y[i], 0.0]), np.array([x[j], y[j], 0.0])
            dv = p1 - p0
            ln = np.linalg.norm(dv)
            t_ = dv / ln
            nrm = np.array([-t_[1], t_[0], 0.0])
            prim, _ = box((p0 + p1) / 2, np.array([t_, nrm, [0, 0, 1.0]]), [ln / 2, max(tmm * 2, 0.15), wmm / 2], color)
            bd.add(prim)
        bd.into(scene, name, finish)
        return x, y, th

    hi = st[-1]
    x, y, th = strip_mesh(hi, "flexure strip", STEEL, (1.0, 0.25))
    if len(st) > 1:
        strip_mesh(st[0], "mirror state (ghost)", (150, 160, 175), None)
    jc_ = jc
    cx, cy, ct = x[jc_], y[jc_], th[jc_]
    mass_ = float(mass) if mass else 0.0
    if mass_ > 0:
        # Two half cylinders of tungsten alloy (17.0 g/cm3), as long as the strip is wide.
        r = math.sqrt(mass_ / 17000.0 / (math.pi * wmm / 1000)) * 1000
        nrm = np.array([-math.sin(ct), math.cos(ct), 0.0])
        for sgn, nm in ((1, "tip mass (upper half)"), (-1, "tip mass (lower half)")):
            c0 = np.array([cx, cy, 0.0]) + nrm * sgn * (max(tmm * 2, 0.15) + r * 0.42)
            b2 = Builder()
            b2.add(cylinder(c0 - np.array([0, 0, wmm / 2]), c0 + np.array([0, 0, wmm / 2]), r * 0.85, W, 32, caps=True))
            b2.into(scene, nm, (1.0, 0.45))
    # Piezo patches where the strip bends most: next to each clamp.
    for frac, nm in ((0.12, "piezo patch (left)"), (0.88, "piezo patch (right)")):
        k_ = int(frac * N)
        nrm = np.array([-math.sin(th[k_]), math.cos(th[k_]), 0.0])
        t_ = np.array([math.cos(th[k_]), math.sin(th[k_]), 0.0])
        prim, e = box(np.array([x[k_], y[k_], 0.0]) + nrm * (max(tmm * 2, 0.15) + 0.15), np.array([t_, nrm, [0, 0, 1.0]]), [0.08 * Lmm, 0.12, wmm * 0.4], PZT)
        bp = Builder()
        bp.add(prim)
        bp.into(scene, nm, (0.2, 0.35))
        edges.append(e)
    # Clamps (tilted blocks) and the frame.
    l_ = (1 - d_) * Lmm
    for (px, ang, nm) in ((0.0, TL, "fixed clamp"), (l_, TR, "sliding clamp")):
        t_ = np.array([math.cos(ang), math.sin(ang), 0.0])
        nrm = np.array([-math.sin(ang), math.cos(ang), 0.0])
        out_ = -1 if px == 0 else 1
        prim, e = box(np.array([px, 0.0, 0.0]) + t_ * out_ * 4.0, np.array([t_, nrm, [0, 0, 1.0]]), [4.0, 3.0, wmm / 2 + 2], DARK)
        bc = Builder()
        bc.add(prim)
        bc.into(scene, nm, (0.7, 0.4))
        edges.append(e)
    fr_ = Builder()
    prim, e = box([l_ / 2, -9.0, 0.0], np.eye(3), [l_ / 2 + 10, 1.5, wmm / 2 + 5], (176, 180, 186))
    fr_.add(prim)
    edges.append(e)
    for px in (-6.0, l_ + 6.0):
        prim, e = box([px, -4.0, 0.0], np.eye(3), [3.0, 4.0, wmm / 2 + 5], (176, 180, 186))
        fr_.add(prim)
        edges.append(e)
    fr_.into(scene, "frame", (0.9, 0.45))
    wg = Builder()
    prim, e = box([l_ + 10.5, -3.0, 0.0], np.array([[math.cos(0.1), math.sin(0.1), 0], [-math.sin(0.1), math.cos(0.1), 0], [0, 0, 1.0]]), [1.2, 5.0, wmm / 2], (200, 150, 60))
    wg.add(prim)
    edges.append(e)
    wg.add(cylinder([l_ + 13, -7.5, 0.0], [l_ + 22, -7.5, 0.0], 1.5, (60, 60, 64), 16, caps=True))
    wg.into(scene, "trim wedge and M3 screw", (1.0, 0.35))
    scene.line_set("edges", np.concatenate(edges), (28, 30, 34))
open("out/scene.glb", "wb").write(scene.to_glb())

def finite(v):
    """JSON has no NaN or infinity: an undefined reading is null."""
    if isinstance(v, float) and not math.isfinite(v):
        return None
    if isinstance(v, dict):
        return {k: finite(x) for k, x in v.items()}
    if isinstance(v, list):
        return [finite(x) for x in v]
    return v


all_states = []
for k_, c_ in cases.items():
    for i, s_ in enumerate(c_["states"]):
        all_states.append({"case": k_, "index": i, "kind": "resting state", **{x: s_.get(x) for x in ("d_over_L", "deflection_mm", "energy", "stability_eigenvalue", "unstable_directions", "stable", "found_from")}})
    if c_.get("path_saddle"):
        s_ = c_["path_saddle"]
        all_states.append({"case": k_, "index": None, "kind": "path saddle", "found_from": "top of the pushed path", "stable": False,
                           **{x: s_.get(x) for x in ("d_over_L", "deflection_mm", "energy", "stability_eigenvalue", "unstable_directions")}})
json.dump(finite({"values": {"EI_Nm2": EI, "length_m": float(Lm) if Lm else None, "mass_kg": float(mass) if mass else None, "all_states": all_states, "config": config, "theta_left_deg": tl, "theta_right_deg": tr, "nodes": N, "load_at": load_at, "cases": cases,
                      "scene": {"meshes": len(scene.meshes), "triangles": scene.triangles()}}}), open("result.json", "w"), allow_nan=False)
