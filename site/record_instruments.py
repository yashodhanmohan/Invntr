"""Record what the instrument pages animate: every instrument's real admission, and a real run of a few.

    python3 site/record_instruments.py --bench <bench binary> --instruments <folder of built instruments> [--jobs 4]

Writes site/data/admissions.json (per instrument: each known-answer case with its expected values and
the readings the kernel journalled) and site/data/showcase.json (output curves of a few runs). Each
instrument is admitted in a lab of its own, sandboxed as usual. Nothing is typed by hand.
"""
import argparse
import csv
import io
import json
import os
import shutil
import subprocess
import tempfile
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

SITE = Path(__file__).resolve().parent

# The few runs drawn as curves: instrument, inputs (a known-answer case's, or the defaults), file, columns.
SHOWCASE = {
    "beam": {"inputs": {"support": "cantilever", "load": "point_end", "P": 2000, "length": 1.5}, "file": "deflection.csv"},
    "trajectory": {"inputs": {}, "file": "trajectory.csv"},
    "servo_control": {"inputs": {}, "file": "response.csv"},
    "circuit": {"case": 1, "file": "waveforms.csv"},
    "gear_train": {"inputs": {}, "file": "gear_profiles.json"},
}



def dig(values, key):
    """A reading by its path, as the kernel reads it: "nulls_deg.0" is item 0 of nulls_deg."""
    values = values or {}
    if key in values:
        return values[key]
    v = values
    for part in key.split("."):
        if isinstance(v, list) and part.isdigit() and int(part) < len(v):
            v = v[int(part)]
        elif isinstance(v, dict) and part in v:
            v = v[part]
        else:
            return None
    return v

def same_json(a, b):
    """Equal as the kernel compares JSON values (serde_json): 1, 1.0 and true are three different
    things, where Python's == calls them equal."""
    if type(a) is not type(b):
        return False
    if isinstance(a, list):
        return len(a) == len(b) and all(same_json(x, y) for x, y in zip(a, b))
    if isinstance(a, dict):
        return a.keys() == b.keys() and all(same_json(v, b[k]) for k, v in a.items())
    return a == b


def reading_ok(got, e):
    """Whether a reading meets an expectation: the kernel's rule (src/run.rs, check)."""
    e = e or {}
    if "equals" in e:
        return same_json(got, e["equals"])
    if isinstance(got, bool) or not isinstance(got, (int, float)):
        return False
    if isinstance(e.get("value"), (int, float)) and not isinstance(e.get("value"), bool):
        tol = max(e.get("abs_tol") or 0.0, (e.get("rel_tol") or 0.0) * abs(e["value"]))
        return abs(got - e["value"]) <= tol
    return (e.get("min") is None or got >= e["min"]) and (e.get("max") is None or got <= e["max"])


def verdict(case, rec):
    """A known-answer case's verdict from its journalled run, in the words a volunteer's check sends
    (src/registry.rs, case_outcome): "ok" when it gave its known answer, "wrong_answer" when the run
    finished with readings outside the expected ones, "not_refused" when a refusal case was answered,
    otherwise the run's own status. A refusal case passes only when the run failed with the
    instrument's own error (error_source "instrument") containing the text: registry-core's
    cases::grade_refusal. The kernel grades every case itself and admit_one compares the two."""
    status = rec.get("status") or "not run"
    want = case.get("expect_refusal")
    if want is not None:
        if status == "failed" and rec.get("error_source") == "instrument" and want in (rec.get("error") or ""):
            return "ok"
        return "not_refused" if status == "ok" else status
    if status != "ok":
        return status
    return "ok" if all(reading_ok(dig(rec.get("values"), k), e) for k, e in (case.get("expect") or {}).items()) else "wrong_answer"


# The programs an admission may start: the system's, and the folder of `cargo`, which the kernel uses to build an instrument
# that is a Cargo package (instruments/<name>/Cargo.toml). Without it such an instrument is never built, so none of its
# known answers runs and every case would be recorded "not run".
# rustup finds its default toolchain through HOME (or RUSTUP_HOME / CARGO_HOME): without them `cargo` refuses to run.
RUST_ENV = {k: os.environ[k] for k in ("HOME", "RUSTUP_HOME", "CARGO_HOME") if os.environ.get(k)}
RUN_PATH = ":".join(["/usr/bin", "/bin", "/opt/homebrew/bin"] + ([str(Path(shutil.which("cargo")).parent)] if shutil.which("cargo") else []))


def run(bench, env, *args, timeout=900):
    p = subprocess.run([bench, *args], capture_output=True, text=True, env=env, timeout=timeout)
    return p


def admit_one(bench, src, name):
    tmp = Path(tempfile.mkdtemp(prefix=f"bench-site-{name}-"))
    try:
        inst = tmp / "instruments"
        shutil.copytree(src / name, inst / name)
        # Instruments that use a sibling's files (hash_files "{dir}/../other/...") get that sibling too.
        m0 = json.loads((src / name / "instrument.json").read_text())
        for h in (m0.get("hash_files") or []) + (m0.get("command") or []):
            if h.startswith("{dir}/../") and not h.startswith("{dir}/../_lib"):
                sib = h[len("{dir}/../"):].split("/")[0]
                if not (inst / sib).exists():
                    shutil.copytree(src / sib, inst / sib)
        if (src / "_lib").is_dir():
            shutil.copytree(src / "_lib", inst / "_lib")
        env = {"INVNTR_LAB": str(tmp / "lab"), "BENCH_INSTRUMENTS": str(inst), "PATH": RUN_PATH, **RUST_ENV}
        try:
            p = run(bench, env, "admit", name)
        except subprocess.TimeoutExpired:
            return name, {"error": "admission timed out"}, None
        # The kernel's own grade of each case ("pass"), to hold verdict() to it.
        try:
            report = json.loads(p.stdout)[0]
        except (ValueError, IndexError, KeyError, TypeError):
            report = {}
        graded = {c.get("run"): c.get("pass") for c in report.get("cases") or [] if isinstance(c, dict)}
        jp = tmp / "lab" / "journal.jsonl"
        recs = [json.loads(l) for l in jp.read_text().splitlines()] if jp.exists() else []
        m = json.loads((src / name / "instrument.json").read_text())
        cases = []
        sel = [r for r in recs if r.get("kind") == "selftest" and r.get("instrument") == name]
        drift = []
        for k, c in enumerate(m.get("selftest") or []):
            r = sel[k] if k < len(sel) else {}
            # status: the case's verdict (what the site shows); run_status: the run's own status.
            v = verdict(c, r)
            case = {"name": c.get("name"), "expect": c.get("expect"), "status": v, "run_status": r.get("status"), "run": r.get("id"),
                    "values": {kk: dig(r.get("values"), kk) for kk in (c.get("expect") or {})},
                    "sandbox": r.get("sandbox"), "duration_s": r.get("duration_s"), "error": r.get("error")}
            if c.get("expect_refusal") is not None:
                case["expect_refusal"] = c["expect_refusal"]
            if r.get("id") in graded and graded[r.get("id")] is not None and graded[r.get("id")] != (v == "ok"):
                drift.append(f"case {k + 1} ({c.get('name')}): the kernel graded it {'passed' if graded[r.get('id')] else 'failed'}, this recorder {v}")
            cases.append(case)
        adm = {"instrument_hash": sel[0].get("instrument_hash") if sel else None, "version": m.get("version"), "cases": cases}
        if drift:
            # The recorder's rule and the kernel's differ: say so loudly rather than publish either.
            adm["error"] = "grading differs from the kernel's (fix verdict() in site/record_instruments.py): " + "; ".join(drift)
        show = None
        if name in SHOWCASE and cases and all(c["status"] == "ok" for c in cases):
            spec = SHOWCASE[name]
            inputs = spec.get("inputs")
            if "case" in spec:
                inputs = m["selftest"][spec["case"]].get("inputs") or {}
            args = [f"{k}={json.dumps(v)}" for k, v in (inputs or {}).items()]
            p = run(bench, env, "run", name, *args)
            try:
                rec = json.loads(p.stdout[p.stdout.index("{"):])
                out = tmp / "out.dat"
                run(bench, env, "file", rec["run"], spec["file"], str(out))
                raw = out.read_text()
                show = {"inputs": rec.get("inputs"), "values": rec.get("values"), "run": rec.get("run"), "file": spec["file"],
                        "data": shrink(spec["file"], raw)}
            except Exception as e:  # a missing curve is not worth failing the recording
                show = {"error": str(e)}
        return name, adm, show
    finally:
        shutil.rmtree(tmp, ignore_errors=True)


def shrink(fname, raw, keep=400):
    if fname.endswith(".json"):
        return json.loads(raw)
    rows = list(csv.reader(io.StringIO(raw)))
    head, body = rows[0], rows[1:]
    step = max(1, len(body) // keep)
    body = body[::step] + ([body[-1]] if body and (len(body) - 1) % step else [])
    def num(x):
        try:
            return float(x)
        except ValueError:
            return x
    return {"columns": head, "rows": [[num(x) for x in r] for r in body]}


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--bench", required=True)
    ap.add_argument("--instruments", required=True)
    ap.add_argument("--jobs", type=int, default=4)
    ap.add_argument("--only", nargs="*")
    a = ap.parse_args()
    src = Path(a.instruments)
    names = a.only or sorted(p.parent.name for p in src.glob("*/instrument.json"))
    dpath, spath = SITE / "data" / "admissions.json", SITE / "data" / "showcase.json"
    adms = json.loads(dpath.read_text()) if dpath.exists() and a.only else {}
    shows = json.loads(spath.read_text()) if spath.exists() and a.only else {}
    with ThreadPoolExecutor(a.jobs) as ex:
        for name, adm, show in ex.map(lambda n: admit_one(a.bench, src, n), names):
            adms[name] = adm
            if show is not None:
                shows[name] = show
            ok = sum(1 for c in adm.get("cases", []) if c["status"] == "ok")
            print(f"{name:16s} {ok}/{len(adm.get('cases', []))} cases ok {adm.get('error', '')}{'  + curve' if show and 'data' in show else ''}", flush=True)
    drifted = sorted(n for n, adm in adms.items() if (adm.get("error") or "").startswith("grading differs"))
    if drifted:
        raise SystemExit(f"not written: the recorder's grading differs from the kernel's for {', '.join(drifted)} (see above)")
    (SITE / "data").mkdir(exist_ok=True)
    dpath.write_text(json.dumps(dict(sorted(adms.items())), indent=1) + "\n")
    spath.write_text(json.dumps(dict(sorted(shows.items())), indent=1) + "\n")


if __name__ == "__main__":
    main()
