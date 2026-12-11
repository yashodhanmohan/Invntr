"""Expected values for elastica's known answers 4-6 (mpmath). The small-deflection limits come from
../../buckled_beam/check/limits.py; this file scales them and adds the 30-degree energy. Run: python3 -I expected.py"""
from mpmath import mp, mpf, sqrt, degrees, ellipk, ellipe, sin, cos, radians
mp.dps = 25
EI = mpf(210) * 10**9 * mpf("0.025") * mpf("0.00025") ** 3 / 12; L = mpf("0.2"); r = sqrt(mpf("0.000001") / L)
print("4 pp thIn deg", degrees(mpf("2.065056381620049759760076") * r), "thOut deg", degrees(mpf("2.556287762125211934108768") * r), "Min Nmm", mpf("10.27757606908408390337184") * EI / L * r * 1000)
print("5 fp thIn deg", degrees(mpf("1.781776041156712944631712") * r), "Min Nmm", mpf("12.895447276303133192678") * EI / L * r * 1000,
      "Mout Nmm", mpf("15.31353418651195543803623") * EI / L * r * 1000, "Mstable Nmm", mpf("8.986818915818128350615762") * EI / L * r * 1000)
a = radians(30); k2 = sin(a / 2) ** 2; K = ellipk(k2); E = ellipe(k2); dlL = 2 - 2 * E / K; p = (2 * K) ** 2
print("6 dl m", dlL * L, "p", p, "U mJ", EI / L * p * (1 - dlL - cos(a)) * 1000, "P N", p * EI / L**2)
