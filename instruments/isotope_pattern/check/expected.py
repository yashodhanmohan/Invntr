"""Expected values for isotope_pattern, worked outside the instrument. Run: python3 -I expected.py

nist_isotopes.json holds, for each supported element, every isotope with a representative
composition on NIST's "Atomic Weights and Isotopic Compositions for All Elements",
https://physics.nist.gov/cgi-bin/Compositions/stand_alone.pl?ele=&ascii=ascii2&isotype=all
(downloaded and transcribed by script 2026-12-11), plus the RDBE valence and the average atomic
weight the instrument uses (0.1.2's values, Se changed to the page's 78.971).

The envelope here is a separate implementation: exact rational arithmetic, every peak's
probability and abundance-weighted mass, offsets counted from the lightest isotopologue."""
import json, os, re
from fractions import Fraction as F
from math import comb

T = json.load(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "nist_isotopes.json")))
ISO = {s: [(a, F(m), F(c)) for a, m, c in v] for s, v in T["isotopes"].items()}

def counts(formula):
    out = {}
    for s, n in re.findall(r"([A-Z][a-z]?)(\d*)", formula):
        out[s] = out.get(s, 0) + (int(n) if n else 1)
    return out

def envelope(formula):
    # dict offset -> (probability, probability * mass), exact
    env = {0: (F(1), F(0))}
    for s, n in counts(formula).items():
        lo = ISO[s][0][0]
        for _ in range(n):
            new = {}
            for k, (p, pm) in env.items():
                for a, m, c in ISO[s]:
                    q, qm = new.get(k + a - lo, (F(0), F(0)))
                    new[k + a - lo] = (q + p * c, qm + pm * c + p * c * m)
            env = new
    return env

def mono(formula):
    return sum(n * max(ISO[s], key=lambda t: t[2])[1] for s, n in counts(formula).items())

def rel(env, k):
    top = max(p for p, _ in env.values())
    return float(env.get(k, (F(0), 0))[0] / top * 100)

def show(formula, ks):
    e = envelope(formula)
    print(f"{formula}: exact mass {float(mono(formula))!r}")
    for k in ks:
        p, pm = e.get(k, (F(0), F(0)))
        print(f"   offset {k}: probability {float(p)!r}  rel% {rel(e, k)!r}  mass {float(pm / p) if p else None!r}")

if __name__ == "__main__":
    show("C9H8O4", [0, 1, 2])     # case 1
    show("C6H5Cl", [0, 2])        # case 2
    show("HCl", [0, 1, 2, 3])     # case 3
    show("Br2", [0, 2, 4])        # case 4
    show("Fe", [0, 2, 3, 4])      # case 5
    print("Se: exact mass", float(mono("Se")), " average 78.971")   # case 6
    c = counts("C2H3NaO2")       # case 7: RDBE = 1 + sum n (v - 2) / 2
    print("C2H3NaO2 rdbe", 1 + sum(F(n * (T["valence"][s] - 2), 2) for s, n in c.items()),
          " nominal", sum(n * max(ISO[s], key=lambda t: t[2])[0] for s, n in c.items()))
    # case 8: C200, binomial in closed form; mode at k = 2
    p, q = F("0.0107"), F("0.9893")
    P = [comb(200, k) * p ** k * q ** (200 - k) for k in range(6)]
    print("C200 P0..P5", [float(x) for x in P], " m0 rel to mode", float(P[0] / max(P) * 100), " m1", float(P[1] / max(P) * 100))

# Target-mass search: every C_c H_h N_n O_o with c >= 1, h, n, o >= 0, integer RDBE >= 0
# (c - h/2 + n/2 + 1), and |mass - target| <= target * tol_ppm * 1e-6. Brute force over all four
# counts with exact decimals (independent of the instrument's loop).
def search(target, tol_ppm):
    from decimal import Decimal as Dd, getcontext
    getcontext().prec = 40
    mc, mh, mn, mo = Dd(12), Dd("1.00782503223"), Dd("14.00307400443"), Dd("15.99491461957")
    T_ = Dd(repr(target)); tol = T_ * Dd(repr(tol_ppm)) * Dd("1e-6")
    hits = []
    for c in range(1, int((T_ + tol) / mc) + 1):
        for o in range(0, int((T_ + tol - c * mc) / mo) + 1):
            for n in range(0, int((T_ + tol - c * mc - o * mo) / mn) + 1):
                rest = T_ - c * mc - o * mo - n * mn
                for h in range(max(0, int((rest - tol) / mh) - 1), int((rest + tol) / mh) + 2):
                    m = c * mc + h * mh + n * mn + o * mo
                    if abs(m - T_) <= tol and (h + n) % 2 == 0 and 2 * c + 2 + n - h >= 0:
                        hits.append((abs(m - T_) / T_ * 10 ** 6, c, h, n, o, m))
    hits.sort()
    return hits

def hill(c, h, n, o):
    s = "C" + (str(c) if c > 1 else "")
    for sym, k in (("H", h), ("N", n), ("O", o)):
        if k:
            s += sym + (str(k) if k > 1 else "")
    return s

if __name__ == "__main__":
    for label, target, tol in (("case 9 C4H3N9", 48 + 3 * 1.00782503223 + 9 * 14.00307400443, 0.5),
                               ("case 10 C44H90", 44 * 12 + 90 * 1.00782503223, 0.2),
                               ("case 11 aspirin at 10 ppm", 180.04225873612, 10.0),
                               ("case 12 400 Da at 20 ppm", 400.0, 20.0)):
        hits = search(target, tol)
        print(label, "target", repr(target), "count", len(hits), "top", [hill(*h[1:5]) for h in hits[:3]], "top ppm", [float(h[0]) for h in hits[:3]])
