"""Exact R_a, R_q of the defined patterns on the sampled grid (finite sums), for known answers 3-6. Run: python3 -I expected.py"""
from mpmath import mp, mpf, sin, pi, cot, sqrt, fabs
from fractions import Fraction as F
mp.dps = 30
N = 10; d = mpf("0.1"); vals = [sin(pi * k / N) for k in range(N)]; mu = sum(vals) / N
print("3 fdm mean", mu, "= cot(pi/2N)/N", cot(pi / (2 * N)) / N, "Rq um", d * sqrt(mpf(1) / 2 - mu**2) * 1000, "Ra um", d * sum(fabs(v - mu) for v in vals) / N * 1000)
hs = []
for x in range(100):
    for y in range(100):
        u = F((x + y) % 10, 10); v = F((x - y) % 10, 10)
        hs.append(min(1 - abs(2 * u - 1), 1 - abs(2 * v - 1)))
n = len(hs); mean = sum(hs) / n; ra = sum(abs(h - mean) for h in hs) / n; rq2 = sum((h - mean) ** 2 for h in hs) / n
print("4 knurl mean/d", mean, "Ra um", float(ra * F(3, 10) * 1000), "Rq um", sqrt(mpf(rq2.numerator) / rq2.denominator) * mpf("0.3") * 1000)
print("6 anodized Ra um", 0.05 / 4 * 1000, "Rq um", 0.05 / 12**0.5 * 1000)
