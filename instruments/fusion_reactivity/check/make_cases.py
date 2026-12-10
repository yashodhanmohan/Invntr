"""Builds the pre-registered selftest list (selftest.json) from cited tables and expected.json.
Every number typed here is copied from an opened document; the page/table is named in each case."""
import json
E = json.load(open("expected.json"))
NA = 6.02214076e23                      # SI 2019, exact
KT9 = 1e9 * 1.380649e-23 / 1.602176634e-19 / 1e3   # keV per T9 (k, e exact in SI 2019)
R = ["DT", "DD_nHe3", "DD_pT", "DHe3"]
TEX = {"DT": r"$\mathrm{D{+}T}$", "DD_nHe3": r"$\mathrm{D(d,n)^3He}$", "DD_pT": r"$\mathrm{D(d,p)T}$", "DHe3": r"$\mathrm{D{+}^3He}$"}
cases = []
def case(name, inputs, expect): cases.append({"name": name, "inputs": inputs, "expect": expect})

# A. The published formula evaluated outside this program (check/expected.py, 50 digits)
for T in ["0.9", "15"]:
    exp = {f"sigmav_cm3_s_{r}": {"value": float(E["reactivity_cm3_s"][f"{r}@{T}"]), "rel_tol": 1e-11} for r in R}
    if T == "15":
        exp.update({f"dln_sigmav_dln_T_{r}": {"value": float(E["slope"][f"{r}@15"]), "rel_tol": 1e-9} for r in R})
    case(f"Bosch-Hale formula (arXiv:2506.06672 Eqs. E1-E3) with the transcribed coefficients, evaluated in 50-digit arithmetic outside this program, all four reactions at $T_i = {T}\\,\\mathrm{{keV}}$" + (" (with the log-slope $\\mathrm{d}\\ln\\langle\\sigma v\\rangle/\\mathrm{d}\\ln T$)" if T == "15" else ""),
         {"reaction": "all", "ion_temperature_keV": float(T)}, exp)
case(r"Bosch-Hale formula evaluated outside this program for $\mathrm{D{+}^3He}$ at $T_i = 150\,\mathrm{keV}$, inside its own range ($0.5$ to $190\,\mathrm{keV}$) and above the D-T and D-D ranges",
     {"reaction": "DHe3", "ion_temperature_keV": 150.0},
     {"sigmav_cm3_s_DHe3": {"value": float(E["reactivity_cm3_s"]["DHe3@150"]), "rel_tol": 1e-11}})

# B. UWFDM-1268 (Heltemes, Moses, Santarius, Univ. Wisconsin, April 2005), Table 6: a third-party
#    evaluation of the Bosch-Hale formulas, printed to 3 significant figures. 1 % covers the
#    print rounding (<= 0.5 %) and the report not saying whether it used rounded coefficients.
UW = {1.0: [6.86e-21, 9.93e-23, 1.02e-22, 3.05e-26], 10.0: [1.14e-16, 6.02e-19, 5.78e-19, 2.12e-19],
      100.0: [8.45e-16, 2.68e-17, 2.24e-17, 1.72e-16]}
for T, vals in UW.items():
    case(f"Third-party evaluation of the Bosch-Hale formulas, UWFDM-1268 (Univ. Wisconsin, 2005) Table 6, 3 significant figures, at $T_i = {T:g}\\,\\mathrm{{keV}}$; $1\\,\\%$ tolerance",
         {"reaction": "all", "ion_temperature_keV": T},
         {f"sigmav_cm3_s_{r}": {"value": v, "rel_tol": 0.01} for r, v in zip(R, vals)})

# C. de Souza, Boston, Coc, Iliadis, Phys. Rev. C 99, 014619 (2019) [arXiv:1901.04857], Table IV:
#    independent Bayesian R-matrix D-T reactivities. They state Bosch-Hale Table VIII is higher at
#    all kT by at most 2.9 % (at 4 keV); Bosch-Hale's fit deviates <= 0.25 % from its table. 3.5 %.
DS = {0.2: 1.241e-26, 1.0: 6.772e-21, 4.0: 5.803e-18, 20.0: 4.284e-16, 50.0: 8.444e-16}
for T, v in DS.items():
    case(f"Independent D-T reactivity, de Souza et al., Phys. Rev. C 99, 014619 (2019), Table IV (Bayesian R-matrix, not this fit): ${v:.3e}".replace("e-", r"\times 10^{-") + r"}\,\mathrm{cm^3/s}$" + f" at $T_i = {T:g}\\,\\mathrm{{keV}}$; $3.5\\,\\%$ tolerance (their stated maximum difference from Bosch-Hale, $2.9\\,\\%$, plus the fit's $0.25\\,\\%$)",
         {"reaction": "DT", "ion_temperature_keV": T},
         {"sigmav_cm3_s_DT": {"value": v, "rel_tol": 0.035}})

# D. NACRE II, Xu et al., Nucl. Phys. A 918 (2013) 61 [arXiv:1310.7099], Tables 7, 4, 5, 9:
#    N_A<sigma v> in cm^3/(mol s), adopted (low, high). Bosch-Hale must lie in [low, high] / N_A,
#    widened by the fit's own 0.25 %. Order of rows: DT (Tab. 7), DDn (Tab. 4), DDp (Tab. 5), DHe3 (Tab. 9).
NACRE = {0.012: [(4.44e3, 5.31e3), (6.49e1, 7.99e1), (6.76e1, 7.96e1), (2.40e-2, 2.89e-2)],
         0.2:   [(1.91e8, 2.21e8), (1.06e6, 1.24e6), (1.10e6, 1.23e6), (1.11e6, 1.33e6)],
         1.0:   [(4.74e8, 5.34e8), (1.30e7, 1.45e7), (1.17e7, 1.25e7), (7.39e7, 9.43e7)]}
for T9, bands in NACRE.items():
    T = T9 * KT9
    case(f"Independent rates, NACRE II (Xu et al., Nucl. Phys. A 918 (2013) 61), Tables 7, 4, 5 and 9 at $T_9 = {T9:g}$ ($T_i = {T:.4f}\\,\\mathrm{{keV}}$): each reactivity inside NACRE II's low-high band divided by $N_A$, widened by $0.25\\,\\%$",
         {"reaction": "all", "ion_temperature_keV": T},
         {f"sigmav_cm3_s_{r}": {"min": lo / NA * (1 - 0.0025), "max": hi / NA * (1 + 0.0025)} for r, (lo, hi) in zip(R, bands)})

# E. Structure
case(r"D-T reactivity peak lies between $40$ and $100\,\mathrm{keV}$: still rising from $40$ to $50\,\mathrm{keV}$ in de Souza et al. 2019 Table IV, and lower at $100$ than at $50\,\mathrm{keV}$ in NRL Plasma Formulary 2019 p. 45 and UWFDM-1268 Table 6",
     {"reaction": "DT", "mode": "peak"}, {"peak_T_keV_DT": {"min": 40.0, "max": 100.0}})
case(r"Below the peak $\langle\sigma v\rangle$ rises with $T$: log-slope $> 0$ for all four reactions at $T_i = 0.9\,\mathrm{keV}$ (every table above increases there)",
     {"reaction": "all", "ion_temperature_keV": 0.9}, {f"dln_sigmav_dln_T_{r}": {"min": 0.0} for r in R})
case(r"Past the D-T peak: log-slope $< 0$ at $T_i = 100\,\mathrm{keV}$ (NRL Plasma Formulary 2019 p. 45: $8.7$ at $50$ vs $8.5\times 10^{-16}\,\mathrm{cm^3/s}$ at $100\,\mathrm{keV}$)",
     {"reaction": "DT", "ion_temperature_keV": 100.0}, {"dln_sigmav_dln_T_DT": {"max": 0.0}})
case(r"Validity flags at $T_i = 0.3\,\mathrm{keV}$: D-T and both D-D branches in range (from $0.2\,\mathrm{keV}$), $\mathrm{D{+}^3He}$ out of range (from $0.5\,\mathrm{keV}$, UWFDM-1268 Table 7)",
     {"reaction": "all", "ion_temperature_keV": 0.3},
     {"in_range_DT": {"equals": True}, "in_range_DD_nHe3": {"equals": True}, "in_range_DD_pT": {"equals": True}, "in_range_DHe3": {"equals": False}})
en = {}
NAMES = {"DT": ("alpha", "n"), "DD_nHe3": ("He3", "n"), "DD_pT": ("T", "p"), "DHe3": ("alpha", "p")}
KEYS = {"DT": ("T_a_MeV", "T_n_MeV"), "DD_nHe3": ("T_h_MeV", "T_n_MeV"), "DD_pT": ("T_t_MeV", "T_p_MeV"), "DHe3": ("T_a_MeV", "T_p_MeV")}
for r in R:
    g = E["energetics"][r]
    en[f"Q_MeV_{r}"] = {"value": float(g["Q_MeV"]), "rel_tol": 1e-9}
    for nm, k in zip(NAMES[r], KEYS[r]):
        en[f"E_{nm}_MeV_{r}"] = {"value": float(g[k]), "rel_tol": 1e-9}
en["charged_fraction_DT"] = {"value": float(E["energetics"]["DT"]["T_a_MeV"]) / float(E["energetics"]["DT"]["Q_MeV"]), "rel_tol": 1e-9}
case(r"Energy per reaction from AME2020 mass excesses (Chin. Phys. C 45 (2021) 030003) and the product energies from exact two-body kinematics, evaluated outside this program; D-T charged share $= E_\alpha/Q$",
     {"reaction": "all", "ion_temperature_keV": 10.0}, en)
json.dump(cases, open("selftest.json", "w"), indent=1)
print(len(cases), "cases")
