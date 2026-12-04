#!/usr/bin/env python3
"""Check science2 instruments from source, without trusting anything an agent built or said.

    python3 packs/science2/check.py [--bench PATH] [--json OUT] [name ...]

For each instrument (default: every src/bin/bench-*.rs): build its binary from source in a target
folder of this script's own, copy the manifest and that binary into a scratch instruments folder,
admit it there in a fresh lab, and check the manifest (names its binary in hash_files, at least
3 known-answer cases with numbers to grade, a present block, nothing else in the folder).
The instrument folders themselves are not touched. Prints one line per instrument; exit 1 if any fails.
"""
import argparse
import json
import os
import shutil
import subprocess
import sys
import tempfile
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

PACK = Path(__file__).resolve().parent
ROOT = PACK.parent.parent
DEFAULT_BENCH = ROOT.parent / "target" / "release" / "bench"


def sh(*a, env=None, cwd=None, timeout=1800):
    return subprocess.run([str(x) for x in a], capture_output=True, text=True, env=env, cwd=cwd, timeout=timeout)


def manifest_problems(name, binname, m, folder):
    p = []
    if m.get("name") != name:
        p.append(f"name is {m.get('name')!r}")
    want = "{dir}/bin/" + binname
    if m.get("command") != [want]:
        p.append("command is not its binary")
    if want not in (m.get("hash_files") or []):
        p.append("hash_files misses its binary")
    cases = m.get("selftest") or []
    graded = 0
    for c in cases:
        ex = c.get("expect") or {}
        if any(isinstance(v, dict) and any(k in v for k in ("value", "min", "max", "equals")) for v in ex.values()):
            graded += 1
    if graded < 3:
        p.append(f"only {graded} graded cases")
    if not m.get("present"):
        p.append("no present block")
    if not (m.get("summary") or "").strip():
        p.append("no summary")
    extra = sorted(x.name for x in folder.iterdir() if x.name not in ("instrument.json", "bin"))
    if extra:
        p.append("extra files: " + ", ".join(extra))
    return p, len(cases)


def check(name, bench, target, scratch):
    binname = "bench-" + name.replace("_", "-")
    row = {"name": name, "built": False, "admitted": False, "cases_ok": 0, "cases": 0, "problems": []}
    src = PACK / "src" / "bin" / f"{binname}.rs"
    folder = ROOT / "instruments" / name
    if not src.exists():
        row["problems"].append("no source")
        return row
    if not (folder / "instrument.json").exists():
        row["problems"].append("no manifest")
        return row
    try:
        m = json.loads((folder / "instrument.json").read_text())
    except ValueError as e:
        row["problems"].append(f"manifest is not JSON: {e}")
        return row
    row["field_title"] = (m.get("present") or {}).get("title")
    probs, n = manifest_problems(name, binname, m, folder)
    row["problems"] += probs
    row["cases"] = n
    env = dict(os.environ, CARGO_TARGET_DIR=str(target))
    b = sh("cargo", "build", "--release", "--locked", "--manifest-path", PACK / "Cargo.toml", "--bin", binname, env=env)
    built = target / "release" / binname
    if b.returncode != 0 or not built.exists():
        row["problems"].append("does not build: " + (b.stderr.strip().splitlines() or ["?"])[-1][:160])
        return row
    row["built"] = True
    row["warnings"] = b.stderr.count("warning:")
    inst = scratch / name / "i"
    (inst / name / "bin").mkdir(parents=True)
    shutil.copy(folder / "instrument.json", inst / name / "instrument.json")
    shutil.copy(built, inst / name / "bin" / binname)
    if (ROOT / "instruments" / "_lib").is_dir():
        shutil.copytree(ROOT / "instruments" / "_lib", inst / "_lib")
    lab = scratch / name / "lab"
    env = {"BENCH_LAB": str(lab), "BENCH_INSTRUMENTS": str(inst), "PATH": "/usr/bin:/bin:/opt/homebrew/bin", "HOME": os.environ.get("HOME", "")}
    try:
        a = sh(bench, "admit", name, env=env, timeout=600)
    except subprocess.TimeoutExpired:
        row["problems"].append("admission timed out")
        return row
    jp = lab / "journal.jsonl"
    recs = [json.loads(l) for l in jp.read_text().splitlines()] if jp.exists() else []
    sel = [r for r in recs if r.get("kind") == "selftest" and r.get("instrument") == name]
    row["cases_ok"] = sum(1 for r in sel if r.get("status") == "ok")
    row["sandbox"] = sorted({r.get("sandbox") for r in sel if r.get("sandbox")})
    adm = lab / "admissions.json"
    admitted = False
    if adm.exists():
        try:
            admitted = name in json.dumps(json.loads(adm.read_text()))
        except ValueError:
            pass
    row["admitted"] = bool(admitted and n > 0 and row["cases_ok"] == n)
    u = sh(bench, "units", "check", name, env=env, timeout=120)
    try:
        uprobs = [p for r in json.loads(u.stdout) for p in r.get("problems", [])]
    except ValueError:
        uprobs = ["units check gave no JSON"]
    if uprobs:
        row["problems"].append(f"{len(uprobs)} unit problems: " + str(uprobs[0])[:120])
    if not row["admitted"]:
        bad = [r for r in sel if r.get("status") != "ok"]
        why = (bad[0].get("error") if bad else None) or (a.stderr or a.stdout).strip().splitlines()[-1:] or "not admitted"
        row["problems"].append("not admitted: " + str(why)[:200])
    return row


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--bench", default=str(DEFAULT_BENCH))
    ap.add_argument("--json")
    ap.add_argument("--jobs", type=int, default=4)
    ap.add_argument("names", nargs="*")
    a = ap.parse_args()
    names = a.names or sorted(p.stem[len("bench-"):].replace("-", "_") for p in (PACK / "src" / "bin").glob("bench-*.rs"))
    target = PACK / "target"
    scratch = Path(tempfile.mkdtemp(prefix="bench-science2-check-"))
    rows = []
    try:
        # One cargo at a time holds the target folder; the admissions run side by side.
        def one(n):
            return check(n, a.bench, target, scratch)
        with ThreadPoolExecutor(a.jobs) as ex:
            for row in ex.map(one, names):
                rows.append(row)
                mark = "ok  " if row["admitted"] and not row["problems"] else ("warn" if row["admitted"] else "FAIL")
                print(f"{mark} {row['name']:22s} {row['cases_ok']}/{row['cases']} cases  {'; '.join(row['problems'])}", flush=True)
    finally:
        shutil.rmtree(scratch, ignore_errors=True)
    good = [r["name"] for r in rows if r["admitted"]]
    print(f"\n{len(good)} of {len(rows)} admitted from source in a clean lab")
    if a.json:
        Path(a.json).write_text(json.dumps(rows, indent=1) + "\n")
    sys.exit(0 if len(good) == len(rows) else 1)


if __name__ == "__main__":
    main()
