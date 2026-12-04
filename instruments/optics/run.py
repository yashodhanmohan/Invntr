# /// script
# requires-python = ">=3.11"
# dependencies = ["numpy==2.3.2", "scipy==1.16.1", "matplotlib==3.10.0"]
# ///
"""Bench instrument `optics`: light on small spheres in a box. Narrow beams from projectors outside
the box light chosen spheres (a volumetric display made of held beads); the instrument says how much
of each beam reaches its sphere through the others, where the rest goes (other spheres, a board, or
out of the box toward people), how bright each sphere looks from each eye, against what background,
and what the light does to the sphere (heat, push).

Geometry (all lengths in mm). Spheres of radius R at given sites. Two opaque horizontal boards at
z = +-board_z (the transducer arrays of an acoustic levitator), of half sizes board_hx, board_hy.
Four vertical walls at x = +-wall_x, y = +-wall_y, tinted (luminous transmittance T per pass,
refractive index n), with small clear ports (area fraction f_port). Projectors are points outside
the walls.

Beams. A projector's beam toward a sphere is a Gaussian of 1/e^2 radius w (taken as constant along
the short path). The fraction of it that falls on a sphere whose centre is d off the beam axis is
the fraction of a 2D Gaussian inside a disc of radius R at offset d: with sigma = w/2,
|X|^2 / sigma^2 is noncentral chi-square with 2 degrees of freedom and noncentrality d^2/sigma^2,
so the fraction is ncx2.cdf((R/sigma)^2, 2, (d/sigma)^2) (exact). Spheres in front of the target
each take their fraction of what is left (the shadows are treated as independent: exact when they
do not overlap, conservative otherwise). The aim misses each target by `pointing_error_mm` (worst
case: that offset, every time). What passes the target goes on: other spheres take their share
(crosstalk), and the rest ends on a board (absorbed, a diffuse reflectance of board_reflectance) or
leaves through a wall (times T): that is the beam that can reach an eye.

Power. `vector` projectors steer one beam from lit sphere to lit sphere: each of its N spheres gets
power x dwell_efficiency / N on average and the full power while it is lit (the peak, used for eye
safety). `raster` projectors spread their power over their frame: a sphere gets
power x (pi w^2 / 2) / frame_area. Each lit sphere is served by up to `per_sphere` projectors that
reach it with at least `reach_min` of their beam (and, if `exit_limit_mW` is set, whose escaping
beam stays under it), chosen greedily: the best reach first, then the one most different in
direction from those already chosen.

Brightness. A sphere scatters a fraction rho (albedo) of what it intercepts. Its luminous intensity
toward a direction at phase angle alpha from the light's source is a mix of a Lambertian sphere
(Russell 1916; I(alpha) = 2 rho Phi (sin alpha + (pi - alpha) cos alpha) / (3 pi^2)) and an
isotropic scatterer (rho Phi / (4 pi)), weight `isotropic_fraction` on the latter. Its luminance
seen from afar is I / (pi R^2). Room light: diffuse illuminance E inside a box with tinted walls is
E (T (1 - f_port) + f_port); an unlit sphere then looks rho E_in / pi, seen through one more wall
(times T). The room seen through the box: rho_room E / pi x T^2. The room reflected in the front
of the wall: rho_room E / pi x R_F (1 + T^2), R_F = ((n - 1)/(n + 1))^2 at normal incidence. The
background at an eye is the brightest of the unlit sphere, the room through the box and the board,
plus that reflection. Light scattered by lit spheres onto others: a fraction R^2 / (4 d^2) of each
lit sphere's scattered flux (isotropic, far field).

Eyes. A lit sphere is hidden where a board lies between it and the eye. Spheres in front of it
cover it by the overlap of their angular discs (lens area; overlaps among occluders are added:
conservative). A sphere counts as seen when at least `seen_min` of it is uncovered and its
brightness toward the eye is at least `phase_min` of its head-on brightness.

Heat and push. A sphere absorbs `absorbed_fraction` of what it intercepts (average power), and
loses it to still air: dT = P / (2 pi Nu k_air R) (Nu = 2: conduction). Light's force is at most
2 P / c (all light sent straight back), compared with the sphere's sideways grip (grip_g x m g).

Modes: display (the design mode), and known-answer checks beam, sphere, poisson, walls, pair.
Not modelled: diffraction, interference, multiple reflections inside the box, the projectors' own
optics, and how a real foam bead scatters (rho, isotropic_fraction, absorbed_fraction are inputs).
"""
import csv
import json
import math
import os
import sys

import numpy as np
from scipy import stats

C_LIGHT = 299792458.0
G0 = 9.80665


def fail(error, hint=None):
    out = {"error": error}
    if hint:
        out["hint"] = hint
    json.dump(out, open("result.json", "w"))
    sys.exit(0)


def clean(v):
    if isinstance(v, dict):
        return {str(k): clean(x) for k, x in v.items()}
    if isinstance(v, (list, tuple)):
        return [clean(x) for x in v]
    if isinstance(v, (np.floating, float)):
        f = float(v)
        return f if math.isfinite(f) else None
    if isinstance(v, (np.integer,)):
        return int(v)
    if isinstance(v, np.bool_):
        return bool(v)
    if isinstance(v, np.ndarray):
        return clean(v.tolist())
    return v


req = json.load(open("request.json"))["inputs"]
os.makedirs("out", exist_ok=True)


def num(key, default=None, d=None, positive=False, allow_zero=True, lo=None, hi=None):
    d = req if d is None else d
    v = d.get(key, default)
    if v is None:
        fail(f"{key} is required")
    try:
        v = float(v)
    except (TypeError, ValueError):
        fail(f"{key} must be a number, got {v!r}")
    if not math.isfinite(v) or (positive and (v < 0 or (v == 0 and not allow_zero))):
        fail(f"{key} must be a positive number, got {v}")
    if (lo is not None and v < lo) or (hi is not None and v > hi):
        fail(f"{key} must be between {lo} and {hi}, got {v}")
    return v


# ---------------------------------------------------------------- physics kernels

def disc_fraction(R, w, d):
    """Fraction of a Gaussian beam (1/e^2 radius w) on a disc of radius R, d off its axis (exact)."""
    s = w / 2.0
    d = np.asarray(d, float)
    return stats.ncx2.cdf((R / s) ** 2, 2, np.maximum((d / s) ** 2, 1e-300))


def disc_fraction_quadrature(R, w, d, n=4000):
    """The same by direct polar quadrature over the disc (for the selftest)."""
    s = w / 2.0
    r = (np.arange(n) + 0.5) / n * R
    th = (np.arange(2 * n) + 0.5) / (2 * n) * 2 * math.pi
    Rr, Th = np.meshgrid(r, th, indexing="ij")
    x, y = Rr * np.cos(Th) - d, Rr * np.sin(Th)
    dens = np.exp(-(x * x + y * y) / (2 * s * s)) / (2 * math.pi * s * s)
    return float(np.sum(dens * Rr) * (R / n) * (2 * math.pi / (2 * n)))


def phase_shape(alpha, q):
    """Intensity per unit scattered flux at phase angle alpha: Lambert sphere mixed with isotropic."""
    a = np.asarray(alpha, float)
    lam = 2.0 * (np.sin(a) + (math.pi - a) * np.cos(a)) / (3.0 * math.pi ** 2)
    return (1.0 - q) * lam + q / (4.0 * math.pi)


def lens_area(r1, r2, d):
    """Overlap area of two discs (radii r1, r2, centres d apart)."""
    r1, r2, d = np.broadcast_arrays(np.asarray(r1, float), np.asarray(r2, float), np.asarray(d, float))
    out = np.zeros(d.shape)
    full = d <= np.abs(r1 - r2)
    out[full] = math.pi * np.minimum(r1, r2)[full] ** 2
    part = (~full) & (d < r1 + r2)
    if np.any(part):
        a, b, c = r1[part], r2[part], d[part]
        c1 = np.clip((c * c + a * a - b * b) / (2 * c * a), -1, 1)
        c2 = np.clip((c * c + b * b - a * a) / (2 * c * b), -1, 1)
        k = np.sqrt(np.maximum((-c + a + b) * (c + a - b) * (c - a + b) * (c + a + b), 0))
        out[part] = a * a * np.arccos(c1) + b * b * np.arccos(c2) - 0.5 * k
    return out


def fresnel_normal(n):
    return ((n - 1.0) / (n + 1.0)) ** 2


def heat_rise(P_abs, R_m, k_air, Nu):
    return P_abs / (2.0 * math.pi * Nu * k_air * R_m)


def segment_board_block(A, B, box):
    """True where the segment A -> B (B an array of points) crosses a board inside its extent."""
    B = np.atleast_2d(B)
    blocked = np.zeros(len(B), bool)
    for zb in (box["board_z"], -box["board_z"]):
        dz = B[:, 2] - A[2]
        with np.errstate(divide="ignore", invalid="ignore"):
            s = (zb - A[2]) / dz
        ok = np.isfinite(s) & (s > 1e-9) & (s < 1 - 1e-9)
        s = np.where(ok, s, 0.0)
        X = A[0] + s * (B[:, 0] - A[0])
        Y = A[1] + s * (B[:, 1] - A[1])
        blocked |= ok & (np.abs(X) <= box["board_hx"]) & (np.abs(Y) <= box["board_hy"])
    return blocked


def ray_end(P, u, box):
    """Where a ray from P (inside) along u leaves the box: 'board' or 'wall'."""
    ts = []
    for k, lim in ((0, box["wall_x"]), (1, box["wall_y"])):
        if abs(u[k]) > 1e-15:
            ts.append(((math.copysign(lim, u[k]) - P[k]) / u[k], "wall"))
    if abs(u[2]) > 1e-15:
        t = (math.copysign(box["board_z"], u[2]) - P[2]) / u[2]
        Q = P + t * u
        kind = "board" if (abs(Q[0]) <= box["board_hx"] and abs(Q[1]) <= box["board_hy"]) else "wall"
        ts.append((t, kind))
    ts = [x for x in ts if x[0] > 0]
    return min(ts)[1] if ts else "wall"


def projector_paths(A, S, R, w, delta, box, chunk=384):
    """For one projector at A and every site S_i as the target, with every other site loaded:
    reach (fraction of the beam on the target), the fraction escaping through a wall (before the
    wall's T), and how the beam ends."""
    N = len(S)
    reach = np.zeros(N)
    esc = np.zeros(N)
    end = np.empty(N, object)
    f_t = float(disc_fraction(R, w, delta))
    cut = R + 2.5 * w
    blocked_board = segment_board_block(A, S, box)
    rel = S - A
    for c0 in range(0, N, chunk):
        idx = np.arange(c0, min(N, c0 + chunk))
        V = S[idx] - A
        L = np.linalg.norm(V, axis=1)
        U = V / L[:, None]
        T = U @ rel.T  # (chunk, N): along-beam position of every site
        D2 = np.einsum("ij,ij->i", rel, rel)[None, :] - T * T
        D = np.sqrt(np.maximum(D2, 0))
        near = (D < cut) & (T > 0)
        near[np.arange(len(idx)), idx] = False
        lf = np.zeros_like(D)
        if np.any(near):
            f = disc_fraction(R, w, D[near])
            lf[near] = np.log1p(-np.minimum(f, 1 - 1e-15))
        before = np.sum(np.where(T < L[:, None], lf, 0.0), axis=1)
        after = np.sum(np.where(T > L[:, None], lf, 0.0), axis=1)
        reach[idx] = np.exp(before) * f_t
        for a, i in enumerate(idx):
            end[i] = ray_end(S[i], U[a], box)
        wall = np.array([end[i] == "wall" for i in idx])
        esc[idx] = np.exp(before) * (1 - f_t) * np.exp(after) * wall
    reach[blocked_board] = 0.0
    esc[blocked_board] = 0.0
    return reach, esc, end


def pair_crosstalk(A, i, S, R, w, delta, P_in):
    """Power (same unit as P_in) landing on each other site from projector A's beam aimed at site
    i, in beam order: what the spheres in front take, and what the spheres behind take of the
    spill."""
    V = S[i] - A
    L = np.linalg.norm(V)
    u = V / L
    rel = S - A
    t = rel @ u
    d = np.sqrt(np.maximum(np.einsum("ij,ij->i", rel, rel) - t * t, 0))
    cand = np.where((d < R + 2.5 * w) & (t > 0))[0]
    cand = cand[cand != i]
    order = cand[np.argsort(t[cand])]
    out = {}
    P = P_in
    f_t = float(disc_fraction(R, w, delta))
    passed = False
    for j in order:
        if not passed and t[j] > L:
            P *= 1 - f_t
            passed = True
        fj = float(disc_fraction(R, w, d[j]))
        out[int(j)] = P * fj
        P *= 1 - fj
    return out


def eye_cover(E, targets, S, R, box, chunk=256):
    """For an eye at E: fraction of each target sphere left uncovered (0 if a board hides it)."""
    E = np.asarray(E, float)
    rel = S - E
    D = np.linalg.norm(rel, axis=1)
    Uall = rel / D[:, None]
    ang = np.arcsin(np.minimum(R / D, 1.0))
    unc = np.ones(len(targets))
    hid = segment_board_block(E, S[targets], box)
    for c0 in range(0, len(targets), chunk):
        tt = targets[c0:c0 + chunk]
        cosv = np.clip(Uall[tt] @ Uall.T, -1, 1)
        th = np.arccos(cosv)
        front = (D[None, :] < D[tt][:, None]) & (th < ang[tt][:, None] + ang[None, :])
        front[np.arange(len(tt)), tt] = False
        cov = np.zeros(len(tt))
        rows, cols = np.nonzero(front)
        if len(rows):
            ar = lens_area(ang[tt][rows], ang[cols], th[rows, cols]) / (math.pi * ang[tt][rows] ** 2)
            np.add.at(cov, rows, ar)
        unc[c0:c0 + len(tt)] = np.clip(1 - cov, 0, 1)
    unc[hid] = 0.0
    return unc, hid


# ---------------------------------------------------------------- modes

mode = req.get("mode", "display")
values = {"mode": mode}

if mode == "beam":
    errs = []
    for Rw in (0.5, 1.0, 2.0):
        exact = 1 - math.exp(-2 * Rw * Rw)
        errs.append(abs(float(disc_fraction(Rw, 1.0, 0.0)) - exact) / exact)
    values["axis_worst_rel_err"] = max(errs)
    off = []
    for d in (0.35, 0.7, 1.4):
        q = disc_fraction_quadrature(1.0, 1.0, d)
        off.append(abs(float(disc_fraction(1.0, 1.0, d)) - q) / q)
    values["offaxis_worst_rel_err"] = max(off)
    values["far_fraction"] = float(disc_fraction(0.5, 0.4, 3.0))

elif mode == "sphere":
    # A Lambertian sphere tessellated finely, lit along -x (source at +x): its intensity toward
    # phase angle alpha (in the x-y plane) against the closed form, and the closed form's flux.
    n_th, n_ph = 600, 1200
    th = (np.arange(n_th) + 0.5) / n_th * math.pi
    ph = (np.arange(n_ph) + 0.5) / n_ph * 2 * math.pi
    TH, PH = np.meshgrid(th, ph, indexing="ij")
    nrm = np.stack([np.sin(TH) * np.cos(PH), np.sin(TH) * np.sin(PH), np.cos(TH)], -1)
    dA = np.sin(TH) * (math.pi / n_th) * (2 * math.pi / n_ph)  # R = 1
    s = np.array([1.0, 0, 0])
    E, rho = 1.0, 1.0
    cin = np.maximum(nrm @ s, 0)
    Lrad = rho * E * cin / math.pi
    Phi = E * math.pi  # intercepted flux, R = 1
    worst = 0.0
    for adeg in (0, 45, 90, 135, 180):
        a = math.radians(adeg)
        v = np.array([math.cos(a), math.sin(a), 0])
        num_I = float(np.sum(Lrad * np.maximum(nrm @ v, 0) * dA))
        cf = float(phase_shape(a, 0.0)) * rho * Phi
        worst = max(worst, abs(num_I - cf) / (float(phase_shape(0.0, 0.0)) * rho * Phi))
    values["intensity_worst_err_rel_headon"] = worst
    al = (np.arange(200000) + 0.5) / 200000 * math.pi
    for q, key in ((0.0, "flux_lambert"), (0.5, "flux_mix"), (1.0, "flux_isotropic")):
        values[key] = float(np.sum(phase_shape(al, q) * 2 * math.pi * np.sin(al)) * (math.pi / 200000))

elif mode == "poisson":
    # Thin beams through spheres scattered at random: the fraction that gets through a length L
    # without touching one is exp(-n pi R^2 L) (Beer-Lambert for a Poisson field).
    rng = np.random.default_rng(int(num("seed", 7)))
    R, Lbox = 0.5, 200.0
    mfp = num("mfp_mm", 60.0, positive=True, allow_zero=False)
    nden = 1.0 / (mfp * math.pi * R * R)
    Ns = rng.poisson(nden * Lbox ** 3)
    S = rng.uniform(-Lbox / 2, Lbox / 2, (Ns, 3))
    lines = int(num("lines", 4000, positive=True, allow_zero=False))
    clear = 0
    for _ in range(lines):
        A = rng.uniform(-40, 40, 3)
        u = rng.normal(size=3)
        u /= np.linalg.norm(u)
        B = A + mfp * u
        rel = S - A
        t = rel @ u
        d2 = np.einsum("ij,ij->i", rel, rel) - t * t
        hit = np.any((t > 0) & (t < mfp) & (d2 < R * R))
        clear += 0 if hit else 1
    w = R / 200.0  # the instrument's beam model in the thin-beam limit, on one line through a sphere
    values["clear_fraction"] = clear / lines
    values["beer_lambert"] = math.exp(-1.0)
    values["spheres"] = int(Ns)
    values["thin_beam_on_sphere"] = float(disc_fraction(R, w, 0.4 * R))
    values["thin_beam_off_sphere"] = float(disc_fraction(R, w, 1.1 * R))

elif mode == "walls":
    values["fresnel_R_acrylic"] = fresnel_normal(1.49)
    # An unlit white sphere behind tinted walls, 300 lx, no ports: rho E T^2 / pi.
    rho, E, T = 0.9, 300.0, 0.3
    values["unlit_luminance"] = rho * E * T / math.pi * T
    values["unlit_luminance_closed"] = rho * E * T * T / math.pi
    # Conduction from a 1 mm sphere in still air (Nu = 2), 1 mW absorbed: P / (4 pi k R).
    values["heat_rise_K"] = heat_rise(1e-3, 0.5e-3, 0.0262, 2.0)
    values["heat_rise_closed_K"] = 1e-3 / (4 * math.pi * 0.0262 * 0.5e-3)
    # Overlap of two equal discs of radius 1 at distance 1 (closed form 2 pi/3 - sqrt(3)/2).
    values["lens_equal"] = float(lens_area(1.0, 1.0, 1.0))
    values["lens_equal_closed"] = 2 * math.pi / 3 - math.sqrt(3) / 2

elif mode in ("display", "pair"):
    # ---------------- inputs
    sph = req.get("sphere", {}) or {}
    R = num("radius_mm", 0.5, sph, positive=True, allow_zero=False)
    rho = num("albedo", 0.95, sph, lo=0, hi=1)
    q_iso = num("isotropic_fraction", 0.0, sph, lo=0, hi=1)
    a_abs = num("absorbed_fraction", 0.05, sph, lo=0, hi=1)
    dens = num("density_kg_m3", 25.0, sph, positive=True, allow_zero=False)
    grip_g = num("grip_g", 1.0, sph, positive=True, allow_zero=False)
    beam = req.get("beam", {}) or {}
    w = num("waist_mm", 0.4, beam, positive=True, allow_zero=False)
    delta = num("pointing_error_mm", 0.0, beam, positive=True)
    reach_min = num("reach_min", 0.5, beam, lo=0, hi=1)
    per_sphere = int(num("per_sphere", 3, beam, positive=True, allow_zero=False))
    exit_limit = beam.get("exit_limit_mW")
    exit_limit = None if exit_limit is None else num("exit_limit_mW", None, beam, positive=True)

    bx = req.get("box", {}) or {}
    box = {"board_z": num("board_z_mm", 30.0, bx, positive=True, allow_zero=False),
           "board_hx": num("board_hx_mm", 84.0, bx, positive=True, allow_zero=False),
           "board_hy": num("board_hy_mm", 126.0, bx, positive=True, allow_zero=False),
           "wall_x": num("wall_x_mm", 84.0, bx, positive=True, allow_zero=False),
           "wall_y": num("wall_y_mm", 126.0, bx, positive=True, allow_zero=False)}
    T = num("wall_transmittance", 0.3, bx, lo=0, hi=1)
    n_wall = num("wall_index", 1.49, bx, positive=True, allow_zero=False)
    f_port = num("port_fraction", 0.0, bx, lo=0, hi=1)
    rho_board = num("board_reflectance", 0.3, bx, lo=0, hi=1)
    room = req.get("room", {}) or {}
    E_amb = num("illuminance_lx", 300.0, room, positive=True)
    rho_room = num("reflectance", 0.5, room, lo=0, hi=1)
    k_air = num("air_conductivity_W_mK", 0.0262, positive=True, allow_zero=False)
    Nu = num("nusselt", 2.0, positive=True, allow_zero=False)

    if req.get("sites_file"):
        rows = list(csv.DictReader(open(req["sites_file"])))
        try:
            S = np.array([[float(r["x_mm"]), float(r["y_mm"]), float(r["z_mm"])] for r in rows])
        except (KeyError, ValueError) as e:
            fail(f"sites_file: needs columns x_mm, y_mm, z_mm ({e})", "a levitator run's traps.csv has them")
    elif req.get("sites"):
        S = np.array(req["sites"], float)
    else:
        fail("give sites (a list of [x, y, z] in mm) or sites_file (a CSV with x_mm, y_mm, z_mm)")
    if S.ndim != 2 or S.shape[1] != 3 or len(S) < 1:
        fail("sites must be a list of [x, y, z] in mm")
    N = len(S)
    if np.any(np.abs(S[:, 2]) + R > box["board_z"]) or np.any(np.abs(S[:, 0]) + R > box["wall_x"]) or np.any(np.abs(S[:, 1]) + R > box["wall_y"]):
        fail("a site lies outside the box (boards at +-board_z_mm, walls at +-wall_x_mm, +-wall_y_mm)")

    projs = req.get("projectors") or []
    if not projs:
        fail("give projectors: a list of {name, position_mm: [x, y, z], power_mW, scan: vector|raster, ...}")
    PJ = []
    for k, p in enumerate(projs):
        pos = np.array(p.get("position_mm", []), float)
        if pos.shape != (3,):
            fail(f"projector {k}: position_mm must be [x, y, z]")
        if abs(pos[0]) < box["wall_x"] and abs(pos[1]) < box["wall_y"] and abs(pos[2]) < box["board_z"]:
            fail(f"projector {k}: it is inside the box; put it outside a wall")
        scan = p.get("scan", "vector")
        if scan not in ("vector", "raster"):
            fail(f"projector {k}: scan must be vector or raster")
        PJ.append({"name": str(p.get("name", f"P{k + 1}")), "pos": pos, "P_W": num("power_mW", 20.0, p, positive=True) * 1e-3,
                   "eff": num("efficacy_lm_W", 250.0, p, positive=True), "scan": scan,
                   "dwell": num("dwell_efficiency", 0.8, p, lo=0, hi=1),
                   "frame": num("frame_area_mm2", 12000.0, p, positive=True, allow_zero=False)})
    NP = len(PJ)

    lit = np.array(sorted(set(int(i) for i in (req.get("lit") or []))), int)
    if len(lit) and (lit.min() < 0 or lit.max() >= N):
        fail(f"lit: site indices run from 0 to {N - 1}")
    colors = req.get("colors") or {}

    eyes = req.get("eyes") or []

    # ---------------- every projector to every site (lattice fully loaded)
    REACH = np.zeros((NP, N))
    ESC = np.zeros((NP, N))
    ENDB = np.zeros((NP, N), bool)
    for j, p in enumerate(PJ):
        r_, e_, end_ = projector_paths(p["pos"], S, R, w, delta, box)
        REACH[j], ESC[j] = r_, e_
        ENDB[j] = np.array([x == "board" for x in end_])
    EXIT_PEAK_mW = np.array([p["P_W"] * 1e3 for p in PJ])[:, None] * ESC * T
    OK = REACH >= reach_min
    OKX = OK if exit_limit is None else OK & (EXIT_PEAK_mW <= exit_limit)
    best = REACH.max(0)
    bestx = np.where(OKX, REACH, 0).max(0)
    values["sites_n"] = N
    values["projectors_n"] = NP
    values["reach_fraction"] = float(np.mean(bestx >= reach_min))
    values["reach_fraction_any_exit"] = float(np.mean(best >= reach_min))
    values["reach_worst"] = float(bestx.min())
    values["reach_median"] = float(np.median(bestx))
    values["two_projector_fraction"] = float(np.mean(OKX.sum(0) >= 2))
    values["fresnel_R"] = fresnel_normal(n_wall)
    values["ghost_ratio"] = fresnel_normal(n_wall)

    # ---------------- assignment for the lit image
    dirs = np.zeros((NP, N, 3))
    for j, p in enumerate(PJ):
        V = S - p["pos"]
        dirs[j] = V / np.linalg.norm(V, axis=1)[:, None]
    assign = {}
    for i in lit:
        cand = list(np.where(OKX[:, i])[0])
        chosen = []
        if cand:
            chosen.append(max(cand, key=lambda j: REACH[j, i]))
            while len(chosen) < per_sphere:
                rest = [j for j in cand if j not in chosen]
                if not rest:
                    break
                score = lambda j: min(math.acos(max(-1, min(1, float(dirs[j, i] @ dirs[c, i])))) for c in chosen)
                nxt = max(rest, key=score)
                chosen.append(nxt)
        assign[int(i)] = chosen
    load = np.zeros(NP, int)
    for i, ch in assign.items():
        for j in ch:
            load[j] += 1
    P_avg = np.zeros((NP, N))  # W arriving at the beam's start for (projector, sphere), time average
    P_peak = np.zeros((NP, N))
    for i, ch in assign.items():
        for j in ch:
            p = PJ[j]
            if p["scan"] == "vector":
                P_avg[j, i] = p["P_W"] * p["dwell"] / load[j]
                P_peak[j, i] = p["P_W"]
            else:
                P_avg[j, i] = P_peak[j, i] = p["P_W"] * (math.pi * w * w / 2) / p["frame"]
    on_W = (P_avg * REACH).sum(0)  # W intercepted by each sphere
    flux = (P_avg * REACH * np.array([p["eff"] for p in PJ])[:, None]).sum(0)  # lm

    # Crosstalk: beams' shares on other spheres, plus light scattered by lit spheres.
    stray_lm = np.zeros(N)
    for i, ch in assign.items():
        for j in ch:
            if P_avg[j, i] <= 0:
                continue
            for k, Pw in pair_crosstalk(PJ[j]["pos"], i, S, R, w, delta, P_avg[j, i] * PJ[j]["eff"]).items():
                stray_lm[k] += Pw
    lit_mask = np.zeros(N, bool)
    lit_mask[lit] = True
    if len(lit):
        Ls = S[lit]
        for c0 in range(0, N, 512):
            Sk = S[c0:c0 + 512]
            d2 = ((Sk[:, None, :] - Ls[None, :, :]) ** 2).sum(-1)
            d2 = np.where(d2 < 1e-12, np.inf, d2)
            stray_lm[c0:c0 + 512] += (rho * flux[lit][None, :] * R * R / (4 * d2)).sum(1)

    R_m = R * 1e-3
    disc_m2 = math.pi * R_m ** 2
    # Head-on intensity (cd) of a sphere lit from several directions: the sum of each source's.
    I0 = rho * flux * float(phase_shape(0.0, q_iso))
    L0 = I0 / disc_m2
    stray_L = rho * stray_lm * float(phase_shape(0.0, q_iso)) / disc_m2
    unlit = ~lit_mask
    med_L0 = float(np.median(L0[lit])) if len(lit) else 0.0
    values["lit_n"] = int(len(lit))
    values["unreached_lit_n"] = int(sum(1 for i in lit if not assign[int(i)]))
    values["median_lit_luminance_headon"] = med_L0
    values["crosstalk_ratio"] = float(stray_L[unlit].max() / med_L0) if (len(lit) and unlit.any() and med_L0 > 0) else 0.0
    # Eye safety: the strongest beam leaving the box while lighting this image (peak power).
    used = P_peak > 0
    values["max_exit_mW_peak"] = float(np.max(np.where(used, EXIT_PEAK_mW, 0))) if used.any() else 0.0
    values["exit_beams_over_limit"] = int(np.sum(used & (EXIT_PEAK_mW > (exit_limit if exit_limit else 1.0))))
    # Heat and push (average power).
    P_abs = a_abs * on_W
    values["max_dT_K"] = float(heat_rise(P_abs.max(), R_m, k_air, Nu)) if len(lit) else 0.0
    mass = dens * 4.0 / 3.0 * math.pi * R_m ** 3
    values["light_force_over_grip"] = float(2 * on_W.max() / C_LIGHT / (grip_g * mass * G0)) if len(lit) else 0.0
    values["max_sphere_power_mW"] = float(on_W.max() * 1e3) if len(lit) else 0.0
    values["projectors"] = {p["name"]: {"spheres": int(load[j]), "power_mW": p["P_W"] * 1e3, "scan": p["scan"],
                                        "mean_on_sphere_mW": float((P_avg[j] * REACH[j])[P_avg[j] > 0].mean() * 1e3) if load[j] else 0.0,
                                        "max_exit_mW_peak": float(np.max(np.where(used[j], EXIT_PEAK_mW[j], 0))) if used[j].any() else 0.0,
                                        "reach_fraction": float(np.mean(OKX[j]))} for j, p in enumerate(PJ)}

    # ---------------- room light
    E_in = E_amb * (T * (1 - f_port) + f_port)
    L_room = rho_room * E_amb / math.pi
    L_unlit = rho * E_in / math.pi * T
    L_through = L_room * T * T
    L_board = rho_board * E_in / math.pi * T
    L_veil = L_room * fresnel_normal(n_wall) * (1 + T * T)
    background = max(L_unlit, L_through, L_board) + L_veil
    values["room"] = {"inside_lx": E_in, "unlit_sphere": L_unlit, "room_through_box": L_through, "board": L_board,
                      "wall_reflection": L_veil, "background": background}

    # ---------------- eyes
    seen_min = num("seen_min", 0.5)
    phase_min = num("phase_min", 0.25)
    eye_rows = {}
    groups = {}
    seen_store = {}
    for e in eyes:
        name = str(e.get("name"))
        E = np.array(e.get("position_mm"), float)
        grp = str(e.get("group", "eyes"))
        if not len(lit):
            break
        unc, hid = eye_cover(E, lit, S, R, box)
        # Brightness toward the eye from each source, relative to head-on.
        v = E[None, :] - S[lit]
        v /= np.linalg.norm(v, axis=1)[:, None]
        I_eye = np.zeros(len(lit))
        for j in range(NP):
            pj = P_avg[j, lit] * REACH[j, lit] * PJ[j]["eff"]
            if not np.any(pj > 0):
                continue
            back = -dirs[j, lit]  # from the sphere back toward the projector
            alpha = np.arccos(np.clip(np.einsum("ij,ij->i", back, v), -1, 1))
            I_eye += rho * pj * phase_shape(alpha, q_iso)
        with np.errstate(invalid="ignore", divide="ignore"):
            prat = np.where(I0[lit] > 0, I_eye / I0[lit], 0.0)
        good = (unc >= seen_min) & (prat >= phase_min)
        Lseen = (I_eye / disc_m2 + rho * E_in / math.pi) * T + L_veil
        vis = unc >= seen_min
        med_seen = float(np.median(Lseen[vis])) if vis.any() else 0.0
        row = {"group": grp, "seen_fraction": float(np.mean(good)), "uncovered_fraction": float(np.mean(vis)),
               "phase_ok_fraction": float(np.mean(prat >= phase_min)), "hidden_by_board": float(np.mean(hid)), "hidden_by_spheres": float(np.mean((unc == 0) & ~hid)),
               "median_lit_seen": med_seen, "contrast": med_seen / background if background > 0 else None,
               "x_mm": E[0], "y_mm": E[1], "z_mm": E[2]}
        eye_rows[name] = row
        seen_store[name] = (E, unc, Lseen, good)
        g = groups.setdefault(grp, {"worst_seen_fraction": 1.0, "worst_contrast": float("inf"), "worst_seen_eye": None, "worst_contrast_eye": None})
        if row["seen_fraction"] < g["worst_seen_fraction"] or g["worst_seen_eye"] is None:
            g["worst_seen_fraction"], g["worst_seen_eye"] = row["seen_fraction"], name
        if row["contrast"] is not None and row["contrast"] < g["worst_contrast"]:
            g["worst_contrast"], g["worst_contrast_eye"] = row["contrast"], name
    values["eyes"] = eye_rows
    values["groups"] = groups
    if groups:
        values["worst_seen_fraction"] = min(g["worst_seen_fraction"] for g in groups.values())
        values["worst_contrast"] = min(g["worst_contrast"] for g in groups.values())

    # ---------------- files
    with open("out/spheres.csv", "w", newline="") as fh:
        wtr = csv.writer(fh)
        wtr.writerow(["site", "x_mm", "y_mm", "z_mm", "best_reach", "projectors_reaching", "lit", "served_by", "on_sphere_mW", "flux_lm", "headon_luminance", "stray_luminance", "dT_K"])
        for i in range(N):
            wtr.writerow([i, *S[i], round(float(bestx[i]), 6), int(OKX[:, i].sum()), int(lit_mask[i]),
                          " ".join(PJ[j]["name"] for j in assign.get(i, [])), on_W[i] * 1e3, flux[i], L0[i], stray_L[i],
                          heat_rise(a_abs * on_W[i], R_m, k_air, Nu)])
    with open("out/eyes.csv", "w", newline="") as fh:
        cols = ["group", "seen_fraction", "uncovered_fraction", "phase_ok_fraction", "hidden_by_board", "hidden_by_spheres", "median_lit_seen", "contrast", "x_mm", "y_mm", "z_mm"]
        wtr = csv.writer(fh)
        wtr.writerow(["eye"] + cols)
        for k, r in eye_rows.items():
            wtr.writerow([k] + [r[c] for c in cols])

    # ---------------- pictures from the eyes (true angular sizes, one exposure per picture)
    render = set(str(x) for x in (req.get("render_eyes") or []))
    if render and seen_store:
        try:
            import matplotlib
            matplotlib.use("Agg")
            import matplotlib.pyplot as plt
            from matplotlib.collections import PatchCollection
            from matplotlib.patches import Circle, Polygon

            Wpx, Hpx = 1600, 900
            fov = math.radians(num("fov_deg", 34.0))
            f_px = (Wpx / 2) / math.tan(fov / 2)

            def tone(L, Lw):
                v = np.clip(np.asarray(L, float) / Lw, 0, 1) ** (1 / 2.2)
                return v

            for name in render:
                if name not in seen_store:
                    continue
                E, unc, Lseen, good = seen_store[name]
                fwd = -E / np.linalg.norm(E)
                right = np.cross(fwd, [0, 0, 1.0])
                right /= np.linalg.norm(right)
                up = np.cross(right, fwd)

                def proj(P):
                    P = np.atleast_2d(P) - E
                    zc = P @ fwd
                    return np.stack([Wpx / 2 + f_px * (P @ right) / zc, Hpx / 2 - f_px * (P @ up) / zc], -1), zc

                Lw = 1.25 * max(np.median(Lseen[unc >= seen_min]) if np.any(unc >= seen_min) else background * 5, background * 2)
                fig = plt.figure(figsize=(Wpx / 100, Hpx / 100), dpi=100)
                ax = fig.add_axes([0, 0, 1, 1])
                ax.set_xlim(0, Wpx)
                ax.set_ylim(Hpx, 0)
                ax.axis("off")
                g_room = float(tone(L_room, Lw))
                ax.add_patch(Polygon([[0, 0], [Wpx, 0], [Wpx, Hpx], [0, Hpx]], color=(g_room,) * 3))
                hx, hy, hz = box["wall_x"], box["wall_y"], box["board_z"]
                corners = np.array([[sx * hx, sy * hy, sz * hz] for sx in (-1, 1) for sy in (-1, 1) for sz in (-1, 1)])
                c2, _ = proj(corners)
                from scipy.spatial import ConvexHull
                hull = ConvexHull(c2)
                g_box = float(tone(L_through + L_veil, Lw))
                ax.add_patch(Polygon(c2[hull.vertices], color=(g_box,) * 3))

                def board(zb):
                    b = np.array([[-box["board_hx"], -box["board_hy"], zb], [box["board_hx"], -box["board_hy"], zb],
                                  [box["board_hx"], box["board_hy"], zb], [-box["board_hx"], box["board_hy"], zb]])
                    p2, _ = proj(b)
                    gb = float(tone(L_board + L_veil, Lw))
                    ax.add_patch(Polygon(p2, color=(gb * 0.9, gb * 0.92, gb), zorder=3 if zb > 0 and E[2] > zb else 1))

                board(-box["board_z"])
                p2, zc = proj(S)
                order = np.argsort(-zc)
                lit_pos = {int(i): a for a, i in enumerate(lit)}
                circles, cols = [], []
                g_unlit = float(tone(L_unlit + L_veil, Lw))
                for i in order:
                    rpx = max(f_px * R / zc[i], 0.8)
                    if i in lit_pos:
                        a = lit_pos[i]
                        rgb = np.array(colors.get(str(i), colors.get("default", [1.0, 1.0, 1.0])), float)
                        gv = float(tone(Lseen[a], Lw))
                        cols.append(tuple(np.clip(rgb * gv + (1 - rgb) * gv * 0.15, 0, 1)))
                    else:
                        cols.append((g_unlit,) * 3)
                    circles.append(Circle((p2[i, 0], p2[i, 1]), rpx))
                pc = PatchCollection(circles, facecolors=cols, edgecolors="none", zorder=2)
                ax.add_collection(pc)
                board(box["board_z"])
                ax.text(14, Hpx - 18, f"{name}: eye at ({E[0]:.0f}, {E[1]:.0f}, {E[2]:.0f}) mm, {math.degrees(fov):.0f} deg wide; "
                        f"spheres at true size; white = {Lw:.0f} (luminance units of the run)", color=(0.85, 0.85, 0.85), fontsize=10, zorder=5)
                fig.savefig(f"out/view_{name}.png", dpi=100, facecolor="black")
                plt.close(fig)
        except Exception as e:  # a picture is not worth failing a run for
            values["picture_error"] = str(e)

    # ---------------- 3D scene
    try:
        sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "_lib"))
        from bench_scene import Builder, Scene, box as sbox, sphere

        sc = Scene(f"optics, {N} spheres, {len(lit)} lit", "1")
        to_view = lambda p: [p[0], p[2], -p[1]]
        bb = Builder()
        for zb in (box["board_z"] + 1.0, -box["board_z"] - 1.0):
            prim, _ = sbox(to_view([0, 0, zb]), np.eye(3), [box["board_hx"], 1.0, box["board_hy"]], (40, 44, 52))
            bb.add(prim)
        bb.into(sc, "boards", finish=(0.5, 0.5))
        bu, bl = Builder(), Builder()
        for i in range(N):
            if lit_mask[i]:
                rgb = np.array(colors.get(str(i), colors.get("default", [1.0, 1.0, 1.0])), float)
                bl.add(sphere(to_view(S[i]), R * 1.6, tuple(int(255 * c) for c in rgb), rings=6, segments=8))
            else:
                bu.add(sphere(to_view(S[i]), R, (70, 72, 78), rings=4, segments=6))
        bu.into(sc, "unlit spheres", finish=(0.0, 0.6))
        bl.into(sc, "lit spheres")
        bp = Builder()
        for p in PJ:
            bp.add(sphere(to_view(p["pos"]), 4.0, (230, 200, 60), rings=6, segments=8))
        bp.into(sc, "projectors", finish=(0.3, 0.4))
        segs = []
        for n_, (i, ch) in enumerate(assign.items()):
            if n_ > 300:
                break
            for j in ch:
                segs += [to_view(PJ[j]["pos"]), to_view(S[i])]
        if segs:
            sc.line_set("beams", np.array(segs), (255, 120, 60))
        edges = []
        hx, hy, hz = box["board_hx"], box["board_hy"], box["board_z"]
        for zb in (hz, -hz):
            c = [[-hx, -hy, zb], [hx, -hy, zb], [hx, hy, zb], [-hx, hy, zb]]
            for a in range(4):
                edges += [to_view(c[a]), to_view(c[(a + 1) % 4])]
        wx, wy = box["wall_x"], box["wall_y"]
        for sx in (-1, 1):
            for sy in (-1, 1):
                edges += [to_view([sx * wx, sy * wy, -hz]), to_view([sx * wx, sy * wy, hz])]
        sc.line_set("boards and walls", np.array(edges), (90, 96, 110))
        open("out/scene.glb", "wb").write(sc.to_glb())
    except Exception as e:
        values["scene_error"] = str(e)

    if mode == "pair":
        # Known answer: two spheres on the beam axis, the far one the target, projector on the axis.
        f0 = float(disc_fraction(R, w, 0.0))
        fd = float(disc_fraction(R, w, delta))
        values["reach_far_closed"] = (1 - f0) * fd
        values["reach_far"] = float(REACH[0, 1])
        values["exit_far_closed_mW"] = PJ[0]["P_W"] * 1e3 * (1 - f0) * (1 - fd) * T
        values["exit_far_mW"] = float(EXIT_PEAK_mW[0, 1])
        values["seen_side"] = eye_rows.get("side", {}).get("seen_fraction")
        values["seen_behind"] = eye_rows.get("behind", {}).get("seen_fraction")
else:
    fail(f"mode {mode!r}: give display, or a check: beam, sphere, poisson, walls, pair")

json.dump({"values": clean(values)}, open("result.json", "w"), indent=1)
