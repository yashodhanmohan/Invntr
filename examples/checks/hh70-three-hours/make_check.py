"""Make, replay and export the HH70 claim check (invntr.dev/checks/hh70-three-hours).

    python3 make_check.py author  [--root=/tmp/invntr-hh70]   # fresh lab -> runs -> study -> recipe
    python3 make_check.py replay  [--root=/tmp/invntr-hh70]   # second fresh lab -> recipe run --admit -> site data

`author` writes hh70-three-hours.json (and its .files/ folder) next to this script. `replay` runs that
recipe in a lab that has only copies of the instruments (nothing admitted beforehand, as a reader's lab
would be), checks every step agrees, and writes site/data/checks/hh70-three-hours.json from `invntr show`
of every replayed run. Run ids are positional, so the page refers to runs by the labels below and the
data file maps each label to the run id the replay gave.

Every input that is assumed or read off the company's figure is named in ASSUMED and in the title of its
step, and repeated in each receipt's takeaway.
"""
import csv
import json
import shutil
import subprocess
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
REPO = HERE.parents[2]
KERNEL = REPO / "target" / "release" / "invntr"
NAME = "hh70-three-hours"
RECIPE = HERE / f"{NAME}.json"
DATA = REPO / "site" / "data" / "checks" / f"{NAME}.json"
INSTRUMENTS = ["fusion_reactivity", "fusion_power_balance", "plasma_current_diffusion", "uncertainty"]

PULSE_S = 11339           # (A) text: the announced duration
N_FIG = 1e18              # (A) figure, read by eye: line-averaged density ~1.0-1.2 then ~0.9 x 10^18 m^-3
N_FIG_HIGH = 1e19         # the same reading if the low-resolution exponent is 19, not 18
TAU_GRANTED = 0.8         # s: the largest tau_E* (column "tau_E*") listed for a machine that has run in Wurzel & Hsu 2022
                          # Table VI (JET 1991, shots 26087 and 26095; their footnote: inferred from the measured tau_E)
R0, A_MAX = 0.75, 0.30    # m: news-025 "等离子体大半径0.75米"; news-010 "小半径（a）为0.25-0.3米"
A_MIN = 0.25              # m: news-010, the lower end of "0.25-0.3米"
B_PEAK = 3.1              # T: news-017 "最高场强达到3.1特斯拉", the highest field the company has published (Dec 2024 magnet test)
T_AVG = 0.9               # keV: the announced electron temperature, used as the volume average in the profile runs
FIT_MIN = 0.2             # keV: lower end of the Bosch-Hale fit; fusion below it is left out of the profile integrals
# Wurzel & Hsu 2022 Eq. (35): n = n0 (1 - x^2)^nu_n, T = T0 (1 - x^2)^nu_T, x = r/a; their two representative sets (Sec. IV A 2):
PROFILES = [("par", 1.0, 1.0, "parabolic"), ("pk", 3.0, 0.2, "peaked temperature, broad density")]
IP_MA = 0.015             # (A) figure, read by eye: plasma current ~14-16 kA
P_RF_W = 75e3             # (A) figure, read by eye: 915 + 2450 MHz incident RF power only (not total heating)
E_RF_J = 0.844e9          # (A) figure: "Cumulative incident RF energy" 0.844 GJ

ASSUMED = [
    "ion temperature = the reported electron temperature, 0.9 keV (ion temperature not disclosed; usually lower in RF-heated plasmas, so this favours fusion)",
    "fuel = 50:50 deuterium-tritium in every power-balance run (the company said this campaign had no D-T burning plasma: every such run is a hypothetical)",
    "Z_eff = 1 (pure fuel; any impurity raises the radiation)",
    "flat temperature and density: one value everywhere, in every power-balance run (profiles not published); the profile runs show what changes if 0.9 keV is instead the volume average of a hotter core",
    "profile runs: the two profile shapes of Wurzel & Hsu 2022 Eq. (35) (parabolic; peaked temperature with broad density), 0.9 keV as the volume-averaged temperature and the figure's density (a line average) as the volume-averaged density, fusion below 0.2 keV (the fit's lower end) left out, integrals by Gauss-Legendre quadrature with 8 nodes, cross-checked with 6",
    "electron density 1e18 m^-3, read by eye off the company's figure (1e19 run as well, in case the exponent is misread)",
    "energy confinement time 0.8 s, granted: the largest tau_E* listed for a machine that has run in Wurzel & Hsu 2022 Table VI (JET 1991); ITER is designed for 3.7 s",
    "plasma volume from R0 = 0.75 m, a = 0.3 m and an assumed circular cross-section (elongation not published)",
    "plasma current 15 kA, RF power 75 kW and RF energy 0.844 GJ, read by eye off the company's figure (the 75 kW is 915 + 2450 MHz incident power only)",
    "transformer bound: no field inside the plasma ring above 3.1 T (the highest the company has published, from its Dec 2024 magnet test), swung fully from +3.1 T to -3.1 T, over a solenoid filling the hole inside the plasma (radius R0 - a = 0.75 - 0.25 = 0.5 m) or, as an upper bound for any coil, over the whole disc inside the plasma ring (radius 0.75 m)",
]


def scan_grid():
    g = [0.5, 0.6, 0.7, 0.8, 0.9, 1.0, 1.25, 1.5, 1.75, 2.0]
    g += [round(2.0 + 0.1 * i, 1) for i in range(1, 31)]            # 2.1 .. 5.0
    g += [round(5.0 + 0.5 * i, 1) for i in range(1, 11)]            # 5.5 .. 10
    g += [round(10.0 + 0.5 * i, 1) for i in range(1, 21)]           # 10.5 .. 20
    g += [22.0, 25.0, 30.0, 35.0, 40.0, 50.0, 60.0, 70.0, 80.0, 90.0, 100.0]
    return g


def sc(t):
    return f"sc_{t:g}".replace(".", "p")


def gauss_legendre(n):
    """Nodes and weights of n-point Gauss-Legendre quadrature on [-1, 1] (Newton on the Legendre recurrence)."""
    import math
    xs, ws = [], []
    for i in range(1, n + 1):
        x = math.cos(math.pi * (i - 0.25) / (n + 0.5))
        for _ in range(100):
            p0, p1 = 1.0, x
            for k in range(2, n + 1):
                p0, p1 = p1, ((2 * k - 1) * x * p1 - (k - 1) * p0) / k
            dp = n * (x * p1 - p0) / (x * x - 1)
            dx = p1 / dp
            x -= dx
            if abs(dx) < 1e-16:
                break
        xs.append(x)
        ws.append(2 / ((1 - x * x) * dp * dp))
    return xs, ws


def profile_nodes(nu_t, n):
    """Nodes u_k in u = 1 - x^2 over [u_min, 1] (u_min where T falls to the fit's 0.2 keV), weights, and T_k = T0 u_k^nu_t."""
    t0 = T_AVG * (1 + nu_t)
    u_min = (FIT_MIN / t0) ** (1 / nu_t)
    xs, ws = gauss_legendre(n)
    us = [u_min + (1 - u_min) * (x + 1) / 2 for x in xs]
    return t0, u_min, us, ws, [t0 * u ** nu_t for u in us]


def runs():
    """The ordered run list: (label, kind, spec, title). Refs are written @<label>:key [as unit]."""
    R = []
    for t in (0.9, 4.0, 8.0, 10.0, 15.0, 20.0):
        lab = f"rx_{t:g}".replace(".", "p")
        note = " (ion temperature; HH70's 0.9 keV is its reported ELECTRON temperature)" if t == 0.9 else ""
        R.append((lab, "run", ("fusion_reactivity", {"reaction": "all", "ion_temperature_keV": t}),
                  f"Fusion reactivity of D-T, D-D and D-3He at {t:g} keV{note}"))
    for t in scan_grid():
        R.append((sc(t), "run", ("fusion_reactivity", {"reaction": "DT", "ion_temperature_keV": t}),
                  f"D-T reactivity at {t:g} keV (scan point)"))
    R.append(("pb_scan", "run", ("fusion_power_balance", {
        "mode": "scan", "scan_temperature_keV": scan_grid(),
        "scan_reactivity_m3_s": [f"@{sc(t)}:sigmav_m3_s_DT" for t in scan_grid()],
        "scan_reactivity_temperature_K": [f"@{sc(t)}:ion_temperature_K" for t in scan_grid()]}),
        "D-T power balance over 0.5-100 keV: lowest temperature for Q = 1 and for ignition, minimum triple products"))
    R.append(("vol", "run", ("uncertainty", {
        "formula": "2*pi^2*R*a^2*k", "y_unit": "m^3", "mc_samples": 10000,
        "quantities": {"R": {"value": R0, "u": 0}, "a": {"value": A_MAX, "u": 0}, "k": {"value": 1, "u": 0}}}),
        "Assumed HH70-sized plasma volume: 2 pi^2 R a^2 k, R0 = 0.75 m (news-025), a = 0.3 m (news-010 upper value), elongation k = 1 ASSUMED"))
    for lab, n in (("hyp_18", N_FIG), ("hyp_19", N_FIG_HIGH)):
        R.append((lab, "run", ("fusion_power_balance", {
            "temperature_keV": 0.9, "reactivity_m3_s": "@rx_0p9:sigmav_m3_s_DT", "reactivity_temperature_K": "@rx_0p9:ion_temperature_K",
            "electron_density_m3": n, "energy_confinement_time_s": TAU_GRANTED, "pulse_length_s": PULSE_S, "plasma_volume_m3": "@vol:y"}),
            f"HYPOTHETICAL: if a plasma like HH70's were 50:50 D-T at Ti = Te = 0.9 keV (assumed), flat temperature and density (assumed), density {n:g} m^-3 "
            f"({'read by eye off the company figure' if n == N_FIG else 'ten times the by-eye reading'}), tau_E = 0.8 s (granted: JET's tau_E* in Wurzel & Hsu Table VI), assumed volume"))
    R.append(("need_15", "run", ("fusion_power_balance", {
        "temperature_keV": 15.0, "reactivity_m3_s": "@rx_15:sigmav_m3_s_DT", "reactivity_temperature_K": "@rx_15:ion_temperature_K",
        "electron_density_m3": 1e20, "energy_confinement_time_s": 1.0}),
        "What a D-T plasma at 15 keV needs: required triple products for Q = 1, Q = 10 and ignition (independent of the density and tau_E entered)"))
    for lab, n in (("gen_18", N_FIG), ("gen_19", N_FIG_HIGH)):
        R.append((lab, "run", ("fusion_power_balance", {
            "temperature_keV": 15.0, "reactivity_m3_s": "@rx_15:sigmav_m3_s_DT", "reactivity_temperature_K": "@rx_15:ion_temperature_K",
            "electron_density_m3": n, "energy_confinement_time_s": TAU_GRANTED, "pulse_length_s": PULSE_S}),
            f"GENEROUS BOUND (hypothetical): density {n:g} m^-3 ({'by eye' if n == N_FIG else '10x the by-eye reading'}) granted 15 keV D-T everywhere (flat, assumed) and tau_E = 0.8 s (JET's tau_E* in Wurzel & Hsu Table VI); ratio to ignition"))
    R.append(("iter", "run", ("fusion_power_balance", {
        "temperature_keV": 8.0, "reactivity_m3_s": "@rx_8:sigmav_m3_s_DT", "reactivity_temperature_K": "@rx_8:ion_temperature_K", "electron_density_m3": 1.01e20,
        "energy_confinement_time_s": 3.7}),
        "For scale: ITER 400 MW design point, <Ti> 8.0 keV, <ne> 1.01e20 m^-3, tau_E 3.7 s (ITER Technical Basis, PDD ch. 4, Table 4.3.1-1), flat profiles"))
    for lab, t in (("ratio_rx_10", "10"), ("ratio_rx_20", "20")):
        R.append((lab, "run", ("uncertainty", {
            "formula": "a/b", "mc_samples": 10000,
            "quantities": {"a": {"value": f"@rx_{t}:sigmav_m3_s_DT as m^3/s", "u": 0},
                           "b": {"value": "@rx_0p9:sigmav_m3_s_DT as m^3/s", "u": 0}}}),
            f"D-T reactivity at {t} keV over D-T reactivity at 0.9 keV (ion temperatures)"))
    R.append(("ratio_brems", "run", ("uncertainty", {
        "formula": "a/b", "mc_samples": 10000,
        "quantities": {"a": {"value": "@hyp_18:P_brems_W_m3 as W/m^3", "u": 0},
                       "b": {"value": "@hyp_18:P_fusion_W_m3 as W/m^3", "u": 0}}}),
        "HYPOTHETICAL D-T at Ti = Te = 0.9 keV, flat temperature and density (assumed): bremsstrahlung over fusion power (the ratio does not depend on density)"))
    for lab, src in (("ratio_rf_18", "hyp_18"), ("ratio_rf_19", "hyp_19")):
        R.append((lab, "run", ("uncertainty", {
            "formula": "p/f", "mc_samples": 10000,
            "quantities": {"p": {"value": P_RF_W, "u": 0},
                           "f": {"value": f"@{src}:P_fusion_MW as W", "u": 0}}}),
            f"HYPOTHETICAL: 75 kW RF (read by eye off the company figure; 915 + 2450 MHz only) over the D-T fusion power of {src}"))
    for key, nu_t, nu_n, name in PROFILES:
        for nq in (8, 6):
            t0, u_min, us, ws, ts = profile_nodes(nu_t, nq)
            for k, tk in enumerate(ts, 1):
                R.append((f"pf_{key}{nq}_{k}", "run", ("fusion_reactivity", {"reaction": "DT", "ion_temperature_keV": tk}),
                          f"PROFILE ({name}, Wurzel & Hsu Eq. 35, nu_T = {nu_t:g}, nu_n = {nu_n:g}, 0.9 keV as the volume average, core {t0:g} keV; assumed): "
                          f"D-T reactivity at Gauss-Legendre node {k} of {nq}, T = {tk:.6g} keV"))
            terms = " + ".join(f"{w!r}*{u!r}^(2*nn)*s{k}" for k, (u, w) in enumerate(zip(us, ws), 1))
            q = {"nn": {"value": nu_n, "u": 0}, "h": {"value": 1 - u_min, "u": 0},
                 "s09": {"value": "@rx_0p9:sigmav_m3_s_DT as m^3/s", "u": 0}}
            q.update({f"s{k}": {"value": f"@pf_{key}{nq}_{k}:sigmav_m3_s_DT as m^3/s", "u": 0} for k in range(1, nq + 1)})
            R.append((f"pf_{key}{nq}_F", "run", ("uncertainty", {"formula": f"(1+nn)^2*h/2*({terms})/s09", "mc_samples": 10000, "quantities": q}),
                      f"PROFILE ({name}; assumed): fusion power over the flat case at the same volume-averaged density and temperature, "
                      f"<n^2 sigma v>/(<n>^2 sigma v(0.9 keV)) with n, T of Wurzel & Hsu Eq. 35, by {nq}-node Gauss-Legendre quadrature in u = 1 - (r/a)^2 from u = {u_min:.6g} (T = 0.2 keV) to 1"))
        t0 = T_AVG * (1 + nu_t)
        R.append((f"pf_{key}_B", "run", ("uncertainty", {"formula": "(1+nn)^2*sqrt(T0/Ta)/(1+2*nn+nT/2)", "mc_samples": 10000,
                  "quantities": {"nn": {"value": nu_n, "u": 0}, "nT": {"value": nu_t, "u": 0}, "T0": {"value": t0, "u": 0}, "Ta": {"value": T_AVG, "u": 0}}}),
                  f"PROFILE ({name}; assumed): bremsstrahlung over the flat case at the same averages, <n^2 T^1/2>/(<n>^2 (0.9 keV)^1/2), closed form for Wurzel & Hsu Eq. 35, core {t0:g} keV"))
        R.append((f"pf_{key}_brems", "run", ("uncertainty", {"formula": "R*B/F", "mc_samples": 10000,
                  "quantities": {"R": {"value": "@ratio_brems:y as 1", "u": 0}, "B": {"value": f"@pf_{key}_B:y as 1", "u": 0}, "F": {"value": f"@pf_{key}8_F:y as 1", "u": 0}}}),
                  f"PROFILE ({name}; assumed), HYPOTHETICAL D-T: bremsstrahlung over fusion power if 0.9 keV is the volume average of this profile"))
        R.append((f"pf_{key}_Q", "run", ("uncertainty", {"formula": "F*Pf/(B*Pb - F*Pa)", "mc_samples": 10000,
                  "quantities": {"F": {"value": f"@pf_{key}8_F:y as 1", "u": 0}, "B": {"value": f"@pf_{key}_B:y as 1", "u": 0},
                                 "Pf": {"value": "@hyp_18:P_fusion_W_m3 as W/m^3", "u": 0}, "Pb": {"value": "@hyp_18:P_brems_W_m3 as W/m^3", "u": 0},
                                 "Pa": {"value": "@hyp_18:P_alpha_W_m3 as W/m^3", "u": 0}}}),
                  f"PROFILE ({name}; assumed), HYPOTHETICAL D-T: best gain with perfect confinement, P_fus/(P_brems - P_alpha) over the whole plasma"))
        R.append((f"pf_{key}_rf", "run", ("uncertainty", {"formula": "Rrf/F", "mc_samples": 10000,
                  "quantities": {"Rrf": {"value": "@ratio_rf_18:y as 1", "u": 0}, "F": {"value": f"@pf_{key}8_F:y as 1", "u": 0}}}),
                  f"PROFILE ({name}; assumed), HYPOTHETICAL D-T: 75 kW RF (read by eye off the company figure) over the fusion power of this profile at the by-eye density"))
    R.append(("rf_check", "run", ("uncertainty", {
        "formula": "E/t", "y_unit": "W", "mc_samples": 10000,
        "quantities": {"E": {"value": E_RF_J, "u": 0}, "t": {"value": PULSE_S, "u": 0}}}),
        "Company figure: 0.844 GJ cumulative incident RF energy (read off the figure) over the announced 11,339 s"))
    R.append(("diffusion", "sweep", ("plasma_current_diffusion",
        {"electron_temperature_keV": 0.9, "pulse_length_s": PULSE_S, "plasma_current_MA": IP_MA},
        [("neoclassical", "none,volume_average"), ("minor_radius_m", "0.25,0.3"), ("major_radius_m", "0.7,0.75"),
         ("electron_density_m3", "1e18,1e19"), ("Z_eff", "1,2")],
        ["tau_R_s", "n_tau_R_in_pulse", "loop_voltage_V", "flux_total_Vs", "coulomb_logarithm", "eta_ohm_m"]),
        "Current diffusion at Te 0.9 keV (reported) over the unknowns: density 1e18-1e19, Z_eff 1-2, Spitzer or neoclassical, a 0.25-0.3 m, R0 0.7-0.75 m; 15 kA (by eye) held 11,339 s"))
    R.append(("flux_min", "run", ("plasma_current_diffusion", {
        "electron_temperature_keV": 0.9, "electron_density_m3": 1e19, "Z_eff": 1, "minor_radius_m": 0.3, "major_radius_m": 0.7,
        "neoclassical": "none", "plasma_current_MA": IP_MA, "pulse_length_s": PULSE_S}),
        "The sweep's least-demanding case for a transformer (Te 0.9 keV as reported, density 1e19, Z_eff 1, Spitzer, a 0.3 m, R0 0.7 m; 15 kA by eye): flux needed to hold the current 11,339 s, thermal electrons"))
    for lab, r, what in (("cs_flux", R0 - A_MIN, "a solenoid filling the hole inside the plasma, radius R0 - a = 0.75 - 0.25 = 0.5 m (assumed)"),
                         ("disc_flux", R0, "the whole disc inside the plasma ring, radius R0 = 0.75 m (an upper bound for any coil set)")):
        R.append((lab, "run", ("uncertainty", {"formula": "2*B*pi*r^2", "y_unit": "V s", "mc_samples": 10000,
                  "quantities": {"B": {"value": B_PEAK, "u": 0}, "r": {"value": r, "u": 0}}}),
                  f"Transformer bound: no field inside the ring above 3.1 T (the highest the company has published, news-017; assumed) swung fully from +3.1 T to -3.1 T (assumed) over {what}"))
    R.append(("flux_ratio", "run", ("uncertainty", {"formula": "a/b", "mc_samples": 10000,
              "quantities": {"a": {"value": "@flux_min:flux_total_Vs as V s", "u": 0}, "b": {"value": "@disc_flux:y as V s", "u": 0}}}),
              "Least flux a transformer alone would need, over the upper bound on what any coil set swinging 3.1 T could supply"))
    R.append(("long_plasmas", "import", ("long-plasmas.csv",),
              "Earlier long plasmas, each row quoting its source (durations as stated; seconds_for_plot converts hours at 3600 s)"))
    return R


def g(x, sig=3):
    return f"{x:.{sig}g}"


def takeaway(label, v, inputs):
    """(verdict, one or two plain sentences) for the receipt drawer. CAVEAT marks hypotheticals and assumed inputs."""
    if label.startswith("rx_"):
        t = inputs["ion_temperature_keV"]
        extra = (" HH70's 0.9 keV is its reported ELECTRON temperature; its ion temperature is not published, so this is the "
                 "reactivity IF the ions were that hot.") if t == 0.9 else ""
        return ("CAVEAT" if t == 0.9 else "VERIFIED",
                f"At an ion temperature of {t:g} keV ({g(v['ion_temperature_K'] / 1e6)} million K): D-T {g(v['sigmav_m3_s_DT'])} m^3/s, "
                f"D-D (both branches) {g(v['sigmav_m3_s_DD_total'])} m^3/s, D-T/D-D = {g(v['ratio_DT_to_DD_total'])}.{extra}")
    if label.startswith("sc_"):
        return ("VERIFIED", f"D-T reactivity at an ion temperature of {inputs['ion_temperature_keV']:g} keV: {g(v['sigmav_m3_s_DT'])} m^3/s. One point of the scan.")
    if label == "pb_scan":
        return ("VERIFIED", f"D-T, Ti = Te, no impurities: Q = 1 becomes possible above {g(v['lowest_temperature_Q1_keV'])} keV, Q = 10 above "
                f"{g(v['lowest_temperature_Q10_keV'])} keV, ignition above {g(v['ideal_ignition_temperature_keV'])} keV (published: 4.3 keV). "
                f"Lowest ignition triple product {g(v['triple_min_ignition_keV_s_m3'])} keV s/m^3 at {g(v['triple_min_ignition_temperature_keV'])} keV (published: 2.9e21 at 14 keV).")
    if label == "vol":
        return ("CAVEAT", f"ASSUMED volume {g(v['y'])} m^3 = 2 pi^2 R a^2 k with R0 = 0.75 m, a = 0.3 m (published) and elongation k = 1 (assumed; not published).")
    if label in ("hyp_18", "hyp_19"):
        return ("CAVEAT", f"HYPOTHETICAL, not HH70: 50:50 D-T at Ti = Te = 0.9 keV everywhere (flat temperature and density, assumed), density {inputs['electron_density_m3']:g} m^-3 "
                f"({'read by eye off the company figure' if label == 'hyp_18' else 'ten times the by-eye reading'}), tau_E = 0.8 s (granted: JET's tau_E* in Wurzel & Hsu Table VI), assumed volume. "
                f"Fusion {g(v['P_fusion_MW'] * 1e6)} W against bremsstrahlung {g(v['P_brems_MW'] * 1e6)} W; best gain with perfect confinement Q = {g(v['Q_ceiling_perfect_confinement'])}; "
                f"Q = 1 and ignition unreachable at this temperature. The Q and triple product in the output belong to this imagined plasma.")
    if label == "need_15":
        return ("VERIFIED", f"D-T at 15 keV needs a triple product of {g(v['triple_required_Q1_keV_s_m3'])} (Q = 1), {g(v['triple_required_Q10_keV_s_m3'])} (Q = 10) and "
                f"{g(v['triple_required_ignition_keV_s_m3'])} keV s/m^3 (ignition). These do not depend on the density and tau_E entered.")
    if label in ("gen_18", "gen_19"):
        return ("CAVEAT", f"GENEROUS BOUND on an imagined plasma, not HH70: density {inputs['electron_density_m3']:g} m^-3 "
                f"({'by eye off the company figure' if label == 'gen_18' else 'ten times the by-eye reading'}) granted 15 keV D-T ions everywhere and tau_E = 0.8 s (JET's tau_E* in Wurzel & Hsu Table VI). "
                f"It has {g(v['ratio_ignition'] * 100, 2)} % of the n tau_E ignition needs and {g(v['ratio_Q1'] * 100, 2)} % of what Q = 1 needs.")
    if label == "iter":
        return ("VERIFIED", f"ITER's design point (Ti 8.0 keV, ne 1.01e20 m^-3, tau_E 3.7 s, published) has a triple product of {g(v['triple_product_keV_s_m3'])} keV s/m^3. "
                f"Shown for scale only; this flat-profile model's Q is not ITER's published Q = 10.")
    if label.startswith("ratio_rx_"):
        return ("VERIFIED", f"D-T reacts {g(v['y'])} times faster at {label.split('_')[-1]} keV than at 0.9 keV (both ion temperatures).")
    if label == "ratio_brems":
        return ("CAVEAT", f"HYPOTHETICAL D-T at Ti = Te = 0.9 keV everywhere (flat temperature and density, assumed), Z_eff = 1 (assumed): bremsstrahlung is {g(v['y'])} times the fusion power, at any density.")
    if label.startswith("ratio_rf_"):
        return ("CAVEAT", f"The ~75 kW of 915 + 2450 MHz RF read by eye off the company figure is {g(v['y'])} times the fusion power of the hypothetical D-T plasma "
                f"({'density read by eye' if label.endswith('18') else 'ten times the by-eye density'}). Not a measurement of HH70.")
    if label == "rf_check":
        return ("CAVEAT", f"0.844 GJ (read off the company figure) over 11,339 s is {g(v['y'] / 1e3)} kW on average, matching the ~75 kW trace on the same figure (read by eye).")
    if label == "diffusion":
        st = v["stats"]
        return ("CAVEAT", f"Over 32 combinations of the unknowns (Te 0.9 keV as reported, density 1e18-1e19, Z_eff 1-2, Spitzer or neoclassical, a 0.25-0.3 m, R0 0.7-0.75 m): "
                f"current diffusion time {g(st['tau_R_s']['min'], 2)}-{g(st['tau_R_s']['max'], 2)} s, so {g(st['n_tau_R_in_pulse']['min'], 2)}-{g(st['n_tau_R_in_pulse']['max'], 2)} of them in 11,339 s. "
                f"A transformer alone would need {g(st['loop_voltage_V']['min'], 1)}-{g(st['loop_voltage_V']['max'], 1)} V and {g(st['flux_total_Vs']['min'], 2)}-{g(st['flux_total_Vs']['max'], 2)} V s to hold 15 kA (read by eye) that long.")
    if label.startswith("pf_"):
        key = label.split("_")[1].rstrip("0123456789")
        name = {k: nm for k, _, _, nm in PROFILES}[key]
        pre = f"PROFILE ({name}, Wurzel & Hsu Eq. 35; 0.9 keV taken as the volume average; assumed)"
        if label.endswith("_F"):
            return ("CAVEAT", f"{pre}: fusion power is {g(v['y'])} times the flat case at the same averages ({label[3:].split('_')[0][len(key):]}-node quadrature).")
        if label.endswith("_B"):
            return ("CAVEAT", f"{pre}: bremsstrahlung is {g(v['y'])} times the flat case at the same averages (closed form).")
        if label.endswith("_brems"):
            return ("CAVEAT", f"{pre}, hypothetical D-T: bremsstrahlung is still {g(v['y'])} times the fusion power (break-even needs less than 1.2).")
        if label.endswith("_Q"):
            return ("CAVEAT", f"{pre}, hypothetical D-T: the best gain with perfect confinement is Q = {g(v['y'])}.")
        if label.endswith("_rf"):
            return ("CAVEAT", f"{pre}, hypothetical D-T: the ~75 kW of RF read by eye is {g(v['y'])} times the fusion power.")
        return ("CAVEAT", f"{pre}: D-T reactivity at quadrature node T = {inputs['ion_temperature_keV']:.6g} keV: {g(v['sigmav_m3_s_DT'])} m^3/s.")
    if label == "flux_min":
        return ("CAVEAT", f"The least-demanding case of the sweep for a transformer (thermal electrons, Spitzer resistance, 15 kA by eye): {g(v['loop_voltage_V'])} V and {g(v['flux_total_Vs'])} V s over 11,339 s.")
    if label in ("cs_flux", "disc_flux"):
        return ("CAVEAT", f"If no field inside the ring exceeds 3.1 T (the highest published; assumed) and it swings fully from +3.1 to -3.1 T (assumed), a disc of radius {inputs['quantities']['r']['value']:g} m gets at most {g(v['y'])} V s.")
    if label == "flux_ratio":
        return ("CAVEAT", f"Even the least-demanding case needs {g(v['y'])} times the most flux a field of at most 3.1 T (assumed) could put through the plasma ring.")
    if label == "long_plasmas":
        return ("VERIFIED", "The sourced table of earlier long plasmas, fingerprinted. Each row names its source URL and quotes it; durations are as stated.")
    raise KeyError(label)


def sh(args, cwd, check=True):
    p = subprocess.run([str(a) for a in args], cwd=cwd, capture_output=True, text=True)
    if check and p.returncode != 0:
        sys.exit(f"failed: {' '.join(map(str, args))}\n{p.stdout[-2000:]}\n{p.stderr[-2000:]}")
    return p


def last_json(text):
    i = text.find("{")
    return json.loads(text[i:])


def fresh_lab(path):
    if path.exists():
        shutil.rmtree(path)
    path.mkdir(parents=True)
    sh([KERNEL, "init"], path)
    for i in INSTRUMENTS:
        shutil.copytree(REPO / "instruments" / i, path / "instruments" / i)


def resolve(v, ids):
    if isinstance(v, str) and v.startswith("@"):
        lab, rest = v[1:].split(":", 1)
        return f"@{ids[lab]}:{rest}"
    if isinstance(v, list):
        return [resolve(x, ids) for x in v]
    if isinstance(v, dict):
        return {k: resolve(x, ids) for k, x in v.items()}
    return v


def author(root):
    lab = root / "lab"
    fresh_lab(lab)
    for i in INSTRUMENTS:
        sh([KERNEL, "admit", i], lab)
    ids, unit_report = {}, []
    for label, kind, spec, title in runs():
        if kind == "run":
            inst, inputs = spec
            args = [KERNEL, "run", inst] + [f"{k}={resolve(v, ids) if isinstance(v, str) else json.dumps(resolve(v, ids))}" for k, v in inputs.items()]
            out = last_json(sh(args, lab).stdout)
            if out.get("status") != "ok":
                sys.exit(f"{label}: {json.dumps(out)[:1500]}")
            for u in out.get("units", []):
                unit_report.append((label, u["input"], u["status"]))
                if u["status"] not in ("checked", "converted"):
                    sys.exit(f"{label}: reference {u['ref']} is {u['status']}: {u.get('why')}")
            ids[label] = out["run"]
        elif kind == "sweep":
            inst, base, grid, collect = spec
            args = [KERNEL, "sweep", inst] + [f"{k}={v}" for k, v in base.items()]
            args += [f"--grid={k}={v}" for k, v in grid] + [f"--collect={c}" for c in collect]
            out = last_json(sh(args, lab).stdout)
            if out.get("status") != "ok" or out["values"]["failed"]:
                sys.exit(f"{label}: {json.dumps(out)[:1500]}")
            ids[label] = out["run"]
        else:
            src = csv_source(root, spec[0])
            out = last_json(sh([KERNEL, "import", src, "--note=" + title + ". Every row names its source URL and quotes it."], lab).stdout)
            ids[label] = out.get("run") or out.get("id")
        print(f"{label:14s} {ids[label]}")
    note = ("Invntr claim check, draft (" + "11 December 2026" + "): Energy Singularity's HH70 tokamak, shot 10534, "
            "announced 8 December 2026 as 11,339 s of steady plasma at an electron temperature of about 0.9 keV. "
            "What the run would show if it is as reported (current settled thousands of times over) and what it does not show (fusion power, gain). "
            "Every D-T power number about HH70 is a hypothetical. Assumed or by-eye inputs: " + "; ".join(ASSUMED) + ".")
    sh([KERNEL, "study", NAME] + [ids[l] for l, *_ in runs()] + ["--note=" + note], lab)
    if RECIPE.exists():
        RECIPE.unlink()
    shutil.rmtree(HERE / f"{NAME}.files", ignore_errors=True)
    print(sh([KERNEL, "recipe", "save", NAME, RECIPE], lab).stdout[-400:])
    rec = json.loads(RECIPE.read_text())
    labels = [l for l, *_ in runs()]
    titles = {l: t for l, _, _, t in runs()}
    assert len(rec["steps"]) == len(labels), (len(rec["steps"]), len(labels))
    for step, label in zip(rec["steps"], labels):
        step["title"] = titles[label]
    RECIPE.write_text(json.dumps(rec, indent=2, ensure_ascii=False) + "\n")
    conv = sorted({(l, i) for l, i, s in unit_report if s == "converted"})
    print(f"{len(unit_report)} references: {sum(s == 'checked' for *_, s in unit_report)} checked, {len(conv)} converted (as-unit)")
    print(json.dumps({"labels": labels}, ensure_ascii=False)[:200])


def replay(root):
    lab = root / "replay"
    fresh_lab(lab)
    p = sh([KERNEL, "recipe", "run", RECIPE, "--admit"], lab, check=False)
    out = last_json(p.stdout)
    print(json.dumps(out["summary"]), "|", out["verdict"])
    if out["summary"]["agree"] != out["summary"]["steps"] or out["summary"]["steps"] != len(runs()):
        sys.exit("replay did not agree on every step")
    labels = [l for l, *_ in runs()]
    rec = json.loads(RECIPE.read_text())
    receipts, lab_ids = {}, {}
    for label, step, rstep in zip(labels, out["steps"], rec["steps"]):
        assert step["id"] == rstep["id"], (step, rstep["id"])
        rid = step["run"]
        lab_ids[label] = rid
        r = json.loads(sh([KERNEL, "show", rid], lab).stdout)
        if r.get("kind") == "sweep":
            r["instrument"] = "plasma_current_diffusion (sweep of 32 runs)"
        if r.get("kind") == "import":
            # The import journals the absolute path it read from; the page shows the path in the repository instead.
            r["inputs"]["sources"] = {n: f"examples/checks/{NAME}/{NAME}.files/{n}" for n in r["inputs"].get("sources", {})}
        r["verdict"], r["takeaway"] = takeaway(label, r.get("values", {}), r.get("inputs", {}))
        r["label"] = label
        r["step"] = step["id"]
        r["title"] = rstep["title"]
        receipts[rid] = r
    admitted = json.loads((lab / "lab" / "admissions.json").read_text()) if (lab / "lab" / "admissions.json").exists() else None
    selftests = sum(len(json.loads((REPO / "instruments" / i / "instrument.json").read_text())["selftest"]) for i in INSTRUMENTS)
    with open(rec_files() / "long-plasmas.csv", newline="") as f:
        rows = list(csv.DictReader(f))
    data = {
        "slug": NAME, "kind": "Claim check", "checked": "11 December 2026",
        "labels": lab_ids, "receipts": receipts,
        "long_plasmas": rows,
        "replay": {"steps_replayed": out["summary"]["steps"], "steps_agreed": out["summary"]["agree"],
                   "verdict": out["verdict"], "readings_agreed": sum(s.get("readings_checked", 0) for s in out["steps"]),
                   "instruments": {k: v for k, v in sorted(rec["instruments"].items())}, "instruments_count": len(rec["instruments"]),
                   "selftests": selftests,
                   "references_checked": sum(u["status"] == "checked" for r in receipts.values() for u in r.get("units", [])),
                   "references_converted": sum(u["status"] == "converted" for r in receipts.values() for u in r.get("units", [])),
                   "references_other": sum(u["status"] not in ("checked", "converted") for r in receipts.values() for u in r.get("units", [])),
                   "selftests_by_instrument": {i: len(json.loads((REPO / "instruments" / i / "instrument.json").read_text())["selftest"]) for i in INSTRUMENTS}, "invntr_version": rec["made"]["kernel"], "recipe_file": f"{NAME}.json",
                   "sandbox": next(iter(receipts.values())).get("sandbox", "")},
    }
    text = json.dumps(data, indent=1, ensure_ascii=False, sort_keys=True)
    for bad in ("/Users/", "/home/", "/tmp/", "/private/"):
        i = text.find(bad)
        assert i < 0, f"machine path {bad} in the data: ...{text[max(0, i - 300):i + 120]}"
    DATA.parent.mkdir(parents=True, exist_ok=True)
    DATA.write_text(text + "\n")
    print(f"wrote {DATA.relative_to(REPO)}: {len(receipts)} receipts")


def csv_source(root, name):
    """The sourced table: root/src/<name> when editing it, else the copy the recipe already carries."""
    for p in (root / "src" / name, rec_files() / name):
        if p.is_file():
            keep = root / "keep" / name
            keep.parent.mkdir(parents=True, exist_ok=True)
            if p != keep:
                shutil.copy(p, keep)
            return keep
    sys.exit(f"no {name}")


def rec_files():
    return HERE / f"{NAME}.files"


if __name__ == "__main__":
    root = Path(next((a.split("=", 1)[1] for a in sys.argv if a.startswith("--root=")), "/tmp/invntr-hh70"))
    {"author": author, "replay": replay}[sys.argv[1]](root)
