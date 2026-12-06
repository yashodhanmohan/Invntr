# `chem_equil_gibbs` Technical Notes

## 1. Sources & Provenance

Clean-room Rust implementation (`MIT OR Apache-2.0`) of the NASA CEA chemical equilibrium algorithm and NASA-9 thermodynamic parameterization:

1. **Gordon, S. & McBride, B. J. (1994)**, *Computer Program for Calculation of Complex Chemical Equilibrium Compositions and Applications. I. Analysis*, NASA Reference Publication 1311, Part 1 (equations 2.1–2.76, reduced Newton-Raphson systems Tables 2.1–2.4, control factor Section 3.3, condensed-phase inclusion/removal Section 3.5, singularity handling Section 3.6).
2. **McBride, B. J. & Gordon, S. (1996)**, *Computer Program for Calculation of Complex Chemical Equilibrium Compositions and Applications. II. Users Manual and Program Description*, NASA Reference Publication 1311, Part 2.
3. **McBride, B. J., Zehe, M. J., & Gordon, S. (2002)**, *NASA Glenn Coefficients for Calculating Thermodynamic Properties of Individual Species*, NASA/TP-2002-211556 (9-coefficient polynomial form and Tables B1–B2 298.15 K standard-state benchmarks).
4. **NASA CEA Thermodynamic Dataset (`nasa/cea` GitHub repository `data/thermo.inp`, header dated `9/8/2021`)**, licensed under the **Apache License, Version 2.0** (NASA Glenn Research Center; updated by Chris Snyder, NASA GRC, August–September 2021 from the original `9/09/04` standalone CEA `thermo.inp` reported in NASA/TP-2001-210959). The embedded file [`src/nasa9_data.inp`](src/nasa9_data.inp) is a verbatim 8-element (`Ar`, `C`, `Cl`, `H`, `He`, `N`, `O`, `S`) subset of that `9/8/2021` `data/thermo.inp`, retaining NASA Glenn Research Center attribution under Apache-2.0.
5. **NASA CEA2 Reference Outputs** (`reference_output/example{1,3,4,8,14}.out`): computed by NASA CEA2 using the earlier `9/09/04` `thermo.inp` release. Minor $O(10^{-5}\text{–}10^{-4})$ differences on some hydrocarbon/liquid benchmarks reflect updates between the `9/09/04` and `9/8/2021` thermodynamic files (such as species fit temperature bounds adjusted from `200 K` to `300 K` in the Sept 2021 revision).

Only `serde_json = "1"` and `libm = "=0.2.15"` (from `crates.io`) are used as dependencies; all thermodynamic parsing, linear algebra, Newton minimization, and derivative evaluation are implemented in pure Rust, and all transcendental math (`exp`, `log`) routes through pinned `libm = "=0.2.15"` for cross-machine bit reproducibility (zero OS `libm` transcendental symbols).

## 2. Embedded Thermodynamic Dataset (`src/nasa9_data.inp`)

- **Provenance & license**: 8-element (`Ar`, `C`, `Cl`, `H`, `He`, `N`, `O`, `S`) subset of `nasa/cea` `data/thermo.inp` (`9/8/2021`, Apache-2.0, NASA Glenn Research Center).
- **Coverage**: 8 chemical elements (`Ar`, `C`, `Cl`, `H`, `He`, `N`, `O`, `S`).
- **Product species**: 230 total — 219 ideal-gas species and 11 condensed phases: `H2O(cr)`, `H2O(L)`, `H2SO4(L)`, `NH4CL(II)`, `NH4CL(III)`, `S(a)`, `S(b)`, `S(L)`, `SCL2(L)`, `S2CL2(L)`, `C(gr)`.
- **Reactant-only species**: 60 single-state entries (e.g., `Air`, `H2(L)`, `O2(L)`, `C7H8(L)`, `C8H18(L),n-octa`, `CH3OH(L)`, `N2H4(L)`).
- **`Air` stoichiometry patch (`src/thermo.rs`)**: In `thermo.inp`, the fixed 6-character stoichiometry columns of the `Air` reactant record round the composition to 4–5 decimals (`N 1.5617, O 0.41959, AR 0.00937, C 0.00032`), whereas the `Air` header comment specifies `Mole%:N2 78.084,O2 20.9476,Ar .9365,CO2 .0319`. When loading `Air`, `src/thermo.rs` replaces the rounded column counts with the 5–6 significant digit elemental composition (`N 1.56168, O 0.41959, Ar 0.009365, C 0.000319`) implied by that header comment so assigned elemental moles $b_i^0$ match NASA CEA2 `example1.out`.
- **Physical constants**: Universal gas constant $R = 8.31451\,\mathrm{J/(mol\cdot K)}$ and standard-state pressure $P^\circ = 10^5\,\mathrm{Pa} = 1\,\mathrm{bar}$, matching NASA CEA2 (`cea2.f`) so verification against CEA2 reference tables agrees to 5–8 significant figures.
- **NASA-9 polynomials** (TP-2002-211556):
  - $C_p^\circ / R = a_1 T^{-2} + a_2 T^{-1} + a_3 + a_4 T + a_5 T^2 + a_6 T^3 + a_7 T^4$
  - $H^\circ / (RT) = -a_1 T^{-2} + a_2 T^{-1}\ln T + a_3 + \tfrac{1}{2}a_4 T + \tfrac{1}{3}a_5 T^2 + \tfrac{1}{4}a_6 T^3 + \tfrac{1}{5}a_7 T^4 + b_1 T^{-1}$
  - $S^\circ / R = -\tfrac{1}{2}a_1 T^{-2} - a_2 T^{-1} + a_3 \ln T + a_4 T + \tfrac{1}{2}a_5 T^2 + \tfrac{1}{3}a_6 T^3 + \tfrac{1}{4}a_7 T^4 + b_2$
  - $G^\circ / (RT) = H^\circ/(RT) - S^\circ/R$.

## 3. Governing Equations & Solver Architecture

- **State variables**: Total gas moles per kg mixture $n$, gas species moles $n_j$ ($j = 1 \dots N_g$), active condensed species moles $n_c$ ($c = 1 \dots N_c$), temperature $T$, and element Lagrange multipliers $\pi_i = -\lambda_i/(RT)$ subject to elemental conservation $\sum_j a_{ij} n_j + \sum_c a_{ic} n_c = b_i^0$.
- **Modes**:
  - `tp` (Gibbs minimization at assigned $T, p$): reduced $(N_e + N_c + 1)$ linear system in $(\pi_i, \Delta n_c, \Delta \ln n)$ (RP-1311 Table 2.1).
  - `hp` (Gibbs minimization at assigned $h_0, p$): augmented with enthalpy balance $\sum n_j H_j^\circ = h_0$ and $\Delta \ln T$ (RP-1311 Table 2.1).
  - `uv` (Helmholtz minimization at assigned $u_0, \rho$): eliminates $\Delta \ln n$ via $P = n \rho R T$ and augments with internal energy balance $\sum n_j (H_j^\circ - R T_{\text{gas}}) = u_0$ (RP-1311 Table 2.2).
- **Damping & trace handling**: Gordon-McBride step-size limiter $\lambda$ (RP-1311 Sec. 3.3) bounds $|\Delta \ln T| \le 0.4$, $|\Delta \ln n| \le 2$, and major-species $|\Delta \ln n_j| \le 2$. Internal solver pruning and convergence checks scale each species $j$ by its limiting stoichiometric bound $\min(b_{\mathrm{ref},j}, n)$ (where $b_{\mathrm{ref},j} = \min_{k: a_{kj}>0} b_k^0 / a_{kj}$) with fixed stage-1 (`1e-8`) and stage-2 (`~2.5e-13`) internal thresholds. The input `trace_threshold` (default `1e-12`, safely above solver floating-point noise) is strictly an output-reporting filter and never alters the Newton solver. Per-element relative mass-balance conservation $\max_k |b_k - b_k^0|/b_k^0 \le 10^{-10}$ is enforced across both major and trace elements (e.g. $10^{-12}\,\mathrm{mol}$ sulfur).
- **Condensed-phase active set**: Outer loop checks the RP-1311 Sec. 3.5 stability criterion $\Delta_c = G_c^\circ/(RT) - \sum_i a_{ic}\pi_i < 0$ for inactive condensed phases within their valid temperature intervals, inserts the most negative candidate, enforces Gibbs phase-rule independence, and drops any active phase whose moles turn negative. Condensed-phase rows and columns are symmetrically scaled to the gas element-block magnitude so row equilibration remains well-conditioned even at low vapor pressures (e.g. humid $\mathrm{N_2}$ or $\mathrm{Ar}$ down to $260\,\mathrm{K}$).
- **Rank-deficient frozen limit**: At low temperatures where a compound's dissociation falls below `f64` precision (e.g. pure $\mathrm{CO_2}$ at $298.15\,\mathrm{K}$ or condensed $\mathrm{H_2O}$ in inert $\mathrm{N_2}$/$\mathrm{Ar}$), a per-element scaled shifted diagonal ridge ($10^{-12}|A_{kk}|$ in `newton.rs`, $10^{-11}|A_{kk}|$ in `derivatives.rs`) anchors the nullspace without swamping trace elements and vanishes at convergence.
- **Thermodynamic derivatives** (RP-1311 Tables 2.3–2.4):
  - Solves linear systems for $(\partial \pi_i / \partial \ln T)_p$, $(\partial n_c / \partial \ln T)_p$, $(\partial \ln n / \partial \ln T)_p$ and their $\ln p$ counterparts.
  - $(\partial \ln V / \partial \ln T)_p = 1 + (\partial \ln n / \partial \ln T)_p$, $(\partial \ln V / \partial \ln p)_T = -1 + (\partial \ln n / \partial \ln p)_T$.
  - $c_{v,\mathrm{eq}} = c_{p,\mathrm{eq}} + n R (\partial \ln V / \partial \ln T)_p^2 / (\partial \ln V / \partial \ln p)_T$.
  - $\gamma_s = -(c_{p,\mathrm{eq}} / c_{v,\mathrm{eq}}) / (\partial \ln V / \partial \ln p)_T$ and equilibrium speed of sound $a = \sqrt{n R T \gamma_s}$.

## 4. Units & Input/Output Conventions

- Inputs: `pressure` in `bar`, `temperature` in `K`, `density` in `kg/m^3`, `assigned_enthalpy` and `assigned_internal_energy` in `kJ/kg`; per-reactant `moles` (`mol`), `mass` (`kg`), `temperature` (`K`), `enthalpy_molar` (`J/mol`).
- Optional mode-selecting inputs (`pressure`, `temperature`, `density`, `assigned_enthalpy`, `assigned_internal_energy`, `product_species`, `omit_species`, and per-reactant `moles`/`mass`/`temperature`/`enthalpy_molar`) intentionally carry **no** `"default"` in `instrument.json` because omitting them selects the alternate calculation path.
- Outputs distinguish `molar_mass` ($M = 1/n$, total mixture mass per total gas moles, NASA CEA `M, (1/n)`) from `molar_mass_total` ($\mathrm{MW} = 1/(n + \sum n_c)$, NASA CEA `MW, MOL WT`). When no condensed phases are present, `molar_mass == molar_mass_total`.
- Cross-machine agreement: `element_balance_max_residual` is a near-zero rounding residual and is declared under `"agreement": { "near_zero": { "element_balance_max_residual": 1e-9 } }` in `instrument.json`.

## 5. Warnings, Refusals & Limitations

- **Warnings** (non-fatal, reported in `warnings`):
  - Active condensed phase precipitated (`Condensed phase '<name>' precipitated at <T> K (<n> mol/kg).`).
  - Candidate condensed phase evaporated during outer iteration and was dropped.
  - Equilibrium temperature exceeds $3500\,\mathrm{K}$ (neutral-species model omits thermal ionization and free electrons).
  - Reactant enthalpy/internal energy fell back to a catalog reference temperature or extrapolated a reactant polynomial.
  - NASA-9 product polynomial extrapolated outside its nominal fit range at equilibrium temperature $T$.
  - Maximum relative element-balance residual exceeds $10^{-9}$.
  - Minor gas species omitted from `gas_mole_fractions` when `trace_threshold > 1e-8`.
- **Refusals** (clean `{"error", "hint"}` response):
  - Unknown mode, missing or conflicting state variables for the chosen mode, out-of-range pressure (`[1e-6, 1e5]` bar), temperature (`[200, 6000]` K), or density (`[1e-8, 1e5]` kg/m^3).
  - Converged equilibrium temperature in `hp` or `uv` mode falling outside `[200, 6000]` K.
  - Unknown reactant or product species name, specifying both `moles` and `mass` (or neither), or non-positive amounts.
  - Complete condensation (`n -> 0`, no significant equilibrium gas phase remaining, e.g. pure $\mathrm{H_2O}$ at $300\,\mathrm{K}$, $1\,\mathrm{bar}$ or stoichiometric $2\,\mathrm{H_2} + \mathrm{O_2}$ at $200\,\mathrm{K}$, $10^5\,\mathrm{bar}$).
  - Non-convergence within `max_iterations` or singular stoichiometry.
- **Limitations**: Ideal-gas equation of state (no real-gas fugacity/virial corrections), negligible condensed-phase volume, neutral species only (no electrons/ions/plasma; warning emitted above $3500\,\mathrm{K}$), elements limited to `{Ar, C, Cl, H, He, N, O, S}`, and temperature range `[200, 6000]` K.
