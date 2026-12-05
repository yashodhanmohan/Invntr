"""Record the site's real project (the motor vibration harvester) by running its recipe.

    python3 site/record_case.py [<invntr binary>]

The project is `examples/harvester/harvester.json`: a recipe, the study as a file any lab can run
again. This script runs it in a new, empty lab with this checkout's instruments (admitting the
ones it needs), and writes `site/data/case.json` from what came back: which steps ran, which
readings agree with the recipe's, how long it took, and the readings the pages cite, each with the
step it comes from. Nothing is typed by hand, and a reading that did not agree is not recorded as
if it had: the script stops.

Two blocks of the data file are not made here and are carried over as they are:

- `history`: the first design (a buckled strip), from the reports of the lab where the project
  was first done in November 2026. That lab was not kept and those runs' inputs were not saved in
  full, so that part cannot be run again; the pages say so.
- `elsewhere`: the same recipe run on another machine (a note added by hand after doing it).
"""
import json
import os
import platform
import subprocess
import sys
import tempfile
import time
from pathlib import Path

SITE = Path(__file__).resolve().parent
REPO = SITE.parent
RECIPE = REPO / "examples" / "harvester" / "harvester.json"

# The readings the pages cite: name -> (step, reading as the recipe names it, multiplier).
CITED = {
    "resonance_Hz": ("cantilever", "sc_frequency_Hz", 1),
    "coupling_k2": ("cantilever", "coupling_k2", 1),
    "beam_length_mm": ("cantilever", "length_m", 1e3),
    "tip_mass_g": ("cantilever", "tip_mass_kg", 1e3),
    "resistor_uW": ("healthy", "power_uW", 1),
    "best_load_kohm": ("healthy", "best_load_ohm", 1e-3),
    "swing_mm": ("healthy", "swing_mm", 1),
    "damping": ("healthy", "zeta_mech", 1),
    "motor_Hz": ("healthy", "frequency_Hz", 1),
    "resistor_slow_uW": ("slow", "power_uW", 1),
    "slow_Hz": ("slow", "frequency_Hz", 1),
    "resistor_fast_uW": ("fast", "power_uW", 1),
    "resistor_damped_uW": ("damped", "power_uW", 1),
    "resistor_damped_slow_uW": ("damped_slow", "power_uW", 1),
    "tolerance_units": ("tolerances", "members", 1),
    "tolerance_p5_Hz": ("tolerances", "/stats/sc_frequency_Hz/p5", 1),
    "tolerance_p95_Hz": ("tolerances", "/stats/sc_frequency_Hz/p95", 1),
    "tolerance_in_band": ("tolerances", "/criterion/meeting", 1),
    "fatigue_factor": ("fatigue", "governing_factor", 1),
    "fatigue_required": ("fatigue", "required_factor", 1),
    "store_uW": ("bridge_voltages", "/stats/measures.p_store/max", 1e6),
    "store_slow_uW": ("bridge_slow_voltages", "/stats/measures.p_store/max", 1e6),
    "store_worst_uW": ("bridge_worst_voltages", "/stats/measures.p_store/max", 1e6),
    "mass_g": ("solid", "total_mass_g", 1),
    "drawing_sheets": ("drawing", "n_sheets", 1),
    "drawing_dimensions": ("drawing", "n_dimensions", 1),
}
# What the requirement asks for; it is in the recipe's note and its inputs, not a reading.
REQUIREMENT = {"budget_uW": 30, "vibration_mmps": 2.8, "speed_drift_pct": 1.2}


def main():
    binary = sys.argv[1] if len(sys.argv) > 1 else str(REPO / "target" / "release" / "invntr")
    recipe = json.loads(RECIPE.read_text())
    out_path = SITE / "data" / "case.json"
    old = json.loads(out_path.read_text()) if out_path.exists() else {}

    with tempfile.TemporaryDirectory(prefix="invntr-case-") as tmp:
        env = {**os.environ, "INVNTR_LAB": str(Path(tmp) / "lab"), "INVNTR_INSTRUMENTS": str(REPO / "instruments")}
        t0 = time.time()
        p = subprocess.run([binary, "recipe", "run", str(RECIPE), "--admit"], capture_output=True, text=True, env=env)
        seconds = time.time() - t0
        try:
            run = json.loads(p.stdout)
        except ValueError:
            sys.exit(f"the recipe did not run: {p.stdout[-400:]} {p.stderr[-400:]}")
        # Timed again without the admissions, which a lab does once: the replay itself.
        t0 = time.time()
        again = json.loads(subprocess.run([binary, "recipe", "run", str(RECIPE), "--study=again"], capture_output=True, text=True, env=env).stdout)
        replay_seconds = time.time() - t0

    s = run["summary"]
    if s["differ"] or s["failed"]:
        bad = [x for x in run["steps"] if x["status"] in ("differs", "failed")]
        sys.exit(f"not recorded: {run['verdict']}\n{json.dumps(bad, indent=1)[:2000]}")
    ran = {x["id"]: x for x in run["steps"]}
    by_id = {x["id"]: x for x in recipe["steps"]}

    readings = {}
    for name, (step, key, mult) in CITED.items():
        e = by_id[step]["readings"][key]
        v = e.get("value", e.get("equals"))
        readings[name] = {"value": v * mult if isinstance(v, (int, float)) and not isinstance(v, bool) and mult != 1 else v,
                          "step": step, "reading": key, "ran_here": ran[step]["status"] == "agrees"}
    steps = []
    for st in recipe["steps"]:
        kind = "files" if "import" in st else ("sweep of " + st["sweep"]["instrument"] if "sweep" in st else st["instrument"])
        steps.append({"id": st["id"], "title": st.get("title", ""), "instrument": kind, "status": ran[st["id"]]["status"],
                      "readings": ran[st["id"]].get("readings_checked", 0), "why": ran[st["id"]].get("why")})
    case = {
        "recorded_at": time.strftime("%Y-%m-%d", time.gmtime()),
        "recipe": str(RECIPE.relative_to(REPO)), "name": recipe["name"], "note": recipe["note"], "made": recipe["made"],
        "instruments": recipe["instruments"], "requirement": REQUIREMENT, "steps": steps, "readings": readings,
        "replay": {"platform": f"{platform.system()} {platform.machine()}", "with_admissions_s": round(seconds, 1), "seconds": round(replay_seconds, 1),
                   **{k: s[k] for k in ("steps", "agree", "differ", "failed", "skipped")}, "again_agree": again["summary"]["agree"],
                   "readings_checked": sum(x.get("readings_checked", 0) for x in run["steps"])},
        "elsewhere": old.get("elsewhere", []),
        "history": old.get("history") or history_from(old),
        "pictures": {"hv1": "assets/case/hv1.webp", "hv2": "assets/case/hv2.webp"},
    }
    out_path.write_text(json.dumps(case, indent=1) + "\n")
    print(f"recorded {RECIPE.name}: {s['agree']} of {s['steps']} steps agree, {s['skipped']} did not run here; replay {replay_seconds:.0f} s -> {out_path}")


def history_from(old):
    """The first design, from the data file as it was recorded from the November lab: numbers only, no run ids."""
    if "readings" not in old or "hv1_first_uW" not in old.get("readings", {}):
        return {}
    r, t = old["readings"], old["totals"]
    val = lambda k: r[k]["value"]
    return {
        "source": "the reports of the lab where the project was first done; that lab was not kept",
        "first_date": t["first_date"], "last_date": t["last_date"], "records": t["records"], "runs": t["runs"],
        "run_seconds_summed": t["run_seconds_summed"], "hours_first_to_last": t["hours_first_to_last"], "not_ok": t["not_ok"],
        "instruments_used": len(old["instruments"]),
        "instruments_first_committed_then": sum(1 for i in old["instruments"].values() if t["first_date"] <= (i["first_commit"] or "") <= t["last_date"]),
        "hv1_first_uW": val("hv1_first_uW"), "hv1_first_margin": val("hv1_first_margin"), "hv1_full_uW": val("hv1_full_uW"), "hv1_patch_uW": val("hv1_patch_uW"),
        "strip_peak_uW": val("strip_peak_uW"), "strip_peak_Hz": val("strip_peak_Hz"), "linear_peak_uW": val("linear_peak_uW"),
        "november": {k: val(k) for k in ("hv2_resistor_uW", "hv2_store_uW", "hv2_store_worst_uW", "tolerance_p5_Hz", "tolerance_p95_Hz")},
        "curves": {k: [q for q in old["curves"][k]["points"]] for k in ("strip", "linear")},
    }


if __name__ == "__main__":
    main()
