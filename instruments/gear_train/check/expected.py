"""Expected values for gear_train's known answers (mpmath, 30 digits). Hertz from two cylinders
(Shigley Eq. 14-10, F = W_t/cos(phi), d -> d sin(phi)), not from the AGMA I factor. Run: python3 -I expected.py"""
from mpmath import mp, mpf, sin, cos, sqrt, pi, radians
mp.dps = 30
def cr(m, z1, z2, a):
    a = radians(a); r1 = m * z1 / 2; r2 = m * z2 / 2; rb1 = r1 * cos(a); rb2 = r2 * cos(a); C = r1 + r2
    return (sqrt((r1 + m) ** 2 - rb1**2) + sqrt((r2 + m) ** 2 - rb2**2) - C * sin(a)) / (pi * m * cos(a))
def hertz(m, z1, z2, a, T, b, E, nu):
    a = radians(a); d1 = m * z1; d2 = m * z2; Wt = mpf(T) * 1000 / (mpf(d1) / 2); F = Wt / cos(a)
    return sqrt((2 * F / (pi * b)) * (1 / (d1 * sin(a)) + 1 / (d2 * sin(a))) / (2 * (1 - nu**2) / E))
print("1 contact ratio", cr(2, 20, 40, 20)); print("6 contact ratio 25 deg", cr(1, 12, 30, 25))
print("3 Lewis (Table 14-2: Y20 0.322, Y50 0.409)", 50 / (10 * 2 * mpf("0.322")), 50 / (20 * mpf("0.409")))
print("4 Hertz", hertz(2, 20, 40, 20, 1, 10, 200000, mpf("0.3")), "radial", 50 * sin(radians(20)) / cos(radians(20)))
print("6 Hertz", hertz(1, 12, 30, 25, 1, 10, 200000, mpf("0.3")))
print("5 z_min 20 deg", 2 / sin(radians(20)) ** 2, "25 deg", 2 / sin(radians(25)) ** 2)
r1, r2 = 6, 100; C = r1 + r2; a = radians(20)
print("7 tip reach along line of action", sqrt((r2 + 2) ** 2 - (r2 * cos(a)) ** 2), "vs", C * sin(a))
