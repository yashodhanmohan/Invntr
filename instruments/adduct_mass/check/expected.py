"""Expected values for adduct_mass, worked outside the instrument in 40-digit decimals.
Run: python3 -I expected.py

Atom masses: NIST "Atomic Weights and Isotopic Compositions for All Elements",
https://physics.nist.gov/cgi-bin/Compositions/stand_alone.pl?ele=&ascii=ascii2&isotype=all (read 2026-12-11).
Proton and electron mass in u: NIST CODATA 2022, https://physics.nist.gov/cgi-bin/cuu/Value?mpu and ?meu
(read 2026-12-11). The program uses the CODATA 2018 proton mass 1.007276466621, which is 4.2e-11 u
above the 2022 value; every tolerance below is 1e-9 Da or wider, so either value passes.
"""
import decimal
D = decimal.Decimal
decimal.getcontext().prec = 40

H, C, N, O = D("1.00782503223"), D("12"), D("14.00307400443"), D("15.99491461957")
NA, K, CL = D("22.9897692820"), D("38.9637064864"), D("34.968852682")
P = D("1.0072764665789")         # proton, CODATA 2022
E = D("0.0005485799090441")      # electron, CODATA 2022

H2O = 2 * H + O
FA = C + 2 * H + 2 * O           # formic acid CH2O2
ACN = 2 * C + 3 * H + N          # acetonitrile C2H3N
NH4 = N + 4 * H

# name: (multimer, |z|, shift) for m/z = (multimer * M + shift) / |z|
TABLE = {
    "[M+H]+": (1, 1, P),
    "[M+Na]+": (1, 1, NA - E),
    "[M+K]+": (1, 1, K - E),
    "[M+NH4]+": (1, 1, NH4 - E),
    "[M+H-H2O]+": (1, 1, P - H2O),
    "[M+ACN+H]+": (1, 1, ACN + P),
    "[2M+H]+": (2, 1, P),
    "[M+2H]2+": (1, 2, 2 * P),
    "[M-H]-": (1, 1, -P),
    "[M+Cl]-": (1, 1, CL + E),
    "[M+FA-H]-": (1, 1, FA - P),
    "[M-H2O-H]-": (1, 1, -H2O - P),
    "[2M-H]-": (2, 1, -P),
    "[M-2H]2-": (1, 2, -2 * P),
}

def mz(name, M):
    m, z, s = TABLE[name]
    return (m * M + s) / z

def neutral(name, x):
    m, z, s = TABLE[name]
    return (x * z - s) / m

if __name__ == "__main__":
    print("mass shifts (Da), for the table diff:")
    for k, (m, z, s) in TABLE.items():
        print(f"  {k:12s} {s}")
    print("case 4  [M+2H]2+ of M = 1000:", mz("[M+2H]2+", D(1000)))
    print("case 5  [M+Cl]- of caffeine 194.080376:", mz("[M+Cl]-", D("194.080376")))
    n6 = neutral("[2M+H]+", D("389.168028"))
    print("case 6  [2M+H]+ m/z 389.168028 -> M:", n6, " ppm vs 194.080376:", (n6 - D("194.080376")) / D("194.080376") * 10**6)
    print("case 7  [M+FA-H]- of aspirin 180.042259:", mz("[M+FA-H]-", D("180.042259")))
    print("case 8  [M-2H]2- m/z 400 -> M:", neutral("[M-2H]2-", D(400)))
