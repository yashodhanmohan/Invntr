"""Record the site's real project (the motor vibration harvester) from the lab it was done in.

    python3 site/record_case.py --bench <bench> --view <bench-view> --lab <the lab> --instruments <its instruments>

Writes site/data/case.json and two pictures under site/assets/case/. It only reads the lab: the
journal, the list of studies, two stored scenes, and `invntr stale` for the runs it cites.

What it copies out is deliberately narrow: for each cited run, the one reading named below, its run
id, instrument, time and duration. Inputs are not copied (some runs carry a supplier's datasheet
figures), except the numbers of the requirement itself and the assumed damping. Nothing is typed by hand.
"""
import argparse
import json
import re
import subprocess
import tempfile
import time
from pathlib import Path

SITE = Path(__file__).resolve().parent
REPO = SITE.parent

# The studies of this project, in the order they were done (names as in the lab).
STUDIES = [
    "Patent claim test",  # in the lab it carries the application number; it is never published
    "HV-1 motor vibration harvester",
    "HV-1-repairs-materials",
    "HV-1-repairs-tolerance",
    "HV-1-repairs-dynamics",
    "HV-1-redesign-R0",
    "HV-1 drawings from the solid model",
    "HV-2 motor vibration harvester",
]

# key: (run, where in the record, multiply by): the readings the pages show.
CITED = {
    "budget_uW": ("r0551", "inputs.power_budget_uW", 1),
    "motor_Hz": ("r0551", "inputs.natural_frequency_Hz", 1),
    "vibration_mmps": ("r0551", "inputs.velocity_rms_mmps", 1),
    "speed_drift_pct": ("r0551", "inputs.detune_pct", 1),
    "damping_assumed": ("r0551", "inputs.zeta_mech", 1),
    "hv1_first_uW": ("r0551", "values.power_uW", 1),
    "hv1_first_margin": ("r0551", "values.margin", 1),
    "hv1_full_uW": ("r0857", "values.power_uW", 1),
    "hv1_patch_uW": ("r0859", "values.power_load_uW", 1),
    "linear_peak_uW": ("r0994", "values.peak_power_uW", 1),
    "strip_peak_uW": ("r0997", "values.peak_power_uW", 1),
    "strip_peak_Hz": ("r0997", "values.peak_power_frequency_Hz", 1),
    "hv2_resistor_uW": ("r1078", "values.power_load_uW", 1),
    "hv2_resistor_slow_uW": ("r1079", "values.power_load_uW", 1),
    "hv2_resistor_fast_uW": ("r1080", "values.power_load_uW", 1),
    "hv2_resistor_double_damping_slow_uW": ("r1084", "values.power_load_uW", 1),
    "hv2_store_uW": ("r1688", "values.measures.p_store", 1e6),
    "hv2_store_slow_uW": ("r1704", "values.measures.p_store", 1e6),
    "hv2_store_worst_uW": ("r1711", "values.measures.p_store", 1e6),
    "tolerance_units": ("r1097", "values.members", 1),
    "tolerance_p5_Hz": ("r1097", "values.stats.sc_frequency_Hz.p5", 1),
    "tolerance_p95_Hz": ("r1097", "values.stats.sc_frequency_Hz.p95", 1),
    "drawing_sheets": ("r1430", "values.n_sheets", 1),
    "drawing_dimensions": ("r1430", "values.n_dimensions", 1),
}
CURVES = {"linear": "r0994", "strip": "r0997"}   # power against the motor's frequency, swept up and down
SCENES = {"hv1": "r0569", "hv2": "r1429"}        # the two designs as 3D models (solid)


def dig(d, path):
    for part in path.split("."):
        d = d.get(part) if isinstance(d, dict) else None
    return d


def sh(*a, env=None, timeout=600):
    return subprocess.run(list(a), capture_output=True, text=True, env=env, timeout=timeout)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--bench", required=True)
    ap.add_argument("--view", required=True)
    ap.add_argument("--lab", required=True)
    ap.add_argument("--instruments", required=True)
    a = ap.parse_args()
    lab = Path(a.lab)
    recs = {}
    for line in (lab / "journal.jsonl").read_text().splitlines():
        if line.strip():
            r = json.loads(line)
            recs[r["id"]] = r
    studies = {s["name"]: s for s in json.loads((lab / "studies.json").read_text())["studies"]}
    # The patent study's lab name carries the application number, which is never published.
    for k in list(studies):
        if k.startswith("Patent ") and k.endswith(" claim test"):
            studies["Patent claim test"] = studies.pop(k)

    out_studies, seen, used = [], {}, {}
    for name in STUDIES:
        s = studies[name]
        rs = [recs[i] for i in s["runs"] if i in recs]
        runs = [r for r in rs if r.get("kind") == "run"]
        for r in rs:
            seen[r["id"]] = r
        counts = {}
        for r in runs:
            counts[r["instrument"]] = counts.get(r["instrument"], 0) + 1
            used[r["instrument"]] = used.get(r["instrument"], 0) + 1
        ts = sorted(float(r["time"]) for r in rs)
        out_studies.append({
            "name": name, "note": re.sub(r"\bWO\s?\d{10}\w*", "the patent application", s.get("note") or ""), "records": len(rs), "runs": len(runs),
            "sweeps": sum(1 for r in rs if r.get("kind") == "sweep"), "instruments": dict(sorted(counts.items())),
            # Summed over runs; a sweep runs its members side by side, so this can exceed the time on the clock.
            "run_seconds_summed": round(sum(float(r.get("duration_s") or 0) for r in runs), 1),
            "first": ts[0], "last": ts[-1],
        })
    all_runs = [r for r in seen.values() if r.get("kind") == "run"]
    ts = sorted(float(r["time"]) for r in seen.values())
    totals = {
        "records": len(seen), "runs": len(all_runs), "sweeps": sum(1 for r in seen.values() if r.get("kind") == "sweep"),
        "run_seconds_summed": round(sum(float(r.get("duration_s") or 0) for r in all_runs), 1),
        "first": ts[0], "last": ts[-1], "hours_first_to_last": round((ts[-1] - ts[0]) / 3600, 1),
        # Calendar days in this machine's time zone, the one git's commit dates below are written in.
        "first_date": time.strftime("%Y-%m-%d", time.localtime(ts[0])), "last_date": time.strftime("%Y-%m-%d", time.localtime(ts[-1])),
        "not_ok": sum(1 for r in all_runs if r.get("status") != "ok"),
    }

    readings = {}
    for key, (rid, path, mul) in CITED.items():
        r = recs[rid]
        v = dig(r, path)
        if v is None:
            raise SystemExit(f"{key}: {rid} has no {path}")
        readings[key] = {"value": v * mul if isinstance(v, (int, float)) and mul != 1 else v, "run": rid, "instrument": r["instrument"],
                         "reading": path, "status": r.get("status"), "duration_s": r.get("duration_s"), "time": r.get("time")}

    curves = {}
    for key, rid in CURVES.items():
        sw = recs[rid]["values"]["sweep"]
        curves[key] = {"run": rid, "points": [[sw[k]["direction"], round(sw[k]["frequency_Hz"], 3), round(sw[k]["power_uW"], 2)] for k in sorted(sw)]}

    # When each instrument the project used first entered the repository (git, the author's date).
    instruments = {}
    for name in sorted(used):
        p = sh("git", "-C", str(REPO), "log", "--diff-filter=A", "--format=%ad", "--date=short", "--", f"instruments/{name}/instrument.json")
        dates = p.stdout.split()
        instruments[name] = {"runs": used[name], "first_commit": dates[-1] if dates else None}

    # Are the cited runs still current? (The kernel marks a run stale when its instrument has changed since.)
    cited_runs = sorted({v[0] for v in CITED.values()} | set(CURVES.values()) | set(SCENES.values()))
    env = {"INVNTR_LAB": str(lab), "BENCH_INSTRUMENTS": a.instruments, "PATH": "/usr/bin:/bin:/opt/homebrew/bin"}
    p = sh(a.bench, "stale", *cited_runs, env=env)
    rep = json.loads(p.stdout[p.stdout.index("{"):])
    stale = {"checked": rep.get("checked"), "current": rep.get("current")}

    # The two designs, drawn from the scenes their runs stored.
    out = SITE / "assets" / "case"
    out.mkdir(parents=True, exist_ok=True)
    pictures = {}
    with tempfile.TemporaryDirectory(prefix="bench-case-") as tmp:
        for key, rid in SCENES.items():
            glb, png = Path(tmp) / f"{key}.glb", Path(tmp) / f"{key}.png"
            sh(a.bench, "file", rid, "scene.glb", str(glb), env=env)
            r = sh(a.view, "render", str(glb), str(png), "--size", "1200x800", "--style", "gate", "--no-grain",
                   "--caption", f"{key.upper().replace('HV', 'HV-')}  {rid}", "--label-scale", "1.2")
            if not png.exists():
                raise SystemExit(f"{key}: no picture: {(r.stderr or r.stdout)[-200:]}")
            sh("cwebp", "-quiet", "-q", "82", "-m", "6", str(png), "-o", str(out / f"{key}.webp"))
            pictures[key] = {"run": rid, "image": f"assets/case/{key}.webp"}

    data = {"recorded_at": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()), "studies": out_studies, "totals": totals,
            "readings": readings, "curves": curves, "instruments": instruments, "stale": stale, "pictures": pictures}
    (SITE / "data" / "case.json").write_text(json.dumps(data, indent=1) + "\n")
    print(f"{totals['records']} records in {len(out_studies)} studies, {totals['runs']} runs, {totals['run_seconds_summed']} s summed, "
          f"{totals['hours_first_to_last']} h first to last; cited runs current: {stale['current']}/{stale['checked']}")


if __name__ == "__main__":
    main()
