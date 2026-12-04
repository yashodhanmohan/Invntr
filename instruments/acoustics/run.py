# /// script
# requires-python = ">=3.11"
# dependencies = ["numpy==2.3.2", "scipy==1.16.1", "matplotlib==3.10.0"]
# ///
"""Bench instrument `acoustics`: airborne ultrasound from arrays of piston transducers, and what it
does to small objects held in it (acoustic levitation).

The field. Each transducer is a baffled piston of radius `a` driven at frequency f; its pressure at
r is p_j(r) = A D(theta) / d exp(i (phi_j + k d)), with d = |r - r_j|, theta the angle from the
piston's axis, D(theta) = 2 J1(k a sin theta) / (k a sin theta) (the far-field piston directivity)
and A the transducer's on-axis amplitude times distance (`p0_Pa_m`: pressure amplitude in Pa at
1 m). Fields add (linear acoustics, time e^{-i w t}). Reflections between arrays and from walls are
NOT modelled (the usual model of phased-array levitators, e.g. Marzo et al. 2015).

The force on a small sphere. Gor'kov's potential (rigid or fluid sphere, radius R << wavelength):
U = (pi/3) R^3 f1 |P|^2 / (rho c^2) - pi R^3 f2 |grad P|^2 / (2 w^2 rho), F = -grad U,
f1 = 1 - (rho c^2)/(rho_p c_p^2), f2 = 2 (rho_p - rho) / (2 rho_p + rho). Gradients by central
differences (step lambda/400). Its error at the design size is measured, not assumed: `exact`
computes the radiation force on a rigid sphere in a plane standing wave from the partial-wave
solution (incident + scattered field on the sphere, the second-order pressure
<p^2>/(2 rho c^2) - rho <v^2>/2 integrated over the surface by Gauss-Legendre), any k R.

Modes:
  levitator   opposed flat arrays (top facing down, bottom facing up), traps at chosen points, each
              a pressure node made by focusing both arrays on it with the bottom array shifted by
              pi. `phasing`: global (every transducer serves every trap: the phases of the summed
              conjugate fields), nearest (each transducer serves its nearest trap in plan: a mosaic
              of local levitators) or tiles (fixed tiles of n x n, each serving the trap over it).
              Per trap: the equilibrium with and without gravity, restoring forces along +-x, +-y,
              +-z, the vertical safety factor (largest upward restoring force / weight), the
              largest lateral acceleration it can give the drop, stiffness and trap frequency, the
              equivalent standing-wave amplitude at the node (|grad P| / k), the drop's deformation
              there (from the exact surface stress, small-deformation theory) and the Gor'kov
              correction. `frames`: a sequence of trap sets (transport, merging): the same per
              frame, and between two traps the barrier that keeps them apart.
              Also: the sound level outside (no enclosure, and through an enclosure wall: mass law
              below the coincidence frequency, Cremer's correction above it), evaporation of the
              drop (Maxwell, d^2 law, Buck vapour pressure, Massman diffusivity) and its heating by
              absorbed light (Nusselt number given).
  piston      one piston: the far-field model against the Rayleigh integral (numerical, on a
              polar grid over the piston face) and, on its axis, against the exact closed form
              |p| = 2 rho c u0 |sin(k (sqrt(z^2 + a^2) - z) / 2)|.
  plane_wave  a plane standing wave p = P cos(k z): the Gor'kov force by the same finite
              differences against the closed form F = pi k R^3 P^2 (f1/3 + f2/2) sin(2 k z) / (rho c^2).
  exact       the partial-wave force on a rigid sphere in that standing wave against Gor'kov.
  focus       one flat array focused on a point (|P| there equals the sum of the transducers'
              amplitudes), and opposed arrays with a pi shift (|P| = 0 at a mid-plane target).
  enclosure   transmission loss of a wall and its coincidence frequency.
  evaporation vapour pressure, diffusivity and the d^2-law lifetime of a drop.
"""
import csv
import json
import math
import os
import sys

import numpy as np
from scipy import optimize, special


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
    return v


req = json.load(open("request.json"))["inputs"]
os.makedirs("out", exist_ok=True)


def num(key, default=None, d=req, positive=False, allow_zero=True):
    v = d.get(key, default)
    if v is None:
        fail(f"{key} is required")
    try:
        v = float(v)
    except (TypeError, ValueError):
        fail(f"{key} must be a number, got {v!r}")
    if not math.isfinite(v) or (positive and (v < 0 or (v == 0 and not allow_zero))):
        fail(f"{key} must be a positive number, got {v}")
    return v


# ---------------------------------------------------------------------------------------------
# The medium and the particle.
mode = req.get("mode", "levitator")
f = num("frequency_Hz", 40000.0, positive=True, allow_zero=False)
rho = num("air_density_kg_m3", 1.204, positive=True, allow_zero=False)
c = num("sound_speed_m_s", 343.2, positive=True, allow_zero=False)
w = 2 * math.pi * f
k = w / c
lam = c / f
G = 9.80665

drop = req.get("drop", {}) or {}
R = num("radius_mm", 0.5, drop, positive=True, allow_zero=False) * 1e-3
rho_p = num("density_kg_m3", 998.0, drop, positive=True, allow_zero=False)
c_p = num("sound_speed_m_s", 1482.0, drop, positive=True, allow_zero=False)
sigma = num("surface_tension_N_m", 0.0728, drop, positive=True, allow_zero=False)
f1 = 1 - (rho * c * c) / (rho_p * c_p * c_p)
f2 = 2 * (rho_p - rho) / (2 * rho_p + rho)
mass = rho_p * 4 / 3 * math.pi * R**3
weight = mass * G


def gorkov_coeffs(Rr=None):
    Rr = R if Rr is None else Rr
    K1 = math.pi / 3 * Rr**3 * f1 / (rho * c * c)
    K2 = math.pi * Rr**3 * f2 / (2 * w * w * rho)
    return K1, K2


# ---------------------------------------------------------------------------------------------
# Transducer arrays.
class Arrays:
    """Positions (N,3) m, axes (N,3) unit, phases (N,), amplitude A (Pa m), radius a (m)."""

    def __init__(self, pos, axis, A, a):
        self.pos = np.asarray(pos, float)
        self.axis = np.asarray(axis, float)
        self.A = A
        self.a = a
        self.phase = np.zeros(len(self.pos))

    def transfer(self, pts):
        """h[j, m]: the complex pressure at point m from transducer j with zero phase."""
        pts = np.atleast_2d(pts)
        d = pts[None, :, :] - self.pos[:, None, :]
        dist = np.linalg.norm(d, axis=2)
        dist = np.maximum(dist, 1e-9)
        cos_t = np.einsum("jmk,jk->jm", d, self.axis) / dist
        sin_t = np.sqrt(np.clip(1 - cos_t**2, 0, 1))
        x = k * self.a * sin_t
        with np.errstate(invalid="ignore", divide="ignore"):
            D = np.where(x < 1e-6, 1.0, 2 * special.j1(x) / x)
        D = np.where(cos_t > 0, D, 0.0)  # baffled: nothing behind the face
        return self.A * D / dist * np.exp(1j * k * dist)

    def field(self, pts, chunk=4000):
        pts = np.atleast_2d(pts)
        out = np.empty(len(pts), complex)
        e = np.exp(1j * self.phase)
        for s in range(0, len(pts), chunk):
            h = self.transfer(pts[s:s + chunk])
            out[s:s + chunk] = e @ h
        return out

    def field_and_grad(self, pts, chunk=2000):
        """Exact analytical P and grad P of the baffled piston array (no singularity at theta = 0)."""
        pts = np.atleast_2d(pts)
        n = len(pts)
        p_out = np.empty(n, complex)
        gp_out = np.empty((n, 3), complex)
        e_ph = np.exp(1j * self.phase)
        ka2 = (k * self.a) ** 2
        for s in range(0, n, chunk):
            e = min(n, s + chunk)
            d = pts[None, s:e, :] - self.pos[:, None, :]
            dist = np.maximum(np.linalg.norm(d, axis=2), 1e-9)
            inv_r = 1.0 / dist
            rhat = d * inv_r[:, :, None]
            cos_t = np.einsum("jmk,jk->jm", rhat, self.axis)
            sin_t = np.sqrt(np.clip(1.0 - cos_t**2, 0.0, 1.0))
            x = k * self.a * sin_t
            with np.errstate(invalid="ignore", divide="ignore"):
                D = np.where(x < 1e-6, 1.0 - x * x / 8.0, 2.0 * special.j1(x) / x)
                j2_x2 = np.where(x < 1e-4, 0.125 - x * x / 96.0, special.jv(2, x) / (x * x))
            vis = cos_t > 0
            D = np.where(vis, D, 0.0)
            j2_x2 = np.where(vis, j2_x2, 0.0)
            w_jm = (e_ph[:, None]) * (self.A * inv_r * np.exp(1j * k * dist))
            p_out[s:e] = np.sum(w_jm * D, axis=0)
            c_rhat = w_jm * (D * (1j * k - inv_r) - 2.0 * ka2 * j2_x2 * (cos_t**2) * inv_r)
            c_axis = w_jm * (2.0 * ka2 * j2_x2 * cos_t * inv_r)
            gp_out[s:e] = np.einsum("jm,jmk->mk", c_rhat, rhat) + np.einsum("jm,jk->mk", c_axis, self.axis)
        return p_out, gp_out

    def p_gp_hess(self, pts, hh=None):
        """P, grad P, and symmetric Hessian H_P via analytical grad P on a 7-point stencil."""
        hh = lam / 400 if hh is None else hh
        pts = np.atleast_2d(pts)
        n = len(pts)
        allp = [pts]
        for ax in range(3):
            ev = np.zeros(3)
            ev[ax] = hh
            allp += [pts + ev, pts - ev]
        p_all, gp_all = self.field_and_grad(np.concatenate(allp))
        p = p_all[:n]
        gp = gp_all[:n]
        hp = np.zeros((n, 3, 3), complex)
        for ax in range(3):
            gpp = gp_all[(1 + 2 * ax) * n:(2 + 2 * ax) * n]
            gpm = gp_all[(2 + 2 * ax) * n:(3 + 2 * ax) * n]
            hp[:, :, ax] = (gpp - gpm) / (2 * hh)
        hp = 0.5 * (hp + np.swapaxes(hp, 1, 2))
        return p, gp, hp


# ---------------------------------------------------------------------------------------------
# Bead-to-bead acoustic scattering: exact fluid-sphere Mie monopole + dipole partial waves
# (or Rayleigh limit), analytical scattered field/gradient/Hessian, and self-consistent solver.
def mie_fluid_s(n, ka_, rho_p_=None, c_p_=None):
    """Exact partial-wave scattering coefficient s_n for a fluid sphere in an inviscid fluid.
    Satisfies the optical theorem Re(s_n) + |s_n|^2 = 0 to machine precision."""
    rho_p_ = rho_p if rho_p_ is None else rho_p_
    c_p_ = c_p if c_p_ is None else c_p_
    kpa = ka_ * (c / c_p_)
    zrel = (rho * c) / (rho_p_ * c_p_)
    jn = special.spherical_jn(n, ka_)
    yn = special.spherical_yn(n, ka_)
    hn = jn + 1j * yn
    jnd = special.spherical_jn(n, ka_, derivative=True)
    ynd = special.spherical_yn(n, ka_, derivative=True)
    hnd = jnd + 1j * ynd
    jnp = special.spherical_jn(n, kpa)
    jnpd = special.spherical_jn(n, kpa, derivative=True)
    return (zrel * jnpd * jn - jnd * jnp) / (hnd * jnp - zrel * jnpd * hn)


def scattering_coeffs(Rr=None, model="mie", rho_p_=None, c_p_=None):
    """Monopole (a0) and dipole (a1) scattering amplitudes so that:
      p_scat(r) = a0 * p_exc * e^{ikr}/r + a1 * (grad p_exc . rvec) * (1 - ikr) * e^{ikr}/r^3.
    Returns (a0, a1, s0, s1)."""
    Rr = R if Rr is None else Rr
    rho_p_ = rho_p if rho_p_ is None else rho_p_
    c_p_ = c_p if c_p_ is None else c_p_
    ka_ = k * Rr
    s0 = mie_fluid_s(0, ka_, rho_p_, c_p_)
    s1 = mie_fluid_s(1, ka_, rho_p_, c_p_)
    if model == "rayleigh":
        f1_ = 1.0 - (rho * c * c) / (rho_p_ * c_p_ * c_p_)
        f2_ = 2.0 * (rho_p_ - rho) / (2.0 * rho_p_ + rho)
        return -f1_ * k * k * Rr**3 / 3.0 + 0j, f2_ * Rr**3 / 2.0 + 0j, s0, s1
    return s0 / (1j * k), -3j * s1 / (k**3), s0, s1


def scat_field_and_grad(pts, src, m, d, chunk=128):
    """Analytical scattered pressure and gradient at pts (N,3) from scatterers at src (M,3)
    with monopole strengths m (M,) and dipole vectors d (M,3). Self terms (r < 1e-9) are excluded."""
    pts = np.atleast_2d(pts)
    n = len(pts)
    p_out = np.zeros(n, complex)
    gp_out = np.zeros((n, 3), complex)
    if len(src) == 0:
        return p_out, gp_out
    for s in range(0, n, chunk):
        e = min(n, s + chunk)
        dv = pts[s:e, None, :] - src[None, :, :]
        r2 = np.sum(dv * dv, axis=2)
        r = np.sqrt(np.maximum(r2, 1e-30))
        mask = r > 1e-9
        rs = np.where(mask, r, 1.0)
        kr = k * rs
        eikr = np.where(mask, np.exp(1j * kr), 0.0)
        ir = 1.0 / rs
        ir2 = ir * ir
        ir3 = ir2 * ir
        ir5 = ir3 * ir2
        w_v = (1.0 - 1j * kr) * eikr * ir3
        wpr = (kr * kr - 3.0 + 3j * kr) * eikr * ir5
        dr = np.einsum("mj,bmj->bm", d, dv)
        p_out[s:e] = (eikr * ir) @ m + np.sum(dr * w_v, axis=1)
        coeff_r = dr * wpr - w_v * m[None, :]
        gp_out[s:e] = np.einsum("bm,bmj->bj", coeff_r, dv) + w_v @ d
    return p_out, gp_out


def scat_p_gp_hess(pts, src, m, d, chunk=128):
    """Analytical scattered pressure, gradient, and symmetric Hessian at pts (N,3)."""
    pts = np.atleast_2d(pts)
    n = len(pts)
    p_out = np.zeros(n, complex)
    gp_out = np.zeros((n, 3), complex)
    hp_out = np.zeros((n, 3, 3), complex)
    if len(src) == 0:
        return p_out, gp_out, hp_out
    I3 = np.eye(3)
    for s in range(0, n, chunk):
        e = min(n, s + chunk)
        dv = pts[s:e, None, :] - src[None, :, :]
        r2 = np.sum(dv * dv, axis=2)
        r = np.sqrt(np.maximum(r2, 1e-30))
        mask = r > 1e-9
        rs = np.where(mask, r, 1.0)
        kr = k * rs
        eikr = np.where(mask, np.exp(1j * kr), 0.0)
        ir = 1.0 / rs
        ir2 = ir * ir
        ir3 = ir2 * ir
        ir5 = ir3 * ir2
        ir7 = ir5 * ir2
        w_v = (1.0 - 1j * kr) * eikr * ir3
        wpr = (kr * kr - 3.0 + 3j * kr) * eikr * ir5
        wppr = (15.0 - 15j * kr - 6.0 * kr * kr + 1j * kr * kr * kr) * eikr * ir7
        dr = np.einsum("mj,bmj->bm", d, dv)
        p_out[s:e] = (eikr * ir) @ m + np.sum(dr * w_v, axis=1)
        coeff_r = dr * wpr - w_v * m[None, :]
        gp_out[s:e] = np.einsum("bm,bmj->bj", coeff_r, dv) + w_v @ d
        diag_c = np.sum(coeff_r, axis=1)
        rr_c = dr * wppr - wpr * m[None, :]
        H = diag_c[:, None, None] * I3[None, :, :]
        H += np.einsum("bm,bmi,bmj->bij", rr_c, dv, dv)
        dr_term = np.einsum("bm,mi,bmj->bij", wpr, d, dv)
        H += dr_term + np.swapaxes(dr_term, 1, 2)
        hp_out[s:e] = H
    return p_out, gp_out, hp_out


def solve_multiple_scattering(pts, p_inc, gp_inc, a0, a1, tol=1e-8, max_iter=40):
    """Solve self-consistent exciting fields (p_exc, gp_exc) = (p_inc, gp_inc) + G(m, d)
    by fixed-point iteration (with fallback to direct dense solve if small and slow)."""
    n = len(pts)
    if n <= 1:
        return p_inc.copy(), gp_inc.copy(), 0, True
    scale_p = float(np.max(np.abs(gp_inc)) / k + np.max(np.abs(p_inc)) + 1e-30)
    scale_g = float(np.max(np.abs(gp_inc)) + 1e-30)
    p_exc = p_inc.copy()
    gp_exc = gp_inc.copy()
    converged = False
    iters = 0
    for it in range(1, max_iter + 1):
        iters = it
        p_sc, gp_sc = scat_field_and_grad(pts, pts, a0 * p_exc, a1 * gp_exc)
        p_new = p_inc + p_sc
        gp_new = gp_inc + gp_sc
        err = max(float(np.max(np.abs(p_new - p_exc))) / scale_p,
                  float(np.max(np.abs(gp_new - gp_exc))) / scale_g)
        p_exc, gp_exc = p_new, gp_new
        if err < tol:
            converged = True
            break
    return p_exc, gp_exc, iters, converged


def solve_multiple_scattering_dense(pts, p_inc, gp_inc, a0, a1):
    """Exact direct 4M x 4M dense linear solve (I - G) x = x_inc (for verification on small clusters)."""
    m_n = len(pts)
    A_mat = np.eye(4 * m_n, dtype=complex)
    rhs = np.zeros(4 * m_n, dtype=complex)
    rhs[0::4] = p_inc
    rhs[1::4] = gp_inc[:, 0]
    rhs[2::4] = gp_inc[:, 1]
    rhs[3::4] = gp_inc[:, 2]
    for j in range(m_n):
        # Unit monopole at j
        m_u = np.zeros(m_n, complex)
        d_u = np.zeros((m_n, 3), complex)
        m_u[j] = a0
        ps, gps = scat_field_and_grad(pts, pts, m_u, d_u)
        A_mat[0::4, 4 * j] -= ps
        A_mat[1::4, 4 * j] -= gps[:, 0]
        A_mat[2::4, 4 * j] -= gps[:, 1]
        A_mat[3::4, 4 * j] -= gps[:, 2]
        # Unit dipoles at j
        m_u[j] = 0.0
        for ax in range(3):
            d_u[j, :] = 0.0
            d_u[j, ax] = a1
            ps, gps = scat_field_and_grad(pts, pts, m_u, d_u)
            A_mat[0::4, 4 * j + 1 + ax] -= ps
            A_mat[1::4, 4 * j + 1 + ax] -= gps[:, 0]
            A_mat[2::4, 4 * j + 1 + ax] -= gps[:, 1]
            A_mat[3::4, 4 * j + 1 + ax] -= gps[:, 2]
    sol = np.linalg.solve(A_mat, rhs)
    return sol[0::4], np.stack([sol[1::4], sol[2::4], sol[3::4]], -1)


def field_and_grad(field, pts, h=None):
    """P and grad P at pts by central differences."""
    h = lam / 400 if h is None else h
    pts = np.atleast_2d(pts)
    allp = [pts]
    for ax in range(3):
        e = np.zeros(3)
        e[ax] = h
        allp += [pts + e, pts - e]
    vals = field(np.concatenate(allp))
    n = len(pts)
    P = vals[:n]
    grad = np.stack([(vals[(1 + 2 * ax) * n:(2 + 2 * ax) * n] - vals[(2 + 2 * ax) * n:(3 + 2 * ax) * n]) / (2 * h) for ax in range(3)], -1)
    return P, grad


def gorkov(field, pts, Rr=None):
    K1, K2 = gorkov_coeffs(Rr)
    P, gP = field_and_grad(field, pts)
    return K1 * np.abs(P) ** 2 - K2 * np.sum(np.abs(gP) ** 2, axis=-1)


def gorkov_force(field, pts, h=None):
    """F = -grad U by central differences of U (step lambda/200)."""
    h = lam / 200 if h is None else h
    pts = np.atleast_2d(pts)
    F = np.zeros((len(pts), 3))
    for ax in range(3):
        e = np.zeros(3)
        e[ax] = h
        F[:, ax] = -(gorkov(field, pts + e) - gorkov(field, pts - e)) / (2 * h)
    return F


# ---------------------------------------------------------------------------------------------
# Exact: a rigid sphere (immovable) in the standing wave p = P cos(k z), centre at z = hz.
def exact_sphere(P, ka_, khz, nq=96):
    """Returns (Fz in units of P^2/(rho c^2) * a^2... no: in newtons for a = ka_/k), the surface
    second-order pressure p2(cos theta) at the Gauss points, and the points and weights."""
    a_ = ka_ / k
    N = int(ka_ + 12)
    n = np.arange(N + 1)
    jn = special.spherical_jn(n, ka_)
    yn = special.spherical_yn(n, ka_)
    jd = special.spherical_jn(n, ka_, derivative=True)
    yd = special.spherical_yn(n, ka_, derivative=True)
    hn = jn + 1j * yn
    hd = jd + 1j * yd
    s = -jd / hd
    Rn = jn + s * hn  # radial function on the surface
    An = P * (2 * n + 1) / 2 * (np.exp(1j * khz) * (1j) ** n + np.exp(-1j * khz) * (-1j) ** n)
    xq, wq = np.polynomial.legendre.leggauss(nq)  # cos theta
    Pn = np.array([special.eval_legendre(m, xq) for m in range(N + 1)])  # (N+1, nq)
    sin_t = np.sqrt(1 - xq**2)
    # dP_n/dtheta = -n (P_{n-1} - x P_n) / sin(theta)
    dPn = np.zeros_like(Pn)
    for m in range(1, N + 1):
        dPn[m] = -m * (Pn[m - 1] - xq * Pn[m]) / sin_t
    p = (An * Rn) @ Pn
    dp_dth = (An * Rn) @ dPn
    v_th = dp_dth / (a_ * 1j * w * rho)
    p2 = np.abs(p) ** 2 / 2 / (2 * rho * c * c) - rho * np.abs(v_th) ** 2 / 2 / 2
    Fz = -2 * math.pi * a_**2 * np.sum(wq * p2 * xq)
    return Fz, p2, xq, wq


def gorkov_plane(P, Rr, khz, f1_=1.0, f2_=1.0):
    return math.pi * k * Rr**3 * P * P * (f1_ / 3 + f2_ / 2) * math.sin(2 * khz) / (rho * c * c)


def exact_ratio(ka_):
    """The ratio of the largest exact force to Gor'kov's (rigid immovable sphere, f1 = f2 = 1),
    over the sphere's position in the standing wave."""
    hs = np.linspace(0.02, math.pi / 2 - 0.02, 40)
    ex = np.array([exact_sphere(1.0, ka_, h)[0] for h in hs])
    gk = np.array([gorkov_plane(1.0, ka_ / k, h) for h in hs])
    return float(np.max(np.abs(ex)) / np.max(np.abs(gk)))


def deformation(P_eq, Rr):
    """The drop at a pressure node of a standing wave of amplitude P_eq (rigid-sphere surface
    stress, then small-deformation theory): r = R (1 + eps P2(cos theta)), eps = -s2 R / (4 sigma),
    s2 the P2 part of the second-order pressure on the surface. Aspect ratio = equatorial over polar
    diameter = (1 - eps/2) / (1 + eps)."""
    _, p2, xq, wq = exact_sphere(P_eq, k * Rr, math.pi / 2)
    P2 = 0.5 * (3 * xq**2 - 1)
    s2 = 2.5 * np.sum(wq * p2 * P2)
    eps = -s2 * Rr / (4 * sigma)
    return {"eps": eps, "aspect_ratio": (1 - eps / 2) / (1 + eps), "acoustic_bond": abs(s2) * Rr / sigma,
            "p2_equator_Pa": float(np.interp(0.0, xq, p2)), "p2_pole_Pa": float(p2[-1])}


# ---------------------------------------------------------------------------------------------
# Small closed forms: vapour, diffusion, evaporation, heating, walls, sound level.
def buck_kPa(T):
    return 0.61121 * math.exp((18.678 - T / 234.5) * (T / (257.14 + T)))


def massman_D(T):
    return 2.178e-5 * ((T + 273.15) / 273.15) ** 1.81


def evaporation(Rr, T, RH, Sh):
    es = buck_kPa(T) * 1e3
    cs = es * 0.018015 / (8.314462 * (T + 273.15))
    dc = cs * (1 - RH)
    D = massman_D(T)
    if dc <= 0:
        return {"vapour_pressure_kPa": es / 1e3, "vapour_density_kg_m3": cs, "diffusivity_m2_s": D, "lifetime_s": None, "time_to_lose_10pct_s": None}
    life = rho_p * Rr * Rr / (Sh * D * dc)
    return {"vapour_pressure_kPa": es / 1e3, "vapour_density_kg_m3": cs, "diffusivity_m2_s": D,
            "lifetime_s": life, "time_to_lose_10pct_s": life * (1 - 0.9 ** (2 / 3))}


def heating(Rr, P_abs, Nu, k_air, c_l):
    h = Nu * k_air / (2 * Rr)
    A = 4 * math.pi * Rr * Rr
    m = rho_p * 4 / 3 * math.pi * Rr**3
    return {"steady_rise_K": P_abs / (h * A), "time_constant_s": m * c_l / (h * A), "h_W_m2K": h}


def wall_tl(fr, wall):
    t = num("thickness_mm", 3.0, wall, positive=True, allow_zero=False) * 1e-3
    dens = num("density_kg_m3", 1190.0, wall, positive=True, allow_zero=False)
    E = num("E_GPa", 3.2, wall, positive=True, allow_zero=False) * 1e9
    nu = num("poisson", 0.37, wall)
    eta = num("loss_factor", 0.03, wall, positive=True, allow_zero=False)
    m = dens * t
    Dp = E * t**3 / (12 * (1 - nu * nu))
    fc = c * c / (2 * math.pi) * math.sqrt(m / Dp)
    mass_law = 20 * math.log10(fr * m) - 47
    tl = mass_law if fr < fc else mass_law + 10 * math.log10(2 * eta * fr / (math.pi * fc))
    return {"surface_density_kg_m2": m, "coincidence_Hz": fc, "mass_law_dB": mass_law, "tl_dB": tl,
            "regime": "below coincidence: mass law" if fr < fc else "above coincidence: mass law + 10 log10(2 eta f / (pi fc)) (Cremer)"}


def spl(P_amp):
    return 20 * math.log10(max(P_amp, 1e-30) / math.sqrt(2) / 20e-6)


values = {"mode": mode, "frequency_Hz": f, "wavelength_mm": lam * 1e3}

# =============================================================================================
if mode == "piston":
    a = num("piston_radius_mm", 4.5, positive=True, allow_zero=False) * 1e-3
    u0 = num("velocity_m_s", 1.0, positive=True, allow_zero=False)
    nr, nphi = int(num("rings", 120)), int(num("sectors", 160))
    # Rayleigh: p(r) = -i w rho u0 / (2 pi) * integral e^{ikd}/d dS (time e^{-iwt}).
    rr = (np.arange(nr) + 0.5) / nr * a
    ph = (np.arange(nphi) + 0.5) / nphi * 2 * math.pi
    Rg, Pg = np.meshgrid(rr, ph, indexing="ij")
    src = np.stack([Rg * np.cos(Pg), Rg * np.sin(Pg), 0 * Rg], -1).reshape(-1, 3)
    dS = (a / nr) * (2 * math.pi / nphi) * Rg.reshape(-1)

    def rayleigh(pts):
        d = np.linalg.norm(pts[:, None, :] - src[None, :, :], axis=2)
        return (-1j * w * rho * u0 / (2 * math.pi)) * (np.exp(1j * k * d) / d) @ dS

    zs = [float(z) * 1e-3 for z in req.get("axis_mm", [5, 20, 100])]
    rows = {}
    worst_axis = 0.0
    for z in zs:
        num_p = abs(rayleigh(np.array([[0, 0, z]]))[0])
        exact = 2 * rho * c * u0 * abs(math.sin(k * (math.sqrt(z * z + a * a) - z) / 2))
        rows[f"z{z*1e3:g}mm"] = {"rayleigh_Pa": num_p, "exact_Pa": exact, "rel_err": abs(num_p / exact - 1)}
        worst_axis = max(worst_axis, abs(num_p / exact - 1))
    # The far-field model with A = rho c u0 k a^2 / 2 (the on-axis far field: |p| = rho c u0 k a^2 / (2 d)).
    r_ff = num("far_mm", 100.0, positive=True, allow_zero=False) * 1e-3
    arr = Arrays([[0, 0, 0]], [[0, 0, 1]], rho * c * u0 * k * a * a / 2, a)
    worst_dir = 0.0
    for th in req.get("angles_deg", [0, 10, 20, 30, 40]):
        t = math.radians(float(th))
        pt = np.array([[r_ff * math.sin(t), 0, r_ff * math.cos(t)]])
        model = abs(arr.field(pt)[0])
        ray = abs(rayleigh(pt)[0])
        rows[f"theta{th}"] = {"model_Pa": model, "rayleigh_Pa": ray, "rel_err": abs(model / ray - 1)}
        worst_dir = max(worst_dir, abs(model / ray - 1))
    values.update({"axis_worst_rel_err": worst_axis, "directivity_worst_rel_err": worst_dir, "points": rows,
                   "rayleigh_distance_mm": a * a / lam * 1e3})

# =============================================================================================
elif mode == "plane_wave":
    P = num("amplitude_Pa", 1000.0, positive=True, allow_zero=False)
    khz = num("kz", math.pi / 4)

    def plane(pts):
        return P * np.cos(k * np.atleast_2d(pts)[:, 2]) + 0j

    Fz = gorkov_force(plane, np.array([[0.0, 0.0, khz / k]]))[0, 2]
    closed = gorkov_plane(P, R, khz, f1, f2)
    zs = np.linspace(0.05, math.pi - 0.05, 400) / k
    U = gorkov(plane, np.stack([0 * zs, 0 * zs, zs], -1))
    zmin = zs[np.argmin(U)]
    values.update({"force_N": Fz, "closed_form_N": closed, "rel_err": abs(Fz / closed - 1), "f1": f1, "f2": f2,
                   "trap_kz": k * zmin, "trap_offset_from_node_mm": (zmin - math.pi / 2 / k) * 1e3})

# =============================================================================================
elif mode == "exact":
    P = num("amplitude_Pa", 1000.0, positive=True, allow_zero=False)
    rows = {}
    for ka_ in req.get("ka", [0.05, 0.2, 0.5, 0.73, 1.0]):
        ka_ = float(ka_)
        khz = math.pi / 4
        Fe = exact_sphere(P, ka_, khz)[0]
        Fg = gorkov_plane(P, ka_ / k, khz)
        rows[f"ka{ka_:g}"] = {"ka": ka_, "exact_N": Fe, "gorkov_N": Fg, "ratio_at_quarter": Fe / Fg, "max_ratio": exact_ratio(ka_)}
    values.update({"table": rows, "ratio_small": rows[next(iter(rows))]["ratio_at_quarter"]})

# =============================================================================================
elif mode == "focus":
    n = int(num("n", 16, positive=True, allow_zero=False))
    pitch = num("pitch_mm", 10.5, positive=True, allow_zero=False) * 1e-3
    a = num("piston_radius_mm", 4.5, positive=True, allow_zero=False) * 1e-3
    A = num("p0_Pa_m", 5.0, positive=True, allow_zero=False)
    Hs = num("separation_mm", 180.0, positive=True, allow_zero=False) * 1e-3
    tgt = np.array(req.get("target_mm", [12.0, -7.0, 60.0]), float) * 1e-3
    xs = (np.arange(n) - (n - 1) / 2) * pitch
    X, Y = np.meshgrid(xs, xs)
    pos = np.stack([X.ravel(), Y.ravel(), np.zeros(n * n)], -1)
    one = Arrays(pos, np.tile([0, 0, 1.0], (n * n, 1)), A, a)
    h = one.transfer(tgt[None])[:, 0]
    one.phase = -np.angle(h)
    pf = abs(one.field(tgt[None])[0])
    values["single_focus_ratio"] = pf / np.sum(np.abs(h))
    # Opposed, pi shift, a target on the mid-plane.
    top = pos + [0, 0, Hs / 2]
    bot = pos - [0, 0, Hs / 2]
    two = Arrays(np.concatenate([top, bot]), np.concatenate([np.tile([0, 0, -1.0], (n * n, 1)), np.tile([0, 0, 1.0], (n * n, 1))]), A, a)
    tm = np.array([tgt[0], tgt[1], 0.0])
    h2 = two.transfer(tm[None])[:, 0]
    two.phase = -np.angle(h2) + np.concatenate([np.zeros(n * n), np.full(n * n, math.pi)])
    p_node = abs(two.field(tm[None])[0])
    values.update({"twin_node_ratio": p_node / np.sum(np.abs(h2)), "focus_Pa": pf})

# =============================================================================================
elif mode == "enclosure":
    wall = req.get("wall", {}) or {}
    values.update(wall_tl(f, wall))

# =============================================================================================
elif mode == "evaporation":
    T = num("temperature_C", 25.0)
    RH = num("humidity", 0.5)
    Sh = num("sherwood", 2.0, positive=True, allow_zero=False)
    values.update(evaporation(R, T, RH, Sh))
    values["temperature_C"] = T

# =============================================================================================
elif mode == "scattering":
    # Known-answer verification of bead-to-bead acoustic scattering:
    # 1) Optical theorem / passivity of exact Mie partial-wave coefficients s0, s1: Re(s_n) + |s_n|^2 = 0.
    # 2) Secondary acoustic radiation force between two spheres in a plane standing wave p = P cos(kz)
    #    against Silva & Bruus (Phys. Rev. E 90, 063007, 2014) exact all-range monopole and dipole formulas:
    #      Node (z = pi/(2k), separated along x by d):
    #        F_r = pi * E0 * f2^2 * R^6 * [(k^2 d^2 - 3) cos(kd) - 3 kd sin(kd)] / d^4
    #      Antinode (z = 0, separated along x by d):
    #        F_r = -(4 pi / 9) * E0 * f1^2 * k^2 * R^6 * [kd sin(kd) + cos(kd)] / d^2
    #      where E0 = P^2 / (2 rho c^2).
    # 3) Near-field axial vs transverse dipole ratio at d = 0.05 lam (approaches -2.0 as kd -> 0).
    # 4) Self-consistent iterative multiple-scattering solver against exact 4M x 4M dense linear solve
    #    on an 8-sphere 3D cluster at the requested ka.
    P = num("amplitude_Pa", 1000.0, positive=True, allow_zero=False)
    ka_in = num("scattering_ka", 0.05, positive=True, allow_zero=False)
    Rr = ka_in / k
    sc_model = req.get("scattering_model", "rayleigh")
    if sc_model not in ("mie", "rayleigh"):
        fail(f"scattering_model {sc_model!r}: give mie or rayleigh")
    a0, a1, s0, s1 = scattering_coeffs(Rr, model=sc_model)
    K1, K2 = gorkov_coeffs(Rr)
    E0 = P * P / (2.0 * rho * c * c)
    passivity_err = float(max(abs(s0.real + abs(s0) ** 2), abs(s1.real + abs(s1) ** 2)))

    def gorkov_force_from_pgh(p_, gp_, hp_):
        gU = 2 * K1 * np.real(np.conj(p_)[:, None] * gp_) - 2 * K2 * np.real(np.einsum("ni,nij->nj", np.conj(gp_), hp_))
        return -gU

    seps = [float(x) for x in req.get("separations_lam", [0.05, 0.25, 0.5, 1.0, 1.5, 2.0])]
    z_node = math.pi / (2.0 * k)
    node_rows = {}
    anti_rows = {}
    worst_node = 0.0
    worst_anti = 0.0
    for mult in seps:
        d_ = mult * lam
        kr_ = k * d_
        # Nodal plane: sphere 2 at (0, 0, z_node) has p_inc=0, gp_inc=(0,0,-kP)
        r2 = np.array([[0.0, 0.0, z_node]])
        r1 = np.array([[d_, 0.0, z_node]])
        m2 = np.array([0j])
        d2 = np.array([[0.0, 0.0, a1 * (-k * P)]], complex)
        ps, gps, hps = scat_p_gp_hess(r1, r2, m2, d2)
        p_tot = 0j + ps
        gp_tot = np.array([[0.0, 0.0, -k * P]], complex) + gps
        hp_tot = np.zeros((1, 3, 3), complex) + hps
        fx_num = float(gorkov_force_from_pgh(p_tot, gp_tot, hp_tot)[0, 0])
        fx_sb = math.pi * E0 * f2 * f2 * Rr**6 * ((kr_ * kr_ - 3.0) * math.cos(kr_) - 3.0 * kr_ * math.sin(kr_)) / (d_**4)
        rel_n = abs(fx_num / fx_sb - 1.0)
        worst_node = max(worst_node, rel_n)
        node_rows[f"d{mult:g}lam"] = {"d_lam": mult, "num_N": fx_num, "closed_form_N": fx_sb, "rel_err": rel_n}

        # Antinode plane: sphere 2 at (0, 0, 0) has p_inc=P, gp_inc=0
        r2a = np.array([[0.0, 0.0, 0.0]])
        r1a = np.array([[d_, 0.0, 0.0]])
        m2a = np.array([a0 * P], complex)
        d2a = np.zeros((1, 3), complex)
        psa, gpsa, hpsa = scat_p_gp_hess(r1a, r2a, m2a, d2a)
        p_tota = (P + 0j) + psa
        gp_tota = gpsa
        hp_tota = np.zeros((1, 3, 3), complex)
        hp_tota[0, 2, 2] = -k * k * P
        hp_tota = hp_tota + hpsa
        fx_numa = float(gorkov_force_from_pgh(p_tota, gp_tota, hp_tota)[0, 0])
        fx_sba = -(4.0 * math.pi / 9.0) * E0 * f1 * f1 * k * k * Rr**6 * (kr_ * math.sin(kr_) + math.cos(kr_)) / (d_**2)
        rel_a = abs(fx_numa / fx_sba - 1.0)
        worst_anti = max(worst_anti, rel_a)
        anti_rows[f"d{mult:g}lam"] = {"d_lam": mult, "num_N": fx_numa, "closed_form_N": fx_sba, "rel_err": rel_a}

    # Near-field axial vs transverse dipole ratio at d = 0.01 lam (kd = 0.0628 << 1)
    d_nf = 0.01 * lam
    r2_nf = np.array([[0.0, 0.0, z_node]])
    d2_nf = np.array([[0.0, 0.0, a1 * (-k * P)]], complex)
    # Transverse at (d_nf, 0, z_node)
    ps_t, gps_t, hps_t = scat_p_gp_hess(np.array([[d_nf, 0.0, z_node]]), r2_nf, np.array([0j]), d2_nf)
    f_trans = float(gorkov_force_from_pgh(ps_t, np.array([[0.0, 0.0, -k * P]], complex) + gps_t, hps_t)[0, 0])
    # Axial at (0, 0, z_node + d_nf): subtract primary force at z_node + d_nf
    z1_ax = z_node + d_nf
    p_inc_ax = np.array([P * math.cos(k * z1_ax) + 0j])
    gp_inc_ax = np.array([[0.0, 0.0, -k * P * math.sin(k * z1_ax)]], complex)
    hp_inc_ax = np.zeros((1, 3, 3), complex)
    hp_inc_ax[0, 2, 2] = -k * k * P * math.cos(k * z1_ax)
    ps_a, gps_a, hps_a = scat_p_gp_hess(np.array([[0.0, 0.0, z1_ax]]), r2_nf, np.array([0j]), d2_nf)
    f_ax_tot = float(gorkov_force_from_pgh(p_inc_ax + ps_a, gp_inc_ax + gps_a, hp_inc_ax + hps_a)[0, 2])
    f_ax_pri = float(gorkov_force_from_pgh(p_inc_ax, gp_inc_ax, hp_inc_ax)[0, 2])
    axial_ratio = (f_ax_tot - f_ax_pri) / f_trans

    # 8-sphere 3D cluster: iterative vs exact 32x32 dense solve (with exact Mie coefficients at ka_in)
    a0_m, a1_m, _, _ = scattering_coeffs(Rr, model="mie")
    sp_xy = 10.5e-3
    sp_z = 5.256e-3
    pts8 = np.array([[sx * sp_xy / 2, sy * sp_xy / 2, sz * sp_z / 2 + z_node]
                     for sx in (-1, 1) for sy in (-1, 1) for sz in (-1, 1)], float)
    p_inc8 = P * np.cos(k * pts8[:, 2]) + 0j
    gp_inc8 = np.zeros((8, 3), complex)
    gp_inc8[:, 2] = -k * P * np.sin(k * pts8[:, 2])
    p_it, gp_it, n_it, conv_it = solve_multiple_scattering(pts8, p_inc8, gp_inc8, a0_m, a1_m, tol=1e-11, max_iter=60)
    p_dn, gp_dn = solve_multiple_scattering_dense(pts8, p_inc8, gp_inc8, a0_m, a1_m)
    scale_v = float(np.max(np.abs(gp_dn)) / k + np.max(np.abs(p_dn)))
    multi_err = float(max(np.max(np.abs(p_it - p_dn)) / scale_v,
                          np.max(np.abs(gp_it - gp_dn)) / float(np.max(np.abs(gp_dn)))))

    values.update({
        "ka": ka_in, "scattering_model": sc_model, "passivity_err": passivity_err,
        "node_worst_rel_err": worst_node, "antinode_worst_rel_err": worst_anti,
        "axial_to_transverse_ratio": axial_ratio,
        "multi_solve_rel_err": multi_err, "multi_solve_iters": n_it, "multi_solve_converged": conv_it,
        "node_table": node_rows, "antinode_table": anti_rows,
    })

# =============================================================================================
elif mode == "levitator":
    arr_in = req.get("array", {}) or {}
    nx = int(num("nx", 16, arr_in, positive=True, allow_zero=False))
    ny = int(num("ny", 16, arr_in, positive=True, allow_zero=False))
    pitch = num("pitch_mm", 10.5, arr_in, positive=True, allow_zero=False) * 1e-3
    a = num("piston_radius_mm", 4.5, arr_in, positive=True, allow_zero=False) * 1e-3
    A = num("p0_Pa_m", 5.0, arr_in, positive=True, allow_zero=False)
    Hs = num("separation_mm", 120.0, arr_in, positive=True, allow_zero=False) * 1e-3
    phasing = req.get("phasing", "nearest")
    if phasing not in ("global", "nearest", "tiles", "crystal"):
        fail(f"phasing {phasing!r}: give global, nearest, tiles or crystal")
    tile_n = int(num("tile_n", 4, positive=True, allow_zero=False))
    pattern = req.get("trap_phase_pattern", "zero")
    if pattern not in ("zero", "checker", "quad"):
        fail(f"trap_phase_pattern {pattern!r}: give zero, checker or quad")
    use_scattering = bool(req.get("scattering", False))
    sc_model = req.get("scattering_model", "mie")
    if sc_model not in ("mie", "rayleigh"):
        fail(f"scattering_model {sc_model!r}: give mie or rayleigh")
    col_shifts_in = req.get("column_shifts_mm")
    frame_shifts_in = req.get("frame_shifts_mm")

    xs = (np.arange(nx) - (nx - 1) / 2) * pitch
    ys = (np.arange(ny) - (ny - 1) / 2) * pitch
    X, Y = np.meshgrid(xs, ys, indexing="ij")
    plan = np.stack([X.ravel(), Y.ravel()], -1)
    nt = len(plan)
    pos = np.concatenate([np.column_stack([plan, np.full(nt, Hs / 2)]), np.column_stack([plan, np.full(nt, -Hs / 2)])])
    axis = np.concatenate([np.tile([0, 0, -1.0], (nt, 1)), np.tile([0, 0, 1.0], (nt, 1))])
    arrays = Arrays(pos, axis, A, a)
    is_bottom = np.concatenate([np.zeros(nt, bool), np.ones(nt, bool)])
    col_gi = np.tile(np.repeat(np.arange(nx), ny), 2)
    col_gj = np.tile(np.tile(np.arange(ny), nx), 2)

    # Traps: explicit, or one per tile (the air plate).
    def plate_traps():
        out = []
        for i0 in range(0, nx - tile_n + 1, tile_n):
            for j0 in range(0, ny - tile_n + 1, tile_n):
                out.append([xs[i0:i0 + tile_n].mean(), ys[j0:j0 + tile_n].mean(), 0.0])
        return out

    if req.get("traps") == "plate":
        base_traps = np.array(plate_traps())
    elif req.get("traps"):
        base_traps = np.array(req["traps"], float) * 1e-3
    else:
        base_traps = np.array([[0.0, 0.0, 0.0]])
    frames_in = req.get("frames")
    frames = [np.array(fr, float) * 1e-3 for fr in frames_in] if frames_in else [base_traps]
    if any(fr.ndim != 2 or fr.shape[1] != 3 for fr in frames):
        fail("traps and frames take lists of [x, y, z] in mm")

    def trap_phase(q_idx, q):
        if pattern == "zero":
            return 0.0
        # Phase offsets by the trap's place on the tile grid (from its position).
        gi = int(round((q[0] - xs[0]) / (tile_n * pitch) - 0.5 + 1e-9))
        gj = int(round((q[1] - ys[0]) / (tile_n * pitch) - 0.5 + 1e-9))
        if pattern == "checker":
            return math.pi * ((gi + gj) % 2)
        return math.pi / 2 * ((gi % 2) + 2 * (gj % 2))

    def set_phases(traps, frame_idx=0):
        shift = np.where(is_bottom, math.pi, 0.0)
        if phasing == "crystal":
            kz2 = k * k - 2.0 * (math.pi / pitch) ** 2
            if kz2 <= 0:
                fail(f"crystal phasing requires pitch > lam/sqrt(2) ({lam / math.sqrt(2) * 1e3:.2f} mm), got {pitch * 1e3:.2f} mm")
            kz = math.sqrt(kz2)
            sh_mat = None
            if frame_shifts_in is not None:
                sh_mat = np.asarray(frame_shifts_in[frame_idx], float) * 1e-3
            elif col_shifts_in is not None:
                sh_mat = np.asarray(col_shifts_in, float) * 1e-3
            if sh_mat is not None:
                if sh_mat.shape == (nx, ny):
                    sh_flat = np.tile(sh_mat.ravel(), 2)
                elif sh_mat.size == nt:
                    sh_flat = np.tile(sh_mat.ravel(), 2)
                else:
                    fail(f"column_shifts_mm must have shape ({nx}, {ny}) or length {nt}, got {sh_mat.shape}")
            else:
                sh_flat = np.zeros(len(pos))
            checker = math.pi * ((col_gi + col_gj) % 2)
            # Top wave ~ exp(i*(phi_top + kz*(H/2 - z))), bottom ~ exp(i*(phi_bot + kz*(H/2 + z))).
            # Node at z = sh_flat requires phi_top - phi_bot = 2*kz*sh_flat - pi.
            arrays.phase = -k * (Hs / 2) + checker + np.where(is_bottom, math.pi - kz * sh_flat, kz * sh_flat)
            return np.full(len(pos), -1)
        h = arrays.transfer(traps)  # (N, T)
        psi = np.array([trap_phase(i, q) for i, q in enumerate(traps)])
        if phasing == "global":
            s = np.sum(np.conj(h) / np.maximum(np.abs(h), 1e-30) * np.exp(1j * psi)[None, :], axis=1)
            arrays.phase = np.angle(s) + shift
            owner = np.full(len(pos), -1)
        else:
            if phasing == "nearest":
                d = np.linalg.norm(pos[:, None, :2] - traps[None, :, :2], axis=2)
                owner = np.argmin(d, axis=1)
            else:
                # tiles: the tile a transducer sits in serves the trap nearest the tile's centre.
                ti = np.minimum(((pos[:, 0] - xs[0]) / pitch + 0.5).astype(int) // tile_n, (nx - 1) // tile_n)
                tj = np.minimum(((pos[:, 1] - ys[0]) / pitch + 0.5).astype(int) // tile_n, (ny - 1) // tile_n)
                centres = np.stack([xs[0] + (ti * tile_n + (tile_n - 1) / 2) * pitch, ys[0] + (tj * tile_n + (tile_n - 1) / 2) * pitch], -1)
                d = np.linalg.norm(centres[:, None, :] - traps[None, :, :2], axis=2)
                owner = np.argmin(d, axis=1)
            hj = h[np.arange(len(pos)), owner]
            arrays.phase = -np.angle(hj) + psi[owner] + shift
        return owner

    ratio = exact_ratio(k * R)
    k_air = num("air_conductivity_W_mK", 0.0262, positive=True, allow_zero=False)
    reach = lam / 2
    K1_r, K2_r = gorkov_coeffs(R)
    a0_sc, a1_sc, s0_sc, s1_sc = scattering_coeffs(R, model=sc_model)

    def analyse_frame_vec(traps):
        """Vectorized equilibrium, multiple-scattering relaxation, restoring forces, stiffness and barriers."""
        n = len(traps)
        box = lam / 4

        def gU_from_pgh(p_, gp_, hp_):
            return (2 * K1_r * np.real(np.conj(p_)[:, None] * gp_)
                    - 2 * K2_r * np.real(np.einsum("ni,nij->nj", np.conj(gp_), hp_)))

        def relax_no_scat(start, grav=0.0):
            pts = start.copy()
            p0, gp0, hp0 = arrays.p_gp_hess(pts)
            g0 = gU_from_pgh(p0, gp0, hp0)
            step_s = 0.05e-3
            stiff_est = np.zeros_like(pts)
            for ax in range(3):
                ev = np.zeros(3)
                ev[ax] = step_s
                pp, gpp, hpp = arrays.p_gp_hess(pts + ev)
                gax = gU_from_pgh(pp, gpp, hpp)[:, ax]
                stiff_est[:, ax] = np.maximum((gax - g0[:, ax]) / step_s, 1e-6)
            for _ in range(30):
                p_, gp_, hp_ = arrays.p_gp_hess(pts)
                gU = gU_from_pgh(p_, gp_, hp_)
                gU[:, 2] += grav
                step = np.clip(-0.75 * gU / stiff_est, -0.5e-3, 0.5e-3)
                pts = pts + step
                if float(np.max(np.linalg.norm(step, axis=1))) < 1e-7:
                    break
            return pts, stiff_est

        eq_nosc, stiff_est = relax_no_scat(traps, grav=0.0)
        sc_meta = {"scattering": use_scattering, "scattering_model": sc_model}

        if use_scattering and n > 1:
            def relax_with_scat(start, grav=0.0, max_outer=30):
                pts = start.copy()
                conv_all = True
                m_s = np.zeros(n, complex)
                d_s = np.zeros((n, 3), complex)
                p_exc = np.zeros(n, complex)
                gp_exc = np.zeros((n, 3), complex)
                p_inc = np.zeros(n, complex)
                gp_inc = np.zeros((n, 3), complex)
                gU = np.zeros((n, 3))
                for _ in range(max_outer):
                    p_inc, gp_inc, hp_inc = arrays.p_gp_hess(pts)
                    p_exc, gp_exc, _, conv = solve_multiple_scattering(pts, p_inc, gp_inc, a0_sc, a1_sc, tol=1e-7, max_iter=35)
                    conv_all = conv_all and conv
                    m_s = a0_sc * p_exc
                    d_s = a1_sc * gp_exc
                    p_sc, gp_sc, hp_sc = scat_p_gp_hess(pts, pts, m_s, d_s)
                    gU = gU_from_pgh(p_inc + p_sc, gp_inc + gp_sc, hp_inc + hp_sc)
                    gU[:, 2] += grav
                    step = np.clip(-0.65 * gU / stiff_est, -0.4e-3, 0.4e-3)
                    pts = pts + step
                    if float(np.max(np.linalg.norm(step, axis=1))) < 1e-6:
                        break
                # Final self-consistent moments at converged pts
                p_inc, gp_inc, hp_inc = arrays.p_gp_hess(pts)
                p_exc, gp_exc, n_it, conv = solve_multiple_scattering(pts, p_inc, gp_inc, a0_sc, a1_sc, tol=1e-8, max_iter=40)
                m_s = a0_sc * p_exc
                d_s = a1_sc * gp_exc
                p_sc, gp_sc, hp_sc = scat_p_gp_hess(pts, pts, m_s, d_s)
                gU = gU_from_pgh(p_inc + p_sc, gp_inc + gp_sc, hp_inc + hp_sc)
                gU[:, 2] += grav
                res_w = float(np.max(np.linalg.norm(gU, axis=1)) / weight)
                gp_ratio = float(np.max(np.linalg.norm(gp_sc, axis=1)) / (np.max(np.linalg.norm(gp_inc, axis=1)) + 1e-30))
                p_ratio = float(np.max(np.abs(p_sc)) / (np.max(np.linalg.norm(gp_inc, axis=1)) / k + 1e-30))
                return pts, p_exc, gp_exc, m_s, d_s, (conv_all and conv), res_w, gp_ratio, p_ratio, n_it

            eq, p_eq_v, gp_eq_v, m_eq, d_eq, conv_eq, res_eq, gpr, pr, nit_eq = relax_with_scat(eq_nosc, grav=0.0)
            eqg, _, _, _, _, conv_eqg, _, _, _, _ = relax_with_scat(eq, grav=weight, max_outer=15)
            scat_shifts = np.linalg.norm(eq - eq_nosc, axis=1) * 1e3
            sc_meta.update({
                "scattering_converged": bool(conv_eq and conv_eqg),
                "scattering_iters": nit_eq,
                "scattering_max_shift_mm": float(np.max(scat_shifts)),
                "scattering_max_p_ratio": pr,
                "scattering_max_grad_ratio": gpr,
                "scattering_residual_weight": res_eq,
                "passivity_err": float(max(abs(s0_sc.real + abs(s0_sc) ** 2), abs(s1_sc.real + abs(s1_sc) ** 2))),
            })
        else:
            eq = eq_nosc
            eqg, _ = relax_no_scat(eq, grav=weight)
            p_eq_v, gp_eq_v = arrays.field_and_grad(eq)
            m_eq = np.zeros(n, complex)
            d_eq = np.zeros((n, 3), complex)
            scat_shifts = np.zeros(n)
            if use_scattering:
                sc_meta.update({
                    "scattering_converged": True, "scattering_iters": 0,
                    "scattering_max_shift_mm": 0.0, "scattering_max_p_ratio": 0.0,
                    "scattering_max_grad_ratio": 0.0, "scattering_residual_weight": 0.0,
                    "passivity_err": float(max(abs(s0_sc.real + abs(s0_sc) ** 2), abs(s1_sc.real + abs(s1_sc) ** 2))),
                })

        found_arr = np.all(np.abs(eq - traps) < box, axis=1)
        held_arr = np.all(np.abs(eqg - traps) < box, axis=1) & found_arr

        # Helper to evaluate U at shifted positions eq + delta_vec (shape (M, N, 3)), excluding self-scattering of bead i
        def eval_U_shifted(offsets_m, src_eq, m_src, d_src):
            # offsets_m: (M, N, 3) displacements from src_eq[i]
            M = offsets_m.shape[0]
            Q = (src_eq[None, :, :] + offsets_m).reshape(M * n, 3)
            p_v, gp_v = arrays.field_and_grad(Q)
            if use_scattering and n > 1:
                ps_v, gps_v = scat_field_and_grad(Q, src_eq, m_src, d_src)
                # Subtract exact self-scattering term for every point where ||offset|| > 1e-9
                dv = offsets_m.reshape(M * n, 3)
                r = np.linalg.norm(dv, axis=1)
                mask = r > 1e-9
                if np.any(mask):
                    idx_i = np.tile(np.arange(n), M)[mask]
                    dv_m = dv[mask]
                    r_m = r[mask]
                    kr_m = k * r_m
                    eikr_m = np.exp(1j * kr_m)
                    ir_m = 1.0 / r_m
                    w_m = (1.0 - 1j * kr_m) * eikr_m * (ir_m ** 3)
                    wpr_m = (kr_m * kr_m - 3.0 + 3j * kr_m) * eikr_m * (ir_m ** 5)
                    ms_m = m_src[idx_i]
                    ds_m = d_src[idx_i]
                    dr_m = np.sum(ds_m * dv_m, axis=1)
                    p_self = ms_m * (eikr_m * ir_m) + dr_m * w_m
                    cr_m = dr_m * wpr_m - w_m * ms_m
                    gp_self = cr_m[:, None] * dv_m + w_m[:, None] * ds_m
                    ps_v[mask] -= p_self
                    gps_v[mask] -= gp_self
                p_v = p_v + ps_v
                gp_v = gp_v + gps_v
            U_v = K1_r * np.abs(p_v) ** 2 - K2_r * np.sum(np.abs(gp_v) ** 2, axis=-1)
            return U_v.reshape(M, n)

        # Restoring forces along +-x, +-y, +-z
        n_s = 37 if n <= 400 else 21
        s_grid = np.linspace(0.0, reach, n_s)
        ds = s_grid[1] - s_grid[0]
        U0 = (K1_r * np.abs(p_eq_v) ** 2 - K2_r * np.sum(np.abs(gp_eq_v) ** 2, axis=-1))
        fmax_arr = {}
        for ax, name in ((0, "x"), (1, "y"), (2, "z")):
            for sgn, side in ((1, "+"), (-1, "-")):
                offs = np.zeros((n_s - 1, n, 3))
                offs[:, :, ax] = (sgn * s_grid[1:])[:, None]
                U_line = np.vstack([U0[None, :], eval_U_shifted(offs, eq, m_eq, d_eq)])
                restoring = (U_line[1:] - U_line[:-1]) / ds * ratio  # (n_s-1, n)
                fmax_i = np.zeros(n)
                for i_ in range(n):
                    ri = restoring[:, i_]
                    neg = np.where(ri[1:] < 0)[0]
                    lim = (neg[0] + 1) if len(neg) else len(ri)
                    fmax_i[i_] = float(np.max(ri[:lim]))
                fmax_arr[name + side] = fmax_i

        # Exact stiffness at eq using hs_ = lam / 200
        hs_ = lam / 200
        stiff_offs = np.zeros((6, n, 3))
        for ax in range(3):
            stiff_offs[2 * ax, :, ax] = hs_
            stiff_offs[2 * ax + 1, :, ax] = -hs_
        U_st = eval_U_shifted(stiff_offs, eq, m_eq, d_eq)
        stiff_arr = {}
        for ax, name in ((0, "x"), (1, "y"), (2, "z")):
            stiff_arr[name] = (U_st[2 * ax] - 2.0 * U0 + U_st[2 * ax + 1]) / (hs_ ** 2) * ratio

        # Nearest neighbor barrier (if n > 1)
        nn_dist = np.zeros(n)
        barrier_arr = np.zeros(n)
        sep_arr = np.ones(n, bool)
        if n > 1:
            # Find nearest neighbor in chunks to avoid huge N x N memory if large
            nn_idx = np.zeros(n, int)
            for s_ in range(0, n, 256):
                e_ = min(n, s_ + 256)
                dm = np.linalg.norm(traps[s_:e_, None, :] - traps[None, :, :], axis=2)
                for bi in range(e_ - s_):
                    dm[bi, s_ + bi] = 1e9
                nn_idx[s_:e_] = np.argmin(dm, axis=1)
                nn_dist[s_:e_] = np.min(dm, axis=1)
            t_seg = np.linspace(0.0, 1.0, 21)[1:-1]  # interior points only (19,)
            dv_nn = traps[nn_idx] - eq  # (n, 3)
            offs_seg = t_seg[:, None, None] * dv_nn[None, :, :]  # (19, n, 3)
            U_seg = eval_U_shifted(offs_seg, eq, m_eq, d_eq)
            max_mid = np.max(U_seg, axis=0)
            barrier_arr = max_mid - U0
            # Separate if interior peak exceeds both endpoints (check against eq and last interior point)
            sep_arr = (barrier_arr > 0) & (np.argmax(U_seg, axis=0) < len(t_seg) - 1)

        out_list = []
        for i_ in range(n):
            f_up = float(fmax_arr["z-"][i_])
            f_lat = float(min(fmax_arr["x+"][i_], fmax_arr["x-"][i_], fmax_arr["y+"][i_], fmax_arr["y-"][i_]))
            P_node = float(abs(p_eq_v[i_]))
            P_eq = float(np.linalg.norm(np.abs(gp_eq_v[i_])) / k)
            dfm = deformation(P_eq, R)
            st_i = {ax_: float(stiff_arr[ax_][i_]) for ax_ in ("x", "y", "z")}
            rec = {
                "target_mm": (traps[i_] * 1e3).tolist(),
                "equilibrium_mm": (eq[i_] * 1e3).tolist(),
                "offset_mm": float(np.linalg.norm(eq[i_] - traps[i_]) * 1e3),
                "scat_shift_mm": float(scat_shifts[i_]),
                "with_gravity_mm": (eqg[i_] * 1e3).tolist(),
                "sag_mm": float((eq[i_, 2] - eqg[i_, 2]) * 1e3),
                "found": bool(found_arr[i_]),
                "held": bool(held_arr[i_]),
                "restoring_N": {kk: float(vv[i_]) for kk, vv in fmax_arr.items()},
                "up_N": f_up,
                "lateral_N": f_lat,
                "sf_vertical": f_up / weight,
                "lateral_accel_g": f_lat / mass / G,
                "stiffness_N_per_m": st_i,
                "trap_Hz": {ax_: (math.sqrt(v / mass) / (2 * math.pi) if v > 0 else None) for ax_, v in st_i.items()},
                "node_Pa": P_node,
                "standing_amplitude_Pa": P_eq,
                "aspect_ratio": dfm["aspect_ratio"],
                "eps": dfm["eps"],
                "acoustic_bond": dfm["acoustic_bond"],
            }
            if n > 1:
                rec.update({
                    "nearest_trap_mm": float(nn_dist[i_] * 1e3),
                    "barrier_J": float(barrier_arr[i_]),
                    "barrier_over_weight_mm": float(barrier_arr[i_] / weight * 1e3),
                    "separate": bool(sep_arr[i_]),
                })
            out_list.append(rec)
        return out_list, sc_meta

    def analyse_trap(q, others):
        """Equilibrium, restoring forces, safety factors and drop shape for the trap meant at q."""
        U = lambda p: float(gorkov(arrays.field, np.asarray(p)[None])[0])
        box = lam / 4
        res = optimize.minimize(lambda p: U(p) / weight / lam, q, method="Nelder-Mead",
                                options={"xatol": 1e-7, "fatol": 1e-12, "maxiter": 2000})
        eq = res.x
        found = bool(np.all(np.abs(eq - q) < box))
        resg = optimize.minimize(lambda p: (U(p) + weight * p[2]) / weight / lam, eq, method="Nelder-Mead",
                                 options={"xatol": 1e-7, "fatol": 1e-12, "maxiter": 2000})
        eqg = resg.x
        held = bool(np.all(np.abs(eqg - q) < box)) and found
        s = np.linspace(0, reach, 121)
        out = {"target_mm": (q * 1e3).tolist(), "equilibrium_mm": (eq * 1e3).tolist(), "offset_mm": float(np.linalg.norm(eq - q) * 1e3),
               "with_gravity_mm": (eqg * 1e3).tolist(), "sag_mm": float((eq[2] - eqg[2]) * 1e3), "found": found, "held": held}
        fmax = {}
        stiff = {}
        for ax, name in ((0, "x"), (1, "y"), (2, "z")):
            for sgn, side in ((1, "+"), (-1, "-")):
                line = np.zeros((len(s), 3))
                line[:] = eq
                line[:, ax] += sgn * s
                F = gorkov_force(arrays.field, line)[:, ax] * ratio
                restoring = -sgn * F  # positive = pulls back towards the trap
                # The largest restoring force before the profile turns negative (leaves the well).
                neg = np.where(restoring[1:] < 0)[0]
                lim = (neg[0] + 1) if len(neg) else len(s)
                fmax[name + side] = float(np.max(restoring[:lim]))
            # Stiffness: d2U/ds2 at the equilibrium.
            hs_ = lam / 200
            e = np.zeros(3)
            e[ax] = hs_
            stiff[name] = float((U(eq + e) - 2 * U(eq) + U(eq - e)) / hs_**2 * ratio)
        f_up = fmax["z-"]
        f_lat = min(fmax["x+"], fmax["x-"], fmax["y+"], fmax["y-"])
        P_eq_g = field_and_grad(arrays.field, eq[None])[1][0]
        P_node = abs(arrays.field(eq[None])[0])
        P_eq = float(np.linalg.norm(np.abs(P_eq_g)) / k)
        dfm = deformation(P_eq, R)
        out.update({"restoring_N": fmax, "up_N": f_up, "lateral_N": f_lat, "sf_vertical": f_up / weight,
                    "lateral_accel_g": f_lat / mass / G, "stiffness_N_per_m": stiff,
                    "trap_Hz": {ax_: (math.sqrt(v / mass) / (2 * math.pi) if v > 0 else None) for ax_, v in stiff.items()},
                    "node_Pa": P_node, "standing_amplitude_Pa": P_eq, "aspect_ratio": dfm["aspect_ratio"], "eps": dfm["eps"],
                    "acoustic_bond": dfm["acoustic_bond"]})
        # Distance to the nearest other trap and the barrier between them (no gravity).
        if len(others):
            d = np.linalg.norm(others - q, axis=1)
            o = others[np.argmin(d)]
            line = np.linspace(eq, o, 81)
            Ul = gorkov(arrays.field, line)
            mid = Ul[1:-1]
            barrier = float(np.max(mid) - Ul[0])
            out.update({"nearest_trap_mm": float(np.min(d) * 1e3), "barrier_J": barrier,
                        "barrier_over_weight_mm": barrier / weight * 1e3, "separate": bool(barrier > 0 and np.argmax(Ul) not in (0, len(Ul) - 1))})
        return out

    frame_rows = []
    trap_rows = {}
    last_sc_meta = {"scattering": use_scattering, "scattering_model": sc_model}
    for fi, traps in enumerate(frames):
        set_phases(traps, fi)
        if use_scattering or len(traps) > 64:
            per, sc_meta = analyse_frame_vec(traps)
            last_sc_meta = sc_meta
        else:
            per = []
            for ti_, q in enumerate(traps):
                others = np.delete(traps, ti_, axis=0)
                per.append(analyse_trap(q, others))
        if fi == len(frames) - 1 or len(frames) == 1:
            for ti_, (q, r) in enumerate(zip(traps, per)):
                tr_row = {"x_mm": q[0] * 1e3, "y_mm": q[1] * 1e3, "z_mm": q[2] * 1e3, "sf_vertical": r["sf_vertical"],
                          "lateral_accel_g": r["lateral_accel_g"], "offset_mm": r["offset_mm"], "sag_mm": r["sag_mm"],
                          "aspect_ratio": r["aspect_ratio"], "node_Pa": r["node_Pa"], "standing_amplitude_Pa": r["standing_amplitude_Pa"],
                          "trap_Hz_z": r["trap_Hz"]["z"], "held": r["held"]}
                if use_scattering:
                    tr_row["scat_shift_mm"] = r.get("scat_shift_mm", 0.0)
                trap_rows[f"t{ti_+1:02d}"] = tr_row
        row = {"frame": fi + 1, "traps": len(traps), "min_sf_vertical": min(p["sf_vertical"] for p in per),
               "min_lateral_accel_g": min(p["lateral_accel_g"] for p in per), "all_held": all(p["held"] for p in per),
               "max_aspect_ratio": max(p["aspect_ratio"] for p in per), "max_offset_mm": max(p["offset_mm"] for p in per)}
        if use_scattering:
            row["scattering_max_shift_mm"] = last_sc_meta.get("scattering_max_shift_mm", 0.0)
            row["scattering_converged"] = last_sc_meta.get("scattering_converged", True)
        if len(traps) > 1:
            row["min_separation_mm"] = min(p["nearest_trap_mm"] for p in per)
            row["all_separate"] = all(p["separate"] for p in per)
            row["min_barrier_over_weight_mm"] = min(p["barrier_over_weight_mm"] for p in per)
        frame_rows.append(row)
        if fi == 0:
            first_detail = per

    # The last frame's phases stay for the pictures; recompute the first frame's for them.
    set_phases(frames[0], 0)
    worst = min(trap_rows.values(), key=lambda r: r["sf_vertical"]) if trap_rows else None
    t = first_detail[0]
    values.update({
        "transducers": len(pos), "per_array": nt, "phasing": phasing, "tile_n": tile_n, "trap_phase_pattern": pattern,
        "separation_mm": Hs * 1e3, "p0_Pa_m": A, "drop_radius_mm": R * 1e3, "drop_mass_mg": mass * 1e6, "drop_weight_uN": weight * 1e6,
        "ka": k * R, "gorkov_correction": ratio, "f1": f1, "f2": f2,
        "traps_n": len(frames[0]), "min_sf_vertical": min(r["sf_vertical"] for r in trap_rows.values()),
        "min_lateral_accel_g": min(r["lateral_accel_g"] for r in trap_rows.values()),
        "max_aspect_ratio": max(r["aspect_ratio"] for r in trap_rows.values()),
        "max_offset_mm": max(r["offset_mm"] for r in trap_rows.values()),
        "all_held": all(r["held"] for r in trap_rows.values()),
        "first_trap": t, "traps": trap_rows,
    })
    values.update(last_sc_meta)
    if len(frames) > 1:
        values["frames"] = {f"f{r['frame']:02d}": r for r in frame_rows}
        values["frames_n"] = len(frames)
        values["path_min_sf_vertical"] = min(r["min_sf_vertical"] for r in frame_rows)
        values["path_min_lateral_accel_g"] = min(r["min_lateral_accel_g"] for r in frame_rows)
        values["path_max_offset_mm"] = max(r["max_offset_mm"] for r in frame_rows)
        values["path_all_held"] = all(r["all_held"] for r in frame_rows)
        merged = [r for r in frame_rows if r.get("all_separate") is False]
        values["merge_frame"] = merged[0]["frame"] if merged else None
        values["merge_separation_mm"] = merged[0]["min_separation_mm"] if merged else None
    elif len(frames[0]) > 1:
        values["min_separation_mm"] = frame_rows[0]["min_separation_mm"]
        values["all_separate"] = frame_rows[0]["all_separate"]

    # Sound outside: the largest level on a sphere around the device, and through a wall.
    r_obs = num("observer_m", 0.3, positive=True, allow_zero=False)
    tt = np.linspace(0, math.pi, 37)
    pp = np.linspace(0, 2 * math.pi, 72, endpoint=False)
    TT, PP = np.meshgrid(tt, pp, indexing="ij")
    dirs = np.stack([np.sin(TT) * np.cos(PP), np.sin(TT) * np.sin(PP), np.cos(TT)], -1).reshape(-1, 3)
    Pout = np.abs(arrays.field(dirs * r_obs))
    spl_open = spl(float(np.max(Pout)))
    wall = req.get("wall")
    values["outside"] = {"observer_m": r_obs, "spl_open_dB": spl_open}
    limit = num("spl_limit_dB", 110.0)
    if wall:
        tl = wall_tl(f, wall)
        values["outside"].update({"wall": tl, "spl_enclosed_dB": spl_open - tl["tl_dB"], "limit_dB": limit,
                                  "margin_dB": limit - (spl_open - tl["tl_dB"])})
        values["spl_enclosed_dB"] = spl_open - tl["tl_dB"]
        values["safety_margin_dB"] = limit - (spl_open - tl["tl_dB"])
    values["spl_open_dB"] = spl_open
    values["spl_inside_max_dB"] = spl(float(np.max([r["node_Pa"] for r in first_detail] + [abs(arrays.field(np.array([[0, 0, lam / 4]]))[0])])))

    env = req.get("environment", {}) or {}
    T = num("temperature_C", 25.0, env)
    RH = num("humidity", 0.5, env)
    Sh = num("sherwood", 2.0, env, positive=True, allow_zero=False)
    values["evaporation"] = evaporation(R, T, RH, Sh)
    heat = req.get("heat")
    if heat:
        values["heating"] = heating(R, num("absorbed_W", 0.01, heat, positive=True), num("nusselt", 2.0, heat, positive=True, allow_zero=False),
                                    k_air, num("liquid_heat_capacity_J_kgK", 4182.0, heat, positive=True, allow_zero=False))

    # ----- Files: traps.csv, frames.csv, field.png, scene.glb.
    with open("out/traps.csv", "w", newline="") as fh:
        wtr = csv.writer(fh)
        cols = ["x_mm", "y_mm", "z_mm", "sf_vertical", "lateral_accel_g", "offset_mm", "sag_mm", "aspect_ratio", "node_Pa", "standing_amplitude_Pa", "trap_Hz_z", "held"]
        wtr.writerow(["trap"] + cols)
        for kk, r in trap_rows.items():
            wtr.writerow([kk] + [r[cc] for cc in cols])
    if len(frames) > 1:
        with open("out/frames.csv", "w", newline="") as fh:
            cols = sorted({kk for r in frame_rows for kk in r})
            wtr = csv.DictWriter(fh, fieldnames=cols)
            wtr.writeheader()
            for r in frame_rows:
                wtr.writerow(r)

    # A vertical slice through the first trap (xz plane), |P| and U.
    q0 = frames[0][0]
    xr = np.linspace(xs[0] - pitch, xs[-1] + pitch, 221)
    zr = np.linspace(-Hs / 2 * 0.95, Hs / 2 * 0.95, 161)
    XX, ZZ = np.meshgrid(xr, zr)
    pts = np.stack([XX.ravel(), np.full(XX.size, q0[1]), ZZ.ravel()], -1)
    Pabs = np.abs(arrays.field(pts)).reshape(XX.shape)
    try:
        import matplotlib
        matplotlib.use("Agg")
        import matplotlib.pyplot as plt
        fig, ax = plt.subplots(figsize=(9, 4.2))
        im = ax.pcolormesh(XX * 1e3, ZZ * 1e3, Pabs / 1e3, shading="auto", cmap="magma")
        fig.colorbar(im, ax=ax, label="|p| kPa (amplitude)")
        for tr in frames[0]:
            if abs(tr[1] - q0[1]) < pitch:
                ax.add_patch(plt.Circle((tr[0] * 1e3, tr[2] * 1e3), R * 1e3, color="#7fdbff", fill=True))
        ax.set_xlabel("x mm")
        ax.set_ylabel("z mm")
        ax.set_aspect("equal")
        ax.set_title(f"{len(pos)} transducers, {phasing}, {len(frames[0])} traps: |p| on the plane y = {q0[1]*1e3:.1f} mm")
        fig.tight_layout()
        fig.savefig("out/field.png", dpi=110)
        plt.close(fig)
    except Exception as e:  # a picture is not worth failing a run for
        values["picture_error"] = str(e)

    sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "_lib"))
    from bench_scene import Builder, Scene, band_color, cylinder, sphere

    sc = Scene(f"levitator, {len(frames[0])} traps", "kPa")
    to_view = lambda p: [p[0] * 1e3, p[2] * 1e3, -p[1] * 1e3]  # z up -> Y up, mm
    bt = Builder()
    for j, p in enumerate(pos):
        face = p[2]
        back = face + (0.007 if not is_bottom[j] else -0.007)
        bt.add(cylinder(to_view(p), to_view([p[0], p[1], back]), 5.0, (70, 76, 86), segments=12, caps=True))
    bt.into(sc, "transducers", finish=(0.6, 0.35))
    bd = Builder()
    for tr in first_detail:
        bd.add(sphere(to_view(np.array(tr["with_gravity_mm"]) / 1e3), R * 1e3, (120, 200, 255), rings=10, segments=16))
    bd.into(sc, "drops", finish=(0.0, 0.1))
    # The slice as a coloured sheet.
    vmax = float(np.max(Pabs))
    ny_, nx_ = Pabs.shape
    P3 = np.array([to_view([x, q0[1], z]) for z in zr for x in xr])
    cols = np.array([band_color(v / vmax, 16) for v in Pabs.ravel()])
    nrm = np.tile([0, 0, 1.0], (len(P3), 1))
    idx = []
    for i in range(ny_ - 1):
        for j in range(nx_ - 1):
            a0 = i * nx_ + j
            idx += [a0, a0 + 1, a0 + nx_ + 1, a0, a0 + nx_ + 1, a0 + nx_]
    sc.mesh("pressure slice", P3, nrm, cols, np.array(idx))
    sc.legend = {"title": "|p| (amplitude)", "unit": "kPa", "min": 0.0, "max": vmax / 1e3, "bands": 16}
    open("out/scene.glb", "wb").write(sc.to_glb())
else:
    fail(f"mode {mode!r}: give levitator, piston, plane_wave, exact, focus, enclosure, evaporation or scattering")

json.dump({"values": clean(values)}, open("result.json", "w"), indent=1)
