# `steam_if97` — IAPWS-IF97 Water and Steam Properties

## Sources Used

1. **Primary standard:** International Association for the Properties of Water and Steam (IAPWS), *Revised Release on the IAPWS Industrial Formulation 1997 for the Thermodynamic Properties of Water and Steam*, Document IAPWS R7-97(2012), Lucerne, Switzerland, August 2007 (minor editorial revisions 2009, 2010, 2012).
   - **Section 3 (p. 5), Eqs. (1)–(4), (9):** Specific gas constant $R = 0.461526\,\mathrm{kJ/(kg\ K)}$, critical parameters $T_c = 647.096\,\mathrm{K}$, $p_c = 22.064\,\mathrm{MPa}$, $\rho_c = 322\,\mathrm{kg/m^3}$, triple point $T_t = 273.16\,\mathrm{K}$, $p_t = 611.657\,\mathrm{Pa}$.
   - **Section 4 (pp. 5–6), Eqs. (5)–(6), Table 1:** Auxiliary equation $B_{23}$ separating Regions 2 and 3 ($623.15\,\mathrm{K}$ at $16.5292\,\mathrm{MPa}$ to $863.15\,\mathrm{K}$ at $100\,\mathrm{MPa}$) and its computer-program verification point ($623.15\,\mathrm{K}$, $16.5291643\,\mathrm{MPa}$).
   - **Section 5.1 (pp. 6–9), Eq. (7), Tables 2–5:** Basic equation $\gamma(\pi, \tau)$ for Region 1 (34 terms), property relations, derivatives, range of validity, and 3-state verification Table 5.
   - **Section 6.1 (pp. 13–17), Eqs. (15)–(17), Tables 10–15:** Basic equation $\gamma^o(\pi, \tau) + \gamma^r(\pi, \tau)$ for Region 2 (9 ideal-gas terms + 43 residual terms), property relations, derivatives, range of validity, and 3-state verification Table 15.
   - **Section 6.2 (pp. 17–20), Eqs. (18)–(19), Table 10 footnote a, Tables 16–18:** Supplementary equation for the metastable-vapor region (adjusted $n^o_1, n^o_2$ + 13 residual terms) up to $10\,\mathrm{MPa}$ and $5\%$ equilibrium moisture, and 3-state verification Table 18.
   - **Section 7 (pp. 29–32), Eq. (28), Tables 30–33:** Basic Helmholtz equation $\phi(\delta, \tau)$ for Region 3 ($n_1 \ln \delta$ + 39 power terms), property relations, derivatives, range of validity, and 3-state verification Table 33.
   - **Section 8 (pp. 33–36), Eqs. (29)–(31), Tables 34–36:** Saturation-pressure Eq. (30) and saturation-temperature Eq. (31) for Region 4, coefficients, and verification Tables 35 and 36.
   - **Section 9 (pp. 36–40), Eqs. (32)–(34), Tables 37–42:** 2007/2012 revised basic equation for Region 5 (6 ideal-gas terms + 6 residual terms) extending validity from $10\,\mathrm{MPa}$ to $50\,\mathrm{MPa}$ for $1073.15\,\mathrm{K} \le T \le 2273.15\,\mathrm{K}$, and 3-state verification Table 42.
   - **Section 10 (pp. 40–43), Tables 43–44:** Consistency bounds at single-phase boundaries and the saturation line (used for boundary seam handling in `(p, h)` and `(p, s)`).
   - **Sections 5.2 & 6.3, Tables 7, 9, 24, 29:** Used only in unit tests to verify that exact basic-equation inversions match IAPWS's explicit backward equations within the standard's $10$–$25\,\mathrm{mK}$ consistency bounds.
2. **Supporting engineering literature:**
   - W. Wagner et al., "The IAPWS Industrial Formulation 1997 for the Thermodynamic Properties of Water and Steam," *ASME J. Eng. Gas Turbines Power* **122**(1), 150–182 (2000).

## What Was Read vs. Ported

- Read directly from the official IAPWS R7-97(2012) release PDF (`IF97-Rev.pdf`) and implemented from scratch in clean Rust (`src/constants.rs`, `src/regions.rs`, `src/solver.rs`, `src/main.rs`).
- **No external thermodynamic or GPL code was ported.** The only external crate dependency is `serde_json` from crates.io for JSON request/result I/O.

## What This Model Does NOT Cover

- **Solid phases (ice Ih, high-pressure ice polymorphs) and sublimation/melting curves:** IAPWS-IF97 covers fluid states ($T \ge 273.15\,\mathrm{K}$) only. Between $273.15\,\mathrm{K}$ and $273.16\,\mathrm{K}$ at low pressure, liquid states below the melting pressure correspond to metastable subcooled water (flagged with a warning).
- **Transport and optical/dielectric properties:** Viscosity ($\mu$), thermal conductivity ($\lambda$), Prandtl number, surface tension ($\sigma$), and static dielectric constant require separate IAPWS releases (e.g., IAPWS-IF97-S / R12-08, R15-11) and are not included.
- **High-temperature dissociation in Region 5:** Above $1073.15\,\mathrm{K}$, Eq. (32) models pure undissociated $\mathrm{H_2O}$ only; thermal dissociation ($\mathrm{H_2O} \rightleftharpoons \mathrm{H_2} + \tfrac{1}{2}\mathrm{O_2}, \mathrm{OH}, \dots$) at high $T$ and low $p$ is not modeled (flagged with a warning whenever Region 5 is used).
- **Metastable superheated liquid in Region 1 and metastable vapor above $10\,\mathrm{MPa}$ or $>5\%$ equilibrium moisture:** Refused outside the verified validity envelope of Section 6.2 (Eq. 18).
- **Other substances or mixtures:** Heavy water ($\mathrm{D_2O}$), seawater, humid air, and steam-noncondensable gas mixtures are out of scope.
- **Explicit backward polynomials ($T(p, h)$, $T(p, s)$):** Rather than the $\le 25\,\mathrm{mK}$ explicit backward fits of Sections 5.2 and 6.3, `ph`, `ps`, `t_rho`, and Region 3 `pt` invert the basic equations directly to $< 10^{-12}$ relative residual (using spinodal-aware branch selection and 2D $(\rho, T)$ Newton polishing near the critical point).

## Licence and Attribution

This instrument package is dual-licensed under **MIT OR Apache-2.0**.
Thermodynamic equations and verification constants are reproduced from IAPWS R7-97(2012) with attribution to the International Association for the Properties of Water and Steam (IAPWS), which permits publication in whole or in part with attribution.
