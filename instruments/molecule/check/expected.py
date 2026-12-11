# Known answers for `molecule` 0.2.0, fixed BEFORE running the instrument. Exact fractions.
# Atomic weights: CIAAW Abridged Standard Atomic Weights 2024, https://www.ciaaw.org/abridged-atomic-weights.htm (read 2026-12-11).
# Isotope masses (individual values): NIST "Atomic Weights and Isotopic Compositions for All Elements" (read 2026-12-11).
# Electron mass 0.000548579909 u (CODATA; recalled). Crippen contributions: crippen.txt rows C1, C3, O2, H1, H2.
# PubChem PUG REST (read 2026-12-11): ethanol CID 702 TPSA 20.2; aspirin CID 2244 TPSA 63.6.
from fractions import Fraction as F
W = dict(H=F("1.0080"), C=F("12.011"), N=F("14.007"), O=F("15.999"), Na=F("22.990"), Cl=F("35.45"))
M = {"1H": F("1.00782503223"), "12C": F("12"), "14N": F("14.00307400443"), "16O": F("15.99491461957"),
     "23Na": F("22.9897692820"), "35Cl": F("34.968852682")}
e = F("0.000548579909")
cases = {
 "3 ethanol CCO": dict(mw=2*W["C"]+6*W["H"]+W["O"], exact=2*M["12C"]+6*M["1H"]+M["16O"],
                       logp=F("0.1441")+F("-0.2035")+F("-0.2893")+5*F("0.123")+F("-0.2677"), tpsa_pubchem=F("20.2"), hbd=1, hba=1),
 "4 C40H82": dict(mw=40*W["C"]+82*W["H"], logp=40*F("0.1441")+82*F("0.123"), violations=2, hbd=0, hba=0),
 "5a ammonium [NH4+]": dict(exact=M["14N"]+4*M["1H"]-e, hbd=4),
 "5b salt [Na+].[Cl-]": dict(mw=W["Na"]+W["Cl"], exact=M["23Na"]+M["35Cl"]),
 "5c water O": dict(mw=2*W["H"]+W["O"], hbd=2, tpsa="null: O with two H and no heavy neighbour is not in the table"),
}
for k, v in cases.items():
    print(k, {a: (float(b) if isinstance(b, F) else b) for a, b in v.items()})
