import json, math
from pcd_ref import run
C=[]
def tight(o,keys,tol=1e-9): return {k:{"value":o[k],"rel_tol":tol} for k in keys}
F="Fitzpatrick, Nucl. Fusion 66, 016012 (2026)"
C.append({"name":"NRL Plasma Formulary (2019) p. 29: transverse Spitzer resistivity $\\eta_\\perp = 1.03\\times10^{-2} Z \\ln\\Lambda\\, T^{-3/2}\\,\\Omega\\,\\mathrm{cm}$ ($T$ in eV): $1.03\\times10^{-6}\\,\\Omega\\,\\mathrm{m}$ at $T_e = 100\\,\\mathrm{eV}$, $Z = 1$, $\\ln\\Lambda = 10$; tolerance $0.5\\,\\%$ for the three printed figures",
  "inputs":{"electron_temperature_keV":0.1,"electron_density_m3":1e19,"coulomb_logarithm":10.0},
  "expect":{"eta_perp_spitzer_ohm_m":{"value":1.03e-6,"rel_tol":0.005}}})
C.append({"name":"Wesson, Tokamaks, 3rd ed., p. 71 (as quoted in the MIT MFE Formulary 2014, Sec. 5.6.1): parallel Spitzer resistivity $\\eta_s \\approx 1.65\\times10^{-9} \\ln\\Lambda / T_\\mathrm{keV}^{3/2}\\,\\Omega\\,\\mathrm{m}$, so $2.805\\times10^{-8}\\,\\Omega\\,\\mathrm{m}$ at $1\\,\\mathrm{keV}$, $\\ln\\Lambda = 17$; tolerance $1\\,\\%$ because the printed coefficient is $0.8\\,\\%$ below the exact expression printed beside it ($0.51\\, m_e^{1/2} e^2 \\ln\\Lambda / (3 \\varepsilon_0^2 (2\\pi T_e)^{3/2})$)",
  "inputs":{"electron_temperature_keV":1.0,"electron_density_m3":1e19,"coulomb_logarithm":17.0},
  "expect":{"eta_parallel_spitzer_ohm_m":{"value":1.65e-9*17,"rel_tol":0.01}}})
o=run(1.0,1e19)
C.append({"name":"NRL Plasma Formulary (2019) p. 34, electron-ion Coulomb logarithm for $T_e > 10 Z^2\\,\\mathrm{eV}$: $\\ln\\Lambda = 24 - \\ln(n_e^{1/2} T_e^{-1})$ ($n_e$ in $\\mathrm{cm^{-3}}$, $T_e$ in eV), closed form at $1\\,\\mathrm{keV}$, $10^{19}\\,\\mathrm{m^{-3}}$",
  "inputs":{"electron_temperature_keV":1.0,"electron_density_m3":1e19},"expect":tight(o,["coulomb_logarithm"])})
o=run(0.005,1e19)
C.append({"name":"NRL Plasma Formulary (2019) p. 34, electron-ion Coulomb logarithm for $T_e < 10 Z^2\\,\\mathrm{eV}$: $\\ln\\Lambda = 23 - \\ln(n_e^{1/2} Z T_e^{-3/2})$, closed form at $5\\,\\mathrm{eV}$, $10^{19}\\,\\mathrm{m^{-3}}$, $Z = 1$",
  "inputs":{"electron_temperature_keV":0.005,"electron_density_m3":1e19},"expect":tight(o,["coulomb_logarithm"])})
for nm,a,pub in [("ITER",2.0,1865.0),("SPARC",0.57,151.0),("JET",0.96,430.0)]:
    C.append({"name":f"{F}, Sec. 1 and Eq. (14) of the journal version: conventional resistive diffusion time $\\tau_R = \\mu_0 a^2/\\eta$ is ${pub:.0f}\\,\\mathrm{{s}}$ for {nm} (machine minor radius $a = {a}\\,\\mathrm{{m}}$ from his Table 1, $Z = 2$, $T_e = 7\\,\\mathrm{{keV}}$, $\\ln\\Lambda = 15$, Spitzer $\\eta$ of his Eq. 8); tolerance $0.5\\,\\%$ for the printed integer seconds",
      "inputs":{"electron_temperature_keV":7.0,"electron_density_m3":1e20,"Z_eff":2.0,"coulomb_logarithm":15.0,"minor_radius_m":a},
      "expect":{"tau_R_s":{"value":pub,"rel_tol":0.005}}})
o=run(4.0,5e19,Z=1.5,a=0.3,kappa=1.5,pulse=100.0)
C.append({"name":"Closed-form scalings $\\eta \\propto Z_\\mathrm{eff} \\ln\\Lambda\\, T_e^{-3/2}$ and $\\tau_R \\propto \\kappa a^2/\\eta$ at $T_e = 4\\,\\mathrm{keV}$, $n_e = 5\\times10^{19}\\,\\mathrm{m^{-3}}$, $Z_\\mathrm{eff} = 1.5$, $a = 0.3\\,\\mathrm{m}$, $\\kappa = 1.5$, pulse $100\\,\\mathrm{s}$, from a separate script (NRL pp. 29, 34, 36-37)",
  "inputs":{"electron_temperature_keV":4.0,"electron_density_m3":5e19,"Z_eff":1.5,"minor_radius_m":0.3,"elongation":1.5,"pulse_length_s":100.0},
  "expect":tight(o,["coulomb_logarithm","eta_perp_spitzer_ohm_m","eta_parallel_spitzer_ohm_m","tau_R_s","tau_R_elongated_s","n_tau_R_in_pulse","n_tau_R_elongated_in_pulse"])})
o=run(2.0,3e19,a=0.5,R0=2.0,neo="local",r=0.5)
C.append({"name":"Freidberg, Plasma Physics and Fusion Energy, p. 538 (as quoted in the MIT MFE Formulary 2014, Sec. 10.7): neoclassical $\\eta_\\parallel = \\eta^\\mathrm{Spitzer}_\\parallel/(1 - (r/R_0)^{1/2})^2$; factor 4 at $r/R_0 = 1/4$, closed form",
  "inputs":{"electron_temperature_keV":2.0,"electron_density_m3":3e19,"minor_radius_m":0.5,"major_radius_m":2.0,"neoclassical":"local","neoclassical_radius_m":0.5},
  "expect":{"neoclassical_factor":{"value":4.0,"rel_tol":1e-12},"eta_ohm_m":{"value":o["eta_ohm_m"],"rel_tol":1e-9}}})
eps=2.0/6.2
pf=5.6e-2*6.2*15.0**2/((1-1.31*math.sqrt(eps)+0.46*eps)*2.0**2*1.7*8.8**1.5)
C.append({"name":f"Freidberg, p. 539 (as quoted in the MIT MFE Formulary 2014, Sec. 10.7): ohmic power $P_\\Omega = 5.6\\times10^{{-2}} R_0 I^2 / [(1 - 1.31\\epsilon^{{1/2}} + 0.46\\epsilon) a^2 \\kappa T_\\mathrm{{keV}}^{{3/2}}]\\,\\mathrm{{MW}}$ ($I$ in MA), {pf:.4f} MW for $R_0 = 6.2\\,\\mathrm{{m}}$, $a = 2\\,\\mathrm{{m}}$, $\\kappa = 1.7$, $15\\,\\mathrm{{MA}}$, $8.8\\,\\mathrm{{keV}}$, $\\ln\\Lambda = 17$, $Z = 1$; tolerance $2\\,\\%$ (two printed figures, and the coefficient rests on Wesson's rounded $2.8\\times10^{{-8}}\\,\\Omega\\,\\mathrm{{m}}$)",
  "inputs":{"electron_temperature_keV":8.8,"electron_density_m3":1e20,"coulomb_logarithm":17.0,"minor_radius_m":2.0,"elongation":1.7,"major_radius_m":6.2,"plasma_current_MA":15.0,"neoclassical":"volume_average"},
  "expect":{"ohmic_power_W":{"value":pf*1e6,"rel_tol":0.02}}})
o=run(1.0,1e19,Z=1.2,a=0.3,kappa=1.2,R0=0.75,I_MA=0.2,li=0.8,pulse=1000.0,flux=2.0)
C.append({"name":"Closed-form inductive drive: $R_p = 2\\eta R_0/(a^2\\kappa)$, $V = R_p I$, $L_p = \\mu_0 R_0 (\\ln(8R_0/a) - 2 + \\ell_i/2)$ (Freidberg p. 281, via the MIT MFE Formulary 2014, Sec. 10.3), resistive flux $V t$ and the flat-top an available flux allows, from a separate script",
  "inputs":{"electron_temperature_keV":1.0,"electron_density_m3":1e19,"Z_eff":1.2,"minor_radius_m":0.3,"elongation":1.2,"major_radius_m":0.75,"plasma_current_MA":0.2,"internal_inductance":0.8,"pulse_length_s":1000.0,"available_flux_Vs":2.0},
  "expect":tight(o,["plasma_resistance_ohm","loop_voltage_V","L_external_H","L_internal_H","flux_inductive_Vs","flux_resistive_Vs","flux_total_Vs","inductive_flat_top_limit_s"])})
iter_in={"electron_temperature_keV":8.8,"electron_density_m3":1.01e20,"Z_eff":1.66,"minor_radius_m":2.0,"elongation":1.7,"major_radius_m":6.2,"plasma_current_MA":15.0}
C.append({"name":"ITER 400 MW inductive point (ITER Final Design Report, Plant Description Document ch. 4, Table 4.3.1-1: $\\langle T_e\\rangle = 8.8\\,\\mathrm{keV}$, $1.01\\times10^{20}\\,\\mathrm{m^{-3}}$, $Z_\\mathrm{eff} = 1.66$, $15\\,\\mathrm{MA}$, $R/a = 6.2/2.0$, $\\kappa_{95} = 1.70$; published flat-top loop voltage $75\\,\\mathrm{mV}$): the flat Spitzer estimate lies below it",
  "inputs":dict(iter_in),"expect":{"loop_voltage_V":{"max":0.075}}})
C.append({"name":"The same ITER point with Freidberg's volume-averaged neoclassical factor $1/(1 - 1.31\\epsilon^{1/2} + 0.46\\epsilon)$ lies above the published $75\\,\\mathrm{mV}$ (bootstrap and driven current, which carry part of the 15 MA, are not modelled)",
  "inputs":dict(iter_in,neoclassical="volume_average"),"expect":{"loop_voltage_V":{"min":0.075}}})
# ---- v3 (2026-12-11): case names 5-7 cite Eq. (14), the journal numbering (Eq. 15 is the arXiv numbering);
# inputs and expectations unchanged. Refusals cannot be known answers (the kernel admits only runs that finish),
# so they are pre-registered here and checked by refusals.py on each machine.
refusals=[
 {"instrument":"plasma_current_diffusion","why":"the local neoclassical factor at r/R0 = 0.999, where Freidberg's large-aspect-ratio form gives about 4e6",
  "inputs":{"electron_temperature_keV":1.0,"electron_density_m3":1e19,"minor_radius_m":0.999,"major_radius_m":1.0,"neoclassical":"local","neoclassical_radius_m":0.999},
  "error_contains":"r/R0"},
 {"instrument":"plasma_current_diffusion","why":"the local neoclassical factor at r/R0 = 0.6, past the offered 0.5",
  "inputs":{"electron_temperature_keV":1.0,"electron_density_m3":1e19,"minor_radius_m":0.7,"major_radius_m":1.0,"neoclassical":"local","neoclassical_radius_m":0.6},
  "error_contains":"r/R0"},
]
accepted=[
 {"instrument":"plasma_current_diffusion","why":"the local factor at r/R0 = 0.5 exactly is still offered",
  "inputs":{"electron_temperature_keV":1.0,"electron_density_m3":1e19,"minor_radius_m":0.7,"major_radius_m":1.0,"neoclassical":"local","neoclassical_radius_m":0.5}},
]
json.dump({"refused":refusals,"accepted":accepted},open('refusals.json','w'),indent=1)
json.dump(C,open('pcd_selftest.json','w'),indent=1); print(len(C))
