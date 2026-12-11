"""Checks the program's isotope table against nist_isotopes.json, that each element's abundances
sum to 1, and that each average mass lies inside the NIST standard atomic weight (interval or
value with uncertainty) as printed on the page.
Run: python3 -I table_check.py ../../../packs/science/src/bin/bench-isotope-pattern.rs"""
import json, os, re, sys
from fractions import Fraction as F
here = os.path.dirname(os.path.abspath(__file__))
T = json.load(open(os.path.join(here, "nist_isotopes.json")))
src = open(sys.argv[1]).read()
rows = re.findall(r'\("(\w+)", &\[(.*?)\], (\d), ([\d.]+)\)', src)
assert len(rows) == 19, len(rows)
# NIST standard atomic weights as printed on the page (read 2026-12-11)
SAW = {"H": "[1.00784,1.00811]", "B": "[10.806,10.821]", "C": "[12.0096,12.0116]", "N": "[14.00643,14.00728]",
       "O": "[15.99903,15.99977]", "F": "18.998403163(6)", "Na": "22.98976928(2)", "Mg": "[24.304,24.307]",
       "Si": "[28.084,28.086]", "P": "30.973761998(5)", "S": "[32.059,32.076]", "Cl": "[35.446,35.457]",
       "K": "39.0983(1)", "Ca": "40.078(4)", "Fe": "55.845(2)", "Zn": "65.38(2)", "Se": "78.971(8)",
       "Br": "[79.901,79.907]", "I": "126.90447(3)"}
for sym, iso, val, avg in rows:
    prog = [(int(a), F(m), F(c)) for a, m, c in re.findall(r"\((\d+), ([\d.]+), ([\d.]+)\)", iso)]
    nist = [(a, F(m), F(c)) for a, m, c in T["isotopes"][sym]]
    assert prog == nist, sym
    assert sum(c for _, _, c in prog) == 1, (sym, sum(c for _, _, c in prog))
    assert int(val) == T["valence"][sym], sym
    s = SAW[sym]
    if s.startswith("["):
        lo, hi = map(F, s[1:-1].split(","))
    else:
        v, u = re.match(r"([\d.]+)\((\d+)\)", s).groups()
        dec = len(v.split(".")[1]); lo, hi = F(v) - F(int(u), 10 ** dec), F(v) + F(int(u), 10 ** dec)
    inside = lo <= F(avg) <= hi
    print(f"{sym:2s} isotopes {len(prog)} equal, sum 1; average {avg} {'inside' if inside else 'OUTSIDE'} NIST {s}")
