"""The pre-registered refusals in refusals.json (next to this script), and a check of what a lab did with them.

The kernel admits an instrument only on known answers that finish, so a refusal cannot be one. Instead:

    python3 check/refusals.py commands > refusals.sh   # the `invntr run` line of every case
    sh refusals.sh                                     # in a lab where the instrument is admitted
    python3 check/refusals.py check lab/journal.jsonl  # each "refused" case must have failed with its
                                                       # "error_contains" text; each "accepted" case must be ok

`check` reads the lab's journal (the latest run of the instrument whose inputs include the case's inputs).
It prints one JSON line per case and a summary, and exits 1 on any miss.
"""
import json
import shlex
import sys
from pathlib import Path

spec = json.loads((Path(__file__).resolve().parent / "refusals.json").read_text())
cases = [(kind, c) for kind in ("refused", "accepted") for c in spec[kind]]

if sys.argv[1:2] == ["commands"]:
    for _, c in cases:
        print(" ".join(["invntr", "run", c["instrument"]] + [shlex.quote(f"{k}={json.dumps(v)}") for k, v in c["inputs"].items()]))
    sys.exit(0)
if sys.argv[1:2] != ["check"] or len(sys.argv) != 3:
    sys.exit(__doc__)

runs = [json.loads(line) for line in Path(sys.argv[2]).read_text().splitlines() if line.strip()]
misses = 0
for kind, c in cases:
    match = [r for r in runs if r.get("instrument") == c["instrument"] and r.get("kind") == "run"
             and all(r.get("inputs", {}).get(k) == v for k, v in c["inputs"].items())]
    r = match[-1] if match else {}
    if kind == "refused":
        ok = bool(r) and r.get("status") != "ok" and c["error_contains"] in (r.get("error") or "")
    else:
        ok = r.get("status") == "ok"
    misses += not ok
    print(json.dumps({"case": c["why"], "expected": kind, "run": r.get("id"), "status": r.get("status"), "pass": ok, "error": (r.get("error") or "")[:300]}))
print(json.dumps({"summary": f"{len(cases) - misses}/{len(cases)} refusal checks pass"}))
sys.exit(1 if misses else 0)
