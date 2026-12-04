# /// script
# requires-python = ">=3.11"
# dependencies = []
# ///
"""Bench instrument: infinite-life fatigue check of a part under a steady (mean) stress plus an
alternating one, by the classic mean-stress rules: Goodman (s_a/S_e + s_m/S_u = 1/n),
Soderberg (yield in place of ultimate), Gerber (s_a/S_e + (s_m/S_u)^2 = 1/n), and the first-cycle
yield check (s_a + s_m <= S_y / n). S_e is the endurance limit of the part as made (the user gives
it, with any surface, size and reliability factors already applied). Readings: the safety factor
by each rule and whether the governing one (Goodman by default) meets the required factor."""
import json
import math


def fail(error, hint=None):
    json.dump({"error": error, "hint": hint}, open("result.json", "w"))
    raise SystemExit(0)


req = json.load(open("request.json"))["inputs"]
if "alternating_MPa" not in req and "alternating_per_mm_MPa" in req and "swing_mm" in req:
    # A vibrating part: alternating stress = stress per mm of motion x the motion's amplitude.
    req["alternating_MPa"] = float(req["alternating_per_mm_MPa"]) * float(req["swing_mm"])
try:
    sm, sa = float(req["mean_MPa"]), float(req["alternating_MPa"])
    Su, Se = float(req["ultimate_MPa"]), float(req["endurance_MPa"])
except KeyError as e:
    fail(f"missing {e}", "give mean_MPa, alternating_MPa, ultimate_MPa, endurance_MPa (and yield_MPa)")
Sy = float(req.get("yield_MPa", 0.9 * Su))
need = float(req.get("required_factor", 1.5))
rule = req.get("rule", "goodman")
if min(Su, Se, Sy) <= 0 or sa < 0:
    fail("strengths must be positive and the alternating stress not negative")
sm_ = abs(sm)
goodman = 1 / (sa / Se + sm_ / Su) if sa or sm_ else math.inf
soderberg = 1 / (sa / Se + sm_ / Sy) if sa or sm_ else math.inf
# Gerber: solve (n sa/Se) + (n sm/Su)^2 = 1 for n.
if sm_ == 0:
    gerber = Se / sa if sa else math.inf
else:
    a, b = (sm_ / Su) ** 2, sa / Se
    gerber = (-b + math.sqrt(b * b + 4 * a)) / (2 * a)
first_yield = Sy / (sa + sm_) if (sa + sm_) else math.inf
gov = {"goodman": goodman, "soderberg": soderberg, "gerber": gerber}[rule]
ok = gov >= need and first_yield >= need
warn = []
if gov < need:
    warn.append(f"{rule.capitalize()} safety factor {gov:.2f} is below the required {need:g}: lower the stresses or use a stronger material")
if first_yield < need:
    warn.append(f"peak stress {sa + sm_:.0f} MPa leaves a yield factor of {first_yield:.2f}, below {need:g}")


def fin(x):
    return None if not math.isfinite(x) else x


json.dump({"values": {"goodman_factor": fin(goodman), "soderberg_factor": fin(soderberg), "gerber_factor": fin(gerber), "yield_factor": fin(first_yield),
                      "alternating_MPa": sa, "mean_MPa": sm, "governing_rule": rule, "governing_factor": fin(gov), "required_factor": need, "infinite_life": ok, "peak_stress_MPa": sa + sm_, "warnings": warn}},
          open("result.json", "w"))
