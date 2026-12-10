import json
from pathlib import Path
HERE=Path(__file__).resolve().parent
P=HERE.parent/"instrument.json"
num=lambda u,d,**k: dict(type="number",unit=u,description=d,**k)
inputs={"type":"object","properties":{
 "mode":{"type":"string","enum":["point","scan"],"default":"point","description":"`point`: one plasma (temperature, density, confinement time, reactivity) gives its powers, its gain $Q$ and what $n\\tau_E$ and $n T \\tau_E$ it would need. `scan`: a reactivity curve over temperature gives the required $n\\tau_E$ and $n T \\tau_E$ at each temperature, their minima, and the lowest temperature where $Q = 1$ and ignition become possible."},
 "temperature_keV":num("keV","One temperature for ions and electrons ($T_i = T_e$ is an assumption of this model), in keV (`point`). Refused outside $0.1$-$100\\,\\mathrm{keV}$.",minimum=0.1,maximum=100.0),
 "reactivity_m3_s":num("m^3/s","D-T reactivity $\\langle\\sigma v\\rangle$ at that temperature in $\\mathrm{m^3/s}$ (`point`), e.g. chained from a Bosch-Hale reactivity instrument with `@run:<key>`. This instrument does not compute it and cannot itself tell at what temperature it was evaluated: a reactivity from another temperature gives a wrong answer, not an approximate one. Give `reactivity_temperature_K` to have the pairing checked (refused beyond $0.1\\,\\%$); without it the value is only compared with the Bosch-Hale D-T reactivity at `temperature_keV` and warned beyond a factor 10. $0$ is allowed.",minimum=0.0),
 "reactivity_temperature_K":num("K","Optional (`point`): the ion temperature, in kelvin, at which `reactivity_m3_s` was evaluated, e.g. `@run:ion_temperature_K` from the same reactivity run. When given, it must match `temperature_keV` within $0.1\\,\\%$ or the run is refused. Kelvin, not keV, so that the kernel can check the unit of a chained value ($0.9\\,\\mathrm{keV}$ is $1.0444\\times10^{7}\\,\\mathrm{K}$).",exclusiveMinimum=0.0),
 "electron_density_m3":num("m^-3","Electron density $n_e$ in $\\mathrm{m^{-3}}$ (`point`). Tokamak cores are $10^{19}$-$10^{21}$; refused outside $10^{15}$-$10^{23}$ (inertial confinement is not steady state).",minimum=1e15,maximum=1e23),
 "energy_confinement_time_s":num("s","ENERGY confinement time $\\tau_E = W/P_\\mathrm{loss}$ in seconds (`point`): how fast the plasma would lose its heat if heating stopped. It is NOT the pulse length (a 3-hour discharge can have $\\tau_E$ of a few tens of milliseconds). Published compilations top out near $1\\,\\mathrm{s}$ (Wurzel and Hsu 2022 Table VI: $\\tau_E^*$ up to 0.8 s, JET 1991) and ITER is designed for $3.7\\,\\mathrm{s}$: warned above $1\\,\\mathrm{s}$, refused above $10\\,\\mathrm{s}$.",exclusiveMinimum=0.0),
 "pulse_length_s":num("s","Optional discharge duration. Used only to guard $\\tau_E$: refused when $\\tau_E \\ge$ pulse, warned when the pulse is shorter than $10\\,\\tau_E$ (not steady state).",exclusiveMinimum=0.0),
 "Z_eff":num("1","Effective ion charge $Z_\\mathrm{eff} = \\sum n_j Z_j^2 / n_e$; multiplies bremsstrahlung. Default 1 (pure hydrogen isotopes). Without `impurity_charge` it does not dilute the fuel (warned).",default=1.0,minimum=1.0,maximum=10.0),
 "impurity_charge":{"type":"integer","minimum":2,"maximum":92,"description":"Optional charge of the one impurity that makes $Z_\\mathrm{eff} > 1$ (2 helium ash, 4 beryllium, 6 carbon, 18 argon). With it the fuel is diluted consistently: $n_\\mathrm{fuel}/n_e = (Z - Z_\\mathrm{eff})/(Z - 1)$.","unit":"1"},
 "tritium_fraction":num("1","$n_T/(n_D + n_T)$; default $0.5$ (50:50 D-T). Fusion power scales with $f(1 - f)$.",default=0.5,exclusiveMinimum=0.0,exclusiveMaximum=1.0),
 "target_Q":num("1","Optional extra target gain; its required $n\\tau_E$ and triple product are reported with the suffix `target`. $Q = 1$, $Q = 10$ and ignition are always reported.",exclusiveMinimum=0.0),
 "plasma_volume_m3":num("m^3","Optional plasma volume: adds total powers in MW and thermal energy in MJ.",exclusiveMinimum=0.0),
 "include_bremsstrahlung":{"type":"boolean","default":True,"description":"Default true. False gives the conduction-only (Lawson/Wesson) estimate; the conduction-only required values are reported anyway with the suffix `no_radiation`."},
 "relativistic_bremsstrahlung":{"type":"boolean","default":False,"description":"Default false (as in the standard D-T Lawson curves). True multiplies bremsstrahlung by the relativistic factor $\\gamma(Z_\\mathrm{eff})/Z_\\mathrm{eff}$ of Wurzel and Hsu (2022) Eq. D2, $+8\\,\\%$ at $15\\,\\mathrm{keV}$."},
 "scan_temperature_keV":{"type":"array","items":{"type":"number"},"unit":"keV","description":"`scan`: strictly increasing temperatures in keV, 3 to 5000 of them, each in $0.1$-$100\\,\\mathrm{keV}$."},
 "scan_reactivity_m3_s":{"type":"array","items":{"type":"number"},"unit":"m^3/s","description":"`scan`: D-T reactivity at each scan temperature, $\\mathrm{m^3/s}$. As in `point`, the instrument cannot itself tell at what temperature each was evaluated; give `scan_reactivity_temperature_K` to have each pairing checked."},
 "scan_reactivity_temperature_K":{"type":"array","items":{"type":"number"},"unit":"K","description":"Optional (`scan`): the ion temperature in kelvin at which each reactivity was evaluated; each must match its scan temperature within $0.1\\,\\%$ or the run is refused."}},
 "required":["mode"]}
O={}
def o(k,u,d): O[k]={"unit":u,"description":d} if u else {"description":d}
o("mode",None,"Mode evaluated.")
o("warnings",None,"Validity warnings, each naming the input and the limit. Read them: an implausible $\\tau_E$, undiluted $Z_\\mathrm{eff}$, ignition and unreachable targets are reported here.")
o("all_ok",None,"True when there are no warnings.")
o("model",None,"The modelling assumptions in words. It always states the pairing limit: the reactivity is an input, and the instrument cannot itself tell at what temperature it was evaluated unless `reactivity_temperature_K` is given.")
for k,u,d in [("temperature_keV","keV","Temperature used (ions and electrons)."),("reactivity_m3_s","m^3/s","Reactivity used."),("reactivity_temperature_keV","keV","Temperature at which the reactivity was declared to be evaluated (from `reactivity_temperature_K`), checked against `temperature_keV`; null when not given."),
  ("reactivity_over_bosch_hale_DT","1","The reactivity over the Bosch-Hale Maxwellian D-T reactivity at `temperature_keV` (null below $0.2\\,\\mathrm{keV}$, where the fit is undefined). Used only to warn."),
  ("reactivity_plausible",None,"True when the reactivity is within a factor 10 of the Bosch-Hale D-T value at its temperature (or is 0); in `scan`, true when every point is. A false value is also a warning."),("electron_density_m3","m^-3","Electron density."),("energy_confinement_time_s","s","Energy confinement time used."),
  ("Z_eff","1","Effective charge used."),("tritium_fraction","1","Tritium fraction used."),("fuel_ion_fraction","1","$(n_D + n_T)/n_e$."),("ion_density_ratio","1","Total ion density over $n_e$ (fuel plus impurity), used in the thermal energy."),
  ("P_fusion_W_m3","W/m^3","Fusion power density $n_D n_T \\langle\\sigma v\\rangle E_F$, $E_F = 17.6\\,\\mathrm{MeV}$."),("P_alpha_W_m3","W/m^3","Alpha (charged-particle) heating, $3.5/17.6$ of the fusion power, all absorbed."),
  ("P_neutron_W_m3","W/m^3","Neutron power density (escapes the plasma)."),("P_brems_W_m3","W/m^3","Bremsstrahlung loss $C_B Z_\\mathrm{eff} n_e^2 T^{1/2}$, $C_B = 5.34\\times10^{-37}\\,\\mathrm{W\\,m^3\\,keV^{-1/2}}$."),
  ("W_thermal_J_m3","J/m^3","Thermal energy density $\\tfrac{3}{2}(n_e + n_i) T$."),("P_conduction_W_m3","W/m^3","Transport loss $W/\\tau_E$."),
  ("P_external_W_m3","W/m^3","Absorbed external heating needed for steady state, $W/\\tau_E + P_B - P_\\alpha$; negative when ignited."),
  ("n_tauE_s_m3","s/m^3","This plasma's $n_e \\tau_E$."),("triple_product_keV_s_m3","keV s/m^3","This plasma's $n_e T \\tau_E$."),
  ("Q","1","Gain $P_\\mathrm{fus}/P_\\mathrm{ext}$ of this plasma in steady state; null when ignited, 0 with zero reactivity."),("ignited",None,"True when alpha heating alone exceeds the losses."),
  ("Q_inverse","1","$P_\\mathrm{ext}/P_\\mathrm{fus}$, finite through ignition (negative beyond it); null with zero reactivity."),
  ("Q_ceiling_perfect_confinement","1","Highest gain reachable at this temperature with $\\tau_E \\to \\infty$, $P_\\mathrm{fus}/(P_B - P_\\alpha)$; null when unbounded (ignition possible)."),("Q_ceiling_unbounded",None,"True when ignition is possible at this temperature."),
  ("brems_relativistic_factor","1","$\\gamma(Z_\\mathrm{eff})/Z_\\mathrm{eff}$ of Wurzel and Hsu Eq. D2: how much the relativistic correction would raise bremsstrahlung (always reported)."),
  ("target_Q","1","Extra target gain, if given."),("plasma_volume_m3","m^3","Plasma volume, if given."),
  ("P_fusion_MW","MW","Total fusion power."),("P_alpha_MW","MW","Total alpha heating."),("P_brems_MW","MW","Total bremsstrahlung."),("P_conduction_MW","MW","Total transport loss."),("P_external_MW","MW","External heating needed."),("W_thermal_MJ","MJ","Thermal energy.")]:
    o(k,u,d)
for lab,what in [("Q1","$Q = 1$ (scientific breakeven)"),("Q10","$Q = 10$"),("ignition","ignition ($Q \\to \\infty$)"),("target","the extra `target_Q`")]:
    o(f"n_tauE_required_{lab}_s_m3","s/m^3",f"$n_e\\tau_E$ needed at this temperature for {what}; null when no confinement time reaches it.")
    o(f"triple_required_{lab}_keV_s_m3","keV s/m^3",f"$n_e T \\tau_E$ needed for {what}; null when unreachable.")
    o(f"reachable_{lab}",None,f"Whether {what} can be reached at this temperature with some $\\tau_E$.")
    o(f"ratio_{lab}","1",f"Achieved over required $n_e\\tau_E$ for {what}; $\\ge 1$ means it is met.")
    o(f"n_tauE_required_{lab}_no_radiation_s_m3","s/m^3",f"$n_e\\tau_E$ for {what} with conduction losses only (no bremsstrahlung).")
    o(f"triple_required_{lab}_no_radiation_keV_s_m3","keV s/m^3",f"$n_e T \\tau_E$ for {what} with conduction losses only.")
    o(f"scan_n_tauE_required_{lab}_s_m3","s/m^3",f"`scan`: required $n_e\\tau_E$ for {what} at each temperature (null where unreachable).")
    o(f"scan_triple_required_{lab}_keV_s_m3","keV s/m^3",f"`scan`: required $n_e T\\tau_E$ for {what} at each temperature.")
    o(f"triple_min_{lab}_keV_s_m3","keV s/m^3",f"`scan`: minimum required triple product for {what} (parabola through the grid minimum and its neighbours).")
    o(f"triple_min_{lab}_temperature_keV","keV",f"`scan`: temperature of that minimum.")
    o(f"n_tauE_min_{lab}_s_m3","s/m^3",f"`scan`: minimum required $n_e\\tau_E$ for {what}.")
    o(f"n_tauE_min_{lab}_temperature_keV","keV","`scan`: temperature of that minimum.")
    if lab!="ignition": o(f"lowest_temperature_{lab}_keV","keV",f"`scan`: lowest temperature where {what} becomes reachable (linear interpolation).")
o("ideal_ignition_temperature_keV","keV","`scan`: lowest temperature where alpha heating can exceed bremsstrahlung (ideal ignition temperature).")
o("scan_temperature_keV","keV","`scan`: the temperatures.")
present={"title":"Fusion power balance (0-D, D-T)","verdict":{"ok":"all_ok","warnings":"warnings","pass":"No warnings","fail":"Solved with {n} warnings"},
 "key":[{"key":"Q","label":"Gain Q","unit":"1","digits":4},{"key":"ignited","label":"Ignited"},{"key":"triple_product_keV_s_m3","label":"Triple product","unit":"keV s/m³","digits":4},
  {"key":"triple_required_Q1_keV_s_m3","label":"Needed for Q = 1","unit":"keV s/m³","digits":4},{"key":"triple_required_ignition_keV_s_m3","label":"Needed for ignition","unit":"keV s/m³","digits":4},
  {"key":"Q_ceiling_perfect_confinement","label":"Best Q with perfect confinement","unit":"1","digits":4},{"key":"P_fusion_W_m3","label":"Fusion power density","unit":"W/m³","digits":4},
  {"key":"P_brems_W_m3","label":"Bremsstrahlung","unit":"W/m³","digits":4},{"key":"triple_min_ignition_keV_s_m3","label":"Min. ignition triple product","unit":"keV s/m³","digits":4},
  {"key":"triple_min_ignition_temperature_keV","label":"at","unit":"keV","digits":3},{"key":"ideal_ignition_temperature_keV","label":"Ideal ignition temperature","unit":"keV","digits":3}],
 "levers":[{"key":"mode","label":"Mode"},{"key":"temperature_keV","label":"Temperature","unit":"keV"},{"key":"electron_density_m3","label":"Electron density","unit":"m⁻³"},{"key":"energy_confinement_time_s","label":"Energy confinement time","unit":"s"},{"key":"Z_eff","label":"Z_eff","unit":"1"}]}
m={"name":"fusion_power_balance","version":"0.1.0",
 "summary":"Zero-dimensional steady-state power balance of a D-T plasma (Wurzel and Hsu, Phys. Plasmas 29, 062103 (2022), Eqs. 6, 7, 11, 16, 22): from the reactivity $\\langle\\sigma v\\rangle$ (an input, so it chains from a reactivity instrument), one temperature $T_i = T_e$, the electron density and the energy confinement time $\\tau_E$ (not the pulse length: refused above $10\\,\\mathrm{s}$), it gives fusion, alpha, bremsstrahlung and transport power densities, the plasma's gain $Q$, the best $Q$ with perfect confinement, and the $n\\tau_E$ and triple product $n T \\tau_E$ needed at that temperature for $Q = 1$, $Q = 10$, ignition or any target $Q$. A scan mode finds the minimum triple product and the ideal ignition temperature from a reactivity curve. Flat profiles, $Z_\\mathrm{eff}$ with optional one-impurity fuel dilution, optional relativistic bremsstrahlung. It cannot itself tell at what temperature the reactivity was evaluated: declare it (`reactivity_temperature_K`) and a mismatch is refused; otherwise it only warns when the reactivity is more than a factor 10 from the Bosch-Hale D-T value. Known answers: published numbers of Wurzel and Hsu (the D-T minimum triple products, $2.9\\times10^{21}$ for ignition and $4.6\\times10^{20}\\,\\mathrm{m^{-3}\\,keV\\,s}$ for $Q = 1$ at $14\\,\\mathrm{keV}$, and the $n\\tau_E$ minima at $26\\,\\mathrm{keV}$, each to within $3\\,\\%$; the $4.3\\,\\mathrm{keV}$ ideal ignition temperature); closed forms evaluated by the author's own separate script (Wesson's conduction-only ignition condition, the full balance, the relativistic factor, the Bosch-Hale comparison); and the ITER design point as an order-of-magnitude check only ($Q$ within a factor $\\sqrt{10}$, powers within a factor 2), not a validation.",
 "command":["{dir}/bin/invntr-fusion-power-balance"],"hash_files":["{dir}/bin/invntr-fusion-power-balance"],"timeout_s":10,"estimate_s":0.01,
 "inputs":inputs,"outputs":O,"replay_rel_tol":1e-9,
 "agreement":{"near_zero":{"P_external_W_m3":1e-6,"P_external_MW":1e-12,"Q_inverse":1e-12}},
 "selftest":json.load(open(HERE/"fpb_selftest.json")),"present":present}
json.dump(m,open(P,"w"),indent=1,ensure_ascii=False)
print("ok")
