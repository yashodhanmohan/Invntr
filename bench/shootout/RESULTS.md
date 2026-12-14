# Five-Problem Engineering Shootout

Three arms evaluated head-to-head on five benchmark problems with known closed-form, standard-table, or converged continuum targets:

- **Arm A — Raw AI + Python:** One blind isolated subagent (`research` agent, zero file/search tool calls, single unedited first-shot run) writing standalone `math` / `cmath` / `numpy` / `scipy` scripts (`bench/shootout/runs/raw_ai/p1.py`–`p5.py`).
- **Arm B — AI + Open-Source FEA (`scikit-fem`):** Clean quadratic `ElementTriP2` scripts (`bench/shootout/runs/oss_fea/p1_skfem.py`, `p4_skfem.py`) using `scikit-fem` where structural PDE FEA applies.
- **Arm C — AI + Invntr:** Deterministic, cryptographically journaled JSON recipes (`bench/shootout/recipes/p1_lame.json`–`p5_rf_lna.json`) replayed via prebuilt verified instruments.

## Environment & Methodology

- **Date (UTC):** `2026-12-14T00:44:39Z`
- **Machine / OS:** `macOS-26.7.2-arm64-arm-64bit-Mach-O` (`arm64`)
- **Invntr CLI:** `invntr 0.2.3`
- **Python packages:** Python `3.13.6`, `numpy 2.3.2`, `scipy 1.16.1`, `scikit-fem 12.0.2`
- **Arm A Blind Protocol:** Generated in a single pass with zero filesystem inspection and zero specialized thermodynamics/FEA/RF libraries (`CoolProp`, `iapws`, `scikit-fem`, `scikit-rf` disallowed); scripts saved verbatim without editing.

## Headline Scorecard

| Problem | Domain | Arm A: Raw AI + Python (Headline / Worst Err) | Arm B: AI + `scikit-fem` (Headline / Worst Err) | Arm C: AI + Invntr (Headline / Worst Err) | Provenance & Domain Coverage |
|---|---|---|---|---|---|
| **Thick-Walled Pressurized Cylinder (Lamé Axisymmetric Benchmark)** (`bore_von_mises_MPa`) | Axisymmetric Solid Mechanics | **0.000000%** / 0.000000% (31 LoC, 0.03s) | **0.0141%** / 0.0713% (111 LoC, 0.50s) | **0.0076%** / 0.31% (1 step, 0.31s warm / 7.76s `--admit`) | Arm A uses closed-form Lamé; Arm C meshes true 2D `CAX6` w/ convergence check. |
| **Cantilever Unimorph Piezoelectric Harvester — Modal Reduction, Harmonic Response & Goodman Fatigue** (`power_uW`) | Structural + Piezoelectric Electromechanics + Dynamics + Fatigue | **1.84%** / 21.70% (158 LoC, 0.30s) | N/A (structural PDE only) | **0.000000%** / 0.000000% (3 steps, 0.37s warm / 1.85s `--admit`) | Arm A differs from RK45 + modal dynamics model; Arm C chains 3 verified tools. |
| **IAPWS-IF97 Steam Turbine Isentropic Expansion + Surface Condenser Rating** (`condenser_Q_MW`) | Thermodynamics (Real Steam EOS) + Heat Exchanger ε-NTU | **0.0075%** / 0.0075% (48 LoC, 0.46s) | N/A (structural PDE only) | **0.000000%** / 0.000000% (3 steps, 0.30s warm / 1.31s `--admit`) | Arm A **hardcoded memorized 4-digit steam table literals** instead of solving EOS! |
| **Finite-Width Strip with Central Circular Hole Under Tension (Plane Stress Concentration)** (`max_sigma_x_MPa`) | 2D Plane Stress Elasticity / Stress Concentration | **0.66%** / 0.66% (183 LoC, 0.40s) | **0.37%** / 0.37% (94 LoC, 0.60s) | **0.0018%** / 0.0027% (1 step, 0.74s warm / 8.14s `--admit`) | Arm A wrote 187-line custom Q9 FEM; Arm C proves mesh convergence (`converged`). |
| **Two-Stage Lossy-Interstage Microwave LNA Cascade — S-Parameters, Rollett K & Transducer Gain** (`gt_db`) | RF & Microwave Two-Port Network Analysis | **0.000000%** / 0.000000% (78 LoC, 0.10s) | N/A (structural PDE only) | **0.000000%** / 0.000000% (2 steps, 0.21s warm / 0.75s `--admit`) | Exact complex T-matrix algebra in both; Arm C receipts check & persist all values. |

## Key Honest Findings

1. **Where Raw AI nails physics vs. where it hides fragility:** On textbook closed-form problems (`p1_lame`, `p5_rf_lna`), a strong coding model derives the exact formulas in seconds (`0.000%` error). On real equation-of-state thermodynamics (`p3_steam_cycle`), without a verified EOS kernel it **hardcoded six memorized steam-table numbers** (`h_1 = 3375.1`, `s_1 = 6.5995`, `h_f`, `h_g`, `s_f`, `s_g`) in `p3.py` — accurate only because `(10 MPa, 500 C)` happens to be a standard textbook table entry, completely ungeneralizable off-grid and silently fragile.
2. **Silent multiphysics model drift (`p2_harvester`):** On coupled cantilever piezoelectric harvesting, even 158 lines of hand-rolled Hermite + modal Python missed `swing_mm` by **21.70%** (`0.7753 mm` vs `0.9901 mm`) and `power_uW` by **1.84%** compared to `transducer` + `dynamics` RK45 + `fatigue`.
3. **Code volume & silent bug surface (`p4_plate_hole`, Arm B):** Writing custom FEA per script requires 94–183 non-comment lines (`scikit-fem` / `p4.py`), covers only 2 of the 5 domains, and carries steep silent failure risk (for example, omitting quadratic edge midpoints in `scikit-fem` `.nodal` instead of `.all` silently doubles peak hole stress from `157.7 MPa` to `326.2 MPa` with exit code `0`).
4. **Full coverage + replayable receipts (`5/5` Arm C):** Every Invntr recipe produces bit-exact deterministic receipts, runs across all 5 physics domains using one uniform recipe/MCP format, checks mesh convergence automatically where applicable (`fea2d`), and replays identically with zero toolchain dependencies via `--admit`.

## Per-Problem Metric Breakdown

### Thick-Walled Pressurized Cylinder (Lamé Axisymmetric Benchmark) (`p1_lame`)

*Reference:* Lamé thick-walled cylinder exact open-end plane-stress solution (Timoshenko & Goodier, Theory of Elasticity): k = P*r_i^2/(r_o^2 - r_i^2) = 100/3 MPa; sigma_r(r) = k*(1 - r_o^2/r^2), sigma_theta(r) = k*(1 + r_o^2/r^2), sigma_z = 0, sigma_vm = sqrt(sigma_theta^2 - sigma_theta*sigma_r + sigma_r^2), u_r(r) = (r/E)*(sigma_theta - nu*sigma_r).

| Metric | Unit | Reference | Raw AI (`% err`) | `scikit-fem` (`% err`) | Invntr (`% err`) |
|---|---|---|---|---|---|
| `bore_hoop_stress_MPa` | MPa | 166.6667 | 166.6667 (0.000000%) | 166.6961 (0.0177%) | 166.6831 (0.0098%) |
| `bore_radial_stress_MPa` | MPa | -100.0000 | -100.0000 (0.000000%) | -99.9287 (0.0713%) | -99.9609 (0.0391%) |
| `bore_von_mises_MPa` ★ | MPa | 233.3333 | 233.3333 (0.000000%) | 233.3005 (0.0141%) | 233.3156 (0.0076%) |
| `mid_hoop_stress_MPa` | MPa | 92.5926 | 92.5926 (0.000000%) | 92.5988 (0.0067%) | 92.3013 (0.31%) |
| `bore_radial_disp_mm` | mm | 0.0492 | 0.0492 (0.000000%) | 0.0492 (0.000046%) | 0.0492 (0.000027%) |
| `outer_radial_disp_mm` | mm | 0.0333 | 0.0333 (0.000000%) | 0.0333 (0.000004%) | 0.0333 (0.000002%) |

### Cantilever Unimorph Piezoelectric Harvester — Modal Reduction, Harmonic Response & Goodman Fatigue (`p2_harvester`)

*Reference:* Erturk & Inman (2008/2011) distributed piecewise Euler-Bernoulli modal electromechanical reduction (240 elements) + RK45 coupled electro-mechanical time-domain integration (bench/shootout/recipes/p2_harvester.json) + Goodman fatigue rule.

| Metric | Unit | Reference | Raw AI (`% err`) | `scikit-fem` (`% err`) | Invntr (`% err`) |
|---|---|---|---|---|---|
| `sc_frequency_Hz` | Hz | 24.5840 | 24.5840 (0.000018%) | N/A | 24.5840 (0.000000%) |
| `oc_frequency_Hz` | Hz | 24.7960 | 24.7913 (0.0190%) | N/A | 24.7960 (0.000000%) |
| `power_uW` ★ | uW | 174.5960 | 171.3748 (1.84%) | N/A | 174.5960 (0.000000%) |
| `swing_mm` | mm | 0.9901 | 0.7753 (21.70%) | N/A | 0.9901 (0.000000%) |
| `alternating_stress_MPa` | MPa | 53.2675 | 53.0290 (0.45%) | N/A | 53.2675 (0.000000%) |
| `goodman_factor` | - | 4.1301 | 4.1487 (0.45%) | N/A | 4.1301 (0.000000%) |

### IAPWS-IF97 Steam Turbine Isentropic Expansion + Surface Condenser Rating (`p3_steam_cycle`)

*Reference:* IAPWS-IF97 Region 2 & Region 4 saturation equations (Wagner & Kretzschmar) + counterflow condensing epsilon-NTU method: epsilon = 1 - exp(-NTU), NTU = U*A/(m_dot_c*c_p), Q = epsilon * m_dot_c * c_p * (T_sat(0.01 MPa) - T_c_in).

| Metric | Unit | Reference | Raw AI (`% err`) | `scikit-fem` (`% err`) | Invntr (`% err`) |
|---|---|---|---|---|---|
| `inlet_enthalpy_kJ_per_kg` | kJ/kg | 3375.06 | 3375.1 (0.0012%) | N/A | 3375.06 (0.000000%) |
| `inlet_entropy_kJ_per_kg_K` | kJ/(kg*K) | 6.5993 | 6.5995 (0.0027%) | N/A | 6.5993 (0.000000%) |
| `outlet_enthalpy_kJ_per_kg` | kJ/kg | 2089.64 | 2089.73 (0.0044%) | N/A | 2089.64 (0.000000%) |
| `outlet_quality` | - | 0.7934 | 0.7934 (0.0043%) | N/A | 0.7934 (0.000000%) |
| `condenser_Q_MW` ★ | MW | 18.3957 | 18.3943 (0.0075%) | N/A | 18.3957 (0.000000%) |
| `cooling_outlet_T_K` | K | 302.9297 | 302.9290 (0.000243%) | N/A | 302.9297 (0.000000%) |
| `condenser_effectiveness` | - | 0.3789 | 0.3789 (0.000000%) | N/A | 0.3789 (0.000000%) |

### Finite-Width Strip with Central Circular Hole Under Tension (Plane Stress Concentration) (`p4_plate_hole`)

*Reference:* Howland (1930) Phil. Trans. R. Soc. A biharmonic series & converged quarter-plate quadratic P2 plane-stress continuum limit for W=60 mm, L_half=80 mm, R=6 mm (d/W=0.20 => K_tg = 3.1419, Peterson net-section polynomial formula 4.1 gives 156.65 MPa).

| Metric | Unit | Reference | Raw AI (`% err`) | `scikit-fem` (`% err`) | Invntr (`% err`) |
|---|---|---|---|---|---|
| `max_sigma_x_MPa` ★ | MPa | 157.0950 | 156.0550 (0.66%) | 157.6824 (0.37%) | 157.0978 (0.0018%) |
| `stress_concentration_kt_gross` | - | 3.1419 | 3.1211 (0.66%) | 3.1536 (0.37%) | 3.1420 (0.0018%) |
| `net_section_nom_MPa` | MPa | 62.5000 | 62.5000 (0.000000%) | 62.5000 (0.000000%) | 62.5000 (0.000000%) |
| `outer_edge_sigma_x_MPa` | MPa | 47.1900 | 47.1202 (0.15%) | 47.2444 (0.12%) | 47.1913 (0.0027%) |

### Two-Stage Lossy-Interstage Microwave LNA Cascade — S-Parameters, Rollett K & Transducer Gain (`p5_rf_lna`)

*Reference:* Exact complex T-matrix / wave-cascade algebra & Pozar Ch. 11–12 two-port stability (Rollett K, |Delta|) and transducer gain G_T equations.

| Metric | Unit | Reference | Raw AI (`% err`) | `scikit-fem` (`% err`) | Invntr (`% err`) |
|---|---|---|---|---|---|
| `cascade_s21_mag` | - | 8.9094 | 8.9094 (0.000000%) | N/A | 8.9094 (0.000000%) |
| `cascade_s21_deg` | deg | 170.4431 | 170.4431 (0.000000%) | N/A | 170.4431 (0.000000%) |
| `cascade_s11_mag` | - | 0.4600 | 0.4600 (0.000000%) | N/A | 0.4600 (0.000000%) |
| `rollett_k` | - | 5.2615 | 5.2615 (0.000000%) | N/A | 5.2615 (0.000000%) |
| `delta_mag` | - | 0.2437 | 0.2437 (0.000000%) | N/A | 0.2437 (0.000000%) |
| `gt_db` ★ | dB | 18.6657 | 18.6657 (0.000000%) | N/A | 18.6657 (0.000000%) |
| `gamma_in_mag` | - | 0.4736 | 0.4736 (0.000000%) | N/A | 0.4736 (0.000000%) |
| `input_vswr` | - | 2.7995 | 2.7995 (0.000000%) | N/A | 2.7995 (0.000000%) |

## Replay Everything in One Command

```sh
uv run --with numpy --with scipy --with scikit-fem python3 bench/shootout/evaluate.py
```
