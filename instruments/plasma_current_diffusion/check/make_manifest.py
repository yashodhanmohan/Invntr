import json
from pathlib import Path
HERE=Path(__file__).resolve().parent
P=HERE.parent/"instrument.json"
num=lambda u,d,**k: dict(type="number",unit=u,description=d,**k)
inputs={"type":"object","properties":{
 "electron_temperature_keV":num("keV","Electron temperature $T_e$ in keV (one value: flat profile). Refused outside $0.001$-$100\\,\\mathrm{keV}$.",minimum=0.001,maximum=100.0),
 "electron_density_m3":num("m^-3","Electron density in $\\mathrm{m^{-3}}$; enters only the Coulomb logarithm. Refused outside $10^{14}$-$10^{26}$.",minimum=1e14,maximum=1e26),
 "Z_eff":num("1","Effective ion charge; the resistivity is taken linear in $Z_\\mathrm{eff}$ (Wesson p. 72). Default 1.",default=1.0,minimum=1.0,maximum=10.0),
 "coulomb_logarithm":num("1","Optional fixed $\\ln\\Lambda$ (2-40). Default: the NRL electron-ion formula (NRL Plasma Formulary 2019 p. 34) from $T_e$, $n_e$ and $Z_\\mathrm{eff}$.",minimum=2.0,maximum=40.0),
 "minor_radius_m":num("m","Minor radius $a$; needed for the diffusion time and the loop voltage.",minimum=0.001,maximum=20.0),
 "elongation":num("1","Elongation $\\kappa$ (1 = circular). Enters the cross-section $\\pi a^2 \\kappa$ (resistance) and `tau_R_elongated_s`; `tau_R_s` ignores it. Default 1.",default=1.0,minimum=1.0,maximum=3.0),
 "major_radius_m":num("m","Major radius $R_0$; needed for neoclassical options, loop voltage and inductance.",exclusiveMinimum=0.0),
 "neoclassical":{"type":"string","enum":["none","local","volume_average"],"default":"none","description":"`none`: Spitzer. `local`: $\\eta_\\parallel = \\eta^\\mathrm{Sp}_\\parallel/(1 - (r/R_0)^{1/2})^2$ at radius `neoclassical_radius_m` (Freidberg p. 538), refused above $r/R_0 = 0.5$ (factor 11.7), since it grows without bound toward $r/R_0 = 1$. `volume_average`: $1/(1 - 1.31\\epsilon^{1/2} + 0.46\\epsilon)$ with $\\epsilon = a/R_0$ (Freidberg p. 539). Both are collisionless large-aspect-ratio estimates."},
 "neoclassical_radius_m":num("m","Minor radius $r$ where the `local` neoclassical resistivity is evaluated.",exclusiveMinimum=0.0),
 "plasma_current_MA":num("MA","Plasma current to hold inductively, in MA ($15\\,\\mathrm{kA}$ is $0.015$); gives loop voltage, ohmic power and flux. A typed number carries no unit, so the instrument cannot tell kA from MA: check the scale (a referenced value with a declared unit is converted by the kernel).",exclusiveMinimum=0.0,maximum=30.0),
 "internal_inductance":num("1","Normalised internal inductance $\\ell_i$ (default 0.8; ITER's design is 0.84).",default=0.8,minimum=0.3,maximum=3.0),
 "pulse_length_s":num("s","Discharge duration: gives the number of diffusion times in it and the resistive volt-seconds.",exclusiveMinimum=0.0),
 "available_flux_Vs":num("V s","Optional transformer flux swing: gives the flat-top an inductive drive could hold and the fraction of it the pulse would use.",exclusiveMinimum=0.0)},
 "required":["electron_temperature_keV","electron_density_m3"]}
O={}
def o(k,u,d): O[k]={"unit":u,"description":d} if u else {"description":d}
for k,u,d in [("warnings",None,"Validity warnings, each naming the input and the limit."),("all_ok",None,"True when there are no warnings."),("model",None,"The model in words."),
 ("electron_temperature_keV","keV","Electron temperature used."),("electron_density_m3","m^-3","Electron density used."),("Z_eff","1","Effective charge used."),
 ("coulomb_logarithm","1","$\\ln\\Lambda$ used."),("coulomb_logarithm_source",None,"Where $\\ln\\Lambda$ came from."),
 ("eta_perp_spitzer_ohm_m","ohm m","Transverse Spitzer resistivity $m_e/(n_e e^2 \\tau_e)$ times $Z_\\mathrm{eff}$ (NRL pp. 29, 36)."),
 ("eta_parallel_spitzer_ohm_m","ohm m","Parallel Spitzer resistivity $0.51\\,\\eta_\\perp$ (NRL p. 37)."),("neoclassical",None,"Neoclassical option used."),
 ("neoclassical_factor","1","Factor multiplying the parallel Spitzer resistivity (1 for `none`)."),("eta_ohm_m","ohm m","Resistivity used for the times and the voltage."),
 ("minor_radius_m","m","Minor radius."),("elongation","1","Elongation."),
 ("tau_R_s","s","Conventional resistive diffusion time $\\mu_0 a^2/\\eta$ (Fitzpatrick 2026 Eq. 15): the nominal time for current to diffuse across the plasma."),
 ("tau_R_elongated_s","s","$\\mu_0 \\kappa a^2/\\eta$: the same with the area-equivalent radius $a\\sqrt{\\kappa}$ (an approximation of this instrument, not from a source)."),
 ("pulse_length_s","s","Pulse length."),("n_tau_R_in_pulse","1","Pulse length over $\\tau_R$."),("n_tau_R_elongated_in_pulse","1","Pulse length over the elongated $\\tau_R$."),
 ("major_radius_m","m","Major radius."),("internal_inductance","1","$\\ell_i$ used."),("plasma_resistance_ohm","ohm","Toroidal resistance $2\\eta R_0/(a^2\\kappa)$ with uniform current."),
 ("L_external_H","V s/A","External inductance $\\mu_0 R_0(\\ln(8R_0/a) - 2)$ (Freidberg p. 281)."),("L_internal_H","V s/A","Internal inductance $\\mu_0 R_0 \\ell_i/2$."),("L_plasma_H","V s/A","Total plasma self-inductance."),
 ("plasma_current_MA","MA","Plasma current."),("loop_voltage_V","V","Loop voltage to hold the current inductively, $R_p I$."),("ohmic_power_W","W","Ohmic heating $R_p I^2$."),
 ("flux_inductive_Vs","V s","Flux to set up the current, $L_p I$ (ramp-up resistive loss not included)."),("flux_resistive_Vs","V s","Flux to hold the current for the pulse, $V t$."),
 ("flux_total_Vs","V s","Inductive plus resistive flux: what a transformer alone would have to supply."),("available_flux_Vs","V s","Transformer flux given."),
 ("inductive_flat_top_limit_s","s","Flat-top the available flux allows after setting up the current, $(\\Psi - L_p I)/V$."),("flux_fraction_of_available","1","Total flux needed over flux available.")]:
    o(k,u,d)
present={"title":"Plasma current diffusion","verdict":{"ok":"all_ok","warnings":"warnings","pass":"No warnings","fail":"Solved with {n} warnings"},
 "key":[{"key":"eta_ohm_m","label":"Resistivity","unit":"Ω m","digits":4},{"key":"coulomb_logarithm","label":"Coulomb logarithm","unit":"1","digits":4},
  {"key":"tau_R_s","label":"Diffusion time μ0a²/η","unit":"s","digits":4},{"key":"tau_R_elongated_s","label":"Diffusion time μ0κa²/η","unit":"s","digits":4},
  {"key":"n_tau_R_in_pulse","label":"Diffusion times in pulse","unit":"1","digits":4},{"key":"loop_voltage_V","label":"Loop voltage","unit":"V","digits":4},
  {"key":"flux_total_Vs","label":"Flux a transformer would need","unit":"V s","digits":4},{"key":"inductive_flat_top_limit_s","label":"Inductive flat-top limit","unit":"s","digits":4}],
 "levers":[{"key":"electron_temperature_keV","label":"Electron temperature","unit":"keV"},{"key":"electron_density_m3","label":"Electron density","unit":"m⁻³"},{"key":"Z_eff","label":"Z_eff","unit":"1"},{"key":"minor_radius_m","label":"Minor radius","unit":"m"},{"key":"pulse_length_s","label":"Pulse","unit":"s"}]}
m={"name":"plasma_current_diffusion","version":"0.1.0",
 "summary":"How long a plasma takes to forget how its current was started, and what a transformer would need to hold it. Spitzer resistivity $\\eta_\\parallel = 0.51\\, m_e/(n_e e^2 \\tau_e)$, linear in $Z_\\mathrm{eff}$, with the NRL electron-ion $\\ln\\Lambda$ (NRL Plasma Formulary 2019 pp. 29, 34, 36-37) and optional collisionless neoclassical factors (Freidberg pp. 538-539); the resistive diffusion time $\\tau_R = \\mu_0 a^2/\\eta$ (Fitzpatrick, Nucl. Fusion 66, 016012 (2026), Eq. 14) and its elongated form $\\mu_0 \\kappa a^2/\\eta$; the number of them in a pulse; and the loop voltage, ohmic power and volt-seconds an inductive drive would need ($L_p = \\mu_0 R_0(\\ln(8R_0/a) - 2 + \\ell_i/2)$, Freidberg p. 281). Thermal electrons and uniform temperature and current only. Known answers: published numbers (the NRL and Wesson resistivity coefficients, Fitzpatrick's printed $\\tau_R$ of $1865$, $151$ and $430\\,\\mathrm{s}$ for ITER, SPARC and JET, Freidberg's ohmic-power formula); closed forms evaluated by the author's own separate script (the NRL Coulomb logarithm, the scalings, the neoclassical factor, the inductive drive); and ITER's published $75\\,\\mathrm{mV}$ loop voltage only as a bracket between the Spitzer and neoclassical limits, a consistency check, not a prediction.",
 "command":["{dir}/bin/invntr-plasma-current-diffusion"],"hash_files":["{dir}/bin/invntr-plasma-current-diffusion"],"timeout_s":10,"estimate_s":0.01,
 "inputs":inputs,"outputs":O,"replay_rel_tol":1e-9,
 "selftest":json.load(open(HERE/"pcd_selftest.json")),"present":present}
json.dump(m,open(P,"w"),indent=1,ensure_ascii=False); print("ok")
