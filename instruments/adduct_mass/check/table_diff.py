"""Diffs the program's 14 mass shifts against expected.py (NIST atom masses, CODATA 2022).
It launches nothing: feed it the kernel's output of one run per adduct, for example

  for a in '[M+H]+' '[M+Na]+' '[M+K]+' '[M+NH4]+' '[M+H-H2O]+' '[M+ACN+H]+' '[2M+H]+' '[M+2H]2+' \\
           '[M-H]-' '[M+Cl]-' '[M+FA-H]-' '[M-H2O-H]-' '[2M-H]-' '[M-2H]2-'; do
    invntr run adduct_mass adduct="$a" neutral_mass=100
  done | python3 -I table_diff.py

Result on 0.2.0 (2026-12-11): all 14 within 8.4e-11 Da; the whole difference is the program's
CODATA 2018 proton mass (1.007276466621 u, 4.2e-11 u above CODATA 2022)."""
import json, os, sys
sys.dont_write_bytecode = True
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import expected as E

text, runs, i = sys.stdin.read(), [], 0
dec = json.JSONDecoder()
while i < len(text):
    if text[i].isspace():
        i += 1
        continue
    obj, i = dec.raw_decode(text, i)
    runs.append(obj["values"])
seen, worst = set(), 0.0
for v in runs:
    mult, z, shift = E.TABLE[v["adduct"]]
    assert v["multimer"] == mult and abs(v["charge"]) == z, v["adduct"]
    diff = abs(float(shift) - v["mass_shift_Da"])
    worst = max(worst, diff)
    seen.add(v["adduct"])
    print(f"{v['adduct']:12s} program {v['mass_shift_Da']:.12f}  expected {float(shift):.12f}  diff {diff:.1e}")
missing = set(E.TABLE) - seen
print("largest difference", worst, "| adducts not given:", sorted(missing) if missing else "none")
