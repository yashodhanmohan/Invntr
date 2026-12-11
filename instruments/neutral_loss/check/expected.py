"""Loss masses and expected values for neutral_loss, worked outside the instrument in 40-digit
decimals. Run: python3 -I expected.py

Atom masses: NIST "Atomic Weights and Isotopic Compositions for All Elements",
https://physics.nist.gov/cgi-bin/Compositions/stand_alone.pl?ele=&ascii=ascii2&isotype=all (read 2026-12-11)."""
import decimal, re
D = decimal.Decimal
decimal.getcontext().prec = 40
M = {"H": D("1.00782503223"), "C": D("12"), "N": D("14.00307400443"), "O": D("15.99491461957"),
     "F": D("18.99840316273"), "P": D("30.97376199842"), "S": D("31.9720711744"), "Cl": D("34.968852682")}

def mass(f):
    return sum(M[s] * (int(n) if n else 1) for s, n in re.findall(r"([A-Z][a-z]?)(\d*)", f))

# The 28 losses with the 6-decimal masses 0.1.2 carried, for the table diff.
OLD = [("CH4", 16.031300), ("NH3", 17.026549), ("H2O", 18.010565), ("HF", 20.006228), ("HCN", 27.010899),
       ("CO", 27.994915), ("C2H4", 28.031300), ("CH2O", 30.010565), ("CH3NH2", 31.042199), ("CH3OH", 32.026215),
       ("H2S", 33.987721), ("HCl", 35.976678), ("C2H2O", 42.010565), ("C3H6", 42.046950), ("CHNO", 43.005814),
       ("CO2", 43.989829), ("C2H4O", 44.026215), ("HCOOH", 46.005479), ("C2H5OH", 46.041865),
       ("CH3COOH", 60.021129), ("SO2", 63.961900), ("SO3", 79.956815), ("HPO3", 79.966331),
       ("H3PO4", 97.976895), ("C5H8O4", 132.042259), ("C6H10O4", 146.057909), ("C6H10O5", 162.052823),
       ("C6H8O6", 176.032088)]

if __name__ == "__main__":
    worst = 0
    for f, old in OLD:
        m = mass(f); worst = max(worst, abs(m - D(repr(old))))
        print(f"  {f:8s} {m}  (0.1.2: {old}, diff {float(m - D(repr(old))):+.1e})")
    print("largest difference from the 0.1.2 table:", worst)
    gaps = sorted((abs(mass(a) - mass(b)), a, b) for i, (a, _) in enumerate(OLD) for (b, _) in OLD[i + 1:])
    print("closest pairs:", [(float(g), a, b) for g, a, b in gaps[:3]])
    print("case 2 fragment 300 - H2O:", D(300) - mass("H2O"), " loss", mass("H2O"))
    loss = D(500) - D("420.04")
    print("case 3 loss", loss, "SO3 err mDa", (loss - mass("SO3")) * 1000, "HPO3 err mDa", (loss - mass("HPO3")) * 1000)
    print("case 4 hexose err mDa", (D("343.123") - D("181.0707") - mass("C6H10O5")) * 1000,
          "water err mDa", (D("343.123") - D("325.1124") - mass("H2O")) * 1000)
