# Known answers for `potion` 0.2.0, fixed BEFORE running. Weights: CIAAW 2024 abridged (read 2026-12-11).
# Isotope masses (individual values): NIST "Atomic Weights and Isotopic Compositions" (read 2026-12-11); electron 0.000548579909 u.
from math import floor, log10
W = dict(H=1.0080, C=12.011, N=14.007, O=15.999, S=32.06)
mw = lambda **k: sum(W[e]*n for e, n in k.items())
sig4 = lambda v: round(v, 3 - floor(log10(abs(v))))   # the reaction table prints 4 significant figures
# Case 2: ethanol and ammonium in one drawing (mol.info prints weight to 3, exact mass to 4 decimals)
H1, C12, N14, O16, e = 1.00782503223, 12.0, 14.00307400443, 15.99491461957, 0.000548579909
print("C2 ethanol", dict(weight=mw(C=2, H=6, O=1), exact=2*C12+6*H1+O16, tpsa_pubchem_cid702=20.2),
      "ammonium", dict(weight=mw(N=1, H=4), exact=N14+4*H1-e))
# Case 3: 2 H2 + O2 -> 2 H2O ; H2 10 mmol (coef 2), O2 6 mmol (coef 1), water coef 2
H2, O2, H2O = mw(H=2), mw(O=2), mw(H=2, O=1)
per_h2, per_o2 = 10/2, 6/1
water_mmol = min(per_h2, per_o2) * 2
print("C3", dict(H2=H2, O2=O2, limiting="H2" if per_h2 < per_o2 else "O2", water_mmol=water_mmol, water_mg=water_mmol*H2O, o2_equiv=6/10))
# Case 4: benzoic acid + ethanol (3 equiv) > H2SO4 (0.1 mL of 18 M) > ethyl benzoate; 500 mg acid, 500 mg obtained
BA, EtOH, H2SO4, EB = mw(C=7, H=6, O=2), mw(C=2, H=6, O=1), mw(H=2, O=4, S=1), mw(C=9, H=10, O=2)
n_ba = 500/BA
print("C4", dict(n_ba=n_ba, etoh_mmol=3*n_ba, etoh_mg=3*n_ba*EtOH, h2so4_mmol=0.1*18, h2so4_equiv=1.8/n_ba,
      h2so4_mg=1.8*H2SO4, theo_mg=n_ba*EB, yield_pct=round(500/(n_ba*EB)*100, 1)))
# Case 5: NMR sample design (packs/chem/crates/nmr/src/synth.rs): 400.13 MHz, 3.69 q / 2.61 s / 1.22 t, J = 7 Hz, 2:1:3
nu = 400.13
print("C5 quartet lines", [round(3.69 + k*7.0/nu, 5) for k in (1.5, 0.5, -0.5, -1.5)], "after referencing 1.22 -> 1.25: +0.03")
