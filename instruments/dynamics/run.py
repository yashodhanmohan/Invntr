# /// script
# requires-python = ">=3.11"
# dependencies = ["numpy==2.3.2", "scipy==1.16.1", "matplotlib==3.10.0"]
# ///
"""Bench instrument: one mass on any spring, shaken at its base, followed over time.

The model, in the frame of the base (u = x - x_rest the mass's deflection from its resting state):

    m u'' + (c + c_e) u' + F_s(x) - m g + F_stop(u, u') + theta V = -m a_b(t)
    C_p V' + V / R = theta u'

F_s is the force needed to hold the mass at x (a stiffness, a Duffing spring, or a force-deflection
curve from a file or inline points), c the mechanical damping, c_e an ideal (viscous) transducer,
theta, C_p and R the standard lumped piezoelectric pair (force factor, clamped capacitance, load
resistance: the linear two-port of Halvorsen, "Optimal load and stiffness for displacement-
constrained vibration energy harvesters", arXiv:1603.01909 (2016), eqs. 1-5, whose resistive-load
power, eq. 9, P = (1/2) dK w^2 tau / (1 + (w tau)^2) |X0|^2 with dK = theta^2/C_p, tau = R C_p, is
the same as |V|^2 / (2R) here), a_b the base
acceleration: a sine, a stepped sweep of frequency or amplitude, a half-sine shock, or none (a free
release).

End stops: a linear spring and dashpot that only pushes (Kelvin-Voigt, force max(0, K d + c_s d')
while the mass is pressed into the stop by d). c_s is chosen so that an isolated impact rebounds
with the given coefficient of restitution e exactly: the contact separates when the force falls to
zero, which gives, for damping ratio z = c_s / (2 sqrt(K m)), omega_d t_s = pi - atan2(2 z
sqrt(1-z^2), 1 - 2 z^2) and e = exp(-z omega t_s) (cos(omega_d t_s) - z/sqrt(1-z^2)
sin(omega_d t_s)) with a minus sign; z is found from e by root search. Why this model: the stop
is a soft polymer pad, whose contact stiffness is close to linear for small squeeze, and a
restitution coefficient is what a drop test measures; the dashpot that only pushes never pulls the
mass back onto the stop (the usual flaw of the plain Kelvin-Voigt model).

Integration: SciPy solve_ivp, DOP853 (explicit Runge-Kutta of order 8, Dormand-Prince) by
default, relative tolerance `rtol` on every state, absolute tolerance rtol x the state's scale.
The force law is smooth inside each segment: the integration stops at every contact, separation
and excitation change (terminal events) and restarts there. Crossing an unstable resting point
(the barrier between two wells) is an event too: that is how snaps are counted. Energy is
integrated alongside (work of the base, losses in each damper, the load and the stops), and the
balance against the stored energy (kinetic, spring from the curve's exact integral, capacitor) is
reported as the energy balance error.

A force-deflection curve is a C2 cubic spline through the points. Beyond the points the curve is
extended (`extend`): "quadratic" keeps the end value and slope and fits a curvature to the last
`extend_fit_span` of the data (least squares); "linear" continues along the end tangent. Time spent
outside the data and the largest excursion beyond it are reported and warned about: there the
spring is a guess.
"""
import bisect
import csv
import io
import json
import math
import os

import numpy as np
from scipy.integrate import solve_ivp
from scipy.interpolate import CubicSpline
from scipy.optimize import brentq, minimize_scalar

SAMPLES_PER_CYCLE = 256
BLOCK_CYCLES = 10


def fail(error, hint=None):
    json.dump({"error": error, "hint": hint}, open("result.json", "w"))
    raise SystemExit(0)


def num(x):
    x = float(x)
    return x if math.isfinite(x) else None


def clean(v):
    if isinstance(v, dict):
        return {k: clean(x) for k, x in v.items()}
    if isinstance(v, (list, tuple)):
        return [clean(x) for x in v]
    if isinstance(v, (bool, np.bool_)):
        return bool(v)
    if isinstance(v, (int, np.integer)):
        return int(v)
    if isinstance(v, (float, np.floating)):
        return num(v)
    return v


req = json.load(open("request.json"))["inputs"]
warnings = []


def fnum(key, default=None, minimum=None, positive=False):
    v = req.get(key, default)
    if v is None:
        return None
    try:
        v = float(v)
    except (TypeError, ValueError):
        fail(f"{key} must be a number, got {v!r}")
    if not math.isfinite(v):
        fail(f"{key} must be finite")
    if positive and v <= 0:
        fail(f"{key} must be above 0 (got {v:g})")
    if minimum is not None and v < minimum:
        fail(f"{key} must be at least {minimum:g} (got {v:g})")
    return v


m = fnum("mass_kg", positive=True)
if m is None:
    fail("give mass_kg, the moving mass", "e.g. mass_kg=0.0167")
g_along = fnum("gravity_mps2", 0.0)

# ---------------------------------------------------------------------------------------------
# The spring: F(x), the force needed to hold the mass at x, and its exact integral U(x).


class Curve:
    """A force-deflection curve: C2 cubic spline inside the data, an extension outside."""

    def __init__(self, x, f, extend, span_frac):
        order = np.argsort(x)
        x, f = np.asarray(x, float)[order], np.asarray(f, float)[order]
        if len(x) < 4:
            fail("the force-deflection curve needs at least 4 points", "give more points")
        if np.any(np.diff(x) <= 0):
            fail("the curve's deflections repeat or fold back: a spring needs one force per deflection",
                 "give a single-valued curve (filter one case with curve_filter) or drop repeated points")
        self.x, self.f = x, f
        cs = CubicSpline(x, f, bc_type="not-a-knot")
        self.cs = cs
        anti = cs.antiderivative()
        self.xs = x.tolist()
        self.c = cs.c.T.tolist()  # per interval [c3, c2, c1, c0] in (x - x_i)
        self.ca = anti.c.T.tolist()
        self.lo, self.hi = float(x[0]), float(x[-1])
        self.n = len(x) - 1
        span = (self.hi - self.lo) * span_frac
        self.ext = {}
        for side, xe in (("lower", self.lo), ("upper", self.hi)):
            fe, be = float(cs(xe)), float(cs(xe, 1))
            ce = 0.0
            if extend == "quadratic":
                sel = np.abs(x - xe) <= span + 1e-15
                s = x[sel] - xe
                r = f[sel] - fe - be * s
                den = float(np.sum(s ** 4))
                ce = float(np.sum(r * s ** 2) / den) if den > 0 else 0.0
            self.ext[side] = (xe, fe, be, ce, float(anti(xe)))

    def force(self, x):
        if x < self.lo:
            xe, fe, be, ce, _ = self.ext["lower"]
            s = x - xe
            return fe + s * (be + s * ce)
        if x > self.hi:
            xe, fe, be, ce, _ = self.ext["upper"]
            s = x - xe
            return fe + s * (be + s * ce)
        i = min(bisect.bisect_right(self.xs, x) - 1, self.n - 1)
        a, b, c_, d = self.c[i]
        s = x - self.xs[i]
        return d + s * (c_ + s * (b + s * a))

    def slope(self, x):
        if x < self.lo or x > self.hi:
            side = "lower" if x < self.lo else "upper"
            xe, fe, be, ce, _ = self.ext[side]
            return be + 2 * ce * (x - xe)
        i = min(bisect.bisect_right(self.xs, x) - 1, self.n - 1)
        a, b, c_, _ = self.c[i]
        s = x - self.xs[i]
        return c_ + s * (2 * b + s * 3 * a)

    def energy(self, x):
        if x < self.lo or x > self.hi:
            side = "lower" if x < self.lo else "upper"
            xe, fe, be, ce, ue = self.ext[side]
            s = x - xe
            return ue + s * (fe + s * (be / 2 + s * ce / 3))
        i = min(bisect.bisect_right(self.xs, x) - 1, self.n - 1)
        a, b, c_, d, e_ = self.ca[i]
        s = x - self.xs[i]
        return e_ + s * (d + s * (c_ + s * (b + s * a)))

    def roots(self):
        r = [float(t) for t in self.cs.roots(extrapolate=False) if math.isfinite(t)]
        fmax = float(np.max(np.abs(self.f))) or 1.0
        for xe in (self.lo, self.hi):
            if abs(float(self.cs(xe))) <= 1e-9 * fmax:
                r.append(xe)
        r.sort()
        out = []
        tol = 1e-9 * (self.hi - self.lo)
        for t in r:
            if not out or t - out[-1] > tol:
                out.append(t)
        return out


class Poly:
    """F = k x + k3 x^3 (x from the unstretched spring)."""

    def __init__(self, k, k3):
        self.k, self.k3 = k, k3
        self.lo, self.hi = -math.inf, math.inf

    def force(self, x):
        return x * (self.k + self.k3 * x * x)

    def slope(self, x):
        return self.k + 3 * self.k3 * x * x

    def energy(self, x):
        return x * x * (self.k / 2 + self.k3 * x * x / 4)

    def roots(self):
        r = [0.0]
        if self.k3 != 0 and -self.k / self.k3 > 0:
            a = math.sqrt(-self.k / self.k3)
            r = [-a, 0.0, a]
        return r


extend = req.get("extend", "quadratic")
if extend not in ("quadratic", "linear"):
    fail("extend must be \"quadratic\" or \"linear\"")
span_frac = fnum("extend_fit_span", 0.1, positive=True)
spring_kind = None
curve_note = {}
if "curve" in req or "curve_points" in req:
    spring_kind = "curve"
    x_scale = fnum("x_scale_m", 1.0, positive=True)
    f_scale = fnum("force_scale_N", 1.0, positive=True)
    EI, L = fnum("curve_EI_Nm2", positive=True), fnum("curve_length_m", positive=True)
    if (EI is None) != (L is None):
        fail("give both curve_EI_Nm2 and curve_length_m (a dimensionless strip curve), or neither")
    if EI is not None:
        x_scale, f_scale = L, EI / L ** 2
    sign = req.get("force_sign", "push")
    if sign not in ("push", "restoring"):
        fail("force_sign must be \"push\" (the force needed to hold the mass there) or \"restoring\" (the spring's force on the mass)")
    if "curve" in req:
        try:
            text = open(req["curve"]).read()
        except OSError as e:
            fail(f"cannot read the curve file: {e}", "give a CSV file, e.g. curve=@r0001/curves.csv")
        rows = list(csv.DictReader(io.StringIO(text)))
        if not rows:
            fail("the curve file has no rows")
        cx, cf = req.get("curve_x", "d_over_L"), req.get("curve_force", "force")
        for col in (cx, cf):
            if col not in rows[0]:
                fail(f"the curve file has no column {col!r}", f"columns are {list(rows[0].keys())}: set curve_x and curve_force")
        filt = req.get("curve_filter") or {}
        if not isinstance(filt, dict):
            fail("curve_filter must be an object, e.g. {\"precompression_pct\": 1}")
        sel = []
        for r_ in rows:
            ok = True
            for k_, v_ in filt.items():
                try:
                    ok = ok and float(r_[k_]) == float(v_)
                except (KeyError, ValueError):
                    ok = ok and str(r_.get(k_)) == str(v_)
            if ok:
                sel.append(r_)
        if not sel:
            fail("no rows of the curve file pass curve_filter", f"filter was {filt}")
        try:
            xs_ = [float(r_[cx]) for r_ in sel]
            fs_ = [float(r_[cf]) for r_ in sel]
        except ValueError:
            fail(f"columns {cx} and {cf} must hold numbers")
        curve_note["source"] = "file"
        curve_note["rows"] = len(sel)
    else:
        pts = req["curve_points"]
        try:
            xs_ = [float(p[0]) for p in pts]
            fs_ = [float(p[1]) for p in pts]
        except (TypeError, ValueError, IndexError):
            fail("curve_points must be a list of [deflection, force] pairs")
        curve_note["source"] = "inline"
        curve_note["rows"] = len(xs_)
    sgn = 1.0 if sign == "push" else -1.0
    spring = Curve(np.array(xs_) * x_scale, sgn * np.array(fs_) * f_scale, extend, span_frac)
    curve_note.update({"x_scale_m": x_scale, "force_scale_N": f_scale, "force_sign": sign, "extend": extend,
                       "data_from_m": spring.lo, "data_to_m": spring.hi})
elif "stiffness_N_per_m" in req:
    spring_kind = "stiffness"
    spring = Poly(fnum("stiffness_N_per_m"), fnum("cubic_N_per_m3", 0.0))
else:
    fail("give the spring: stiffness_N_per_m (with cubic_N_per_m3 for a Duffing spring), a curve file (curve), or curve_points",
         "e.g. stiffness_N_per_m=400, or curve=@r0001/curves.csv curve_EI_Nm2=7.893e-5 curve_length_m=0.05")

extra_k = fnum("extra_stiffness_N_per_m", 0.0)
scale = 1.0


def find_rests(sc):
    """Resting points of sc F(x) - m g = 0: stable (slope > 0) and unstable, inside the data."""
    rr = []
    if g_along == 0:
        rr = spring.roots()
    else:
        # solve sc F(x) = m g by bracketing on a grid through the data
        lo, hi = (spring.lo, spring.hi) if spring_kind == "curve" else (-1.0, 1.0)
        grid = np.linspace(lo, hi, 4001)
        h = np.array([sc * spring.force(t) - m * g_along for t in grid])
        for i in range(len(grid) - 1):
            if h[i] == 0:
                rr.append(float(grid[i]))
            elif h[i] * h[i + 1] < 0:
                rr.append(brentq(lambda t: sc * spring.force(t) - m * g_along, grid[i], grid[i + 1], xtol=1e-15))
    stable = [t for t in rr if spring.slope(t) > 0]
    unstable = [t for t in rr if spring.slope(t) < 0]
    return stable, unstable


def pick_rest(stable):
    if not stable:
        fail("the spring has no stable resting point in the given range",
             "check force_sign (push = the force needed to hold the mass there) and the curve")
    rs = req.get("rest_state", "lower")
    if "rest_near_m" in req:
        t = fnum("rest_near_m")
        return min(stable, key=lambda s: abs(s - t))
    if rs == "lower":
        return stable[0]
    if rs == "upper":
        return stable[-1]
    try:
        return stable[int(rs)]
    except (ValueError, IndexError):
        fail(f"rest_state must be \"lower\", \"upper\" or an index below {len(stable)}")


tune = fnum("tune_to_Hz", positive=True)
stable, unstable = find_rests(1.0)
x_r = pick_rest(stable)
if tune is not None:
    for _ in range(8):
        k_c = spring.slope(x_r)
        if k_c <= 0:
            fail("cannot tune: the curve has no positive stiffness at rest")
        scale = (m * (2 * math.pi * tune) ** 2 - extra_k) / k_c
        if scale <= 0:
            fail("cannot tune to that frequency: the extra stiffness alone is stiffer", "lower extra_stiffness_N_per_m or raise tune_to_Hz")
        stable, unstable = find_rests(scale)
        x_r = pick_rest(stable)
    if abs(scale - 1) > 0.1:
        warnings.append(f"the curve's force was scaled by {scale:.4g} to tune it to {tune:g} Hz: more than 10 %, a re-run of the spring itself would be truer")

U_r = scale * spring.energy(x_r) - m * g_along * x_r


def F_spring(x):
    return scale * spring.force(x) + extra_k * (x - x_r) - m * g_along


def U_spring(x):
    return scale * spring.energy(x) + 0.5 * extra_k * (x - x_r) ** 2 - m * g_along * x - U_r


K0 = scale * spring.slope(x_r) + extra_k
if K0 <= 0:
    fail("the spring has no positive stiffness at its resting point")
w0 = math.sqrt(K0 / m)
f0 = w0 / (2 * math.pi)
barriers = sorted(unstable)

# Barrier and peak restoring force between rest and each neighbouring barrier
wells = {}
for side, cand in (("inward_up", [b for b in barriers if b > x_r]), ("inward_down", [b for b in barriers if b < x_r])):
    if not cand:
        continue
    b = min(cand, key=lambda t: abs(t - x_r))
    grid = np.linspace(x_r, b, 2001)
    Fg = np.array([F_spring(t) for t in grid])
    i = int(np.argmax(np.abs(Fg)))
    wells[side] = {"barrier_at_mm": (b - x_r) * 1e3, "barrier_energy_mJ": U_spring(b) * 1e3,
                   "peak_force_N": float(abs(Fg[i])), "peak_force_at_mm": (grid[i] - x_r) * 1e3}

# ---------------------------------------------------------------------------------------------
# Damping, transducers, stops

c_m = fnum("damping_Ns_per_m", minimum=0)
zeta_m = fnum("zeta_mech", minimum=0)
if c_m is None:
    zeta_m = 0.0 if zeta_m is None else zeta_m
    c_m = 2 * zeta_m * m * w0
else:
    zeta_m = c_m / (2 * m * w0)
ze = req.get("zeta_elec", 0.0)
if ze == "matched":
    ze = zeta_m
try:
    ze = float(ze)
except (TypeError, ValueError):
    fail("zeta_elec must be a number or \"matched\"")
if ze < 0:
    fail("zeta_elec must be at least 0")
c_e = 2 * ze * m * w0

piezo = any(k in req for k in ("theta_N_per_V", "coupling_k2", "capacitance_F"))
theta = Cp = 0.0
load_spec = req.get("load_ohm", "best")
if piezo:
    Cp = fnum("capacitance_F", positive=True)
    if Cp is None:
        fail("give capacitance_F, the patch's clamped capacitance, with the piezo constants")
    if "theta_N_per_V" in req and "coupling_k2" in req:
        fail("give theta_N_per_V or coupling_k2, not both")
    if "theta_N_per_V" in req:
        theta = fnum("theta_N_per_V", positive=True)
    elif "coupling_k2" in req:
        theta = math.sqrt(fnum("coupling_k2", positive=True) * K0 * Cp)
    else:
        fail("give theta_N_per_V (force factor) or coupling_k2 with capacitance_F")
# coupling_k2 is the generalised ("expedient") coupling theta^2 / (K_short C_p); Halvorsen's
# k^2 = theta^2 / (K_open C_p) is coupling_k2 / (1 + coupling_k2).
k2 = theta ** 2 / (K0 * Cp) if piezo else 0.0

stops = {}
for side, key in (("lower", "stop_lower_m"), ("upper", "stop_upper_m")):
    if key in req:
        pos = fnum(key)
        if (side == "lower" and pos >= 0) or (side == "upper" and pos <= 0):
            fail(f"{key} is measured from the resting state: the lower stop below 0, the upper above",
                 "e.g. stop_lower_m=-0.00075 stop_upper_m=0.00075")
        stops[side] = {"at": pos}
K_s = fnum("stop_stiffness_N_per_m", 2.0e4, positive=True)
e_s = fnum("stop_restitution", 0.5)


def restitution(z):
    """Rebound ratio of an isolated impact on the push-only spring-dashpot, damping ratio z < 1."""
    wd = math.sqrt(1 - z * z)
    phi = math.pi - math.atan2(2 * z * wd, 1 - 2 * z * z)  # omega_d t_s
    ts_w = phi / wd  # omega t_s
    return -math.exp(-z * ts_w) * (math.cos(phi) - z / wd * math.sin(phi)), phi


if stops:
    if not (0 < e_s <= 1):
        fail("stop_restitution must be above 0 and at most 1")
    if e_s >= 1:
        z_s = 0.0
    else:
        e_min = restitution(0.999)[0]
        if e_s <= e_min:
            fail(f"stop_restitution below {e_min:.3f} cannot be reached by this contact model", "use a restitution of 0.05 or more")
        z_s = brentq(lambda z: restitution(z)[0] - e_s, 0.0, 0.999, xtol=1e-15)
    c_s = 2 * z_s * math.sqrt(K_s * m)
    ws = math.sqrt(K_s / m)
    t_contact = restitution(z_s)[1] / (ws * math.sqrt(1 - z_s ** 2))
else:
    z_s = c_s = t_contact = 0.0

# ---------------------------------------------------------------------------------------------
# Excitation

exc = req.get("excitation", "sine")
if exc not in ("sine", "sweep", "amplitude_sweep", "shock", "free"):
    fail("excitation must be sine, sweep, amplitude_sweep, shock or free")
rtol = fnum("rtol", 1e-9, positive=True)
if rtol < 1e-13 or rtol > 1e-4:
    fail("rtol must be between 1e-13 and 1e-4")
method = req.get("method", "DOP853")
if method not in ("DOP853", "RK45", "Radau", "LSODA"):
    fail("method must be DOP853, RK45, Radau or LSODA")
settle_tol = fnum("settle_tol", 1e-7, positive=True)
max_settle = int(fnum("max_settle_cycles", 3000, positive=True))
measure_cycles = int(fnum("measure_cycles", 50, positive=True))
start = req.get("start", "rest")
if start not in ("rest", "linear"):
    fail("start must be \"rest\" or \"linear\" (the small-signal steady state)")


def amp_from(f, prefix=""):
    """Peak base acceleration (m/s^2) at frequency f from the given RMS acceleration or velocity."""
    a = req.get(prefix + "accel_rms_mps2")
    v = req.get(prefix + "velocity_rms_mmps")
    if a is not None:
        return math.sqrt(2) * float(a)
    if v is not None:
        return math.sqrt(2) * float(v) / 1000 * 2 * math.pi * f
    return None


# ---------------------------------------------------------------------------------------------
# The integrator

R_load = None
SC = {}  # state scales for absolute tolerances


class Sim:
    def __init__(self, R):
        self.R = R
        self.mode = {"lower": False, "upper": False}
        self.nfev = 0
        self.segments = 0
        self.snaps = 0
        self.snap_times = []
        self.contact = {s: {"impacts": 0, "peak_force_N": 0.0, "max_pen_m": 0.0, "max_speed_mps": 0.0, "restitution": [], "contact_times": [], "t_in": None, "v_in": None} for s in stops}
        self.t = 0.0
        self.outside_time = 0.0
        self.max_outside = 0.0
        self.ke_max = 0.0

    def stop_force(self, side, u, v):
        if not self.mode[side]:
            return 0.0
        s = stops[side]["at"]
        if side == "upper":
            d, dd = u - s, v
            return -(K_s * d + c_s * dd)  # force on the mass (down)
        d, dd = s - u, -v
        return K_s * d + c_s * dd

    def rhs_factory(self, accel):
        R = self.R
        th, cp = theta, Cp
        cm, ce = c_m, c_e
        lo_on, up_on = self.mode["lower"], self.mode["upper"]
        s_lo = stops.get("lower", {}).get("at", 0.0)
        s_up = stops.get("upper", {}).get("at", 0.0)
        xr = x_r

        def rhs(t, y):
            u, v, V = y[0], y[1], y[2]
            fs = F_spring(xr + u)
            fst = 0.0
            if up_on:
                fst = -(K_s * (u - s_up) + c_s * v)
            elif lo_on:
                fst = K_s * (s_lo - u) - c_s * v
            a = accel(t)
            dV = (th * v - V / R) / cp if R else 0.0
            dv = (-fs - (cm + ce) * v - th * V + fst) / m - a
            return [v, dv, dV, -m * a * v, cm * v * v, ce * v * v, (V * V / R) if R else 0.0, -fst * v]
        return rhs

    def events(self):
        evs = []
        s_lo = stops.get("lower", {}).get("at")
        s_up = stops.get("upper", {}).get("at")
        for side in stops:
            s = stops[side]["at"]
            if self.mode[side]:
                if side == "upper":
                    ev = lambda t, y, s=s: K_s * (y[0] - s) + c_s * y[1]
                else:
                    ev = lambda t, y, s=s: K_s * (s - y[0]) - c_s * y[1]
                ev.terminal, ev.direction = True, -1
                ev.kind = ("leave", side)
            else:
                if side == "upper":
                    ev = lambda t, y, s=s: min(K_s * (y[0] - s), K_s * (y[0] - s) + c_s * y[1])
                else:
                    ev = lambda t, y, s=s: min(K_s * (s - y[0]), K_s * (s - y[0]) - c_s * y[1])
                ev.terminal, ev.direction = True, 1
                ev.kind = ("enter", side)
            evs.append(ev)
        for b in barriers:
            ev = lambda t, y, b=b: y[0] - (b - x_r)
            ev.terminal, ev.direction = False, 0
            ev.kind = ("barrier", b)
            evs.append(ev)
        return evs

    def run(self, y, t1, accel, ts, max_step):
        """Integrate from self.t to t1, stopping and restarting at every contact change.
        Returns the state at t1 and the samples at the requested times ts (ascending)."""
        out_t, out_y = [], []
        ts = np.asarray(ts, float)
        want_t1 = len(ts) > 0 and abs(ts[-1] - t1) <= 1e-12 * max(1.0, abs(t1))
        while self.t < t1:
            evs = self.events()
            te = ts[(ts > self.t) & (ts < t1 - 1e-12 * max(1.0, abs(t1)))]
            te = np.append(te, t1)
            in_contact = any(self.mode.values())
            sol = solve_ivp(self.rhs_factory(accel), (self.t, t1), y, method=method, rtol=rtol, atol=ATOL,
                            t_eval=te, events=evs or None, max_step=max_step, dense_output=in_contact)
            self.nfev += sol.nfev
            self.segments += 1
            if sol.status == -1:
                fail(f"the integrator stopped: {sol.message}", "loosen rtol or check the inputs")
            for j in range(len(sol.t)):
                if sol.t[j] < t1 or want_t1:
                    out_t.append(float(sol.t[j]))
                    out_y.append(sol.y[:, j].tolist())
            for i, ev in enumerate(evs):
                if ev.kind[0] == "barrier":
                    self.snaps += len(sol.t_events[i])
                    self.snap_times.extend(sol.t_events[i].tolist())
            hit = None
            for i, ev in enumerate(evs):
                if ev.terminal and len(sol.t_events[i]):
                    hit = (i, float(sol.t_events[i][0]), np.array(sol.y_events[i][0]))
            if in_contact:
                side = "upper" if self.mode["upper"] else "lower"
                tt = np.linspace(self.t, hit[1] if hit else t1, 201)
                yy = sol.sol(tt)
                f_ = np.abs([self.stop_force(side, yy[0, j], yy[1, j]) for j in range(len(tt))])
                j = int(np.argmax(f_))
                fpk = f_[j]
                if 0 < j < len(tt) - 1:  # refine the peak by a parabola through three samples
                    a_, b_, c_ = f_[j - 1], f_[j], f_[j + 1]
                    den = a_ - 2 * b_ + c_
                    if den < 0:
                        fpk = b_ - (a_ - c_) ** 2 / (8 * den)
                C = self.contact[side]
                C["peak_force_N"] = max(C["peak_force_N"], float(fpk))
                pen = (yy[0] - stops[side]["at"]) if side == "upper" else (stops[side]["at"] - yy[0])
                C["max_pen_m"] = max(C["max_pen_m"], float(np.max(pen)))
            if hit is None:
                self.t = t1
                y = sol.y[:, -1]
                break
            i, th_, yh = hit
            kind, side = evs[i].kind
            C = self.contact[side]
            if kind == "enter":
                self.mode[side] = True
                C["impacts"] += 1
                C["t_in"], C["v_in"] = th_, abs(yh[1])
                C["max_speed_mps"] = max(C["max_speed_mps"], abs(yh[1]))
            else:
                self.mode[side] = False
                if C["t_in"] is not None and C["v_in"]:
                    C["restitution"].append(abs(yh[1]) / C["v_in"])
                    C["contact_times"].append(th_ - C["t_in"])
            self.t, y = th_, yh
        return np.asarray(y, float), np.array(out_t), np.array(out_y).reshape(-1, 8)


def make_atol(U_scale, V_scale):
    E = 0.5 * K0 * U_scale ** 2
    return np.array([U_scale, U_scale * w0, V_scale, E, E, E, E, E]) * rtol


def linear_response(f, A, R):
    """Small-signal steady state about rest (closed form of the linearised pair)."""
    w = 2 * math.pi * f
    D = K0 - m * w * w + 1j * (c_m + c_e) * w
    if piezo and R:
        D += 1j * w * theta ** 2 * R / (1 + 1j * w * R * Cp)
    Z = -m * A / D
    Vc = (1j * w * theta * R * Z / (1 + 1j * w * R * Cp)) if (piezo and R) else 0j
    P_load = abs(Vc) ** 2 / (2 * R) if (piezo and R) else 0.0
    P_ideal = 0.5 * c_e * w * w * abs(Z) ** 2
    return Z, Vc, P_load, P_ideal


def linear_best_load(f):
    """R maximising the small-signal load power at f: from dP/dR = 0 of the lumped pair (derived
    here; it tends to 1/(w C_p) as the coupling goes to 0, the optimum of Halvorsen's eq. 9 at fixed X0),
    R_opt^2 = (a^2 + b^2) / ((b w Cp)^2 + (a w Cp + w theta^2)^2), a = K - m w^2, b = (c + c_e) w."""
    w = 2 * math.pi * f
    a = K0 - m * w * w
    b = (c_m + c_e) * w
    return math.sqrt((a * a + b * b) / ((b * w * Cp) ** 2 + (a * w * Cp + w * theta ** 2) ** 2))


def window_stats(sim, t, Y, f, e0, e1, T):
    """Readings over a measurement window: samples t, Y; energy states at its ends e0, e1; length T."""
    u = Y[:, 0]
    res = {}
    imax, imin = int(np.argmax(u)), int(np.argmin(u))

    def refine(i, sgn):
        if 0 < i < len(u) - 1:
            a_, b_, c_ = sgn * u[i - 1], sgn * u[i], sgn * u[i + 1]
            den = a_ - 2 * b_ + c_
            if den < 0:
                return sgn * (b_ - (a_ - c_) ** 2 / (8 * den))
        return u[i]
    umax, umin = refine(imax, 1), refine(imin, -1)
    res["swing_mm"] = (umax - umin) / 2 * 1e3
    res["swing_max_mm"] = umax * 1e3
    res["swing_min_mm"] = umin * 1e3
    res["mean_offset_mm"] = float(np.mean(u)) * 1e3
    res["swing_rms_mm"] = float(np.std(u)) * 1e3
    res["velocity_peak_mps"] = float(np.max(np.abs(Y[:, 1])))
    if f:
        w = 2 * math.pi * f
        ph = w * (t - t[0])
        a1 = 2 * float(np.mean(u * np.sin(ph)))
        b1 = 2 * float(np.mean(u * np.cos(ph)))
        res["fundamental_mm"] = math.hypot(a1, b1) * 1e3
        res["phase_lag_deg"] = (180.0 - math.degrees(math.atan2(b1, a1))) % 360.0
    d = (e1 - e0) / T
    res["power_load_uW"] = float(d[6]) * 1e6
    res["power_ideal_uW"] = float(d[5]) * 1e6
    res["power_uW"] = res["power_load_uW"] + res["power_ideal_uW"]
    res["power_input_uW"] = float(d[3]) * 1e6
    res["power_mech_loss_uW"] = float(d[4]) * 1e6
    res["power_stop_loss_uW"] = float(d[7]) * 1e6
    if piezo and sim.R:
        res["voltage_rms_V"] = float(np.sqrt(np.mean(Y[:, 2] ** 2)))
        res["voltage_peak_V"] = float(np.max(np.abs(Y[:, 2])))
    return res


def stored(y):
    return 0.5 * m * y[1] ** 2 + U_spring(x_r + y[0]) + 0.5 * Cp * y[2] ** 2 + stop_stored(y)


def stop_stored(y):
    return 0.0  # the stop's elastic energy is inside W_stop (work done on the stop)


def balance(sim, y0, y1):
    E_in = y1[3] - y0[3]
    E_out = (y1[4] - y0[4]) + (y1[5] - y0[5]) + (y1[6] - y0[6]) + (y1[7] - y0[7])
    dS = stored(y1) - stored(y0)
    den = max(abs(E_in), abs(E_out), sim.ke_max, 1e-300)
    return abs(E_in - E_out - dS) / den


def track(sim, Y):
    if len(Y):
        sim.ke_max = max(sim.ke_max, float(np.max(0.5 * m * Y[:, 1] ** 2)))
        x = x_r + Y[:, 0]
        if spring_kind == "curve":
            out = np.maximum(spring.lo - x, x - spring.hi)
            sim.max_outside = max(sim.max_outside, float(np.max(out)))
            return float(np.mean(out > 0))
    return 0.0


def steady(sim, y, f, A, label=""):
    """Drive at f with peak acceleration A from state y until steady (or max cycles), then measure."""
    T = 1.0 / f
    w = 2 * math.pi * f
    t_start = sim.t
    accel = lambda t: A * math.sin(w * (t - t_start))
    max_step = T / (200 if stops else 16)
    prev = None
    settled = False
    cycles = 0
    snaps_start = sim.snaps
    while cycles < max_settle:
        n = BLOCK_CYCLES
        t0 = sim.t
        ts = t0 + np.arange(1, n * SAMPLES_PER_CYCLE + 1) * (T / SAMPLES_PER_CYCLE)
        y0 = y.copy()
        y, tt, YY = sim.run(y, t0 + n * T, accel, ts, max_step)
        track(sim, YY)
        cycles += n
        u = YY[:, 0]
        ph = w * (tt - t_start)
        a1, b1 = 2 * np.mean(u * np.sin(ph)), 2 * np.mean(u * np.cos(ph))
        P = (y[4] - y0[4] + y[5] - y0[5] + y[6] - y0[6]) / (n * T)  # every loss: a proxy that is never 0
        cur = np.array([a1, b1, np.max(u), np.min(u), P])
        if prev is not None:
            scale_ = max(np.max(np.abs(cur[:4])), 1e-30)
            du = np.max(np.abs(cur[:4] - prev[:4])) / scale_
            dp = abs(cur[4] - prev[4]) / max(abs(cur[4]), 1e-300)
            if du < settle_tol and dp < settle_tol:
                settled = True
                break
        prev = cur
    # measurement window
    t0 = sim.t
    ts = t0 + np.arange(0, measure_cycles * SAMPLES_PER_CYCLE) * (T / SAMPLES_PER_CYCLE)
    e0 = y.copy()
    snaps0 = sim.snaps
    imp0 = {s: sim.contact[s]["impacts"] for s in stops}
    pk0 = {s: sim.contact[s]["peak_force_N"] for s in stops}
    for s in stops:
        sim.contact[s]["peak_force_N"] = 0.0
    tt0, YY0 = np.array([t0]), y.reshape(1, -1)
    y, tt, YY = sim.run(y, t0 + measure_cycles * T, accel, ts[1:], max_step)
    tt = np.concatenate([tt0, tt])
    YY = np.vstack([YY0, YY])
    out_frac = track(sim, YY)
    res = window_stats(sim, tt, YY, f, e0, y, measure_cycles * T)
    res["settled"] = settled
    res["settle_cycles"] = cycles
    res["snaps_measured"] = sim.snaps - snaps0
    res["snaps_step"] = sim.snaps - snaps_start
    if barriers:
        wi_ = lambda x: sum(1 for b_ in barriers if b_ < x)
        res["well_at_end"] = "rest" if wi_(x_r + y[0]) == wi_(x_r) else "other"
    res["time_outside_data_fraction"] = out_frac
    res["stops"] = {}
    for s in stops:
        C = sim.contact[s]
        res["stops"][s] = {"impacts_per_cycle": (C["impacts"] - imp0[s]) / measure_cycles,
                           "peak_force_N": C["peak_force_N"]}
        C["peak_force_N"] = max(C["peak_force_N"], pk0[s])
    res["_samples"] = (tt, YY, accel)
    return y, res


def y_start(f, A, R):
    y = np.zeros(8)
    if start == "linear" and f:
        Z, Vc, _, _ = linear_response(f, A, R)
        y[0], y[1], y[2] = Z.imag, (2 * math.pi * f) * Z.real, Vc.imag
    return y


# ---------------------------------------------------------------------------------------------
# Runs

values = {}
os.makedirs("out", exist_ok=True)
f_drive = fnum("frequency_Hz", positive=True)
if f_drive is None and exc in ("sine", "amplitude_sweep"):
    f_drive = f0
A_drive = amp_from(f_drive) if f_drive else None
if exc == "sine" and A_drive is None:
    fail("give the vibration: accel_rms_mps2 or velocity_rms_mmps (with frequency_Hz, default the natural frequency)")
if "accel_rms_mps2" in req and "velocity_rms_mmps" in req:
    fail("give accel_rms_mps2 or velocity_rms_mmps, not both")

# scales for the absolute tolerances
if exc in ("sine", "amplitude_sweep", "sweep"):
    fr = f_drive or fnum("f_start_Hz", f0) or f0
    A_ref = A_drive or amp_from(fr) or 1.0
    U_sc = abs(linear_response(fr, A_ref, None if not piezo else 1.0 / (2 * math.pi * fr * Cp))[0])
elif exc == "shock":
    U_sc = (fnum("shock_peak_mps2", 1.0) or 1.0) / w0 ** 2
else:
    U_sc = max(abs(fnum("u0_m", 0.0)), abs(fnum("v0_mps", 0.0)) / w0)
U_sc = max(U_sc, 1e-9)
if stops:
    U_sc = min(U_sc, max(abs(s["at"]) for s in stops.values()))
V_sc = theta * U_sc / Cp if piezo else 1.0
ATOL = make_atol(U_sc, V_sc)


def need_R():
    if not piezo:
        return None
    if load_spec == "best":
        fail(f"{exc} needs a fixed load: give load_ohm as a number", "find the best load first with a sine run (load_ohm=best)")
    return fnum("load_ohm", positive=True)


samples = None
load_table = None
sweep_rows = None
main = {}

if exc == "sine":
    f, A = f_drive, A_drive
    lin_R = None
    if piezo:
        lin_R = linear_best_load(f)
        R_c = 1.0 / (2 * math.pi * f * Cp)

        def run_R(R):
            sim = Sim(R)
            y = y_start(f, A, R)
            _, r = steady(sim, y, f, A)
            return sim, r

        if load_spec == "best":
            n_pts = int(fnum("load_points", 13, positive=True))
            grid = np.logspace(math.log10(R_c) - 1.5, math.log10(R_c) + 1.5, n_pts) if n_pts > 1 else [R_c]
            load_table = {}
            cache = {}
            for R in grid:
                sim_, r_ = run_R(float(R))
                cache[float(R)] = r_["power_load_uW"]
                load_table[f"R{len(load_table) + 1:02d}"] = {"name": f"{R:.4g} ohm", "load_ohm": float(R), "power_uW": r_["power_load_uW"],
                                                              "voltage_rms_V": r_.get("voltage_rms_V"), "swing_mm": r_["swing_mm"],
                                                              "snaps": r_["snaps_measured"], "settled": r_["settled"]}
            best = max(cache, key=cache.get)
            j = list(cache).index(best)
            lo = math.log10(list(cache)[max(j - 1, 0)])
            hi = math.log10(list(cache)[min(j + 1, len(cache) - 1)])
            if hi > lo:
                opt = minimize_scalar(lambda lr: -run_R(10 ** lr)[1]["power_load_uW"], bounds=(lo, hi), method="bounded",
                                      options={"xatol": fnum("load_xatol", 1e-5, positive=True)})
                R_load = float(10 ** opt.x)
            else:
                R_load = best
        else:
            R_load = fnum("load_ohm", positive=True)
    sim = Sim(R_load)
    y = y_start(f, A, R_load)
    y_init = y.copy()
    y, main = steady(sim, y, f, A)
    Z, Vc, P_lin_load, P_lin_ideal = linear_response(f, A, R_load)
    values["linear_estimate"] = {"swing_mm": abs(Z) * 1e3, "power_load_uW": P_lin_load * 1e6, "power_ideal_uW": P_lin_ideal * 1e6,
                                 "power_uW": (P_lin_load + P_lin_ideal) * 1e6}
    D = K0 - m * (2 * math.pi * f) ** 2
    values["linear_estimate"]["phase_lag_deg"] = math.degrees(math.atan2((c_m + c_e) * 2 * math.pi * f, D))
    if piezo:
        values["linear_estimate"]["best_load_ohm"] = lin_R
        _, _, P_opt, _ = linear_response(f, A, lin_R)
        values["linear_estimate"]["best_power_uW"] = P_opt * 1e6
    samples = main.pop("_samples")
    values.update({k: v for k, v in main.items()})
    values["frequency_Hz"] = f
    values["base_accel_peak_mps2"] = A
    values["base_velocity_rms_mmps"] = A / (2 * math.pi * f) / math.sqrt(2) * 1e3
    if piezo:
        values["load_ohm"] = R_load
        if load_table is not None:
            values["best_load_ohm"] = R_load
            values["best_power_uW"] = main["power_load_uW"]
            values["load_table"] = load_table
            with open("out/load.csv", "w", newline="") as fh:
                w_ = csv.writer(fh)
                w_.writerow(["load_ohm", "power_uW", "voltage_rms_V", "swing_mm", "snaps", "settled"])
                for r_ in load_table.values():
                    w_.writerow([f"{r_['load_ohm']:.6g}", f"{r_['power_uW']:.9g}", f"{(r_['voltage_rms_V'] or 0):.6g}", f"{r_['swing_mm']:.6g}", r_["snaps"], r_["settled"]])
    lin_pw = values["linear_estimate"]["power_uW"]
    values["power_vs_linear"] = values["power_uW"] / lin_pw if lin_pw > 0 else None
    values["swing_vs_linear"] = values["swing_mm"] / values["linear_estimate"]["swing_mm"]
    if not main["settled"]:
        warnings.append(f"no steady state within {max_settle} cycles (the motion may be chaotic, or snapping): readings are averages over the last {measure_cycles} cycles")

elif exc in ("sweep", "amplitude_sweep"):
    R_load = need_R()
    sim = Sim(R_load)
    rows = []
    if exc == "sweep":
        fa, fb = fnum("f_start_Hz", positive=True), fnum("f_stop_Hz", positive=True)
        if fa is None or fb is None:
            fail("a sweep needs f_start_Hz and f_stop_Hz")
        nst = int(fnum("sweep_steps", 41, positive=True))
        fs_ = list(np.linspace(fa, fb, nst))
        direction = req.get("sweep_direction", "both")
        if direction not in ("up", "down", "both"):
            fail("sweep_direction must be up, down or both")
        up = sorted(fs_)
        plan = [("up", f_, amp_from(f_)) for f_ in up] if direction in ("up", "both") else []
        if direction in ("down", "both"):
            plan += [("down", f_, amp_from(f_)) for f_ in up[::-1]]
        if any(p[2] is None for p in plan):
            fail("give the vibration: accel_rms_mps2 or velocity_rms_mmps (held at each frequency)")
    else:
        levels = req.get("levels_velocity_rms_mmps")
        kind = "velocity_rms_mmps"
        if levels is None:
            levels = req.get("levels_accel_rms_mps2")
            kind = "accel_rms_mps2"
        if not levels:
            fail("an amplitude sweep needs levels_velocity_rms_mmps or levels_accel_rms_mps2 (a list, in order)")
        f = f_drive
        plan = []
        for lv in levels:
            A_ = math.sqrt(2) * float(lv) * (1e-3 * 2 * math.pi * f if kind == "velocity_rms_mmps" else 1.0)
            plan.append((f"{float(lv):g}", f, A_))
    y = y_start(plan[0][1], plan[0][2], R_load)
    y_init = y.copy()
    for i, (tag, f_, A_) in enumerate(plan):
        y, r = steady(sim, y, f_, A_)
        r.pop("_samples")
        row = {"name": f"{i + 1:02d} {tag} {f_:.4g} Hz", "direction": tag if exc == "sweep" else None, "frequency_Hz": f_,
               "base_accel_peak_mps2": A_, "base_velocity_rms_mmps": A_ / (2 * math.pi * f_) / math.sqrt(2) * 1e3,
               "swing_mm": r["swing_mm"], "swing_max_mm": r["swing_max_mm"], "swing_min_mm": r["swing_min_mm"],
               "power_uW": r["power_uW"], "snaps": r["snaps_step"], "snaps_measured": r["snaps_measured"],
               "well_at_end": r.get("well_at_end"), "settled": r["settled"],
               "time_outside_data_fraction": r["time_outside_data_fraction"]}
        if exc == "amplitude_sweep":
            row["name"] = f"{i + 1:02d} {tag} {kind.split('_')[0]}"
            row["level"] = float(tag)
        for s in stops:
            row[f"stop_{s}_peak_force_N"] = r["stops"][s]["peak_force_N"]
            row[f"stop_{s}_impacts_per_cycle"] = r["stops"][s]["impacts_per_cycle"]
        rows.append(row)
    sweep_rows = rows
    cols = [k for k in rows[0].keys() if k != "name"]
    with open("out/sweep.csv", "w", newline="") as fh:
        w_ = csv.writer(fh)
        w_.writerow(["step"] + cols)
        for r_ in rows:
            w_.writerow([r_["name"]] + [r_[c] if not isinstance(r_[c], float) else f"{r_[c]:.9g}" for c in cols])
    values["sweep"] = {f"s{i + 1:02d}": r_ for i, r_ in enumerate(rows)}
    best = max(rows, key=lambda r_: r_["power_uW"])
    values["peak_power_uW"] = best["power_uW"]
    values["peak_power_frequency_Hz"] = best["frequency_Hz"]
    big = max(rows, key=lambda r_: r_["swing_mm"])
    values["peak_swing_mm"] = big["swing_mm"]
    values["peak_swing_frequency_Hz"] = big["frequency_Hz"]
    values["swing_mm"] = big["swing_mm"]
    values["power_uW"] = best["power_uW"]
    values["unsettled_steps"] = sum(1 for r_ in rows if not r_["settled"])
    values["time_outside_data_fraction"] = max(r_["time_outside_data_fraction"] for r_ in rows)
    if exc == "sweep":
        ups = [r_ for r_ in rows if r_["direction"] == "up"]
        dns = [r_ for r_ in rows if r_["direction"] == "down"]
        if ups and dns:
            gap = max(abs(a["swing_mm"] - b["swing_mm"]) / max(a["swing_mm"], b["swing_mm"], 1e-30) for a, b in zip(ups, dns[::-1]))
            values["up_down_max_difference"] = gap
            values["hysteresis"] = gap > 0.05
    else:
        snapped = [r_ for r_ in rows if r_["snaps"] > 0]
        values["snap_level"] = snapped[0]["level"] if snapped else None
        quiet = [r_ for r_ in rows if r_["snaps"] == 0 and (not snapped or r_["level"] < snapped[0]["level"])]
        values["last_level_in_well"] = quiet[-1]["level"] if quiet else None
        values["levels_unit"] = "mm/s RMS" if kind == "velocity_rms_mmps" else "m/s^2 RMS"
        values["frequency_Hz"] = f_drive
    if values["unsettled_steps"]:
        warnings.append(f"{values['unsettled_steps']} of {len(rows)} steps did not settle within {max_settle} cycles: their readings are averages over the last {measure_cycles} cycles")
    main = {}

else:  # shock or free: one transient record
    R_load = need_R()
    sim = Sim(R_load)
    y = np.zeros(8)
    if exc == "free":
        y[0], y[1] = fnum("u0_m", 0.0), fnum("v0_mps", 0.0)
    y_init = y.copy()
    rec = fnum("record_s", 1.0, positive=True)
    fs_rate = max(SAMPLES_PER_CYCLE * f0, 20000.0)
    max_step = (1 / f0) / (200 if stops else 16)
    tt_all, YY_all = [np.array([0.0])], [y.reshape(1, -1)]
    if exc == "shock":
        P = fnum("shock_peak_mps2")
        tau = fnum("shock_duration_s", positive=True)
        if P is None or tau is None:
            fail("a shock needs shock_peak_mps2 (peak base acceleration, signed) and shock_duration_s (half-sine)")
        ts = np.arange(1, int(tau * fs_rate) + 1) / fs_rate
        y, tt, YY = sim.run(y, tau, lambda t: P * math.sin(math.pi * t / tau), ts, min(max_step, tau / 50))
        tt_all.append(tt), YY_all.append(YY)
        values["shock_peak_mps2"], values["shock_duration_s"] = P, tau
    t_now = sim.t
    ts = t_now + np.arange(1, int(rec * fs_rate) + 1) / fs_rate
    y, tt, YY = sim.run(y, t_now + rec, lambda t: 0.0, ts, max_step)
    tt_all.append(tt), YY_all.append(YY)
    tt = np.concatenate(tt_all)
    YY = np.vstack(YY_all)
    values["time_outside_data_fraction"] = track(sim, YY)
    st = window_stats(sim, tt, YY, None, y_init, y, tt[-1] - tt[0])
    values.update({k: st[k] for k in ("swing_max_mm", "swing_min_mm", "velocity_peak_mps")})
    values["energy_lost_mJ"] = float(y[4] + y[5] + y[6] + y[7] - y_init[4] - y_init[5] - y_init[6] - y_init[7]) * 1e3
    if exc == "free":
        # logarithmic decrement and damped frequency from successive maxima (refined by parabolas)
        u = YY[:, 0]
        pk = [i for i in range(1, len(u) - 1) if u[i] > u[i - 1] and u[i] >= u[i + 1] and u[i] > 0]
        tp, up_ = [], []
        for i in pk:
            a_, b_, c_ = u[i - 1], u[i], u[i + 1]
            den = a_ - 2 * b_ + c_
            dt = tt[i + 1] - tt[i]
            off = 0.5 * (a_ - c_) / den if den < 0 else 0.0
            tp.append(tt[i] + off * dt)
            up_.append(b_ - (a_ - c_) ** 2 / (8 * den) if den < 0 else b_)
        if len(up_) >= 3 and all(v > 0 for v in up_):
            dec = [math.log(up_[i] / up_[i + 1]) for i in range(len(up_) - 1)]
            values["log_decrement"] = float(np.mean(dec[: min(10, len(dec))]))
            values["damped_frequency_Hz"] = float(1.0 / np.mean(np.diff(tp[: min(11, len(tp))])))
            values["peaks_used"] = min(11, len(tp))
    samples = (tt, YY, None)
    main = {}

# ---------------------------------------------------------------------------------------------
# Readings common to every run

values["snaps"] = sim.snaps
values["stays_in_well"] = sim.snaps == 0
if barriers:
    x_end = x_r + y[0]
    wi = lambda x: sum(1 for b in barriers if b < x)
    values["final_well"] = "rest" if wi(x_end) == wi(x_r) else "other"
    if exc in ("shock", "free") or exc == "sine":
        T_total = sim.t
        values["snaps_per_s"] = sim.snaps / T_total if T_total > 0 else 0.0
values["energy_balance_error"] = balance(sim, y_init, y)
stops_out = {}
for s in stops:
    C = sim.contact[s]
    stops_out[s] = {"name": f"{s} stop", "at_mm": stops[s]["at"] * 1e3, "impacts": C["impacts"],
                    "peak_force_N": C["peak_force_N"], "max_squeeze_mm": C["max_pen_m"] * 1e3,
                    "max_impact_speed_mps": C["max_speed_mps"]}
    if exc == "sine" and main:
        stops_out[s]["impacts_per_cycle"] = main["stops"][s]["impacts_per_cycle"]
        stops_out[s]["peak_force_steady_N"] = main["stops"][s]["peak_force_N"]
    if C["restitution"]:
        stops_out[s]["restitution_measured"] = C["restitution"][0]
        stops_out[s]["contact_time_s"] = C["contact_times"][0]
if stops:
    values["stops"] = stops_out
    values["stop_model"] = {"stiffness_N_per_m": K_s, "restitution": e_s, "damping_ratio": z_s, "damping_Ns_per_m": c_s,
                            "contact_time_s": t_contact, "law": "push-only spring and dashpot, damping set from the restitution"}
values["natural_frequency_Hz"] = f0
values["stiffness_N_per_m"] = K0
values["mass_kg"] = m
values["zeta_mech"] = zeta_m
values["zeta_elec"] = ze
values["damping_Ns_per_m"] = c_m
values["rest_m"] = x_r
if piezo:
    values["coupling_k2"] = k2
    values["theta_N_per_V"] = theta
    values["capacitance_F"] = Cp
    values["open_circuit_frequency_Hz"] = math.sqrt((K0 + theta ** 2 / Cp) / m) / (2 * math.pi)
if spring_kind == "curve":
    sp = {"rest_m": x_r, "scale": scale, "extra_stiffness_N_per_m": extra_k, "resting_states_m": stable, "barriers_m": barriers,
          "data_below_rest_mm": (spring.lo - x_r) * 1e3, "data_above_rest_mm": (spring.hi - x_r) * 1e3}
    sp.update(curve_note)
    for side in ("lower", "upper"):
        xe, fe, be, ce, _ = spring.ext[side]
        sp[f"extension_{side}"] = {"at_m": xe, "slope_N_per_m": be * scale, "curvature_N_per_m2": ce * scale}
    sp.update(wells)
    values["spring"] = sp
    values["max_outside_data_mm"] = sim.max_outside * 1e3 if sim.max_outside > 0 else 0.0
    if sim.max_outside > 0:
        warnings.append(f"the mass went {sim.max_outside * 1e3:.3g} mm beyond the curve's data ({extend} extension): there the spring is extrapolated, not computed")
elif barriers:
    values["spring"] = {"barriers_m": barriers, "resting_states_m": stable}
    values["max_outside_data_mm"] = 0.0
else:
    values["max_outside_data_mm"] = 0.0
values.setdefault("time_outside_data_fraction", 0.0)
values["integrator"] = {"method": method, "library": "scipy.integrate.solve_ivp (SciPy 1.16.1)", "rtol": rtol,
                        "atol": "rtol x state scale", "state_scale_m": U_sc, "evaluations": sim.nfev, "segments": sim.segments,
                        "events": "stop contact, separation, barrier crossing",
                        "max_step_s": (1 / (f_drive or f0)) / (200 if stops else 16)}
if values["energy_balance_error"] > 1e-5:
    warnings.append(f"energy balance error {values['energy_balance_error']:.2g}: tighten rtol")
if spring_kind == "curve" and barriers and sim.snaps:
    warnings.append(f"the mass snapped across {sim.snaps} times")
values["excitation"] = exc
values["warnings"] = warnings
values["ok"] = not warnings

# ---------------------------------------------------------------------------------------------
# Files: time history, the spring used, a plot

tt, YY, accel = samples if samples else (None, None, None)
if tt is not None:
    keep = slice(None) if len(tt) <= 40000 else slice(len(tt) - 40000, None)
    with open("out/history.csv", "w", newline="") as fh:
        w_ = csv.writer(fh)
        w_.writerow(["t_s", "base_accel_mps2", "u_mm", "v_mps", "voltage_V", "spring_force_N"])
        for t_, row in zip(tt[keep], YY[keep]):
            a_ = accel(t_) if accel else 0.0
            w_.writerow([f"{t_:.9g}", f"{a_:.9g}", f"{row[0] * 1e3:.9g}", f"{row[1]:.9g}", f"{row[2]:.9g}", f"{F_spring(x_r + row[0]):.9g}"])

u_lo = min(float(np.min(YY[:, 0])) if YY is not None else 0.0, min([s["at"] for s in stops.values()] + [0.0]))
u_hi = max(float(np.max(YY[:, 0])) if YY is not None else 0.0, max([s["at"] for s in stops.values()] + [0.0]))
if sweep_rows:
    u_lo = min(u_lo, min(r_["swing_min_mm"] for r_ in sweep_rows) / 1e3)
    u_hi = max(u_hi, max(r_["swing_max_mm"] for r_ in sweep_rows) / 1e3)
pad = 0.25 * max(u_hi - u_lo, 1e-6)
ug = np.linspace(u_lo - pad, u_hi + pad, 401)
with open("out/spring.csv", "w", newline="") as fh:
    w_ = csv.writer(fh)
    w_.writerow(["u_mm", "force_N", "energy_mJ", "from"])
    for u_ in ug:
        x_ = x_r + u_
        src = "data" if spring_kind != "curve" or spring.lo <= x_ <= spring.hi else "extension"
        w_.writerow([f"{u_ * 1e3:.9g}", f"{F_spring(x_):.9g}", f"{U_spring(x_) * 1e3:.9g}", src])

import matplotlib

matplotlib.use("Agg")
import matplotlib.pyplot as plt

panels = 3 if (load_table or sweep_rows) else 2
fig, axs = plt.subplots(panels, 1, figsize=(7.5, 3.0 * panels), dpi=100)
ax = axs[0]
if sweep_rows:
    xs_k = "frequency_Hz" if exc == "sweep" else "level"
    for d_, st_ in (("up", "-o"), ("down", "--s"), (None, "-o")):
        rr = [r_ for r_ in sweep_rows if r_.get("direction") == d_] if exc == "sweep" else (sweep_rows if d_ is None else [])
        if rr:
            ax.plot([r_[xs_k] for r_ in rr], [r_["swing_max_mm"] for r_ in rr], st_, ms=3, label=f"max {d_ or ''}")
            ax.plot([r_[xs_k] for r_ in rr], [r_["swing_min_mm"] for r_ in rr], st_, ms=3, label=f"min {d_ or ''}")
    ax.set_xlabel("frequency (Hz)" if exc == "sweep" else f"level ({values.get('levels_unit')})")
    ax.set_ylabel("deflection from rest (mm)")
    ax.legend(fontsize=7)
else:
    n_show = len(tt) if exc in ("free", "shock") else min(len(tt), 8 * SAMPLES_PER_CYCLE)
    ax.plot(tt[-n_show:], YY[-n_show:, 0] * 1e3, lw=1.0)
    ax.set_xlabel("time (s)")
    ax.set_ylabel("deflection from rest (mm)")
for s in stops.values():
    ax.axhline(s["at"] * 1e3, color="tab:red", lw=0.8, ls=":")
ax.grid(alpha=0.3)
ax.set_title(f"dynamics: {exc}, f_n {f0:.4g} Hz" + (f", {values.get('frequency_Hz', 0):.4g} Hz" if exc == "sine" else ""))
ax = axs[1]
Fg = np.array([F_spring(x_r + u_) for u_ in ug])
inside = np.array([spring_kind != "curve" or spring.lo <= x_r + u_ <= spring.hi for u_ in ug])
ax.plot(ug[inside] * 1e3, Fg[inside], "-", lw=1.4, label="spring (data)")
if (~inside).any():
    ax.plot(ug[~inside] * 1e3, Fg[~inside], ".", ms=2, color="tab:orange", label=f"spring ({extend} extension)")
ax.axvspan(u_lo * 1e3, u_hi * 1e3, color="0.85", alpha=0.5, label="motion")
ax.axhline(0, color="0.5", lw=0.6)
ax.set_xlabel("deflection from rest (mm)")
ax.set_ylabel("force to hold (N)")
ax.legend(fontsize=7)
ax.grid(alpha=0.3)
if load_table:
    ax = axs[2]
    rr = sorted(load_table.values(), key=lambda r_: r_["load_ohm"])
    ax.semilogx([r_["load_ohm"] for r_ in rr], [r_["power_uW"] for r_ in rr], "-o", ms=3, label="time-domain")
    ax.axvline(R_load, color="tab:green", lw=0.8, label=f"best {R_load:.3g} ohm")
    ax.set_xlabel("load (ohm)")
    ax.set_ylabel("power into load (uW)")
    ax.legend(fontsize=7)
    ax.grid(alpha=0.3)
elif sweep_rows:
    ax = axs[2]
    xs_k = "frequency_Hz" if exc == "sweep" else "level"
    ax.plot([r_[xs_k] for r_ in sweep_rows], [r_["power_uW"] for r_ in sweep_rows], "o", ms=3)
    ax.set_xlabel("frequency (Hz)" if exc == "sweep" else "level")
    ax.set_ylabel("harvested power (uW)")
    ax.grid(alpha=0.3)
fig.tight_layout()
fig.savefig("out/plot.png", metadata={"Software": None})

json.dump({"values": clean(values)}, open("result.json", "w"))
