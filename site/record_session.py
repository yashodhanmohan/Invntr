"""Record the real session the home page prints (site/data/session.json).

    python3 site/record_session.py --bench <bench binary> --instruments <folder holding a built beam/>

It runs the actual kernel in a throwaway lab: a run before admission (refused), the admission
(the known-answer cases), the run, and a replay of it. The site prints these records as they
came back, shortened only by leaving fields out. Nothing on the page is typed by hand.
"""
import argparse
import json
import shutil
import subprocess
import tempfile
from pathlib import Path

SITE = Path(__file__).resolve().parent
RUN = ["support=cantilever", "load=point_end", "P=2000", "length=1.5"]


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--bench", required=True)
    ap.add_argument("--instruments", required=True)
    a = ap.parse_args()
    with tempfile.TemporaryDirectory() as tmp:
        inst = Path(tmp) / "instruments"
        shutil.copytree(Path(a.instruments) / "beam", inst / "beam")
        env = {"INVNTR_LAB": str(Path(tmp) / "lab"), "INVNTR_INSTRUMENTS": str(inst), "PATH": "/usr/bin:/bin"}

        def bench(*args):
            p = subprocess.run([a.bench, *args], capture_output=True, text=True, env=env, cwd=tmp)
            return json.loads(p.stdout[p.stdout.index("{") if args[0] != "admit" else p.stdout.index("["):])

        refused = bench("run", "beam", *RUN)
        admitted = bench("admit", "beam")[0]
        ran = bench("run", "beam", *RUN)
        replay = bench("replay", ran["run"])
        journal = [json.loads(l) for l in (Path(tmp) / "lab" / "journal.jsonl").read_text().splitlines()]
    cases = [r for r in journal if r.get("kind") == "selftest"]
    m = json.loads((Path(a.instruments) / "beam" / "instrument.json").read_text())
    names = [c["name"] for c in m["selftest"]]
    out = {
        "instrument": "beam",
        "command": "invntr run beam " + " ".join(RUN),
        "refused": {"run": refused["run"], "status": refused["status"], "error": refused.get("error"), "hint": refused.get("hint")},
        "admission": {"instrument_hash": admitted.get("instrument_hash"),
                      "cases": [{"run": r["id"], "status": r["status"], "name": names[k] if k < len(names) else "",
                                 "values": r.get("values"), "sandbox": r.get("sandbox")} for k, r in enumerate(cases)]},
        "run": {"run": ran["run"], "status": ran["status"], "duration_s": ran.get("duration_s"), "inputs": ran.get("inputs"), "values": ran.get("values")},
        "replay": {"run": replay.get("replay"), "of": replay.get("original"), "status": replay.get("status"),
                   "identical": replay.get("identical"), "instrument_changed": replay.get("instrument_changed")},
    }
    (SITE / "data").mkdir(exist_ok=True)
    (SITE / "data" / "session.json").write_text(json.dumps(out, indent=1) + "\n")
    print(json.dumps(out, indent=1)[:2500])


if __name__ == "__main__":
    main()
