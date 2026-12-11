"""Expected values for resonator's known answers 4-7 (mpmath, 30 digits), from P = c_e w^2 |Z|^2 / 2,
|Z| = m A / sqrt((k - m w^2)^2 + (2 zeta m w_n w)^2). Run: python3 -I expected.py"""
from mpmath import mp, mpf, pi, sqrt
mp.dps = 30
def P(m, fn, zm, ze, A, f):
    wn = 2 * pi * fn; k = m * wn**2; zt = zm + ze; w = 2 * pi * f
    Z = m * A / sqrt((k - m * w**2) ** 2 + (2 * zt * m * wn * w) ** 2)
    return 0.5 * 2 * ze * m * wn * w**2 * Z**2, Z
A = sqrt(2) * mpf("0.5")
print("4 peak power uW (zeta 0.15+0.15)", mpf("0.15") * mpf("0.01") * A**2 / (4 * mpf("0.3") ** 2 * 2 * pi * 25) * 10**6, "bandwidth", 2 * mpf("0.3") * 25)
print("5 unmatched uW", P(mpf("0.01"), 25, mpf("0.01"), mpf("0.03"), A, 25)[0] * 10**6)
Av = sqrt(2) * mpf("0.010") * 2 * pi * 25
p0 = P(mpf("0.01"), 25, mpf("0.01"), mpf("0.01"), Av, 25); pd = P(mpf("0.01"), 25, mpf("0.01"), mpf("0.01"), Av, 25 * mpf("1.02"))
print("6 A", Av, "power uW", p0[0] * 10**6, "swing mm", p0[1] * 1000, "detuned uW", pd[0] * 10**6)
p30 = P(mpf("0.01"), 25, mpf("0.01"), mpf("0.01"), A, 30); print("7 power uW", p30[0] * 10**6, "swing mm", p30[1] * 1000)
