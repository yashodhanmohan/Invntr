"""Expected values for fatigue's known answers 6 and 7, outside the instrument (fractions, 40-digit decimals). Run: python3 -I expected.py"""
from fractions import Fraction as F
import decimal
D = decimal.Decimal; decimal.getcontext().prec = 40
sa, sm, se, su, sy = F(200), F(200), F(600), F(1000), F(500)
print("case 6 goodman", float(1 / (sa / se + sm / su)), "soderberg", float(1 / (sa / se + sm / sy)), "yield", float(sy / (sa + sm)))
a = (sm / su) ** 2; b = sa / se
aa = D(a.numerator) / D(a.denominator); bb = D(b.numerator) / D(b.denominator)
print("case 6 gerber 2/(b+sqrt(b^2+4a))", 2 / (bb + (bb * bb + 4 * aa).sqrt()))
aa = (D("1e-6") / D(1000)) ** 2; bb = D(100) / D(400)
print("case 7 gerber at s_m = 1e-6", 2 / (bb + (bb * bb + 4 * aa).sqrt()))
