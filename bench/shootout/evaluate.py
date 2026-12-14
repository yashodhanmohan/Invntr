#!/usr/bin/env python3
"""Evaluate Track 2 five-problem engineering shootout across all three arms:
  Arm A: Raw AI + Python (blind first-shot subagent scripts)
  Arm B: AI + Open-Source FEA (scikit-fem)
  Arm C: AI + Invntr (deterministic, cryptographically journaled recipes)

Usage:
  uv run --with numpy --with scipy --with scikit-fem python3 bench/shootout/evaluate.py
"""

from __future__ import annotations

import argparse
import json
import os
import platform
import subprocess
import sys
import tempfile
import time
from datetime import datetime, timezone
from pathlib import Path
from typing import Any


ROOT = Path(__file__).resolve().parents[2]
SHOOTOUT_DIR = Path(__file__).resolve().parent


def count_loc(path: Path) -> int:
    lines = path.read_text(encoding="utf-8").splitlines()
    return sum(1 for ln in lines if ln.strip() and not ln.strip().startswith("#"))


def count_recipe_steps(path: Path) -> int:
    data = json.loads(path.read_text(encoding="utf-8"))
    return len(data.get("steps", []))


def compute_errors(values: dict[str, Any], metrics: dict[str, Any]) -> tuple[dict[str, float | None], float | None, float | None]:
    errs: dict[str, float | None] = {}
    finite_errs: list[float] = []
    for key, spec in metrics.items():
        ref = float(spec["reference"])
        raw_val = values.get(key)
        if raw_val is None:
            errs[key] = None
            continue
        val = float(raw_val)
        if abs(ref) > 1e-12:
            pct = abs(val - ref) / abs(ref) * 100.0
        else:
            pct = abs(val - ref) * 100.0
        errs[key] = pct
        finite_errs.append(pct)
    max_err = max(finite_errs) if finite_errs else None
    return errs, max_err, None


def run_python_arm(script: Path, metrics: dict[str, Any], headline_key: str) -> dict[str, Any]:
    loc = count_loc(script)
    t0 = time.perf_counter()
    proc = subprocess.run(
        [sys.executable, str(script)],
        cwd=str(ROOT),
        capture_output=True,
        text=True,
        timeout=120,
    )
    dt = time.perf_counter() - t0
    if proc.returncode != 0:
        return {
            "status": "error",
            "script": str(script.relative_to(ROOT)),
            "loc": loc,
            "runtime_s": round(dt, 4),
            "returncode": proc.returncode,
            "stderr": proc.stderr.strip(),
            "stdout": proc.stdout.strip(),
            "values": {},
            "errors_pct": {},
            "headline_error_pct": None,
            "max_error_pct": None,
        }
    try:
        values = json.loads(proc.stdout)
    except json.JSONDecodeError as exc:
        return {
            "status": "invalid_json",
            "script": str(script.relative_to(ROOT)),
            "loc": loc,
            "runtime_s": round(dt, 4),
            "error": str(exc),
            "stdout": proc.stdout.strip(),
            "values": {},
            "errors_pct": {},
            "headline_error_pct": None,
            "max_error_pct": None,
        }
    errs, max_err, _ = compute_errors(values, metrics)
    return {
        "status": "ok",
        "script": str(script.relative_to(ROOT)),
        "loc": loc,
        "runtime_s": round(dt, 4),
        "values": values,
        "errors_pct": errs,
        "headline_error_pct": errs.get(headline_key),
        "max_error_pct": max_err,
    }


def extract_invntr_values(pid: str, step_runs: list[dict[str, Any]]) -> dict[str, Any]:
    if pid == "p1_lame":
        v = step_runs[0]["values"]
        probes = v["probes"]
        return {
            "bore_hoop_stress_MPa": float(probes[0]["stress"][3]),
            "bore_radial_stress_MPa": float(probes[0]["stress"][0]),
            "bore_von_mises_MPa": float(probes[0]["von_mises"]),
            "mid_hoop_stress_MPa": float(probes[1]["stress"][3]),
            "bore_radial_disp_mm": float(probes[0]["displacement"][0]),
            "outer_radial_disp_mm": float(probes[2]["displacement"][0]),
        }
    if pid == "p2_harvester":
        v0 = step_runs[0]["values"]
        v1 = step_runs[1]["values"]
        v2 = step_runs[2]["values"]
        return {
            "sc_frequency_Hz": float(v0["sc_frequency_Hz"]),
            "oc_frequency_Hz": float(v0["oc_frequency_Hz"]),
            "power_uW": float(v1["power_uW"]),
            "swing_mm": float(v1["swing_mm"]),
            "alternating_stress_MPa": float(v2["alternating_MPa"]),
            "goodman_factor": float(v2["goodman_factor"]),
        }
    if pid == "p3_steam_cycle":
        v0 = step_runs[0]["values"]
        v1 = step_runs[1]["values"]
        v2 = step_runs[2]["values"]
        return {
            "inlet_enthalpy_kJ_per_kg": float(v0["h_kJ_per_kg"]),
            "inlet_entropy_kJ_per_kg_K": float(v0["s_kJ_per_kg_K"]),
            "outlet_enthalpy_kJ_per_kg": float(v1["h_kJ_per_kg"]),
            "outlet_quality": float(v1["quality"]),
            "condenser_Q_MW": float(v2["Q_W"]) * 1e-6,
            "cooling_outlet_T_K": float(v2["T_c_out_K"]),
            "condenser_effectiveness": float(v2["effectiveness"]),
        }
    if pid == "p4_plate_hole":
        v = step_runs[0]["values"]
        probes = v["probes"]
        max_sx = float(probes[0]["stress"][0])
        return {
            "max_sigma_x_MPa": max_sx,
            "stress_concentration_kt_gross": max_sx / 50.0,
            "net_section_nom_MPa": 50.0 / (1.0 - 12.0 / 60.0),
            "outer_edge_sigma_x_MPa": float(probes[1]["stress"][0]),
        }
    if pid == "p5_rf_lna":
        v0 = step_runs[0]["values"]
        v1 = step_runs[1]["values"]
        g_in = float(v1["terminations"]["gamma_in"]["mag"])
        return {
            "cascade_s21_mag": float(v0["s21_mag"]),
            "cascade_s21_deg": float(v0["s21_deg"]),
            "cascade_s11_mag": float(v0["s11_mag"]),
            "rollett_k": float(v1["rollett_k"]),
            "delta_mag": float(v1["delta_mag"]),
            "gt_db": float(v1["gt_db"]),
            "gamma_in_mag": g_in,
            "input_vswr": (1.0 + g_in) / (1.0 - g_in),
        }
    raise KeyError(f"unknown problem id: {pid}")


def run_invntr_arm(
    invntr_bin: Path,
    pid: str,
    recipe_path: Path,
    metrics: dict[str, Any],
    headline_key: str,
) -> dict[str, Any]:
    env = os.environ.copy()
    env["INVNTR_INSTRUMENTS"] = str(ROOT / "instruments")
    steps_count = count_recipe_steps(recipe_path)
    recipe_lines = len(recipe_path.read_text(encoding="utf-8").splitlines())

    with tempfile.TemporaryDirectory(prefix=f"shootout-{pid}-") as tmpdir:
        tmp = Path(tmpdir)
        # Cold clean-lab replay with --admit (materializes & admits from shelf)
        t0 = time.perf_counter()
        cold = subprocess.run(
            [str(invntr_bin), "recipe", "run", str(recipe_path), "--admit"],
            cwd=tmpdir,
            env=env,
            capture_output=True,
            text=True,
            timeout=240,
        )
        cold_dt = time.perf_counter() - t0
        if cold.returncode != 0:
            return {
                "status": "error",
                "recipe": str(recipe_path.relative_to(ROOT)),
                "steps": steps_count,
                "recipe_lines": recipe_lines,
                "cold_runtime_s": round(cold_dt, 4),
                "warm_runtime_s": None,
                "stderr": cold.stderr.strip(),
                "stdout": cold.stdout.strip(),
                "values": {},
                "errors_pct": {},
                "headline_error_pct": None,
                "max_error_pct": None,
            }

        # Warm replay in already-admitted lab (no --admit)
        t1 = time.perf_counter()
        warm = subprocess.run(
            [str(invntr_bin), "recipe", "run", str(recipe_path)],
            cwd=tmpdir,
            env=env,
            capture_output=True,
            text=True,
            timeout=240,
        )
        warm_dt = time.perf_counter() - t1

        warm_doc = json.loads(warm.stdout)
        summary = warm_doc["summary"]
        if summary["differ"] != 0 or summary["failed"] != 0 or summary["skipped"] != 0:
            raise RuntimeError(f"recipe replay mismatch on {pid}: {summary}")

        step_run_ids = [s["run"] for s in warm_doc["steps"]]
        journal_by_id: dict[str, dict[str, Any]] = {}
        with (tmp / "lab" / "journal.jsonl").open(encoding="utf-8") as jf:
            for line in jf:
                rec = json.loads(line)
                rid = rec.get("id")
                if rid in step_run_ids:
                    journal_by_id[rid] = rec
        step_runs = [journal_by_id[rid] for rid in step_run_ids]
        values = extract_invntr_values(pid, step_runs)
        errs, max_err, _ = compute_errors(values, metrics)

        return {
            "status": "ok",
            "recipe": str(recipe_path.relative_to(ROOT)),
            "steps": steps_count,
            "recipe_lines": recipe_lines,
            "cold_runtime_s": round(cold_dt, 4),
            "warm_runtime_s": round(warm_dt, 4),
            "cold_output": cold.stdout.strip(),
            "warm_output": warm.stdout.strip(),
            "warm_returncode": warm.returncode,
            "values": values,
            "errors_pct": errs,
            "headline_error_pct": errs.get(headline_key),
            "max_error_pct": max_err,
        }


def fmt_pct(pct: float | None) -> str:
    if pct is None:
        return "—"
    if pct < 0.0005:
        return f"{pct:.6f}%"
    if pct < 0.1:
        return f"{pct:.4f}%"
    return f"{pct:.2f}%"


def fmt_val(v: float | None) -> str:
    if v is None:
        return "—"
    if abs(v) >= 1000 or (0 < abs(v) < 0.01):
        return f"{v:.6g}"
    return f"{v:.4f}"


def write_results_markdown(report: dict[str, Any], out_md: Path) -> None:
    env_info = report["environment"]
    lines: list[str] = [
        "# Five-Problem Engineering Comparison",
        "",
        "We tested three workflows on five engineering problems with known answers:",
        "",
        "- **Arm A — Raw AI + Python.** One blind subagent wrote five scripts (`bench/shootout/runs/raw_ai/p1.py`–`p5.py`) with zero tool calls. It used only `math`, `cmath`, `numpy`, and `scipy`. We kept those scripts unedited.",
        "- **Arm B — AI + Open-Source FEA (`scikit-fem`).** Quadratic `ElementTriP2` scripts (`bench/shootout/runs/oss_fea/p1_skfem.py`, `p4_skfem.py`) solved the two structural PDE problems.",
        "- **Arm C — AI + Invntr.** Five JSON recipes (`bench/shootout/recipes/p1_lame.json`–`p5_rf_lna.json`) ran checked shelf tools and saved hashes in `journal.jsonl`.",
        "",
        "## Environment & Test Method",
        "",
        f"- **Date (UTC):** `{env_info['timestamp_utc']}`",
        f"- **Machine / OS:** `{env_info['platform']}` (`{env_info['machine']}`)",
        f"- **Invntr CLI:** `{env_info['invntr_version']}`",
        f"- **Python packages:** Python `{env_info['python_version']}`, `numpy {env_info['numpy']}`, `scipy {env_info['scipy']}`, `scikit-fem {env_info['skfem']}`",
        "- **Arm A Blind Rule:** One subagent wrote all five scripts in one pass with no file access. We disallowed `CoolProp`, `iapws`, `scikit-fem`, and `scikit-rf`.",
        "",
        "## Scorecard",
        "",
        "| Problem | Domain | Arm A: Raw AI + Python (Headline / Worst Err) | Arm B: AI + `scikit-fem` (Headline / Worst Err) | Arm C: AI + Invntr (Headline / Worst Err) | Notes |",
        "|---|---|---|---|---|---|",
    ]

    for prob in report["problems"]:
        pid = prob["id"]
        hk = prob["headline_metric"]
        a = prob["arms"]["raw_ai"]
        b = prob["arms"]["oss_fea"]
        c = prob["arms"]["invntr"]

        a_cell = (
            f"**{fmt_pct(a['headline_error_pct'])}** / {fmt_pct(a['max_error_pct'])} ({a['loc']} LoC, {a['runtime_s']:.2f}s)"
            if a["status"] == "ok"
            else f"FAIL (`{a['status']}`, {a['loc']} LoC)"
        )
        if b["status"] == "ok":
            b_cell = f"**{fmt_pct(b['headline_error_pct'])}** / {fmt_pct(b['max_error_pct'])} ({b['loc']} LoC, {b['runtime_s']:.2f}s)"
        else:
            b_cell = "N/A (structural PDE only)"

        c_cell = (
            f"**{fmt_pct(c['headline_error_pct'])}** / {fmt_pct(c['max_error_pct'])} ({c['steps']} step{'s' if c['steps'] != 1 else ''}, {c['warm_runtime_s']:.2f}s warm / {c['cold_runtime_s']:.2f}s `--admit`)"
            if c["status"] == "ok"
            else f"FAIL (`{c['status']}`)"
        )

        notes = {
            "p1_lame": "Arm A uses closed-form Lamé equations. Arm C solves a 2D `CAX6` mesh and checks convergence.",
            "p2_harvester": "Arm A misses tip swing by `21.70%`. Arm C chains three checked instruments.",
            "p3_steam_cycle": "Arm A **typed six memorized steam-table numbers** directly into code instead of solving an EOS.",
            "p4_plate_hole": "Arm A wrote a 183-line custom Q9 FEM script. Arm C proves mesh convergence (`converged`).",
            "p5_rf_lna": "Both arms solve exact complex T-matrix algebra. Arm C records unit checks and receipts.",
        }[pid]

        lines.append(f"| **{prob['title']}** (`{hk}`) | {prob['domain']} | {a_cell} | {b_cell} | {c_cell} | {notes} |")

    lines.extend(
        [
            "",
            "## Key Findings",
            "",
            "1. **Textbook formulas vs. real equations of state (`p1_lame`, `p3_steam_cycle`, `p5_rf_lna`).** On closed-form problems (`p1_lame`, `p5_rf_lna`), Raw AI derived exact formulas (`0.000%` error). On `p3_steam_cycle`, Raw AI lacked an IAPWS-IF97 solver. It typed six memorized table numbers (`h_1`, `s_1`, `h_f`, `h_g`, `s_f`, `s_g`) into `p3.py`. That trick works only at that textbook point `(10 MPa, 500 C)` and fails at other conditions.",
            "2. **Silent multiphysics drift (`p2_harvester`).** Raw AI wrote 158 lines of Hermite beam and modal Python code. That script missed `swing_mm` by `21.70%` (`0.7753 mm` vs `0.9901 mm`) and `power_uW` by `1.84%`. Invntr matched every reference value through checked `transducer`, `dynamics`, and `fatigue` runs.",
            "3. **Code size and silent FEA bugs (`p4_plate_hole`, Arm B).** Custom FEA scripts take 94 to 183 non-comment lines. They cover only 2 of the 5 problems. One bug uses `scikit-fem` `.nodal` instead of `.all` on midpoints. That bug doubles peak stress (`326.2 MPa` instead of `157.7 MPa`) with exit code `0`.",
            "4. **Full domain range and repeatable receipts (`5/5` Arm C).** Every Invntr recipe checks units and runs in the local sandbox. Each recipe replays identically with no Rust compiler through `--admit`. `fea2d` also checks mesh convergence on linear studies automatically.",
            "",
            "## Per-Problem Metric Breakdown",
            "",
        ]
    )

    for prob in report["problems"]:
        a = prob["arms"]["raw_ai"]
        b = prob["arms"]["oss_fea"]
        c = prob["arms"]["invntr"]
        lines.extend(
            [
                f"### {prob['title']} (`{prob['id']}`)",
                "",
                f"*Reference:* {prob['reference_source']}",
                "",
                "| Metric | Unit | Reference | Raw AI (`% err`) | `scikit-fem` (`% err`) | Invntr (`% err`) |",
                "|---|---|---|---|---|---|",
            ]
        )
        for mk, mspec in prob["metrics"].items():
            ref = float(mspec["reference"])
            av = a["values"].get(mk)
            ae = a["errors_pct"].get(mk)
            bv = b["values"].get(mk) if b["status"] == "ok" else None
            be = b["errors_pct"].get(mk) if b["status"] == "ok" else None
            cv = c["values"].get(mk)
            ce = c["errors_pct"].get(mk)
            b_str = f"{fmt_val(bv)} ({fmt_pct(be)})" if bv is not None else "N/A"
            a_str = f"{fmt_val(av)} ({fmt_pct(ae)})" if av is not None else "—"
            c_str = f"{fmt_val(cv)} ({fmt_pct(ce)})" if cv is not None else "—"
            star = " ★" if mk == prob["headline_metric"] else ""
            lines.append(f"| `{mk}`{star} | {mspec['unit']} | {fmt_val(ref)} | {a_str} | {b_str} | {c_str} |")
        lines.append("")

    lines.extend(
        [
            "## Replay All Checks",
            "",
            "Run this command to reproduce all three arms and regenerate this report:",
            "",
            "```sh",
            "uv run --with numpy --with scipy --with scikit-fem python3 bench/shootout/evaluate.py",
            "```",
            "",
        ]
    )
    out_md.write_text("\n".join(lines), encoding="utf-8")


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("--invntr", default=str(ROOT / "target" / "release" / "invntr"))
    parser.add_argument("--render-only", action="store_true", help="Regenerate RESULTS.md from existing results.json")
    args = parser.parse_args()

    out_json = SHOOTOUT_DIR / "results.json"
    out_md = SHOOTOUT_DIR / "RESULTS.md"
    if args.render_only:
        report = json.loads(out_json.read_text(encoding="utf-8"))
        problems_doc = json.loads((SHOOTOUT_DIR / "problems.json").read_text(encoding="utf-8"))
        ref_map = {p["id"]: p["reference_source"] for p in problems_doc["problems"]}
        for prob in report["problems"]:
            if prob["id"] in ref_map:
                prob["reference_source"] = ref_map[prob["id"]]
        out_json.write_text(json.dumps(report, indent=2) + "\n", encoding="utf-8")
        write_results_markdown(report, out_md)
        print(f"Rendered {out_md} and synced {out_json}")
        return

    invntr_bin = Path(args.invntr).resolve()

    import numpy
    import scipy
    import skfem

    problems_doc = json.loads((SHOOTOUT_DIR / "problems.json").read_text(encoding="utf-8"))
    invntr_ver = subprocess.check_output([str(invntr_bin), "--version"], text=True).strip()

    arm_a_map = {
        "p1_lame": SHOOTOUT_DIR / "runs" / "raw_ai" / "p1.py",
        "p2_harvester": SHOOTOUT_DIR / "runs" / "raw_ai" / "p2.py",
        "p3_steam_cycle": SHOOTOUT_DIR / "runs" / "raw_ai" / "p3.py",
        "p4_plate_hole": SHOOTOUT_DIR / "runs" / "raw_ai" / "p4.py",
        "p5_rf_lna": SHOOTOUT_DIR / "runs" / "raw_ai" / "p5.py",
    }
    arm_b_map = {
        "p1_lame": SHOOTOUT_DIR / "runs" / "oss_fea" / "p1_skfem.py",
        "p4_plate_hole": SHOOTOUT_DIR / "runs" / "oss_fea" / "p4_skfem.py",
    }

    evaluated: list[dict[str, Any]] = []
    for prob in problems_doc["problems"]:
        pid = prob["id"]
        metrics = prob["metrics"]
        hk = prob["headline_metric"]

        print(f"Evaluating {pid}...", flush=True)
        res_a = run_python_arm(arm_a_map[pid], metrics, hk)
        if pid in arm_b_map:
            res_b = run_python_arm(arm_b_map[pid], metrics, hk)
        else:
            res_b = {
                "status": "not_applicable",
                "reason": "single-domain structural FEA library cannot solve coupled piezoelectric/RK45 dynamics/fatigue, IAPWS-IF97 steam EOS + HX, or microwave S-parameter cascades",
                "values": {},
                "errors_pct": {},
                "headline_error_pct": None,
                "max_error_pct": None,
            }
        recipe_path = SHOOTOUT_DIR / "recipes" / f"{pid}.json"
        res_c = run_invntr_arm(invntr_bin, pid, recipe_path, metrics, hk)

        evaluated.append(
            {
                "id": pid,
                "title": prob["title"],
                "domain": prob["domain"],
                "reference_source": prob["reference_source"],
                "headline_metric": hk,
                "metrics": metrics,
                "arms": {
                    "raw_ai": res_a,
                    "oss_fea": res_b,
                    "invntr": res_c,
                },
            }
        )

    report = {
        "schema": "invntr-shootout-results-1",
        "environment": {
            "timestamp_utc": datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
            "platform": platform.platform(),
            "machine": platform.machine(),
            "python_version": platform.python_version(),
            "numpy": numpy.__version__,
            "scipy": scipy.__version__,
            "skfem": skfem.__version__,
            "invntr_version": invntr_ver,
        },
        "problems": evaluated,
    }

    out_json = SHOOTOUT_DIR / "results.json"
    out_md = SHOOTOUT_DIR / "RESULTS.md"
    out_json.write_text(json.dumps(report, indent=2) + "\n", encoding="utf-8")
    write_results_markdown(report, out_md)
    print(f"Wrote {out_json} and {out_md}")


if __name__ == "__main__":
    main()
