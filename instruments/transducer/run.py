# /// script
# requires-python = ">=3.11"
# dependencies = ["numpy==2.3.2", "scipy==1.16.1"]
# ///
"""Bench instrument: a cantilever with a mass at its tip and piezoelectric patches bonded to it,
reduced to the one-mass numbers `dynamics` takes, referred to the motion of the tip mass's centre.

Method (written out in NOTES.md):
  * The beam is a stepped Euler-Bernoulli beam. Along its length it is cut wherever the layup
    changes (a patch or a bond starts or ends); each piece has its own composite section: neutral
    axis z_n = sum(E_i A_i z_i)/sum(E_i A_i), EI = sum E_i (b_i h_i^3/12 + b_i h_i (z_i - z_n)^2),
    mass per length sum(rho_i b_i h_i). Patches and bonds are bonded perfectly and carry load.
  * Cubic Hermite beam elements (exact for the static tip-load shape of a stepped beam). The tip
    mass is rigid, its centre `tip_offset_m` beyond the end (it then moves w(L) + e w'(L)), with
    an optional rotary inertia about its centre.
  * Shape: the first mode with the tip mass (default), or the static shape under a force at the
    mass's centre. The shape is scaled so the mass's centre moves 1 m; then, energy-consistent:
      stiffness  K = phi^T K phi (short-circuit, patches included), effective mass M = phi^T M phi,
      forcing mass (base acceleration participation) = int(rho A phi) + M_tip,
      theta (per patch) = e31 b_p sum over pieces (z_p - z_n) [phi'(x_b) - phi'(x_a)],
        e31 = d31 E_p (beam theory, stress only along the beam),
      C_p (per patch, clamped) = eps33S b_p l_p / h_p, eps33S = eps33T - d31^2 E_p.
    Patches wired in parallel: theta = sum theta_i, C = sum C_i; in series:
    C = 1/sum(1/C_i), theta = C sum(theta_i/C_i). Polarities are taken to add.
    Short circuit: w_sc^2 = K/M; open circuit: w_oc^2 = (K + theta^2/C)/M; k^2 = theta^2/(K C).
  * Stress: bending stress at the beam's outer fibre E_s kappa (z - z_n), worst point, per mm of
    the mass's motion; patch strain at its outer face likewise.
"""
import csv
import json
import math
import os
import sys

import numpy as np
from scipy.linalg import eigh
from scipy.optimize import brentq

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "_lib"))
import bench_scene as bs  # noqa: E402

EPS0 = 8.8541878128e-12
SNAP = 2e-4

# Built-in patch materials. Open access, CC BY; only numbers taken.
MATERIALS = {
    # Sensors 11 (2011) 7285 (doi 10.3390/s110707285, CC BY): Table 5 (PZT-5A constitutive data:
    # s11E 16.4e-12 m^2/N, d31 -171e-12 C/N, eps33 1.50e-8 F/m) and Table 2 (PZT patch: density
    # 7750 kg/m^3; it gives eps33 1.53e-8, 2 % above Table 5).
    "PZT-5A": {"d31_C_per_N": -171e-12, "s11E_m2_per_N": 16.4e-12, "eps33T_F_per_m": 1.50e-8, "density_kg_per_m3": 7750.0},
    # Micromachines 15 (2024) 274 (doi 10.3390/mi15020274, CC BY), Table 2: density 1780 kg/m^3,
    # d31 23 pC/N, E 2-4 GPa (3 taken), film 0.052 mm. Relative permittivity 12 (upper end of
    # 6-12), as used by dynamics/hv1/patch_constants.py from the J. Mater. Chem. A 2017 review
    # (doi 10.1039/c6ta09590a).
    "PVDF": {"d31_C_per_N": 23e-12, "E_Pa": 3e9, "eps33T_F_per_m": 12 * EPS0, "density_kg_per_m3": 1780.0},
}


class InputError(Exception):
    def __init__(self, error, hint=None):
        super().__init__(error)
        self.error, self.hint = error, hint


def fnum(req, key, default=None, positive=False, minimum=None):
    v = req.get(key, default)
    if v is None:
        raise InputError(f"{key} is missing", f"give {key}")
    try:
        v = float(v)
    except (TypeError, ValueError):
        raise InputError(f"{key} must be a number, got {v!r}")
    if not math.isfinite(v):
        raise InputError(f"{key} must be finite")
    if positive and v <= 0:
        raise InputError(f"{key} must be above zero, got {v:g}")
    if minimum is not None and v < minimum:
        raise InputError(f"{key} must be at least {minimum:g}, got {v:g}")
    return v


def clean(x):
    if isinstance(x, dict):
        return {k: clean(v) for k, v in x.items()}
    if isinstance(x, (list, tuple)):
        return [clean(v) for v in x]
    if isinstance(x, (np.floating, float)):
        x = float(x)
        return x if math.isfinite(x) else None
    if isinstance(x, np.integer):
        return int(x)
    if isinstance(x, np.bool_):
        return bool(x)
    return x


def patch_material(i, p):
    name = p.get("material", "custom")
    if name not in MATERIALS and name != "custom":
        raise InputError(f"patches[{i}].material '{name}' is not known", "use PZT-5A, PVDF, or custom with d31_C_per_N, E_Pa (or s11E_m2_per_N), eps33T_F_per_m (or eps33S_F_per_m) and density_kg_per_m3")
    m = dict(MATERIALS.get(name, {}))
    for k in ("d31_C_per_N", "E_Pa", "s11E_m2_per_N", "eps33T_F_per_m", "eps33S_F_per_m", "density_kg_per_m3"):
        if k in p:
            m[k] = float(p[k])
            if k == "E_Pa":
                m.pop("s11E_m2_per_N", None)
            if k == "s11E_m2_per_N":
                m.pop("E_Pa", None)
            if k == "eps33S_F_per_m":
                m.pop("eps33T_F_per_m", None)
            if k == "eps33T_F_per_m":
                m.pop("eps33S_F_per_m", None)
    if "E_Pa" not in m and "s11E_m2_per_N" not in m:
        raise InputError(f"patches[{i}]: the patch's stiffness is missing", "give E_Pa or s11E_m2_per_N")
    E = m["E_Pa"] if "E_Pa" in m else 1.0 / m["s11E_m2_per_N"]
    for k in ("d31_C_per_N", "density_kg_per_m3"):
        if k not in m:
            raise InputError(f"patches[{i}].{k} is missing", f"give {k} or a built-in material")
    d31 = m["d31_C_per_N"]
    if "eps33S_F_per_m" in m:
        epsS = m["eps33S_F_per_m"]
        epsT = epsS + d31 ** 2 * E
    elif "eps33T_F_per_m" in m:
        epsT = m["eps33T_F_per_m"]
        epsS = epsT - d31 ** 2 * E
    else:
        raise InputError(f"patches[{i}]: the permittivity is missing", "give eps33T_F_per_m (free) or eps33S_F_per_m (clamped)")
    if E <= 0 or epsS <= 0 or m["density_kg_per_m3"] < 0:
        raise InputError(f"patches[{i}]: E {E:g} Pa, clamped permittivity {epsS:g} F/m: both must be above zero", "check d31, E and eps33T: eps33T - d31^2 E must stay positive")
    return {"material": name, "E": E, "d31": d31, "e31": d31 * E, "epsS": epsS, "epsT": epsT, "rho": m["density_kg_per_m3"], "k31_sq": d31 ** 2 * E / epsT}


def read_inputs(req):
    g = {}
    g["E"] = fnum(req, "beam_E_Pa", positive=True)
    g["h"] = fnum(req, "beam_thickness_m", positive=True)
    g["b"] = fnum(req, "beam_width_m", positive=True)
    g["rho"] = fnum(req, "beam_density_kg_per_m3", minimum=0)
    g["L"] = fnum(req, "length_m", positive=True)
    g["Mt"] = fnum(req, "tip_mass_kg", 0.0, minimum=0)
    g["e"] = fnum(req, "tip_offset_m", 0.0, minimum=0)
    g["Jt"] = fnum(req, "tip_inertia_kg_m2", 0.0, minimum=0)
    g["hb"] = fnum(req, "bond_thickness_m", 0.0, minimum=0)
    g["Eb"] = fnum(req, "bond_E_Pa", 3e9, minimum=0)
    g["rhob"] = fnum(req, "bond_density_kg_per_m3", 1200.0, minimum=0)
    g["wiring"] = req.get("wiring", "parallel")
    if g["wiring"] not in ("parallel", "series"):
        raise InputError(f"wiring '{g['wiring']}' is not known", "parallel or series")
    g["shape"] = req.get("shape", "mode")
    if g["shape"] not in ("mode", "static"):
        raise InputError(f"shape '{g['shape']}' is not known", "mode (first mode with the tip mass) or static (tip-load shape)")
    g["nel"] = int(req.get("elements", 240))
    if g["nel"] < 20:
        raise InputError("elements must be at least 20")
    pats = req.get("patches", [])
    if not isinstance(pats, list):
        raise InputError("patches must be a list of patches")
    out = []
    for i, p in enumerate(pats):
        if not isinstance(p, dict):
            raise InputError(f"patches[{i}] must be an object")
        mat = patch_material(i, p)
        hp = fnum(p, "thickness_m", positive=True) if "thickness_m" in p else None
        if hp is None:
            raise InputError(f"patches[{i}].thickness_m is missing")
        bp = fnum(p, "width_m", positive=True)
        lp = fnum(p, "length_m", positive=True)
        x0 = fnum(p, "start_m", 0.0, minimum=0)
        n = int(p.get("count", 1))
        face = p.get("face", "top")
        if face not in ("top", "bottom", "both"):
            raise InputError(f"patches[{i}].face '{face}' is not known", "top, bottom or both")
        if n < 1:
            raise InputError(f"patches[{i}].count must be at least 1")
        if n * bp > g["b"] * (1 + 1e-9):
            raise InputError(f"patches[{i}]: {n} x {bp * 1000:g} mm of patch does not fit across the {g['b'] * 1000:g} mm beam", "narrow the patches or use fewer side by side")
        out.append({"i": i, "name": p.get("name", f"P{i + 1}"), "hp": hp, "bp": bp, "lp": lp, "x0": x0, "x1": x0 + lp, "n": n, "faces": ["top", "bottom"] if face == "both" else [face], **mat})
    g["patches"] = out
    return g


def check_geometry(g):
    L = g["L"]
    # Patch edges closer than SNAP x L to the clamp, the end or another edge are moved onto it: a
    # sliver of beam a few micrometres long would make the stiffness matrix singular in practice.
    snap = SNAP * L
    g.setdefault("snapped", [])
    for p in g["patches"]:
        for key in ("x0", "x1"):
            targets = [0.0, L] + [q[k] for q in g["patches"] if q is not p for k in ("x0", "x1")]
            for t in targets:
                if 0 < abs(p[key] - t) < snap:
                    g["snapped"].append(f"{p['name']} {'start' if key == 'x0' else 'end'} moved {abs(p[key] - t) * 1e6:.3g} µm onto {t * 1000:.6g} mm")
                    p[key] = t
                    break
        p["lp"] = p["x1"] - p["x0"]
    for p in g["patches"]:
        if p["x1"] > L * (1 + 1e-9):
            raise InputError(f"patch {p['name']} runs from {p['x0'] * 1000:.4g} to {p['x1'] * 1000:.4g} mm, past the beam's free length {L * 1000:.4g} mm", "move it towards the root, shorten it, or lengthen the beam")
    for f in ("top", "bottom"):
        on = sorted((p["x0"], p["x1"], p["name"]) for p in g["patches"] if f in p["faces"])
        for a, b in zip(on, on[1:]):
            if b[0] < a[1] - 1e-12:
                raise InputError(f"patches {a[2]} and {b[2]} overlap on the {f} face", "a stack of patches is not modelled: put them side by side along the beam or on the other face")


def section(g, x):
    """Layers (E, b, z_bottom, z_top, rho, tag) at a point x of the beam (z from the beam's bottom face)."""
    hs, hb = g["h"], g["hb"]
    layers = [(g["E"], g["b"], 0.0, hs, g["rho"], "beam")]
    for p in g["patches"]:
        if p["x0"] - 1e-15 <= x <= p["x1"] + 1e-15:
            w = p["n"] * p["bp"]
            for f in p["faces"]:
                if f == "top":
                    if hb > 0:
                        layers.append((g["Eb"], w, hs, hs + hb, g["rhob"], "bond"))
                    layers.append((p["E"], w, hs + hb, hs + hb + p["hp"], p["rho"], (p["name"], "top")))
                else:
                    if hb > 0:
                        layers.append((g["Eb"], w, -hb, 0.0, g["rhob"], "bond"))
                    layers.append((p["E"], w, -hb - p["hp"], -hb, p["rho"], (p["name"], "bottom")))
    EA = sum(E * b * (t - z) for E, b, z, t, _, _ in layers)
    zn = sum(E * b * (t - z) * (z + t) / 2 for E, b, z, t, _, _ in layers) / EA
    EI = sum(E * b * ((t - z) ** 3 / 12 + (t - z) * ((z + t) / 2 - zn) ** 2) for E, b, z, t, _, _ in layers)
    mpl = sum(r * b * (t - z) for _, b, z, t, r, _ in layers)
    return {"layers": layers, "zn": zn, "EI": EI, "m": mpl, "zmin": min(l[2] for l in layers), "zmax": max(l[3] for l in layers)}


def pieces(g):
    """Breakpoints where the layup changes, and the section on each piece."""
    L = g["L"]
    xs = {0.0, L}
    for p in g["patches"]:
        xs.update([min(p["x0"], L), min(p["x1"], L)])
    xs = sorted(x for x in xs if 0 <= x <= L)
    out = []
    for a, b in zip(xs, xs[1:]):
        if b - a > 1e-12 * L:
            out.append((a, b, section(g, (a + b) / 2)))
    return out


def build(g):
    L, nel = g["L"], g["nel"]
    pcs = pieces(g)
    nodes, sec = [0.0], []
    for a, b, s in pcs:
        k = max(1, int(math.ceil(nel * (b - a) / L)))
        for j in range(1, k + 1):
            nodes.append(a + (b - a) * j / k)
            sec.append(s)
    nodes = np.array(nodes)
    ne = len(nodes) - 1
    ndof = 2 * (ne + 1)
    K = np.zeros((ndof, ndof))
    M = np.zeros((ndof, ndof))
    for e in range(ne):
        le = nodes[e + 1] - nodes[e]
        EI, m = sec[e]["EI"], sec[e]["m"]
        ke = EI / le ** 3 * np.array([[12, 6 * le, -12, 6 * le], [6 * le, 4 * le ** 2, -6 * le, 2 * le ** 2], [-12, -6 * le, 12, -6 * le], [6 * le, 2 * le ** 2, -6 * le, 4 * le ** 2]])
        me = m * le / 420 * np.array([[156, 22 * le, 54, -13 * le], [22 * le, 4 * le ** 2, 13 * le, -3 * le ** 2], [54, 13 * le, 156, -22 * le], [-13 * le, -3 * le ** 2, -22 * le, 4 * le ** 2]])
        d = slice(2 * e, 2 * e + 4)
        K[d, d] += ke
        M[d, d] += me
    Mb = M.copy()  # beam and patches only
    t = ndof - 2
    eoff, Mt, Jt = g["e"], g["Mt"], g["Jt"]
    M[t:t + 2, t:t + 2] += Mt * np.array([[1, eoff], [eoff, eoff ** 2]]) + Jt * np.array([[0, 0], [0, 1]])
    # Clamp at x = 0: drop w0, w0'.
    return {"nodes": nodes, "sec": sec, "K": K[2:, 2:], "M": M[2:, 2:], "Mb": Mb[2:, 2:], "pieces": pcs}


def centre_vector(fe, g):
    """Row vector giving the motion of the mass's centre from the free dofs."""
    n = fe["K"].shape[0]
    c = np.zeros(n)
    c[n - 2], c[n - 1] = 1.0, g["e"]
    return c


def shapes(fe, g):
    K, M = fe["K"], fe["M"]
    c = centre_vector(fe, g)
    us = np.linalg.solve(K, c)  # static shape under a unit force at the mass's centre (and its moment)
    comp = float(c @ us)
    phi_s = us / comp
    w2, V = eigh(K, M, subset_by_index=[0, 1])
    if not (np.all(np.isfinite(w2)) and w2[0] > 0 and comp > 0):
        raise InputError("the beam's stiffness matrix is singular in practice (a piece of beam far shorter than the rest?)", "move patch edges apart from each other and from the clamp by more than a few micrometres, or change elements")
    phi_m = V[:, 0] / float(c @ V[:, 0])
    return {"static": phi_s, "mode": phi_m, "w2": w2, "static_stiffness": 1.0 / comp}


def full(phi):
    return np.concatenate([[0.0, 0.0], phi])


def curvature(fe, phi):
    """Curvature at both ends of every element (Hermite: linear in each element)."""
    q = full(phi)
    x = fe["nodes"]
    out = []
    for e in range(len(x) - 1):
        le = x[e + 1] - x[e]
        w1, t1, w2, t2 = q[2 * e:2 * e + 4]
        k0 = (-6 * w1 - 4 * le * t1 + 6 * w2 - 2 * le * t2) / le ** 2
        k1 = (6 * w1 + 2 * le * t1 - 6 * w2 + 4 * le * t2) / le ** 2
        out.append((k0, k1))
    return np.array(out)


def slope_at(fe, phi, x):
    """Slope at a node position x (patch edges are nodes)."""
    q = full(phi)
    j = int(np.argmin(np.abs(fe["nodes"] - x)))
    return q[2 * j + 1]


def lump(fe, g, phi):
    """Energy-consistent constants for a shape scaled to unit motion of the mass's centre."""
    K = float(phi @ fe["K"] @ phi)
    Meff = float(phi @ fe["M"] @ phi)
    Mshare = float(phi @ fe["Mb"] @ phi)
    # Forcing mass: int(rho A phi) over the beam + M_tip (consistent load vector of a uniform field).
    x = fe["nodes"]
    q = full(phi)
    force = 0.0
    for e in range(len(x) - 1):
        le = x[e + 1] - x[e]
        m = fe["sec"][e]["m"]
        force += m * (le / 2 * (q[2 * e] + q[2 * e + 2]) + le ** 2 / 12 * (q[2 * e + 1] - q[2 * e + 3]))
    force += g["Mt"]
    elems = []
    for p in g["patches"]:
        for f in p["faces"]:
            th = 0.0
            for a, b, s in fe["pieces"]:
                lo, hi = max(a, p["x0"]), min(b, p["x1"])
                if hi - lo <= 1e-12 * g["L"]:
                    continue
                lay = next(l for l in s["layers"] if l[5] == (p["name"], f))
                zc = (lay[2] + lay[3]) / 2
                th += p["e31"] * lay[1] * (zc - s["zn"]) * (slope_at(fe, phi, hi) - slope_at(fe, phi, lo))
            Ci = p["epsS"] * p["n"] * p["bp"] * p["lp"] / p["hp"]
            elems.append({"patch": p["name"], "face": f, "theta": abs(th), "C": Ci})
    if elems:
        if g["wiring"] == "parallel":
            C = sum(e["C"] for e in elems)
            th = sum(e["theta"] for e in elems)
        else:
            C = 1.0 / sum(1.0 / e["C"] for e in elems)
            th = C * sum(e["theta"] / e["C"] for e in elems)
    else:
        C, th = None, 0.0
    k2 = th ** 2 / (K * C) if C else 0.0
    fsc = math.sqrt(K / Meff) / (2 * math.pi)
    foc = fsc * math.sqrt(1 + k2)
    return {"stiffness_N_per_m": K, "effective_mass_kg": Meff, "beam_share_kg": Mshare, "forcing_mass_kg": force, "theta_N_per_V": th, "capacitance_F": C, "coupling_k2": k2,
            "sc_frequency_Hz": fsc, "oc_frequency_Hz": foc, "elements": elems}


def strains(fe, g, phi):
    """Beam outer-fibre stress and patch outer-face strain per metre of the mass's motion."""
    kap = curvature(fe, phi)
    x = fe["nodes"]
    best = (0.0, 0.0)
    bare = (0.0, 0.0)
    prof = []
    pstrain = {}
    for e in range(len(x) - 1):
        s = fe["sec"][e]
        arm = max(s["zn"] - 0.0, g["h"] - s["zn"])
        kmax = float(np.max(np.abs(kap[e])))
        sig = g["E"] * kmax * arm
        xm = x[e] if abs(kap[e][0]) >= abs(kap[e][1]) else x[e + 1]
        if sig > best[0]:
            best = (sig, xm)
        # The same bending moment carried by the bare beam (patches give no help): the bound for a
        # real bond, where shear lag leaves the beam bare near each patch end and at the clamp.
        sig_bare = s["EI"] * kmax * (g["h"] / 2) / (g["b"] * g["h"] ** 3 / 12)
        if sig_bare > bare[0]:
            bare = (sig_bare, xm)
        prof.append((x[e], x[e + 1], kap[e][0], kap[e][1], sig))
        for lay in s["layers"]:
            if isinstance(lay[5], tuple):
                key = lay[5]
                zo = lay[3] if lay[5][1] == "top" else lay[2]
                eps = kmax * abs(zo - s["zn"])
                if eps > pstrain.get(key, (0, 0))[0]:
                    pstrain[key] = (eps, xm)
    # sign change of curvature inside a patch would cancel charge
    cancel = []
    for p in g["patches"]:
        ks = [kap[e] for e in range(len(x) - 1) if x[e] >= p["x0"] - 1e-12 and x[e + 1] <= p["x1"] + 1e-12]
        if ks:
            ks = np.concatenate(ks)
            # (a few parts in a thousand of the peak is round-off where the curvature ends at zero)
            if ks.max() > 1e-3 * np.abs(ks).max() and ks.min() < -1e-3 * np.abs(ks).max():
                cancel.append(p["name"])
    return {"stress_Pa_per_m": best[0], "stress_at_m": best[1], "bare_Pa_per_m": bare[0], "bare_at_m": bare[1], "patch": pstrain, "profile": prof, "cancel": cancel}


def solve(g):
    check_geometry(g)
    fe = build(g)
    sh = shapes(fe, g)
    res = {}
    for name in ("mode", "static"):
        res[name] = lump(fe, g, sh[name])
    st = strains(fe, g, sh[g["shape"]])
    return fe, sh, res, st


def tune(g, f_target, lo, hi):
    def err(L):
        gg = dict(g, L=L, snapped=[], patches=[dict(p) for p in g["patches"]])
        check_geometry(gg)
        fe = build(gg)
        sh = shapes(fe, gg)
        return lump(fe, gg, sh[gg["shape"]])["sc_frequency_Hz"] - f_target
    flo, fhi = err(lo), err(hi)
    if flo * fhi > 0:
        raise InputError(f"no free length between {lo * 1000:.4g} and {hi * 1000:.4g} mm gives {f_target:g} Hz (from {flo + f_target:.4g} to {fhi + f_target:.4g} Hz)", "widen tune_length_range_m, or change the tip mass or thickness")
    return brentq(err, lo, hi, xtol=1e-12, rtol=1e-13)


def scene(fe, g, phi, st, swing_m, path):
    """The beam, patches and mass, deflected by `swing_m` at the mass's centre, coloured by strain."""
    sc = bs.Scene("Piezo cantilever", "mm")
    x = fe["nodes"]
    q = full(phi)
    w = q[0::2] * swing_m
    th = q[1::2] * swing_m
    kap = curvature(fe, phi) * swing_m
    # strain at the outer fibre of the whole section, per node (max of neighbours)
    eps_n = np.zeros(len(x))
    for e in range(len(x) - 1):
        s = fe["sec"][e]
        for j, k in ((e, kap[e][0]), (e + 1, kap[e][1])):
            eps_n[j] = max(eps_n[j], abs(k) * max(s["zmax"] - s["zn"], s["zn"] - s["zmin"]))
    top = float(eps_n.max()) if eps_n.max() > 0 else 1.0
    sc.legend = {"title": "surface strain at the drawn swing", "unit": "µε", "min": 0.0, "max": top * 1e6, "bands": 12}
    mm = 1000.0

    def slab(name, z0, z1, ylo, yhi, xa, xb):
        idx = [j for j in range(len(x)) if xa - 1e-12 <= x[j] <= xb + 1e-12]
        P, N, C, I = [], [], [], []

        def pt(j, z, y):
            # rotate the thickness offset with the slope
            c, s_ = math.cos(th[j]), math.sin(th[j])
            return [(x[j] - z * s_) * mm, (w[j] + z * c) * mm, y * mm]

        rings = [[(z0, ylo), (z1, ylo), (z1, yhi), (z0, yhi)]]
        for j in idx:
            col = bs.band_color(eps_n[j] / top)
            for (z, y) in rings[0]:
                P.append(pt(j, z, y))
                C.append(col)
        n = len(idx)
        # side faces between successive rings (flat normals approximated per quad)
        for a in range(n - 1):
            for f in range(4):
                i0, i1 = a * 4 + f, a * 4 + (f + 1) % 4
                j0, j1 = (a + 1) * 4 + f, (a + 1) * 4 + (f + 1) % 4
                I += [i0, j0, j1, i0, j1, i1]
        P = np.array(P)
        Nn = np.zeros_like(P)
        for t in range(0, len(I), 3):
            a, b, c = P[I[t]], P[I[t + 1]], P[I[t + 2]]
            nn = np.cross(b - a, c - a)
            for k in I[t:t + 3]:
                Nn[k] += nn
        # end caps
        base = len(P)
        P2, N2, C2, I2 = list(P), list(Nn), list(C), list(I)
        for a, sgn in ((0, -1), (n - 1, 1)):
            k0 = len(P2)
            for f in range(4):
                P2.append(P[a * 4 + f])
                C2.append(C[a * 4 + f])
                N2.append([sgn * math.cos(th[idx[a]]), sgn * math.sin(th[idx[a]]), 0.0])
            I2 += ([k0, k0 + 1, k0 + 2, k0, k0 + 2, k0 + 3] if sgn > 0 else [k0, k0 + 2, k0 + 1, k0, k0 + 3, k0 + 2])
        N2 = np.array(N2, float)
        N2 /= np.maximum(np.linalg.norm(N2, axis=1, keepdims=True), 1e-30)
        sc.mesh(name, np.array(P2), N2, np.array(C2), np.array(I2))
        del base
        if name != "beam":
            seg = []
            for f in range(4):
                for a in range(n - 1):
                    seg += [P[a * 4 + f], P[(a + 1) * 4 + f]]
            for a in (0, n - 1):
                for f in range(4):
                    seg += [P[a * 4 + f], P[a * 4 + (f + 1) % 4]]
            sc.line_set(name + "_edges", np.array(seg))

    b = g["b"]
    slab("beam", 0.0, g["h"], -b / 2, b / 2, 0.0, g["L"])
    for p in g["patches"]:
        for f in p["faces"]:
            for k in range(p["n"]):
                y0 = -p["n"] * p["bp"] / 2 + k * p["bp"]
                if f == "top":
                    z0, z1 = g["h"] + g["hb"], g["h"] + g["hb"] + p["hp"]
                else:
                    z0, z1 = -g["hb"] - p["hp"], -g["hb"]
                slab(f"{p['name']}_{f}" + (f"_{k + 1}" if p["n"] > 1 else ""), z0, z1, y0, y0 + p["bp"], p["x0"], p["x1"])
    # tip mass: a steel-dense cube of its mass (side from 7900 kg/m^3), centred at the mass's centre
    if g["Mt"] > 0:
        side = (g["Mt"] / 7900.0) ** (1 / 3)
        L = g["L"]
        xc = L + g["e"]
        wl, tl = w[-1], th[-1]
        cx = (L + g["e"] * math.cos(tl)) * mm
        cy = (wl + g["e"] * math.sin(tl) + g["h"] / 2) * mm
        del xc
        prim, edges = bs.box([cx, cy, 0.0], [[math.cos(tl), math.sin(tl), 0], [-math.sin(tl), math.cos(tl), 0], [0, 0, 1]], [side / 2 * mm] * 3, (150, 152, 158))
        bb = bs.Builder()
        bb.add(prim)
        bb.into(sc, "tip_mass")
        sc.line_set("tip_mass_edges", edges)
    # clamp block
    prim, edges = bs.box([-2.5, g["h"] / 2 * mm, 0.0], np.eye(3), [2.5, max(3.0, 4 * g["h"] * mm), b / 2 * mm * 1.3], (90, 94, 100))
    bb = bs.Builder()
    bb.add(prim)
    bb.into(sc, "clamp")
    sc.line_set("clamp_edges", edges)
    # undeflected outline
    sc.line_set("rest_line", np.array([[0, g["h"] / 2 * mm, b / 2 * mm], [g["L"] * mm, g["h"] / 2 * mm, b / 2 * mm]]), (120, 120, 130))
    open(path, "wb").write(sc.to_glb())
    return {"file": "scene.glb", "triangles": sc.triangles(), "drawn_swing_mm": swing_m * 1000, "legend_max_ue": top * 1e6}


def main():
    req = json.load(open("request.json"))["inputs"]
    g = read_inputs(req)
    warnings = []
    tuned = None
    if req.get("tune_length_to_Hz") is not None:
        ft = fnum(req, "tune_length_to_Hz", positive=True)
        rng = req.get("tune_length_range_m", [0.5 * g["L"], 2.0 * g["L"]])
        if not (isinstance(rng, list) and len(rng) == 2):
            raise InputError("tune_length_range_m must be [shortest, longest] in metres")
        lo, hi = float(rng[0]), float(rng[1])
        lo = max(lo, max([p["x1"] for p in g["patches"]] + [1e-6]))
        g["L"] = tune(g, ft, lo, hi)
        tuned = ft
    fe, sh, res, st = solve(g)
    main_ = res[g["shape"]]
    other = res["static" if g["shape"] == "mode" else "mode"]
    beam_mass = float(sum(s["m"] * (b - a) for a, b, s in fe["pieces"]))
    stress_per_mm = st["stress_Pa_per_m"] / 1e6 / 1000  # MPa per mm
    limit = req.get("strain_limit")
    limit = None if limit is None else fnum(req, "strain_limit", positive=True)
    swing = req.get("swing_mm")
    swing = None if swing is None else fnum(req, "swing_mm", minimum=0)
    ptab = {}
    worst_strain = 0.0
    for p in g["patches"]:
        for f in p["faces"]:
            el = next(e for e in main_["elements"] if e["patch"] == p["name"] and e["face"] == f)
            eps, xm = st["patch"].get((p["name"], f), (0.0, 0.0))
            row = {"material": p["material"], "face": f, "count": p["n"], "start_mm": p["x0"] * 1000, "end_mm": p["x1"] * 1000, "thickness_mm": p["hp"] * 1000,
                   "theta_N_per_V": el["theta"], "capacitance_F": el["C"], "k31_sq": p["k31_sq"], "eps33S_F_per_m": p["epsS"], "e31_C_per_m2": p["e31"],
                   "strain_per_mm": eps / 1000, "strain_peak_at_mm": xm * 1000}
            worst_strain = max(worst_strain, eps / 1000)
            if swing is not None:
                row["strain_at_swing"] = eps / 1000 * swing
                if limit is not None:
                    row["ok"] = bool(row["strain_at_swing"] <= limit)
            ptab[f"{p['name']}_{f}"] = row
    secs = {}
    for k, (a, b, s) in enumerate(fe["pieces"]):
        secs[f"S{k + 1}"] = {"from_mm": a * 1000, "to_mm": b * 1000, "neutral_axis_mm": s["zn"] * 1000, "EI_Nm2": s["EI"], "mass_per_m_kg": s["m"],
                             "layers": " + ".join((l[5] if isinstance(l[5], str) else f"{l[5][0]} {l[5][1]}") for l in s["layers"])}
    warnings += g.get("snapped", [])
    for nm in st["cancel"]:
        warnings.append(f"the curvature changes sign under patch {nm}: its charge partly cancels (theta counts the net)")
    ratio = main_["forcing_mass_kg"] / main_["effective_mass_kg"]
    if abs(ratio - 1) > 0.02:
        warnings.append(f"the forcing mass is {ratio:.4g} x the effective mass: dynamics uses one mass for both, so scale its base vibration by forcing_ratio (dynamics.velocity_rms_mmps does it when base_velocity_rms_mmps is given)")
    split = abs(main_["sc_frequency_Hz"] / other["sc_frequency_Hz"] - 1) * 100
    if g["shape"] == "static" and split > 1:
        warnings.append(f"the static shape's frequency is {split:.3g} % from the first mode's: use shape=mode")
    if g["e"] > 0 and g["Jt"] == 0:
        warnings.append("the tip mass sits beyond the end but has no rotary inertia (tip_inertia_kg_m2): it is a point at its centre")
    for p in g["patches"]:
        if p["hp"] > 0.5 * g["h"] and p["E"] > 0.2 * g["E"]:
            warnings.append(f"patch {p['name']} is thick and stiff against the beam: the result leans on a perfect bond; shear lag in a real bond line and peel at the patch's ends are not modelled")
            break
    for p in g["patches"]:
        if p["x0"] <= 1e-12:
            warnings.append(f"patch {p['name']} starts at the clamp: the clamp's own compliance and the stress at the clamp edge are not modelled")
            break
    if swing is not None and limit is None and g["patches"]:
        warnings.append("no strain_limit given: the patch's strain is not judged")
    values = {
        "length_m": g["L"],
        "shape": g["shape"],
        "theta_N_per_V": main_["theta_N_per_V"],
        "capacitance_F": main_["capacitance_F"],
        "stiffness_N_per_m": main_["stiffness_N_per_m"],
        "effective_mass_kg": main_["effective_mass_kg"],
        "beam_share_kg": main_["beam_share_kg"],
        "forcing_mass_kg": main_["forcing_mass_kg"],
        "forcing_ratio": ratio,
        "coupling_k2": main_["coupling_k2"],
        "sc_frequency_Hz": main_["sc_frequency_Hz"],
        "oc_frequency_Hz": main_["oc_frequency_Hz"],
        "frequency_split_pct": (main_["oc_frequency_Hz"] / main_["sc_frequency_Hz"] - 1) * 100,
        "static_stiffness_N_per_m": sh["static_stiffness"],
        "second_mode_Hz": math.sqrt(sh["w2"][1]) / (2 * math.pi),
        "stress_per_mm_MPa": stress_per_mm,
        "stress_peak_at_mm": st["stress_at_m"] * 1000,
        "stress_per_mm_bare_MPa": st["bare_Pa_per_m"] / 1e9,
        "stress_bare_peak_at_mm": st["bare_at_m"] * 1000,
        "patch_strain_per_mm": worst_strain,
        "beam_mass_kg": beam_mass,
        "tip_mass_kg": g["Mt"],
        "wiring": g["wiring"],
        "patches": ptab,
        "sections": secs,
        "other_shape": {"shape": "static" if g["shape"] == "mode" else "mode", "sc_frequency_Hz": other["sc_frequency_Hz"], "oc_frequency_Hz": other["oc_frequency_Hz"],
                        "effective_mass_kg": other["effective_mass_kg"], "stiffness_N_per_m": other["stiffness_N_per_m"], "theta_N_per_V": other["theta_N_per_V"], "coupling_k2": other["coupling_k2"],
                        "frequency_difference_pct": (other["sc_frequency_Hz"] / main_["sc_frequency_Hz"] - 1) * 100},
        "dynamics": {"theta_N_per_V": main_["theta_N_per_V"], "capacitance_F": main_["capacitance_F"], "stiffness_N_per_m": main_["stiffness_N_per_m"], "mass_kg": main_["effective_mass_kg"]},
        "fatigue": {"alternating_per_mm_MPa": st["bare_Pa_per_m"] / 1e9, "alternating_per_mm_bonded_MPa": stress_per_mm},
    }
    if main_["capacitance_F"] is None:
        values["dynamics"].pop("capacitance_F")
        values["dynamics"].pop("theta_N_per_V")
    if tuned is not None:
        values["tuned_to_Hz"] = tuned
    if "base_velocity_rms_mmps" in req:
        v = fnum(req, "base_velocity_rms_mmps", minimum=0)
        values["dynamics"]["velocity_rms_mmps"] = v * ratio
    if swing is not None:
        values["swing_mm"] = swing
        values["stress_at_swing_MPa"] = stress_per_mm * swing
        values["stress_at_swing_bare_MPa"] = st["bare_Pa_per_m"] / 1e9 * swing
        values["patch_strain_at_swing"] = worst_strain * swing
        if limit is not None:
            values["strain_limit"] = limit
            values["strain_ok"] = bool(worst_strain * swing <= limit)
            if not values["strain_ok"]:
                warnings.append(f"the patch strain at {swing:g} mm is {worst_strain * swing * 1e6:.4g} µε, over the {limit * 1e6:.4g} µε limit")
    values["warnings"] = warnings
    values["ok"] = values.get("strain_ok", True)
    os.makedirs("out", exist_ok=True)
    with open("out/shape.csv", "w", newline="") as fh:
        wtr = csv.writer(fh)
        wtr.writerow(["x_mm", "w_per_unit", "slope_per_m", "curvature_per_m2_start", "curvature_per_m2_end", "beam_stress_MPa_per_mm"])
        q = full(sh[g["shape"]])
        for j, (xa, xb, k0, k1, sig) in enumerate(st["profile"]):
            wtr.writerow([f"{xa * 1000:.6f}", f"{q[2 * j]:.9g}", f"{q[2 * j + 1]:.9g}", f"{k0:.9g}", f"{k1:.9g}", f"{sig / 1e9:.9g}"])
    draw = (swing if swing is not None else 0.1 * g["L"] * 1000) / 1000
    values["scene"] = scene(fe, g, sh[g["shape"]], st, draw, "out/scene.glb")
    json.dump({"values": clean(values)}, open("result.json", "w"))


if __name__ == "__main__":
    try:
        main()
    except InputError as e:
        json.dump({"error": e.error, "hint": e.hint}, open("result.json", "w"))
