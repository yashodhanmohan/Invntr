#!/usr/bin/env python3
"""The hooks of interop/SPEC.md for the real Invntr kernel. Standard library only.

    python3 interop/invntr_hooks.py /path/to/invntr reset|admit|revoke|runs|lists
    python3 interop/invntr_hooks.py /path/to/invntr serve [more invntr mcp options]

Everything lives in the folder $INTEROP_STATE: a lab (lab/) and an instruments folder
(instruments/). The kernel needs one thing the mock does not: its instruments must exist and pass
their known answers before they can run. So `reset` writes k01, k02 and k03 and admits them with
`invntr admit --all`, and `admit` writes k04 and admits it with `invntr admit k04`. Each kN is a
two-line Python program, y = N x (k03 takes t), with one known answer.

    reset    a new lab with k01, k02, k03 written and admitted
    admit    write k04 and admit it, from outside the server, as another process would
    revoke   edit k02's program (one comment line), which revokes its admission
    runs     how many objects the lab's store holds: every real run adds one (its program writes
             out/ran.txt holding the time in nanoseconds), a refused call adds none
    lists    how many tools/list requests the server answered (rows in mcp_telemetry.jsonl)
    serve    run `invntr mcp` on this lab
"""
import json
import os
import shutil
import subprocess
import sys

if len(sys.argv) < 3:
    sys.exit(__doc__)
BIN, CMD = os.path.abspath(os.path.expanduser(sys.argv[1])), sys.argv[2]
STATE = os.environ.get("INTEROP_STATE") or sys.exit("set INTEROP_STATE to a folder of your own first")
LAB, INST = os.path.join(STATE, "lab"), os.path.join(STATE, "instruments")
ENV = {**os.environ, "INVNTR_LAB": LAB, "INVNTR_INSTRUMENTS": INST}


def write(name, k, inp="x"):
    d = os.path.join(INST, name)
    os.makedirs(d, exist_ok=True)
    json.dump({"name": name, "version": "1", "summary": f"y = {k} {inp}", "command": ["python3", "{dir}/run.py"],
               "inputs": {"type": "object", "properties": {inp: {"type": "number", "default": 1}}},
               "selftest": [{"name": f"y = {k} * 2", "inputs": {inp: 2}, "expect": {"y": {"value": 2 * k, "rel_tol": 0}}}]},
              open(os.path.join(d, "instrument.json"), "w"))
    open(os.path.join(d, "run.py"), "w").write(
        "import json, time\nr = json.load(open('request.json'))['inputs']\nopen('out/ran.txt', 'w').write(str(time.time_ns()))\n"
        f"json.dump({{'values': {{'y': {k} * r['{inp}']}}}}, open('result.json', 'w'))\n")


def admit(which, want):
    out = subprocess.run([BIN, "admit", which, "--summary"], capture_output=True, text=True, env=ENV)
    got = json.loads(out.stdout)["admitted"] if out.returncode == 0 else -1
    if got != want:
        sys.exit(f"invntr admit {which}: admitted {got}, wanted {want}\n{out.stdout}{out.stderr}")


if CMD == "reset":
    for d in (LAB, INST):  # only the two folders this script makes inside $INTEROP_STATE
        shutil.rmtree(d, ignore_errors=True)
    write("k01", 1)
    write("k02", 2)
    write("k03", 3, inp="t")
    admit("--all", 3)
elif CMD == "admit":
    write("k04", 4)
    admit("k04", 1)
elif CMD == "revoke":
    with open(os.path.join(INST, "k02", "run.py"), "a") as fh:
        fh.write("# edited after the client cached its list\n")
elif CMD == "runs":
    objects = os.path.join(LAB, "objects")
    print(len(os.listdir(objects)) if os.path.isdir(objects) else 0)
elif CMD == "lists":
    tel = os.path.join(LAB, "mcp_telemetry.jsonl")
    rows = [json.loads(l) for l in open(tel)] if os.path.exists(tel) else []
    print(sum(1 for r in rows if r.get("event") == "tools_list"))
elif CMD == "serve":
    os.execve(BIN, [BIN, "mcp"] + sys.argv[3:], ENV)
else:
    sys.exit(f"unknown hook {CMD!r}: use reset, admit, revoke, runs, lists or serve")
