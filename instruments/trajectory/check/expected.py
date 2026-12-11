"""Expected values for trajectory's known answers 3-8 (mpmath, 30 digits). Run: python3 -I expected.py"""
from mpmath import mp, mpf, sqrt, acosh, exp, log, asin, atan, pi, degrees, sin, radians
mp.dps = 30
g = mpf("9.80665"); m = mpf("0.01"); A = mpf("1e-4"); cd = mpf("0.47"); rho = mpf("1.225")
vt = sqrt(2 * m * g / (rho * cd * A)); h = 100
print("3 vt", vt, "fall time", vt / g * acosh(exp(g * h / vt**2)), "impact speed", vt * sqrt(1 - exp(-2 * g * h / vt**2)))
print("4 apex", vt**2 / (2 * g) * log(1 + 20**2 / vt**2))
print("5 low arc deg", degrees(asin(g * 10 / 400)) / 2)
x, y, v = 10, 3, 20; disc = sqrt(v**4 - g * (g * x**2 + 2 * y * v**2)); print("6 high arc deg", degrees(atan((v**2 + disc) / (g * x))))
R = 2 * m / (rho * A * 1); print("7 Magnus radius", R, "time", pi * R / (2 * 20))
print("8 height at 1 s", 20 * sin(radians(80)) - g / 2)
