import json, math
from bh import sv
from fpb_ref import model
cases=[]
def tight(o,keys,tol=1e-9):
    e={}
    for k in keys:
        v=o[k]
        if v is None or isinstance(v,bool): e[k]={"equals":v}
        else: e[k]={"value":v,"rel_tol":tol}
    return e
W="Wurzel and Hsu, Phys. Plasmas 29, 062103 (2022)"
# 1-2 Wurzel Table III at 14 keV
s14=sv(14.0)
cases.append({"name":f"D-T ignition triple product at $T = 14\\,\\mathrm{{keV}}$: published minimum $n T \\tau_E = 2.9\\times10^{{21}}\\,\\mathrm{{m^{{-3}}\\,keV\\,s}}$ at $14\\,\\mathrm{{keV}}$ ({W}, Table III, Eq. 22); Bosch-Hale $\\langle\\sigma v\\rangle(14\\,\\mathrm{{keV}}) = {s14:.10e}\\,\\mathrm{{m^3/s}}$ given as input; tolerance $3\\,\\%$ = two-figure rounding plus their numerically integrated reactivity",
  "inputs":{"mode":"point","temperature_keV":14.0,"reactivity_m3_s":s14,"electron_density_m3":1e20,"energy_confinement_time_s":1.0},
  "expect":{"triple_required_ignition_keV_s_m3":{"value":2.9e21,"rel_tol":0.03},"triple_required_Q1_keV_s_m3":{"value":4.6e20,"rel_tol":0.03}}})
s26=sv(26.0)
cases.append({"name":f"D-T Lawson parameter at $T = 26\\,\\mathrm{{keV}}$: published minima $n\\tau_E = 1.6\\times10^{{20}}\\,\\mathrm{{m^{{-3}}\\,s}}$ (ignition) and $2.5\\times10^{{19}}\\,\\mathrm{{m^{{-3}}\\,s}}$ ($Q = 1$) at $26\\,\\mathrm{{keV}}$ ({W}, Table II, Eq. 16); $\\langle\\sigma v\\rangle(26\\,\\mathrm{{keV}}) = {s26:.10e}\\,\\mathrm{{m^3/s}}$ (Bosch-Hale); tolerance $3\\,\\%$",
  "inputs":{"mode":"point","temperature_keV":26.0,"reactivity_m3_s":s26,"electron_density_m3":1e20,"energy_confinement_time_s":1.0},
  "expect":{"n_tauE_required_ignition_s_m3":{"value":1.6e20,"rel_tol":0.03},"n_tauE_required_Q1_s_m3":{"value":2.5e19,"rel_tol":0.03}}})
# 3-4 ideal ignition temperature 4.3 keV
for T,reach in [(4.2,False),(4.4,True)]:
    s=sv(T)
    cases.append({"name":f"Ideal ignition temperature: alpha heating exceeds bremsstrahlung only above $4.3\\,\\mathrm{{keV}}$ in D-T ({W}, Sec. II A, Fig. 6), so at $T = {T}\\,\\mathrm{{keV}}$ ignition is {'reachable' if reach else 'unreachable at any confinement time'}; $\\langle\\sigma v\\rangle = {s:.10e}\\,\\mathrm{{m^3/s}}$ (Bosch-Hale)",
      "inputs":{"mode":"point","temperature_keV":T,"reactivity_m3_s":s,"electron_density_m3":1e20,"energy_confinement_time_s":1.0},
      "expect":{"reachable_ignition":{"equals":reach}}})
# 5 Wesson conduction-only ignition
cases.append({"name":"Conduction-only ignition $n T \\tau_E = 12 T^2/(\\langle\\sigma v\\rangle E_\\alpha)$ with $\\langle\\sigma v\\rangle \\approx 1.1\\times10^{-24} T^2\\,\\mathrm{m^3/s}$ and $E_\\alpha = 3.5\\,\\mathrm{MeV}$, which gives $n T \\tau_E$ of about $3\\times10^{21}\\,\\mathrm{m^{-3}\\,keV\\,s}$ or more (Wesson, Tokamaks, 3rd ed., pp. 10-11, as quoted in the MIT MFE Formulary 2014, Sec. 12.3): closed form $3.1169\\times10^{21}$ at $T = 10\\,\\mathrm{keV}$",
  "inputs":{"mode":"point","temperature_keV":10.0,"reactivity_m3_s":1.1e-22,"electron_density_m3":1e20,"energy_confinement_time_s":1.0},
  "expect":{"triple_required_ignition_no_radiation_keV_s_m3":{"value":12*100/(1.1e-22*3500),"rel_tol":1e-9}}})
# 6 closed form full point with dilution + volume
s15=sv(15.0)
o=model(1e20,15.0,s15,1.0,Z=1.5,ZI=6,V=100.0)
keys=["P_fusion_W_m3","P_alpha_W_m3","P_neutron_W_m3","P_brems_W_m3","W_thermal_J_m3","P_conduction_W_m3","P_external_W_m3","Q","n_tauE_s_m3","triple_product_keV_s_m3","fuel_ion_fraction","ion_density_ratio","n_tauE_required_Q1_s_m3","n_tauE_required_Q10_s_m3","n_tauE_required_ignition_s_m3","ratio_ignition","P_fusion_MW","W_thermal_MJ"]
cases.append({"name":f"Closed form at $T = 15\\,\\mathrm{{keV}}$, $n_e = 10^{{20}}\\,\\mathrm{{m^{{-3}}}}$, $\\tau_E = 1\\,\\mathrm{{s}}$, $Z_\\mathrm{{eff}} = 1.5$ from carbon ($Z = 6$), $V = 100\\,\\mathrm{{m^3}}$: power densities, dilution and required $n\\tau_E$ from {W} Eqs. 6, 7, 11, 16 and the MFE Formulary dilution rule (Sec. 12.2.1), evaluated in a separate script",
  "inputs":{"mode":"point","temperature_keV":15.0,"reactivity_m3_s":s15,"electron_density_m3":1e20,"energy_confinement_time_s":1.0,"Z_eff":1.5,"impurity_charge":6,"plasma_volume_m3":100.0},
  "expect":tight(o,keys)})
# 7 relativistic brems + tritium fraction
s20=sv(20.0)
o=model(5e19,20.0,s20,1.0,Z=2.0,ft=0.4,rel=True)
cases.append({"name":f"Relativistic bremsstrahlung $P_B = C_B n_e^2 T_e^{{1/2}} \\gamma(Z_\\mathrm{{eff}})$ ({W}, Eqs. D1-D2) at $T = 20\\,\\mathrm{{keV}}$, $Z_\\mathrm{{eff}} = 2$, tritium fraction 0.4: closed form from a separate script",
  "inputs":{"mode":"point","temperature_keV":20.0,"reactivity_m3_s":s20,"electron_density_m3":5e19,"energy_confinement_time_s":1.0,"Z_eff":2.0,"tritium_fraction":0.4,"relativistic_bremsstrahlung":True},
  "expect":tight(o,["P_fusion_W_m3","P_brems_W_m3","brems_relativistic_factor","n_tauE_required_ignition_s_m3"])})
# 8 identity: tau at required Q=10 gives Q=10
o=model(1e20,15.0,s15,1.0)
tau10=o["n_tauE_required_Q10_s_m3"]/1e20
cases.append({"name":"Consistency of the two directions: with $\\tau_E$ set to the required $n\\tau_E$ for $Q = 10$ at $15\\,\\mathrm{keV}$ divided by $n_e$, the plasma's own gain is $Q = 10$ and the ratio achieved/required is 1",
  "inputs":{"mode":"point","temperature_keV":15.0,"reactivity_m3_s":s15,"electron_density_m3":1e20,"energy_confinement_time_s":tau10},
  "expect":{"Q":{"value":10.0,"rel_tol":1e-9},"ratio_Q10":{"value":1.0,"rel_tol":1e-9}}})
# 9 zero reactivity
cases.append({"name":"Limit: zero reactivity gives zero fusion and alpha power, $Q = 0$, and no confinement time reaches $Q = 1$",
  "inputs":{"mode":"point","temperature_keV":10.0,"reactivity_m3_s":0.0,"electron_density_m3":1e20,"energy_confinement_time_s":1.0},
  "expect":{"P_fusion_W_m3":{"equals":0.0},"P_alpha_W_m3":{"equals":0.0},"Q":{"equals":0.0},"reachable_Q1":{"equals":False}}})
# 10-11 monotonic Q in tauE
for tau in [0.5,1.0]:
    o=model(1e20,15.0,s15,tau)
    cases.append({"name":f"$Q$ rises with $\\tau_E$ ($1/Q$ falls as $1/\\tau_E$ at fixed $n_e$, $T$): $\\tau_E = {tau}\\,\\mathrm{{s}}$ at $15\\,\\mathrm{{keV}}$, $10^{{20}}\\,\\mathrm{{m^{{-3}}}}$, closed form from a separate script",
      "inputs":{"mode":"point","temperature_keV":15.0,"reactivity_m3_s":s15,"electron_density_m3":1e20,"energy_confinement_time_s":tau},
      "expect":{"Q":{"value":o["Q"],"rel_tol":1e-9}}})
# 12 ITER FDR
s8=sv(8.0)
cases.append({"name":f"ITER 400 MW inductive design point (ITER Final Design Report, Plant Description Document ch. 4, Table 4.3.1-1: $V = 831\\,\\mathrm{{m^3}}$, $\\langle n_e\\rangle = 1.01\\times10^{{20}}\\,\\mathrm{{m^{{-3}}}}$, $\\langle T_i\\rangle = 8.0\\,\\mathrm{{keV}}$, $Z_\\mathrm{{eff}} = 1.66$, $\\tau_E = 3.7\\,\\mathrm{{s}}$; published $Q = 10$, $P_\\mathrm{{fus}} = 400\\,\\mathrm{{MW}}$, $W_\\mathrm{{th}} = 320\\,\\mathrm{{MJ}}$, $P_\\mathrm{{brem}} = 21\\,\\mathrm{{MW}}$): flat-profile model within the right order, $Q$ within a factor $\\sqrt{{10}}$ and powers and energy within a factor 2",
  "inputs":{"mode":"point","temperature_keV":8.0,"reactivity_m3_s":s8,"electron_density_m3":1.01e20,"energy_confinement_time_s":3.7,"Z_eff":1.66,"plasma_volume_m3":831.0},
  "expect":{"Q":{"min":10/math.sqrt(10),"max":10*math.sqrt(10)},"P_fusion_MW":{"min":200.0,"max":800.0},"W_thermal_MJ":{"min":160.0,"max":640.0},"P_brems_MW":{"min":10.5,"max":42.0}}})
# 13 scan
grid=[2.0+0.5*i for i in range(77)]
cases.append({"name":f"Scan over $2$-$40\\,\\mathrm{{keV}}$ with Bosch-Hale reactivities: the minimum ignition and $Q = 1$ triple products ($2.9\\times10^{{21}}$ and $4.6\\times10^{{20}}\\,\\mathrm{{m^{{-3}}\\,keV\\,s}}$) lie at $14\\,\\mathrm{{keV}}$ and the minimum Lawson parameters at $26\\,\\mathrm{{keV}}$ ({W}, Tables II-III, temperatures printed to the keV); the ideal ignition temperature is $4.3\\,\\mathrm{{keV}}$ (Sec. II A)",
  "inputs":{"mode":"scan","scan_temperature_keV":grid,"scan_reactivity_m3_s":[sv(T) for T in grid]},
  "expect":{"triple_min_ignition_temperature_keV":{"min":13.5,"max":14.5},"triple_min_Q1_temperature_keV":{"min":13.5,"max":14.5},
            "n_tauE_min_ignition_temperature_keV":{"min":25.5,"max":26.5},"n_tauE_min_Q1_temperature_keV":{"min":25.5,"max":26.5},
            "triple_min_ignition_keV_s_m3":{"value":2.9e21,"rel_tol":0.03},"triple_min_Q1_keV_s_m3":{"value":4.6e20,"rel_tol":0.03},
            "ideal_ignition_temperature_keV":{"min":4.25,"max":4.35}}})
# ---- v3 (2026-12-11): the reactivity/temperature pairing check, added after an outside review found that a
# 15 keV reactivity paired with 0.9 keV passed silently. Expected values from bh.py and fpb_ref.py, written before
# the Rust change. Cases 1-13 above are unchanged.
KEV_K=1e3*1.602176634e-19/1.380649e-23   # kelvin per keV (exact SI constants)
s09=sv(0.9)
o=model(1e18,0.9,s09,0.8)
qceil=o["P_fusion_W_m3"]/(o["P_brems_W_m3"]-o["P_alpha_W_m3"])
cases.append({"name":"Reactivity paired with its temperature: $\\langle\\sigma v\\rangle$ of D-T at $0.9\\,\\mathrm{keV}$ (Bosch-Hale, as printed in the MFE Formulary 2014) given with `reactivity_temperature_K` $= 0.9\\,\\mathrm{keV}$ in kelvin is accepted; its ratio to the Bosch-Hale value is 1, the temperature is read back in keV, and the best gain with perfect confinement is the closed form $P_\\mathrm{fus}/(P_B - P_\\alpha)$ from a separate script",
  "inputs":{"mode":"point","temperature_keV":0.9,"reactivity_m3_s":s09,"electron_density_m3":1e18,"energy_confinement_time_s":0.8,"reactivity_temperature_K":0.9*KEV_K},
  "expect":{"reactivity_temperature_keV":{"value":0.9,"rel_tol":1e-9},"reactivity_over_bosch_hale_DT":{"value":1.0,"rel_tol":1e-9},
            "reactivity_plausible":{"equals":True},"Q_ceiling_perfect_confinement":{"value":qceil,"rel_tol":1e-9}}})
s05=sv(0.5)
cases.append({"name":"A reactivity typed in $\\mathrm{cm^3/s}$ by mistake: the D-T value at $0.5\\,\\mathrm{keV}$ times $10^{6}$ is $10^{6}$ times the Bosch-Hale value at that temperature and is flagged as implausible (it lies below the $10^{-21}\\,\\mathrm{m^3/s}$ ceiling, so the ceiling alone does not catch it)",
  "inputs":{"mode":"point","temperature_keV":0.5,"reactivity_m3_s":s05*1e6,"electron_density_m3":1e19,"energy_confinement_time_s":0.05},
  "expect":{"reactivity_over_bosch_hale_DT":{"value":1e6,"rel_tol":1e-9},"reactivity_plausible":{"equals":False}}})
s15b=sv(15.0)
cases.append({"name":"A reactivity evaluated at the wrong temperature, with no `reactivity_temperature_K` given: the D-T value at $15\\,\\mathrm{keV}$ paired with $0.9\\,\\mathrm{keV}$ is $\\langle\\sigma v\\rangle(15)/\\langle\\sigma v\\rangle(0.9)$ times the Bosch-Hale value (from a separate script) and is flagged as implausible",
  "inputs":{"mode":"point","temperature_keV":0.9,"reactivity_m3_s":s15b,"electron_density_m3":1e19,"energy_confinement_time_s":0.05},
  "expect":{"reactivity_over_bosch_hale_DT":{"value":s15b/s09,"rel_tol":1e-9},"reactivity_plausible":{"equals":False}}})
# Refusals cannot be known answers (the kernel admits only runs that finish), so they are pre-registered here and
# checked by refusals.py on each machine.
refusals=[
 {"instrument":"fusion_power_balance","why":"a 15 keV reactivity declared as evaluated at 15 keV, paired with a 0.9 keV plasma",
  "inputs":{"mode":"point","temperature_keV":0.9,"reactivity_m3_s":s15b,"electron_density_m3":1e19,"energy_confinement_time_s":0.05,"reactivity_temperature_K":15.0*KEV_K},
  "error_contains":"was evaluated at"},
 {"instrument":"fusion_power_balance","why":"a scan whose third reactivity is declared as evaluated 1 % away from its temperature",
  "inputs":{"mode":"scan","scan_temperature_keV":[2.0,3.0,4.0],"scan_reactivity_m3_s":[sv(2.0),sv(3.0),sv(4.0)],"scan_reactivity_temperature_K":[2.0*KEV_K,3.0*KEV_K,4.04*KEV_K]},
  "error_contains":"was evaluated at"},
]
cases_ok=[
 {"instrument":"fusion_power_balance","why":"the same 0.9 keV pairing with the temperature 0.05 % off is inside the 0.1 % tolerance and runs",
  "inputs":{"mode":"point","temperature_keV":0.9,"reactivity_m3_s":s09,"electron_density_m3":1e18,"energy_confinement_time_s":0.8,"reactivity_temperature_K":0.9*1.0005*KEV_K}},
]
json.dump({"refused":refusals,"accepted":cases_ok},open('refusals.json','w'),indent=1)
json.dump(cases,open('fpb_selftest.json','w'),indent=1)
print(len(cases))
