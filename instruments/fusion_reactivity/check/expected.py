"""Closed-form expected values for the fusion_reactivity selftest, evaluated OUTSIDE the instrument.

Written independently of the Rust program, in 50-digit arithmetic (mpmath), straight from the
published formula. Run:  python3 -I expected.py  > expected.json

Formula: Bosch & Hale, Nucl. Fusion 32 (1992) 611, as printed in arXiv:2506.06672, Appendix E,
Eqs. (E1)-(E3):
    theta = T / (1 - T(C2 + T(C4 + T C6)) / (1 + T(C3 + T(C5 + T C7))))
    xi    = (BG^2 / (4 theta))^(1/3)
    <sv>  = C1 theta sqrt(xi / (mrc2 T^3)) exp(-3 xi)          [cm^3/s, T in keV]
Coefficients: TRITA-ALF-2003-02 (KTH), Appendix A, p. 44 (all four reactions, read from the page
image); D-T also from arXiv:2506.06672 Appendix E (identical digits).

Q-values: AME2020 atomic mass excesses (mass_1.mas20, Huang et al. / Wang et al., Chin. Phys. C 45
(2021) 030002/030003). Product kinetic energies: exact relativistic two-body kinematics at zero
relative energy of the reactants, with nuclear masses A*u + ME - Z*m_e.
"""
import json
import mpmath as mp

mp.mp.dps = 50
D = mp.mpf

COEF = {
    "DT": dict(BG="34.3827", mrc2="1124656", C1="1.17302e-9", C2="1.51361e-2", C3="7.51886e-2",
               C4="4.60643e-3", C5="1.35000e-2", C6="-1.06750e-4", C7="1.36600e-5"),
    "DD_nHe3": dict(BG="31.3970", mrc2="937814", C1="5.43360e-12", C2="5.85778e-3", C3="7.68222e-3",
                    C4="0", C5="-2.96400e-6", C6="0", C7="0"),
    "DD_pT": dict(BG="31.3970", mrc2="937814", C1="5.65718e-12", C2="3.41267e-3", C3="1.99167e-3",
                  C4="0", C5="1.05060e-5", C6="0", C7="0"),
    "DHe3": dict(BG="68.7508", mrc2="1124572", C1="5.51036e-10", C2="6.41918e-3", C3="-2.02896e-3",
                 C4="-1.91080e-5", C5="1.35776e-4", C6="0", C7="0"),
}


def sv_cm3(r, T):
    c = {k: D(v) for k, v in COEF[r].items()}
    T = D(T)
    num = T * (c["C2"] + T * (c["C4"] + T * c["C6"]))
    den = 1 + T * (c["C3"] + T * (c["C5"] + T * c["C7"]))
    theta = T / (1 - num / den)
    xi = mp.cbrt(c["BG"] ** 2 / (4 * theta))
    return c["C1"] * theta * mp.sqrt(xi / (c["mrc2"] * T ** 3)) * mp.exp(-3 * xi)


def slope(r, T):
    """d ln<sv> / d ln T, by 50-digit numerical differentiation."""
    return mp.diff(lambda lt: mp.log(sv_cm3(r, mp.exp(lt))), mp.log(D(T)))


# AME2020 mass excesses, keV (mass_1.mas20 rows n, 1H, 2H, 3H, 3He, 4He)
ME = {"n": D("8071.31806"), "p": D("7288.971064"), "d": D("13135.722895"), "t": D("14949.81090"),
      "h": D("14931.21888"), "a": D("2424.91587")}
AZ = {"n": (1, 0), "p": (1, 1), "d": (2, 1), "t": (3, 1), "h": (3, 2), "a": (4, 2)}
U = D("931494.10242")    # keV, CODATA 2018 atomic mass constant
ME_E = D("510.99895000")  # keV, CODATA 2018 electron mass


def mnuc(x):
    A, Z = AZ[x]
    return A * U + ME[x] - Z * ME_E


REACT = {"DT": (("d", "t"), ("a", "n")), "DD_nHe3": (("d", "d"), ("h", "n")),
         "DD_pT": (("d", "d"), ("t", "p")), "DHe3": (("d", "h"), ("a", "p"))}


def energetics(r):
    (i1, i2), (f1, f2) = REACT[r]
    Q = ME[i1] + ME[i2] - ME[f1] - ME[f2]          # keV (electron count conserved)
    m1, m2 = mnuc(f1), mnuc(f2)
    M = m1 + m2 + Q
    # two-body decay of a system at rest with invariant mass M: E_i = (M^2 + m_i^2 - m_j^2) / 2M
    E1 = (M ** 2 + m1 ** 2 - m2 ** 2) / (2 * M)
    E2 = (M ** 2 + m2 ** 2 - m1 ** 2) / (2 * M)
    return {"Q_MeV": Q / 1000, f"T_{f1}_MeV": (E1 - m1) / 1000, f"T_{f2}_MeV": (E2 - m2) / 1000}


out = {"reactivity_cm3_s": {}, "slope": {}, "energetics": {}}
for T in ["0.9", "15", "150"]:
    for r in COEF:
        out["reactivity_cm3_s"][f"{r}@{T}"] = mp.nstr(sv_cm3(r, T), 17)
for r in COEF:
    out["slope"][f"{r}@15"] = mp.nstr(slope(r, "15"), 17)
    out["energetics"][r] = {k: mp.nstr(v, 17) for k, v in energetics(r).items()}
print(json.dumps(out, indent=1))
