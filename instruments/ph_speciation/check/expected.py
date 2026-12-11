"""Expected values for ph_speciation's known answers 3-7, worked outside the instrument in exact
fractions and 40-digit decimals. Run: python3 -I expected.py

Model (macroscopic, stepwise): species k has lost k protons; its weight is
10^(k pH - (pKa_1 + ... + pKa_k)) and its fraction the weight over the sum. Charge = max_charge - k.
Buffer capacity per mole of acid = ln(10) Var(k). logD = logP + log10(fraction with charge 0)."""
import decimal
from fractions import Fraction as F
D = decimal.Decimal
decimal.getcontext().prec = 40
LN10 = D(10).ln()

def species(pkas, ph):
    # exact when pH and pKa are integers
    w = [F(1)]
    s = 0
    for k, p in enumerate(pkas, 1):
        s += p
        w.append(F(10) ** (k * ph - s))
    tot = sum(w)
    return [x / tot for x in w]

# case 3: diprotic pKa 4, 6 at pH 5, max_charge 0
f = species([4, 6], 5)
mean = sum(k * x for k, x in enumerate(f)); var = sum(k * k * x for k, x in enumerate(f)) - mean ** 2
print("case 3 fractions", f, "net charge", -mean, "var", var, "beta", LN10 * D(var.numerator) / D(var.denominator))
# case 4: pKa 4, pH 6, logP 2: neutral fraction 1/101
print("case 4 logD", D(2) - D(101).log10())
# case 5: pKa 1, 2, 3 at pH 14, logP 1: neutral fraction 1/(1 + 10^13 + 10^25 + 10^36)
print("case 5 logD", D(1) - (D(1) + D(10) ** 13 + D(10) ** 25 + D(10) ** 36).log10())
# case 6: pKa 9, max_charge 2: species +2 and +1, none neutral -> logD has no value
# case 7: amine pKa 10.6, max_charge 1, pH 7.4: charge = 1/(1 + 10^(7.4-10.6))
print("case 7 net charge", 1 / (1 + D(10) ** D("-3.2")))
