"""Diffs the program's 28 loss masses against expected.py (NIST atom masses). It launches nothing:

  invntr run neutral_loss precursor_mz=500 tol_da=0.000001 peaks="$(python3 -I table_diff.py --peaks)" \
    | python3 -I table_diff.py

(--peaks prints one fragment at 500 - mass for each loss). Result on 0.2.0 (2026-12-11): 28 of 28
matched, each exact_loss_Da within 3e-14 Da of the 40-digit value."""
import json, os, sys
sys.dont_write_bytecode = True
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import expected as E

if "--peaks" in sys.argv:
    print(json.dumps([[float(500 - E.mass(f)), 1.0] for f, _ in E.OLD]))
    sys.exit()
text = sys.stdin.read()
v = json.JSONDecoder().raw_decode(text, text.index("{"))[0]["values"]
got = {m["formula"]: m["exact_loss_Da"] for m in v["matches"]}
worst = 0.0
for f, _ in E.OLD:
    d = abs(got[f] - float(E.mass(f)))
    worst = max(worst, d)
    print(f"{f:8s} program {got[f]!r:20s} expected {E.mass(f)}  diff {d:.1e}")
print(f"{len(got)} of {len(E.OLD)} matched; {v['match_count']} matches in all; largest difference {worst:.1e} Da")
