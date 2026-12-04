"""Replay the LifeCraft and PotionCraft round-1 cases through the Bench (journalled runs) and
compare with the apps' own replays and the answer keys.

    python3 tools/replay_cases.py

Needs the instruments admitted (`bench admit --all`). Uses ./lab.
  UC-LIFE-01 jobs 1, 3, 4   the app's batch scripts (runs/UC-LIFE-01/2026-11-15/scratch) through `life`
  UC-POTION-01 jobs 1-2     the six reaction-table scripts through `potion`; tables byte-compared
  UC-POTION-01 job 3        formulas and molar masses through `molecule`
  UC-POTION-03 jobs 1-2     formulas and masses through `molecule`
"""
import json
import os
import subprocess
import sys
from collections import Counter

BENCH = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
SCI = os.path.dirname(BENCH)
B = os.path.join(SCI, "target", "release", "bench")
os.chdir(BENCH)
fails = 0


def bench(*args):
    out = subprocess.run([B, *args], capture_output=True, text=True).stdout
    return json.loads(out)


def check(label, ok, detail=""):
    global fails
    fails += not ok
    print(f"  {'ok ' if ok else 'BAD'} {label} {detail}")


print("UC-LIFE-01")
S = f"{SCI}/use-cases/runs/UC-LIFE-01/2026-11-15/scratch"
imp = bench("import", f"{SCI}/use-cases/cases/UC-LIFE-01/inputs/backbone.fasta", "--note=UC-LIFE-01 input (assumed record)")["run"]
r1 = bench("run", "life", "steps=" + open(f"{S}/j1.json").read().replace("\n", ""), f'files=["@{imp}/backbone.fasta"]')
res = r1["values"]["results"]
sites = Counter(s["enzyme"] for s in res[4])
check("job 1: BamHI 1 site, HindIII 1 site", sites["BamHI"] == 1 and sites["HindIII"] == 1, dict(sites))
check("job 1: fragments 30 and 8928 bp", [f["length"] for f in res[5]["fragments"]] == [30, 8928])
r3 = bench("run", "life", "steps=" + open(f"{S}/j3.json").read().replace("\n", ""), f'files=["@{imp}/backbone.fasta"]')
res = r3["values"]["results"]
info = [x for x in res if isinstance(x, dict) and "length" in x][-1]
check("job 3: one circular construct of 9540 bp", info["length"] == 9540 and info["topology"] == "circular")
c = Counter(s["enzyme"] for s in res[-4])
check("job 4: I-SceI 2, HindIII 2, BamHI 0, PmeI 1", (c["I-SceI"], c["HindIII"], c["BamHI"], c["PmeI"]) == (2, 2, 0, 1), dict(c))
check("job 4: history check passes", all(p["matches"] for p in res[-2]["parents"]))
rp = bench("replay", r3["run"])
check("job 3 replays bit-identical", rp.get("identical") is True)

print("UC-POTION-01")
R = f"{SCI}/use-cases/runs/UC-POTION-01/2026-11-12/out"
for step in "ABCDEF":
    sc = json.load(open(f"{R}/scripts/{step}.json"))
    r = bench("run", "potion", "steps=" + json.dumps(sc["steps"]), "save=" + sc["save"])
    ok = r["status"] == "ok"
    if ok:
        h = r and bench("show", r["run"])["files"][f"{step}_table.csv"]
        ok = open(f"lab/objects/{h}", "rb").read() == open(f"{R}/{step}_table.csv", "rb").read()
    check(f"step {step}: reaction table byte-identical to the app's", ok)
KEY1 = {"3a": ("COc1cccc2cnc(Nc3cccc(Br)c3)nc12", "C15H12BrN3O", 330.19), "4a": ("Oc1cccc2cnc(Nc3cccc(Br)c3)nc12", "C14H10BrN3O", 316.16),
        "5a": ("C#CCOc1cccc2cnc(Nc3cccc(Br)c3)nc12", "C17H12BrN3O", 354.21),
        "7a": ("Cc1ccc(-n2cc(COc3cccc4cnc(Nc5cccc(Br)c5)nc34)nn2)c([N+](=O)[O-])c1", "C24H18BrN7O3", 532.36),
        "9a": ("Cc1ccc(-n2cc(COc3cccc4cnc(Nc5cccc(-c6ccc(C(=O)OC)cc6)c5)nc34)nn2)c([N+](=O)[O-])c1", "C32H25N7O5", 587.60),
        "10a": ("Cc1ccc(-n2cc(COc3cccc4cnc(Nc5cccc(-c6ccc(C(=O)O)cc6)c5)nc34)nn2)c([N+](=O)[O-])c1", "C31H23N7O5", 573.57)}
r = bench("run", "molecule", "smiles=" + "\n".join(f"{s} {n}" for n, (s, _, _) in KEY1.items()))
for m in r["values"]["molecules"]:
    _, f, mw = KEY1[m["name"]]
    check(f"job 3 {m['name']}: {f}, MW {mw} +-0.01", m["formula"] == f and abs(m["mw"] - mw) <= 0.01, f"got {m['formula']} {m['mw']:.3f}")

print("UC-POTION-03")
KEY3 = {"5a": ("c1ccccc1", "C19H17NO4", 322.34), "5b": ("c1cccc2ccccc12", "C23H19NO4", 372.40), "5c": ("c1cccs1", "C17H15NO4S", 328.36),
        "5d": ("c1ccco1", "C17H15NO5", 312.30), "5e": ("c1cc2ccccc2s1", "C21H17NO4S", 378.42)}
r = bench("run", "molecule", "smiles=" + "\n".join(f"CC(=O)c1ccc(cc1)NC(=O)COC(=O)/C=C/{a} {n}" for n, (a, _, _) in KEY3.items()))
for m in r["values"]["molecules"]:
    _, f, mh = KEY3[m["name"]]
    # The key gives [M-H]-; the Bench has no ion command yet (a gap, as in the app), so M - 1.008.
    check(f"jobs 1-2 {m['name']}: {f}, [M-H]- {mh} +-0.01", m["formula"] == f and abs(m["mw"] - 1.008 - mh) <= 0.01, f"got {m['formula']} {m['mw']:.3f}")
print("FAILURES:", fails)
sys.exit(1 if fails else 0)
