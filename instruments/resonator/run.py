# /// script
# requires-python = ">=3.11"
# dependencies = ["numpy==2.3.2"]
# ///
"""Bench instrument: a vibration energy harvester as a base-excited mass-spring-damper (Williams
and Yates' model): a mass m on a spring tuned to f_n, mechanical damping zeta_m, electrical
(harvested) damping zeta_e, on a base vibrating at f with acceleration a. Relative motion
Z = m A / (k - m w^2 + i c w), A the base acceleration amplitude; harvested power
P = (1/2) c_e w^2 |Z|^2 with c_e = 2 zeta_e m w_n. At resonance with zeta_e = zeta_m this is
m A^2 / (16 zeta_m w_n).

Readings: power at the operating frequency, relative swing, half-power bandwidth, the power if the
source runs a given percent off tune, the power across a frequency sweep (power.csv), the margin
against a power budget, and the piezoelectric coupling a transducer needs to reach zeta_e (an
estimate: k^2 >= 4 zeta_e for a resistively loaded patch at small coupling)."""
import csv
import json
import math
import os

import numpy as np


def fail(error, hint=None):
    json.dump({"error": error, "hint": hint}, open("result.json", "w"))
    raise SystemExit(0)


req = json.load(open("request.json"))["inputs"]
m = float(req.get("mass_kg", 0.01))
fn = float(req.get("natural_frequency_Hz", 25.0))
zm = float(req.get("zeta_mech", 0.01))
ze = req.get("zeta_elec", "matched")
ze = zm if ze == "matched" else float(ze)
f0 = float(req.get("frequency_Hz", fn))
if "accel_rms_mps2" in req:
    A = math.sqrt(2) * float(req["accel_rms_mps2"])
elif "velocity_rms_mmps" in req:
    A = math.sqrt(2) * float(req["velocity_rms_mmps"]) / 1000 * 2 * math.pi * f0
else:
    fail("give the vibration: accel_rms_mps2 or velocity_rms_mmps")
if min(m, fn, f0) <= 0 or zm <= 0 or ze < 0:
    fail("mass, frequencies and damping must be positive")
wn = 2 * math.pi * fn
k = m * wn ** 2
zt = zm + ze


def response(f):
    w = 2 * math.pi * f
    Z = m * A / complex(k - m * w ** 2, 2 * zt * m * wn * w)  # amplitude (m)
    P = 0.5 * (2 * ze * m * wn) * w ** 2 * abs(Z) ** 2  # mean power (W)
    return abs(Z), P


Z0, P0 = response(f0)
fs = np.linspace(0.8 * fn, 1.2 * fn, 801)
Ps = np.array([response(f)[1] for f in fs])
Pmax = Ps.max()
above = fs[Ps >= Pmax / 2]
bw = float(above.max() - above.min()) if len(above) > 1 else 0.0
off = float(req.get("detune_pct", 2.0))
_, P_off = response(f0 * (1 + off / 100))
budget = req.get("power_budget_uW")
os.makedirs("out", exist_ok=True)
with open("out/power.csv", "w", newline="") as fh:
    w_ = csv.writer(fh)
    w_.writerow(["frequency_Hz", "power_uW", "swing_mm"])
    for f in fs[::4]:
        z_, p_ = response(f)
        w_.writerow([f"{f:.5f}", f"{p_ * 1e6:.6f}", f"{z_ * 1000:.6f}"])
values = {
    "power_uW": P0 * 1e6,
    "swing_mm": Z0 * 1000,
    "peak_power_uW": float(Pmax * 1e6),
    "bandwidth_Hz": bw,
    "detune_pct": off,
    "power_detuned_uW": P_off * 1e6,
    "stiffness_N_per_m": k,
    "base_accel_peak_mps2": A,
    "coupling_k2_needed": 4 * ze,
    "zeta_total": zt,
}
if budget is not None:
    values["power_budget_uW"] = float(budget)
    values["margin"] = P0 * 1e6 / float(budget)
    values["meets_budget"] = P0 * 1e6 >= float(budget)
    values["meets_budget_detuned"] = P_off * 1e6 >= float(budget)
    values["warnings"] = [] if values["meets_budget_detuned"] else [f"{off:g} % off tune the power falls to {P_off * 1e6:.3g} µW, below the {float(budget):g} µW budget: tune the resonator in assembly"]
json.dump({"values": values}, open("result.json", "w"))
